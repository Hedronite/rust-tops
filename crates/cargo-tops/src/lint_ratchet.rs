//! Lint diagnostic counts and suppression debt in Baseline v2 (`lints`,
//! `suppressions`), judged on artifacts the static-lint layer writes (§2.3,
//! §16.1).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::baseline::{self, BaselineV2};
use crate::config::{Enforce, TopsConfig};
use crate::exemptions::{self, Exemption};
use crate::scope::{crate_root, Scope};

pub(crate) const LINTS: &str = "lints.json";
pub(crate) const SUPPRESSIONS: &str = "suppressions.json";
pub(crate) const CLIPPY_STREAM: &str = "clippy.jsonl";

pub(crate) static EMPTY: CountLedger = CountLedger {
    map: BTreeMap::new(),
};

/// Flat integer counts (`>= 1` in the ledger file; `0` in the live census).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct CountLedger {
    #[serde(flatten)]
    pub map: BTreeMap<String, u64>,
}

impl CountLedger {
    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Whether the coverage, CRAP and static-lint layers actually judge a ledger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LayerRan {
    pub coverage: bool,
    pub crap: bool,
    pub static_lint: bool,
}

/// Whether each ratchet section or floor judges debt on this gate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct JudgedLayers {
    pub coverage: bool,
    pub crap: bool,
    pub static_lint: bool,
}

impl JudgedLayers {
    pub(crate) fn of(cfg: &TopsConfig, ran: LayerRan, dir: &Path) -> Self {
        Self {
            coverage: ran.coverage && crate::coverage_floor::floors_set(&cfg.gates.coverage),
            crap: ran.crap && cfg.gates.crap.cap().is_some(),
            static_lint: ran.static_lint && use_cap_lints_warn(cfg, dir),
        }
    }
}

/// The one predicate for "static-lint counts and judges": under `ratchet`,
/// or a live `advisory` whose ledger file exists. `JudgedLayers::of` and the
/// planned clippy step both read it.
/// Advisory counts debt only when the ledger file exists (per spec §2.3).
pub(crate) fn use_cap_lints_warn(cfg: &TopsConfig, dir: &Path) -> bool {
    match cfg.enforce {
        Some(Enforce::Ratchet) => true,
        Some(Enforce::Advisory) => baseline::path(dir, cfg).exists(),
        Some(Enforce::Hard) | None => false,
    }
}

/// Count lint diagnostics in `clippy.jsonl`, and non-lint compile errors in it.
pub(crate) fn counts_from_stream(
    raw: &str,
    scope: &Scope,
    base: &Path,
) -> Result<CountLedger, String> {
    let mut map: BTreeMap<String, u64> = BTreeMap::new();
    let mut compile_errors = 0usize;
    for line in raw.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if count_line(line, scope, base, &mut map) {
            compile_errors += 1;
        }
    }
    if compile_errors > 0 {
        return Err(format!(
            "{compile_errors} compile error(s) in {CLIPPY_STREAM}"
        ));
    }
    Ok(CountLedger { map })
}

fn compiler_message(line: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("reason").and_then(Value::as_str) != Some("compiler-message") {
        return None;
    }
    value.get("message").cloned()
}

/// The file and lint code one compiler message counts under. An error is a
/// compile failure whatever code it carries; the primary span names the file.
fn diagnostic_key(message: &Value, scope: &Scope, base: &Path) -> Result<Option<String>, ()> {
    if message.get("level").and_then(Value::as_str) == Some("error") {
        return Err(());
    }
    let Some(lint) = message.pointer("/code/code").and_then(Value::as_str) else {
        return Ok(None);
    };
    Ok(primary_file(message)
        .and_then(|file| scope.path(base.join(file).to_str()?))
        .map(|rel| format!("{rel}::{lint}")))
}

/// Where `cargo` names a diagnostic's file from: the workspace root of `dir`,
/// or `dir` itself when it has none.
fn diagnostic_base(dir: &Path) -> std::path::PathBuf {
    let base = crate::laws::workspace_root(dir).unwrap_or_else(|| dir.to_path_buf());
    base.canonicalize().unwrap_or(base)
}

fn primary_file(message: &Value) -> Option<&str> {
    let spans = message.get("spans")?.as_array()?;
    let primary = spans
        .iter()
        .find(|span| span.get("is_primary").and_then(Value::as_bool) == Some(true))
        .or_else(|| spans.first())?;
    primary.get("file_name").and_then(Value::as_str)
}

fn count_line(line: &str, scope: &Scope, base: &Path, map: &mut BTreeMap<String, u64>) -> bool {
    let Some(value) = compiler_message(line) else {
        return false;
    };
    match diagnostic_key(&value, scope, base) {
        Ok(Some(key)) => {
            *map.entry(key).or_insert(0) += 1;
            false
        }
        Ok(None) => false,
        Err(()) => true,
    }
}

