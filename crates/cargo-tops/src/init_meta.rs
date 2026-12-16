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
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::TopsConfig;
use crate::{facts, profiles, strict_lints};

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

/// What the strict-table merge did, for `init` to print.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MergeReport {
    /// The crate has no manifest to carry a table.
    pub(crate) bare: bool,
    /// One stdout line per outcome: what was added, and what the floor will
    /// still fail.
    pub(crate) notes: Vec<String>,
}

/// Merges the class-filtered `tops-strict` table into the manifest that owns
/// it, and reports what the floor makes of the result.
///
/// The manifest is edited as TOML (`toml_edit`), so every legal spelling of a
/// lints table is found — spaced, dotted, inline, quoted or with a header
/// comment — an existing key is never rewritten, and the file's comments and
/// line endings survive. The merged text is re-parsed before it is written; a
/// manifest that would not parse, or a table that cannot be merged into, is
/// refused with nothing written.
/// The merge, computed and validated but not written: `init` knows every byte
/// it will write before it writes any of them.
pub(crate) struct PlannedMerge {
    report: MergeReport,
    write: Option<(PathBuf, String)>,
}

impl PlannedMerge {
    /// What the merge has to say before the floor is asked.
    pub(crate) fn report(&self) -> &MergeReport {
        &self.report
    }

    /// The manifest's merged bytes, when the merge changes them. `init` writes
    /// them with the rest of the files, so a refusal anywhere writes nothing.
    pub(crate) fn into_write(self) -> Option<(PathBuf, String)> {
        self.write
    }
}

/// Computes the merge and re-parses the result, so a manifest that cannot be
/// merged into is refused here, before the first file of `init` is written.
pub(crate) fn plan_merge(dir: &Path, class: &str) -> Result<PlannedMerge> {
    let manifest = dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Ok(PlannedMerge {
            write: None,
            report: MergeReport {
                bare: true,
                notes: vec![
                    "note: no Cargo.toml here, so the strict lint table has nowhere to go; add it to the crate manifest when one exists".into(),
                ],
            },
        });
    }
    let text =
        fs::read_to_string(&manifest).with_context(|| format!("read {}", manifest.display()))?;
    let mut document = parse_manifest(&manifest, &text)?;
    let rows = strict_lints::table_rows(profiles::TOPS_STRICT, class_of(class));
    let plan = placement(dir, &document)?;
    let mut notes = Vec::new();
    let added = apply(&mut document, &plan, &rows, &mut notes)?;
    let merged = keep_bom(&text, keep_line_endings(&text, document.to_string()));
    refuse_invalid(&manifest, &merged)?;
    let gained = gained_note(&manifest, added, &plan);
    notes.retain(|note| !note.is_empty());
    notes.insert(0, gained);
    notes.retain(|note| !note.is_empty());
    notes.extend(root_note(dir, &plan));
    let write = match merged != text {
        true => Some((manifest, merged)),
        false => None,
    };
    Ok(PlannedMerge {
        report: MergeReport { bare: false, notes },
        write,
    })
}

/// Where a member's manifest keeps its lints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemberLints {
    /// `[lints] workspace = true`.
    Defers,
    /// A `[lints]` table of its own.
    Own,
    /// No `[lints]` at all.
    Without,
}

pub(crate) fn member_lints(manifest: &Path) -> Result<MemberLints> {
    let document = read_document(manifest)?;
    let Some(lints) = document
        .get("lints")
        .and_then(toml_edit::Item::as_table_like)
    else {
        return Ok(MemberLints::Without);
    };
    let defers = lints.get("workspace").and_then(toml_edit::Item::as_bool) == Some(true);
    Ok(if defers {
        MemberLints::Defers
    } else {
        MemberLints::Own
    })
}

/// `manifest` with the strict rows of `class` added to its own `[lints]`:
/// `None` when it holds them all.
pub(crate) fn merge_own_table(manifest: &Path, class: &str) -> Result<Option<String>> {
    let rows = strict_lints::table_rows(profiles::TOPS_STRICT, class_of(class));
    edited(manifest, |document| {
        merge_into(document, "", &rows).map(|_| ())
    })
}

/// `manifest` with `[lints] workspace = true`.
pub(crate) fn defer_to_workspace(manifest: &Path) -> Result<Option<String>> {
    edited(manifest, ensure_deferral)
}

/// `manifest` as `edit` leaves it, checked as [`plan_merge`] checks a merge.
fn edited(
    manifest: &Path,
    edit: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<()>,
) -> Result<Option<String>> {
    let text =
        fs::read_to_string(manifest).with_context(|| format!("read {}", manifest.display()))?;
    let mut document = parse_manifest(manifest, &text)?;
    edit(&mut document)?;
    let merged = keep_bom(&text, keep_line_endings(&text, document.to_string()));
    refuse_invalid(manifest, &merged)?;
    Ok((merged != text).then_some(merged))
}

/// What the floor makes of the manifest on disk, for the merge's notes. A
/// directory with no manifest carries no table, so the floor has nothing to
/// read there.
pub(crate) fn floor_notes(dir: &Path, cfg: &TopsConfig) -> Vec<String> {
    if !dir.join("Cargo.toml").is_file() {
        return Vec::new();
    }
    facts::strict_lint_floor_problems(dir, cfg)
        .into_iter()
        .map(|problem| format!("note: the floor will fail this until it is fixed: {problem}"))
        .collect()
}

