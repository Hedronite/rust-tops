//! `cargo tops migrate`: exact, fail-closed 1.x to 2.1.0 instance migration.
//! Valid 2.0.0 instances stay byte-for-byte untouched.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::profile_data::emit_yaml;
use crate::{facts, profiles, schema};

const TARGET_VERSION: &str = "2.1.0";
const THRESHOLD_KEYS: [&str; 3] = ["threshold_agent", "threshold_production", "threshold_human"];
const CRAP_DROP: [&str; 2] = ["fail_on", "tool"];
const LINT_DROP: [&str; 2] = ["library_only", "avoid_breaking_exported_api"];
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// What `cargo tops migrate` was asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Write,
    Plan,
    DryRun,
    Check,
}

/// Migrate the instance at `dir` (or its workspace members) under `mode`.
pub(crate) fn command(dir: &Path, mode: Mode) -> Result<ExitCode> {
    let dir = dir
        .canonicalize()
        .with_context(|| format!("resolve {}", dir.display()))?;
    let files = discover(&dir)?;
    if files.is_empty() {
        bail!(
            "no rust-tops.yaml found in {} or its workspace members",
            dir.display()
        );
    }
    match plan_all(&files) {
        Ok(plans) => run_mode(mode, &plans),
        Err(failure) => report_failure(mode, failure),
    }
}

fn report_failure(mode: Mode, failure: Failure) -> Result<ExitCode> {
    match failure {
        Failure::Unmigratable(lines) => {
            for line in &lines {
                eprintln!("error: {line}");
            }
            let read_only = matches!(mode, Mode::Plan | Mode::DryRun);
            Ok(ExitCode::from(if read_only { 1 } else { 2 }))
        }
        Failure::Error(line) => bail!("{line}"),
    }
}

fn run_mode(mode: Mode, plans: &[Plan]) -> Result<ExitCode> {
    match mode {
        Mode::Write => write_mode(plans),
        Mode::Plan => plan_mode(plans),
        Mode::DryRun => dry_run_mode(plans),
        Mode::Check => check_mode(plans),
    }
}

fn check_mode(plans: &[Plan]) -> Result<ExitCode> {
    let pending: Vec<&Plan> = plans.iter().filter(|plan| plan.changed).collect();
    if !pending.is_empty() {
        for plan in pending {
            println!("needs migration: {}", plan.display);
        }
        return Ok(ExitCode::from(1));
    }
    println!(
        "ok: {} rust-tops instance(s) are up to date (2.0.0 or 2.1.0)",
        plans.len()
    );
    Ok(ExitCode::SUCCESS)
}

