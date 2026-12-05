//! `cargo tops adopt`: take a Cargo workspace to one instance per member,
//! with the files every member shares written once at the root.
//!
//! It writes nothing before the classes are confirmed, and nothing at all
//! over an existing instance without `--force`. Before it asks, it lists the
//! workspace's tests, which builds them, to say what a gate would not find
//! ([`presence`]). Then it gates each member ([`flow`]).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod evidence;
mod files;
mod flow;
mod held;
mod presence;
mod workspace;

use std::io::{BufRead, IsTerminal, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Result};

use files::{Chosen, Force, Writes};
use presence::{Fix, NewLock, Terms};
use workspace::{Guess, Workspace};

use crate::{exemptions, profiles, steps};

/// How long an exemption lasts when `--expires` is not given.
const DAYS: u64 = 90;

/// The reason recorded for a class given with `--class`.
const GIVEN: &str = "given with --class";

/// What `adopt` was asked for.
pub(crate) struct Request<'a> {
    pub(crate) dir: &'a Path,
    /// `--class <package>=<class>`.
    pub(crate) classes: &'a [String],
    pub(crate) yes: bool,
    pub(crate) plan: bool,
    pub(crate) force: bool,
    /// Who owns the exemptions written.
    pub(crate) owner: Option<&'a str>,
    /// When they expire.
    pub(crate) expires: Option<&'a str>,
}

/// `cargo tops adopt`. Anything that stops it before it writes is an error,
/// which is exit 2. After it writes, a gate that stops it keeps the files and
/// is exit 1, or the gate's own code.
pub(crate) fn command(request: &Request<'_>) -> Result<ExitCode> {
    let terms = terms(request)?;
    let workspace = workspace::discover(request.dir)?;
    let chosen = choose(&workspace, request.classes)?;
    for (member, guess) in &chosen {
        println!("{}: {} ({})", member.name, guess.class, guess.reason);
    }
    refuse_existing(&workspace, request)?;
    let force = if request.force {
        Force::Instances
    } else {
        Force::Nothing
    };
    if request.plan {
        let writes = files::plan(&workspace, &chosen, force, (&[], &terms))?;
        print_plan(&writes, &chosen);
        return Ok(ExitCode::SUCCESS);
    }
    let lock = NewLock::watch(&workspace.root);
    let fixes = presence_fixes(&workspace, &chosen, &terms)?;
    let writes = files::plan(&workspace, &chosen, force, (&fixes, &terms))?;
    confirm(request, &chosen, ask)?;
    lock.keep();
    write(&workspace.root, &writes)?;
    prove(&chosen)
}

/// `--owner` and `--expires`, or 90 days from today.
fn terms<'a>(request: &Request<'a>) -> Result<Terms<'a>> {
    let today = exemptions::today();
    let expires = match request.expires {
        Some(day) if steps::valid_expiry(day) && day > today.as_str() => day.to_string(),
        Some(day) => bail!("--expires {day}: give a real day after {today}, as YYYY-MM-DD"),
        None => days_from_today(DAYS),
    };
    if request.owner.is_some_and(|owner| owner.trim().is_empty()) {
        bail!("--owner is empty; name who answers for the exemptions");
    }
    Ok(Terms {
        owner: request.owner,
        expires,
    })
}

/// The UTC date `days` after today.
fn days_from_today(days: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / 86_400);
    exemptions::civil_date(now + days)
}

/// What each member needs for a layer a gate would find no test for, printed
/// before anything is asked. An exemption with no owner stops the run.
fn presence_fixes(
    workspace: &Workspace,
    chosen: &[Chosen<'_>],
    terms: &Terms<'_>,
) -> Result<Vec<Vec<Fix>>> {
    println!("listing the workspace's tests (cargo nextest list)");
    let listed = presence::listed(&workspace.root)?;
    let fixes: Vec<Vec<Fix>> = chosen
        .iter()
        .map(|(member, guess)| presence::fixes(member, &guess.class, &listed))
        .collect();
    let mut records = 0;
    for ((member, _), gaps) in chosen.iter().zip(&fixes) {
        for gap in gaps {
            println!("{}", presence::line(&member.name, gap, terms));
            records += usize::from(matches!(gap, Fix::Record { .. }));
        }
    }
    if records > 0 && terms.owner.is_none() {
        bail!(
            "{records} exemption(s) are needed and each needs an owner; pass --owner <who>. \
             Nothing was written"
        );
    }
    Ok(fixes)
}

/// The gates and ledgers, then what each member is now held to.
fn prove(chosen: &[Chosen<'_>]) -> Result<ExitCode> {
    let members: Vec<_> = chosen.iter().map(|(member, _)| *member).collect();
    if let Some(stop) = flow::prove(&members)? {
        println!("\nstopped: {}. The files written are kept.", stop.why);
        return Ok(ExitCode::from(stop.code));
    }
    println!("\nadopted. Each member is held to:");
    for member in members {
        println!("{}", held::held(&member.name, &member.dir)?);
    }
    Ok(ExitCode::SUCCESS)
}

/// Each member with its class: the `--class` one, or the guess.
fn choose<'a>(workspace: &'a Workspace, given: &[String]) -> Result<Vec<Chosen<'a>>> {
    let given = given
        .iter()
        .map(|flag| class_flag(workspace, flag))
        .collect::<Result<Vec<_>>>()?;
    Ok(workspace
        .members
        .iter()
        .map(|member| {
            let flag = given.iter().find(|(name, _)| *name == member.name);
            let guess = flag.map_or_else(
                || workspace::guess(member),
                |(_, class)| Guess {
                    class: class.clone(),
                    reason: GIVEN.to_string(),
                },
            );
            (member, guess)
        })
        .collect())
}

