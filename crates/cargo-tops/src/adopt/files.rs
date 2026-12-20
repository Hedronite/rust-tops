//! What `adopt` writes: the workspace-wide files once, at the root, and one
//! instance in each member.
//!
//! A root file that is there, under its name or another name its tool reads,
//! is kept and said so: `adopt` never overwrites or shadows one. It writes no
//! member copy of a root file.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};

use super::presence::{self, Fix, Terms};
use super::tools;
use super::workspace::{Guess, Member, Workspace};
use crate::init_meta::{self, MemberLints};
use crate::lock::nearest;
use crate::{profiles, TOOL_LOCK};

/// One file to write: its path from the root, and its bytes.
#[derive(Debug)]
pub(super) struct Planned {
    pub(super) rel: String,
    pub(super) contents: String,
    /// Replaces what is there: an edited manifest, or an instance under
    /// `--force`.
    pub(super) replace: bool,
}

/// Whether `adopt` mounts the managed `.agents/skills/rust-tops-*` files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SkillsMode {
    Mount,
    Skip,
}

/// One managed `.agents/skills/rust-tops-*` file to mount or refresh.
#[derive(Debug)]
pub(super) struct Mounted {
    pub(super) rel: String,
    pub(super) contents: String,
    /// The file is there with different bytes and is refreshed without `--force`.
    pub(super) refresh: bool,
}

#[derive(Debug, Default)]
pub(super) struct Writes {
    pub(super) files: Vec<Planned>,
    pub(super) skills: Vec<Mounted>,
    /// Root files that are there already, with the name found.
    pub(super) kept: Vec<String>,
    /// A line for each needed tool or component the host lacks, or has at
    /// another version.
    pub(super) unready: Vec<String>,
    /// The toolchain the runs of `adopt` use, once the file is written or kept.
    pub(super) toolchain: Option<String>,
    /// `--no-skills` left the managed skill tree untouched.
    pub(super) no_skills: bool,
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
    skills: SkillsMode,
    (fixes, terms): (&[Vec<Fix>], &Terms<'_>),
) -> Result<Writes> {
    let rustc = template_rustc()?;
    let msrv = workspace.msrv.clone().unwrap_or(rustc.clone());
    let mut writes = Writes {
        no_skills: skills == SkillsMode::Skip,
        ..Writes::default()
    };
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
    let (lock, written) = toolchain_step(workspace, &msrv, &records, &mut writes)?;
    for (rel, contents) in root_files(chosen, &records, (lock, written))? {
        root_file(&workspace.root, (rel, contents), force, &mut writes);
    }
    if skills == SkillsMode::Mount {
        mount_skills(&workspace.root, &mut writes)?;
    }
    writes.files.extend(manifests(workspace, chosen)?);
    Ok(writes)
}

/// The state of one managed skill file at `rel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkillState {
    Missing,
    Same,
    Drifted,
}

/// What one directory on a managed skill path is.
enum DirState {
    Dir,
    Missing,
    Fault(String),
}

/// Plan the 11 managed `.agents/skills/rust-tops-*` files. A symlink,
/// non-directory, non-file or read-only conflict anywhere on the managed path
/// refuses the whole adoption before anything is staged.
fn mount_skills(root: &Path, writes: &mut Writes) -> Result<()> {
    for (rel, contents) in crate::skills::mount_plan() {
        let state = skill_state(root, &rel, &contents)?;
        if state == SkillState::Same {
            writes.kept.push(rel);
        } else {
            writes.skills.push(Mounted {
                rel,
                contents,
                refresh: state == SkillState::Drifted,
            });
        }
    }
    Ok(())
}

fn skill_state(root: &Path, rel: &str, expected: &str) -> Result<SkillState> {
    let Some((path, meta)) = skill_present_path(root, rel)? else {
        return Ok(SkillState::Missing);
    };
    check_skill_file(&path, &meta, rel)?;
    let current = read_skill(&path)?;
    Ok(if current == expected.as_bytes() {
        SkillState::Same
    } else {
        SkillState::Drifted
    })
}

fn skill_present_path(root: &Path, rel: &str) -> Result<Option<(PathBuf, fs::Metadata)>> {
    check_skill_parents(root, rel)?;
    let path = root.join(rel);
    let meta = skill_meta(&path)?;
    Ok(meta.map(|meta| (path, meta)))
}

fn skill_meta(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(anyhow::Error::new(err).context(format!("inspect {}", path.display()))),
    }
}

fn read_skill(path: &Path) -> Result<Vec<u8>> {
    fs::read(path)
        .map_err(|err| anyhow::Error::new(err).context(format!("read {}", path.display())))
}

