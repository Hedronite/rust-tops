//! Fixtures that need a clean static-lint write the class-filtered
//! `tops-strict` table into the manifest that owns it, which `init` will do
//! from G3 on. One helper, so every fixture writes the same table the floor
//! reads.
use std::fs;
use std::path::{Path, PathBuf};

#[path = "../../src/strict_lints.rs"]
mod strict_lints;

const TOPS_STRICT: &str = include_str!("../../templates/lints/tops-strict.toml");

/// Write every lint the class-filtered table sets to warn or deny as
/// `[lints.clippy]` rows. A member whose `[lints]` defers with
/// `workspace = true` writes the workspace root's table instead.
pub(crate) fn write_strict_table(dir: &Path) {
    write_rows(
        dir,
        &strict_lints::table_rows(TOPS_STRICT, strict_lints::ClassLints::Library),
    );
}

/// The lints the table names itself, without the `all` group members: the two
/// the table relies on `all` for are the point of the group tests.
#[expect(
    clippy::allow_attributes,
    reason = "only the lint-floor test binary calls the named-only writer"
)]
#[allow(
    dead_code,
    reason = "only the lint-floor test binary calls the named-only writer"
)]
pub(crate) fn write_named_table(dir: &Path) {
    let named = strict_lints::named_clippy_lints(TOPS_STRICT, strict_lints::ClassLints::Library);
    let rows: Vec<strict_lints::TableRow> =
        strict_lints::table_rows(TOPS_STRICT, strict_lints::ClassLints::Library)
            .into_iter()
            .filter(|row| named.contains(&row.key) || row.tool == strict_lints::LintTool::Rust)
            .collect();
    write_rows(dir, &rows);
}

/// The table a fixture needs when the command it is about to run does not
/// write one itself: `init` merges the same rows, so a fixture that runs it
/// gets the real path's table instead of this one.
#[expect(
    clippy::allow_attributes,
    reason = "every test binary includes this module, and only six call the runner"
)]
#[allow(
    dead_code,
    reason = "every test binary includes this module, and only six call the runner"
)]
pub(crate) fn prepare(dir: &Path, args: &[&str]) {
    if !args.contains(&"init") {
        write_strict_table(dir);
    }
}

/// Writes the table's rows: every clippy row that is turned on, plus every
/// rust row, into the manifest that owns them.
fn write_rows(dir: &Path, rows: &[strict_lints::TableRow]) {
    let Ok(manifest) = fs::read_to_string(dir.join("Cargo.toml")) else {
        return;
    };
    let defers = manifest
        .split_whitespace()
        .collect::<String>()
        .contains("[lints]workspace=true");
    let virtual_root = manifest.contains("[workspace]") && !manifest.contains("[package]");
    let (target, prefix) = if defers || virtual_root {
        (workspace_manifest(dir), "workspace.")
    } else {
        (dir.join("Cargo.toml"), "")
    };
    let clippy: Vec<(String, String)> = rows
        .iter()
        .filter(|row| row.tool == strict_lints::LintTool::Clippy)
        .map(|row| (row.key.clone(), row.level.clone()))
        .collect();
    let rust: Vec<(String, String)> = rows
        .iter()
        .filter(|row| row.tool == strict_lints::LintTool::Rust)
        .map(|row| (row.key.clone(), row.level.clone()))
        .collect();
    upsert(&target, &format!("[{prefix}lints.clippy]"), &clippy);
    upsert(&target, &format!("[{prefix}lints.rust]"), &rust);
}

fn workspace_manifest(dir: &Path) -> PathBuf {
    let start = std::fs::canonicalize(dir).expect("canonical path");
    start
        .ancestors()
        .map(|ancestor| ancestor.join("Cargo.toml"))
        .find(|candidate| {
            fs::read_to_string(candidate).is_ok_and(|text| text.contains("[workspace]"))
        })
        .expect("a workspace root manifest")
}

fn upsert(path: &Path, header: &str, lints: &[(String, String)]) {
    let text = fs::read_to_string(path).expect("manifest");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let rows = |existing: &[String]| -> Vec<String> {
        lints
            .iter()
            .filter(|(lint, _)| !existing.iter().any(|key| key == lint))
            .map(|(lint, level)| format!("{lint} = \"{level}\""))
            .collect()
    };
    match lines.iter().position(|line| line.trim() == header) {
        Some(start) => {
            let end = lines
                .iter()
                .enumerate()
                .skip(start + 1)
                .find(|(_, line)| line.trim_start().starts_with('['))
                .map(|(i, _)| i)
                .unwrap_or(lines.len());
            let existing: Vec<String> = lines
                .iter()
                .skip(start + 1)
                .take(end.saturating_sub(start + 1))
                .filter_map(|line| line.split('=').next())
                .map(|key| key.trim().trim_matches('"').trim_matches('\'').to_string())
                .filter(|key| !key.is_empty() && !key.starts_with('#'))
                .collect();
            lines.splice(start + 1..start + 1, rows(&existing));
        }
        None => {
            lines.push(String::new());
            lines.push(header.to_string());
            lines.extend(rows(&[]));
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    fs::write(path, out).expect("write manifest");
}