pub(crate) fn read_ledger(path: &Path) -> Result<CountLedger, String> {
    let raw = fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
    serde_json::from_str(&raw).map_err(|err| format!("{}: {err}", path.display()))
}

pub(crate) fn write_ledger(path: &Path, ledger: &CountLedger) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let ledger = if ledger.is_empty() { &EMPTY } else { ledger };
    let text = serde_json::to_string_pretty(ledger).map_err(|err| err.to_string())?;
    fs::write(path, format!("{text}\n")).map_err(|err| err.to_string())
}

fn lint_section(v2: &BaselineV2) -> Option<&BTreeMap<String, Value>> {
    v2.lints.as_ref()
}

fn suppression_section(v2: &BaselineV2) -> Option<&BTreeMap<String, Value>> {
    v2.suppressions.as_ref()
}

fn baseline_int(section: &BTreeMap<String, Value>, key: &str) -> Option<u64> {
    section.get(key).and_then(Value::as_u64)
}

/// Problems when `current` breaks the ratchet against optional ledger sections.
pub(crate) fn judge_counts(
    what: &str,
    current: &CountLedger,
    section: Option<&BTreeMap<String, Value>>,
) -> (Vec<String>, Vec<String>) {
    let Some(section) = section else {
        return (
            Vec::new(),
            vec![format!("baseline has no {what} section yet; not judged")],
        );
    };
    if section.is_empty() {
        return judge_against_zero(current, what);
    }
    let mut problems = Vec::new();
    for (key, &count) in &current.map {
        match baseline_int(section, key) {
            Some(was) if count > was => {
                problems.push(format!("{what}: {key} rose from {was} to {count}"))
            }
            None if count > 0 => {
                problems.push(format!("{what}: {key} is {count} and not in baseline"))
            }
            _ => {}
        }
    }
    (problems, Vec::new())
}

fn judge_against_zero(current: &CountLedger, what: &str) -> (Vec<String>, Vec<String>) {
    let problems = current
        .map
        .iter()
        .filter(|(_, &count)| count > 0)
        .map(|(key, &count)| format!("{what}: {key} is {count} and not in baseline"))
        .collect();
    (problems, Vec::new())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StaticLintNumbers {
    pub lint_keys: usize,
    pub suppression_keys: usize,
    pub lint_problems: usize,
    pub suppression_problems: usize,
    pub warnings: Vec<String>,
}

impl StaticLintNumbers {
    pub(crate) fn to_json(&self) -> Value {
        serde_json::json!({
            "lints": self.lint_keys,
            "suppressions": self.suppression_keys,
            "lint_problems": self.lint_problems,
            "suppression_problems": self.suppression_problems,
        })
    }
}

pub(crate) fn judge_static_ledger(
    cfg: &TopsConfig,
    dir: &Path,
    report: &Path,
    scope: &Scope,
    ledger: &BaselineV2,
    layers: JudgedLayers,
) -> (Vec<String>, StaticLintNumbers, Vec<String>) {
    let mut numbers = StaticLintNumbers::default();
    let _ = (cfg, dir, scope);
    if !layers.static_lint {
        return (Vec::new(), numbers, Vec::new());
    }
    let lint_judge = judge_section("lints", report, LINTS, lint_section(ledger));
    let supp_judge = judge_section(
        "suppressions",
        report,
        SUPPRESSIONS,
        suppression_section(ledger),
    );
    let (lints, supps) = match (lint_judge, supp_judge) {
        (Ok(lints), Ok(supps)) => (lints, supps),
        (Err(err), _) | (_, Err(err)) => {
            return (vec![format!("static-lint: {err}")], numbers, Vec::new());
        }
    };
    numbers.lint_keys = lints.keys;
    numbers.suppression_keys = supps.keys;
    numbers.lint_problems = lints.problems.len();
    numbers.suppression_problems = supps.problems.len();
    let mut warnings = lints.warnings;
    warnings.extend(supps.warnings);
    numbers.warnings = warnings.clone();
    let problems = lints
        .problems
        .into_iter()
        .chain(supps.problems)
        .map(|problem| format!("static-lint: {problem}"))
        .collect();
    (problems, numbers, warnings)
}

#[derive(Default)]
struct SectionJudgement {
    keys: usize,
    problems: Vec<String>,
    warnings: Vec<String>,
}

fn judge_section(
    what: &str,
    report: &Path,
    file: &str,
    section: Option<&BTreeMap<String, Value>>,
) -> Result<SectionJudgement, String> {
    let Some(section) = section else {
        let (problems, warnings) = judge_counts(what, &CountLedger::default(), None);
        return Ok(SectionJudgement {
            keys: 0,
            problems,
            warnings,
        });
    };
    let current = read_ledger(&report.join(file))?;
    let keys = current.map.len();
    let (problems, warnings) = judge_counts(what, &current, Some(section));
    Ok(SectionJudgement {
        keys,
        problems,
        warnings,
    })
}

fn stream_is_blank(raw: &str) -> bool {
    raw.trim().is_empty()
}

/// Write the lint and suppression artifacts. The warning is set when the
/// census found no git work tree, so an empty census is never silent.
pub(crate) fn build_artifacts(
    dir: &Path,
    cfg: &TopsConfig,
    report: &Path,
) -> Result<Option<String>, String> {
    if !use_cap_lints_warn(cfg, dir) {
        return Ok(None);
    }
    let globs = cfg.gates.coverage.exclude_globs.clone().unwrap_or_default();
    let scope = Scope::new(dir, &crate_root(dir, &cfg.crate_.name), &globs);
    let stream = report.join(CLIPPY_STREAM);
    let lints = match fs::read_to_string(&stream) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => CountLedger::default(),
        Err(err) => return Err(format!("{}: {err}", stream.display())),
        Ok(raw) => {
            if stream_is_blank(&raw) {
                CountLedger::default()
            } else {
                counts_from_stream(&raw, &scope, &diagnostic_base(dir))?
            }
        }
    };
    write_ledger(&report.join(LINTS), &lints)?;
    let (suppressions, tracked) = crate::suppressions::census(dir, &scope)?;
    write_ledger(&report.join(SUPPRESSIONS), &suppressions)?;
    Ok((!tracked).then(|| {
        format!(
            "static-lint: {} is not a git work tree; the suppression census read no tracked files",
            dir.display()
        )
    }))
}