fn check_skill_file(path: &Path, meta: &fs::Metadata, rel: &str) -> Result<()> {
    if meta.file_type().is_symlink() {
        return Err(anyhow!(
            "refusing to mount {rel}: {} is a symlink",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(anyhow!(
            "refusing to mount {rel}: {} is not a regular file",
            path.display()
        ));
    }
    if meta.permissions().readonly() {
        return Err(anyhow!(
            "refusing to mount {rel}: {} is read-only",
            path.display()
        ));
    }
    Ok(())
}

fn check_skill_parents(root: &Path, rel: &str) -> Result<()> {
    let mut at = root.to_path_buf();
    let parent = Path::new(rel).parent().unwrap_or_else(|| Path::new(""));
    for part in parent.components() {
        at.push(part);
        let fault = |why| anyhow!("refusing to mount {rel}: {why}");
        match skill_dir(&at).map_err(fault)? {
            DirState::Dir => {}
            DirState::Missing => return Ok(()),
            DirState::Fault(why) => return Err(fault(why)),
        }
    }
    Ok(())
}

fn skill_dir(at: &Path) -> Result<DirState, String> {
    match fs::symlink_metadata(at) {
        Ok(meta) => Ok(classify_dir(at, &meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(DirState::Missing),
        Err(err) => Err(format!("{} cannot be inspected: {err}", at.display())),
    }
}

fn classify_dir(at: &Path, meta: &fs::Metadata) -> DirState {
    if meta.file_type().is_symlink() {
        return DirState::Fault(format!("{} is a symlink", at.display()));
    }
    if meta.is_dir() {
        return DirState::Dir;
    }
    DirState::Fault(format!("{} is not a directory", at.display()))
}

/// What the host has for the instances, and the toolchain file: the lock to
/// write, and the exact toolchain to write when no file applies yet. A file
/// that applies is kept, and said so.
fn toolchain_step(
    workspace: &Workspace,
    msrv: &str,
    records: &[Record],
    writes: &mut Writes,
) -> Result<(String, Option<String>)> {
    let root = workspace
        .root
        .canonicalize()
        .unwrap_or(workspace.root.clone());
    let file = init_meta::toolchain_file(&root, None);
    let exact = exact_version(msrv);
    let writing = file.is_none().then_some(exact.as_str());
    let instances: Vec<&str> = records.iter().map(|record| record.2.as_str()).collect();
    let tools = tools::check(&root, writing, &instances)?;
    writes.unready = tools.unready;
    writes.toolchain = tools.toolchain.clone();
    if let Some(file) = file {
        writes.kept.push(nearest::shown(&file, &root));
    }
    Ok((tools.lock, writing.and(tools.toolchain)))
}

/// The toolchain a `rust-version` asks for, by its exact name: `1.89` is
/// `1.89.0`, the first release that satisfies it. `rustup` keeps `1.89`,
/// `1.89.0` and `1.89.1` as separate toolchains, so the one checked, built
/// under, locked and written has to be one of them.
fn exact_version(version: &str) -> String {
    if version.split('.').count() == 2 {
        format!("{version}.0")
    } else {
        version.to_string()
    }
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
    let yaml = profiles::with_every_tier_0_and_1_on(&crate::init::with_init_exemptions(&yaml));
    Ok((member.shown("rust-tops.yaml"), yaml))
}

/// `(name, instance path, instance, reason)` for each member.
type Record = (String, String, String, String);

fn root_files(
    chosen: &[Chosen<'_>],
    records: &[Record],
    (lock, toolchain): (String, Option<String>),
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
        (WORKFLOW, adoption_workflow(chosen, &classes)),
    ];
    if let Some(toolchain) = toolchain {
        let text = profiles::adopted_toolchain_toml(&toolchain);
        files.push(("rust-toolchain.toml", text));
    }
    Ok(files)
}

/// The workflow an adoption writes: a 2-job floor for one member, or a
/// `tops-gate-member` matrix with a `tops-gate` fan-in for two or more.
fn adoption_workflow(chosen: &[Chosen<'_>], classes: &[&str]) -> String {
    if chosen.len() < 2 {
        return profiles::workflow_for(classes);
    }
    let members: Vec<String> = chosen
        .iter()
        .map(|(member, _)| {
            if member.rel.is_empty() {
                ".".to_string()
            } else {
                member.rel.clone()
            }
        })
        .collect();
    let members: Vec<&str> = members.iter().map(String::as_str).collect();
    profiles::workflow_for_members(classes, &members)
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
    use super::{exact_version, shared_class, skill_meta};
    use std::path::Path;

    #[test]
    fn a_skill_error_other_than_not_found_is_not_missing() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("Cargo.toml")
            .join("not-a-child");
        let err = skill_meta(&path).expect_err("a non-NotFound error is an inspect error");
        assert!(err.to_string().contains("inspect"), "{err:#}");
    }

    #[test]
    fn a_rust_version_names_one_exact_toolchain() {
        assert_eq!(exact_version("1.89"), "1.89.0");
        assert_eq!(exact_version("1.99.1"), "1.99.1");
        assert_eq!(exact_version("1.100"), "1.100.0");
    }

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
