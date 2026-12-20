//! `cargo tops adopt`: take a Cargo workspace to one instance per member,
//! with the files every member shares written once at the root.
//!
//! It writes nothing before the classes are confirmed, and nothing at all
//! over an existing instance without `--force`. Before it asks, it lists the
//! workspace's tests, which builds them, to say what a gate would not find
//! ([`presence`]). Then it stops for the files to be committed; `--resume`
//! gates each member ([`resume`], [`flow`]).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod evidence;
mod files;
mod flow;
mod held;
mod presence;
mod resume;
mod tools;
mod workspace;

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Result};

use files::{Chosen, Force, SkillsMode, Writes};
use presence::{Fix, NewLock, Terms};
use workspace::{Guess, Workspace};

use crate::{exemptions, expiry, profiles};

/// How long an exemption lasts when `--expires` is not given.
const DAYS: u64 = 90;

/// The reason recorded for a class given with `--class`.
const GIVEN: &str = "given with --class";

/// Which half of an adoption is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Write, and stop for the commit.
    Write,
    /// Print what would be written and run, and write nothing.
    Plan,
    /// Gate and record the committed adoption; nothing else is read.
    Resume,
}

/// What `adopt` was asked for.
pub(crate) struct Request<'a> {
    pub(crate) dir: &'a Path,
    /// `--class <package>=<class>`.
    pub(crate) classes: &'a [String],
    pub(crate) yes: bool,
    pub(crate) force: bool,
    pub(crate) mode: Mode,
    /// Who owns the exemptions written.
    pub(crate) owner: Option<&'a str>,
    /// When they expire.
    pub(crate) expires: Option<&'a str>,
    /// Skip mounting `.agents/skills/rust-tops-*`.
    pub(crate) no_skills: bool,
}

/// `cargo tops adopt`. Anything that stops it before it writes is an error,
/// which is exit 2. After it writes it is exit 1 until the files are committed
/// and `--resume` has gated them.
pub(crate) fn command(request: &Request<'_>) -> Result<ExitCode> {
    if request.mode == Mode::Resume {
        return resume::command(request.dir);
    }
    without_installs();
    // Asked before `cargo metadata` runs: `rustup` would read the file there.
    if let Some(why) = tools::kept_toolchain(request.dir) {
        return Ok(stop(request.mode, &[why]));
    }
    let terms = terms(request)?;
    let workspace = workspace::discover(request.dir)?;
    let chosen = choose(&workspace, request.classes)?;
    for (member, guess) in &chosen {
        println!("{}: {} ({})", member.name, guess.class, guess.reason);
    }
    refuse_existing(&workspace, request)?;
    // What would be written before any test is built: the tools are checked
    // against it.
    let skills = skills_mode(request);
    let draft = files::plan(&workspace, &chosen, force(request), skills, (&[], &terms))?;
    if request.mode == Mode::Plan {
        print_plan(&draft, &chosen);
        return Ok(ExitCode::SUCCESS);
    }
    if !draft.unready.is_empty() {
        return Ok(stop_unready(&draft.unready));
    }
    adopt(
        request,
        &workspace,
        &chosen,
        (&terms, draft.toolchain.as_deref()),
    )
}

/// Nothing `adopt` or `--plan` runs before the files are written may install
/// a toolchain: `rustup` does it for a toolchain file's channel, silently, in
/// whatever `cargo` or `rustc` is run there. Every process they start
/// inherits this.
fn without_installs() {
    std::env::set_var("RUSTUP_AUTO_INSTALL", "0");
}

/// What a run that finds the host lacking a toolchain does: say so.
fn stop(mode: Mode, unready: &[String]) -> ExitCode {
    if mode != Mode::Plan {
        return stop_unready(unready);
    }
    for why in unready {
        println!("would stop: {why}");
    }
    ExitCode::SUCCESS
}

/// Say what the host lacks. Nothing has been built or written.
fn stop_unready(unready: &[String]) -> ExitCode {
    for why in unready {
        eprintln!("error: {why}");
    }
    eprintln!("Nothing was written");
    ExitCode::from(3)
}

fn force(request: &Request<'_>) -> Force {
    if request.force {
        Force::Instances
    } else {
        Force::Nothing
    }
}

fn skills_mode(request: &Request<'_>) -> SkillsMode {
    if request.no_skills {
        SkillsMode::Skip
    } else {
        SkillsMode::Mount
    }
}

