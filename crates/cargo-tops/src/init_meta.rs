//! What `init` reads from the crate it runs in.
//!
//! `cargo metadata --no-deps --manifest-path <dir>/Cargo.toml` gives the name,
//! edition and `rust-version`. The manifest's lint table gives the unsafe
//! policy. The directories from the crate up to the workspace root, the git
//! root or the filesystem root, whichever comes first, say whether a
//! toolchain pin already exists. `init` never walks up to a parent package:
//! a directory with no `Cargo.toml` is a bare directory and takes defaults,
//! each one named in a stdout note.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{profiles, strict_lints};

/// A toolchain pin cargo and rustup both read.
const TOOLCHAIN_FILES: [&str; 2] = ["rust-toolchain.toml", "rust-toolchain"];
/// The editions `rust-tops.schema.json` accepts.
const EDITIONS: [&str; 2] = ["2021", "2024"];

/// Values `init` writes into `rust-tops.yaml` besides the class profile's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    /// `crate.edition`; `None` keeps the kit default.
    pub(crate) edition: Option<String>,
    /// `crate.msrv`; `None` keeps the template value.
    pub(crate) msrv: Option<String>,
    /// The `unsafe_code` level in the crate's lint table, if it sets one.
    pub(crate) unsafe_lint: Option<String>,
    /// `--laws`: the laws layer is written `enabled: true`.
    pub(crate) laws: bool,
}

/// Everything `init` decided from the target directory.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) name: String,
    pub(crate) settings: Settings,
    /// Whether `rust-toolchain.toml` is written (no pin in the crate directory
    /// or above it up to the workspace, git or filesystem root).
    pub(crate) write_toolchain: bool,
    /// One stdout line per defaulted field, in the order they were decided.
    pub(crate) notes: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct CrateFacts {
    bare: bool,
    name: Option<String>,
    edition: Option<String>,
    msrv: Option<String>,
    unsafe_lint: Option<String>,
    workspace_root: Option<PathBuf>,
}

/// What `init` was asked for: the target, the flags, and the fallbacks.
pub(crate) struct Request<'a> {
    pub(crate) dir: &'a Path,
    /// `--name`.
    pub(crate) name_flag: Option<&'a str>,
    /// The directory basename, for a crate with no package name.
    pub(crate) dir_name: &'a str,
    /// The `rustc` pin that stands in for an absent `rust-version`.
    pub(crate) lock_rustc: &'a str,
    /// `--laws`.
    pub(crate) laws: bool,
}

/// What `init` writes for the crate in `req.dir`.
pub(crate) fn plan(req: &Request<'_>) -> Result<Plan> {
    let facts = read(req.dir)?;
    let mut notes = Vec::new();
    let name = match (req.name_flag, facts.name) {
        (Some(flag), _) => flag.to_string(),
        (None, Some(found)) => found,
        (None, None) => {
            let why = if facts.bare {
                "there is no Cargo.toml here"
            } else {
                "Cargo.toml has no package"
            };
            notes.push(format!(
                "note: crate.name {} is the directory name; {why}",
                req.dir_name
            ));
            req.dir_name.to_string()
        }
    };
    let edition = checked_edition(facts.edition, &mut notes)?;
    let msrv = facts.msrv.unwrap_or_else(|| {
        notes.push(format!(
            "note: crate.msrv {} is the rustc in rust-tops.lock; no rust-version found",
            req.lock_rustc
        ));
        req.lock_rustc.to_string()
    });
    Ok(Plan {
        name,
        settings: Settings {
            edition,
            msrv: Some(msrv),
            unsafe_lint: facts.unsafe_lint,
            laws: req.laws,
        },
        write_toolchain: !has_toolchain_pin(req.dir, facts.workspace_root.as_deref()),
        notes,
    })
}

/// The edition the schema accepts, or a note that the kit default stands.
fn checked_edition(edition: Option<String>, notes: &mut Vec<String>) -> Result<Option<String>> {
    match edition {
        Some(found) if !EDITIONS.contains(&found.as_str()) => {
            bail!("edition {found} is not one rust-tops supports; use 2021 or 2024")
        }
        Some(found) => Ok(Some(found)),
        None => {
            notes.push(
                "note: crate.edition 2024 is the kit default; no package edition found".into(),
            );
            Ok(None)
        }
    }
}

/// The `unsafe_policy` `init` writes, and whether it prints a note saying
/// the policy was not the crate's own.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UnsafeChoice {
    pub(crate) policy: String,
    pub(crate) note: bool,
}

/// The whole P0-R7 decision, from the lint table's `unsafe_code` level (if
/// any) and the class profile's policy (if any). A lint of `forbid`
/// wins for every class, with no note. Otherwise the class profile's policy
/// stands; a class with none gets `forbid`. Both fallbacks print a note.
pub(crate) fn resolve_unsafe_policy(
    lint_level: Option<&str>,
    class_policy: Option<&str>,
) -> UnsafeChoice {
    let lint_forbids = lint_level == Some("forbid");
    let policy = match (lint_forbids, class_policy) {
        (false, Some(class)) => class,
        _ => "forbid",
    };
    UnsafeChoice {
        policy: policy.to_string(),
        note: !lint_forbids,
    }
}

/// The note `init` prints when `unsafe_policy` is a fallback. `policy` is the
/// value written: the class policy, or `forbid` when the class sets none.
pub(crate) fn unsafe_note(settings: &Settings, policy: &str) -> Option<String> {
    let lint = settings.unsafe_lint.as_deref();
    resolve_unsafe_policy(lint, Some(policy)).note.then(|| {
        let table = match lint {
            None => "the lint table has no unsafe_code entry".to_string(),
            Some(level) => format!("the lint table sets unsafe_code = \"{level}\", not forbid"),
        };
        format!(
            "note: unsafe_policy {policy} stands: {table}, so the class policy (or forbid) applies"
        )
    })
}

/// The `[tools] rustc` of a `rust-tops.lock` text.
pub(crate) fn lock_rustc(raw: &str) -> Option<String> {
    let table: toml::Table = raw.parse().ok()?;
    table
        .get("tools")?
        .get("rustc")?
        .as_str()
        .map(str::to_string)
}