/// The class filter as the table reader wants it.
fn class_of(class: &str) -> strict_lints::ClassLints {
    match profiles::library_only(class) {
        true => strict_lints::ClassLints::Library,
        false => strict_lints::ClassLints::Application,
    }
}

fn parse_manifest(manifest: &Path, text: &str) -> Result<toml_edit::DocumentMut> {
    text.parse().map_err(|err| {
        anyhow!(
            "refusing to merge into {}: it is not valid TOML ({err})",
            manifest.display()
        )
    })
}

/// Writes the new rows where the placement says, and notes what it cannot do.
fn apply(
    document: &mut toml_edit::DocumentMut,
    plan: &Placement,
    rows: &[strict_lints::TableRow],
    notes: &mut Vec<String>,
) -> Result<usize> {
    match plan {
        Placement::Own { prefix } => own_table(document, prefix, rows),
        Placement::Member { defer: true } => deferring_member(document),
        Placement::Member { defer: false } => merge_into(document, "", rows),
        Placement::Tell { line } => {
            notes.push(tell_line(line));
            Ok(0)
        }
    }
}

/// The crate owns the table: a root that is also a package takes it and
/// defers to it, and a package owns its own.
fn own_table(
    document: &mut toml_edit::DocumentMut,
    prefix: &str,
    rows: &[strict_lints::TableRow],
) -> Result<usize> {
    let added = merge_into(document, prefix, rows)?;
    merge_own_deferral(document, prefix)?;
    Ok(added)
}

/// A root that is also a package takes its own table and defers to it.
fn merge_own_deferral(document: &mut toml_edit::DocumentMut, prefix: &str) -> Result<()> {
    let package = document.get("package").is_some();
    match prefix == "workspace." && package {
        true => ensure_deferral(document),
        false => Ok(()),
    }
}

/// A member of a root with the table adds the one line cargo needs.
fn deferring_member(document: &mut toml_edit::DocumentMut) -> Result<usize> {
    ensure_deferral(document)?;
    Ok(0)
}

fn tell_line(line: &str) -> String {
    format!(
        "note: this crate is a workspace member of a root with no strict table; run `init` in the root first, then add `{line}` to this crate's Cargo.toml, or rerun `init` here"
    )
}

fn gained_note(manifest: &Path, added: usize, plan: &Placement) -> String {
    match added {
        0 => String::new(),
        added => format!(
            "note: {} gained {added} strict lint row(s) in [{}lints]",
            manifest.display(),
            match plan {
                Placement::Own { prefix } if *prefix == "workspace." => "workspace.",
                _ => "",
            }
        ),
    }
}

/// The merged text must still be TOML cargo can read.
fn refuse_invalid(manifest: &Path, merged: &str) -> Result<()> {
    merged
        .strip_prefix('\u{feff}')
        .unwrap_or(merged)
        .parse::<toml::Table>()
        .map_err(|err| {
            anyhow!(
                "refusing to write {}: the merged manifest would not parse ({err})",
                manifest.display()
            )
        })?;
    Ok(())
}

