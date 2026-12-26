//! Baseline v2 debt ledger (`rust-tops-baseline.json`) and `cargo tops baseline`
//! (PROTOCOL.md §16.1, §16.2).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{Enforce, TopsConfig};
use crate::coverage_floor::{self, CoverageLedger};
use crate::crap_ratchet::{self, Score, EPSILON};
use crate::exemptions;
use crate::laws;
use crate::lint_ratchet::{self, CountLedger, LINTS, SUPPRESSIONS};
use crate::schema;
use crate::scope::{crate_root, Scope};
use crate::steps;

pub(crate) const DEFAULT_BASELINE: &str = "rust-tops-baseline.json";
pub(crate) const BASELINE_SCHEMA_JSON: &str = include_str!("../templates/baseline.schema.json");
const REPORT_FILE: &str = "report.json";

/// Mode of `cargo tops baseline`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Init,
    Refresh,
    Check,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Regression {
    pub kind: String,
    pub key: String,
    pub from: Option<Count>,
    pub to: Count,
    pub reason: String,
    pub owner: String,
    pub date: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct BaselineV2 {
    pub version: u64,
    #[serde(rename = "crate")]
    pub crate_name: String,
    pub functions: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<CoverageLedger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lints: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppressions: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exemptions: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regressions: Option<Vec<Regression>>,
}

/// Path to the v2 ledger for `cfg` under `dir`.
pub(crate) fn path(dir: &Path, cfg: &TopsConfig) -> PathBuf {
    dir.join(cfg.baseline.as_deref().unwrap_or(DEFAULT_BASELINE))
}

/// Executes `cargo tops baseline [--init | --check]`.
pub(crate) fn command(
    dir: &Path,
    cfg: &TopsConfig,
    mode: Mode,
    base: Option<&str>,
) -> Result<ExitCode> {
    laws::begin_gate();
    match mode {
        Mode::Init => run_init(dir, cfg),
        Mode::Refresh => run_refresh(dir, cfg),
        Mode::Check => run_check(dir, cfg, base),
    }
}

/// Loads and validates a v2 ledger.
/// A debit count: a whole value stays an integer through a write, so a
/// hand-written `1` and the writer's bytes agree, and a CRAP score keeps its
/// fraction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Count {
    Int(i64),
    Float(f64),
}

impl Count {
    fn as_f64(self) -> f64 {
        match self {
            Count::Int(number) => number as f64,
            Count::Float(number) => number,
        }
    }
}

impl Serialize for Count {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Count::Int(number) => serializer.serialize_i64(*number),
            Count::Float(number) => serializer.serialize_f64(*number),
        }
    }
}

impl<'de> Deserialize<'de> for Count {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        match value {
            Value::Number(number) => match number.as_i64() {
                Some(whole) => Ok(Count::Int(whole)),
                None => number
                    .as_f64()
                    .map(Count::Float)
                    .ok_or_else(|| serde::de::Error::custom("a count must be a number")),
            },
            _ => Err(serde::de::Error::custom("a count must be a number")),
        }
    }
}

pub(crate) fn read_v2(ledger: &Path, cfg: &TopsConfig) -> Result<BaselineV2, String> {
    let raw = fs::read_to_string(ledger)
        .map_err(|err| format!("baseline {}: {err}", ledger.display()))?;
    parse_and_validate(&raw, cfg).map_err(|err| format!("baseline {}: {err}", ledger.display()))
}

/// CRAP scores recorded in `v2.functions`.
pub(crate) fn scores_from(v2: &BaselineV2) -> Vec<Score> {
    v2.functions
        .iter()
        .filter_map(|(key, &crap)| {
            let (file, function) = key.split_once("::")?;
            Some(Score {
                file: file.to_string(),
                function: function.to_string(),
                crap,
            })
        })
        .collect()
}

/// Parses JSON, validates against `baseline.schema.json`, checks crate match,
/// forbids line numbers, and checks canonical one-entry-per-line sorted keys.
pub(crate) fn parse_and_validate(raw: &str, cfg: &TopsConfig) -> Result<BaselineV2, String> {
    let v2 = parse_structure(raw, cfg)?;
    check_forms(raw, &v2)?;
    Ok(v2)
}

/// `--check`'s read: the form rule first, with the canonical first difference
/// appended, so every layout rejection names the line and the sha.
fn check_ledger(raw: &str, cfg: &TopsConfig) -> Result<BaselineV2, String> {
    let v2 = parse_structure(raw, cfg)?;
    let canonical = check_canonical_bytes(raw, &v2);
    match check_forms(raw, &v2) {
        Err(err) => Err(match canonical {
            Err(note) => format!("{err}\n  canonical form: {note}"),
            Ok(()) => err,
        }),
        Ok(()) => canonical.map(|()| v2),
    }
}

/// JSON, the schema, the serde shape and the crate name: everything that must
/// hold before a form or a byte can be judged.
fn parse_structure(raw: &str, cfg: &TopsConfig) -> Result<BaselineV2, String> {
    let body = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let doc: Value = serde_json::from_str(body).map_err(|err| format!("not valid JSON: {err}"))?;
    let schema_doc: Value = serde_json::from_str(BASELINE_SCHEMA_JSON)
        .map_err(|err| format!("bundled baseline.schema.json: {err}"))?;
    let errors = schema::validate(&schema_doc, &doc);
    if !errors.is_empty() {
        return Err(format!(
            "does not match schema/baseline.schema.json:\n  {}",
            errors.join("\n  ")
        ));
    }
    let v2: BaselineV2 =
        serde_json::from_value(doc).map_err(|err| format!("invalid baseline structure: {err}"))?;
    if v2.crate_name != cfg.crate_.name {
        return Err(format!(
            "crate {:?} does not match instance crate {:?}",
            v2.crate_name, cfg.crate_.name
        ));
    }
    Ok(v2)
}

/// The per-line rules: the layout of every object, the key forms, the two
/// scalar lines and the line endings.
fn check_forms(raw: &str, v2: &BaselineV2) -> Result<(), String> {
    for key in v2.functions.keys() {
        if has_line_number(key) {
            return Err(format!("key {key:?} contains a line number"));
        }
    }
    check_functions_layout(raw, &v2.functions)?;
    if let Some(coverage) = &v2.coverage {
        check_coverage_form(raw, coverage)?;
    }
    check_scalar_lines(raw, v2)?;
    check_section_forms(raw, v2)?;
    Ok(())
}

fn check_coverage_form(raw: &str, coverage: &CoverageLedger) -> Result<(), String> {
    if let Some(files) = &coverage.files {
        for key in files.keys() {
            if has_file_line_number(key) {
                return Err(format!("coverage.files key {key:?} contains a line number"));
            }
        }
        let keys: Vec<String> = files.keys().cloned().collect();
        check_object_layout(raw, "files", &keys, Some("coverage"))?;
    }
    Ok(())
}

/// `lints`: `<rel-file>::<lint>` keys, one per line, no zero counts.
/// The exact bytes `--init` and refresh write: the ledger struct through the
/// one serializer, two-space pretty, one trailing newline.
pub(crate) fn canonical_bytes(v2: &BaselineV2) -> Result<String, String> {
    let text = serde_json::to_string_pretty(v2).map_err(|err| err.to_string())?;
    Ok(format!("{text}\n"))
}

/// Byte equality with the canonical form. The per-line checks above give the
/// precise rule for a bad key or line; this catch-all sees what they cannot:
/// tab or mixed indentation, a blank line, a missing or extra final newline,
/// a byte-order mark and a different field order.
fn check_canonical_bytes(raw: &str, v2: &BaselineV2) -> Result<(), String> {
    let want = canonical_bytes(v2)?;
    if raw == want {
        return Ok(());
    }
    let sha = blob_sha(&want).unwrap_or_else(|| "unavailable (git)".to_string());
    Err(format!(
        "the ledger is not in canonical form: {}; the canonical form is {} bytes, blob sha {sha}",
        first_difference(raw, &want),
        want.len()
    ))
}

/// The first line that differs, 1-based, with both texts.
fn first_difference(raw: &str, want: &str) -> String {
    let found: Vec<&str> = raw.split('\n').collect();
    let expected: Vec<&str> = want.split('\n').collect();
    let pair = found
        .iter()
        .zip(expected.iter())
        .enumerate()
        .find(|(_, (got, want))| got != want);
    match pair {
        Some((index, (got, want))) => {
            format!("line {}: found {got:?}, expected {want:?}", index + 1)
        }
        None => tail_difference(&found, &expected),
    }
}

/// The shapes a line mismatch cannot see: an early end, trailing text, or the
/// final newline.
fn tail_difference(found: &[&str], expected: &[&str]) -> String {
    match found.len().cmp(&expected.len()) {
        std::cmp::Ordering::Less => format!(
            "line {}: the file ends early; expected {:?}",
            found.len() + 1,
            expected.get(found.len()).copied().unwrap_or("")
        ),
        std::cmp::Ordering::Greater => format!(
            "line {}: unexpected trailing text {:?}",
            expected.len() + 1,
            found.get(expected.len()).copied().unwrap_or("")
        ),
        std::cmp::Ordering::Equal => "the lines match and the final newline differs".to_string(),
    }
}

