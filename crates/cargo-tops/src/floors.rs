//! The coverage floors and the CRAP threshold/ratchet, judged on the reports
//! this gate's coverage and crap layers wrote (§2.3, §4, §7.3, §16).
//!
//! `gate` calls [`judge`] after every layer has run. A layer that did not
//! pass wrote nothing to judge and has already failed the gate, so only a
//! passed coverage run and a passed crap run are read. Every miss is one
//! problem line, and any problem fails the gate.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

use crate::baseline::{self, BaselineV2};
use crate::config::{Enforce, TopsConfig};
use crate::coverage_floor::{self, CoverageLedger};
use crate::crap_ratchet::{self, Score};
use crate::exemptions::{self, Exemption};
use crate::facts::{Outcome, Run};
use crate::laws;
use crate::lint_ratchet;
use crate::patch_coverage::{self, PatchJudgement, PatchNumbers};
use crate::scope::{crate_root, Scope};
use crate::steps::{self, Base};

/// The default legacy v1 baseline, in the Cargo target directory (§16).
pub(crate) const BASELINE: &str = "crap-baseline.json";

/// The coverage numbers a gate judged: the floors and what the report held.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CoverageNumbers {
    pub(crate) line_pct: Option<f64>,
    pub(crate) region_pct: Option<f64>,
    pub(crate) line_floor: Option<f64>,
    pub(crate) region_floor: Option<f64>,
    pub(crate) per_file_line_floor: Option<f64>,
    /// Production files of the crate in the report.
    pub(crate) files: usize,
    /// Changed-line patch numbers when `patch_line_min_pct` is configured.
    pub(crate) patch: Option<PatchNumbers>,
}

impl CoverageNumbers {
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let mut value = serde_json::json!({
            "files": self.files,
            "line_pct": self.line_pct,
            "region_pct": self.region_pct,
            "line_floor": self.line_floor,
            "region_floor": self.region_floor,
            "per_file_line_floor": self.per_file_line_floor,
        });
        if let Some(patch) = &self.patch {
            if let Some(map) = value.as_object_mut() {
                map.insert("patch".into(), serde_json::json!(patch));
            }
        }
        value
    }
}

/// The CRAP numbers a gate judged: the threshold and what the report held.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CrapNumbers {
    pub(crate) threshold: f64,
    pub(crate) max: Option<f64>,
    /// Production functions of the crate in the report.
    pub(crate) functions: usize,
    /// Functions that failed the threshold or the ratchet.
    pub(crate) over: usize,
    pub(crate) baseline: bool,
}

impl CrapNumbers {
    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "threshold": self.threshold,
            "functions": self.functions,
            "max": self.max,
            "over": self.over,
            "baseline": self.baseline,
        })
    }
}

/// Everything [`judge`] found: the problems and the numbers that failed or
/// passed them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Judged {
    pub(crate) problems: Vec<String>,
    pub(crate) coverage: Option<CoverageNumbers>,
    pub(crate) coverage_problems: usize,
    pub(crate) crap: Option<CrapNumbers>,
    pub(crate) crap_problems: usize,
    pub(crate) static_lint: Option<lint_ratchet::StaticLintNumbers>,
    pub(crate) static_lint_problems: usize,
    pub(crate) ledger_warnings: Vec<String>,
}

