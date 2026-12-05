//! What `adopt` writes: the workspace-wide files once, at the root, and one
//! instance in each member.
//!
//! A root file that is there, under its name or another name its tool reads,
//! is kept and said so: `adopt` never overwrites or shadows one. It writes no
//! member copy of a root file.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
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
    /// Why the toolchain file to be written cannot be locked, when it cannot.
    pub(super) unready: Option<String>,
}

/// A member with the class chosen for it.
pub(super) type Chosen<'a> = (&'a Member, Guess);

/// The workflow an adoption writes. One that is there already stops `adopt`
/// as an instance does, and `--force` replaces it with them.
pub(super) const WORKFLOW: &str = ".github/workflows/rust-tops.yml";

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
    // The channel of the toolchain file to write, when none applies yet.
    let channel = init_meta::toolchain_file(&workspace.root, None)
        .is_none()
        .then_some(msrv.as_str());
    let (lock, unready) = lock_from_path(&workspace.root, channel)?;
    writes.unready = unready;
    for (rel, contents) in root_files(chosen, &records, (lock, channel))? {
        root_file(&workspace.root, (rel, contents), force, &mut writes);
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
    chosen: &[Chosen<'_>],
    records: &[Record],
    (lock, channel): (String, Option<&str>),
) -> Result<Vec<(&'static str, String)>> {
    let classes: Vec<&str> = chosen
        .iter()
        .map(|(_, guess)| guess.class.as_str())
        .collect();
    let mut files = vec![
        (TOOL_LOCK, lock),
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
        (WORKFLOW, profiles::workflow_for(&classes)),
    ];
    if let Some(channel) = channel {
        let text = profiles::rust_toolchain_toml(channel);
        files.push(("rust-toolchain.toml", text));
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

fn root_file(root: &Path, (rel, contents): (&str, String), force: Force, writes: &mut Writes) {
    let replace = rel == WORKFLOW && force == Force::Instances;
    let also = ALSO_READ
        .iter()
        .find(|(name, _)| *name == rel)
        .map_or(&[][..], |(_, others)| others);
    let there = std::iter::once(rel)
        .chain(also.iter().copied())
        .find(|name| std::fs::symlink_metadata(root.join(name)).is_ok());
    match there.filter(|_| !replace) {
        Some(name) => writes.kept.push(name.to_string()),
        None => writes.files.push(Planned {
            rel: rel.to_string(),
            contents,
            replace,
        }),
    }
}

/// The lock template with the versions the tools print, by `lock --write`'s
/// rules: a tool that does not answer keeps the template's pin. With a
/// `channel`, that of the toolchain file about to be written, the tools are
/// asked under it, and the second value says why it cannot be locked.
fn lock_from_path(root: &Path, channel: Option<&str>) -> Result<(String, Option<String>)> {
    let template = profiles::LOCK_TEMPLATE;
    let pins =
        lock::read_lock(template)?.ok_or_else(|| anyhow!("the lock template has no [tools]"))?;
    let found = match channel {
        Some(channel) => lock::found_versions(&pins, &mut lock::probe_under(root, channel)),
        None => lock::found_versions(&pins, &mut lock::probe_in(root)),
    };
    let unready = channel.and_then(|channel| unready(channel, &found));
    let lock = lock::write_values(template, &found).context("write the pins found on PATH")?;
    Ok((lock, unready))
}

/// Why the toolchain `channel` cannot be locked: a tool it brings does not
/// answer with its version. A lock written anyway would fail every gate.
fn unready(channel: &str, found: &BTreeMap<String, String>) -> Option<String> {
    let answers = |tool: &str| {
        found
            .get(tool)
            .is_some_and(|version| lock::pin_matches(channel, version))
    };
    ["rustc", "clippy", "rustfmt"]
        .into_iter()
        .find(|tool| !answers(tool))
        .map(|tool| {
            format!(
                "rust-toolchain.toml would name {channel}, and {tool} does not answer with that \
                 version under it; run `rustup toolchain install {channel} --component \
                 clippy,rustfmt`"
            )
        })
}

/// The manifests the strict lint table changes. When a member inherits the
/// workspace's table, the rows go to the root's; a member with its own table
/// gets them there.
fn manifests(workspace: &Workspace, chosen: &[Chosen<'_>]) -> Result<Vec<Planned>> {
    let held: Vec<MemberLints> = chosen
        .iter()
        .map(|(member, _)| init_meta::member_lints(&member.dir.join("Cargo.toml")))
        .collect::<Result<_>>()?;
    if !held.contains(&MemberLints::Defers) {
        return chosen
            .iter()
            .map(own_rows)
            .filter_map(Result::transpose)
            .collect();
    }
    let mut edits: Vec<Planned> = root_rows(workspace, chosen)?.into_iter().collect();
    for (member, lints) in chosen.iter().zip(held) {
        // A root package is part of the root's own merge.
        if !member.0.rel.is_empty() {
            edits.extend(inheriting(member, lints)?);
        }
    }
    Ok(edits)
}

/// The strict rows in the root's table, for the members that inherit it.
fn root_rows(workspace: &Workspace, chosen: &[Chosen<'_>]) -> Result<Option<Planned>> {
    let classes: Vec<&str> = chosen
        .iter()
        .map(|(_, guess)| guess.class.as_str())
        .collect();
    let merge = init_meta::plan_merge(&workspace.root, shared_class(&classes))?;
    Ok(merge
        .into_write()
        .map(|(_, text)| manifest("Cargo.toml", text)))
}

/// The strict rows in a member's own table.
fn own_rows((member, guess): &Chosen<'_>) -> Result<Option<Planned>> {
    let edit = init_meta::merge_own_table(&member.dir.join("Cargo.toml"), &guess.class)?;
    Ok(edit.map(|text| manifest(&member.shown("Cargo.toml"), text)))
}

/// A member of a workspace whose table takes the rows: one with no table of
/// its own starts to inherit it.
fn inheriting(chosen: &Chosen<'_>, lints: MemberLints) -> Result<Option<Planned>> {
    let (member, _) = chosen;
    match lints {
        MemberLints::Defers => Ok(None),
        MemberLints::Own => own_rows(chosen),
        MemberLints::Without => {
            let edit = init_meta::defer_to_workspace(&member.dir.join("Cargo.toml"))?;
            Ok(edit.map(|text| manifest(&member.shown("Cargo.toml"), text)))
        }
    }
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
