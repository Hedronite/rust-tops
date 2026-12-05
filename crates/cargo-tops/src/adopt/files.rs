//! What `adopt` writes: the workspace-wide files once, at the root, and one
//! instance in each member.
//!
//! A root file that is there, under its name or another name its tool reads,
//! is kept and said so: `adopt` never overwrites or shadows one. It writes no
//! member copy of a root file.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::Path;

use anyhow::{anyhow, Context, Result};

use super::presence::{self, Fix, Terms};
use super::workspace::{Guess, Member, Workspace};
use crate::init_meta::{self, MemberLints};
use crate::{lock, profiles, TOOL_LOCK};

/// One file to write: its path from the root, and its bytes.
#[derive(Debug)]
pub(super) struct Planned {
    pub(super) rel: String,
    pub(super) contents: String,
    /// Replaces what is there: an edited manifest, or an instance under
    /// `--force`.
    pub(super) replace: bool,
}

#[derive(Debug, Default)]
pub(super) struct Writes {
    pub(super) files: Vec<Planned>,
    /// Root files that are there already, with the name found.
    pub(super) kept: Vec<String>,
}

/// A member with the class chosen for it.
pub(super) type Chosen<'a> = (&'a Member, Guess);

/// Other names a tool reads a root file from.
const ALSO_READ: [(&str, &[&str]); 3] = [
    ("clippy.toml", &[".clippy.toml"]),
    ("deny.toml", &[".deny.toml", ".cargo/deny.toml"]),
    ("rust-toolchain.toml", &["rust-toolchain"]),
];

/// Everything to write for `chosen`, with each member's presence `fixes`, in
/// the same order, under `terms`.
pub(super) fn plan(
    workspace: &Workspace,
    chosen: &[Chosen<'_>],
    force: Force,
    (fixes, terms): (&[Vec<Fix>], &Terms<'_>),
) -> Result<Writes> {
    let rustc = template_rustc()?;
    let msrv = workspace.msrv.clone().unwrap_or(rustc.clone());
    let mut writes = Writes::default();
    let mut records = Vec::new();
    for (at, (member, guess)) in chosen.iter().enumerate() {
        let (rel, yaml) = instance(member, guess, &rustc)?;
        let gaps = fixes.get(at).map_or(&[][..], Vec::as_slice);
        let yaml = presence::render(&yaml, gaps, terms)?;
        records.push((
            member.name.clone(),
            rel.clone(),
            yaml.clone(),
            guess.reason.clone(),
        ));
        writes.files.push(Planned {
            rel,
            contents: yaml,
            replace: force == Force::Instances,
        });
    }
    for (rel, contents) in root_files(workspace, chosen, &records, &msrv)? {
        root_file(&workspace.root, rel, contents, &mut writes);
    }
    writes.files.extend(manifests(workspace, chosen)?);
    Ok(writes)
}

/// Whether existing instances may be replaced (`--force`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Force {
    Instances,
    Nothing,
}

fn template_rustc() -> Result<String> {
    init_meta::lock_rustc(profiles::LOCK_TEMPLATE)
        .ok_or_else(|| anyhow!("the lock template has no rustc pin"))
}

/// The instance of one member: `ratchet`, the laws on, and every layer at tier
/// 0 and 1 on.
fn instance(member: &Member, guess: &Guess, rustc: &str) -> Result<(String, String)> {
    let planned = init_meta::plan(&init_meta::Request {
        dir: &member.dir,
        name_flag: Some(&member.name),
        dir_name: &member.name,
        lock_rustc: rustc,
        laws: true,
    })?;
    let yaml = profiles::profile_yaml_with(&guess.class, &member.name, &planned.settings)?;
    let yaml = profiles::with_every_tier_0_and_1_on(&crate::with_init_exemptions(&yaml));
    Ok((member.shown("rust-tops.yaml"), yaml))
}

/// `(name, instance path, instance, reason)` for each member.
type Record = (String, String, String, String);

fn root_files(
    workspace: &Workspace,
    chosen: &[Chosen<'_>],
    records: &[Record],
    msrv: &str,
) -> Result<Vec<(&'static str, String)>> {
    let classes: Vec<&str> = chosen
        .iter()
        .map(|(_, guess)| guess.class.as_str())
        .collect();
    let mut files = vec![
        (TOOL_LOCK, lock_from_path(&workspace.root)?),
        ("AGENTS.md", profiles::agents_md(&[])),
        ("RUST-TOPS.md", profiles::adoption_record_for(records)),
        ("deny.toml", profiles::DENY_TOML.to_string()),
        (
            "clippy.toml",
            profiles::clippy_toml(shared_class(&classes))?,
        ),
        (".config/nextest.toml", profiles::NEXTEST_TOML.to_string()),
        (".cargo/mutants.toml", profiles::MUTANTS_TOML.to_string()),
        (".cargo-crap.toml", profiles::CARGO_CRAP_TOML.to_string()),
        (
            ".github/workflows/rust-tops.yml",
            profiles::workflow_for(&classes),
        ),
    ];
    if init_meta::toolchain_file(&workspace.root, None).is_none() {
        files.push(("rust-toolchain.toml", profiles::rust_toolchain_toml(msrv)));
    }
    Ok(files)
}

/// The class the files every member shares are written for: a library one when
/// any member is a library.
fn shared_class<'a>(classes: &[&'a str]) -> &'a str {
    classes
        .iter()
        .copied()
        .find(|class| profiles::library_only(class))
        .or_else(|| classes.first().copied())
        .unwrap_or("library-core")
}