/// Every coverage floor and CRAP rule this gate's reports miss. `report`
/// is the gate's artifact directory.
#[expect(
    clippy::too_many_lines,
    reason = "judge assembles coverage, CRAP and static-lint floors in gate order"
)]
pub(crate) fn judge(
    dir: &Path,
    cfg: &TopsConfig,
    runs: &[Run],
    report: &Path,
    base: &Base,
) -> Judged {
    let coverage = layer_passed(runs, "coverage");
    let crap = layer_passed(runs, "crap");
    let static_lint = layer_passed(runs, "static-lint");
    if [coverage, crap, static_lint]
        .into_iter()
        .filter(|on| *on)
        .count()
        == 0
    {
        return Judged::default();
    }
    let globs = cfg.gates.coverage.exclude_globs.clone().unwrap_or_default();
    let scope = Scope::new(dir, &crate_root(dir, &cfg.crate_.name), &globs);
    let today = exemptions::today();
    let ledger = load_v2(dir, cfg);
    let mut judged = Judged::default();
    attach_ledger_faults(&mut judged, dir, cfg, &ledger, runs);
    if coverage {
        let (found, numbers) = judge_coverage(cfg, &scope, report, &today, &ledger, base);
        judged.coverage_problems += found.len();
        judged.problems.extend(found);
        judged.coverage = Some(numbers);
    }
    if crap {
        let (found, numbers) = judge_crap(dir, cfg, &scope, report, &today, &ledger);
        judged.crap_problems += found.len();
        judged.problems.extend(found);
        judged.crap = numbers;
    }
    let floor = crate::facts::strict_lint_floor_problems(dir, cfg);
    if static_lint {
        judged.static_lint_problems += floor.len();
    }
    judged.problems.extend(floor);
    if static_lint {
        let layers = lint_ratchet::JudgedLayers::of(
            cfg,
            lint_ratchet::LayerRan {
                coverage,
                crap,
                static_lint,
            },
            dir,
        );
        let (found, numbers, warnings) =
            judge_static_lint(dir, cfg, report, &scope, &ledger, layers);
        judged.static_lint_problems += found.len();
        judged.problems.extend(found);
        judged.static_lint = numbers;
        judged.ledger_warnings.extend(warnings);
    }
    judged
}

fn judge_static_lint(
    dir: &Path,
    cfg: &TopsConfig,
    report: &Path,
    scope: &Scope,
    ledger: &LedgerLoad,
    layers: lint_ratchet::JudgedLayers,
) -> (
    Vec<String>,
    Option<lint_ratchet::StaticLintNumbers>,
    Vec<String>,
) {
    let (mut problems, mut warnings) = build_static_artifacts(dir, cfg, report);
    if !layers.static_lint {
        return (problems, None, Vec::new());
    }
    let Some((found, numbers, section_warnings)) =
        judge_ledger_sections(cfg, dir, report, scope, ledger, layers)
    else {
        return (problems, None, warnings);
    };
    problems.extend(found);
    warnings.extend(section_warnings);
    (problems, Some(numbers), warnings)
}

fn build_static_artifacts(
    dir: &Path,
    cfg: &TopsConfig,
    report: &Path,
) -> (Vec<String>, Vec<String>) {
    if !lint_ratchet::use_cap_lints_warn(cfg, dir) {
        return (Vec::new(), Vec::new());
    }
    match lint_ratchet::build_artifacts(dir, cfg, report) {
        Ok(warning) => (Vec::new(), warning.into_iter().collect()),
        Err(err) => (vec![format!("static-lint: {err}")], Vec::new()),
    }
}

fn judge_ledger_sections(
    cfg: &TopsConfig,
    dir: &Path,
    report: &Path,
    scope: &Scope,
    ledger: &LedgerLoad,
    layers: lint_ratchet::JudgedLayers,
) -> Option<(Vec<String>, lint_ratchet::StaticLintNumbers, Vec<String>)> {
    let LedgerLoad::Present(v2) = ledger else {
        return None;
    };
    Some(lint_ratchet::judge_static_ledger(
        cfg, dir, report, scope, v2, layers,
    ))
}

fn attach_ledger_faults(
    judged: &mut Judged,
    dir: &Path,
    cfg: &TopsConfig,
    ledger: &LedgerLoad,
    runs: &[Run],
) {
    let layers = lint_ratchet::JudgedLayers::of(
        cfg,
        lint_ratchet::LayerRan {
            coverage: layer_passed(runs, "coverage"),
            crap: layer_passed(runs, "crap"),
            static_lint: layer_passed(runs, "static-lint"),
        },
        dir,
    );
    match ledger {
        LedgerLoad::Invalid(err) => record_on_judged(judged, layers, err),
        LedgerLoad::Absent if cfg.enforce == Some(Enforce::Ratchet) => {
            record_missing(judged, dir, cfg, layers);
        }
        LedgerLoad::Off | LedgerLoad::Present(_) | LedgerLoad::Absent => {}
    }
}

fn record_missing(
    judged: &mut Judged,
    dir: &Path,
    cfg: &TopsConfig,
    layers: lint_ratchet::JudgedLayers,
) {
    let msg = format!(
        "missing baseline {}; run `cargo tops baseline --init` (PROTOCOL.md §2.3, §16.2)",
        baseline::path(dir, cfg).display()
    );
    let layers = lint_ratchet::JudgedLayers {
        static_lint: false,
        ..layers
    };
    record_on_judged(judged, layers, &msg);
}

