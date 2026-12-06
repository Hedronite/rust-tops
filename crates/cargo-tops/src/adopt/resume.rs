//! The two halves of an adoption.
//!
//! `adopt` writes and stops: the `lock_honesty` law refuses a lock git does
//! not track at `HEAD`, and `adopt` never commits. [`handover`] says what to
//! commit. [`command`] is `adopt --resume`, which reads the committed files
//! as they are and takes each member to a green gate with a ledger.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use anyhow::{bail, Context, Result};

use super::workspace::{self, Member, Workspace};
use super::{flow, held};
use crate::{baseline, TOOL_LOCK};

/// The root files `--resume` needs beside the instances.
const ROOT_FILES: [&str; 2] = [TOOL_LOCK, "RUST-TOPS.md"];

/// `git` in `root`: its exit code.
fn git(root: &Path, args: &[&str]) -> Result<Option<i32>> {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("run git")?;
    Ok(status.code())
}

/// Whether `rel` is as `HEAD` has it. `git diff` refreshes the index and
/// writes it back, so this asks `status`, which with no optional locks does not.
fn unchanged(root: &Path, rel: &str) -> Result<bool> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain", "--", rel])
        .stderr(Stdio::null())
        .output()
        .context("run git")?;
    Ok(out.status.success() && out.stdout.is_empty())
}

fn committed(root: &Path, rel: &str) -> Result<bool> {
    Ok(git(root, &["cat-file", "-e", &format!("HEAD:./{rel}")])? == Some(0))
}

fn ignored(root: &Path, rel: &str) -> Result<bool> {
    Ok(git(root, &["check-ignore", "-q", "--", rel])? == Some(0))
}

/// `word` as one shell word.
fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._/-".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// What to do after `adopt` wrote `written`: the files, the one commit and the
/// command that goes on. `made` is the `Cargo.lock` this run made, if it did.
pub(super) fn handover(
    workspace: &Workspace,
    mut written: Vec<String>,
    made: Option<&str>,
) -> Result<String> {
    let root = &workspace.root;
    let mut notes: Vec<String> = cargo_lock(root, made, &mut written)?.into_iter().collect();
    let ignored = ignored_among(root, &written)?;
    let force = if ignored.is_empty() { "" } else { " --force" };
    notes.extend(ignored.iter().map(|rel| format!("{rel} is ignored by git")));
    notes.extend(old_ledgers(workspace));
    let listed: String = written.iter().map(|rel| format!("\n  {rel}")).collect();
    let words: Vec<String> = written.iter().map(|rel| quoted(rel)).collect();
    let notes: String = notes.iter().map(|note| format!("\nnote: {note}")).collect();
    Ok(format!(
        "\nwritten:{listed}{notes}\n\nNo gate has run: the lock_honesty law refuses a lock git \
         does not track at HEAD, and adopt does not commit. In {}, run:\n\n  \
         git add{force} -- {} && git commit -m \"Adopt Rust-TOPS\"\n  cargo tops adopt --resume",
        root.display(),
        words.join(" ")
    ))
}

/// Lists with what was written the `Cargo.lock` this run made, or says that
/// one git does not track is wanted.
fn cargo_lock(
    root: &Path,
    made: Option<&str>,
    written: &mut Vec<String>,
) -> Result<Option<String>> {
    if let Some(lock) = made.filter(|_| !ignored(root, "Cargo.lock").unwrap_or(true)) {
        written.push(lock.to_string());
        return Ok(None);
    }
    let note = "Cargo.lock is not committed, and the lock_honesty law asks for it to be";
    Ok((!committed(root, "Cargo.lock")?).then(|| note.to_string()))
}

/// The files of `written` that git ignores.
fn ignored_among<'a>(root: &Path, written: &'a [String]) -> Result<Vec<&'a String>> {
    let mut found = Vec::new();
    for rel in written {
        if ignored(root, rel)? {
            found.push(rel);
        }
    }
    Ok(found)
}

/// A line for each ledger that is there already.
fn old_ledgers(workspace: &Workspace) -> impl Iterator<Item = String> + '_ {
    workspace
        .members
        .iter()
        .filter(|member| member.dir.join(baseline::DEFAULT_BASELINE).exists())
        .map(|member| {
            format!(
                "remove {} before --resume, which writes a first baseline",
                member.shown(baseline::DEFAULT_BASELINE)
            )
        })
}

/// `cargo tops adopt --resume`.
pub(super) fn command(dir: &Path) -> Result<ExitCode> {
    let workspace = workspace::discover(dir)?;
    require(&workspace)?;
    let members: Vec<&Member> = workspace.members.iter().collect();
    if let Some(stop) = flow::prove(&members)? {
        println!("\nstopped: {}.", stop.why);
        return Ok(ExitCode::from(stop.code));
    }
    println!("\nadopted. Each member is held to:");
    for member in members {
        println!("{}", held::held(&member.name, &member.dir)?);
    }
    Ok(ExitCode::SUCCESS)
}

/// Every instance, the lock and the root record committed as they are, and no
/// ledger yet.
fn require(workspace: &Workspace) -> Result<()> {
    let instances = workspace
        .members
        .iter()
        .map(|member| member.shown("rust-tops.yaml"));
    for rel in instances.chain(ROOT_FILES.map(str::to_string)) {
        require_committed(&workspace.root, &rel)?;
    }
    for member in &workspace.members {
        let cfg = crate::load_config(&member.dir)?;
        let ledger = baseline::path(&member.dir, &cfg);
        if ledger.exists() {
            bail!(
                "--resume: {} has a baseline already ({}); --resume writes a first one",
                member.name,
                ledger.display()
            );
        }
    }
    Ok(())
}

fn require_committed(root: &Path, rel: &str) -> Result<()> {
    if !root.join(rel).is_file() {
        bail!("--resume: {rel} is not there; run `cargo tops adopt` first");
    }
    if !committed(root, rel)? {
        bail!("--resume: {rel} is not committed at HEAD");
    }
    if !unchanged(root, rel)? {
        bail!("--resume: {rel} differs from HEAD; commit it first");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::quoted;

    #[test]
    fn a_path_is_one_shell_word() {
        assert_eq!(
            quoted("crates/a-b_c/rust-tops.yaml"),
            "crates/a-b_c/rust-tops.yaml"
        );
        assert_eq!(quoted("a b"), "'a b'");
        assert_eq!(quoted("it's"), r"'it'\''s'");
        assert_eq!(quoted(""), "''");
        assert_eq!(quoted("$(x)"), "'$(x)'");
    }
}
