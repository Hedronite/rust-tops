//! The gate, `baseline --init` and the gate again, one member at a time: the
//! members of a workspace report into one directory. No member has a ledger
//! when it starts (`--resume` checks).
//!
//! A first gate may fail only on what the ledger records as debt. Any other
//! failure stops the run, and no ledger this run wrote is left.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde_json::Value;

use super::workspace::Member;
use crate::config::TopsConfig;
use crate::coverage_floor::{self, CoverageLedger};
use crate::{baseline, laws};

/// The layers whose failures `baseline --init` records.
const DEBT: [&str; 3] = ["static-lint", "coverage", "crap"];

/// The layers a second-gate failure may settle: timing drift on a quiet host
/// moves a measurement, and the ledger can keep the stricter one.
const SETTLE: [&str; 2] = ["coverage", "crap"];

/// Why the run stopped, and the exit code that says so.
#[derive(Debug)]
pub(super) struct Stop {
    pub(super) code: u8,
    pub(super) why: String,
}

impl Stop {
    fn at(code: u8, why: String) -> Option<Self> {
        Some(Self { code, why })
    }
}

/// Take every member to a green gate with a ledger, or say why not.
pub(super) fn prove(members: &[&Member]) -> Result<Option<Stop>> {
    let tops = std::env::current_exe().context("find this binary")?;
    let mut written = Vec::new();
    for member in members {
        if let Some(stop) = one(&tops, member, &mut written)? {
            for ledger in written {
                fs::remove_file(ledger).ok();
            }
            return Ok(Some(stop));
        }
    }
    Ok(None)
}

fn one(tops: &Path, member: &Member, written: &mut Vec<PathBuf>) -> Result<Option<Stop>> {
    if let Some(stop) = first_gate(tops, member, written)? {
        return Ok(Some(stop));
    }
    let cfg = crate::load_config(&member.dir)?;
    let ledger = baseline::path(&member.dir, &cfg);
    let code = gate(tops, &member.dir)?;
    if code == 0 {
        return Ok(None);
    }
    let report = last_report(&member.dir)?;
    let failed = failed_in(&report);
    if code == 1 && settle_eligible(&failed, &report) {
        return settle(tops, member, &ledger);
    }
    let why = format!(
        "{name}: the gate still fails with the baseline ({}); no baseline is left",
        failed.join(", "),
        name = member.name
    );
    Ok(Stop::at(code, why))
}

/// The first gate, its hard failures, and the ledger `baseline --init`
/// writes. `None` means the run goes on to the second gate.
fn first_gate(tops: &Path, member: &Member, written: &mut Vec<PathBuf>) -> Result<Option<Stop>> {
    let name = &member.name;
    let code = gate(tops, &member.dir)?;
    if code > 1 {
        let why = format!("{name}: the gate stopped with exit {code}; no baseline is written");
        return Ok(Stop::at(code, why));
    }
    let hard = hard_failures(&member.dir)?;
    if !hard.is_empty() {
        let why = format!("{name}: {} failed; no baseline is written", hard.join(", "));
        return Ok(Stop::at(1, why));
    }
    let cfg = crate::load_config(&member.dir)?;
    if run(tops, &["baseline", "--init"], &member.dir)? != 0 {
        let why = format!("{name}: `baseline --init` refused; no baseline is written");
        return Ok(Stop::at(1, why));
    }
    written.push(baseline::path(&member.dir, &cfg));
    Ok(None)
}

/// Whether a second-gate failure is drift the ledger can settle: every failed
/// layer is coverage or CRAP, and each one failed on a measurement rather
/// than not running at all.
fn settle_eligible(failed: &[String], report: &Value) -> bool {
    !failed.is_empty()
        && failed.iter().all(|layer| SETTLE.contains(&layer.as_str()))
        && failed
            .iter()
            .all(|layer| verdict_of(report, layer) == Some("fail"))
}

fn verdict_of<'a>(report: &'a Value, layer: &str) -> Option<&'a str> {
    report
        .get("layers")?
        .as_array()?
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(layer))?
        .get("verdict")?
        .as_str()
}

