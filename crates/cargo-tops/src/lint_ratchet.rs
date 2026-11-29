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
    pub(crate) fn of(cfg: &TopsConfig, ran: LayerRan) -> Self {
        Self {
            coverage: ran.coverage && crate::coverage_floor::floors_set(&cfg.gates.coverage),
            crap: ran.crap && cfg.gates.crap.cap().is_some(),
            static_lint: ran.static_lint && ratchet_active(cfg),
        }
    }
}

/// Under `ratchet`, or live `advisory` with a ledger path present, static-lint
/// counts lint diagnostics and runs the suppression census.
pub(crate) fn ratchet_active(cfg: &TopsConfig) -> bool {
    match cfg.enforce {
        Some(Enforce::Ratchet) => true,
        Some(Enforce::Advisory) => true,
        Some(Enforce::Hard) | None => false,
    }
}

/// Advisory counts debt only when the ledger file exists (per spec §2.3).
pub(crate) fn advisory_counts(cfg: &TopsConfig, dir: &Path) -> bool {
    cfg.enforce == Some(Enforce::Advisory) && baseline::path(dir, cfg).exists()
}

pub(crate) fn use_cap_lints_warn(cfg: &TopsConfig, dir: &Path) -> bool {
    match cfg.enforce {
        Some(Enforce::Ratchet) => true,
        Some(Enforce::Advisory) => advisory_counts(cfg, dir),
        Some(Enforce::Hard) | None => false,
    }
}