/// The canonical text's git blob sha, so a failure is reproducible with
/// `git hash-object --stdin`; `None` when git is not on PATH.
fn blob_sha(text: &str) -> Option<String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("git")
        .args(["hash-object", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(text.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Line endings and the two scalar lines, in canonical form.
fn check_scalar_lines(raw: &str, v2: &BaselineV2) -> Result<(), String> {
    if raw.contains('\r') {
        return Err("line endings must be LF, not CRLF".into());
    }
    let crate_line = format!(
        "  \"crate\": {}",
        serde_json::to_string(&v2.crate_name).map_err(|err| err.to_string())?
    );
    for line in [format!("  \"version\": {}", v2.version), crate_line] {
        if !raw.contains(&line) {
            return Err(format!(
                "top-level {line:?} is not in canonical form (one space after the colon)"
            ));
        }
    }
    Ok(())
}

fn check_section_forms(raw: &str, v2: &BaselineV2) -> Result<(), String> {
    if let Some(lints) = &v2.lints {
        check_lints_form(raw, lints)?;
    }
    if let Some(suppressions) = &v2.suppressions {
        check_suppressions_form(raw, suppressions)?;
    }
    Ok(())
}

fn check_lints_form(raw: &str, lints: &BTreeMap<String, Value>) -> Result<(), String> {
    for (key, count) in lints {
        if !lint_key_ok(key) {
            return Err(format!(
                "lints key {key:?} must be <rel-file>::<lint>, no line numbers"
            ));
        }
        if count.as_u64() == Some(0) {
            return Err(format!("lints key {key:?} is 0; remove the entry instead"));
        }
    }
    let keys: Vec<String> = lints.keys().cloned().collect();
    check_object_layout(raw, "lints", &keys, None)
}

/// `suppressions`: the four census forms, one per line, no zero counts.
fn check_suppressions_form(
    raw: &str,
    suppressions: &BTreeMap<String, Value>,
) -> Result<(), String> {
    for (key, count) in suppressions {
        if !suppression_key_ok(key) {
            return Err(format!(
                "suppressions key {key:?} must be <rel-file>::allow(<lint>), \
                 <rel-file>::expect(<lint>), <rel-file>::mutants::skip or \
                 .cargo-crap.toml::exclude"
            ));
        }
        if count.as_u64() == Some(0) {
            return Err(format!(
                "suppressions key {key:?} is 0; remove the entry instead"
            ));
        }
    }
    let keys: Vec<String> = suppressions.keys().cloned().collect();
    check_object_layout(raw, "suppressions", &keys, None)
}

fn lint_key_ok(key: &str) -> bool {
    let Some((file, lint)) = key.split_once("::") else {
        return false;
    };
    path_ok(file) && file.ends_with(".rs") && lint_ok(lint)
}

fn suppression_key_ok(key: &str) -> bool {
    let Some((file, rest)) = key.split_once("::") else {
        return false;
    };
    if file == ".cargo-crap.toml" {
        return rest == "exclude";
    }
    if !(path_ok(file) && file.ends_with(".rs")) {
        return false;
    }
    rest == "mutants::skip" || lint_argument(rest).is_some_and(lint_ok)
}

/// The lint inside `allow(<lint>)` or `expect(<lint>)`.
fn lint_argument(rest: &str) -> Option<&str> {
    ["allow(", "expect("]
        .iter()
        .find_map(|prefix| rest.strip_prefix(prefix)?.strip_suffix(')'))
}

/// A normalized forward-slash relative path: no backslash, colon, `#L` line
/// marker or whitespace, and no empty, `.` or `..` segment.
fn path_ok(file: &str) -> bool {
    !file.is_empty()
        && !file.contains(['\\', ':', '#'])
        && !file.chars().any(char::is_whitespace)
        && file
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// A lint path: an optional `clippy::` tool prefix and a snake_case name.
fn lint_ok(lint: &str) -> bool {
    let name = lint.strip_prefix("clippy::").unwrap_or(lint);
    !name.is_empty()
        && name != "clippy"
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The counts in a ledger section; the schema has already refused anything
/// that is not a positive integer.
fn section_counts(section: &BTreeMap<String, Value>) -> BTreeMap<String, u64> {
    section
        .iter()
        .filter_map(|(key, value)| value.as_u64().map(|count| (key.clone(), count)))
        .collect()
}

fn has_file_line_number(key: &str) -> bool {
    key.contains("#L") || has_colon_digits(key)
}

fn has_line_number(key: &str) -> bool {
    let Some((file, func)) = key.split_once("::") else {
        return true;
    };
    file.is_empty()
        || func.is_empty()
        || file.contains(':')
        || has_colon_digits(func)
        || key.contains("#L")
}

fn has_colon_digits(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices(':').any(|(idx, _)| {
        let prev_colon = idx.checked_sub(1).and_then(|prev| bytes.get(prev)) == Some(&b':');
        let next_digit = bytes.get(idx + 1).is_some_and(u8::is_ascii_digit);
        !prev_colon && next_digit
    })
}

/// Checks that `functions` entries in `raw` appear one per line and in
/// strictly sorted key order.
fn check_functions_layout(raw: &str, expected: &BTreeMap<String, f64>) -> Result<(), String> {
    let keys: Vec<String> = expected.keys().cloned().collect();
    check_object_layout(raw, "functions", &keys, None)
}

/// Why an object section named `field` could not be found in the ledger.
fn missing_object(field: &str, under: Option<&str>) -> String {
    match under {
        Some(parent) => format!("could not locate {parent}.{field} object"),
        None => format!("could not locate top-level {field} object"),
    }
}

fn check_object_layout(
    raw: &str,
    field: &str,
    want: &[String],
    under: Option<&str>,
) -> Result<(), String> {
    let body = object_body(raw, field, under).ok_or_else(|| missing_object(field, under))?;
    if !want.is_empty() && !body.contains('\n') {
        return Err(format!("non-empty {field} must place one entry per line"));
    }
    check_empty_section(field, want, body)?;
    let seen = layout_keys(field, body)?;
    if seen != want {
        return Err(format!(
            "{field} keys must be sorted lexicographically, one entry per line"
        ));
    }
    Ok(())
}

/// An empty section is `{}`, with nothing inside.
fn check_empty_section(field: &str, want: &[String], body: &str) -> Result<(), String> {
    if want.is_empty() && !body.is_empty() {
        return Err(format!("an empty {field} is `{{}}`, with nothing inside"));
    }
    Ok(())
}

fn layout_keys(field: &str, body: &str) -> Result<Vec<String>, String> {
    let mut seen = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim().trim_end_matches(',').trim();
        if trimmed.is_empty() {
            continue;
        }
        seen.push(parse_named_entry_line(field, trimmed)?);
    }
    Ok(seen)
}

fn object_body<'a>(raw: &'a str, field: &str, under: Option<&str>) -> Option<&'a str> {
    match under {
        Some(parent) => find_object_at_depth(find_top_object(raw, parent)?, field, 0),
        None => find_top_object(raw, field),
    }
}

fn parse_named_entry_line(field: &str, trimmed: &str) -> Result<String, String> {
    let Some((raw_key, raw_val)) = split_key_value(trimmed) else {
        return Err(format!(
            "{field} entry must be one `\"key\": number` per line: {trimmed}"
        ));
    };
    let key: String = serde_json::from_str(raw_key)
        .map_err(|err| format!("invalid {field} key {raw_key}: {err}"))?;
    let value: Value = serde_json::from_str(raw_val.trim()).map_err(|_| {
        format!(
            "{field} entry must have one value per line (found extra content on line: {trimmed})"
        )
    })?;
    let canonical = format!(
        "{}: {}",
        serde_json::to_string(&key).map_err(|err| err.to_string())?,
        serde_json::to_string(&value).map_err(|err| err.to_string())?
    );
    if trimmed != canonical {
        return Err(format!(
            "{field} entry must be `{canonical}`, with one space after the colon: {trimmed}"
        ));
    }
    Ok(key)
}

#[derive(Default)]
struct StrScan {
    depth: usize,
    in_str: bool,
    escape: bool,
}

impl StrScan {
    fn step(&mut self, ch: char) -> bool {
        if self.in_str {
            self.step_in_str(ch);
            return false;
        }
        match ch {
            '"' => self.in_str = true,
            '{' => self.depth += 1,
            '}' => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
        true
    }

    fn step_in_str(&mut self, ch: char) {
        if self.escape {
            self.escape = false;
        } else {
            self.escape = ch == '\\';
            self.in_str = ch != '"';
        }
    }
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    if !line.starts_with('"') {
        return None;
    }
    let mut scan = StrScan {
        depth: 0,
        in_str: true,
        escape: false,
    };
    for (idx, ch) in line.char_indices().skip(1) {
        if !scan.step(ch) && !scan.in_str {
            let rest = line.get(idx + 1..)?.trim_start();
            return Some((line.get(..=idx)?, rest.strip_prefix(':')?));
        }
    }
    None
}

#[cfg(test)]
fn find_functions_body(raw: &str) -> Option<&str> {
    find_top_object(raw, "functions")
}

fn find_top_object<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    find_object_at_depth(raw, name, 1)
}

fn find_object_at_depth<'a>(raw: &'a str, name: &str, key_depth: usize) -> Option<&'a str> {
    let mut scan = StrScan::default();
    for (idx, ch) in raw.char_indices() {
        let was_depth = scan.depth;
        if scan.step(ch) && ch == '"' && was_depth == key_depth {
            if let Some(body) = match_object_at(raw, idx, name) {
                return Some(body);
            }
        }
    }
    None
}

fn match_object_at<'a>(raw: &'a str, idx: usize, name: &str) -> Option<&'a str> {
    let quoted = format!("\"{name}\"");
    let tail = raw.get(idx..)?.strip_prefix(quoted.as_str())?.trim_start();
    let rest = tail.strip_prefix(':')?.trim_start();
    let open = raw.len() - rest.len();
    extract_braced(raw, open)
}

fn extract_braced(raw: &str, open: usize) -> Option<&str> {
    let slice = raw.get(open..)?.strip_prefix('{')?;
    let mut scan = StrScan {
        depth: 1,
        ..StrScan::default()
    };
    for (rel, ch) in slice.char_indices() {
        if scan.step(ch) && scan.depth == 0 {
            return slice.get(..rel);
        }
    }
    None
}

fn aggregate_scores(crap_raw: &str, dir: &Path, cfg: &TopsConfig) -> Result<BTreeMap<String, f64>> {
    let globs = cfg.gates.coverage.exclude_globs.clone().unwrap_or_default();
    let scope = Scope::new(dir, &crate_root(dir, &cfg.crate_.name), &globs);
    aggregate_scores_in_scope(crap_raw, cfg, &scope)
}

fn aggregate_scores_in_scope(
    crap_raw: &str,
    cfg: &TopsConfig,
    scope: &Scope,
) -> Result<BTreeMap<String, f64>> {
    let scores = crap_ratchet::production_scores(crap_raw, scope).map_err(|err| anyhow!(err))?;
    let today = exemptions::today();
    let live: Vec<_> = exemptions::for_layer(cfg.exemptions.as_ref(), "crap")
        .into_iter()
        .filter(|record| record.live(&today))
        .collect();
    let mut map = BTreeMap::new();
    for score in scores {
        if live
            .iter()
            .any(|e| e.covers(&score.file, Some(&score.function)))
        {
            continue;
        }
        let key = format!("{}::{}", score.file, score.function);
        map.entry(key)
            .and_modify(|prev: &mut f64| *prev = prev.max(score.crap))
            .or_insert(score.crap);
    }
    Ok(map)
}