/// Merge the two gates into the conservative envelope, write it, print every
/// metric that moved, and run one confirmation gate. `None` means the
/// confirmation gate passed; `Some` means the run stops and [`prove`] removes
/// every ledger this run wrote.
fn settle(tops: &Path, member: &Member, ledger: &Path) -> Result<Option<Stop>> {
    match settle_ledger(tops, member, ledger) {
        Ok(stop) => Ok(stop),
        Err(err) => Ok(Stop::at(
            1,
            format!(
                "{}: the second gate's coverage or CRAP measurement could not be merged \
                 ({err:#}); no baseline is left",
                member.name
            ),
        )),
    }
}

fn settle_ledger(tops: &Path, member: &Member, ledger: &Path) -> Result<Option<Stop>> {
    let name = &member.name;
    let cfg = crate::load_config(&member.dir)?;
    let existing = baseline::read_v2(ledger, &cfg).map_err(|err| anyhow::anyhow!("{err}"))?;
    let merged = merged_ledger(&member.dir, &cfg, &existing)?;
    for note in widenings(&existing, &merged) {
        println!("{note}");
    }
    println!(
        "note: the timing drift above came from a quiet host; the baseline keeps the lower \
         coverage and the higher CRAP, and one confirmation gate checks it."
    );
    baseline::write_v2(ledger, &merged)?;
    let code = gate(tops, &member.dir)?;
    if code == 0 {
        return Ok(None);
    }
    let failed = failed_layers(&member.dir).unwrap_or_default();
    Ok(Stop::at(
        code,
        format!(
            "{name}: the confirmation gate still fails ({}); no baseline is left",
            failed.join(", ")
        ),
    ))
}

/// The Gate-2 debt, merged with the ledger: `max` CRAP per function, `min`
/// coverage per crate and file. The two sections a passing static-lint
/// measured stay as the ledger has them.
fn merged_ledger(
    dir: &Path,
    cfg: &TopsConfig,
    existing: &baseline::BaselineV2,
) -> Result<baseline::BaselineV2> {
    let report_dir = std::path::absolute(laws::artifact_dir(dir))
        .with_context(|| format!("resolve the report dir of {}", dir.display()))?;
    let scores = if cfg.gates.crap.cap().is_some() {
        baseline::read_last_crap_scores(dir, cfg, &report_dir)?
    } else {
        BTreeMap::new()
    };
    let coverage = if coverage_floor::floors_set(&cfg.gates.coverage) {
        baseline::read_last_coverage_debt(dir, cfg, &report_dir)?
    } else {
        None
    };
    Ok(baseline::BaselineV2 {
        functions: merge_functions(&existing.functions, &scores, cfg.gates.crap.cap()),
        coverage: merge_coverage(existing.coverage.as_ref(), coverage.as_ref()),
        ..existing.clone()
    })
}

fn merge_functions(
    old: &BTreeMap<String, f64>,
    current: &BTreeMap<String, f64>,
    cap: Option<f64>,
) -> BTreeMap<String, f64> {
    let Some(cap) = cap else {
        return BTreeMap::new();
    };
    let mut next = old.clone();
    for (key, &score) in current {
        if score > cap {
            let entry = next.entry(key.clone()).or_insert(score);
            *entry = entry.max(score);
        }
    }
    next
}

fn merge_coverage(
    old: Option<&CoverageLedger>,
    current: Option<&CoverageLedger>,
) -> Option<CoverageLedger> {
    let ledger = CoverageLedger {
        crate_line: merge_min(
            old.and_then(|old| old.crate_line),
            current.and_then(|cur| cur.crate_line),
        ),
        crate_region: merge_min(
            old.and_then(|old| old.crate_region),
            current.and_then(|cur| cur.crate_region),
        ),
        files: merge_files(
            old.and_then(|old| old.files.as_ref()),
            current.and_then(|cur| cur.files.as_ref()),
        ),
    };
    (!ledger.is_empty()).then_some(ledger)
}

/// `None` is no debt, which is above every floor: the other measurement wins,
/// and two `None`s stay `None`.
fn merge_min(old: Option<f64>, current: Option<f64>) -> Option<f64> {
    match (old, current) {
        (Some(old), Some(cur)) => Some(old.min(cur)),
        (old, None) => old,
        (None, cur) => cur,
    }
}