fn record_on_judged(judged: &mut Judged, layers: lint_ratchet::JudgedLayers, msg: &str) {
    if layers.coverage {
        record_coverage_fault(judged, msg);
    }
    if layers.crap {
        record_crap_fault(judged, msg);
    }
    if layers.static_lint {
        record_static_lint_fault(judged, msg);
    }
}

fn record_static_lint_fault(judged: &mut Judged, msg: &str) {
    judged.problems.push(format!("static-lint: {msg}"));
    judged.static_lint_problems += 1;
}

fn record_coverage_fault(judged: &mut Judged, msg: &str) {
    judged.problems.push(format!("coverage: {msg}"));
    judged.coverage_problems += 1;
}

fn record_crap_fault(judged: &mut Judged, msg: &str) {
    judged.problems.push(format!("crap: {msg}"));
    judged.crap_problems += 1;
}

fn layer_passed(runs: &[Run], layer: &str) -> bool {
    runs.iter()
        .any(|run| run.layer == layer && run.outcome == Outcome::Passed)
}

fn announce_coverage(scope: &Scope, gate: &crate::config::CoverageGate) {
    println!(
        "\n==> [coverage] floors for {}: line {}, region {}, per-file line {}",
        scope.root().display(),
        floor(gate.line_min_pct),
        floor(gate.region_min_pct),
        floor(gate.per_file_line_min_pct)
    );
}

fn judge_coverage(
    cfg: &TopsConfig,
    scope: &Scope,
    report: &Path,
    today: &str,
    ledger: &LedgerLoad,
    base: &Base,
) -> (Vec<String>, CoverageNumbers) {
    let gate = &cfg.gates.coverage;
    let mut numbers = CoverageNumbers {
        line_floor: gate.line_min_pct,
        region_floor: gate.region_min_pct,
        per_file_line_floor: gate.per_file_line_min_pct,
        ..CoverageNumbers::default()
    };
    announce_coverage(scope, gate);
    if !coverage_floor::floors_set(gate) {
        println!("    no floor is set, so there is nothing to judge");
        return (Vec::new(), numbers);
    }
    let (live, mut problems) = split(cfg, "coverage", today);
    let summary = report.join(steps::SUMMARY);
    match read(&summary).and_then(|raw| coverage_floor::production_files(&raw, scope)) {
        Ok(files) => {
            (numbers.line_pct, numbers.region_pct) = coverage_floor::percents(&files);
            numbers.files = files.len();
            if ledger.ready(cfg) {
                problems.extend(coverage_floor::judge(
                    &files,
                    gate,
                    &live,
                    coverage_ratchet(cfg, ledger),
                ));
            }
        }
        Err(err) => problems.push(format!("coverage: {}: {err}", summary.display())),
    }
    if let Some(floor) = gate.patch_line_min_pct {
        let patch = judge_patch(report, scope, floor, &live, base);
        problems.extend(patch.problems);
        numbers.patch = Some(patch.numbers);
    }
    tally(&problems);
    (problems, numbers)
}

fn judge_patch(
    report: &Path,
    scope: &Scope,
    floor: f64,
    exempt: &[Exemption],
    base: &Base,
) -> PatchJudgement {
    patch_coverage::judge_report(report, scope, floor, exempt, base)
}

fn coverage_ratchet<'a>(cfg: &TopsConfig, ledger: &'a LedgerLoad) -> Option<&'a CoverageLedger> {
    match (cfg.enforce, ledger) {
        (Some(Enforce::Ratchet | Enforce::Advisory), LedgerLoad::Present(v2)) => {
            Some(v2.coverage.as_ref().unwrap_or(&coverage_floor::EMPTY))
        }
        _ => None,
    }
}

fn floor(pct: Option<f64>) -> String {
    pct.map_or_else(|| "not set".to_string(), |pct| format!(">= {pct}%"))
}