/// Count lint diagnostics in `clippy.jsonl`, and non-lint compile errors in it.
#[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
pub(crate) fn counts_from_stream(raw: &str, scope: &Scope) -> Result<CountLedger, String> {
    let mut map: BTreeMap<String, u64> = BTreeMap::new();
    let mut compile_errors = 0usize;
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if value.get("reason").and_then(Value::as_str) != Some("compiler-message") {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        let level = message.get("level").and_then(Value::as_str).unwrap_or("");
        if level == "error" {
            let code = message.pointer("/code/code").and_then(Value::as_str);
            if code.is_none() {
                compile_errors += 1;
                continue;
            }
        }
        let Some(lint) = message.pointer("/code/code").and_then(Value::as_str) else {
            continue;
        };
        let spans = message.get("spans").and_then(Value::as_array);
        let rel = spans
            .and_then(|s| s.first())
            .and_then(|span| span.get("file_name"))
            .and_then(Value::as_str)
            .and_then(|file| scope.production(file));
        let Some(rel) = rel else {
            continue;
        };
        let key = format!("{rel}::{lint}");
        *map.entry(key).or_insert(0) += 1;
    }
    if compile_errors > 0 {
        return Err(format!(
            "{compile_errors} compile error(s) without a lint code in {CLIPPY_STREAM}"
        ));
    }
    Ok(CountLedger { map })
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
            vec![format!(
                "baseline has no {what} section yet (pre-2.4 ledger); not judged"
            )],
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

#[derive(Clone, Debug, PartialEq)]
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

#[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
pub(crate) fn judge_static_ledger(
    cfg: &TopsConfig,
    dir: &Path,
    report: &Path,
    scope: &Scope,
    ledger: &BaselineV2,
    layers: JudgedLayers,
) -> (Vec<String>, StaticLintNumbers, Vec<String>) {
    let mut problems = Vec::new();
    let mut warnings = Vec::new();
    let mut numbers = StaticLintNumbers {
        lint_keys: 0,
        suppression_keys: 0,
        lint_problems: 0,
        suppression_problems: 0,
        warnings: Vec::new(),
    };
    if !layers.static_lint {
        return (problems, numbers, warnings);
    }
    let lint_judge = lint_section(ledger).map(|section| {
        let path = report.join(LINTS);
        read_ledger(&path).map(|current| {
            numbers.lint_keys = current.map.len();
            judge_counts("lints", &current, Some(section))
        })
    });
    let supp_judge = suppression_section(ledger).map(|section| {
        let path = report.join(SUPPRESSIONS);
        read_ledger(&path).map(|current| {
            numbers.suppression_keys = current.map.len();
            judge_counts("suppressions", &current, Some(section))
        })
    });
    let (lint_problems, lint_warn) = match lint_judge {
        Some(Ok(pair)) => pair,
        Some(Err(err)) => {
            problems.push(format!("static-lint: {err}"));
            return (problems, numbers, warnings);
        }
        None => (Vec::new(), Vec::new()),
    };
    let (supp_problems, supp_warn) = match supp_judge {
        Some(Ok(pair)) => pair,
        Some(Err(err)) => {
            problems.push(format!("static-lint: {err}"));
            return (problems, numbers, warnings);
        }
        None => (Vec::new(), Vec::new()),
    };
    numbers.lint_problems = lint_problems.len();
    numbers.suppression_problems = supp_problems.len();
    problems.extend(
        lint_problems
            .into_iter()
            .map(|p| format!("static-lint: {p}")),
    );
    problems.extend(
        supp_problems
            .into_iter()
            .map(|p| format!("static-lint: {p}")),
    );
    warnings.extend(lint_warn);
    warnings.extend(supp_warn);
    numbers.warnings = warnings.clone();
    let _ = (cfg, dir, scope);
    (problems, numbers, warnings)
}

fn stream_is_blank(raw: &str) -> bool {
    raw.trim().is_empty()
}

pub(crate) fn build_artifacts(dir: &Path, cfg: &TopsConfig, report: &Path) -> Result<(), String> {
    if !use_cap_lints_warn(cfg, dir) {
        return Ok(());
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
                counts_from_stream(&raw, &scope)?
            }
        }
    };
    write_ledger(&report.join(LINTS), &lints)?;
    let suppressions = crate::suppressions::census(dir, &scope).unwrap_or_default();
    write_ledger(&report.join(SUPPRESSIONS), &suppressions)?;
    Ok(())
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
    #[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
    fn ratchet_active_tracks_enforce() {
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
                },
                crap: CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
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
        assert!(super::ratchet_active(&cfg));
        cfg.enforce = None;
        assert!(!super::ratchet_active(&cfg));
    }

    #[test]
    fn compile_errors_without_a_lint_code_fail_the_stream() {
        use crate::scope::{crate_root, Scope};
        use std::fs;

        let dir = std::env::temp_dir().join(format!("lint-stream-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        let scope = Scope::new(&dir, &crate_root(&dir, "demo"), &[]);
        let raw = format!(
            r#"{{"reason":"compiler-message","message":{{"level":"error","message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}"#,
            dir.display()
        );
        let err = super::counts_from_stream(&raw, &scope).unwrap_err();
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
    fn advisory_counts_need_advisory_mode_and_a_ledger_file() {
        use std::fs;

        let dir = std::env::temp_dir().join(format!("lr-advisory-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("dir");
        let mut cfg = ratchet_cfg();
        cfg.enforce = Some(Enforce::Ratchet);
        assert!(super::use_cap_lints_warn(&cfg, &dir));
        assert!(!super::advisory_counts(&cfg, &dir));

        cfg.enforce = Some(Enforce::Advisory);
        assert!(!super::use_cap_lints_warn(&cfg, &dir));
        assert!(!super::advisory_counts(&cfg, &dir));
        fs::write(
            crate::baseline::path(&dir, &cfg),
            r#"{"version":2,"crate":"demo","functions":{}}"#,
        )
        .expect("baseline");
        assert!(super::advisory_counts(&cfg, &dir));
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

        let dir = std::env::temp_dir().join(format!("lr-stream-dup-{}", std::process::id()));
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
        let raw = format!("{line}\n{line}\n{rustc}");
        let ledger = super::counts_from_stream(&raw, &scope).expect("parse");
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

        let dir = std::env::temp_dir().join(format!("lr-read-{}", std::process::id()));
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

        let dir = std::env::temp_dir().join(format!("lr-bad-json-{}", std::process::id()));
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
    #[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
    fn judge_static_ledger_splits_lint_and_suppression_sections() {
        use crate::baseline::BaselineV2;
        use crate::scope::{crate_root, Scope};
        use std::fs;

        let dir = std::env::temp_dir().join(format!("lr-judge-{}", std::process::id()));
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

        let dir = std::env::temp_dir().join(format!("lr-off-{}", std::process::id()));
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

    #[test]
    fn build_artifacts_turns_a_nonempty_stream_into_a_ledger() {
        use std::fs;

        let dir = std::env::temp_dir().join(format!("lr-build-on-{}", std::process::id()));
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
        super::build_artifacts(&dir, &ratchet_cfg(), &report).expect("ok stream");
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

        let dir = std::env::temp_dir().join(format!("lr-build-stream-{}", std::process::id()));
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
        let cfg = ratchet_cfg();
        super::build_artifacts(&dir, &cfg, &report).expect("missing stream");
        let lints = super::read_ledger(&report.join(super::LINTS)).expect("lints");
        assert!(lints.is_empty());
        fs::write(report.join(super::CLIPPY_STREAM), "  \n").expect("blank");
        super::build_artifacts(&dir, &cfg, &report).expect("blank stream");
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
    fn build_artifacts_noop_when_cap_lints_warn_is_off() {
        use std::fs;

        let dir = std::env::temp_dir().join(format!("lr-build-off-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("dir");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        let mut cfg = ratchet_cfg();
        cfg.enforce = None;
        super::build_artifacts(&dir, &cfg, &report).expect("noop");
        assert!(!report.join(super::LINTS).exists());
        fs::remove_dir_all(&dir).ok();
    }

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
                },
                crap: CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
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
    #[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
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
                },
                crap: CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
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
        );
        assert!(!layers.coverage);
        assert!(layers.static_lint);
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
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
                },
                crap: CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: MutationGate {
                    unexplained_survivors_max: 0,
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
}