fn merge_files(
    old: Option<&BTreeMap<String, f64>>,
    current: Option<&BTreeMap<String, f64>>,
) -> Option<BTreeMap<String, f64>> {
    let mut next: BTreeMap<String, f64> = BTreeMap::new();
    for (map, other) in [(old, current), (current, old)] {
        let Some(map) = map else { continue };
        for (key, &value) in map {
            let merged = other
                .and_then(|other| other.get(key).copied())
                .map_or(value, |other| value.min(other));
            next.insert(key.clone(), merged);
        }
    }
    (!next.is_empty()).then_some(next)
}

/// One line for every metric that moved: a raised CRAP score or a lowered
/// coverage number.
fn widenings(old: &baseline::BaselineV2, merged: &baseline::BaselineV2) -> Vec<String> {
    let mut notes = function_widenings(old, merged);
    notes.extend(coverage_widenings(old, merged));
    notes
}

fn function_widenings(old: &baseline::BaselineV2, merged: &baseline::BaselineV2) -> Vec<String> {
    let mut notes = Vec::new();
    for (key, &score) in &merged.functions {
        let was = old.functions.get(key).copied();
        if was.is_none_or(|was| score > was + crate::crap_ratchet::EPSILON) {
            let was = was.map_or_else(|| "absent".to_string(), |was| format!("{was:.2}"));
            notes.push(format!("crap {key}: {was} -> {score:.2}"));
        }
    }
    notes
}

fn coverage_widenings(old: &baseline::BaselineV2, merged: &baseline::BaselineV2) -> Vec<String> {
    let mut notes = metric_widenings(old, merged);
    notes.extend(file_widenings(old, merged));
    notes
}

fn metric_widenings(old: &baseline::BaselineV2, merged: &baseline::BaselineV2) -> Vec<String> {
    let mut notes = Vec::new();
    for (what, was, now) in [
        (
            "coverage.crate_line",
            old.coverage.as_ref().and_then(|old| old.crate_line),
            merged.coverage.as_ref().and_then(|new| new.crate_line),
        ),
        (
            "coverage.crate_region",
            old.coverage.as_ref().and_then(|old| old.crate_region),
            merged.coverage.as_ref().and_then(|new| new.crate_region),
        ),
    ] {
        if let Some(now) = now {
            if was.is_none_or(|was| now < was) {
                let was = was.map_or_else(|| "absent".to_string(), |was| format!("{was:.2}"));
                notes.push(format!("{what}: {was} -> {now:.2}"));
            }
        }
    }
    notes
}

fn file_widenings(old: &baseline::BaselineV2, merged: &baseline::BaselineV2) -> Vec<String> {
    let mut notes = Vec::new();
    let empty = BTreeMap::new();
    let was = old
        .coverage
        .as_ref()
        .and_then(|old| old.files.as_ref())
        .unwrap_or(&empty);
    if let Some(files) = merged.coverage.as_ref().and_then(|new| new.files.as_ref()) {
        for (rel, &pct) in files {
            let before = was.get(rel).copied();
            if before.is_none_or(|before| pct < before) {
                let before =
                    before.map_or_else(|| "absent".to_string(), |before| format!("{before:.2}"));
                notes.push(format!("coverage.files {rel}: {before} -> {pct:.2}"));
            }
        }
    }
    notes
}

fn gate(tops: &Path, dir: &Path) -> Result<u8> {
    run(tops, &["gate", "--max-tier", "1"], dir)
}

/// This binary again, on `dir`, printing as it goes.
fn run(tops: &Path, args: &[&str], dir: &Path) -> Result<u8> {
    println!(
        "\n=== cargo tops {} --path {}",
        args.join(" "),
        dir.display()
    );
    let status = Command::new(tops)
        .args(args)
        .arg("--path")
        .arg(dir)
        .status()
        .with_context(|| format!("run cargo tops {}", args.join(" ")))?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(3))
}

/// The failed layers of the last gate that a ledger cannot record.
fn hard_failures(dir: &Path) -> Result<Vec<String>> {
    let mut failed = failed_layers(dir)?;
    failed.retain(|layer| !DEBT.contains(&layer.as_str()));
    Ok(failed)
}