fn judge_crap(
    dir: &Path,
    cfg: &TopsConfig,
    scope: &Scope,
    report: &Path,
    today: &str,
    ledger: &LedgerLoad,
) -> (Vec<String>, Option<CrapNumbers>) {
    let Some(threshold) = cfg.gates.crap.cap() else {
        println!(
            "\n==> [crap] no threshold_agent or threshold_production: not judged here \
             (a workspace root keeps its packages' floors)"
        );
        return (Vec::new(), None);
    };
    announce_crap_header(dir, cfg, scope, report, threshold);
    let (live, mut problems) = split(cfg, "crap", today);
    let crap = report.join(steps::CRAP);
    let scores = read(&crap)
        .and_then(|raw| crap_ratchet::production_scores(&raw, scope))
        .map_err(|err| format!("{}: {err}", crap.display()));
    let mut numbers = CrapNumbers {
        threshold,
        ..CrapNumbers::default()
    };
    match scores {
        Ok(current) => {
            numbers.max = current.iter().map(|score| score.crap).reduce(f64::max);
            numbers.functions = current.len();
            if ledger.ready(cfg) {
                match crap_baseline(dir, cfg, scope, report, ledger) {
                    Ok(before) => {
                        announce(cfg.enforce, before.as_deref());
                        let over =
                            crap_ratchet::judge(&current, before.as_deref(), threshold, &live);
                        numbers.over = over.len();
                        numbers.baseline = before.is_some();
                        problems.extend(over);
                    }
                    Err(err) => problems.push(format!("crap: {err}")),
                }
            }
        }
        Err(err) => problems.push(format!("crap: {err}")),
    }
    tally(&problems);
    (problems, Some(numbers))
}

fn announce_crap_header(
    dir: &Path,
    cfg: &TopsConfig,
    scope: &Scope,
    report: &Path,
    threshold: f64,
) {
    match cfg.enforce {
        Some(Enforce::Hard) => println!(
            "\n==> [crap] threshold {threshold} in {} (enforce: hard; baseline disabled)",
            scope.root().display()
        ),
        Some(Enforce::Ratchet | Enforce::Advisory) => println!(
            "\n==> [crap] threshold {threshold} on new functions in {}; ratchet against {}",
            scope.root().display(),
            baseline::path(dir, cfg).display()
        ),
        None => println!(
            "\n==> [crap] threshold {threshold} on new functions in {}; ratchet against {}",
            scope.root().display(),
            baseline_path(dir, cfg, report).display()
        ),
    }
}

enum LedgerLoad {
    Off,
    Present(Box<BaselineV2>),
    Absent,
    Invalid(String),
}

impl LedgerLoad {
    /// Floor and cap judging run when the ledger is usable for this mode.
    fn ready(&self, cfg: &TopsConfig) -> bool {
        match self {
            Self::Off | Self::Present(_) => true,
            Self::Absent => cfg.enforce == Some(Enforce::Advisory),
            Self::Invalid(_) => false,
        }
    }
}

fn load_v2(dir: &Path, cfg: &TopsConfig) -> LedgerLoad {
    match cfg.enforce {
        Some(Enforce::Hard) | None => LedgerLoad::Off,
        Some(Enforce::Ratchet | Enforce::Advisory) => read_v2_mode(dir, cfg),
    }
}

fn read_v2_mode(dir: &Path, cfg: &TopsConfig) -> LedgerLoad {
    let path = baseline::path(dir, cfg);
    if !path.exists() {
        return LedgerLoad::Absent;
    }
    match baseline::read_v2(&path, cfg) {
        Ok(v2) => LedgerLoad::Present(Box::new(v2)),
        Err(err) => LedgerLoad::Invalid(err),
    }
}

fn crap_baseline(
    dir: &Path,
    cfg: &TopsConfig,
    scope: &Scope,
    report: &Path,
    ledger: &LedgerLoad,
) -> Result<Option<Vec<Score>>, String> {
    match (cfg.enforce, ledger) {
        (None, _) => read_baseline(&baseline_path(dir, cfg, report), scope),
        (Some(Enforce::Hard), _) | (_, LedgerLoad::Off | LedgerLoad::Invalid(_)) => Ok(None),
        (Some(Enforce::Ratchet | Enforce::Advisory), LedgerLoad::Present(v2)) => {
            Ok(Some(baseline::scores_from(v2.as_ref())))
        }
        (Some(Enforce::Ratchet | Enforce::Advisory), LedgerLoad::Absent) => Ok(None),
    }
}

/// Without a baseline under legacy 1.4.0 mode, say how to make one.
fn announce(enforce: Option<Enforce>, baseline: Option<&[Score]>) {
    if enforce.is_none() && baseline.is_none() {
        println!(
            "    no baseline: every function is judged as new. After a gate run, \
             `cargo tops crap-baseline` records one (PROTOCOL.md §16)"
        );
    }
}