/// Where the rows go for this crate.
#[derive(Debug, PartialEq, Eq)]
enum Placement {
    /// This crate owns the manifest that carries the table.
    Own { prefix: &'static str },
    /// A workspace member: it defers, or owns its own tables.
    Member { defer: bool },
    /// A member of a root without a table: the line to add, nothing written.
    Tell { line: &'static str },
}

/// Decides the placement from cargo's own view of the workspace, so an
/// excluded crate, a symlinked member and a root that is also a package all
/// land where cargo puts them.
fn placement(dir: &Path, document: &toml_edit::DocumentMut) -> Result<Placement> {
    let own = instance_path(dir)?;
    let facts = read(dir)?;
    let member = matches!(&facts.workspace_root, Some(root) if root != &own);
    if !member {
        let is_workspace = document.get("workspace").is_some();
        return Ok(Placement::Own {
            prefix: if is_workspace { "workspace." } else { "" },
        });
    }
    let root = facts
        .workspace_root
        .ok_or_else(|| anyhow!("{} is a member but cargo named no root", dir.display()))?;
    let root_document = read_document(&root.join("Cargo.toml"))?;
    let root_has_table = root_document
        .get("workspace")
        .and_then(toml_edit::Item::as_table)
        .and_then(|workspace| workspace.get("lints"))
        .is_some();
    match root_has_table {
        false => Ok(Placement::Tell {
            line: "[lints] workspace = true",
        }),
        true => Ok(Placement::Member {
            defer: owns_no_tables(document),
        }),
    }
}

/// A member can defer only when it has no lint table of its own: cargo refuses
/// `workspace = true` beside one. A member that already defers is complete, so
/// a second `init` adds nothing to it.
fn owns_no_tables(document: &toml_edit::DocumentMut) -> bool {
    document
        .get("lints")
        .and_then(toml_edit::Item::as_table)
        .is_none_or(|lints| lints.is_empty() || defers_only(lints))
}

/// Whether a `[lints]` table holds the defer line and nothing else.
fn defers_only(lints: &toml_edit::Table) -> bool {
    lints.len() == 1
        && lints
            .get("workspace")
            .and_then(toml_edit::Item::as_bool)
            .is_some_and(|workspace| workspace)
}

/// The note a member's run leaves about the root it may not edit.
fn root_note(dir: &Path, plan: &Placement) -> Vec<String> {
    let Ok(facts) = read(dir) else {
        return Vec::new();
    };
    match (&facts.workspace_root, plan) {
        (Some(root), Placement::Member { .. }) => vec![format!(
            "note: the workspace root {} owns the table every member inherits; run `init` there to merge the rows its own class needs",
            root.display()
        )],
        _ => Vec::new(),
    }
}

/// Adds the missing rows of each table, leaving every present key as it is.
fn merge_into(
    document: &mut toml_edit::DocumentMut,
    prefix: &str,
    rows: &[strict_lints::TableRow],
) -> Result<usize> {
    upgrade_clippy_all(document, prefix);
    let mut added = 0;
    for tool in [strict_lints::LintTool::Rust, strict_lints::LintTool::Clippy] {
        let missing: Vec<&strict_lints::TableRow> = rows
            .iter()
            .filter(|row| row.tool == tool)
            .filter(|row| !has_key(document, prefix, tool, &row.key))
            .collect();
        if missing.is_empty() {
            continue;
        }
        let table = table_for(document, prefix, tool.name())?;
        for row in missing {
            table[row.key.as_str()] = row_value(row)?;
            added += 1;
        }
    }
    Ok(added)
}

/// A pre-existing `clippy::all` group gets `priority = -1` so the explicit
/// rows merged beside it do not collide with it in Cargo's lint priority
/// order. Its level is kept, and an explicit priority is left untouched.
fn upgrade_clippy_all(document: &mut toml_edit::DocumentMut, prefix: &str) {
    let Some(table) = existing_table_mut(document, prefix, "clippy") else {
        return;
    };
    let Some(item) = table.get_mut("all") else {
        return;
    };
    let Some(value) = item.as_value_mut() else {
        return;
    };
    let Some(level) = clippy_all_level(value) else {
        return;
    };
    let decor = value.decor().clone();
    let mut inline = toml_edit::InlineTable::new();
    inline.insert("level", toml_edit::Value::from(level));
    inline.insert("priority", toml_edit::Value::from(-1));
    let mut replacement = toml_edit::Value::InlineTable(inline);
    *replacement.decor_mut() = decor;
    *value = replacement;
}

/// The level of a bare or inline `clippy::all` group that needs a priority,
/// or `None` when it already has one or is not a level string.
fn clippy_all_level(value: &toml_edit::Value) -> Option<String> {
    match value {
        toml_edit::Value::String(text) => Some(text.value().clone()),
        toml_edit::Value::InlineTable(inline) if !inline.contains_key("priority") => inline
            .get("level")
            .and_then(toml_edit::Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

/// The named `[lints.<tool>]` table when it is already there, at the root or
/// under `[workspace]`.
fn existing_table_mut<'a>(
    document: &'a mut toml_edit::DocumentMut,
    prefix: &str,
    tool: &str,
) -> Option<&'a mut toml_edit::Table> {
    let scope = match prefix.is_empty() {
        true => Some(document.as_table_mut()),
        false => document
            .get_mut("workspace")
            .and_then(toml_edit::Item::as_table_mut),
    }?;
    let lints = scope.get_mut("lints")?.as_table_mut()?;
    lints.get_mut(tool)?.as_table_mut()
}

fn has_key(
    document: &toml_edit::DocumentMut,
    prefix: &str,
    tool: strict_lints::LintTool,
    key: &str,
) -> bool {
    scope(document, prefix)
        .and_then(|scope| scope.get("lints"))
        .and_then(toml_edit::Item::as_table)
        .and_then(|lints| lints.get(tool.name()))
        .and_then(toml_edit::Item::as_table)
        .is_some_and(|table| table.contains_key(key))
}

/// The `[lints]` scope of a document: the root, or its `[workspace]` table.
fn scope<'a>(document: &'a toml_edit::DocumentMut, prefix: &str) -> Option<&'a toml_edit::Table> {
    match prefix.is_empty() {
        true => Some(document.as_table()),
        false => document
            .get("workspace")
            .and_then(toml_edit::Item::as_table),
    }
}

/// The `[lints.<tool>]` table, made when it is absent. A `lints` value that is
/// not a table is refused: there is nowhere to put a row.
fn table_for<'a>(
    document: &'a mut toml_edit::DocumentMut,
    prefix: &str,
    tool: &str,
) -> Result<&'a mut toml_edit::Table> {
    let scope = scope_table(document, prefix)?;
    let lints = child_table(scope, "lints", "`lints`")?;
    child_table(lints, tool, &format!("`lints.{tool}`"))
}

/// The table a row's path starts from: the document, or its `[workspace]`.
fn scope_table<'a>(
    document: &'a mut toml_edit::DocumentMut,
    prefix: &str,
) -> Result<&'a mut toml_edit::Table> {
    match prefix.is_empty() {
        true => Ok(document.as_table_mut()),
        false => child_table(document.as_table_mut(), "workspace", "`workspace`"),
    }
}