fn root_file(root: &Path, rel: &str, contents: String, writes: &mut Writes) {
    let also = ALSO_READ
        .iter()
        .find(|(name, _)| *name == rel)
        .map_or(&[][..], |(_, others)| others);
    let there = std::iter::once(rel)
        .chain(also.iter().copied())
        .find(|name| std::fs::symlink_metadata(root.join(name)).is_ok());
    match there {
        Some(name) => writes.kept.push(name.to_string()),
        None => writes.files.push(Planned {
            rel: rel.to_string(),
            contents,
            replace: false,
        }),
    }
}

/// The lock template with the versions the tools print, by `lock --write`'s
/// rules: a tool that does not answer keeps the template's pin.
fn lock_from_path(root: &Path) -> Result<String> {
    let template = profiles::LOCK_TEMPLATE;
    let pins =
        lock::read_lock(template)?.ok_or_else(|| anyhow!("the lock template has no [tools]"))?;
    let found = lock::found_versions(&pins, &mut lock::probe_in(root));
    lock::write_values(template, &found).context("write the pins found on PATH")
}

/// The manifests the strict lint table changes. When a member inherits the
/// workspace's table, the rows go to the root's; a member with its own table
/// gets them there.
fn manifests(workspace: &Workspace, chosen: &[Chosen<'_>]) -> Result<Vec<Planned>> {
    let held: Vec<MemberLints> = chosen
        .iter()
        .map(|(member, _)| init_meta::member_lints(&member.dir.join("Cargo.toml")))
        .collect::<Result<_>>()?;
    let inherits = held.contains(&MemberLints::Defers);
    let mut edits = Vec::new();
    if inherits {
        let classes: Vec<&str> = chosen
            .iter()
            .map(|(_, guess)| guess.class.as_str())
            .collect();
        let merge = init_meta::plan_merge(&workspace.root, shared_class(&classes))?;
        edits.extend(
            merge
                .into_write()
                .map(|(_, text)| manifest("Cargo.toml", text)),
        );
    }
    for ((member, guess), lints) in chosen.iter().zip(held) {
        // A root package is part of the root's own merge.
        if inherits && member.rel.is_empty() {
            continue;
        }
        let at = member.dir.join("Cargo.toml");
        let edit = match lints {
            MemberLints::Defers => None,
            MemberLints::Own => init_meta::merge_own_table(&at, &guess.class)?,
            MemberLints::Without if inherits => init_meta::defer_to_workspace(&at)?,
            MemberLints::Without => init_meta::merge_own_table(&at, &guess.class)?,
        };
        edits.extend(edit.map(|text| manifest(&member.shown("Cargo.toml"), text)));
    }
    Ok(edits)
}

fn manifest(rel: &str, contents: String) -> Planned {
    Planned {
        rel: rel.to_string(),
        contents,
        replace: true,
    }
}

#[cfg(test)]
mod tests {
    use super::shared_class;

    #[test]
    fn shared_files_follow_a_library_when_there_is_one() {
        assert_eq!(
            shared_class(&["binary-cli", "library-core"]),
            "library-core"
        );
        assert_eq!(shared_class(&["binary-cli", "binary-cli"]), "binary-cli");
        assert_eq!(shared_class(&[]), "library-core");
    }
}
