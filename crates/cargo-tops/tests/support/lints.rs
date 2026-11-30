//! Fixtures that need a clean static-lint write the class-filtered
//! `tops-strict` table into the manifest that owns it, which `init` will do
//! from G3 on. One helper, so every fixture writes the same table the floor
//! reads.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "../../src/strict_lints.rs"]
mod strict_lints;

const TOPS_STRICT: &str = include_str!("../../templates/lints/tops-strict.toml");

/// Write every lint the class-filtered table sets to warn or deny as
/// `[lints.clippy]` rows. A member whose `[lints]` defers with
/// `workspace = true` writes the workspace root's table instead.
pub(crate) fn write_strict_table(dir: &Path) {
    write_rows(dir, &strict_lints::enabled_clippy_lints(TOPS_STRICT, true));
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
    write_rows(dir, &strict_lints::named_clippy_lints(TOPS_STRICT, true));
}

fn write_rows(dir: &Path, lints: &BTreeSet<String>) {
    let Ok(manifest) = fs::read_to_string(dir.join("Cargo.toml")) else {
        return;
    };
    let defers = manifest
        .split_whitespace()
        .collect::<String>()
        .contains("[lints]workspace=true");
    let virtual_root = manifest.contains("[workspace]") && !manifest.contains("[package]");
    let (target, header) = if defers || virtual_root {
        (workspace_manifest(dir), "[workspace.lints.clippy]")
    } else {
        (dir.join("Cargo.toml"), "[lints.clippy]")
    };
    upsert(&target, header, lints);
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

fn upsert(path: &Path, header: &str, lints: &BTreeSet<String>) {
    let text = fs::read_to_string(path).expect("manifest");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let rows = |existing: &[String]| -> Vec<String> {
        lints
            .iter()
            .filter(|lint| !existing.iter().any(|key| key == *lint))
            .map(|lint| format!("{lint} = \"warn\""))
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