fn over_cap_only(scores: BTreeMap<String, f64>, cap: Option<f64>) -> BTreeMap<String, f64> {
    let Some(cap) = cap else {
        return BTreeMap::new();
    };
    scores
        .into_iter()
        .filter(|(_, score)| *score > cap)
        .collect()
}

pub(crate) fn write_v2(out: &Path, v2: &BaselineV2) -> Result<()> {
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let text = canonical_bytes(v2).map_err(|err| anyhow!(err))?;
    fs::write(out, text).with_context(|| format!("write {}", out.display()))
}

fn read_report(report_dir: &Path) -> Result<Value> {
    let report_path = report_dir.join(REPORT_FILE);
    let raw = fs::read_to_string(&report_path).with_context(|| {
        format!(
            "read {}; run `cargo tops gate` first",
            report_path.display()
        )
    })?;
    serde_json::from_str(&raw).with_context(|| format!("parse {}", report_path.display()))
}

/// Refuse a report written by a partial `cargo tops gate --only` run: the
/// debt ledger needs every enabled layer, so `--init` and refresh wait for a
/// full gate.
fn partial_report_refuse(report: &Value) -> Option<String> {
    let only = report.get("only").and_then(Value::as_array)?;
    if only.is_empty() {
        return None;
    }
    let ids: Vec<&str> = only.iter().filter_map(Value::as_str).collect();
    Some(format!(
        "last gate was partial (--only {}); run a full `cargo tops gate` without --only first",
        ids.join(", ")
    ))
}

fn init_precheck(report: &Value) -> Result<(), String> {
    if let Some(msg) = partial_report_refuse(report) {
        return Err(msg);
    }
    if report.get("dry_run").and_then(Value::as_bool) == Some(true) {
        return Err("last gate was a --dry-run; run `cargo tops gate` first".into());
    }
    if !matches!(report.get("exit_code").and_then(Value::as_i64), Some(0 | 1)) {
        return Err("last gate did not complete execution; run `cargo tops gate` first".into());
    }
    let layers = report
        .get("layers")
        .and_then(Value::as_array)
        .ok_or_else(|| "report.json has no layers".to_string())?;
    layers.iter().try_for_each(check_init_layer)
}

fn check_init_layer(row: &Value) -> Result<(), String> {
    let id = row.get("id").and_then(Value::as_str).unwrap_or("");
    let verdict = row.get("verdict").and_then(Value::as_str).unwrap_or("");
    match id {
        "unit" | "doc" | "integration" | "property"
            if ["fail", "not-run", "tool-missing", "tool-mismatch"].contains(&verdict) =>
        {
            Err(format!("layer {id} did not pass ({verdict}) in last gate"))
        }
        "crap" if invalid_init_measured(verdict, row) => Err(format!(
            "crap layer did not produce a valid report ({verdict})"
        )),
        "coverage" if invalid_init_measured(verdict, row) => Err(format!(
            "coverage layer did not produce a valid report ({verdict})"
        )),
        _ => Ok(()),
    }
}

fn invalid_init_measured(verdict: &str, row: &Value) -> bool {
    verdict != "pass" && (verdict != "fail" || row.get("judged").is_none())
}

pub(crate) fn read_last_crap_scores(
    dir: &Path,
    cfg: &TopsConfig,
    report_dir: &Path,
) -> Result<BTreeMap<String, f64>> {
    let source = report_dir.join(steps::CRAP);
    let raw = fs::read_to_string(&source).with_context(|| {
        format!(
            "read {}; run `cargo tops gate` with the crap layer first",
            source.display()
        )
    })?;
    if raw.trim().is_empty() {
        return Err(anyhow!("{} is empty", source.display()));
    }
    aggregate_scores(&raw, dir, cfg)
}

pub(crate) fn read_last_coverage_debt(
    dir: &Path,
    cfg: &TopsConfig,
    report_dir: &Path,
) -> Result<Option<CoverageLedger>> {
    if !coverage_floor::floors_set(&cfg.gates.coverage) {
        return Ok(None);
    }
    let (files, live) = last_coverage_files(dir, cfg, report_dir)?;
    if files.is_empty() {
        return Err(anyhow!(
            "{} has no production files; run `cargo tops gate` with the coverage layer first",
            report_dir.join(steps::SUMMARY).display()
        ));
    }
    Ok(coverage_floor::debt_snapshot(
        &files,
        &cfg.gates.coverage,
        &live,
    ))
}

fn last_coverage_files(
    dir: &Path,
    cfg: &TopsConfig,
    report_dir: &Path,
) -> Result<(
    Vec<coverage_floor::FileCoverage>,
    Vec<exemptions::Exemption>,
)> {
    let source = report_dir.join(steps::SUMMARY);
    let raw = fs::read_to_string(&source).with_context(|| {
        format!(
            "read {}; run `cargo tops gate` with the coverage layer first",
            source.display()
        )
    })?;
    if raw.trim().is_empty() {
        return Err(anyhow!("{} is empty", source.display()));
    }
    let globs = cfg.gates.coverage.exclude_globs.clone().unwrap_or_default();
    let scope = Scope::new(dir, &crate_root(dir, &cfg.crate_.name), &globs);
    let files = coverage_floor::production_files(&raw, &scope).map_err(|err| anyhow!(err))?;
    let today = exemptions::today();
    let live: Vec<_> = exemptions::for_layer(cfg.exemptions.as_ref(), "coverage")
        .into_iter()
        .filter(|record| record.live(&today))
        .collect();
    Ok((files, live))
}

fn artifact_report(dir: &Path) -> Result<(PathBuf, Value)> {
    let report_dir = std::path::absolute(laws::artifact_dir(dir))
        .with_context(|| format!("resolve the report dir of {}", dir.display()))?;
    let report = read_report(&report_dir)?;
    Ok((report_dir, report))
}

/// The `lints` and `suppressions` sections together.
type Sections = (BTreeMap<String, Value>, BTreeMap<String, Value>);

/// The two ratchet sections from the last gate's static-lint artifacts. Both
/// are always written, `{}` when the census is empty.
fn init_static(
    dir: &Path,
    cfg: &TopsConfig,
    report: &Value,
    report_dir: &Path,
) -> Result<Sections, String> {
    let (lints, suppressions) = read_static_artifacts(dir, cfg, report, report_dir)?;
    Ok((json_counts(&lints), json_counts(&suppressions)))
}

fn json_counts(ledger: &CountLedger) -> BTreeMap<String, Value> {
    ledger
        .map
        .iter()
        .map(|(key, &count)| (key.clone(), Value::from(count)))
        .collect()
}

/// The last gate's `lints.json` and `suppressions.json`. Refuses when
/// static-lint does not count on this instance, did not run, or wrote no
/// artifacts, so a ledger never records debt the gate did not measure.
fn read_static_artifacts(
    dir: &Path,
    cfg: &TopsConfig,
    report: &Value,
    report_dir: &Path,
) -> Result<(CountLedger, CountLedger), String> {
    if !lint_ratchet::use_cap_lints_warn(cfg, dir) {
        return Err("static-lint does not count on this instance; keep enforce: ratchet (or a live advisory ledger) to adopt the lint ledger".into());
    }
    if !layer_ran(report, "static-lint") {
        return Err(
            "the last gate did not run the static-lint layer; run `cargo tops gate` first".into(),
        );
    }
    let lints = lint_ratchet::read_ledger(&report_dir.join(LINTS)).map_err(|err| {
        format!("static-lint wrote no {LINTS}; run `cargo tops gate` first ({err})")
    })?;
    let suppressions =
        lint_ratchet::read_ledger(&report_dir.join(SUPPRESSIONS)).map_err(|err| {
            format!("static-lint wrote no {SUPPRESSIONS}; run `cargo tops gate` first ({err})")
        })?;
    for key in lints.map.keys().chain(suppressions.map.keys()) {
        let file = key.split("::").next().unwrap_or("");
        if !dir.join(file).is_file() {
            return Err(format!(
                "static-lint artifact key {key} names {file}, which is not in the instance; \
                 the artifacts are stale or from another crate: run `cargo tops gate` first"
            ));
        }
    }
    Ok((lints, suppressions))
}

/// Why `--init` must not write, if it must not.
fn init_refuse(cfg: &TopsConfig, out: &Path) -> Option<String> {
    if cfg.enforce == Some(Enforce::Advisory) {
        return Some("`cargo tops baseline --init` is refused under enforce: advisory".into());
    }
    out.exists().then(|| {
        format!(
            "baseline {} already exists; run `cargo tops baseline` to refresh",
            out.display()
        )
    })
}

fn run_init(dir: &Path, cfg: &TopsConfig) -> Result<ExitCode> {
    let out = path(dir, cfg);
    if let Some(msg) = init_refuse(cfg, &out) {
        eprintln!("error: {msg}");
        return Ok(ExitCode::from(1));
    }
    let (report_dir, report) = artifact_report(dir)?;
    match init_build(dir, cfg, &report_dir, &report) {
        Ok(v2) => {
            init_write(&out, &v2, v2.functions.len())?;
            Ok(ExitCode::SUCCESS)
        }
        Err(msg) => {
            eprintln!("error: {msg}");
            Ok(ExitCode::from(1))
        }
    }
}

/// The ledger `--init` writes, from the last gate's report and artifacts.
fn init_build(
    dir: &Path,
    cfg: &TopsConfig,
    report_dir: &Path,
    report: &Value,
) -> Result<BaselineV2, String> {
    init_precheck(report)?;
    let judged = judged_from_report(cfg, report);
    let functions =
        init_functions(dir, cfg, report_dir, judged).map_err(|err| format!("{err:#}"))?;
    let coverage = init_coverage(dir, cfg, report_dir, judged).map_err(|err| format!("{err:#}"))?;
    let (lints, suppressions) = init_static(dir, cfg, report, report_dir)?;
    Ok(BaselineV2 {
        version: 2,
        crate_name: cfg.crate_.name.clone(),
        functions,
        coverage,
        lints: Some(lints),
        suppressions: Some(suppressions),
        exemptions: None,
        regressions: None,
    })
}

fn init_write(out: &Path, v2: &BaselineV2, count: usize) -> Result<()> {
    write_v2(out, v2)?;
    println!(
        "wrote {} ({count} over-cap functions, {} lint counts, {} suppressions)",
        out.display(),
        v2.lints.as_ref().map_or(0, BTreeMap::len),
        v2.suppressions.as_ref().map_or(0, BTreeMap::len),
    );
    Ok(())
}