/// The named table, made when it is absent. A value that is not a table is
/// refused: there is nowhere to put a row.
fn child_table<'a>(
    table: &'a mut toml_edit::Table,
    key: &str,
    what: &str,
) -> Result<&'a mut toml_edit::Table> {
    table
        .entry(key)
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_mut()
        .ok_or_else(|| anyhow!("refusing to merge: {what} is not a table"))
}

/// The value of a row's `key = value` line, as TOML.
fn row_value(row: &strict_lints::TableRow) -> Result<toml_edit::Item> {
    let (_, value) = row
        .line
        .split_once('=')
        .ok_or_else(|| anyhow!("row {} has no value", row.key))?;
    let parsed = value
        .trim()
        .parse::<toml_edit::Value>()
        .map_err(|err| anyhow!("row {} has an invalid value: {err}", row.key))?;
    Ok(toml_edit::Item::Value(parsed))
}

/// `[lints] workspace = true` on the crate itself.
fn ensure_deferral(document: &mut toml_edit::DocumentMut) -> Result<()> {
    let lints = match document.as_table().contains_key("lints") {
        true => document["lints"]
            .as_table_mut()
            .ok_or_else(|| anyhow!("refusing to merge: `lints` is not a table"))?,
        false => {
            document["lints"] = toml_edit::Item::Table(toml_edit::Table::new());
            document["lints"]
                .as_table_mut()
                .ok_or_else(|| anyhow!("refusing to merge: `lints` is not a table"))?
        }
    };
    let key = toml_edit::Key::new("workspace");
    if lints.get("workspace").is_none() {
        lints.insert(&key.to_string(), toml_edit::value(true));
    }
    Ok(())
}

/// The merged text in the file's own line endings. Every line of a CRLF file
/// stays CRLF; a file that mixes the two is written with LF, the ending its
/// own lines already accept, rather than rewriting the LF lines to CRLF. The
/// editor emits LF only, so a CRLF file is the one case that converts.
fn keep_line_endings(original: &str, merged: String) -> String {
    let crlf = original.matches("\r\n").count();
    let lf = original.matches('\n').count().saturating_sub(crlf);
    match crlf > 0 && lf == 0 {
        true => merged.replace('\n', "\r\n"),
        false => merged,
    }
}

/// The merged text with the byte-order mark the file carried, if any.
fn keep_bom(original: &str, merged: String) -> String {
    if !original.starts_with('\u{feff}') {
        return merged;
    }
    let body = merged.strip_prefix('\u{feff}').unwrap_or(&merged);
    format!("\u{feff}{body}")
}

/// Reads a manifest as a `toml_edit` document.
fn read_document(path: &Path) -> Result<toml_edit::DocumentMut> {
    let raw = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    raw.parse()
        .map_err(|err| anyhow!("{} is not valid TOML ({err})", path.display()))
}

/// The instance directory made absolute and symlink-free, the way the floor
/// resolves it.
fn instance_path(dir: &Path) -> Result<PathBuf> {
    let absolute =
        std::path::absolute(dir).with_context(|| format!("resolve {}", dir.display()))?;
    fs::canonicalize(&absolute).with_context(|| format!("resolve {}", absolute.display()))
}

/// Adds the missing rows to one table, keeping every existing line as it is.
/// A table that is absent is appended with its rows.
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
    facts.unsafe_lint = lint_level(&manifest);
    Ok(facts)
}