pub(crate) fn live_exemptions(cfg: &TopsConfig, today: &str) -> Vec<Exemption> {
    exemptions::for_layer(cfg.exemptions.as_ref(), "static-lint")
        .into_iter()
        .filter(|e| e.live(today))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{judge_counts, CountLedger, JudgedLayers, LayerRan};
    use crate::config::{
        CoverageGate, CrapGate, Enforce, Gates, MutationGate, Protocol, TopsConfig,
    };
    use std::collections::BTreeMap;

    #[test]
    fn count_ledger_empty_only_when_map_is() {
        assert!(CountLedger::default().is_empty());
        assert!(!CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::todo".to_string(), 1)])
        }
        .is_empty());
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "count predicate test changes enforce on one typed config fixture"
    )]
    fn the_counting_predicate_follows_enforce_and_the_ledger() {
        let mut cfg = TopsConfig {
            protocol: Protocol {
                id: "rust-tops".into(),
                version: "1.5.0".into(),
            },
            enforce: Some(Enforce::Ratchet),
            advisory: None,
            baseline: None,
            crate_: crate::config::Crate {
                name: "demo".into(),
                class: "library-core".into(),
            },
            goals: serde_json::json!({}),
            layers: Vec::new(),
            gates: Gates {
                coverage: CoverageGate {
                    line_min_pct: None,
                    region_min_pct: None,
                    per_file_line_min_pct: None,
                    exclude_globs: None,
                    patch_line_min_pct: None,
                },
                crap: CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
                    pr_budget_seconds: None,
                },
                base_ref: None,
                property: None,
                acceptance: None,
            },
            density: serde_json::json!({}),
            performance: None,
            agent: None,
            exemptions: None,
        };
        let dir = crate::scratch::Scratch::temp("lr-predicate").expect("scratch");
        assert!(super::use_cap_lints_warn(&cfg, &dir));
        cfg.enforce = Some(Enforce::Advisory);
        assert!(!super::use_cap_lints_warn(&cfg, &dir));
        cfg.enforce = None;
        assert!(!super::use_cap_lints_warn(&cfg, &dir));
    }

    #[test]
    fn compile_errors_without_a_lint_code_fail_the_stream() {
        use crate::scope::{crate_root, Scope};
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lint-stream").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &[]);
        let raw = format!(
            r#"{{"reason":"compiler-message","message":{{"level":"error","message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}"#,
            dir.display()
        );
        let err = super::counts_from_stream(&raw, &scope, &dir).unwrap_err();
        fs::remove_dir_all(&dir).ok();
        assert!(err.contains("compile error"), "{err}");
    }

    #[test]
    fn a_count_at_or_under_passes_and_a_rise_fails() {
        let mut section = BTreeMap::new();
        section.insert(
            "src/a.rs::clippy::unwrap_used".to_string(),
            serde_json::json!(2),
        );
        let current = CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::unwrap_used".to_string(), 2)]),
        };
        let (ok, warn) = judge_counts("lints", &current, Some(&section));
        assert!(ok.is_empty(), "{ok:?}");
        assert!(warn.is_empty(), "{warn:?}");
        let rise = CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::unwrap_used".to_string(), 3)]),
        };
        let (bad, _) = judge_counts("lints", &rise, Some(&section));
        assert_eq!(bad.len(), 1, "{bad:?}");
    }

    #[test]
    fn an_absent_section_warns_without_failing() {
        let current = CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::unwrap_used".to_string(), 1)]),
        };
        let (problems, warnings) = judge_counts("lints", &current, None);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn advisory_counts_only_with_a_ledger_file() {
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-advisory").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("dir");
        let mut cfg = ratchet_cfg();
        cfg.enforce = Some(Enforce::Ratchet);
        assert!(super::use_cap_lints_warn(&cfg, &dir));

        cfg.enforce = Some(Enforce::Advisory);
        assert!(!super::use_cap_lints_warn(&cfg, &dir));
        fs::write(
            crate::baseline::path(&dir, &cfg),
            r#"{"version":2,"crate":"demo","functions":{}}"#,
        )
        .expect("baseline");
        assert!(super::use_cap_lints_warn(&cfg, &dir));

        cfg.enforce = None;
        assert!(!super::use_cap_lints_warn(&cfg, &dir));
        cfg.enforce = Some(Enforce::Hard);
        assert!(!super::use_cap_lints_warn(&cfg, &dir));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stream_aggregates_duplicate_lint_keys() {
        use crate::scope::{crate_root, Scope};
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-stream-dup").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &[]);
        let file = format!("{}/src/lib.rs", dir.display());
        let line = format!(
            r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::todo"}},"spans":[{{"file_name":"{file}"}}]}}}}"#
        );
        let rustc = format!(
            r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"dead_code"}},"spans":[{{"file_name":"{file}"}}]}}}}"#
        );
        let note = r#"{"reason":"compiler-message","message":{"level":"warning","message":"no code","spans":[]}}"#;
        let raw = format!("{line}\n{line}\n{rustc}\n{note}");
        let ledger = super::counts_from_stream(&raw, &scope, &dir).expect("parse");
        fs::remove_dir_all(&dir).ok();
        assert_eq!(
            ledger.map.get("src/lib.rs::clippy::todo"),
            Some(&2),
            "{:?}",
            ledger.map
        );
        assert_eq!(
            ledger.map.get("src/lib.rs::dead_code"),
            Some(&1),
            "{:?}",
            ledger.map
        );
    }

    #[test]
    fn read_ledger_rejects_invalid_json() {
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-read").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("lints.json");
        let ledger = CountLedger {
            map: BTreeMap::from([("k".to_string(), 1)]),
        };
        super::write_ledger(&path, &ledger).expect("write");
        let back = super::read_ledger(&path).expect("read");
        assert_eq!(back, ledger);
        fs::write(&path, "not-json").expect("bad");
        let err = super::read_ledger(&path).unwrap_err();
        fs::remove_dir_all(&dir).ok();
        assert!(err.contains("lints.json"), "{err}");
    }

    #[test]
    fn judge_static_ledger_surfaces_bad_ledger_json() {
        use crate::baseline::BaselineV2;
        use crate::scope::{crate_root, Scope};
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-bad-json").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        fs::write(report.join(super::LINTS), "not-json").expect("bad");
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &[]);
        let ledger = BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::new(),
            coverage: None,
            lints: Some(BTreeMap::from([("k".to_string(), serde_json::json!(1))])),
            suppressions: None,
            exemptions: None,
            regressions: None,
        };
        let layers = JudgedLayers::of(
            &ratchet_cfg(),
            LayerRan {
                coverage: false,
                crap: false,
                static_lint: true,
            },
            &dir,
        );
        let (problems, _, _) =
            super::judge_static_ledger(&ratchet_cfg(), &dir, &report, &scope, &ledger, layers);
        fs::remove_dir_all(&dir).ok();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems.first().is_some_and(|p| p.contains("lints.json")),
            "{problems:?}"
        );
    }

    #[test]
    fn zero_counts_are_ignored_in_an_empty_baseline_section() {
        let current = CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::todo".to_string(), 0)]),
        };
        let (problems, _) = judge_counts("lints", &current, Some(&BTreeMap::new()));
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn empty_section_judges_against_zero_baseline() {
        let section = BTreeMap::new();
        let current = CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::todo".to_string(), 1)]),
        };
        let (problems, warnings) = judge_counts("lints", &current, Some(&section));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems
                .first()
                .is_some_and(|p| p.contains("not in baseline")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_zero_count_new_key_is_not_a_baseline_miss() {
        let mut section = BTreeMap::new();
        section.insert("src/old.rs::clippy::todo".to_string(), serde_json::json!(1));
        let current = CountLedger {
            map: BTreeMap::from([
                ("src/old.rs::clippy::todo".to_string(), 1),
                ("src/new.rs::clippy::todo".to_string(), 0),
            ]),
        };
        let (problems, _) = judge_counts("lints", &current, Some(&section));
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn a_count_at_the_baseline_does_not_fail() {
        let mut section = BTreeMap::new();
        section.insert(
            "src/a.rs::clippy::unwrap_used".to_string(),
            serde_json::json!(2),
        );
        let current = CountLedger {
            map: BTreeMap::from([("src/a.rs::clippy::unwrap_used".to_string(), 2)]),
        };
        let (problems, _) = judge_counts("lints", &current, Some(&section));
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn a_new_nonzero_key_without_baseline_entry_fails() {
        let mut section = BTreeMap::new();
        section.insert("src/old.rs::clippy::todo".to_string(), serde_json::json!(1));
        let current = CountLedger {
            map: BTreeMap::from([
                ("src/old.rs::clippy::todo".to_string(), 1),
                ("src/new.rs::clippy::todo".to_string(), 2),
            ]),
        };
        let (problems, _) = judge_counts("lints", &current, Some(&section));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems.first().is_some_and(|p| p.contains("src/new.rs")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_zero_baseline_count_does_not_flag_absence() {
        let mut section = BTreeMap::new();
        section.insert(
            "src/a.rs::clippy::unwrap_used".to_string(),
            serde_json::json!(0),
        );
        let current = CountLedger::default();
        let (problems, _) = judge_counts("lints", &current, Some(&section));
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn a_section_key_that_drops_to_zero_passes_as_a_fix() {
        let mut section = BTreeMap::new();
        section.insert(
            "src/a.rs::clippy::unwrap_used".to_string(),
            serde_json::json!(3),
        );
        let current = CountLedger::default();
        let (problems, warnings) = judge_counts("lints", &current, Some(&section));
        assert!(problems.is_empty(), "{problems:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn debt_that_moves_to_another_file_fails_as_a_new_key() {
        let mut section = BTreeMap::new();
        section.insert(
            "src/a.rs::clippy::unwrap_used".to_string(),
            serde_json::json!(3),
        );
        let current = CountLedger {
            map: BTreeMap::from([("src/b.rs::clippy::unwrap_used".to_string(), 3)]),
        };
        let (problems, _) = judge_counts("lints", &current, Some(&section));
        assert!(
            problems.first().is_some_and(|p| p.contains("src/b.rs")),
            "{problems:?}"
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "fixture checks lint and suppression ledger sections independently"
    )]
    fn judge_static_ledger_splits_lint_and_suppression_sections() {
        use crate::baseline::BaselineV2;
        use crate::scope::{crate_root, Scope};
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-judge").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &[]);
        let cfg = ratchet_cfg();
        let layers = JudgedLayers::of(
            &cfg,
            LayerRan {
                coverage: false,
                crap: false,
                static_lint: true,
            },
            &dir,
        );
        let only_lints = BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::new(),
            coverage: None,
            lints: Some(BTreeMap::from([(
                "src/lib.rs::clippy::todo".to_string(),
                serde_json::json!(0),
            )])),
            suppressions: None,
            exemptions: None,
            regressions: None,
        };
        super::write_ledger(
            &report.join(super::LINTS),
            &CountLedger {
                map: BTreeMap::from([("src/lib.rs::clippy::todo".to_string(), 1)]),
            },
        )
        .expect("lints");
        let (lint_problems, nums, _) =
            super::judge_static_ledger(&cfg, &dir, &report, &scope, &only_lints, layers);
        assert_eq!(lint_problems.len(), 1, "{lint_problems:?}");
        assert_eq!(nums.lint_problems, 1);
        assert_eq!(nums.suppression_problems, 0);

        let only_supp = BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::new(),
            coverage: None,
            lints: None,
            suppressions: Some(BTreeMap::from([(
                "src/lib.rs::allow(clippy::todo)".to_string(),
                serde_json::json!(0),
            )])),
            exemptions: None,
            regressions: None,
        };
        super::write_ledger(
            &report.join(super::SUPPRESSIONS),
            &CountLedger {
                map: BTreeMap::from([("src/lib.rs::allow(clippy::todo)".to_string(), 2)]),
            },
        )
        .expect("supp");
        let (supp_problems, nums2, _) =
            super::judge_static_ledger(&cfg, &dir, &report, &scope, &only_supp, layers);
        assert_eq!(supp_problems.len(), 1, "{supp_problems:?}");
        assert_eq!(nums2.suppression_problems, 1);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn judge_static_ledger_skips_when_the_layer_is_off() {
        use crate::baseline::BaselineV2;
        use crate::scope::{crate_root, Scope};
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-off").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &[]);
        let ledger = BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::new(),
            coverage: None,
            lints: Some(BTreeMap::from([(
                "src/lib.rs::clippy::todo".to_string(),
                serde_json::json!(0),
            )])),
            suppressions: None,
            exemptions: None,
            regressions: None,
        };
        super::write_ledger(
            &report.join(super::LINTS),
            &CountLedger {
                map: BTreeMap::from([("src/lib.rs::clippy::todo".to_string(), 9)]),
            },
        )
        .expect("lints");
        let layers = JudgedLayers {
            coverage: false,
            crap: false,
            static_lint: false,
        };
        let (problems, nums, _) =
            super::judge_static_ledger(&ratchet_cfg(), &dir, &report, &scope, &ledger, layers);
        fs::remove_dir_all(&dir).ok();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(nums.lint_problems, 0);
    }

    #[test]
    fn static_lint_numbers_json_lists_debt_counts() {
        let numbers = super::StaticLintNumbers {
            lint_keys: 2,
            suppression_keys: 1,
            lint_problems: 3,
            suppression_problems: 0,
            warnings: vec!["note".into()],
        };
        let json = numbers.to_json();
        assert_eq!(json.get("lints"), Some(&serde_json::json!(2)));
        assert_eq!(
            json.get("suppression_problems"),
            Some(&serde_json::json!(0))
        );
        assert_eq!(json.get("lint_problems"), Some(&serde_json::json!(3)));
    }

    /// A workspace of two members, `demo` in `a` and `other` in `b`, tracked.
    fn two_members(name: &str) -> crate::scratch::Scratch {
        let root = crate::scratch::Scratch::temp(name).expect("scratch");
        let write = |rel: &str, text: &str| {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
            std::fs::write(path, text).expect("write");
        };
        write(
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"a\", \"b\"]\n",
        );
        for (dir, package) in [("a", "demo"), ("b", "other")] {
            let manifest = format!("[package]\nname = \"{package}\"\nversion = \"0.0.0\"\n");
            write(&format!("{dir}/Cargo.toml"), &manifest);
            write(&format!("{dir}/src/lib.rs"), "pub fn ok() {}\n");
        }
        for args in [["init", "-q"], ["add", "."]] {
            let mut git = std::process::Command::new("git");
            git.args(args).current_dir(&root).status().expect("git");
        }
        root
    }

    #[test]
    fn a_member_counts_its_own_files_under_their_own_names() {
        // `cargo` names each file from the workspace root.
        let root = two_members("lr-member");
        let report = root.join("report");
        std::fs::create_dir_all(&report).expect("report");
        let stream: String = ["a/src/lib.rs", "b/src/lib.rs"]
            .iter()
            .map(|file| {
                format!(
                    "{{\"reason\":\"compiler-message\",\"message\":{{\"level\":\"warning\",\
                     \"code\":{{\"code\":\"clippy::todo\"}},\"spans\":[{{\"file_name\":\"{file}\"}}]}}}}\n"
                )
            })
            .collect();
        std::fs::write(report.join(super::CLIPPY_STREAM), stream).expect("stream");
        super::build_artifacts(&root.join("a"), &ratchet_cfg(), &report).expect("built");
        let lints = super::read_ledger(&report.join(super::LINTS)).expect("lints");
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(
            lints.map,
            std::collections::BTreeMap::from([("src/lib.rs::clippy::todo".to_string(), 1)])
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "fixture proves compile errors and warning stream both build ledgers"
    )]
    fn build_artifacts_turns_a_nonempty_stream_into_a_ledger() {
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-build-on").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        for args in [["init", "-q"], ["add", "."]] {
            let mut cmd = std::process::Command::new("git");
            for arg in args {
                cmd.arg(arg);
            }
            cmd.current_dir(&dir).status().expect("git");
        }
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        let stream = format!(
            r#"{{"reason":"compiler-message","message":{{"level":"error","message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}
"#,
            dir.display()
        );
        fs::write(report.join(super::CLIPPY_STREAM), &stream).expect("stream");
        let err = super::build_artifacts(&dir, &ratchet_cfg(), &report).unwrap_err();
        assert!(err.contains("compile error"), "{err}");
        fs::write(report.join(super::CLIPPY_STREAM), format!(" \n{stream}")).expect("pad");
        let err2 = super::build_artifacts(&dir, &ratchet_cfg(), &report).unwrap_err();
        assert!(err2.contains("compile error"), "{err2}");

        let ok_stream = format!(
            r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::todo"}},"spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}
"#,
            dir.display()
        );
        fs::write(report.join(super::CLIPPY_STREAM), ok_stream).expect("stream");
        let warning = super::build_artifacts(&dir, &ratchet_cfg(), &report).expect("ok stream");
        assert!(
            warning.is_none(),
            "a git work tree is not reported: {warning:?}"
        );
        let lints = super::read_ledger(&report.join(super::LINTS)).expect("lints");
        fs::remove_dir_all(&dir).ok();
        assert_eq!(
            lints.map.get("src/lib.rs::clippy::todo"),
            Some(&1),
            "{:?}",
            lints.map
        );
    }

    #[test]
    fn build_artifacts_treats_missing_and_blank_stream_as_empty() {
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-build-stream").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        for args in [["init", "-q"], ["add", "."]] {
            let mut cmd = std::process::Command::new("git");
            for arg in args {
                cmd.arg(arg);
            }
            cmd.current_dir(&dir).status().expect("git");
        }
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        let cfg = ratchet_cfg();
        let warning = super::build_artifacts(&dir, &cfg, &report).expect("missing stream");
        assert!(warning.is_none(), "a git work tree is not reported");
        let lints = super::read_ledger(&report.join(super::LINTS)).expect("lints");
        assert!(lints.is_empty());
        fs::write(report.join(super::CLIPPY_STREAM), "  \n").expect("blank");
        let warning = super::build_artifacts(&dir, &cfg, &report).expect("blank stream");
        assert!(warning.is_none(), "a git work tree is not reported");
        let lints = super::read_ledger(&report.join(super::LINTS)).expect("lints");
        fs::remove_dir_all(&dir).ok();
        assert!(lints.is_empty());
    }

    #[test]
    fn stream_is_blank_only_for_whitespace() {
        assert!(super::stream_is_blank(""));
        assert!(super::stream_is_blank("\n\t  "));
        assert!(!super::stream_is_blank(r#"{"reason":"compiler-message"}"#));
    }

    #[test]
    fn build_artifacts_warns_when_the_tree_is_no_work_tree() {
        use std::fs;
        let dir = crate::scratch::Scratch::temp("lr-no-work-tree").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        fs::write(report.join(super::CLIPPY_STREAM), "\n").expect("stream");
        let warning = super::build_artifacts(&dir, &ratchet_cfg(), &report).expect("artifacts");
        fs::remove_dir_all(&dir).ok();
        assert!(
            warning
                .as_deref()
                .is_some_and(|line| line.contains("not a git work tree")),
            "an empty census is reported: {warning:?}"
        );
    }

    #[test]
    fn build_artifacts_noop_when_cap_lints_warn_is_off() {
        use std::fs;

        let dir = crate::scratch::Scratch::temp("lr-build-off").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("dir");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        let mut cfg = ratchet_cfg();
        cfg.enforce = None;
        super::build_artifacts(&dir, &cfg, &report).expect("noop");
        // Enforce omitted: no artifacts and no warning.
        assert!(!report.join(super::LINTS).exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[expect(
        clippy::too_many_lines,
        reason = "fixture config lists every gate field"
    )]
    fn ratchet_cfg() -> TopsConfig {
        TopsConfig {
            protocol: Protocol {
                id: "rust-tops".into(),
                version: "1.5.0".into(),
            },
            enforce: Some(Enforce::Ratchet),
            advisory: None,
            baseline: None,
            crate_: crate::config::Crate {
                name: "demo".into(),
                class: "library-core".into(),
            },
            goals: serde_json::json!({}),
            layers: Vec::new(),
            gates: Gates {
                coverage: CoverageGate {
                    line_min_pct: None,
                    region_min_pct: None,
                    per_file_line_min_pct: None,
                    exclude_globs: None,
                    patch_line_min_pct: None,
                },
                crap: CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
                    pr_budget_seconds: None,
                },
                base_ref: None,
                property: None,
                acceptance: None,
            },
            density: serde_json::json!({}),
            performance: None,
            agent: None,
            exemptions: None,
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "judged layers predicate test builds the full typed gate config"
    )]
    fn judged_layers_use_one_predicate() {
        let cfg = TopsConfig {
            protocol: Protocol {
                id: "rust-tops".into(),
                version: "1.5.0".into(),
            },
            enforce: Some(Enforce::Ratchet),
            advisory: None,
            baseline: None,
            crate_: crate::config::Crate {
                name: "demo".into(),
                class: "library-core".into(),
            },
            goals: serde_json::json!({}),
            layers: Vec::new(),
            gates: Gates {
                coverage: CoverageGate {
                    line_min_pct: None,
                    region_min_pct: None,
                    per_file_line_min_pct: None,
                    exclude_globs: None,
                    patch_line_min_pct: None,
                },
                crap: CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
                    pr_budget_seconds: None,
                },
                base_ref: None,
                property: None,
                acceptance: None,
            },
            density: serde_json::json!({}),
            performance: None,
            agent: None,
            exemptions: None,
        };
        let layers = JudgedLayers::of(
            &cfg,
            LayerRan {
                coverage: true,
                crap: false,
                static_lint: true,
            },
            std::path::Path::new("."),
        );
        assert!(!layers.coverage);
        assert!(layers.static_lint);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "exemption fixture covers live and expired static-lint records"
    )]
    fn live_exemptions_keep_only_live_static_lint_records() {
        use crate::config::{
            CoverageGate, CrapGate, Crate, Enforce, Gates, MutationGate, Protocol, TopsConfig,
        };
        use serde_json::json;

        let cfg = TopsConfig {
            protocol: Protocol {
                id: "rust-tops".into(),
                version: "1.5.0".into(),
            },
            enforce: Some(Enforce::Ratchet),
            advisory: None,
            baseline: None,
            crate_: Crate {
                name: "demo".into(),
                class: "library-core".into(),
            },
            goals: serde_json::json!({}),
            layers: Vec::new(),
            gates: Gates {
                coverage: CoverageGate {
                    line_min_pct: None,
                    region_min_pct: None,
                    per_file_line_min_pct: None,
                    exclude_globs: None,
                    patch_line_min_pct: None,
                },
                crap: CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
                    pr_budget_seconds: None,
                },
                base_ref: None,
                property: None,
                acceptance: None,
            },
            density: serde_json::json!({}),
            performance: None,
            agent: None,
            exemptions: Some(json!([
                {
                    "layer": "static-lint",
                    "path": "src/*.rs",
                    "expires": "2099-06-01"
                },
                {
                    "layer": "coverage",
                    "path": "src/*.rs",
                    "expires": "2099-06-01"
                },
                {
                    "layer": "static-lint",
                    "path": "src/old.rs",
                    "expires": "2000-01-02"
                }
            ])),
        };
        let live = super::live_exemptions(&cfg, "2020-01-15");
        assert_eq!(live.len(), 1, "{live:?}");
        let first = live.first().expect("one");
        assert_eq!(first.path, "src/*.rs");
        assert_eq!(first.expires, "2099-06-01");
    }
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a test fixture with four plain fields"
    )]
    fn stream_diagnostic(file: &str, code: &str, level: &str, primary: bool) -> String {
        format!(
            r#"{{"reason":"compiler-message","message":{{"level":"{level}","code":{{"code":"{code}"}},"spans":[{{"file_name":"{file}","is_primary":{primary}}}]}}}}"#
        )
    }

    #[test]
    fn test_example_and_excluded_files_still_count() {
        use crate::scope::{crate_root, Scope};
        use std::fs;
        let dir = crate::scratch::Scratch::temp("lr-targets").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        for sub in ["src", "tests", "examples"] {
            fs::create_dir_all(dir.join(sub)).expect("dir");
        }
        for sub in ["src/lib.rs", "tests/t.rs", "examples/e.rs"] {
            fs::write(dir.join(sub), "pub fn ok() {}\n").expect("file");
        }
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &["src/**".to_string()]);
        let raw = [
            stream_diagnostic(
                &format!("{}/tests/t.rs", dir.display()),
                "clippy::unwrap_used",
                "warning",
                true,
            ),
            stream_diagnostic(
                &format!("{}/examples/e.rs", dir.display()),
                "clippy::unwrap_used",
                "warning",
                true,
            ),
            stream_diagnostic(
                &format!("{}/src/lib.rs", dir.display()),
                "clippy::unwrap_used",
                "warning",
                true,
            ),
        ]
        .join("\n");
        let ledger = super::counts_from_stream(&raw, &scope, &dir).expect("count");
        fs::remove_dir_all(&dir).ok();
        assert_eq!(
            ledger.map.get("tests/t.rs::clippy::unwrap_used"),
            Some(&1),
            "{:?}",
            ledger.map
        );
        assert_eq!(
            ledger.map.get("examples/e.rs::clippy::unwrap_used"),
            Some(&1),
            "{:?}",
            ledger.map
        );
        assert_eq!(
            ledger.map.get("src/lib.rs::clippy::unwrap_used"),
            Some(&1),
            "coverage excludes must not filter lint counts: {:?}",
            ledger.map
        );
    }

    #[test]
    fn the_primary_span_names_the_file() {
        use crate::scope::{crate_root, Scope};
        use std::fs;
        let dir = crate::scratch::Scratch::temp("lr-primary").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(dir.join("src/other.rs"), "pub fn other() {}\n").expect("other");
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &[]);
        let raw = format!(
            r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::todo"}},"spans":[{{"file_name":"{}/src/other.rs","is_primary":false}},{{"file_name":"{}/src/lib.rs","is_primary":true}}]}}}}"#,
            dir.display(),
            dir.display()
        );
        let ledger = super::counts_from_stream(&raw, &scope, &dir).expect("count");
        fs::remove_dir_all(&dir).ok();
        assert_eq!(
            ledger.map.get("src/lib.rs::clippy::todo"),
            Some(&1),
            "{:?}",
            ledger.map
        );
        assert!(
            !ledger.map.keys().any(|key| key.contains("other.rs")),
            "{:?}",
            ledger.map
        );
    }

    #[test]
    fn an_error_with_a_code_is_a_compile_failure() {
        use crate::scope::{crate_root, Scope};
        use std::fs;
        let dir = crate::scratch::Scratch::temp("lr-coded-error").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &[]);
        let raw = stream_diagnostic(
            &format!("{}/src/lib.rs", dir.display()),
            "E0308",
            "error",
            true,
        );
        let err = super::counts_from_stream(&raw, &scope, &dir).unwrap_err();
        fs::remove_dir_all(&dir).ok();
        assert!(err.contains("compile error"), "{err}");
    }
}