fn gate_passed(report: &Value) -> bool {
    report.get("ok").and_then(Value::as_bool) == Some(true)
        && report.get("exit_code").and_then(Value::as_i64) == Some(0)
        && report.get("dry_run").and_then(Value::as_bool) != Some(true)
}

#[cfg(test)]
fn crap_layer_passed(report: &Value) -> bool {
    layer_passed(report, "crap")
}

fn layer_passed(report: &Value, id: &str) -> bool {
    layer_verdict(report, id, "pass")
}

fn layer_ran(report: &Value, id: &str) -> bool {
    layer_verdict(report, id, "pass") || layer_verdict(report, id, "fail")
}

fn layer_verdict(report: &Value, id: &str, want: &str) -> bool {
    report
        .get("layers")
        .and_then(Value::as_array)
        .is_some_and(|layers| {
            layers.iter().any(|layer| {
                layer.get("id").and_then(Value::as_str) == Some(id)
                    && layer.get("verdict").and_then(Value::as_str) == Some(want)
            })
        })
}

fn judged_from_report(cfg: &TopsConfig, report: &Value) -> coverage_floor::JudgedLayers {
    coverage_floor::JudgedLayers::of(
        cfg,
        coverage_floor::LayerRan {
            coverage: layer_ran(report, "coverage"),
            crap: layer_ran(report, "crap"),
        },
    )
}

fn init_functions(
    dir: &Path,
    cfg: &TopsConfig,
    report_dir: &Path,
    judged: coverage_floor::JudgedLayers,
) -> Result<BTreeMap<String, f64>> {
    if judged.crap {
        Ok(over_cap_only(
            read_last_crap_scores(dir, cfg, report_dir)?,
            cfg.gates.crap.cap(),
        ))
    } else {
        Ok(BTreeMap::new())
    }
}

fn init_coverage(
    dir: &Path,
    cfg: &TopsConfig,
    report_dir: &Path,
    judged: coverage_floor::JudgedLayers,
) -> Result<Option<CoverageLedger>> {
    if judged.coverage {
        read_last_coverage_debt(dir, cfg, report_dir)
    } else {
        Ok(None)
    }
}

struct RefreshReady {
    existing: BaselineV2,
    crap: Option<BTreeMap<String, f64>>,
    report_dir: PathBuf,
    coverage_judged: bool,
    static_lint_judged: bool,
    report: Value,
}

enum RefreshInput {
    Ready(Box<RefreshReady>),
    Stop(ExitCode),
}

fn load_refresh_inputs(dir: &Path, cfg: &TopsConfig, out: &Path) -> Result<RefreshInput> {
    if let Some(msg) = refresh_refuse(cfg, out) {
        eprintln!("error: {msg}");
        return Ok(RefreshInput::Stop(ExitCode::from(1)));
    }
    let (report_dir, report) = artifact_report(dir)?;
    if let Some(msg) = partial_report_refuse(&report) {
        eprintln!("error: {msg}");
        return Ok(RefreshInput::Stop(ExitCode::from(1)));
    }
    if let Some(msg) = refresh_report_refuse(cfg, &report) {
        eprintln!("error: {msg}");
        return Ok(RefreshInput::Stop(ExitCode::from(1)));
    }
    let raw_old = fs::read_to_string(out).with_context(|| format!("read {}", out.display()))?;
    let existing = parse_and_validate(&raw_old, cfg)
        .map_err(|err| anyhow!("baseline {}: {err}", out.display()))?;
    let judged = judged_from_report(cfg, &report);
    let crap = if judged.crap {
        Some(read_last_crap_scores(dir, cfg, &report_dir)?)
    } else {
        None
    };
    Ok(RefreshInput::Ready(Box::new(RefreshReady {
        existing,
        crap,
        report_dir,
        coverage_judged: judged.coverage,
        static_lint_judged: lint_ratchet::use_cap_lints_warn(cfg, dir),
        report,
    })))
}

fn refresh_refuse(cfg: &TopsConfig, out: &Path) -> Option<String> {
    if cfg.enforce == Some(Enforce::Advisory) {
        return Some("`cargo tops baseline` is refused under enforce: advisory".into());
    }
    (!out.exists()).then(|| {
        format!(
            "missing baseline {}; run `cargo tops baseline --init`",
            out.display()
        )
    })
}

fn refresh_report_refuse(cfg: &TopsConfig, report: &Value) -> Option<String> {
    if report.get("dry_run").and_then(Value::as_bool) == Some(true) {
        return Some("last gate was a --dry-run; run `cargo tops gate` first".into());
    }
    if !gate_passed(report) {
        return Some(
            "last gate did not pass; baseline refresh writes only after a passing gate".into(),
        );
    }
    let judged = judged_from_report(cfg, report);
    if judged.crap && !layer_passed(report, "crap") {
        return Some(
            "last gate did not pass the crap layer; baseline refresh writes only after a passing crap layer".into(),
        );
    }
    (judged.coverage && !layer_passed(report, "coverage")).then(|| {
        "last gate did not pass the coverage layer; baseline refresh writes only after a passing coverage layer".into()
    })
}

fn run_refresh(dir: &Path, cfg: &TopsConfig) -> Result<ExitCode> {
    let out = path(dir, cfg);
    match load_refresh_inputs(dir, cfg, &out)? {
        RefreshInput::Ready(ready) => write_refresh(dir, cfg, &out, *ready),
        RefreshInput::Stop(code) => Ok(code),
    }
}

fn write_refresh(
    dir: &Path,
    cfg: &TopsConfig,
    out: &Path,
    ready: RefreshReady,
) -> Result<ExitCode> {
    let (rises, updated) = refresh_functions(&ready.existing.functions, ready.crap.as_ref(), cfg);
    let cov = refresh_coverage(dir, cfg, &ready)?;
    let lint = refresh_lints(dir, cfg, &ready)?;
    if !rises.is_empty() || !cov.problems.is_empty() || !lint.problems.is_empty() {
        for msg in rises
            .iter()
            .chain(cov.problems.iter())
            .chain(lint.problems.iter())
        {
            eprintln!("error: baseline refresh refused: {msg}");
        }
        return Ok(ExitCode::from(1));
    }
    let count = updated.len();
    let v2 = BaselineV2 {
        functions: updated,
        coverage: cov.next,
        lints: lint.lints,
        suppressions: lint.suppressions,
        ..ready.existing
    };
    write_v2(out, &v2)?;
    println!(
        "wrote {} ({count} over-cap functions, {} lint counts, {} suppressions)",
        out.display(),
        v2.lints.as_ref().map_or(0, BTreeMap::len),
        v2.suppressions.as_ref().map_or(0, BTreeMap::len),
    );
    Ok(ExitCode::SUCCESS)
}

fn refresh_functions(
    existing: &BTreeMap<String, f64>,
    current: Option<&BTreeMap<String, f64>>,
    cfg: &TopsConfig,
) -> (Vec<String>, BTreeMap<String, f64>) {
    match current {
        Some(scores) => {
            let cap = cfg.gates.crap.cap();
            (
                refresh_rises(existing, scores, cap),
                next_functions(existing, scores, cap),
            )
        }
        None => (Vec::new(), existing.clone()),
    }
}

fn refresh_coverage(dir: &Path, cfg: &TopsConfig, ready: &RefreshReady) -> Result<CovRefresh> {
    if ready.coverage_judged {
        coverage_refresh(
            dir,
            cfg,
            ready.existing.coverage.as_ref(),
            &ready.report_dir,
        )
    } else {
        Ok(CovRefresh {
            problems: Vec::new(),
            next: ready.existing.coverage.clone(),
        })
    }
}

struct CovRefresh {
    problems: Vec<String>,
    next: Option<CoverageLedger>,
}

/// The two ratchet sections after a refresh: shared keys keep the lower count,
/// keys the census no longer reports are removed, and an absent section is
/// adopted whole.
struct LintRefresh {
    problems: Vec<String>,
    lints: Option<BTreeMap<String, Value>>,
    suppressions: Option<BTreeMap<String, Value>>,
}

fn refresh_lints(dir: &Path, cfg: &TopsConfig, ready: &RefreshReady) -> Result<LintRefresh> {
    if !ready.static_lint_judged {
        return Ok(LintRefresh {
            problems: Vec::new(),
            lints: ready.existing.lints.clone(),
            suppressions: ready.existing.suppressions.clone(),
        });
    }
    let (lints, suppressions) =
        match read_static_artifacts(dir, cfg, &ready.report, &ready.report_dir) {
            Ok(pair) => pair,
            Err(msg) => {
                return Ok(LintRefresh {
                    problems: vec![msg],
                    lints: ready.existing.lints.clone(),
                    suppressions: ready.existing.suppressions.clone(),
                });
            }
        };
    let (mut problems, next_lints) = next_section("lints", ready.existing.lints.as_ref(), &lints);
    let (suppression_problems, next_suppressions) = next_section(
        "suppressions",
        ready.existing.suppressions.as_ref(),
        &suppressions,
    );
    problems.extend(suppression_problems);
    Ok(LintRefresh {
        problems,
        lints: next_lints,
        suppressions: next_suppressions,
    })
}

fn next_section(
    what: &str,
    old: Option<&BTreeMap<String, Value>>,
    current: &CountLedger,
) -> (Vec<String>, Option<BTreeMap<String, Value>>) {
    let Some(old) = old else {
        return (Vec::new(), Some(json_counts(current)));
    };
    let old = section_counts(old);
    let mut problems = Vec::new();
    let mut next = BTreeMap::new();
    for (key, &count) in &current.map {
        match old.get(key).copied() {
            Some(was) if count > was => {
                problems.push(format!("{what}: {key} rose from {was} to {count}"));
            }
            Some(was) => {
                next.insert(key.clone(), Value::from(count.min(was)));
            }
            None => problems.push(format!("{what}: {key} is {count} and not in baseline")),
        }
    }
    (problems, Some(next))
}

fn coverage_refresh(
    dir: &Path,
    cfg: &TopsConfig,
    old: Option<&CoverageLedger>,
    report_dir: &Path,
) -> Result<CovRefresh> {
    if !coverage_floor::floors_set(&cfg.gates.coverage) {
        return Ok(CovRefresh {
            problems: Vec::new(),
            next: None,
        });
    }
    let (files, live) = last_coverage_files(dir, cfg, report_dir)?;
    Ok(CovRefresh {
        problems: coverage_floor::refresh_problems(old, &files, &cfg.gates.coverage, &live),
        next: coverage_floor::next_coverage(old, &files, &cfg.gates.coverage, &live),
    })
}