/// What the strict-table merge changed, for `init` to print.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct MergeReport {
    /// The manifest that gained rows, when one did.
    pub(crate) target: Option<PathBuf>,
    /// Rows added to each table.
    pub(crate) added: usize,
    /// Keys already present at a level below the table, which the floor fails.
    pub(crate) below: Vec<String>,
    /// A member whose root has no table: the line to add, and nothing written.
    pub(crate) wanted_line: Option<String>,
    /// The crate has no manifest to carry a table.
    pub(crate) bare: bool,
    /// The rows went into `[workspace.lints]` rather than `[lints]`.
    pub(crate) workspace: bool,
}

impl MergeReport {
    /// One stdout line per outcome, in a fixed order.
    pub(crate) fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.bare {
            notes.push(
                "note: no Cargo.toml here, so the strict lint table has nowhere to go; add it to the crate manifest when one exists".into(),
            );
        }
        if let Some(target) = &self.target {
            match self.added {
                0 => {}
                added => notes.push(format!(
                    "note: {} gained {added} strict lint row(s) in [{}lints]",
                    target.display(),
                    if self.workspace { "workspace." } else { "" }
                )),
            }
        }
        notes.extend(self.listed());
        notes
    }
}

impl MergeReport {
    /// One line for each key the manifest sets below the table, and the line a
    /// member of a root without the table should add.
    fn listed(&self) -> Vec<String> {
        self.below
            .iter()
            .map(|key| {
                format!(
                    "note: {key} is set below the strict table; the floor will fail it, and the table's level is what this row should carry"
                )
            })
            .chain(self.wanted_line.iter().map(|line| {
                format!(
                    "note: this crate is a workspace member of a root with no strict table; add `{line}` to its Cargo.toml, or run `init` in the root first"
                )
            }))
            .collect()
    }
}

/// Merges the class-filtered `tops-strict` table into the crate's manifest, or
/// into the workspace root's `[workspace.lints]` when the crate defers to it.
/// Existing lines are never rewritten.
pub(crate) fn merge_strict_lints(dir: &Path, class: &str) -> Result<MergeReport> {
    let manifest = dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Ok(MergeReport {
            bare: true,
            ..MergeReport::default()
        });
    }
    let text =
        fs::read_to_string(&manifest).with_context(|| format!("read {}", manifest.display()))?;
    let own: toml::Table = text
        .parse()
        .with_context(|| format!("parse {}", manifest.display()))?;
    let class = match profiles::library_only(class) {
        true => strict_lints::ClassLints::Library,
        false => strict_lints::ClassLints::Application,
    };
    let rows = strict_lints::table_rows(profiles::TOPS_STRICT, class);
    let root = workspace_root_of(dir, &own);
    target_of(
        &manifest,
        own.get("workspace").is_some().then(|| manifest.clone()),
        &own,
        &root,
        &rows,
    )
}

/// Where the rows go: the crate itself, or the workspace root when the crate
/// defers to one that has the table.
fn target_of(
    manifest: &Path,
    own_root: Option<PathBuf>,
    own: &toml::Table,
    root: &Option<PathBuf>,
    rows: &(Vec<strict_lints::TableRow>, Vec<strict_lints::TableRow>),
) -> Result<MergeReport> {
    let (rust, clippy) = rows;
    let manifest = manifest.to_path_buf();
    let (target, prefix) = match (own_root, root) {
        (Some(own_root), _) => (own_root, "workspace."),
        (None, Some(root)) if defers(own) => (root.clone(), "workspace."),
        (None, Some(root)) => match root_manifest_has_lints(root)? {
            true if can_defer(own) => return defer_to_root(&manifest, root, rust, clippy),
            true => (manifest, ""),
            false => {
                return Ok(MergeReport {
                    wanted_line: Some("[lints] workspace = true".to_string()),
                    ..MergeReport::default()
                });
            }
        },
        (None, None) => (manifest, ""),
    };
    merge_into(&target, prefix, rust, clippy)
}

/// Whether the member can defer: `[lints] workspace = true` cannot sit beside
/// the member's own `[lints.*]` tables, so a member that has any keeps them.
fn can_defer(own: &toml::Table) -> bool {
    own.get("lints")
        .is_none_or(|lints| lints.as_table().is_some_and(toml::Table::is_empty))
}

/// A member of a root that already has the table: it gains the one line that
/// defers to it, and the root's table gains any missing rows.
fn defer_to_root(
    manifest: &Path,
    root: &Path,
    rust: &[strict_lints::TableRow],
    clippy: &[strict_lints::TableRow],
) -> Result<MergeReport> {
    let text =
        fs::read_to_string(manifest).with_context(|| format!("read {}", manifest.display()))?;
    let updated = match text.contains("[lints]") {
        true => add_workspace_key(&text),
        false => format!(
            "{}\n[lints]\nworkspace = true\n",
            text.trim_end_matches('\n')
        ),
    };
    if updated != text {
        fs::write(manifest, &updated).with_context(|| format!("write {}", manifest.display()))?;
    }
    let added = merge_into(root, "workspace.", rust, clippy)?.added;
    Ok(MergeReport {
        target: Some(root.to_path_buf()),
        added,
        workspace: true,
        ..MergeReport::default()
    })
}

/// Adds `workspace = true` to an existing `[lints]` table that lacks it.
fn add_workspace_key(text: &str) -> String {
    if text.contains("workspace = true") {
        return text.to_string();
    }
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let Some(start) = lines.iter().position(|line| line.trim() == "[lints]") else {
        return text.to_string();
    };
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, line)| line.trim_start().starts_with('['))
        .map(|(index, _)| index)
        .unwrap_or(lines.len());
    lines.insert(end, "workspace = true".to_string());
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// The workspace root manifest above `dir`, when there is one.
fn workspace_root_of(dir: &Path, own: &toml::Table) -> Option<PathBuf> {
    if own.get("workspace").is_some() {
        return Some(dir.join("Cargo.toml"));
    }
    for ancestor in dir.ancestors().skip(1) {
        let candidate = ancestor.join("Cargo.toml");
        let Ok(raw) = fs::read_to_string(&candidate) else {
            continue;
        };
        let Ok(table) = raw.parse::<toml::Table>() else {
            continue;
        };
        if table.get("workspace").is_some() {
            return Some(candidate);
        }
    }
    None
}

fn defers(own: &toml::Table) -> bool {
    own.get("lints")
        .and_then(|lints| lints.get("workspace"))
        .and_then(toml::Value::as_bool)
        == Some(true)
}