pub(crate) fn metadata(manifest: &Path) -> Result<Value> {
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

pub(crate) fn version_key(version: &str) -> Vec<u64> {
    version
        .split('.')
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn read_toml(path: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

/// The `unsafe_code` level the manifest sets, or the workspace table that
/// applies to it: the floor's reader, not a second one.
pub(crate) fn lint_level(manifest: &Path) -> Option<String> {
    let own = read_toml(manifest)?;
    let dir = manifest.parent()?;
    let mut read = Vec::new();
    facts::applied_level(dir, &own, "rust", "unsafe_code", &mut read)
}

/// Whether `dir`, or a directory above it, holds a toolchain pin. The walk
/// ends at the first of the workspace root, a directory holding `.git`, or
/// the filesystem root; that last directory is read too. A workspace root
/// fences the walk only when it is above `dir`: a standalone package is its
/// own workspace root and fences nothing. A dangling link counts: it is something at that name.
fn has_toolchain_pin(dir: &Path, root: Option<&Path>) -> bool {
    toolchain_file(dir, root).is_some()
}

/// The toolchain pin [`has_toolchain_pin`] finds, for `doctor` to read.
pub(crate) fn toolchain_file(dir: &Path, root: Option<&Path>) -> Option<PathBuf> {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let workspace = root.filter(|root| dir.starts_with(root) && dir != *root);
    for ancestor in dir.ancestors() {
        let pinned = TOOLCHAIN_FILES
            .iter()
            .map(|file| ancestor.join(file))
            .find(|file| std::fs::symlink_metadata(file).is_ok());
        if pinned.is_some() {
            return pinned;
        }
        let git_root = std::fs::symlink_metadata(ancestor.join(".git")).is_ok();
        if git_root || workspace == Some(ancestor) {
            return None;
        }
    }
    None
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

    fn scratch(tag: &str) -> crate::scratch::Scratch {
        crate::scratch::Scratch::temp(&format!("tops-meta-{tag}")).expect("scratch")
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
    fn the_unsafe_lint_is_read_through_the_shared_reader() {
        let dir = scratch("unsafe-level");
        let manifest = dir.join("Cargo.toml");
        for (level, want) in [
            ("\"forbid\"", Some("forbid")),
            ("{ level = \"forbid\", priority = 1 }", Some("forbid")),
            ("\"deny\"", Some("deny")),
        ] {
            fs::write(
                &manifest,
                format!("[package]\nname = \"x\"\n[lints.rust]\nunsafe_code = {level}\n"),
            )
            .expect("write");
            assert_eq!(lint_level(&manifest).as_deref(), want, "{level}");
        }
        fs::write(&manifest, "[package]\nname = \"x\"\n").expect("write");
        assert_eq!(lint_level(&manifest), None);
        fs::write(&manifest, "[lints.clippy]\nfoo = \"warn\"\n").expect("write");
        assert_eq!(lint_level(&manifest), None);
    }

    #[test]
    fn workspace_lints_are_read_from_the_root_a_member_defers_to() {
        let base = scratch("unsafe-root");
        let ws = base.join("ws");
        let member = ws.join("m");
        fs::create_dir_all(&member).expect("mkdir");
        fs::write(
            ws.join("Cargo.toml"),
            "[workspace]\nmembers = [\"m\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
        )
        .expect("root");
        let member_manifest = member.join("Cargo.toml");
        fs::write(
            &member_manifest,
            "[package]\nname = \"m\"\n[lints]\nworkspace = true\n",
        )
        .expect("member");
        assert_eq!(lint_level(&member_manifest).as_deref(), Some("forbid"));
        // A member that does not defer takes nothing from the root.
        fs::write(&member_manifest, "[package]\nname = \"m\"\n").expect("member");
        assert_eq!(lint_level(&member_manifest), None);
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

    /// The instance config `init` would write for a class.
    fn cfg_for(class: &str) -> crate::config::TopsConfig {
        let raw = profiles::profile_yaml(class, "m").expect("profile");
        serde_saphyr::from_str_with_options::<crate::config::TopsConfig>(
            &raw,
            serde_saphyr::options! { strict_booleans: true },
        )
        .expect("the profile parses")
    }

    /// A real crate at `tag`, with `manifest`, so `cargo metadata` answers for
    /// it the way it does for an adopter.
    fn crate_at(tag: &str, manifest: &str) -> crate::scratch::Scratch {
        let dir = crate::scratch::Scratch::temp(&format!("cargo-tops-g3-{tag}")).expect("scratch");
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("Cargo.toml"), manifest).expect("manifest");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        dir
    }

    fn package(name: &str) -> String {
        format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n")
    }

    fn merged(tag: &str, manifest: &str) -> (crate::scratch::Scratch, super::MergeReport) {
        let dir = crate_at(tag, manifest);
        let report = merged_into(&dir, "library-core");
        (dir, report)
    }

    fn text_of(dir: &Path) -> String {
        fs::read_to_string(dir.join("Cargo.toml")).expect("manifest")
    }

    fn table_keys(text: &str, tool: &str) -> Vec<String> {
        let document: toml_edit::DocumentMut = text.parse().expect("valid TOML");
        document
            .get("lints")
            .and_then(toml_edit::Item::as_table)
            .and_then(|lints| lints.get(tool))
            .and_then(toml_edit::Item::as_table)
            .map(|table| table.iter().map(|(key, _)| key.to_string()).collect())
            .unwrap_or_default()
    }

    /// The seven spellings of an existing lints table, with the level each
    /// one already sets for `unwrap_used`.
    const SPELLINGS: [(&str, &str, Option<&str>); 7] = [
        (
            "header comment",
            "[lints.clippy] # strict lints\nunwrap_used = \"allow\"\n",
            Some("allow"),
        ),
        ("spaced header", "[ lints.clippy ]\n", None),
        (
            "inline table",
            "lints = { rust = { unsafe_code = \"forbid\" } }\n",
            None,
        ),
        (
            "top-level dotted",
            "lints.clippy.unwrap_used = \"deny\"\n",
            Some("deny"),
        ),
        (
            "dotted under lints",
            "[lints]\nclippy.unwrap_used = \"deny\"\n",
            Some("deny"),
        ),
        (
            "quoted key",
            "[lints.clippy]\n\"unwrap_used\" = \"deny\"\n",
            Some("deny"),
        ),
        (
            "level key",
            "[lints.clippy]\nunwrap_used.level = \"deny\"\n",
            Some("deny"),
        ),
    ];

    #[test]
    fn every_legal_spelling_of_a_lints_table_still_parses_after_the_merge() {
        for (name, body, level) in SPELLINGS {
            let (dir, report) = merged("spelling", &format!("{}{body}", package("m")));
            let text = text_of(&dir);
            text.parse::<toml::Table>()
                .expect("merged manifest is TOML");
            assert!(!report.bare, "{name}");
            assert!(
                table_keys(&text, "clippy").iter().any(|key| key == "panic"),
                "{name}: a missing row was not added\n{text}"
            );
            if let Some(level) = level {
                assert!(
                    text.contains(&format!("\"{level}\"")),
                    "{name}: the key it already set was rewritten\n{text}"
                );
            }
            drop(fs::remove_dir_all(&dir));
        }
    }

    #[test]
    fn the_files_line_endings_and_comments_survive() {
        let manifest = format!(
            "{}# keep me\n[lints.clippy]\nunwrap_used = \"allow\"\n",
            package("m")
        )
        .replace('\n', "\r\n");
        let (dir, _) = merged("crlf", &manifest);
        let text = text_of(&dir);
        assert!(text.contains("# keep me"), "{text}");
        assert!(text.contains("\r\n"), "the file stays CRLF: {text}");
        assert!(
            !text.replace("\r\n", "").contains('\n'),
            "no bare LF is introduced: {text}"
        );
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn a_second_run_writes_nothing() {
        let (dir, first) = merged("twice", &package("m"));
        assert!(
            first.notes.iter().any(|note| note.contains("gained 41")),
            "{first:?}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                dir.join("Cargo.toml"),
                std::fs::Permissions::from_mode(0o444),
            )
            .expect("read-only manifest");
        }
        // A read-only manifest is fine when the merge has nothing to write.
        let report = merged_into(&dir, "library-core");
        assert!(
            report.notes.iter().all(|note| !note.contains("gained")),
            "{report:?}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                dir.join("Cargo.toml"),
                std::fs::Permissions::from_mode(0o644),
            )
            .expect("writable again");
        }
        drop(fs::remove_dir_all(&dir));
    }
    /// A real workspace at `tag`: the root manifest and one crate per
    /// `(path, body)`, so `cargo metadata` answers for it.
    fn workspace_at(tag: &str, root: &str, members: &[(&str, &str)]) -> crate::scratch::Scratch {
        let dir = crate::scratch::Scratch::temp(&format!("cargo-tops-g3-{tag}")).expect("scratch");
        fs::create_dir_all(&dir).expect("workspace dir");
        fs::write(dir.join("Cargo.toml"), root).expect("root manifest");
        if root.contains("[package]") {
            fs::create_dir_all(dir.join("src")).expect("root src");
            fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("root lib");
        }
        for (path, body) in members {
            let crate_dir = dir.join(path);
            fs::create_dir_all(crate_dir.join("src")).expect("src");
            fs::write(crate_dir.join("Cargo.toml"), body).expect("member manifest");
            fs::write(crate_dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        }
        dir
    }

    fn merge_at(dir: &Path, class: &str) -> super::MergeReport {
        merged_into(dir, class)
    }

    /// Plan, write and ask the floor: the one-call form the tests use.
    fn merged_into(dir: &Path, class: &str) -> super::MergeReport {
        let planned = super::plan_merge(dir, class).expect("merge");
        let mut report = planned.report().clone();
        let write = planned.into_write();
        if let Some((manifest, merged)) = write {
            fs::write(&manifest, &merged).expect("write");
        }
        report
            .notes
            .extend(super::floor_notes(dir, &cfg_for(class)));
        report
    }

    const ROOT_TABLE: &str =
        "[workspace]\nmembers = [\"a\"]\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";

    #[test]
    fn a_root_package_takes_the_workspace_table_and_defers_to_it() {
        let root = format!("{}[workspace]\nmembers = [\"a\"]\n", package("root"));
        let dir = workspace_at("root-package", &root, &[("a", &package("a"))]);
        let report = merge_at(&dir, "library-core");
        let text = text_of(&dir);
        let document: toml_edit::DocumentMut = text.parse().expect("valid TOML");
        let workspace = document
            .get("workspace")
            .and_then(toml_edit::Item::as_table)
            .expect("workspace");
        assert!(workspace.get("lints").is_some(), "{text}");
        assert!(
            text.contains("workspace = true"),
            "the root package defers to its own table: {text}"
        );
        assert!(
            report.notes.iter().any(|note| note.contains("gained")),
            "{report:?}"
        );
        assert!(
            crate::facts::strict_lint_floor_problems(&dir, &cfg_for("library-core")).is_empty(),
            "the merged table satisfies the floor: {text}"
        );
    }

    #[test]
    fn a_virtual_root_takes_the_table_under_workspace_lints() {
        let dir = workspace_at(
            "virtual",
            "[workspace]\nmembers = [\"a\"]\n",
            &[("a", &package("a"))],
        );
        let report = merge_at(&dir, "library-core");
        let text = text_of(&dir);
        assert!(text.contains("[workspace.lints.clippy]"), "{text}");
        assert!(!text.contains("[lints.clippy]"), "{text}");
        assert!(
            report.notes.iter().any(|note| note.contains("gained")),
            "{report:?}"
        );
    }

    #[test]
    fn a_workspace_item_that_is_not_a_table_is_refused() {
        let mut document: toml_edit::DocumentMut = "workspace = 5\n".parse().expect("toml");
        let error = table_for(&mut document, "workspace.", "clippy").expect_err("not a table");
        assert!(
            format!("{error:#}").contains("`workspace` is not a table"),
            "{error:#}"
        );
    }

    #[test]
    fn a_member_of_a_root_with_the_table_defers_in_one_line() {
        let dir = workspace_at("member-defers", ROOT_TABLE, &[("a", &package("a"))]);
        let root = dir.join("Cargo.toml");
        let root_before = fs::read_to_string(&root).expect("root");
        let member = dir.join("a");
        let report = merge_at(&member, "library-core");
        let text = text_of(&member);
        assert!(text.contains("workspace = true"), "{text}");
        assert!(
            !text.contains("[lints.clippy]"),
            "a member defers instead of owning rows: {text}"
        );
        assert!(
            report
                .notes
                .iter()
                .any(|note| note.contains("workspace root")),
            "{report:?}"
        );
        assert_eq!(
            fs::read_to_string(&root).expect("root"),
            root_before,
            "a member never edits the root"
        );
    }

    #[test]
    fn a_member_that_owns_lint_tables_keeps_them() {
        let member = format!("{}[lints.clippy]\nunwrap_used = \"deny\"\n", package("a"));
        let dir = workspace_at("member-own", ROOT_TABLE, &[("a", &member)]);
        merge_at(&dir.join("a"), "library-core");
        let text = text_of(&dir.join("a"));
        assert!(text.contains("unwrap_used = \"deny\""), "{text}");
        assert!(!text.contains("workspace = true"), "{text}");
        assert!(
            table_keys(&text, "clippy").iter().any(|key| key == "panic"),
            "the member gains the rows itself: {text}"
        );
    }

    #[test]
    fn a_member_of_a_root_without_a_table_is_told_the_line() {
        let before = package("a");
        let dir = workspace_at(
            "member-tell",
            "[workspace]\nmembers = [\"a\"]\n",
            &[("a", &before)],
        );
        let root_before = fs::read_to_string(dir.join("Cargo.toml")).expect("root");
        let report = merge_at(&dir.join("a"), "library-core");
        assert_eq!(text_of(&dir.join("a")), before, "nothing is written");
        let note = report
            .notes
            .iter()
            .find(|note| note.contains("[lints] workspace = true"))
            .expect("workspace root note");
        assert!(
            note.contains("run `init` in the root first"),
            "the note leads with the root run: {note}"
        );
        assert!(
            note.contains("this crate's Cargo.toml"),
            "and names the member's own manifest: {note}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("Cargo.toml")).expect("root"),
            root_before,
            "the root is left alone"
        );
    }

    #[test]
    fn an_excluded_crate_is_standalone_and_the_root_is_untouched() {
        let root = "[workspace]\nmembers = [\"a\"]\nexclude = [\"b\"]\n";
        let dir = workspace_at(
            "excluded",
            root,
            &[("a", &package("a")), ("b", &package("b"))],
        );
        let root_before = fs::read_to_string(dir.join("Cargo.toml")).expect("root");
        merge_at(&dir.join("b"), "library-core");
        let text = text_of(&dir.join("b"));
        assert!(text.contains("[lints.clippy]"), "{text}");
        assert!(!text.contains("workspace = true"), "{text}");
        assert_eq!(
            fs::read_to_string(dir.join("Cargo.toml")).expect("root"),
            root_before,
            "the root is left alone"
        );
    }

    #[test]
    fn a_glob_member_is_a_member() {
        let root = "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
        let dir = workspace_at("glob-member", root, &[("crates/a", &package("a"))]);
        merge_at(&dir.join("crates/a"), "library-core");
        let text = text_of(&dir.join("crates/a"));
        assert!(text.contains("workspace = true"), "{text}");
        assert!(!text.contains("[lints.clippy]"), "{text}");
    }

    #[test]
    fn a_non_listed_nested_crate_is_standalone() {
        let own = format!("{}\n[workspace]\n", package("b"));
        let dir = workspace_at(
            "not-listed",
            ROOT_TABLE,
            &[("a", &package("a")), ("crates/b", &own)],
        );
        let parent = fs::read_to_string(dir.join("Cargo.toml")).expect("root");
        merge_at(&dir.join("crates/b"), "library-core");
        let text = text_of(&dir.join("crates/b"));
        assert!(
            text.contains("[workspace.lints.clippy]"),
            "its own workspace root carries the table: {text}"
        );
        assert!(
            text.contains("workspace = true"),
            "and it defers to it: {text}"
        );
        assert!(!text.contains("[lints.clippy]"), "{text}");
        assert_eq!(
            fs::read_to_string(dir.join("Cargo.toml")).expect("root"),
            parent,
            "the crate above it is untouched"
        );
    }

    #[test]
    fn a_package_workspace_key_points_at_its_root() {
        let member = format!("{}workspace = \"../\"\n", package("b"));
        let dir = workspace_at(
            "package-workspace",
            "[workspace]\nmembers = [\"a\", \"b\"]\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
            &[("a", &package("a")), ("b", &member)],
        );
        merge_at(&dir.join("b"), "library-core");
        let text = text_of(&dir.join("b"));
        assert!(text.contains("workspace = true"), "{text}");
    }

    #[test]
    fn a_member_with_a_workspace_version_keeps_its_bytes() {
        let root = "[workspace]\nmembers = [\"a\"]\n\n[workspace.package]\nversion = \"1.2.3\"\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
        let member = "[package]\nname = \"a\"\nedition = \"2021\"\nversion.workspace = true\n";
        let dir = workspace_at("workspace-version", root, &[("a", member)]);
        merge_at(&dir.join("a"), "library-core");
        let text = text_of(&dir.join("a"));
        assert!(text.contains("version.workspace = true"), "{text}");
        assert!(
            text.contains("workspace = true"),
            "the defer line lands: {text}"
        );
        text.parse::<toml::Table>()
            .expect("the member is still TOML");
    }

    #[test]
    #[cfg(unix)]
    fn a_symlinked_member_defers_like_the_crate_it_points_at() {
        let dir = workspace_at("symlinked", ROOT_TABLE, &[("a", &package("a"))]);
        let link = dir.join("link");
        std::os::unix::fs::symlink(dir.join("a"), &link).expect("symlink");
        merge_at(&link, "library-core");
        let text = text_of(&dir.join("a"));
        assert!(text.contains("workspace = true"), "{text}");
        assert!(!text.contains("[lints.clippy]"), "{text}");
    }

    #[test]
    fn an_application_drops_the_lib_rows() {
        let dir = crate_at("app-class", &package("m"));
        let report = merge_at(&dir, "binary-cli");
        let text = text_of(&dir);
        assert_eq!(
            report
                .notes
                .iter()
                .filter(|note| note.contains("gained"))
                .count(),
            1,
            "{report:?}"
        );
        assert!(
            !table_keys(&text, "clippy")
                .iter()
                .any(|key| key == "expect_used"),
            "{text}"
        );
        assert!(
            !table_keys(&text, "rust")
                .iter()
                .any(|key| key == "missing_docs"),
            "{text}"
        );
    }

    #[test]
    fn a_directory_with_no_manifest_has_nowhere_to_merge() {
        let dir = crate::scratch::Scratch::temp("cargo-tops-g3-bare").expect("scratch");
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).expect("dir");
        let report = merge_at(&dir, "library-core");
        assert!(report.bare, "{report:?}");
        assert!(
            report
                .notes
                .first()
                .is_some_and(|note| note.contains("no Cargo.toml")),
            "{report:?}"
        );
    }

    #[test]
    fn the_report_names_exactly_the_rows_the_floor_fails() {
        let manifest = format!(
            "{}[lints.rust]\nunsafe_code = \"allow\"\n\n[lints.clippy]\nunwrap_used = \"allow\"\n",
            package("m")
        );
        let dir = crate_at("floor-report", &manifest);
        let report = merge_at(&dir, "library-core");
        let mut floor = crate::facts::strict_lint_floor_problems(&dir, &cfg_for("library-core"));
        assert!(!floor.is_empty(), "two rows sit below the table");
        floor.sort();
        let mut from_notes: Vec<String> = report
            .notes
            .iter()
            .filter_map(|note| {
                note.strip_prefix("note: the floor will fail this until it is fixed: ")
            })
            .map(str::to_string)
            .collect();
        from_notes.sort();
        assert_eq!(from_notes, floor, "{report:?}");
    }

    #[test]
    fn a_merged_manifest_that_does_not_parse_is_refused() {
        let manifest = Path::new("Cargo.toml");
        let refused = refuse_invalid(manifest, "not toml [");
        assert!(refused.is_err(), "a merge that would not parse is refused");
        assert!(refuse_invalid(manifest, "[package]\nname = \"m\"\n").is_ok());
    }

    #[test]
    fn the_notes_name_what_changed_and_nothing_else() {
        let (dir, report) = merged("notes", &package("m"));
        let gained: Vec<&String> = report
            .notes
            .iter()
            .filter(|note| note.contains("gained"))
            .collect();
        assert_eq!(gained.len(), 1, "{report:?}");
        let note = gained.first().expect("one gained note");
        assert!(note.contains("gained 41"), "{report:?}");
        assert!(note.contains("[lints]"), "{report:?}");
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn clippy_all_gains_priority_minus_one_and_keeps_its_level_and_priority() {
        for (tag, body, expected) in [
            (
                "bare warn",
                "all = \"warn\"\n",
                "all = { level = \"warn\", priority = -1 }",
            ),
            (
                "bare deny with comment",
                "all = \"deny\" # keep\n",
                "all = { level = \"deny\", priority = -1 } # keep",
            ),
            (
                "inline",
                "all = { level = \"forbid\" }\n",
                "all = { level = \"forbid\", priority = -1 }",
            ),
            (
                "explicit priority",
                "all = { level = \"warn\", priority = 2 }\n",
                "all = { level = \"warn\", priority = 2 }",
            ),
        ] {
            let manifest = format!("{}[lints.clippy]\n{body}", package("m"));
            let (dir, _) = merged("all-priority", &manifest);
            let text = text_of(&dir);
            assert!(text.contains(expected), "{tag}: {text}");
            drop(fs::remove_dir_all(&dir));
        }
        let root = "[workspace]\nmembers = [\"a\"]\n\n[workspace.lints.clippy]\nall = \"warn\"\n";
        let dir = workspace_at("all-priority-ws", root, &[("a", &package("a"))]);
        merge_at(&dir, "library-core");
        let text = text_of(&dir);
        assert!(
            text.contains("all = { level = \"warn\", priority = -1 }"),
            "{text}"
        );
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn clippy_all_without_a_level_is_left_alone() {
        for untouched in [
            "[lints.clippy]\nall = {}\n",
            "[lints.clippy]\nall = 5\n",
            "[lints.clippy]\nall.level = \"warn\"\n",
        ] {
            let mut doc: toml_edit::DocumentMut = untouched.parse().expect("toml");
            super::upgrade_clippy_all(&mut doc, "");
            assert_eq!(doc.to_string(), untouched);
        }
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