fn plan_mode(plans: &[Plan]) -> Result<ExitCode> {
    for plan in plans {
        print_warnings(plan);
        if plan.notes.is_empty() {
            println!("plan: {}: unchanged", plan.display);
        }
        for note in &plan.notes {
            println!("plan: {}: {note}", plan.display);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn dry_run_mode(plans: &[Plan]) -> Result<ExitCode> {
    for plan in plans {
        print_warnings(plan);
        if plan.changed {
            print!(
                "{}",
                unified_diff(&plan.display, &plan.original, &plan.next)
            );
        } else {
            println!("unchanged: {}", plan.display);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn write_mode(plans: &[Plan]) -> Result<ExitCode> {
    for plan in plans {
        print_warnings(plan);
    }
    write_changes(plans)?;
    for plan in plans {
        if plan.changed {
            println!("migrated: {}", plan.display);
        } else {
            println!("unchanged: {}", plan.display);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn print_warnings(plan: &Plan) {
    for warning in &plan.warnings {
        println!("warning: {}: {warning}", plan.display);
    }
}

// --- discovery -------------------------------------------------------------

fn discover(dir: &Path) -> Result<Vec<PathBuf>> {
    if let Some(members) = workspace_members(dir) {
        let mut files: Vec<PathBuf> = members
            .into_iter()
            .map(|member| member.join("rust-tops.yaml"))
            .filter(|path| fs::symlink_metadata(path).is_ok())
            .collect();
        let root = dir.join("rust-tops.yaml");
        if fs::symlink_metadata(&root).is_ok() {
            files.push(root);
        }
        files.sort();
        files.dedup();
        return Ok(files);
    }
    let file = dir.join("rust-tops.yaml");
    Ok(fs::symlink_metadata(&file)
        .ok()
        .map(|_| vec![file])
        .unwrap_or_default())
}

fn workspace_members(dir: &Path) -> Option<Vec<PathBuf>> {
    let output = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let doc: Value = serde_json::from_slice(&output.stdout).ok()?;
    let root = doc.get("workspace_root").and_then(Value::as_str)?;
    (Path::new(root).canonicalize().ok()? == dir)
        .then(|| member_dirs(&doc))
        .flatten()
}

fn member_dirs(doc: &Value) -> Option<Vec<PathBuf>> {
    let ids: BTreeSet<&str> = doc
        .get("workspace_members")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut dirs: Vec<PathBuf> = doc
        .get("packages")?
        .as_array()?
        .iter()
        .filter(|pkg| {
            pkg.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| ids.contains(id))
        })
        .filter_map(|pkg| {
            let manifest = pkg.get("manifest_path").and_then(Value::as_str)?;
            Path::new(manifest).parent().map(Path::to_path_buf)
        })
        .filter(|dir| fs::symlink_metadata(dir.join("rust-tops.yaml")).is_ok())
        .collect();
    dirs.sort();
    dirs.dedup();
    Some(dirs)
}

// --- planning and transforms ----------------------------------------------

enum Failure {
    Unmigratable(Vec<String>),
    Error(String),
}

struct Plan {
    path: PathBuf,
    display: String,
    changed: bool,
    original: String,
    next: String,
    notes: Vec<String>,
    warnings: Vec<String>,
}

#[derive(Default)]
struct Transform {
    changed: bool,
    notes: Vec<String>,
    warnings: Vec<String>,
}

impl Transform {
    fn note(&mut self, text: impl Into<String>) {
        self.changed = true;
        self.notes.push(text.into());
    }
}

fn plan_all(files: &[PathBuf]) -> Result<Vec<Plan>, Failure> {
    let schema_doc: Value = serde_json::from_str(profiles::SCHEMA_JSON)
        .map_err(|err| Failure::Error(format!("bundled rust-tops.schema.json: {err}")))?;
    files
        .iter()
        .map(|path| plan_file(path, &schema_doc))
        .collect()
}

fn plan_file(path: &Path, schema_doc: &Value) -> Result<Plan, Failure> {
    let display = path.display().to_string();
    let source = read_source(path, &display)?;
    let mut doc = parse_instance(source.trim_start_matches('\u{feff}'), &display)?;
    let mut tr = Transform::default();
    transform_doc(&mut doc, &mut tr);
    let errors = validation_errors(schema_doc, &doc, &display);
    if !errors.is_empty() {
        return Err(Failure::Unmigratable(errors));
    }
    let next = if tr.changed {
        emit_yaml(&doc)
    } else {
        source.clone()
    };
    Ok(Plan {
        path: path.to_path_buf(),
        display,
        changed: tr.changed,
        original: source,
        next,
        notes: tr.notes,
        warnings: tr.warnings,
    })
}

fn validation_errors(schema_doc: &Value, doc: &Value, display: &str) -> Vec<String> {
    let mut errors = Vec::new();
    unknown_key_errors(schema_doc, doc, "", &mut errors);
    for err in schema::validate(schema_doc, doc) {
        if !err.contains(" is not allowed") {
            errors.push(err);
        }
    }
    errors
        .into_iter()
        .map(|err| format!("{display}: {err}"))
        .collect()
}

fn unknown_key_errors(schema: &Value, value: &Value, at: &str, errors: &mut Vec<String>) {
    let (Some(rules), Some(map)) = (schema.as_object(), value.as_object()) else {
        return check_array_keys(schema, value, at, errors);
    };
    let props = rules.get("properties").and_then(Value::as_object);
    for (key, child) in map {
        let path = format!("{at}/{key}");
        match props.and_then(|props| props.get(key)) {
            Some(child_schema) => unknown_key_errors(child_schema, child, &path, errors),
            None if rules.get("additionalProperties") == Some(&Value::Bool(false)) => {
                errors.push(format!("{path}: unknown key {key}"));
            }
            None => {}
        }
    }
}

fn check_array_keys(schema: &Value, value: &Value, at: &str, errors: &mut Vec<String>) {
    let (Some(rules), Some(items)) = (schema.as_object(), value.as_array()) else {
        return;
    };
    let Some(item_schema) = rules.get("items") else {
        return;
    };
    for (index, item) in items.iter().enumerate() {
        unknown_key_errors(item_schema, item, &format!("{at}/{index}"), errors);
    }
}

fn read_source(path: &Path, display: &str) -> Result<String, Failure> {
    let meta =
        fs::symlink_metadata(path).map_err(|err| Failure::Error(format!("{display}: {err}")))?;
    if meta.file_type().is_symlink() {
        return Err(Failure::Error(format!(
            "{display}: refusing to migrate a symlink"
        )));
    }
    if !meta.file_type().is_file() {
        return Err(Failure::Error(format!(
            "{display}: refusing to migrate a directory or non-regular file"
        )));
    }
    fs::read_to_string(path).map_err(|err| Failure::Error(format!("{display}: {err}")))
}

fn parse_instance(text: &str, display: &str) -> Result<Value, Failure> {
    facts::parse_yaml(text).map_err(|err| Failure::Error(format!("{display}: {err}")))
}

fn transform_doc(doc: &mut Value, tr: &mut Transform) {
    map_protocol(doc, tr);
    ensure_enforce(doc, tr);
    map_crap_threshold(doc, tr);
    map_crap_baseline(doc, tr);
    drop_legacy(doc, tr);
}

fn map_protocol(doc: &mut Value, tr: &mut Transform) {
    let Some(protocol) = doc.get_mut("protocol").and_then(Value::as_object_mut) else {
        return;
    };
    let version = protocol
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if version.starts_with("1.") {
        protocol.insert("version".into(), Value::String(TARGET_VERSION.into()));
        tr.note(format!("protocol.version {version} -> {TARGET_VERSION}"));
    }
    let uri = protocol
        .get("spec_uri")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(uri) = uri else { return };
    let rewritten = rewrite_spec(&uri);
    if rewritten != uri {
        tr.note(format!("protocol.spec_uri {uri} -> {rewritten}"));
        protocol.insert("spec_uri".into(), Value::String(rewritten));
    }
}

fn kit_prefix(uri: &str) -> Option<&str> {
    let base = uri.strip_suffix("/PROTOCOL.md")?;
    let (prefix, version) = base.rsplit_once("/blob/v")?;
    let http = prefix.starts_with("https://") || prefix.starts_with("http://");
    (!version.is_empty() && !version.contains('/') && http).then_some(prefix)
}

fn rewrite_spec(uri: &str) -> String {
    kit_prefix(uri).map_or_else(
        || uri.to_string(),
        |prefix| format!("{prefix}/blob/v{}/PROTOCOL.md", env!("CARGO_PKG_VERSION")),
    )
}

fn ensure_enforce(doc: &mut Value, tr: &mut Transform) {
    let Some(obj) = doc.as_object_mut() else {
        return;
    };
    if !obj.contains_key("enforce") {
        obj.insert("enforce".into(), Value::String("ratchet".into()));
        tr.note("enforce omitted -> ratchet");
    }
}

fn map_crap_threshold(doc: &mut Value, tr: &mut Transform) {
    let Some(crap) = doc
        .pointer_mut("/gates/crap")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let legacy = legacy_thresholds(crap);
    if legacy.is_empty() {
        return;
    }
    let names = legacy.join(", ");
    if let Some((source, mapped)) = legacy_pick(crap) {
        apply_crap_threshold(crap, tr, &legacy, &names, (source, mapped));
    }
    for key in legacy {
        crap.remove(key);
    }
    tr.note(format!("dropped legacy gates.crap thresholds: {names}"));
}

fn legacy_thresholds(crap: &serde_json::Map<String, Value>) -> Vec<&'static str> {
    THRESHOLD_KEYS
        .iter()
        .copied()
        .filter(|key| crap.contains_key(*key))
        .collect()
}

fn legacy_pick(crap: &serde_json::Map<String, Value>) -> Option<(&'static str, Value)> {
    THRESHOLD_KEYS
        .iter()
        .copied()
        .find_map(|key| crap.get(key).cloned().map(|value| (key, value)))
}

fn apply_crap_threshold(
    crap: &mut serde_json::Map<String, Value>,
    tr: &mut Transform,
    legacy: &[&str],
    names: &str,
    (source, mapped): (&str, Value),
) {
    if crap.contains_key("threshold") {
        tr.warnings.push(format!(
            "gates.crap: kept threshold; dropped legacy thresholds {names}"
        ));
        return;
    }
    let conflict = legacy
        .iter()
        .filter_map(|key| crap.get(*key))
        .any(|other| other != &mapped);
    crap.insert("threshold".into(), mapped);
    if source == "threshold_human" {
        tr.warnings.push(
            "gates.crap: mapped threshold from threshold_human; review the stricter cap".into(),
        );
    } else if conflict {
        tr.warnings.push(format!(
            "gates.crap: conflicting legacy thresholds {names}; mapped from {source}"
        ));
    }
}
fn map_crap_baseline(doc: &mut Value, tr: &mut Transform) {
    let legacy = {
        let Some(crap) = doc
            .pointer_mut("/gates/crap")
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        crap.remove("baseline")
    };
    let Some(value) = legacy else { return };
    if doc.get("baseline").is_none() {
        if let Some(obj) = doc.as_object_mut() {
            obj.insert("baseline".into(), value);
        }
        tr.note("moved gates.crap.baseline -> baseline");
    } else {
        tr.warnings
            .push("gates.crap.baseline dropped; top-level baseline kept".into());
        tr.note("dropped duplicate gates.crap.baseline");
    }
}

fn drop_key(doc: &mut Value, pointer: &str, key: &str, label: &str, tr: &mut Transform) {
    let Some(map) = doc.pointer_mut(pointer).and_then(Value::as_object_mut) else {
        return;
    };
    if map.remove(key).is_some() {
        tr.note(format!("dropped {label}"));
    }
}

fn drop_legacy(doc: &mut Value, tr: &mut Transform) {
    if doc
        .as_object_mut()
        .is_some_and(|obj| obj.remove("goals").is_some())
    {
        tr.note("dropped goals");
    }
    for key in LINT_DROP {
        drop_key(doc, "/gates/lint", key, &format!("gates.lint.{key}"), tr);
    }
    for key in CRAP_DROP {
        drop_key(doc, "/gates/crap", key, &format!("gates.crap.{key}"), tr);
    }
    drop_runners(doc, tr);
}

fn drop_runners(doc: &mut Value, tr: &mut Transform) {
    let mut dropped = false;
    if let Some(layers) = doc.get_mut("layers").and_then(Value::as_array_mut) {
        for layer in layers {
            if let Some(map) = layer.as_object_mut() {
                dropped |= map.remove("runner").is_some();
            }
        }
    }
    if dropped {
        tr.note("dropped layers[].runner");
    }
}

// --- writes and output -----------------------------------------------------

struct Staged {
    path: PathBuf,
    temp: PathBuf,
}

fn write_changes(plans: &[Plan]) -> Result<()> {
    let mut staged: Vec<Staged> = Vec::new();
    let result = (|| -> Result<()> {
        for plan in plans.iter().filter(|plan| plan.changed) {
            staged.push(stage_plan(plan)?);
        }
        for item in &staged {
            fs::rename(&item.temp, &item.path)
                .with_context(|| format!("rename {}", item.path.display()))?;
        }
        Ok(())
    })();
    if result.is_err() {
        for item in &staged {
            drop(fs::remove_file(&item.temp));
        }
    }
    result
}

fn stage_plan(plan: &Plan) -> Result<Staged> {
    let meta = fs::metadata(&plan.path).with_context(|| format!("stat {}", plan.path.display()))?;
    let temp = temp_path(&plan.path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .with_context(|| format!("create {}", temp.display()))?;
    let written = file
        .write_all(plan.next.as_bytes())
        .and_then(|()| file.flush());
    drop(file);
    if let Err(err) = written {
        drop(fs::remove_file(&temp));
        return Err(err).with_context(|| format!("write {}", temp.display()));
    }
    if let Err(err) = fs::set_permissions(&temp, meta.permissions()) {
        drop(fs::remove_file(&temp));
        return Err(err).with_context(|| format!("set permissions on {}", temp.display()));
    }
    Ok(Staged {
        path: plan.path.clone(),
        temp,
    })
}

fn temp_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("rust-tops.yaml");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".{name}.migrate-{}-{seq}.tmp", std::process::id()))
}

fn unified_diff(path: &str, old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let label = path.trim_start_matches('/');
    let mut out = format!(
        "--- a/{label}\n+++ b/{label}\n@@ -1,{} +1,{} @@\n",
        old_lines.len(),
        new_lines.len()
    );
    for line in old_lines {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in new_lines {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::rewrite_spec;

    #[test]
    fn spec_uri_rewrites_only_kit_blob_urls() {
        let current = format!(
            "https://github.com/Hedronite/rust-tops/blob/v{}/PROTOCOL.md",
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(
            rewrite_spec("https://github.com/Hedronite/rust-tops/blob/v0.7.0/PROTOCOL.md"),
            current
        );
        assert_eq!(
            rewrite_spec("http://example.test/rust-tops/blob/v1.0.0/PROTOCOL.md"),
            format!(
                "http://example.test/rust-tops/blob/v{}/PROTOCOL.md",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert_eq!(rewrite_spec("./PROTOCOL.md"), "./PROTOCOL.md");
        assert_eq!(
            rewrite_spec("https://example.test/PROTOCOL.md"),
            "https://example.test/PROTOCOL.md"
        );
        assert_eq!(
            rewrite_spec("https://example.test/blob/v/PROTOCOL.md"),
            "https://example.test/blob/v/PROTOCOL.md"
        );
        assert_eq!(
            rewrite_spec("https://example.test/blob/v1/a/PROTOCOL.md"),
            "https://example.test/blob/v1/a/PROTOCOL.md"
        );
    }
}