fn last_report(dir: &Path) -> Result<Value> {
    laws::begin_gate();
    let report = laws::artifact_dir(dir).join("report.json");
    let raw = fs::read_to_string(dir.join(&report))
        .with_context(|| format!("read {}", report.display()))?;
    serde_json::from_str(&raw).context("report.json is not JSON")
}

fn failed_layers(dir: &Path) -> Result<Vec<String>> {
    Ok(failed_in(&last_report(dir)?))
}

fn failed_in(report: &Value) -> Vec<String> {
    report
        .get("layers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| {
            matches!(
                row.get("verdict").and_then(Value::as_str),
                Some("fail" | "not-run" | "tool-missing" | "tool-mismatch")
            )
        })
        .filter_map(|row| row.get("id")?.as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{failed_in, merge_coverage, merge_functions, settle_eligible, widenings};
    use crate::baseline::BaselineV2;
    use crate::coverage_floor::CoverageLedger;
    use crate::crap_ratchet::EPSILON;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn ledger_of(functions: BTreeMap<String, f64>, coverage: Option<CoverageLedger>) -> BaselineV2 {
        BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions,
            coverage,
            lints: None,
            suppressions: None,
            exemptions: None,
            regressions: None,
        }
    }

    #[test]
    fn only_a_measured_coverage_or_crap_failure_settles() {
        let report = |failed: &str, verdict: &str| {
            json!({"layers": [
                {"id": "unit", "verdict": "pass"},
                {"id": failed, "verdict": verdict},
            ]})
        };
        for layer in ["coverage", "crap"] {
            assert!(settle_eligible(
                &[layer.to_string()],
                &report(layer, "fail")
            ));
        }
        for verdict in ["not-run", "tool-missing", "tool-mismatch", "pass"] {
            assert!(
                !settle_eligible(&["coverage".to_string()], &report("coverage", verdict)),
                "{verdict}"
            );
        }
        assert!(!settle_eligible(
            &["unit".to_string()],
            &report("unit", "fail")
        ));
        assert!(!settle_eligible(
            &[
                "coverage".to_string(),
                "crap".to_string(),
                "unit".to_string()
            ],
            &json!({"layers": [
                {"id": "coverage", "verdict": "fail"},
                {"id": "crap", "verdict": "fail"},
                {"id": "unit", "verdict": "fail"},
            ]})
        ));
        assert!(!settle_eligible(&[], &report("coverage", "fail")));
    }

    #[test]
    fn the_merge_keeps_lower_coverage_and_higher_crap() {
        let old = BTreeMap::from([
            ("src/a.rs::f".to_string(), 7.0),
            ("src/a.rs::g".to_string(), 6.2),
        ]);
        let current = BTreeMap::from([
            ("src/a.rs::f".to_string(), 6.5),
            ("src/b.rs::h".to_string(), 6.9),
            ("src/b.rs::under".to_string(), 1.0),
        ]);
        let mut current = current;
        current.insert("src/b.rs::at-cap".to_string(), 6.0);
        let merged = merge_functions(&old, &current, Some(6.0));
        assert_eq!(merged.get("src/a.rs::f"), Some(&7.0));
        assert_eq!(merged.get("src/a.rs::g"), Some(&6.2));
        assert_eq!(merged.get("src/b.rs::h"), Some(&6.9));
        assert!(!merged.contains_key("src/b.rs::under"));
        assert!(
            !merged.contains_key("src/b.rs::at-cap"),
            "a score at the cap is not debt"
        );
        assert!(merge_functions(&old, &current, None).is_empty());
    }

    #[test]
    fn the_coverage_merge_takes_the_minimum_of_both_gates() {
        let old = CoverageLedger {
            crate_line: Some(94.0),
            crate_region: None,
            files: Some(BTreeMap::from([
                ("src/a.rs".to_string(), 80.0),
                ("src/b.rs".to_string(), 70.0),
            ])),
        };
        let current = CoverageLedger {
            crate_line: Some(95.0),
            crate_region: Some(89.0),
            files: Some(BTreeMap::from([
                ("src/a.rs".to_string(), 85.0),
                ("src/c.rs".to_string(), 60.0),
            ])),
        };
        let merged = merge_coverage(Some(&old), Some(&current)).expect("debt");
        assert_eq!(merged.crate_line, Some(94.0));
        assert_eq!(merged.crate_region, Some(89.0));
        let files = merged.files.expect("files");
        assert_eq!(files.get("src/a.rs"), Some(&80.0));
        assert_eq!(files.get("src/b.rs"), Some(&70.0));
        assert_eq!(files.get("src/c.rs"), Some(&60.0));
        assert!(merge_coverage(Some(&old), None).is_some());
        assert!(merge_coverage(None, None).is_none());
        assert!(merge_coverage(
            Some(&CoverageLedger {
                crate_line: None,
                crate_region: None,
                files: None,
            }),
            None,
        )
        .is_none());
    }

    #[test]
    fn widenings_name_every_moved_metric() {
        let old = ledger_of(
            BTreeMap::from([("src/a.rs::f".to_string(), 6.5)]),
            Some(CoverageLedger {
                crate_line: Some(95.0),
                crate_region: None,
                files: Some(BTreeMap::from([("src/a.rs".to_string(), 91.0)])),
            }),
        );
        let merged = ledger_of(
            BTreeMap::from([("src/a.rs::f".to_string(), 7.0)]),
            Some(CoverageLedger {
                crate_line: Some(94.0),
                crate_region: Some(89.0),
                files: Some(BTreeMap::from([
                    ("src/a.rs".to_string(), 90.0),
                    ("src/b.rs".to_string(), 88.0),
                ])),
            }),
        );
        let notes = widenings(&old, &merged);
        assert!(
            notes.iter().any(|note| note.contains("crap src/a.rs::f")),
            "{notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|note| note.contains("coverage.crate_line")),
            "{notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|note| note.contains("coverage.crate_region")),
            "{notes:?}"
        );
        assert!(
            notes.iter().any(|note| note.contains("src/b.rs")),
            "{notes:?}"
        );
    }

    fn cov(line: f64, region: f64, files: &[(&str, f64)]) -> Option<CoverageLedger> {
        Some(CoverageLedger {
            crate_line: Some(line),
            crate_region: Some(region),
            files: Some(
                files
                    .iter()
                    .map(|(rel, pct)| ((*rel).to_string(), *pct))
                    .collect(),
            ),
        })
    }

    #[test]
    fn widenings_ignore_an_unchanged_metric_and_a_higher_coverage() {
        let files = [("src/a.rs", 91.0), ("src/b.rs", 88.0)];
        let old = ledger_of(
            BTreeMap::from([("src/a.rs::f".to_string(), 7.0)]),
            cov(95.0, 90.0, &files),
        );
        let same = ledger_of(
            BTreeMap::from([("src/a.rs::f".to_string(), 7.0)]),
            cov(95.0, 90.0, &files),
        );
        assert!(
            widenings(&old, &same).is_empty(),
            "{:?}",
            widenings(&old, &same)
        );
        let at_epsilon = ledger_of(
            BTreeMap::from([("src/a.rs::f".to_string(), 7.0 + EPSILON)]),
            None,
        );
        assert!(
            widenings(&old, &at_epsilon).is_empty(),
            "a rise of one epsilon is not a widening"
        );
        let better = ledger_of(
            BTreeMap::from([("src/a.rs::f".to_string(), 7.0)]),
            cov(96.0, 91.0, &[("src/a.rs", 92.0), ("src/b.rs", 89.0)]),
        );
        assert!(
            widenings(&old, &better).is_empty(),
            "higher coverage is not a widening: {:?}",
            widenings(&old, &better)
        );
    }

    #[test]
    fn a_layer_failed_when_it_did_not_pass_for_a_reason() {
        let row = |id: &str, verdict: &str| json!({"id": id, "verdict": verdict});
        let report = json!({"layers": [
            row("a", "pass"), row("b", "fail"), row("c", "not-run"), row("d", "tool-missing"),
            row("e", "tool-mismatch"), row("f", "exempt"), row("g", "vacuous"),
            row("h", "not-evaluated"),
        ]});
        assert_eq!(failed_in(&report), ["b", "c", "d", "e"]);
        assert_eq!(failed_in(&json!({})), Vec::<String>::new());
    }
}