/// `gates.crap.baseline` under `dir`, or [`BASELINE`] in the Cargo target
/// directory, the parent of the artifact directory `report`.
pub(crate) fn baseline_path(dir: &Path, cfg: &TopsConfig, report: &Path) -> PathBuf {
    cfg.gates.crap.baseline.as_deref().map_or_else(
        || report.parent().unwrap_or(report).join(BASELINE),
        |rel| dir.join(rel),
    )
}

/// The legacy v1 baseline's production scores. A missing file is `None`; one
/// that cannot be read or is not a report is an error, never "no baseline".
fn read_baseline(path: &Path, scope: &Scope) -> Result<Option<Vec<Score>>, String> {
    match fs::read_to_string(path) {
        Ok(raw) => crap_ratchet::production_scores(&raw, scope)
            .map(Some)
            .map_err(|err| format!("baseline {}: {err}", path.display())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("baseline {}: {err}", path.display())),
    }
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|err| err.to_string())
}

/// The live `layer` exemptions, and one problem per record that expired.
fn split(cfg: &TopsConfig, layer: &str, today: &str) -> (Vec<Exemption>, Vec<String>) {
    let (live, expired): (Vec<Exemption>, Vec<Exemption>) =
        exemptions::for_layer(cfg.exemptions.as_ref(), layer)
            .into_iter()
            .partition(|record| record.live(today));
    let problems = expired
        .iter()
        .map(|record| record.expired_problem(layer))
        .collect();
    (live, problems)
}

fn tally(problems: &[String]) {
    if problems.is_empty() {
        println!("    ok");
    } else {
        println!("    {} problem(s), listed at the end", problems.len());
    }
}