fn refresh_rises(
    old: &BTreeMap<String, f64>,
    current: &BTreeMap<String, f64>,
    cap: Option<f64>,
) -> Vec<String> {
    let mut rises = Vec::new();
    for (key, &score) in current {
        if let Some(&was) = old.get(key) {
            if score > was + EPSILON {
                rises.push(format!("{key} rose from {was:.2} to {score:.2}"));
            }
        } else if cap.is_some_and(|c| score > c) {
            rises.push(format!(
                "{key} is over cap ({score:.2}) and not in baseline"
            ));
        }
    }
    rises
}

fn next_functions(
    old: &BTreeMap<String, f64>,
    current: &BTreeMap<String, f64>,
    cap: Option<f64>,
) -> BTreeMap<String, f64> {
    let Some(cap) = cap else {
        return BTreeMap::new();
    };
    current
        .iter()
        .filter_map(|(key, &cur)| {
            (cur > cap)
                .then(|| old.get(key).map(|&was| (key.clone(), cur.min(was))))
                .flatten()
        })
        .collect()
}

fn validate_local_v2(cur_path: &Path, cfg: &TopsConfig) -> Result<Option<BaselineV2>> {
    let cur_raw = fs::read_to_string(cur_path)
        .map_err(|err| anyhow!("read {}: {err}", cur_path.display()))?;
    let cur = match check_ledger(&cur_raw, cfg) {
        Ok(v2) => v2,
        Err(err) => {
            eprintln!("error: baseline {}: {err}", cur_path.display());
            return Ok(None);
        }
    };
    let mut form_errors = check_cap_entries(&cur.functions, cfg.gates.crap.cap());
    if let Some(coverage) = &cur.coverage {
        form_errors.extend(coverage_floor::over_floor_problems(
            coverage,
            &cfg.gates.coverage,
        ));
    }
    if form_errors.is_empty() {
        return Ok(Some(cur));
    }
    for err in form_errors {
        eprintln!("error: {err}");
    }
    Ok(None)
}

fn run_check(dir: &Path, cfg: &TopsConfig, base: Option<&str>) -> Result<ExitCode> {
    let base_ref = base.unwrap_or("HEAD");
    let cur_path = path(dir, cfg);
    if !cur_path.exists() {
        return check_missing_ledger(dir, cfg, &cur_path, base_ref);
    }
    let Some(cur) = validate_local_v2(&cur_path, cfg)? else {
        return Ok(ExitCode::from(1));
    };
    let Some(old) = load_compared_ledger(dir, cfg, base_ref)? else {
        println!("first ledger (no compared baseline at {base_ref}): form valid");
        return Ok(ExitCode::SUCCESS);
    };
    Ok(compare_against(&cur_path, &cur, &old, base_ref))
}

/// `--check` when the guide file is absent: only ratchet needs a ledger; a
/// deleted ratchet ledger is a refusal, not a first ledger.
fn check_missing_ledger(
    dir: &Path,
    cfg: &TopsConfig,
    cur_path: &Path,
    base_ref: &str,
) -> Result<ExitCode> {
    if cfg.enforce != Some(Enforce::Ratchet) {
        let mode = cfg.enforce.map_or("not set", Enforce::as_str);
        println!(
            "no baseline ledger at {} (enforce: {mode}): nothing to check",
            cur_path.display()
        );
        return Ok(ExitCode::SUCCESS);
    }
    if load_compared_ledger(dir, cfg, base_ref)?.is_some() {
        eprintln!(
            "error: baseline ledger deleted: {} is missing, but {base_ref} has one; \
             deleting the file is not a reset (PROTOCOL.md §2.3, §16.2)",
            cur_path.display()
        );
        return Ok(ExitCode::from(1));
    }
    println!("first ledger (no compared baseline at {base_ref}): no ledger in the worktree yet");
    Ok(ExitCode::SUCCESS)
}

fn compare_against(
    cur_path: &Path,
    cur: &BaselineV2,
    old: &BaselineV2,
    base_ref: &str,
) -> ExitCode {
    let mut offenders = compare_functions(cur, old);
    offenders.extend(compare_coverage(cur, old));
    let sections = compare_sections(cur, old);
    offenders.extend(sections.offenders);
    offenders.extend(duplicate_regressions(cur));
    for note in sections.notes {
        println!("{note}");
    }
    if offenders.is_empty() {
        println!(
            "ok: {} ({} entries checked against {base_ref})",
            cur_path.display(),
            cur.functions.len()
        );
        return ExitCode::SUCCESS;
    }
    for msg in offenders {
        eprintln!("error: baseline regression without record: {msg}");
    }
    ExitCode::from(1)
}

fn check_cap_entries(functions: &BTreeMap<String, f64>, cap: Option<f64>) -> Vec<String> {
    let mut errs = Vec::new();
    match cap {
        Some(cap) => {
            for (key, &score) in functions {
                if score <= cap {
                    errs.push(format!(
                        "{key} ({score:.2}) is at or under CRAP cap {cap}; remove it from functions"
                    ));
                }
            }
        }
        None if !functions.is_empty() => {
            errs.push("instance has no CRAP cap, so baseline functions must be empty".into());
        }
        None => {}
    }
    errs
}

fn load_compared_ledger(
    dir: &Path,
    cfg: &TopsConfig,
    base_ref: &str,
) -> Result<Option<BaselineV2>> {
    let top = git_stdout(dir, &["rev-parse", "--show-toplevel"])?;
    let commit = git_stdout(
        dir,
        &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
    )?;
    let abs_dir = dir
        .canonicalize()
        .with_context(|| format!("canonicalize {}", dir.display()))?;
    let abs_top = Path::new(&top)
        .canonicalize()
        .with_context(|| format!("canonicalize {top}"))?;
    let inst_rel = abs_dir
        .strip_prefix(&abs_top)
        .map_err(|_| anyhow!("{} is outside git root {top}", dir.display()))?;
    let yaml_git = git_rel(inst_rel, "rust-tops.yaml");
    let old_rel = if git_exists(dir, &commit, &yaml_git) {
        let yaml_raw = git_show(dir, &commit, &yaml_git)?;
        let old_cfg: TopsConfig = serde_saphyr::from_str_with_options(
            &yaml_raw,
            serde_saphyr::options! { strict_booleans: true },
        )
        .with_context(|| format!("parse {commit}:{yaml_git}"))?;
        old_cfg.baseline.unwrap_or_else(|| DEFAULT_BASELINE.into())
    } else {
        DEFAULT_BASELINE.into()
    };
    let old_git = git_rel(inst_rel, &old_rel);
    if !git_exists(dir, &commit, &old_git) {
        return Ok(None);
    }
    let old_raw = git_show(dir, &commit, &old_git)?;
    let old_v2 =
        parse_and_validate(&old_raw, cfg).map_err(|err| anyhow!("{commit}:{old_git}: {err}"))?;
    Ok(Some(old_v2))
}

fn compare_functions(cur: &BaselineV2, old: &BaselineV2) -> Vec<String> {
    let mut offenders = Vec::new();
    for (key, &cur_val) in &cur.functions {
        let old_val = old.functions.get(key).copied();
        let grew = old_val.is_none_or(|was| cur_val > was);
        if grew
            && !has_regression(
                cur.regressions.as_deref(),
                "functions",
                key,
                old_val,
                cur_val,
            )
        {
            let from = old_val.map_or_else(|| "absent".to_string(), |v| format!("{v:.2}"));
            offenders.push(format!("{key} ({from} -> {cur_val:.2})"));
        }
    }
    offenders
}

/// A rise or a new key, unless an exact record covers it.
fn compare_counts(
    what: &str,
    cur: &BTreeMap<String, Value>,
    old: &BTreeMap<String, Value>,
    records: Option<&[Regression]>,
    diff: &mut SectionDiff,
) {
    let cur = section_counts(cur);
    let old = section_counts(old);
    for (key, &count) in &cur {
        let was = old.get(key).copied();
        let grew = was.is_none_or(|was| count > was);
        if grew && !has_regression(records, what, key, was.map(|v| v as f64), count as f64) {
            let from = was.map_or_else(|| "absent".to_string(), |v| v.to_string());
            diff.offenders
                .push(format!("{what} {key} ({from} -> {count})"));
        }
    }
}

/// A record may cover one rise: two identical records are refused, so a rise
/// can never be covered twice.
fn duplicate_regressions(v2: &BaselineV2) -> Vec<String> {
    let Some(records) = v2.regressions.as_deref() else {
        return Vec::new();
    };
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut dups = Vec::new();
    for rec in records {
        let id = format!("{}|{}|{:?}|{:?}", rec.kind, rec.key, rec.from, rec.to);
        let count = seen.entry(id).or_insert(0);
        *count += 1;
        if *count == 2 {
            dups.push(format!(
                "{} {} has more than one identical regressions record",
                rec.kind, rec.key
            ));
        }
    }
    dups
}

#[derive(Default)]
struct SectionDiff {
    offenders: Vec<String>,
    notes: Vec<String>,
}

fn compare_sections(cur: &BaselineV2, old: &BaselineV2) -> SectionDiff {
    let mut diff = SectionDiff::default();
    compare_section(
        "lints",
        cur.lints.as_ref(),
        old.lints.as_ref(),
        cur.regressions.as_deref(),
        &mut diff,
    );
    compare_section(
        "suppressions",
        cur.suppressions.as_ref(),
        old.suppressions.as_ref(),
        cur.regressions.as_deref(),
        &mut diff,
    );
    diff
}

/// A rise or a new key needs an exact `regressions` record; an adopted section
/// cannot be deleted; the first adoption of a section the base lacks is
/// accepted, and said so.
fn compare_section(
    what: &str,
    cur: Option<&BTreeMap<String, Value>>,
    old: Option<&BTreeMap<String, Value>>,
    records: Option<&[Regression]>,
    diff: &mut SectionDiff,
) {
    match (cur, old) {
        (None, Some(_)) => diff.offenders.push(format!(
            "{what}: the adopted section was deleted; an adopted section stays"
        )),
        (Some(_), None) => diff
            .notes
            .push(format!("ok: {what} is adopted for the first time")),
        (Some(cur), Some(old)) => compare_counts(what, cur, old, records, diff),
        (None, None) => {}
    }
}