/// List, say, confirm and write; then hand over to the one who commits.
fn adopt(
    request: &Request<'_>,
    workspace: &Workspace,
    chosen: &[Chosen<'_>],
    (terms, toolchain): (&Terms<'_>, Option<&str>),
) -> Result<ExitCode> {
    let lock = NewLock::watch(&workspace.root);
    let fixes = presence_fixes(workspace, chosen, terms, toolchain)?;
    let writes = files::plan(
        workspace,
        chosen,
        force(request),
        skills_mode(request),
        (&fixes, terms),
    )?;
    confirm(request, chosen, || {
        // A terminal to ask at is one at both ends.
        let stdin = std::io::stdin();
        let ends = [stdin.is_terminal(), std::io::stdout().is_terminal()];
        let terminal = ends.iter().all(|&end| end).then(|| stdin.lock());
        answer(terminal, std::io::stdout())
    })?;
    // Kept only once the files are written: until then a failure removes it.
    write(&workspace.root, &writes)?;
    let made = lock.keep();
    let written = writes
        .files
        .iter()
        .map(|file| file.rel.clone())
        .chain(writes.skills.iter().map(|skill| skill.rel.clone()))
        .collect();
    println!("{}", resume::handover(workspace, written, made)?);
    Ok(ExitCode::from(1))
}

/// `--owner` and `--expires`, or 90 days from today.
fn terms<'a>(request: &Request<'a>) -> Result<Terms<'a>> {
    let today = exemptions::today();
    let expires = match request.expires {
        Some(day) if expiry::valid_expiry(day) && day > today.as_str() => day.to_string(),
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
        .map_or(0, |since| since.as_secs());
    days_after(now, days)
}

/// The UTC date `days` after the one `now`, in seconds since 1970, falls on.
fn days_after(now: u64, days: u64) -> String {
    exemptions::civil_date(now / 86_400 + days)
}

/// What each member needs for a layer a gate would find no test for, printed
/// before anything is asked. An exemption with no owner stops the run.
fn presence_fixes(
    workspace: &Workspace,
    chosen: &[Chosen<'_>],
    terms: &Terms<'_>,
    toolchain: Option<&str>,
) -> Result<Vec<Vec<Fix>>> {
    println!("listing the workspace's tests (cargo nextest list)");
    let listed = presence::listed(&workspace.root, toolchain)?;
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

/// What an earlier adoption left stops the run before anything is written.
fn refuse_existing(workspace: &Workspace, request: &Request<'_>) -> Result<()> {
    let found = existing(workspace);
    if found.is_empty() || request.force {
        return Ok(());
    }
    bail!(
        "already adopted; nothing was written. {} Pass --force to replace them, or --resume to \
         gate them once they are committed",
        found.join(" ")
    )
}

/// The instances that are there, and the workflow: a sentence for each kind.
fn existing(workspace: &Workspace) -> Vec<String> {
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
    let mut found = Vec::new();
    if !at.is_empty() {
        found.push(format!("Instances: {}.", at.join(", ")));
    }
    if std::fs::symlink_metadata(workspace.root.join(files::WORKFLOW)).is_ok() {
        found.push(format!("Workflow: {}.", files::WORKFLOW));
    }
    found
}

fn print_plan(writes: &Writes, chosen: &[Chosen<'_>]) {
    print_writes(writes);
    for name in &writes.kept {
        println!("would keep existing {name}");
    }
    for why in &writes.unready {
        println!("would stop: {why}");
    }
    println!("would run cargo nextest list, and write a test_filter or a dated exemption where no test would pass property or acceptance");
    println!("this plan builds nothing, so which layers would get a test_filter or a dated exemption is not verified");
    println!("would stop for the files to be committed; then `cargo tops adopt --resume` would:");
    print_runs(chosen);
}

fn print_writes(writes: &Writes) {
    for file in &writes.files {
        println!("would write {}", file.rel);
    }
    for skill in &writes.skills {
        let verb = if skill.refresh { "refresh" } else { "write" };
        println!("would {verb} {}", skill.rel);
    }
    if writes.no_skills {
        println!("would not mount .agents/skills/rust-tops-* (--no-skills)");
    }
}

/// The commands `--resume` runs, for each member.
fn print_runs(chosen: &[Chosen<'_>]) {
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

/// The answer read from `terminal` after the question on `shown`; `None` with
/// no terminal to ask at.
fn answer(terminal: Option<impl BufRead>, mut shown: impl Write) -> Option<String> {
    let mut terminal = terminal?;
    write!(shown, "Adopt with these classes? [y/N] ").ok()?;
    shown.flush().ok()?;
    let mut line = String::new();
    terminal.read_line(&mut line).ok()?;
    Some(line)
}

/// Every file or none, as `init` writes.
fn write(root: &Path, writes: &Writes) -> Result<()> {
    for name in &writes.kept {
        println!("kept existing {name}");
    }
    let targets: Vec<crate::init::Target> = writes
        .files
        .iter()
        .map(|file| crate::init::Target {
            rel: file.rel.clone(),
            contents: file.contents.clone(),
            announce: true,
            replace: file.replace,
        })
        .chain(writes.skills.iter().map(|skill| crate::init::Target {
            rel: skill.rel.clone(),
            contents: skill.contents.clone(),
            announce: true,
            replace: true,
        }))
        .collect();
    crate::init::write_all_or_nothing(root, &targets, &crate::cli::InitArgs::keeping(root))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{agrees, answer, days_after, days_from_today, terms, Mode, Request};
    use crate::exemptions;

    #[test]
    fn an_answer_is_asked_for_only_at_a_terminal() {
        let mut shown = Vec::new();
        assert_eq!(answer(None::<&[u8]>, &mut shown), None);
        assert_eq!(shown, b"");
        let typed = answer(Some(&b"y\nmore\n"[..]), &mut shown);
        assert_eq!(typed.as_deref(), Some("y\n"));
        assert_eq!(shown, b"Adopt with these classes? [y/N] ");
    }

    #[test]
    fn an_exemption_expires_whole_days_after_today() {
        assert_eq!(days_after(0, 90), "1970-04-01");
        assert_eq!(days_after(10 * 86_400 + 5, 1), "1970-01-12");
        assert_eq!(days_from_today(0), exemptions::today());
    }

    #[test]
    fn only_a_real_day_after_today_can_be_an_expiry() {
        let request = |expires| Request {
            dir: Path::new("."),
            classes: &[],
            yes: true,
            force: false,
            mode: Mode::Write,
            owner: Some("o"),
            expires: Some(expires),
            no_skills: false,
        };
        let today = exemptions::today();
        for day in [today.as_str(), "2000-01-01", "2099-02-30"] {
            assert!(terms(&request(day)).is_err(), "{day}");
        }
        assert!(terms(&request("2099-01-01")).is_ok());
    }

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
