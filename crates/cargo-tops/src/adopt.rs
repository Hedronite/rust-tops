//! `cargo tops adopt`: take a Cargo workspace to one instance per member,
//! with the files every member shares written once at the root.
//!
//! It writes nothing before the classes are confirmed, and nothing at all
//! over an existing instance without `--force`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod evidence;
mod files;
mod held;
mod workspace;

use std::io::{BufRead, IsTerminal, Write as _};
use std::path::Path;
use std::process::ExitCode;

use anyhow::{anyhow, bail, Result};

use files::{Chosen, Force, Writes};
use workspace::{Guess, Member, Workspace};

use crate::profiles;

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
}

/// `cargo tops adopt`. Anything that stops it before it writes is an error,
/// which is exit 2.
pub(crate) fn command(request: &Request<'_>) -> Result<ExitCode> {
    let workspace = workspace::discover(request.dir)?;
    let chosen = choose(&workspace, request.classes)?;
    for (member, guess) in &chosen {
        println!("{}: {} ({})", member.name, guess.class, guess.reason);
    }
    refuse_existing(&workspace, request)?;
    for (member, _) in &chosen {
        warn_without_evidence(member);
    }
    let force = if request.force {
        Force::Instances
    } else {
        Force::Nothing
    };
    let writes = files::plan(&workspace, &chosen, force)?;
    if request.plan {
        print_plan(&writes, &chosen);
        return Ok(ExitCode::SUCCESS);
    }
    confirm(request, &chosen, ask)?;
    write(&workspace.root, &writes)?;
    report(&chosen)?;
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

fn warn_without_evidence(member: &Member) {
    for gap in evidence::gaps(member) {
        let supported = gap.proposal.map_or_else(String::new, |prefix| {
            format!(
                "; its tests would support gates.{}.test_filter: {prefix}",
                gap.layer
            )
        });
        println!(
            "warning: {} has no test whose name starts with `{}`, so that layer cannot pass{supported}",
            member.name, gap.layer
        );
    }
}

fn print_plan(writes: &Writes, chosen: &[Chosen<'_>]) {
    for file in &writes.files {
        println!("would write {}", file.rel);
    }
    for name in &writes.kept {
        println!("would keep existing {name}");
    }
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

fn report(chosen: &[Chosen<'_>]) -> Result<()> {
    for (member, _) in chosen {
        println!("{}", held::held(&member.name, &member.dir)?);
    }
    println!("next: in each member, cargo tops gate, cargo tops baseline --init, cargo tops gate");
    Ok(())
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