fn compare_coverage(cur: &BaselineV2, old: &BaselineV2) -> Vec<String> {
    coverage_floor::coverage_deltas(cur.coverage.as_ref(), old.coverage.as_ref())
        .into_iter()
        .filter(|delta| {
            !has_regression(
                cur.regressions.as_deref(),
                delta.kind,
                &delta.key,
                delta.from,
                delta.to,
            )
        })
        .map(|delta| {
            let from = delta
                .from
                .map_or_else(|| "absent".to_string(), |v| format!("{v:.2}"));
            format!("{} {} ({from} -> {:.2})", delta.kind, delta.key, delta.to)
        })
        .collect()
}

fn has_regression(
    records: Option<&[Regression]>,
    kind: &str,
    key: &str,
    from: Option<f64>,
    to: f64,
) -> bool {
    records.unwrap_or_default().iter().any(|rec| {
        rec.kind == kind
            && rec.key == key
            && same_opt(rec.from.map(Count::as_f64), from)
            && same_val(rec.to.as_f64(), to)
    })
}

fn same_opt(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => same_val(x, y),
        _ => false,
    }
}

fn same_val(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn git_stdout(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .with_context(|| format!("spawn git {}", args.join(" ")))?;
    if !out.status.success() {
        return Err(anyhow!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_exists(dir: &Path, commit: &str, rel: &str) -> bool {
    Command::new("git")
        .args(["cat-file", "-e", &format!("{commit}:{rel}")])
        .current_dir(dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn git_show(dir: &Path, commit: &str, rel: &str) -> Result<String> {
    let out = Command::new("git")
        .args(["show", &format!("{commit}:{rel}")])
        .current_dir(dir)
        .output()
        .with_context(|| format!("git show {commit}:{rel}"))?;
    if !out.status.success() {
        return Err(anyhow!(
            "git show {commit}:{rel} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|err| anyhow!("{commit}:{rel} not UTF-8: {err}"))
}

fn git_rel(inst_rel: &Path, rel: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for comp in inst_rel.join(rel).components() {
        match comp {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::{
        aggregate_scores_in_scope, check_cap_entries, compare_functions, has_line_number,
        next_functions, over_cap_only, parse_and_validate, refresh_rises, BASELINE_SCHEMA_JSON,
    };
    use crate::config::{CoverageGate, CrapGate, Gates, MutationGate, Protocol, TopsConfig};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::path::Path;

    #[expect(
        clippy::too_many_lines,
        reason = "one config fixture covers every gate field the baseline tests compare"
    )]
    fn cfg_for(name: &str) -> TopsConfig {
        TopsConfig {
            protocol: Protocol {
                id: "rust-tops".into(),
                version: "1.5.0".into(),
            },
            enforce: None,
            advisory: None,
            baseline: None,
            crate_: crate::config::Crate {
                name: name.into(),
                class: "library-core".into(),
                hot_paths: Vec::new(),
            },
            layers: Vec::new(),
            gates: Gates {
                coverage: CoverageGate {
                    line_min_pct: Some(95.0),
                    region_min_pct: Some(90.0),
                    per_file_line_min_pct: Some(90.0),
                    exclude_globs: None,
                    patch_line_min_pct: None,
                },
                crap: CrapGate {
                    threshold: Some(6.0),
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
                    pr_budget_seconds: None,
                },
                base_ref: None,
                property: None,
                acceptance: None,
                snapshot: None,
                compile_fail: None,
                fuzz: None,
                formal: None,
                complexity: None,
            },
            density: json!({}),
            performance: None,
            agent: None,
            exemptions: None,
        }
    }

    #[test]
    fn vendored_baseline_schema_matches_workspace() {
        let workspace =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/baseline.schema.json");
        let raw = std::fs::read_to_string(workspace).expect("workspace baseline.schema.json");
        assert_eq!(BASELINE_SCHEMA_JSON, raw);
        let doc: Value = serde_json::from_str(BASELINE_SCHEMA_JSON).expect("json");
        assert_eq!(doc.get("type").and_then(Value::as_str), Some("object"));
    }

    #[test]
    fn the_key_forms_name_their_shape() {
        assert!(super::lint_key_ok("src/a.rs::clippy::unwrap_used"));
        assert!(super::lint_key_ok("src/a.rs::dead_code"));
        assert!(!super::lint_key_ok("::clippy::todo"), "no file");
        assert!(!super::lint_key_ok("src/a.rs::Bad-Lint"), "not snake_case");
        assert!(!super::lint_key_ok("not-a-key"));
        assert!(super::suppression_key_ok("src/a.rs::allow(clippy::todo)"));
        assert!(super::suppression_key_ok("src/a.rs::expect(dead_code)"));
        assert!(super::suppression_key_ok("src/a.rs::mutants::skip"));
        assert!(super::suppression_key_ok(".cargo-crap.toml::exclude"));
        assert!(!super::suppression_key_ok("src/a.rs::deny(clippy::todo)"));
        assert!(!super::suppression_key_ok("src/a.rs::exclude"));
        assert!(!super::suppression_key_ok("src/a.rs::allow()"));
        assert!(!super::suppression_key_ok("src/a.txt::allow(clippy::todo)"));
        assert!(super::path_ok("src/a.rs"));
        assert!(!super::path_ok(""));
        assert!(!super::path_ok("/abs.rs"));
        assert!(!super::path_ok("a:b"));
        assert!(!super::path_ok("src/../a.rs"));
        assert!(!super::path_ok("./src/a.rs"));
        assert!(!super::path_ok("src\\a.rs"));
        assert!(!super::path_ok("src/a.rs#L1"));
        assert!(!super::path_ok("src/a.rs "));
        assert!(!super::lint_key_ok("src/a.rs#L1::clippy::unwrap_used"));
        assert!(!super::lint_key_ok("src/a.rs ::clippy::unwrap_used"));
        assert!(!super::lint_key_ok("./src/a.rs::clippy::unwrap_used"));
        assert!(!super::suppression_key_ok(
            ".cargo-crap.toml::mutants::skip"
        ));
        assert!(!super::suppression_key_ok("src/a.rs::mutants::skip "));
        assert!(super::lint_ok("clippy::unwrap_used"));
        assert!(super::lint_ok("dead_code"));
        assert!(!super::lint_ok(""));
        assert!(!super::lint_ok("clippy"));
        assert!(!super::lint_ok("clippy::clippy::x"));
    }

    #[test]
    fn a_section_line_and_the_line_endings_are_canonical() {
        let cfg = cfg_for("demo");
        let compact = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {},\n  \"lints\": {\n    \"src/a.rs::clippy::todo\":1\n  }\n}\n";
        let err = parse_and_validate(compact, &cfg).expect_err("compact value");
        assert!(err.contains("one space after the colon"), "{err}");
        let spaced = compact.replace("\":1", "\":  1");
        let err = parse_and_validate(&spaced, &cfg).expect_err("double space");
        assert!(err.contains("one space after the colon"), "{err}");
        let crlf = compact.replace('\n', "\r\n");
        let err = parse_and_validate(&crlf, &cfg).expect_err("crlf");
        assert!(err.contains("LF"), "{err}");
        let spread = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": { }\n}\n";
        let err = parse_and_validate(spread, &cfg).expect_err("spread empty");
        assert!(err.contains("`{}`"), "{err}");
    }

    #[test]
    fn a_whole_count_prints_as_an_integer() {
        let rec = super::Regression {
            kind: "lints".into(),
            key: "k".into(),
            from: Some(super::Count::Float(2.0)),
            to: super::Count::Int(3),
            reason: "r".into(),
            owner: "o".into(),
            date: "2026-01-01".into(),
        };
        let text = serde_json::to_string(&rec).expect("json");
        assert!(
            text.contains("\"from\":2") && text.contains("\"to\":3"),
            "{text}"
        );
        let back: super::Regression = serde_json::from_str(&text).expect("a count reads back");
        assert_eq!(back.to, super::Count::Int(3));
        let frac = super::Regression {
            from: None,
            to: super::Count::Float(2.5),
            ..rec
        };
        let text = serde_json::to_string(&frac).expect("json");
        assert!(
            text.contains("\"from\":null") && text.contains("\"to\":2.5"),
            "{text}"
        );
        assert!(serde_json::from_str::<super::Count>("\"x\"").is_err());
    }

    #[test]
    fn the_first_difference_names_the_line() {
        let want = "a\nb\nc\n";
        assert_eq!(
            super::first_difference("a\nB\nc\n", want),
            "line 2: found \"B\", expected \"b\""
        );
        assert!(
            super::first_difference("a\nb\n", want).contains("line 3:"),
            "a short file differs on the line the other one has"
        );
        assert!(
            super::first_difference("a\nb\nc\nd\n", want).contains("line 4:"),
            "trailing text differs on its first line"
        );
        assert!(
            super::first_difference("a\nb\nc\n\n", want).contains("unexpected trailing"),
            "a line past the end is trailing text"
        );
        assert!(
            super::first_difference("a\nb\nc", want).contains("ends early"),
            "a missing final newline ends the file early"
        );
        assert!(
            super::first_difference(&format!("{want}\n"), want).contains("unexpected"),
            "an extra final newline is trailing text"
        );
    }

    #[test]
    fn the_two_scalar_lines_are_canonical() {
        for raw in [
            "{\n  \"version\": 2,\n  \"crate\":\"demo\",\n  \"functions\": {}\n}\n",
            "{\n  \"version\":2,\n  \"crate\": \"demo\",\n  \"functions\": {}\n}\n",
        ] {
            let err = parse_and_validate(raw, &cfg_for("demo")).expect_err("non-canonical");
            assert!(err.contains("canonical"), "{err}");
        }
    }

    #[test]
    fn a_section_refuses_a_rise() {
        let old = BTreeMap::from([("src/a.rs::clippy::todo".to_string(), json!(1))]);
        let risen = super::CountLedger {
            map: BTreeMap::from([
                ("src/a.rs::clippy::todo".to_string(), 2),
                ("src/b.rs::clippy::panic".to_string(), 1),
            ]),
        };
        let (problems, next) = super::next_section("lints", Some(&old), &risen);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert_eq!(
            next.and_then(|map| map.get("src/a.rs::clippy::todo").cloned()),
            None,
            "a rise is refused, so nothing is written for it"
        );
        let lowered = super::CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::todo".to_string(), 0)]),
        };
        let higher = BTreeMap::from([("src/a.rs::clippy::todo".to_string(), json!(3))]);
        let (problems, next) = super::next_section("lints", Some(&higher), &lowered);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            next.and_then(|map| map.get("src/a.rs::clippy::todo").cloned()),
            Some(json!(0)),
            "a lower census count is written"
        );
        let flat = super::CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::todo".to_string(), 1)]),
        };
        let (problems, _) = super::next_section("lints", Some(&old), &flat);
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn compare_counts_ignores_an_unchanged_entry() {
        let mut diff = super::SectionDiff::default();
        let section = BTreeMap::from([("src/a.rs::clippy::todo".to_string(), json!(2))]);
        super::compare_counts("lints", &section, &section, None, &mut diff);
        assert!(diff.offenders.is_empty(), "{:?}", diff.offenders);
        let bigger = BTreeMap::from([("src/a.rs::clippy::todo".to_string(), json!(3))]);
        super::compare_counts("lints", &bigger, &section, None, &mut diff);
        assert_eq!(diff.offenders.len(), 1, "{:?}", diff.offenders);
    }

    #[test]
    fn missing_object_names_the_section_and_its_parent() {
        let err = super::check_object_layout("{}", "functions", &[], None)
            .expect_err("missing top-level object");
        assert_eq!(err, "could not locate top-level functions object");
        let err = super::check_object_layout("{}", "files", &[], Some("coverage"))
            .expect_err("missing nested object");
        assert_eq!(err, "could not locate coverage.files object");
    }

    #[test]
    fn validates_form_line_numbers_sorting_and_single_line() {
        let cfg = cfg_for("demo");
        let good = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {\n    \"src/a.rs::alpha\": 10.0,\n    \"src/b.rs::Type::method\": 12.5\n  }\n}\n";
        assert!(parse_and_validate(good, &cfg).is_ok());

        let wrong_crate = good.replace("\"demo\"", "\"other\"");
        assert!(parse_and_validate(&wrong_crate, &cfg).is_err());

        let with_line = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {\n    \"src/a.rs:12::alpha\": 10.0\n  }\n}\n";
        assert!(parse_and_validate(with_line, &cfg).is_err());
        assert!(has_line_number("src/a.rs::alpha:42"));
        assert!(!has_line_number("src/a.rs::<impl Foo for Bar>::baz"));

        let unsorted = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {\n    \"src/b.rs::z\": 10.0,\n    \"src/a.rs::a\": 10.0\n  }\n}\n";
        assert!(parse_and_validate(unsorted, &cfg).is_err());

        let two_on_line = "{\"version\": 2, \"crate\": \"demo\", \"functions\": {\"src/a.rs::a\": 7.0, \"src/b.rs::b\": 8.0}}\n";
        assert!(parse_and_validate(two_on_line, &cfg).is_err());
    }

    #[test]
    fn aggregates_highest_score_filters_exempt_and_under_cap() {
        let base = crate::scratch::Scratch::temp("cargo-tops-v2-unit").expect("scratch");
        let krate = base.join("crates/demo");
        std::fs::create_dir_all(krate.join("src")).expect("mkdir");
        std::fs::write(krate.join("Cargo.toml"), "[package]\nname = \"demo\"\n").expect("manifest");
        let mut cfg = cfg_for("demo");
        cfg.exemptions = Some(json!([{
            "path": "src/main.rs",
            "symbol": "main",
            "layer": "crap",
            "reason": "cli dispatch table",
            "owner": "cli",
            "expires": "2099-01-01"
        }]));
        let report = json!({"entries": [
            {"file": "./crates/demo/src/a.rs", "function": "dup", "crap": 9.0},
            {"file": "./crates/demo/src/a.rs", "function": "dup", "crap": 14.5},
            {"file": "./crates/demo/src/a.rs", "function": "ok", "crap": 6.0},
            {"file": "./crates/demo/src/main.rs", "function": "main", "crap": 29.0},
            {"file": "./crates/demo/src/tests/t.rs", "function": "t", "crap": 50.0}
        ]})
        .to_string();
        let scope = crate::scope::Scope::new(&base, &krate, &[]);
        let agg = aggregate_scores_in_scope(&report, &cfg, &scope).expect("aggregate");
        let over = over_cap_only(agg, Some(6.0));
        assert_eq!(over.len(), 1);
        assert_eq!(over.get("src/a.rs::dup"), Some(&14.5));
        assert!(over_cap_only(over, None).is_empty());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn cap_check_and_refresh_helpers_reject_under_cap_and_rises() {
        let mut map = BTreeMap::new();
        map.insert("src/a.rs::at".into(), 6.0);
        assert_eq!(check_cap_entries(&map, Some(6.0)).len(), 1);
        assert_eq!(check_cap_entries(&map, None).len(), 1);
        assert!(check_cap_entries(&BTreeMap::new(), None).is_empty());

        let old_m = BTreeMap::from([("src/a.rs::f".into(), 10.0)]);
        let cur_m = BTreeMap::from([("src/a.rs::f".into(), 10.5)]);
        assert_eq!(refresh_rises(&old_m, &cur_m, Some(6.0)).len(), 1);
        let next_cur = BTreeMap::from([("src/a.rs::f".into(), 8.0)]);
        assert_eq!(
            next_functions(&old_m, &next_cur, Some(6.0)).get("src/a.rs::f"),
            Some(&8.0)
        );
    }

    #[test]
    fn compare_functions_requires_matching_regression_record() {
        let old = super::BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::from([("src/a.rs::f".into(), 10.0)]),
            coverage: None,
            lints: None,
            suppressions: None,
            exemptions: None,
            regressions: None,
        };
        let mut cur = super::BaselineV2 {
            functions: BTreeMap::from([("src/a.rs::f".into(), 10.5)]),
            ..old.clone()
        };
        assert_eq!(compare_functions(&cur, &old).len(), 1);
        cur.regressions = Some(vec![super::Regression {
            kind: "functions".into(),
            key: "src/a.rs::f".into(),
            from: Some(super::Count::Float(10.0)),
            to: super::Count::Float(10.5),
            reason: "documented".into(),
            owner: "team".into(),
            date: "2026-11-25".into(),
        }]);
        assert!(compare_functions(&cur, &old).is_empty());
    }

    #[test]
    fn layout_scanner_handles_escapes_malformed_lines_and_bad_schema() {
        let cfg = cfg_for("demo");
        assert!(parse_and_validate("not json", &cfg).is_err());
        assert!(
            parse_and_validate(r#"{"version":1,"crate":"demo","functions":{}}"#, &cfg).is_err()
        );
        let esc = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {\n    \"src/a.rs::a\": 8.0\n  },\n  \"lints\": {\n    \"src/a.rs::clippy::todo\": 1\n  }\n}\n";
        assert!(parse_and_validate(esc, &cfg).is_ok());
        let bad_lint = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {\n    \"src/a.rs::a\": 8.0\n  },\n  \"lints\": {\n    \"src/a.rs::clippy::todo\": \"oops\"\n  }\n}\n";
        assert!(parse_and_validate(bad_lint, &cfg).is_err());
        let bad_entry =
            "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {\n    123\n  }\n}\n";
        assert!(parse_and_validate(bad_entry, &cfg).is_err());
        let inline = "{\"version\": 2, \"crate\": \"demo\", \"functions\": {\"src/a.rs::a\": 8.0}}";
        assert!(parse_and_validate(inline, &cfg).is_err());
        assert!(super::split_key_value("noquote").is_none());
        assert!(super::split_key_value("\"k\\\"\" 1").is_none());
        assert!(has_line_number("no-sep"));
        assert!(super::find_functions_body("{}").is_none());
        assert!(super::extract_braced("[]", 0).is_none());
        assert!(super::extract_braced("{unclosed", 0).is_none());
    }

    #[test]
    fn init_precheck_and_git_rel_cover_edge_branches() {
        assert!(super::init_precheck(&json!({"dry_run": true})).is_err());
        assert!(super::init_precheck(&json!({"dry_run": false, "exit_code": 2})).is_err());
        assert!(super::init_precheck(&json!({
            "dry_run": false, "exit_code": 1,
            "layers": [{"id": "unit", "verdict": "fail"}]
        }))
        .is_err());
        assert!(super::init_precheck(&json!({
            "dry_run": false, "exit_code": 1,
            "layers": [{"id": "crap", "verdict": "fail"}]
        }))
        .is_err());
        assert!(super::init_precheck(&json!({
            "dry_run": false, "exit_code": 1,
            "layers": [{"id": "unit", "verdict": "pass"}, {"id": "crap", "verdict": "fail", "judged": {}}]
        }))
        .is_ok());
        assert!(super::init_precheck(&json!({
            "dry_run": false, "exit_code": 1,
            "layers": [
                {"id": "unit", "verdict": "pass"},
                {"id": "coverage", "verdict": "fail", "judged": {"files": 1}},
                {"id": "crap", "verdict": "fail", "judged": {}}
            ]
        }))
        .is_ok());
        assert!(super::init_precheck(&json!({
            "dry_run": false, "exit_code": 1,
            "layers": [{"id": "coverage", "verdict": "fail"}]
        }))
        .is_err());
        assert_eq!(
            super::git_rel(Path::new("crates/a"), "./../b/file.json"),
            "crates/b/file.json"
        );
        assert!(!super::same_opt(Some(1.0), None));
    }

    #[test]
    fn partial_report_only_array_is_refused_without_touching_check_reports() {
        assert!(super::partial_report_refuse(&json!({"dry_run": false, "layers": []})).is_none());
        assert!(super::partial_report_refuse(&json!({"only": []})).is_none());
        let partial = json!({
            "only": ["coverage", "crap"],
            "dry_run": false,
            "exit_code": 0,
            "layers": []
        });
        let msg = super::partial_report_refuse(&partial).expect("partial");
        assert!(msg.contains("--only coverage, crap"), "{msg}");
        assert!(
            msg.contains("full `cargo tops gate` without --only"),
            "{msg}"
        );
        assert!(super::init_precheck(&partial).is_err());
    }

    #[test]
    fn line_number_and_scanner_guards_kill_mutants() {
        for bad in [
            "::foo",
            "a.rs::",
            "a.rs:12::foo",
            "a.rs::foo:12",
            "a.rs::foo#L12",
        ] {
            assert!(has_line_number(bad), "{bad}");
        }
        assert!(super::has_colon_digits(":5") && super::has_colon_digits("f:5"));
        assert!(!super::has_colon_digits("Type::5"));
        let nested_fake = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {\n    \"src/a.rs::a\": 8.0\n  },\n  \"lints\": {\n    \"src/fake.rs::clippy::f\": 9\n  },\n  \"regressions\": [\n    {\n      \"kind\": \"lints\",\n      \"key\": \"src/a.rs::clippy::todo\",\n      \"from\": 1,\n      \"to\": 2,\n      \"reason\": \"fake \\\"functions\\\": {\\\"src/x.rs::bad\\\": 9.0} {\",\n      \"owner\": \"o\",\n      \"date\": \"2026-01-01\"\n    }\n  ]\n}\n";
        assert!(parse_and_validate(nested_fake, &cfg_for("demo")).is_ok());
        assert!(super::gate_passed(
            &json!({"ok": true, "exit_code": 0, "dry_run": false})
        ));
        assert!(super::crap_layer_passed(
            &json!({"layers": [{"id": "crap", "verdict": "pass"}]})
        ));
        assert!(!super::crap_layer_passed(
            &json!({"layers": [{"id": "crap", "verdict": "fail"}]})
        ));
        assert!(!super::crap_layer_passed(
            &json!({"layers": [{"id": "unit", "verdict": "pass"}]})
        ));
        for bad in [
            json!({"ok": false, "exit_code": 0, "dry_run": false}),
            json!({"ok": true, "exit_code": 1, "dry_run": false}),
            json!({"ok": true, "exit_code": 0, "dry_run": true}),
        ] {
            assert!(!super::gate_passed(&bad));
        }
    }

    #[test]
    fn a_fail_row_counts_as_ran_and_a_disabled_crap_layer_is_not_judged() {
        assert!(super::layer_ran(
            &json!({"layers": [{"id": "coverage", "verdict": "fail"}]}),
            "coverage",
        ));
        assert!(!super::layer_ran(
            &json!({"layers": [{"id": "crap", "verdict": "not-run"}]}),
            "crap",
        ));
        let cfg = cfg_for("demo");
        let cov_only = json!({
            "ok": true, "exit_code": 0, "dry_run": false,
            "layers": [{"id": "coverage", "verdict": "pass"}]
        });
        assert!(super::refresh_report_refuse(&cfg, &cov_only).is_none());
        assert!(
            super::judged_from_report(&cfg, &cov_only).coverage
                && !super::judged_from_report(&cfg, &cov_only).crap,
            "cap set but crap did not run"
        );
    }

    #[test]
    fn refresh_report_refuse_names_a_failed_gate_and_failed_layers() {
        let cfg = cfg_for("demo");
        let failed = json!({"ok": false, "exit_code": 1, "dry_run": false});
        assert!(
            super::refresh_report_refuse(&cfg, &failed)
                .expect("failed gate")
                .contains("did not pass"),
            "failed gate"
        );
        let crap_fail = json!({
            "ok": true, "exit_code": 0, "dry_run": false,
            "layers": [
                {"id": "coverage", "verdict": "pass"},
                {"id": "crap", "verdict": "fail"}
            ]
        });
        assert!(
            super::refresh_report_refuse(&cfg, &crap_fail)
                .expect("crap fail")
                .contains("crap layer"),
            "crap fail"
        );
        let cov_fail = json!({
            "ok": true, "exit_code": 0, "dry_run": false,
            "layers": [
                {"id": "coverage", "verdict": "fail"},
                {"id": "crap", "verdict": "pass"}
            ]
        });
        assert!(
            super::refresh_report_refuse(&cfg, &cov_fail)
                .expect("coverage fail")
                .contains("coverage layer"),
            "coverage fail"
        );
    }

    #[test]
    fn refresh_and_same_val_boundaries_kill_mutants() {
        let old_m = BTreeMap::from([("src/a.rs::f".into(), 10.0)]);
        for (k, v, want) in [
            ("src/a.rs::f", 10.005, 0),
            ("src/a.rs::f", 10.01, 0),
            ("src/a.rs::f", 10.02, 1),
            ("src/a.rs::at", 6.0, 0),
            ("src/a.rs::under", 5.0, 0),
            ("src/a.rs::new", 6.5, 1),
        ] {
            let cur = BTreeMap::from([(k.into(), v)]);
            assert_eq!(
                refresh_rises(&old_m, &cur, Some(6.0)).len(),
                want,
                "{k}={v}"
            );
        }
        let drop = BTreeMap::from([("src/a.rs::f".into(), 6.0)]);
        assert!(next_functions(&old_m, &drop, Some(6.0)).is_empty());
        assert!(!super::same_val(0.0, 1e-9));
    }

    #[test]
    fn refresh_refuse_names_advisory_and_a_missing_file() {
        use crate::config::Enforce;
        let cfg = cfg_for("demo");
        let mut adv = cfg_for("demo");
        adv.enforce = Some(Enforce::Advisory);
        assert!(super::refresh_refuse(&adv, Path::new("ledger.json")).is_some());
        let missing = std::env::temp_dir().join("cargo-tops-no-such-ledger.json");
        let msg = super::refresh_refuse(&cfg, &missing).expect("missing file");
        assert!(msg.contains("missing baseline"), "{msg}");
        assert!(super::refresh_refuse(&cfg, Path::new(env!("CARGO_MANIFEST_DIR"))).is_none());
    }

    #[test]
    fn kit_ledger_omits_coverage_and_stays_valid() {
        let raw = "{\n  \"version\": 2,\n  \"crate\": \"cargo-tops\",\n  \"functions\": {},\n  \"lints\": {},\n  \"suppressions\": {\n    \".cargo-crap.toml::exclude\": 1\n  }\n}\n";
        let v2 = parse_and_validate(raw, &cfg_for("cargo-tops"))
            .expect("valid Baseline v2 without coverage");
        assert!(v2.coverage.is_none());
        assert!(!raw.contains("\"coverage\""));
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(
            !root.join("rust-tops-baseline.json").exists(),
            "under enforce: hard the kit has no debt ledger"
        );
    }

    #[test]
    fn coverage_files_layout_and_line_numbers_are_rejected() {
        let cfg = cfg_for("demo");
        let good = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {},\n  \"coverage\": {\n    \"crate_line\": 80.0,\n    \"files\": {\n      \"src/a.rs\": 70.0,\n      \"src/z.rs\": 60.0\n    }\n  }\n}\n";
        assert!(parse_and_validate(good, &cfg).is_ok());

        let line_no = good.replace("src/a.rs", "src/a.rs:12");
        assert!(parse_and_validate(&line_no, &cfg).is_err());
        let hash_l = good.replace("src/a.rs", "src/a.rs#L12");
        assert!(parse_and_validate(&hash_l, &cfg).is_err());

        let unsorted = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {},\n  \"coverage\": {\n    \"files\": {\n      \"src/z.rs\": 60.0,\n      \"src/a.rs\": 70.0\n    }\n  }\n}\n";
        assert!(parse_and_validate(unsorted, &cfg).is_err());

        let inline = "{\"version\": 2, \"crate\": \"demo\", \"functions\": {}, \"coverage\": {\"files\": {\"src/a.rs\": 70.0, \"src/z.rs\": 60.0}}}\n";
        assert!(parse_and_validate(inline, &cfg).is_err());
        assert!(super::has_file_line_number("src/a.rs:9"));
        assert!(!super::has_file_line_number("src/a.rs"));
    }

    fn v2_with(coverage: super::CoverageLedger) -> super::BaselineV2 {
        super::BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::new(),
            coverage: Some(coverage),
            lints: None,
            suppressions: None,
            exemptions: None,
            regressions: None,
        }
    }

    fn rec(kind: &str, key: &str, from: Option<f64>, to: f64) -> super::Regression {
        super::Regression {
            kind: kind.into(),
            key: key.into(),
            from: from.map(super::Count::Float),
            to: super::Count::Float(to),
            reason: "r".into(),
            owner: "o".into(),
            date: "2026-11-27".into(),
        }
    }

    #[test]
    fn compare_coverage_names_drops_without_records() {
        let old = v2_with(super::CoverageLedger {
            crate_line: Some(80.0),
            crate_region: None,
            files: Some(BTreeMap::from([("src/a.rs".into(), 70.0)])),
        });
        let cur = v2_with(super::CoverageLedger {
            crate_line: Some(70.0),
            crate_region: Some(80.0),
            files: Some(BTreeMap::from([
                ("src/a.rs".into(), 60.0),
                ("src/b.rs".into(), 50.0),
            ])),
        });
        assert_eq!(super::compare_coverage(&cur, &old).len(), 4);
    }

    #[test]
    fn compare_coverage_accepts_matching_regression_records() {
        let old = v2_with(super::CoverageLedger {
            crate_line: Some(80.0),
            crate_region: None,
            files: Some(BTreeMap::from([("src/a.rs".into(), 70.0)])),
        });
        let mut cur = v2_with(super::CoverageLedger {
            crate_line: Some(70.0),
            crate_region: Some(80.0),
            files: Some(BTreeMap::from([
                ("src/a.rs".into(), 60.0),
                ("src/b.rs".into(), 50.0),
            ])),
        });
        cur.regressions = Some(vec![
            rec("coverage", "crate_line", Some(80.0), 70.0),
            rec("coverage", "crate_region", None, 80.0),
            rec("coverage.files", "src/a.rs", Some(70.0), 60.0),
            rec("coverage.files", "src/b.rs", None, 50.0),
        ]);
        assert!(super::compare_coverage(&cur, &old).is_empty());
    }

    #[test]
    fn write_v2_round_trips_ulp_sensitive_crap_floats_through_check_ledger() {
        let cfg = cfg_for("demo");
        let functions = BTreeMap::from([
            ("src/a.rs::first".to_string(), 86.27280625543005),
            ("src/a.rs::second".to_string(), 58.60215053763441),
            ("src/b.rs::third".to_string(), 82.28191489361703),
            ("src/b.rs::fourth".to_string(), 0.30000000000000004),
        ]);
        let v2 = super::BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: functions.clone(),
            coverage: None,
            lints: None,
            suppressions: None,
            exemptions: None,
            regressions: None,
        };
        let dir = crate::scratch::Scratch::temp("cargo-tops-v2-float-roundtrip").expect("scratch");
        let out = dir.join("rust-tops-baseline.json");
        super::write_v2(&out, &v2).expect("write v2");
        let raw = std::fs::read_to_string(&out).expect("read back");
        let parsed = super::check_ledger(&raw, &cfg).expect("canonical ledger round-trips");
        assert_eq!(parsed.functions, functions, "{raw}");
        let canonical = super::canonical_bytes(&parsed).expect("canonical bytes");
        assert_eq!(raw, canonical);
        assert!(raw.contains("86.27280625543005"), "{raw}");
        assert!(raw.contains("58.60215053763441"), "{raw}");
        assert!(raw.contains("82.28191489361703"), "{raw}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