fn root_manifest_has_lints(root: &Path) -> Result<bool> {
    let raw = fs::read_to_string(root).with_context(|| format!("read {}", root.display()))?;
    let table: toml::Table = raw
        .parse()
        .with_context(|| format!("parse {}", root.display()))?;
    Ok(table
        .get("workspace")
        .and_then(|workspace| workspace.get("lints"))
        .is_some())
}

/// The merge itself: missing rows only, appended to each table.
fn merge_into(
    target: &Path,
    prefix: &str,
    rust: &[strict_lints::TableRow],
    clippy: &[strict_lints::TableRow],
) -> Result<MergeReport> {
    let text = fs::read_to_string(target).with_context(|| format!("read {}", target.display()))?;
    let (after_rust, added_rust, below_rust) =
        merge_table(&text, &format!("[{prefix}lints.rust]"), rust);
    let (after_both, added_clippy, below_clippy) =
        merge_table(&after_rust, &format!("[{prefix}lints.clippy]"), clippy);
    let added = added_rust + added_clippy;
    fs::write(target, &after_both).with_context(|| format!("write {}", target.display()))?;
    Ok(MergeReport {
        target: Some(target.to_path_buf()),
        added,
        below: below_rust.into_iter().chain(below_clippy).collect(),
        workspace: !prefix.is_empty(),
        ..MergeReport::default()
    })
}

/// Adds the missing rows to one table, keeping every existing line as it is.
/// A table that is absent is appended with its rows.
fn merge_table(
    text: &str,
    header: &str,
    rows: &[strict_lints::TableRow],
) -> (String, usize, Vec<String>) {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let Some(start) = lines.iter().position(|line| line.trim() == header) else {
        return append_table(&lines.join("\n"), header, rows);
    };
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, line)| line.trim_start().starts_with('['))
        .map(|(index, _)| index)
        .unwrap_or(lines.len());
    let body: Vec<String> = lines
        .get(start + 1..end)
        .map(<[String]>::to_vec)
        .unwrap_or_default();
    let existing = table_levels(&body);
    let below = below_table(header, rows, &existing);
    let insert_at = start + 1 + last_key_index(&body);
    let missing: Vec<String> = rows
        .iter()
        .filter(|row| !existing.contains_key(&row.key))
        .map(|row| row.line.clone())
        .collect();
    let added = missing.len();
    match missing.is_empty() {
        true => {}
        false => {
            lines.splice(insert_at..insert_at, missing);
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    (out, added, below)
}

/// Rows the manifest already sets below the table's level: the floor fails
/// them, and the message says so.
fn below_table(
    header: &str,
    rows: &[strict_lints::TableRow],
    existing: &BTreeMap<String, String>,
) -> Vec<String> {
    rows.iter()
        .filter_map(|row| {
            let level = existing.get(&row.key)?;
            (!matches!(level.as_str(), "warn" | "deny")).then(|| {
                format!(
                    "[{}] {} = \"{level}\"",
                    header.trim_matches(['[', ']']),
                    row.key
                )
            })
        })
        .collect()
}

/// A table the manifest lacks: a blank line, the header, the rows.
fn append_table(
    text: &str,
    header: &str,
    rows: &[strict_lints::TableRow],
) -> (String, usize, Vec<String>) {
    let mut out = text.to_string();
    let mut block: Vec<String> = Vec::new();
    match out.ends_with('\n') {
        true => {}
        false => {
            if !out.is_empty() {
                out.push('\n');
            }
        }
    }
    if !out.is_empty() {
        block.push(String::new());
    }
    block.push(header.to_string());
    block.extend(rows.iter().map(|row| row.line.clone()));
    out.push_str(&block.join("\n"));
    out.push('\n');
    (out, rows.len(), Vec::new())
}

/// The keys a table body sets, and their level text.
fn table_levels(body: &[String]) -> BTreeMap<String, String> {
    body.iter().filter_map(|line| key_level(line)).collect()
}

/// One `key = level` line of a table body, or `None` for a blank line and a
/// comment.
fn key_level(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (key, rest) = trimmed.split_once('=')?;
    let value = rest.trim();
    let level = match value.starts_with('{') {
        true => inline_level(value),
        false => value.trim_matches('"').to_string(),
    };
    Some((key.trim().to_string(), level))
}

/// The `level` of an inline table value.
fn inline_level(value: &str) -> String {
    let inside = value.trim_matches(['{', '}']);
    inside
        .split(',')
        .filter_map(|entry| entry.split_once('='))
        .find(|(name, _)| name.trim() == "level")
        .map(|(_, level)| level.trim().trim_matches('"').to_string())
        .unwrap_or_default()
}

/// How far into a table body the last key line sits, so new rows land at the
/// end of the keys and before any trailing comment.
fn last_key_index(body: &[String]) -> usize {
    body.iter()
        .rposition(|line| {
            let trimmed = line.trim();
            !trimmed.is_empty() && !trimmed.starts_with('#')
        })
        .map(|index| index + 1)
        .unwrap_or(0)
}

fn read(dir: &Path) -> Result<CrateFacts> {
    let manifest = dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Ok(CrateFacts {
            bare: true,
            ..CrateFacts::default()
        });
    }
    let manifest = manifest
        .canonicalize()
        .with_context(|| format!("resolve {}", manifest.display()))?;
    let json = metadata(&manifest)?;
    let mut facts = from_metadata(&json, &manifest);
    facts.unsafe_lint = lint_level(&manifest, facts.workspace_root.as_deref());
    Ok(facts)
}