/// `cargo tops crap-baseline` (legacy v1 compatibility alias): the last gate's
/// CRAP report, sorted, written to the legacy baseline path.
pub(crate) fn record_baseline(dir: &Path, cfg: &TopsConfig) -> Result<()> {
    laws::begin_gate();
    let report = std::path::absolute(laws::artifact_dir(dir))
        .with_context(|| format!("resolve the report dir of {}", dir.display()))?;
    let source = report.join(steps::CRAP);
    let raw = fs::read_to_string(&source).with_context(|| {
        format!(
            "read {}; run `cargo tops gate` with the crap layer first",
            source.display()
        )
    })?;
    let (text, count) =
        crap_ratchet::baseline_json(&raw).map_err(|err| anyhow!("{}: {err}", source.display()))?;
    let out = baseline_path(dir, cfg, &report);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    fs::write(&out, text).with_context(|| format!("write {}", out.display()))?;
    println!(
        "wrote {} ({count} functions from {})",
        out.display(),
        source.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CoverageGate, CrapGate, Gates, MutationGate, Protocol};
    use serde_json::json;
    use std::path::Path;

    fn ran_cov() -> lint_ratchet::LayerRan {
        lint_ratchet::LayerRan {
            coverage: true,
            crap: false,
            static_lint: false,
        }
    }

    fn judged(line: Option<f64>, ran: lint_ratchet::LayerRan) -> lint_ratchet::JudgedLayers {
        lint_ratchet::JudgedLayers::of(&cfg(line, None), ran, Path::new("."))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "fixture config lists every gate field"
    )]
    fn cfg(line: Option<f64>, cap: Option<f64>) -> TopsConfig {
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
            goals: json!({}),
            layers: Vec::new(),
            gates: Gates {
                coverage: CoverageGate {
                    line_min_pct: line,
                    region_min_pct: None,
                    per_file_line_min_pct: None,
                    exclude_globs: None,
                    patch_line_min_pct: None,
                },
                crap: CrapGate {
                    threshold_agent: cap,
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
            density: json!({}),
            performance: None,
            agent: None,
            exemptions: None,
        }
    }

    #[test]
    fn a_static_lint_fault_increments_the_static_lint_counter() {
        let mut judged = Judged::default();
        record_static_lint_fault(&mut judged, "broken");
        assert_eq!(judged.static_lint_problems, 1, "static_lint_problems");
        assert_eq!(
            judged.problems,
            vec!["static-lint: broken".to_string()],
            "problem text"
        );
    }

    #[test]
    fn judge_skips_measurement_when_no_layer_passed() {
        use crate::facts::{Outcome, Run};

        let dir = Path::new("/no-such-judge-idle");
        let report = Path::new("/no-such-judge-report");
        let judged = judge(dir, &cfg(None, None), &[], report, &Base::unused());
        assert!(judged.problems.is_empty(), "{:?}", judged.problems);
        assert!(judged.coverage.is_none());
        assert!(judged.crap.is_none());
        assert!(judged.static_lint.is_none());

        let idle = Run {
            layer: "coverage".into(),
            cmd: String::new(),
            step: String::new(),
            outcome: Outcome::Failed,
            note: None,
        };
        let judged = judge(dir, &cfg(None, None), &[idle], report, &Base::unused());
        assert!(judged.problems.is_empty(), "{:?}", judged.problems);
    }

    #[test]
    fn bad_clippy_artifacts_increment_static_lint_problems() {
        use crate::facts::{Outcome, Run};
        use std::fs;

        let dir = crate::scratch::Scratch::temp("floors-clippy").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        write_strict_table(&dir);
        fs::write(
            dir.join("rust-tops.yaml"),
            include_str!("../templates/rust-tops.example.yaml"),
        )
        .expect("yaml");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        fs::create_dir_all(report.join("clippy.jsonl")).expect("stream is a directory");
        let runs = [Run {
            layer: "static-lint".into(),
            cmd: "clippy".into(),
            step: "clippy".into(),
            outcome: Outcome::Passed,
            note: None,
        }];
        let judged = judge(&dir, &cfg(None, None), &runs, &report, &Base::unused());
        fs::remove_dir_all(&dir).ok();
        assert_eq!(judged.static_lint_problems, 1, "{:?}", judged.problems);
        assert!(
            judged
                .problems
                .first()
                .is_some_and(|p| p.starts_with("static-lint:")),
            "{:?}",
            judged.problems
        );
    }

    #[test]
    fn a_crap_layer_fault_increments_the_crap_counter() {
        let mut judged = Judged::default();
        record_crap_fault(&mut judged, "broken");
        assert_eq!(judged.crap_problems, 1, "crap_problems");
        assert_eq!(judged.coverage_problems, 0, "coverage_problems");
        assert_eq!(
            judged.problems,
            vec!["crap: broken".to_string()],
            "problem text"
        );
    }

    #[test]
    fn a_missing_ledger_needs_a_passed_coverage_layer_and_a_floor() {
        let dir = Path::new("/demo");
        let none = judged(None, ran_cov());
        assert!(!none.coverage, "no floor");
        let mut none_j = Judged::default();
        record_missing(&mut none_j, dir, &cfg(None, None), none);
        assert_eq!(none_j.coverage_problems, 0, "no floor");
        assert!(none_j.problems.is_empty(), "{:?}", none_j.problems);

        let idle = lint_ratchet::LayerRan {
            coverage: false,
            crap: false,
            static_lint: false,
        };
        let no_run = judged(Some(80.0), idle);
        assert!(!no_run.coverage, "coverage did not run");
        let mut no_run_j = Judged::default();
        record_missing(&mut no_run_j, dir, &cfg(Some(80.0), None), no_run);
        assert_eq!(no_run_j.coverage_problems, 0, "coverage did not run");

        let both = judged(Some(80.0), ran_cov());
        let mut both_j = Judged::default();
        record_missing(&mut both_j, dir, &cfg(Some(80.0), None), both);
        assert_eq!(both_j.coverage_problems, 1, "floor and layer");
        assert_eq!(both_j.crap_problems, 0, "crap off");
        assert!(
            both_j
                .problems
                .first()
                .is_some_and(|p| p.starts_with("coverage: missing baseline")),
            "{:?}",
            both_j.problems
        );
    }

    #[test]
    fn an_invalid_ledger_is_charged_only_to_judged_layers() {
        let mut none = Judged::default();
        record_on_judged(
            &mut none,
            lint_ratchet::JudgedLayers {
                coverage: false,
                crap: false,
                static_lint: false,
            },
            "broken",
        );
        assert_eq!(none.coverage_problems, 0, "coverage off");
        assert_eq!(none.crap_problems, 0, "crap off");
        assert!(none.problems.is_empty(), "{:?}", none.problems);

        let mut crap_only = Judged::default();
        record_on_judged(
            &mut crap_only,
            lint_ratchet::JudgedLayers {
                coverage: false,
                crap: true,
                static_lint: false,
            },
            "broken",
        );
        assert_eq!(crap_only.coverage_problems, 0, "coverage stays pass");
        assert_eq!(crap_only.crap_problems, 1, "crap fail");
        assert_eq!(
            crap_only.problems,
            vec!["crap: broken".to_string()],
            "crap only"
        );
    }

    #[test]
    fn a_static_lint_ledger_fault_counts_only_for_static_lint() {
        let mut lint_only = Judged::default();
        record_on_judged(
            &mut lint_only,
            lint_ratchet::JudgedLayers {
                coverage: false,
                crap: false,
                static_lint: true,
            },
            "broken",
        );
        assert_eq!(lint_only.static_lint_problems, 1, "static_lint fail");
        assert_eq!(
            lint_only.problems,
            vec!["static-lint: broken".to_string()],
            "static_lint only"
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one fixture proves lint and suppression ledger sections fail independently"
    )]
    fn judge_static_lint_ratchet_uses_either_ledger_section() {
        use crate::baseline::BaselineV2;
        use crate::facts::{Outcome, Run};
        use std::collections::BTreeMap;
        use std::fs;

        let dir = crate::scratch::Scratch::temp("floors-lint-ratchet").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        write_strict_table(&dir);
        fs::write(
            dir.join("rust-tops.yaml"),
            include_str!("../templates/rust-tops.example.yaml"),
        )
        .expect("yaml");
        let v2 = BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::new(),
            coverage: None,
            lints: Some(BTreeMap::from([(
                "src/lib.rs::clippy::todo".to_string(),
                serde_json::json!(1),
            )])),
            suppressions: None,
            exemptions: None,
            regressions: None,
        };
        let baseline_path = baseline::path(&dir, &cfg(None, None));
        fs::write(
            &baseline_path,
            crate::baseline::canonical_bytes(&v2).expect("json"),
        )
        .expect("baseline");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        fs::write(
            report.join(lint_ratchet::CLIPPY_STREAM),
            format!(
                r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::todo"}},"message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}
{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::todo"}},"message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}
"#,
                dir.display(),
                dir.display()
            ),
        )
        .expect("stream");
        git_init(&dir);
        let runs = [Run {
            layer: "static-lint".into(),
            cmd: "clippy".into(),
            step: "clippy".into(),
            outcome: Outcome::Passed,
            note: None,
        }];
        let judged = judge(&dir, &cfg(None, None), &runs, &report, &Base::unused());
        assert_eq!(judged.static_lint_problems, 1, "{:?}", judged.problems);
        assert!(
            judged.problems.iter().any(|p| p.contains("clippy::todo")),
            "{:?}",
            judged.problems
        );

        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(
            dir.join("src/lib.rs"),
            "#![allow(clippy::todo)]\n#![allow(clippy::todo)]\npub fn ok() {}\n",
        )
        .expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        write_strict_table(&dir);
        fs::write(
            dir.join("rust-tops.yaml"),
            include_str!("../templates/rust-tops.example.yaml"),
        )
        .expect("yaml");
        let v2_supp = BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::new(),
            coverage: None,
            lints: None,
            suppressions: Some(BTreeMap::from([(
                "src/lib.rs::allow(clippy::todo)".to_string(),
                serde_json::json!(1),
            )])),
            exemptions: None,
            regressions: None,
        };
        fs::write(
            baseline::path(&dir, &cfg(None, None)),
            crate::baseline::canonical_bytes(&v2_supp).expect("json"),
        )
        .expect("baseline");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        fs::write(report.join(lint_ratchet::CLIPPY_STREAM), "\n").expect("stream");
        git_init(&dir);
        let judged2 = judge(&dir, &cfg(None, None), &runs, &report, &Base::unused());
        fs::remove_dir_all(&dir).ok();
        assert_eq!(judged2.static_lint_problems, 1, "{:?}", judged2.problems);

        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        write_strict_table(&dir);
        fs::write(
            dir.join("rust-tops.yaml"),
            include_str!("../templates/rust-tops.example.yaml"),
        )
        .expect("yaml");
        let v2_two = BaselineV2 {
            version: 2,
            crate_name: "demo".into(),
            functions: BTreeMap::new(),
            coverage: None,
            lints: Some(BTreeMap::from([
                ("src/lib.rs::clippy::todo".to_string(), serde_json::json!(1)),
                (
                    "src/lib.rs::clippy::unwrap_used".to_string(),
                    serde_json::json!(1),
                ),
            ])),
            suppressions: None,
            exemptions: None,
            regressions: None,
        };
        fs::write(
            baseline::path(&dir, &cfg(None, None)),
            crate::baseline::canonical_bytes(&v2_two).expect("json"),
        )
        .expect("baseline");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        fs::write(
            report.join(lint_ratchet::CLIPPY_STREAM),
            format!(
                r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::todo"}},"message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}
{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::todo"}},"message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}
{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::unwrap_used"}},"message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}
{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::unwrap_used"}},"message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}
"#,
                dir.display(),
                dir.display(),
                dir.display(),
                dir.display()
            ),
        )
        .expect("stream");
        git_init(&dir);
        let judged3 = judge(&dir, &cfg(None, None), &runs, &report, &Base::unused());
        fs::remove_dir_all(&dir).ok();
        assert_eq!(judged3.static_lint_problems, 2, "{:?}", judged3.problems);
    }
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one fixture checks absent ledger sections and lint floor failure together"
    )]
    fn absent_sections_are_reported_and_a_floor_failure_fails_the_row() {
        use crate::facts::{Outcome, Run};
        use std::fs;
        use std::process::Command;
        let dir = crate::scratch::Scratch::temp("floors-floor").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        fs::write(
            dir.join("rust-tops.yaml"),
            include_str!("../templates/rust-tops.example.yaml"),
        )
        .expect("yaml");
        fs::write(
            baseline::path(&dir, &cfg(None, None)),
            "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {}\n}\n",
        )
        .expect("baseline");
        Command::new("git")
            .args(["init", "-q"])
            .arg(&*dir)
            .status()
            .expect("git init");
        Command::new("git")
            .args(["-C"])
            .arg(&*dir)
            .args(["add", "."])
            .status()
            .expect("git add");
        let report = dir.join("target/rust-tops");
        fs::create_dir_all(&report).expect("report");
        fs::write(report.join(lint_ratchet::CLIPPY_STREAM), "\n").expect("stream");
        let runs = [Run {
            layer: "static-lint".into(),
            cmd: "clippy".into(),
            step: "clippy".into(),
            outcome: Outcome::Passed,
            note: None,
        }];
        let judged = judge(&dir, &cfg(None, None), &runs, &report, &Base::unused());
        fs::remove_dir_all(&dir).ok();
        assert!(
            judged.static_lint.is_some(),
            "an absent section is reported in judged"
        );
        assert!(
            judged
                .ledger_warnings
                .iter()
                .any(|w| w.contains("no lints section")),
            "{:?}",
            judged.ledger_warnings
        );
        assert!(
            judged
                .ledger_warnings
                .iter()
                .any(|w| w.contains("no suppressions section")),
            "{:?}",
            judged.ledger_warnings
        );
        assert!(
            judged.problems.iter().any(|p| p.contains("gates.lint")),
            "{:?}",
            judged.problems
        );
        assert!(
            judged.static_lint_problems > 0,
            "the lint floor must fail the static-lint row: {:?}",
            judged.problems
        );
    }
    fn write_strict_table(dir: &std::path::Path) {
        use crate::strict_lints::{table_rows, ClassLints, LintTool};
        use std::fs;
        let rows = table_rows(crate::profiles::TOPS_STRICT, ClassLints::Library);
        let mut text = fs::read_to_string(dir.join("Cargo.toml")).expect("toml");
        for tool in [LintTool::Clippy, LintTool::Rust] {
            text.push_str(&format!("\n[lints.{}]\n", tool.name()));
            for row in rows.iter().filter(|row| row.tool == tool) {
                text.push_str(&format!("{} = \"{}\"\n", row.key, row.level));
            }
        }
        fs::write(dir.join("Cargo.toml"), text).expect("toml");
    }

    fn git_init(dir: &std::path::Path) {
        use std::process::Command;
        Command::new("git")
            .args(["init", "-q"])
            .arg(dir)
            .status()
            .expect("git init");
        Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(["add", "."])
            .status()
            .expect("git add");
    }
}