/// `<package>=<class>`, both of them real.
fn class_flag(workspace: &Workspace, flag: &str) -> Result<(String, String)> {
    let (name, class) = flag
        .split_once('=')
        .ok_or_else(|| anyhow!("--class {flag}: write <package>=<class>"))?;
    if !workspace.members.iter().any(|member| member.name == name) {
        bail!("--class {flag}: no workspace member is named {name}");
    }
    profiles::profile_yaml(class, name).map_err(|err| anyhow!("--class {flag}: {err}"))?;
    Ok((name.to_string(), class.to_string()))
}

/// Instances that are there stop the run before anything is written.
fn refuse_existing(workspace: &Workspace, request: &Request<'_>) -> Result<()> {
    let mut at: Vec<String> = workspace
        .members
        .iter()
        .filter(|member| crate::config_path(&member.dir).exists())
        .map(|member| member.shown("rust-tops.yaml"))
        .collect();
    let virtual_root = !workspace.members.iter().any(|member| member.rel.is_empty());
    if virtual_root && crate::config_path(&workspace.root).exists() {
        at.push("rust-tops.yaml".to_string());
    }
    if at.is_empty() || request.force {
        return Ok(());
    }
    bail!(
        "already adopted; nothing was written. Instances: {}. Pass --force to replace them",
        at.join(", ")
    )
}

fn print_plan(writes: &Writes, chosen: &[Chosen<'_>]) {
    for file in &writes.files {
        println!("would write {}", file.rel);
    }
    for name in &writes.kept {
        println!("would keep existing {name}");
    }
    println!("would run cargo nextest list, and write a test_filter or a dated exemption where no test would pass property or acceptance");
    for (member, _) in chosen {
        let at = if member.rel.is_empty() {
            "."
        } else {
            &member.rel
        };
        println!("would run cargo tops gate --path {at} --max-tier 1");
        println!("would run cargo tops baseline --init --path {at}");
        println!("would run cargo tops gate --path {at} --max-tier 1");
    }
}

/// `--yes`, or a class given for every member, or a yes at a terminal.
fn confirm(
    request: &Request<'_>,
    chosen: &[Chosen<'_>],
    ask: impl FnOnce() -> Option<String>,
) -> Result<()> {
    let every_class_given = chosen.iter().all(|(_, guess)| guess.reason == GIVEN);
    if request.yes || every_class_given || ask().is_some_and(|answer| agrees(&answer)) {
        return Ok(());
    }
    bail!("the classes are not confirmed; nothing was written. Pass --yes, or --class for every member")
}

fn agrees(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// The answer typed at a terminal; `None` when there is none to ask.
fn ask() -> Option<String> {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() || !std::io::stdout().is_terminal() {
        return None;
    }
    print!("Adopt with these classes? [y/N] ");
    std::io::stdout().flush().ok()?;
    let mut answer = String::new();
    stdin.lock().read_line(&mut answer).ok()?;
    Some(answer)
}

/// Every file or none, as `init` writes.
fn write(root: &Path, writes: &Writes) -> Result<()> {
    for name in &writes.kept {
        println!("kept existing {name}");
    }
    let targets: Vec<crate::Target> = writes
        .files
        .iter()
        .map(|file| crate::Target {
            rel: file.rel.clone(),
            contents: file.contents.clone(),
            announce: true,
            replace: file.replace,
        })
        .collect();
    crate::write_all_or_nothing(root, &targets, &crate::InitArgs::keeping(root))
}

#[cfg(test)]
mod tests {
    use super::agrees;

    #[test]
    fn only_yes_agrees() {
        for yes in ["y", "Y\n", " yes ", "YES"] {
            assert!(agrees(yes), "{yes:?}");
        }
        for no in ["", "\n", "n", "yep", "no"] {
            assert!(!agrees(no), "{no:?}");
        }
    }
}