fn metadata(manifest: &Path) -> Result<Value> {
    let output = Command::new("cargo")
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(manifest)
        .output()
        .context("spawn cargo metadata")?;
    if !output.status.success() {
        bail!(
            "cargo metadata failed for {}: {}",
            manifest.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    serde_json::from_slice(&output.stdout).map_err(|err| anyhow!("cargo metadata output: {err}"))
}

fn text(package: &Value, key: &str) -> Option<String> {
    package.get(key)?.as_str().map(str::to_string)
}

/// The package whose manifest is `manifest`; for a virtual workspace root,
/// the highest edition and `rust-version` among its members.
fn from_metadata(json: &Value, manifest: &Path) -> CrateFacts {
    let packages = json
        .get("packages")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let own = packages
        .iter()
        .find(|package| package.get("manifest_path").and_then(Value::as_str) == manifest.to_str());
    let workspace_root = json
        .get("workspace_root")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let (name, edition, msrv) = match own {
        Some(package) => (
            text(package, "name"),
            text(package, "edition"),
            text(package, "rust_version"),
        ),
        None => (
            None,
            packages.iter().filter_map(|p| text(p, "edition")).max(),
            packages
                .iter()
                .filter_map(|p| text(p, "rust_version"))
                .max_by_key(|version| version_key(version)),
        ),
    };
    CrateFacts {
        bare: false,
        name,
        edition,
        msrv,
        unsafe_lint: None,
        workspace_root,
    }
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split('.')
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn read_toml(path: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

/// The `unsafe_code` level the lint table of the manifest (or, with
/// `workspace = true`, of the workspace root) sets.
fn lint_level(manifest: &Path, root: Option<&Path>) -> Option<String> {
    let own = read_toml(manifest)?;
    let root_table = root.and_then(|dir| read_toml(&dir.join("Cargo.toml")));
    unsafe_level(&own, root_table.as_ref())
}

fn unsafe_level(own: &toml::Table, root: Option<&toml::Table>) -> Option<String> {
    let lints = own
        .get("lints")
        .or_else(|| own.get("workspace")?.get("lints"))?;
    let lints = if lints.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
        root?.get("workspace")?.get("lints")?
    } else {
        lints
    };
    let lint = lints.get("rust")?.get("unsafe_code")?;
    let level = lint.get("level").unwrap_or(lint);
    level.as_str().map(str::to_string)
}

/// Whether `dir`, or a directory above it, holds a toolchain pin. The walk
/// ends at the first of the workspace root, a directory holding `.git`, or
/// the filesystem root; that last directory is read too. A workspace root
/// fences the walk only when it is above `dir`: a standalone package is its
/// own workspace root and fences nothing. A dangling link counts: it is something at that name.
fn has_toolchain_pin(dir: &Path, root: Option<&Path>) -> bool {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let workspace = root.filter(|root| dir.starts_with(root) && dir != *root);
    for ancestor in dir.ancestors() {
        let pinned = TOOLCHAIN_FILES
            .iter()
            .any(|file| std::fs::symlink_metadata(ancestor.join(file)).is_ok());
        if pinned {
            return true;
        }
        let git_root = std::fs::symlink_metadata(ancestor.join(".git")).is_ok();
        if git_root || workspace == Some(ancestor) {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn plan_for(dir: &Path, name_flag: Option<&str>, dir_name: &str) -> Result<Plan> {
        plan(&Request {
            dir,
            name_flag,
            dir_name,
            lock_rustc: "1.99.1",
            laws: false,
        })
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tops-meta-{tag}-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("mkdir");
        dir.canonicalize().expect("canonical")
    }

    fn table(raw: &str) -> toml::Table {
        raw.parse().expect("toml")
    }

    #[test]
    fn a_package_gives_its_own_name_edition_and_rust_version() {
        let manifest = Path::new("/w/a/Cargo.toml");
        let json = json!({"workspace_root": "/w", "packages": [
            {"name": "b", "edition": "2024", "rust_version": "1.99", "manifest_path": "/w/b/Cargo.toml"},
            {"name": "a", "edition": "2021", "rust_version": "1.95", "manifest_path": "/w/a/Cargo.toml"},
        ]});
        let facts = from_metadata(&json, manifest);
        assert_eq!(facts.name.as_deref(), Some("a"));
        assert_eq!(facts.edition.as_deref(), Some("2021"));
        assert_eq!(facts.msrv.as_deref(), Some("1.95"));
        assert_eq!(facts.workspace_root, Some(PathBuf::from("/w")));
    }

    #[test]
    fn a_virtual_root_takes_the_highest_member_values() {
        let json = json!({"workspace_root": "/w", "packages": [
            {"name": "b", "edition": "2024", "rust_version": "1.10", "manifest_path": "/w/b/Cargo.toml"},
            {"name": "a", "edition": "2021", "rust_version": "1.9", "manifest_path": "/w/a/Cargo.toml"},
            {"name": "c", "edition": "2021", "rust_version": null, "manifest_path": "/w/c/Cargo.toml"},
        ]});
        let facts = from_metadata(&json, Path::new("/w/Cargo.toml"));
        assert_eq!(facts.name, None);
        assert_eq!(facts.edition.as_deref(), Some("2024"));
        assert_eq!(facts.msrv.as_deref(), Some("1.10"), "1.10 is above 1.9");
    }

    #[test]
    fn metadata_with_no_packages_gives_nothing() {
        let facts = from_metadata(&json!({}), Path::new("/w/Cargo.toml"));
        assert_eq!(facts, CrateFacts::default());
    }

    #[test]
    fn the_lint_table_decides_forbid() {
        let own = |level: &str| {
            table(&format!(
                "[package]\nname = \"x\"\n[lints.rust]\nunsafe_code = {level}\n"
            ))
        };
        for (level, want) in [
            ("\"forbid\"", Some("forbid")),
            ("{ level = \"forbid\", priority = 1 }", Some("forbid")),
            ("\"deny\"", Some("deny")),
        ] {
            assert_eq!(unsafe_level(&own(level), None).as_deref(), want, "{level}");
        }
        assert_eq!(
            unsafe_level(&table("[package]\nname = \"x\"\n"), None),
            None
        );
        assert_eq!(
            unsafe_level(&table("[lints.clippy]\nfoo = \"warn\"\n"), None),
            None
        );
    }

    #[test]
    fn workspace_lints_are_read_from_the_root_or_the_virtual_manifest() {
        let root = table(
            "[workspace]\nmembers = [\"m\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
        );
        let member = table("[package]\nname = \"m\"\n[lints]\nworkspace = true\n");
        assert_eq!(
            unsafe_level(&member, Some(&root)).as_deref(),
            Some("forbid")
        );
        assert_eq!(unsafe_level(&member, None), None, "no root, no table");
        assert_eq!(unsafe_level(&root, Some(&root)).as_deref(), Some("forbid"));
        let plain = table("[workspace]\nmembers = []\n");
        assert_eq!(unsafe_level(&member, Some(&plain)), None);
    }

    #[test]
    fn a_pin_in_the_crate_or_a_parent_below_the_root_counts() {
        let root = scratch("pin");
        let krate = root.join("crates/k");
        fs::create_dir_all(&krate).expect("mkdir");
        assert!(!has_toolchain_pin(&krate, Some(&root)));
        fs::write(root.join("rust-toolchain"), "1.95\n").expect("write");
        assert!(has_toolchain_pin(&krate, Some(&root)), "pin at the root");
        fs::remove_file(root.join("rust-toolchain")).expect("rm");
        fs::write(root.join("crates/rust-toolchain.toml"), "").expect("write");
        assert!(has_toolchain_pin(&krate, Some(&root)), "pin in between");
        fs::remove_file(root.join("crates/rust-toolchain.toml")).expect("rm");
        fs::write(krate.join("rust-toolchain.toml"), "").expect("write");
        assert!(has_toolchain_pin(&krate, Some(&root)), "pin in the crate");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_pin_above_the_workspace_root_is_not_looked_for() {
        let outer = scratch("above");
        let root = outer.join("ws");
        let krate = root.join("k");
        fs::create_dir_all(&krate).expect("mkdir");
        fs::write(outer.join("rust-toolchain.toml"), "").expect("write");
        assert!(!has_toolchain_pin(&krate, Some(&root)));
        fs::remove_dir_all(&outer).ok();
    }

    #[test]
    fn without_a_workspace_root_the_walk_goes_to_the_git_root() {
        let outer = scratch("gitroot");
        let deep = outer.join("a/b");
        fs::create_dir_all(&deep).expect("mkdir");
        fs::create_dir_all(outer.join(".git")).expect("git");
        assert!(!has_toolchain_pin(&deep, None), "no pin yet");
        fs::write(outer.join("rust-toolchain.toml"), "").expect("write");
        assert!(has_toolchain_pin(&deep, None), "pin two levels up");
        assert!(
            has_toolchain_pin(&deep, Some(&outer.join("elsewhere"))),
            "a root that is not above the crate does not stop the walk"
        );
        assert!(
            has_toolchain_pin(&deep, Some(&deep)),
            "a standalone package is its own root and fences nothing"
        );
        fs::remove_dir_all(&outer).ok();
    }

    #[test]
    fn the_git_root_stops_the_walk_and_is_itself_read() {
        let outer = scratch("gitstop");
        let repo = outer.join("repo");
        let deep = repo.join("a/b");
        fs::create_dir_all(&deep).expect("mkdir");
        fs::create_dir_all(repo.join(".git")).expect("git");
        fs::write(outer.join("rust-toolchain.toml"), "").expect("write");
        assert!(!has_toolchain_pin(&deep, None), "pin above the git root");
        fs::write(repo.join("rust-toolchain"), "").expect("write");
        assert!(has_toolchain_pin(&deep, None), "pin at the git root");
        fs::remove_dir_all(&outer).ok();
    }

    #[test]
    fn the_workspace_root_stops_the_walk_before_the_git_root() {
        let outer = scratch("wsfirst");
        let root = outer.join("ws");
        let krate = root.join("k");
        fs::create_dir_all(&krate).expect("mkdir");
        fs::create_dir_all(outer.join(".git")).expect("git");
        fs::write(outer.join("rust-toolchain.toml"), "").expect("write");
        assert!(!has_toolchain_pin(&krate, Some(&root)));
        fs::remove_dir_all(&outer).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_pin_link_still_counts() {
        let root = scratch("dangling");
        std::os::unix::fs::symlink("nowhere", root.join("rust-toolchain.toml")).expect("link");
        assert!(has_toolchain_pin(&root, None));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_bare_directory_defaults_every_field_and_says_so() {
        let dir = scratch("bare");
        let plan = plan_for(&dir, None, "bare").expect("plan");
        assert_eq!(plan.name, "bare");
        assert_eq!(plan.settings.edition, None);
        assert_eq!(plan.settings.msrv.as_deref(), Some("1.99.1"));
        assert!(plan.write_toolchain);
        let mut notes = plan.notes.iter();
        assert!(notes
            .next()
            .is_some_and(|n| n.contains("crate.name bare") && n.contains("no Cargo.toml here")));
        assert!(notes
            .next()
            .is_some_and(|n| n.contains("crate.edition 2024")));
        assert!(notes
            .next()
            .is_some_and(|n| n.contains("crate.msrv 1.99.1")));
        assert!(notes.next().is_none());
        let named = super::plan(&Request {
            dir: &dir,
            name_flag: Some("given"),
            dir_name: "bare",
            lock_rustc: "1.99.1",
            laws: true,
        })
        .expect("plan");
        assert_eq!(named.name, "given");
        assert!(named.settings.laws);
        assert_eq!(named.notes.len(), 2, "--name needs no note");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_manifest_with_no_package_says_so_in_the_name_note() {
        let dir = scratch("virtual");
        fs::create_dir_all(dir.join("m/src")).expect("mkdir");
        fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"m\"]\nresolver = \"2\"\n",
        )
        .expect("write");
        fs::write(
            dir.join("m/Cargo.toml"),
            "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n",
        )
        .expect("write");
        fs::write(dir.join("m/src/lib.rs"), "").expect("write");
        let plan = plan_for(&dir, None, "ws").expect("plan");
        assert_eq!(plan.name, "ws");
        assert_eq!(plan.settings.edition.as_deref(), Some("2021"));
        assert_eq!(plan.settings.msrv.as_deref(), Some("1.95"));
        assert_eq!(plan.notes.len(), 1, "{:?}", plan.notes);
        assert!(plan
            .notes
            .iter()
            .all(|n| n.contains("Cargo.toml has no package")));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_crate_with_a_rust_version_needs_no_note() {
        let dir = scratch("krate");
        fs::create_dir_all(dir.join("src")).expect("mkdir");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"krate\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n[lints.rust]\nunsafe_code = \"forbid\"\n",
        )
        .expect("write");
        fs::write(dir.join("src/lib.rs"), "").expect("write");
        let plan = plan_for(&dir, None, "other").expect("plan");
        assert_eq!(plan.name, "krate");
        assert_eq!(plan.settings.edition.as_deref(), Some("2021"));
        assert_eq!(plan.settings.msrv.as_deref(), Some("1.95"));
        assert_eq!(plan.settings.unsafe_lint.as_deref(), Some("forbid"));
        assert!(plan.notes.is_empty(), "{:?}", plan.notes);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_crate_without_rust_version_takes_the_lock_rustc_and_says_so() {
        let dir = scratch("norv");
        fs::create_dir_all(dir.join("src")).expect("mkdir");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"norv\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        .expect("write");
        fs::write(dir.join("src/lib.rs"), "").expect("write");
        let plan = plan_for(&dir, None, "norv").expect("plan");
        assert_eq!(plan.settings.msrv.as_deref(), Some("1.99.1"));
        assert_eq!(plan.settings.unsafe_lint, None);
        assert_eq!(plan.notes.len(), 1, "{:?}", plan.notes);
        assert!(plan.notes.iter().all(|n| n.contains("no rust-version")));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_edition_the_schema_lacks_is_refused() {
        let dir = scratch("e2018");
        fs::create_dir_all(dir.join("src")).expect("mkdir");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"old\"\nversion = \"0.0.0\"\nedition = \"2018\"\n",
        )
        .expect("write");
        fs::write(dir.join("src/lib.rs"), "").expect("write");
        let err = plan_for(&dir, None, "old").expect_err("2018");
        assert!(err.to_string().contains("edition 2018"), "{err}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_broken_manifest_is_an_error_not_a_default() {
        let dir = scratch("broken");
        fs::write(dir.join("Cargo.toml"), "not toml [").expect("write");
        let err = plan_for(&dir, None, "broken").expect_err("broken");
        assert!(err.to_string().contains("cargo metadata failed"), "{err}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_unsafe_policy_follows_p0_r7_one_row_per_case() {
        let kernel = Some("required-kernel");
        let rows = [
            // (lint level, class policy) -> (policy, note)
            ((Some("forbid"), None), ("forbid", false)),
            ((Some("forbid"), kernel), ("forbid", false)),
            ((Some("deny"), kernel), ("required-kernel", true)),
            ((Some("deny"), None), ("forbid", true)),
            ((None, kernel), ("required-kernel", true)),
            ((None, None), ("forbid", true)),
        ];
        for ((lint, class), (policy, note)) in rows {
            let want = UnsafeChoice {
                policy: policy.to_string(),
                note,
            };
            assert_eq!(
                resolve_unsafe_policy(lint, class),
                want,
                "{lint:?} {class:?}"
            );
        }
    }

    #[test]
    fn the_unsafe_note_is_printed_only_without_a_forbid_lint() {
        let mut settings = Settings::default();
        let note = unsafe_note(&settings, "forbid").expect("note");
        assert!(note.contains("unsafe_policy forbid"), "{note}");
        settings.unsafe_lint = Some("forbid".to_string());
        assert_eq!(unsafe_note(&settings, "forbid"), None);
    }

    #[test]
    fn the_unsafe_note_says_why_the_policy_stands() {
        let mut settings = Settings::default();
        let note = unsafe_note(&settings, "required-kernel").expect("note");
        assert_eq!(
            note,
            "note: unsafe_policy required-kernel stands: the lint table has no unsafe_code entry, so the class policy (or forbid) applies"
        );
        settings.unsafe_lint = Some("deny".to_string());
        let note = unsafe_note(&settings, "forbid").expect("note");
        assert!(
            note.contains("sets unsafe_code = \"deny\", not forbid"),
            "{note}"
        );
    }

    /// A crate at `dir` with `manifest`, for the merge tests.
    fn merged(tag: &str, manifest: &str) -> (PathBuf, super::MergeReport) {
        let dir =
            std::env::temp_dir().join(format!("cargo-tops-merge-{tag}-{}", std::process::id()));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("Cargo.toml"), manifest).expect("manifest");
        let report = super::merge_strict_lints(&dir, "library-core").expect("merge");
        (dir, report)
    }

    #[test]
    fn the_merge_adds_missing_rows_and_never_rewrites_a_present_one() {
        let manifest = "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n# my table\n[lints.clippy]\nunwrap_used = \"allow\"  # deliberate\ntodo = \"deny\"\n\n[profile.release]\nlto = true\n";
        let (dir, report) = merged("add", manifest);
        let text = fs::read_to_string(dir.join("Cargo.toml")).expect("read");
        assert!(report.added > 0, "{report:?}");
        for kept in [
            "# my table\n[lints.clippy]\nunwrap_used = \"allow\"  # deliberate\ntodo = \"deny\"",
            "[profile.release]\nlto = true",
        ] {
            assert!(text.contains(kept), "{kept:?} missing from\n{text}");
        }
        let clippy = text.split("[lints.clippy]").nth(1).expect("clippy");
        let body = clippy.split("[profile.release]").next().expect("body");
        assert!(body.contains("indexing_slicing = \"warn\""), "{body}");
        assert!(!body.contains("unwrap_used = \"warn\""), "{body}");
        assert!(
            report.below.iter().any(|line| line.contains("unwrap_used")),
            "{report:?}"
        );
        let (_, again) = merged("add", &text);
        assert_eq!(again.added, 0, "a second merge adds nothing");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_merge_appends_a_table_the_manifest_lacks() {
        let manifest = "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";
        let (dir, report) = merged("append", manifest);
        let text = fs::read_to_string(dir.join("Cargo.toml")).expect("read");
        assert!(text.starts_with(manifest), "{text}");
        assert!(
            text.contains("[lints.rust]\nunsafe_op_in_unsafe_fn"),
            "{text}"
        );
        assert!(
            text.contains("[lints.clippy]\nall = { level = \"warn\""),
            "{text}"
        );
        assert!(report.below.is_empty(), "{report:?}");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_workspace_root_takes_the_table_under_workspace_lints() {
        let manifest = "[workspace]\nmembers = [\"m\"]\nresolver = \"2\"\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
        let (root, report) = merged("ws-root", manifest);
        let text = fs::read_to_string(root.join("Cargo.toml")).expect("read");
        assert!(report.workspace, "{report:?}");
        assert!(
            text.contains(
                "[workspace.lints.rust]\nunsafe_code = \"forbid\"\nunsafe_op_in_unsafe_fn"
            ),
            "{text}"
        );
        assert!(text.contains("[workspace.lints.clippy]\n"), "{text}");
        assert!(!text.contains("\n[lints.clippy]"), "{text}");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    /// A workspace with a member that may defer, written at `root`.
    fn workspace_fixture(root: &Path, root_table: &str, member: &str) {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(root);
        fs::create_dir_all(root.join("m/src")).expect("src");
        fs::write(
            root.join("Cargo.toml"),
            format!("[workspace]\nmembers = [\"m\"]\nresolver = \"2\"\n{root_table}"),
        )
        .expect("root");
        fs::write(root.join("m/Cargo.toml"), member).expect("member");
    }

    fn member_manifest() -> String {
        "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n".to_string()
    }

    #[test]
    fn a_member_of_a_root_without_a_table_is_told_the_line() {
        let root = std::env::temp_dir().join(format!("cargo-tops-merge-ws-{}", std::process::id()));
        workspace_fixture(&root, "", &member_manifest());
        let member = root.join("m");
        let report = super::merge_strict_lints(&member, "library-core").expect("merge");
        assert_eq!(
            report.wanted_line.as_deref(),
            Some("[lints] workspace = true")
        );
        assert!(!fs::read_to_string(member.join("Cargo.toml"))
            .expect("read")
            .contains("lints"));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_deferring_member_merges_into_the_root_table() {
        let root =
            std::env::temp_dir().join(format!("cargo-tops-merge-wsr-{}", std::process::id()));
        workspace_fixture(
            &root,
            "\n[workspace.lints.clippy]\nunwrap_used = \"warn\"\n",
            &format!("{}[lints]\nworkspace = true\n", member_manifest()),
        );
        let member = root.join("m");
        let report = super::merge_strict_lints(&member, "library-core").expect("merge");
        assert!(report.added > 0, "{report:?}");
        assert!(report.workspace, "{report:?}");
        let root_text = fs::read_to_string(root.join("Cargo.toml")).expect("read");
        assert!(
            root_text.contains("[workspace.lints.clippy]\nunwrap_used = \"warn\"\n"),
            "{root_text}"
        );
        assert!(
            root_text.contains("indexing_slicing = \"warn\""),
            "{root_text}"
        );
        let member_text = fs::read_to_string(member.join("Cargo.toml")).expect("read");
        assert!(!member_text.contains("indexing_slicing"), "{member_text}");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_binary_class_drops_the_lib_rows() {
        let dir = std::env::temp_dir().join(format!("cargo-tops-merge-bin-{}", std::process::id()));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"b\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .expect("manifest");
        super::merge_strict_lints(&dir, "binary-cli").expect("merge");
        let text = fs::read_to_string(dir.join("Cargo.toml")).expect("read");
        assert!(!text.contains("missing_docs"), "{text}");
        assert!(!text.contains("exhaustive_enums"), "{text}");
        assert!(text.contains("unwrap_used = \"warn\""), "{text}");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_directory_with_no_manifest_has_nowhere_to_merge() {
        let dir =
            std::env::temp_dir().join(format!("cargo-tops-merge-bare-{}", std::process::id()));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let report = super::merge_strict_lints(&dir, "library-core").expect("merge");
        assert!(report.bare, "{report:?}");
        assert!(!dir.join("Cargo.toml").exists());
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
    }

    /// A report with the parts a note reads.
    fn report(target: Option<&str>, added: usize) -> super::MergeReport {
        super::MergeReport {
            target: target.map(PathBuf::from),
            added,
            workspace: true,
            ..super::MergeReport::default()
        }
    }

    #[test]
    fn the_notes_name_what_changed_and_nothing_else() {
        assert!(
            report(Some("Cargo.toml"), 0).notes().is_empty(),
            "a no-op prints nothing"
        );
        let gained = report(Some("Cargo.toml"), 3).notes();
        assert_eq!(gained.len(), 1, "{gained:?}");
        let first = gained.first().expect("one note");
        assert!(first.contains("gained 3 strict lint row(s)"), "{gained:?}");
        assert!(first.contains("[workspace.lints]"), "{gained:?}");
        let bare = super::MergeReport {
            bare: true,
            ..super::MergeReport::default()
        };
        assert!(bare
            .notes()
            .first()
            .is_some_and(|note| note.contains("no Cargo.toml here")));
    }

    #[test]
    fn the_notes_list_a_key_below_the_table_and_the_wanted_line() {
        let below = super::MergeReport {
            below: vec!["[lints.clippy] unwrap_used = \"allow\"".into()],
            wanted_line: Some("[lints] workspace = true".into()),
            ..super::MergeReport::default()
        };
        let notes = below.notes();
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(
            notes
                .first()
                .is_some_and(|note| note.contains("below the strict table")),
            "{notes:?}"
        );
        assert!(
            notes
                .get(1)
                .is_some_and(|note| note.contains("[lints] workspace = true")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_complete_table_is_left_exactly_as_it_was() {
        let text = "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lints.clippy]\nall = { level = \"warn\", priority = -1 }\nunwrap_used = \"warn\"\n\n";
        let (dir, first) = merged("idem", text);
        assert!(first.added > 0, "{first:?}");
        let once = fs::read_to_string(dir.join("Cargo.toml")).expect("read");
        let (_, second) = merged("idem", &once);
        assert_eq!(second.added, 0, "{second:?}");
        assert_eq!(
            once,
            fs::read_to_string(dir.join("Cargo.toml")).expect("read")
        );
        assert!(
            once.contains("[lints.clippy]\nall = { level = \"warn\", priority = -1 }\nunwrap_used = \"warn\"\n"),
            "{once}"
        );
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_comment_inside_a_table_is_not_a_key() {
        let text = "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lints.clippy]\n# unwrap_used = \"allow\"\n\n";
        let (dir, report) = merged("comment", text);
        assert!(
            report.below.is_empty(),
            "a commented-out row is not a level: {report:?}"
        );
        let body = vec![
            String::new(),
            "# unwrap_used = \"allow\"".to_string(),
            "unwrap_used = \"allow\"".to_string(),
        ];
        let levels = super::table_levels(&body);
        assert_eq!(levels.len(), 1, "{levels:?}");
        assert_eq!(levels.get("unwrap_used").map(String::as_str), Some("allow"));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_inline_level_is_read_and_a_plain_value_too() {
        assert_eq!(
            super::inline_level("{ level = \"warn\", priority = -1 }"),
            "warn"
        );
        assert_eq!(super::inline_level("{ priority = -1 }"), "");
        let body = vec![
            "all = { level = \"warn\", priority = -1 }".to_string(),
            "unwrap_used = \"allow\"".to_string(),
        ];
        let levels = super::table_levels(&body);
        assert_eq!(levels.get("all").map(String::as_str), Some("warn"));
        assert_eq!(levels.get("unwrap_used").map(String::as_str), Some("allow"));
    }

    #[test]
    fn new_rows_land_after_the_last_key_and_before_a_trailing_blank() {
        let text = "[lints.clippy]\nunwrap_used = \"allow\"\n\n[profile.release]\nlto = true\n";
        let rows = vec![strict_lints::TableRow {
            key: "todo".into(),
            line: "todo = \"warn\"".into(),
            level: "warn".into(),
        }];
        let (merged_text, added, below) = super::merge_table(text, "[lints.clippy]", &rows);
        assert_eq!(added, 1, "{merged_text}");
        assert!(below.is_empty(), "{below:?}");
        assert!(
            merged_text.contains("unwrap_used = \"allow\"\ntodo = \"warn\"\n\n[profile.release]"),
            "{merged_text}"
        );
    }

    #[test]
    fn an_absent_table_is_appended_once_with_its_blank_line() {
        let rows = vec![strict_lints::TableRow {
            key: "todo".into(),
            line: "todo = \"warn\"".into(),
            level: "warn".into(),
        }];
        let (appended, added, _) =
            super::append_table("[package]\nname = \"m\"\n", "[lints.clippy]", &rows);
        assert_eq!(added, 1);
        assert_eq!(
            appended,
            "[package]\nname = \"m\"\n\n[lints.clippy]\ntodo = \"warn\"\n"
        );
        let (empty, _, _) = super::append_table("", "[lints.clippy]", &rows);
        assert_eq!(empty, "[lints.clippy]\ntodo = \"warn\"\n");
    }

    #[test]
    fn a_member_of_a_root_with_the_table_defers_to_it() {
        let root =
            std::env::temp_dir().join(format!("cargo-tops-merge-defer-{}", std::process::id()));
        workspace_fixture(
            &root,
            "\n[workspace.lints.clippy]\nunwrap_used = \"warn\"\n",
            &member_manifest(),
        );
        let member = root.join("m");
        let report = super::merge_strict_lints(&member, "library-core").expect("merge");
        assert!(report.workspace, "{report:?}");
        assert!(report.added > 0, "the root gained rows: {report:?}");
        assert!(
            report
                .notes()
                .iter()
                .any(|note| note.contains("gained ") && note.contains("[workspace.lints]")),
            "{report:?}"
        );
        assert!(
            report.target.as_deref() == Some(root.join("Cargo.toml").as_path()),
            "{report:?}"
        );
        let member_text = fs::read_to_string(member.join("Cargo.toml")).expect("read");
        assert!(
            member_text.contains("[lints]\nworkspace = true"),
            "{member_text}"
        );
        assert!(!member_text.contains("indexing_slicing"), "{member_text}");
        let root_text = fs::read_to_string(root.join("Cargo.toml")).expect("read");
        assert!(
            root_text.contains("indexing_slicing = \"warn\""),
            "{root_text}"
        );
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_deferring_run_adds_and_writes_nothing() {
        let root =
            std::env::temp_dir().join(format!("cargo-tops-merge-defer2-{}", std::process::id()));
        workspace_fixture(
            &root,
            "\n[workspace.lints.clippy]\nunwrap_used = \"warn\"\n",
            &member_manifest(),
        );
        let member = root.join("m");
        super::merge_strict_lints(&member, "library-core").expect("merge");
        let member_text = fs::read_to_string(member.join("Cargo.toml")).expect("read");
        let root_text = fs::read_to_string(root.join("Cargo.toml")).expect("read");
        let again = super::merge_strict_lints(&member, "library-core").expect("merge");
        assert_eq!(again.added, 0, "{again:?}");
        assert_eq!(
            member_text,
            fs::read_to_string(member.join("Cargo.toml")).expect("read")
        );
        assert_eq!(
            root_text,
            fs::read_to_string(root.join("Cargo.toml")).expect("read")
        );
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_member_that_owns_lint_tables_does_not_defer() {
        let root =
            std::env::temp_dir().join(format!("cargo-tops-merge-own-{}", std::process::id()));
        workspace_fixture(
            &root,
            "\n[workspace.lints.clippy]\nunwrap_used = \"warn\"\n",
            &format!("{}[lints.clippy]\ntodo = \"warn\"\n", member_manifest()),
        );
        let member = root.join("m");
        let report = super::merge_strict_lints(&member, "library-core").expect("merge");
        assert!(
            !report.workspace,
            "an owner keeps its own table: {report:?}"
        );
        assert_eq!(
            report.target.as_deref(),
            Some(member.join("Cargo.toml").as_path()),
            "{report:?}"
        );
        let member_text = fs::read_to_string(member.join("Cargo.toml")).expect("read");
        assert!(
            member_text.contains("indexing_slicing = \"warn\""),
            "{member_text}"
        );
        assert!(!member_text.contains("workspace = true"), "{member_text}");
        let root_text = fs::read_to_string(root.join("Cargo.toml")).expect("read");
        assert!(!root_text.contains("indexing_slicing"), "{root_text}");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_member_with_a_lints_table_gains_the_workspace_key() {
        let text = "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lints]\n";
        let updated = super::add_workspace_key(text);
        assert_eq!(
            updated,
            "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lints]\nworkspace = true\n"
        );
        assert_eq!(super::add_workspace_key(&updated), updated, "already there");
        assert_eq!(super::add_workspace_key("no table\n"), "no table\n");
        let own: toml::Table = "[lints]\nworkspace = true\n".parse().expect("table");
        assert!(!super::can_defer(&own));
        let empty: toml::Table = "[lints]\n".parse().expect("table");
        assert!(super::can_defer(&empty));
        let none: toml::Table = "[package]\nname = \"m\"\n".parse().expect("table");
        assert!(super::can_defer(&none));
    }

    #[test]
    fn the_lock_rustc_is_the_tools_entry() {
        assert_eq!(
            lock_rustc("[tools]\nrustc = \"1.95.0\"\n").as_deref(),
            Some("1.95.0")
        );
        assert_eq!(lock_rustc("[tools]\n"), None);
        assert_eq!(lock_rustc("not toml ["), None);
    }
}
