//! The end of a gate: the summary on stdout, `report.json`, the exit code.
//!
//! `report.json` is written on every run that knows its target: a pass, a
//! failure, a dry run, a missing tool, and a config error. It validates
//! against `schema/gate-report.schema.json`.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde_json::{json, Map, Value};

use super::execute::Executed;
use super::judge::{self, Judgement};
use super::plan::{GatePlan, What};
use super::{Fault, Mode, Options};
use crate::config::{Enforce, Layer, TopsConfig};
use crate::exemptions;
use crate::floors::{CoverageNumbers, CrapNumbers};
use crate::steps::{self, Base};
use crate::{laws, PROTOCOL_VERSION};

/// The file name under the gate's report directory.
pub(crate) const REPORT: &str = "report.json";

/// What decided the exit code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Pass,
    Failed,
    Config,
    Env,
    CiPolicy,
}

impl Kind {
    fn code(self) -> u8 {
        match self {
            Self::Pass => 0,
            Self::Failed => 1,
            Self::Config => 2,
            Self::Env => 3,
            Self::CiPolicy => 4,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Failed => "fail",
            Self::Config => "config-invalid",
            Self::Env => "environment",
            Self::CiPolicy => "ci-policy-refusal",
        }
    }
}

/// The mutation layer's wall time against `gates.mutation.pr_budget_seconds`
/// (PROTOCOL.md §8.7). Advisory only: an overrun never changes the exit code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MutationBudget {
    pub(crate) budget_seconds: u64,
    pub(crate) elapsed_seconds: f64,
    pub(crate) within_budget: bool,
}

impl MutationBudget {
    fn new(budget_seconds: u64, elapsed_seconds: f64) -> Self {
        Self {
            budget_seconds,
            elapsed_seconds,
            within_budget: elapsed_seconds <= budget_seconds as f64,
        }
    }

    fn to_json(self) -> Value {
        json!({
            "budget_seconds": self.budget_seconds,
            "elapsed_seconds": self.elapsed_seconds,
            "within_budget": self.within_budget,
        })
    }

    fn line(self) -> String {
        let note = if self.within_budget {
            "within budget"
        } else {
            "over budget — advisory; missed mutants still fail"
        };
        format!(
            "mutation budget: {:.1}s / {}s ({note})",
            self.elapsed_seconds, self.budget_seconds
        )
    }
}

/// The budget report for a live run whose `mutation` layer ran, else `None`.
fn mutation_budget(
    cfg: &TopsConfig,
    opts: Options<'_>,
    done: &Executed<'_>,
) -> Option<MutationBudget> {
    if opts.mode != Mode::Run || !done.timing.iter().any(|timing| timing.layer == "mutation") {
        return None;
    }
    Some(MutationBudget::new(
        cfg.gates.mutation.pr_budget_seconds(),
        done.seconds("mutation"),
    ))
}

/// Remove a report an earlier gate left, so a gate that dies early never
/// leaves a green one behind.
pub(crate) fn clear(report_dir: &Path) {
    fs::remove_file(report_dir.join(REPORT)).ok();
}

/// Name the layers the run leaves out.
pub(crate) fn announce_skipped(plan: &GatePlan<'_>) {
    if !plan.above.is_empty() {
        println!(
            "above --max-tier {}, not judged: {}",
            plan.max_tier,
            plan.above.join(", ")
        );
    }
    if !plan.disabled.is_empty() {
        println!("not run (enabled: false): {}", plan.disabled.join(", "));
    }
    if !plan.only.is_empty() {
        println!("only (--only): {}", plan.only.join(", "));
    }
}

fn advisory_state(cfg: &TopsConfig) -> crate::tops_core::AdvisoryState {
    let today = exemptions::today();
    let live = cfg
        .advisory
        .as_ref()
        .is_some_and(|a| crate::tops_core::live_expiry(&a.expires, &today));
    if live {
        crate::tops_core::AdvisoryState::Live
    } else {
        crate::tops_core::AdvisoryState::Expired
    }
}

fn core_exit_kind(cfg: &TopsConfig, done: &Executed<'_>, judged: &Judgement) -> Kind {
    let names: Vec<&str> = done
        .runs
        .iter()
        .map(|run| crate::tops_core::run_outcome_name(run.outcome))
        .collect();
    let (floor, gate) = if judged.failed.is_empty() {
        (
            crate::tops_core::FloorState::Met,
            crate::tops_core::GateState::Pass,
        )
    } else {
        (
            crate::tops_core::FloorState::Missed,
            crate::tops_core::GateState::Fail,
        )
    };
    let mut codes = vec![crate::tops_core::resolve_phase4(
        gate,
        cfg.enforce.unwrap_or(Enforce::Hard),
        advisory_state(cfg),
    )];
    if crate::tops_core::layer_verdict(&names, floor) == "tool-mismatch" {
        codes.push(2);
    }
    if !judged.failed.is_empty() {
        codes.push(1);
    }
    if judged.environment {
        codes.push(3);
    }
    kind_from_code(crate::tops_core::join_exit(&codes))
}

fn kind_from_code(code: u8) -> Kind {
    match code {
        2 => Kind::Config,
        3 => Kind::Env,
        1 => Kind::Failed,
        _ => Kind::Pass,
    }
}

fn finish_kind(
    cfg: &TopsConfig,
    opts: Options<'_>,
    done: &Executed<'_>,
    judged: &Judgement,
) -> Kind {
    if opts.core_exit_codes {
        core_exit_kind(cfg, done, judged)
    } else {
        outcome_kind(judged)
    }
}

fn outcome_kind(judged: &Judgement) -> Kind {
    if judged.failed.is_empty() {
        Kind::Pass
    } else if judged.environment {
        Kind::Env
    } else {
        Kind::Failed
    }
}

fn mask_advisory(cfg: &TopsConfig, opts: Options<'_>, kind: Kind) -> bool {
    !matches!(kind, Kind::Env | Kind::Config | Kind::CiPolicy)
        && opts.mode == Mode::Run
        && cfg.live_advisory(&exemptions::today())
}

fn advisory_banner(
    cfg: &TopsConfig,
    opts: Options<'_>,
    kind: Kind,
    unwritten: Option<&Path>,
) -> Option<String> {
    if unwritten.is_some() || !mask_advisory(cfg, opts, kind) {
        return None;
    }
    cfg.advisory
        .as_ref()
        .map(|adv| format!("NOT ENFORCED (advisory, expires {})", adv.expires))
}

/// Print the summary, write the report and return the exit code.
#[expect(
    clippy::too_many_arguments,
    reason = "finish writes the report and prints the summary with the measured wall time"
)]
pub(crate) fn finish(
    dir: &Path,
    cfg: &TopsConfig,
    opts: Options<'_>,
    plan: &GatePlan<'_>,
    done: &Executed<'_>,
    judged: &Judgement,
    wall_seconds: f64,
) -> ExitCode {
    let kind = finish_kind(cfg, opts, done, judged);
    let masked = mask_advisory(cfg, opts, kind);
    let budget = mutation_budget(cfg, opts, done);
    // The report is written before the summary, so the summary's last line
    // is true: a report that could not be written ends it with `fail:`.
    let (code, unwritten) = write_report(&Parts {
        dir,
        cfg: Some(cfg),
        opts,
        kind,
        enforced: !masked,
        error: None,
        plan: Some(plan),
        done: Some(done),
        judged: Some(judged),
        budget,
        wall_seconds: Some(wall_seconds),
        report_dir: plan.report.clone(),
    });
    print_summary(
        opts,
        done,
        judged,
        budget,
        unwritten.as_deref(),
        wall_seconds,
    );
    if let Some(line) = advisory_banner(cfg, opts, kind, unwritten.as_deref()) {
        println!("{line}");
    }
    code
}

/// `unwritten` is the path of a report that could not be written.
fn print_summary(
    opts: Options<'_>,
    done: &Executed<'_>,
    judged: &Judgement,
    budget: Option<MutationBudget>,
    unwritten: Option<&Path>,
    wall_seconds: f64,
) {
    println!();
    println!("{}", judged.evaluated);
    println!("{}", judged.count);
    if let Some(budget) = budget {
        println!("{}", budget.line());
    }
    println!("wall: {wall_seconds:.1}s");
    for (layer, why) in &done.exempt {
        println!("exempt: [{layer}] {why}");
    }
    if opts.mode == Mode::DryRun {
        print_dry_run(done, judged);
    } else if judged.failed.is_empty() {
        print_pass(judged, unwritten);
    } else {
        println!(
            "fail: {} problem(s), {} command(s) run",
            judged.failed.len(),
            judged.commands
        );
        print_problems(judged);
    }
}

fn print_problems(judged: &Judgement) {
    for problem in &judged.failed {
        println!("  - {problem}");
    }
}

fn print_dry_run(done: &Executed<'_>, judged: &Judgement) {
    if done.not_run.is_empty() {
        println!(
            "dry-run: {} command(s) listed, 0 run; a dry run is not a pass",
            done.listed
        );
    } else {
        println!(
            "dry-run: {} command(s) listed, 0 run; {} layer(s) NotRun, so the gate would fail",
            done.listed,
            done.not_run.len()
        );
    }
    print_problems(judged);
}

/// Formats the `ok:` summary line so that what passed, what was vacuous and
/// what was exempt add up to the commands that ran.
pub(crate) fn ok_line(judged: &Judgement) -> String {
    let passed = judged
        .commands
        .saturating_sub(judged.vacuous)
        .saturating_sub(judged.exempt_commands);
    let mut line = format!("ok: {passed} command(s) passed");
    for (count, what) in [
        (judged.vacuous, "vacuous"),
        (judged.exempt_commands, "exempt"),
    ] {
        if count > 0 {
            line.push_str(&format!(", {count} {what} (counted for no law)"));
        }
    }
    line
}

/// No problem: `ok`, unless the report that says so could not be written.
fn print_pass(judged: &Judgement, unwritten: Option<&Path>) {
    if let Some(path) = unwritten {
        println!(
            "fail: {} could not be written; the gate has no verdict on record",
            path.display()
        );
    } else {
        println!("{}", ok_line(judged));
    }
}

/// A gate that stopped before it reached a verdict.
pub(crate) fn fault(
    dir: &Path,
    cfg: Option<&TopsConfig>,
    opts: Options<'_>,
    plan: Option<&GatePlan<'_>>,
    fault: &Fault,
    wall_seconds: Option<f64>,
) -> ExitCode {
    eprintln!("error: {:#}", fault.error);
    emit(&Parts {
        dir,
        cfg,
        opts,
        kind: if fault.config {
            Kind::Config
        } else {
            Kind::Env
        },
        enforced: true,
        error: Some(format!("{:#}", fault.error)),
        plan,
        done: None,
        judged: None,
        budget: None,
        wall_seconds,
        report_dir: report_dir(dir, plan),
    })
}

/// Phase 2 CI policy refusal (exit 4) when `--core-exit-codes` is enabled.
pub(crate) fn ci_policy_refusal(
    dir: &Path,
    cfg: &TopsConfig,
    opts: Options<'_>,
    plan: &GatePlan<'_>,
    wall_seconds: f64,
) -> ExitCode {
    let msg = "CI policy refused --dry-run or incomplete required scope (--core-exit-codes)";
    eprintln!("error: {msg}");
    emit(&Parts {
        dir,
        cfg: Some(cfg),
        opts,
        kind: Kind::CiPolicy,
        enforced: true,
        error: Some(msg.to_string()),
        plan: Some(plan),
        done: None,
        judged: None,
        budget: None,
        wall_seconds: Some(wall_seconds),
        report_dir: plan.report.clone(),
    })
}

/// A config that did not load or failed `check`. With no directory there is
/// no target to report into.
pub(crate) fn config_invalid(dir: &Path, error: &anyhow::Error, opts: Options<'_>) -> ExitCode {
    if !dir.is_dir() {
        return ExitCode::from(Kind::Config.code());
    }
    emit(&Parts {
        dir,
        cfg: None,
        opts,
        kind: Kind::Config,
        enforced: true,
        error: Some(format!("{error:#}")),
        plan: None,
        done: None,
        judged: None,
        budget: None,
        wall_seconds: None,
        report_dir: report_dir(dir, None),
    })
}

fn report_dir(dir: &Path, plan: Option<&GatePlan<'_>>) -> PathBuf {
    plan.map_or_else(
        || std::path::absolute(laws::artifact_dir(dir)).unwrap_or_else(|_| laws::artifact_dir(dir)),
        |plan| plan.report.clone(),
    )
}

/// Everything the report is built from.
struct Parts<'a> {
    dir: &'a Path,
    cfg: Option<&'a TopsConfig>,
    opts: Options<'a>,
    kind: Kind,
    enforced: bool,
    error: Option<String>,
    plan: Option<&'a GatePlan<'a>>,
    done: Option<&'a Executed<'a>>,
    judged: Option<&'a Judgement>,
    budget: Option<MutationBudget>,
    wall_seconds: Option<f64>,
    report_dir: PathBuf,
}

/// Write the report and return the exit code.
fn emit(parts: &Parts<'_>) -> ExitCode {
    write_report(parts).0
}

/// Write the report. A report that cannot be written is an environment
/// fault, unless the config fault is already the exit code; its path is
/// returned so the summary can say so.
fn write_report(parts: &Parts<'_>) -> (ExitCode, Option<PathBuf>) {
    let mut kind = parts.kind;
    let exit_code = if parts.enforced { kind.code() } else { 0 };
    let path = parts.report_dir.join(REPORT);
    let wrote = fs::create_dir_all(&parts.report_dir).and_then(|()| {
        let text = serde_json::to_string_pretty(&document(parts, kind, exit_code))
            .map_err(std::io::Error::other)?;
        fs::write(&path, format!("{text}\n"))
    });
    let mut unwritten = None;
    let mut final_code = exit_code;
    if let Err(err) = wrote {
        eprintln!("error: write {}: {err}", path.display());
        if matches!(kind, Kind::Pass | Kind::Failed) {
            kind = Kind::Env;
            final_code = kind.code();
        }
        unwritten = Some(path);
    }
    (ExitCode::from(final_code), unwritten)
}

fn git_sha(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir)
        .output()
        .ok()?;
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !sha.is_empty()).then_some(sha)
}

fn crate_name(parts: &Parts<'_>) -> String {
    parts.cfg.map_or_else(
        || {
            parts
                .dir
                .canonicalize()
                .ok()
                .and_then(|abs| abs.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "unknown".to_string())
        },
        |cfg| cfg.crate_.name.clone(),
    )
}

fn insert_header(doc: &mut Map<String, Value>, parts: &Parts<'_>, kind: Kind, exit_code: u8) {
    doc.insert("protocol_version".into(), json!(PROTOCOL_VERSION));
    doc.insert("crate".into(), json!(crate_name(parts)));
    if let Some(cfg) = parts.cfg {
        doc.insert("class".into(), json!(cfg.crate_.class));
    }
    if let Some(sha) = git_sha(parts.dir) {
        doc.insert("git_sha".into(), json!(sha));
    }
    doc.insert("max_tier".into(), json!(parts.opts.max_tier));
    doc.insert("dry_run".into(), json!(parts.opts.mode == Mode::DryRun));
    doc.insert("kind".into(), json!(kind.name()));
    doc.insert("exit_code".into(), json!(exit_code));
    doc.insert("ok".into(), json!(kind == Kind::Pass));
}

fn document(parts: &Parts<'_>, kind: Kind, exit_code: u8) -> Value {
    let (layers, disabled) = layer_rows(parts);
    let (laws, checked, total) = law_rows(parts);
    let problems: Vec<String> = parts.judged.map_or_else(
        || parts.error.iter().cloned().collect(),
        |judged| judged.failed.clone(),
    );
    let mut doc = Map::new();
    insert_header(&mut doc, parts, kind, exit_code);
    insert_mode_and_warnings(&mut doc, parts);
    if let Some(error) = &parts.error {
        doc.insert("error".into(), json!(error));
    }
    doc.insert("problems".into(), json!(problems));
    let count = parts.judged.map(|j| j.count.as_str());
    doc.insert("count".into(), json!(count));
    doc.insert("layers".into(), json!(layers));
    doc.insert("disabled".into(), json!(disabled));
    doc.insert("laws_checked".into(), json!(checked));
    if let Some(total) = total {
        doc.insert("laws_total".into(), json!(total));
    }
    doc.insert("laws".into(), json!(laws));
    insert_tops_core(
        &mut doc,
        parts,
        kind,
        exit_code,
        &layers,
        disabled.len(),
        &laws,
        &problems,
    );
    insert_only(&mut doc, parts);
    insert_budget(&mut doc, parts.budget);
    insert_wall(&mut doc, parts.wall_seconds);
    Value::Object(doc)
}

#[derive(Default)]
struct LayerCounts {
    ran: usize,
    passed: usize,
    failed: usize,
    exempt: usize,
    not_run: usize,
    not_reached: usize,
    vacuous: usize,
    tool_missing: usize,
    tool_mismatch: usize,
    not_evaluated: usize,
}

impl LayerCounts {
    fn record(&mut self, verdict: &str) {
        if self.record_ran(verdict) {
            self.ran += 1;
        } else {
            self.record_unrun(verdict);
        }
    }

    fn record_ran(&mut self, verdict: &str) -> bool {
        match verdict {
            "pass" => self.passed += 1,
            "fail" => self.failed += 1,
            "exempt" => self.exempt += 1,
            "vacuous" => self.vacuous += 1,
            _ => return false,
        }
        true
    }

    fn record_unrun(&mut self, verdict: &str) {
        match verdict {
            "not-run" => self.not_run += 1,
            "not-reached" => self.not_reached += 1,
            "tool-missing" => self.tool_missing += 1,
            "tool-mismatch" => self.tool_mismatch += 1,
            "not-evaluated" => self.not_evaluated += 1,
            _ => {}
        }
    }
}

fn layer_counts(layers: &[Value], skipped: usize) -> Value {
    let mut c = LayerCounts::default();
    for row in layers {
        c.record(row.get("verdict").and_then(Value::as_str).unwrap_or(""));
    }
    json!({
        "in_range": layers.len(), "ran": c.ran, "passed": c.passed, "failed": c.failed,
        "skipped": skipped, "exempt": c.exempt, "not_run": c.not_run,
        "not_reached": c.not_reached, "vacuous": c.vacuous,
        "tool_missing": c.tool_missing, "tool_mismatch": c.tool_mismatch,
        "not_evaluated": c.not_evaluated,
    })
}

fn law_counts(laws: &[Value]) -> Value {
    let (mut req, mut allow, mut ack, mut refuse, mut ne, mut rne) = (0, 0, 0, 0, 0, 0);
    for row in laws {
        let is_req = row.get("required").and_then(Value::as_bool) == Some(true);
        req += usize::from(is_req);
        match row.get("verdict").and_then(Value::as_str) {
            Some("Allow") => allow += 1,
            Some("Ack") => ack += 1,
            Some("Refuse") => refuse += 1,
            _ => {
                ne += 1;
                rne += usize::from(is_req);
            }
        }
    }
    json!({
        "required": req, "allowed": allow, "acked": ack, "ack_missing": 0,
        "refused": refuse, "not_evaluated": ne,
        "required_not_evaluated": rne, "ratchet_held": 0,
    })
}

fn excluded_required_count(parts: &Parts<'_>) -> usize {
    if parts.opts.only.is_empty() {
        return 0;
    }
    parts.cfg.map_or(0, |cfg| {
        cfg.layers
            .iter()
            .filter(|l| l.enabled && l.tier.is_some_and(|t| t <= parts.opts.max_tier))
            .filter(|l| !parts.opts.only.iter().any(|id| id == &l.id))
            .count()
    })
}

fn unique_count(problems: &[String]) -> usize {
    let mut seen: Vec<&str> = Vec::new();
    for p in problems {
        if !seen.contains(&p.as_str()) {
            seen.push(p.as_str());
        }
    }
    seen.len()
}

fn run_outcome_and_cause(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Pass => ("pass", "pass"),
        Kind::Failed => ("fail", "gate_failure"),
        Kind::Config => ("not-run", "config_error"),
        Kind::Env => ("not-run", "env_error"),
        Kind::CiPolicy => ("not-run", "ci_policy_refusal"),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "forwards precomputed report slices into tops_core_envelope"
)]
fn insert_tops_core(
    doc: &mut Map<String, Value>,
    parts: &Parts<'_>,
    kind: Kind,
    exit_code: u8,
    layers: &[Value],
    disabled: usize,
    laws: &[Value],
    problems: &[String],
) {
    let today_utc = exemptions::today();
    let env = tops_core_envelope(
        parts, kind, exit_code, &today_utc, layers, disabled, laws, problems,
    );
    doc.insert("tops_core".into(), env);
}

#[expect(
    clippy::too_many_arguments,
    reason = "assembles the tops_core envelope from report parts and precomputed slices"
)]
fn tops_core_envelope(
    parts: &Parts<'_>,
    kind: Kind,
    exit_code: u8,
    today_utc: &str,
    layers: &[Value],
    disabled: usize,
    laws: &[Value],
    problems: &[String],
) -> Value {
    let class = parts.cfg.map_or("unknown", |c| c.crate_.class.as_str());
    let enforce = parts.cfg.and_then(|c| c.enforce).unwrap_or(Enforce::Hard);
    let adv_expires = parts
        .cfg
        .and_then(|c| c.advisory.as_ref())
        .map(|a| a.expires.as_str());
    let excluded = excluded_required_count(parts);
    let requested = parts
        .plan
        .map_or_else(|| dedup_only(parts.opts.only), |p| p.only.clone());
    let only_val = if requested.is_empty() {
        Value::Null
    } else {
        json!(requested)
    };
    let (run_outcome, exit_cause) = run_outcome_and_cause(kind);
    json!({
        "core_version": "1.0.0", "protocol_id": "rust-tops",
        "protocol_version": PROTOCOL_VERSION, "tool_version": env!("CARGO_PKG_VERSION"),
        "unit_kind": if class == "workspace-root" { "workspace" } else { "crate" },
        "unit_id": crate_name(parts), "class": class, "today_utc": today_utc,
        "enforce": json!(enforce), "enforced": parts.enforced, "advisory_expires": adv_expires,
        "exit_code_compat": if parts.opts.core_exit_codes { "v1-core" } else { "legacy" },
        "run_outcome": run_outcome, "scope_complete": excluded == 0,
        "excluded_required_count": excluded, "exit_cause": exit_cause,
        "exit_code": exit_code, "max_tier": parts.opts.max_tier, "only": only_val,
        "layers": layer_counts(layers, disabled), "laws": law_counts(laws),
        "problems_count": unique_count(problems), "members_summary": Value::Null,
    })
}

/// The `--only` layers of this run, absent on a full gate. A plan carries
/// them normalized to `rust-tops.yaml` order; a fault before planning keeps
/// the requested ids, deduplicated.
fn insert_only(doc: &mut Map<String, Value>, parts: &Parts<'_>) {
    let requested = match parts.plan {
        Some(plan) => plan.only.clone(),
        None => dedup_only(parts.opts.only),
    };
    if !requested.is_empty() {
        doc.insert("only".into(), json!(requested));
    }
}

fn dedup_only(only: &[String]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for id in only {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

fn insert_budget(doc: &mut Map<String, Value>, budget: Option<MutationBudget>) {
    doc.extend(budget.map(|budget| ("mutation_budget".to_string(), budget.to_json())));
}

fn insert_wall(doc: &mut Map<String, Value>, wall_seconds: Option<f64>) {
    if let Some(seconds) = wall_seconds {
        doc.insert("wall_seconds".into(), json!(seconds));
    }
}

fn insert_mode_and_warnings(doc: &mut Map<String, Value>, parts: &Parts<'_>) {
    if let Some(enforce) = parts.cfg.and_then(|cfg| cfg.enforce) {
        doc.insert("enforce".into(), json!(enforce.as_str()));
        doc.insert("enforced".into(), json!(parts.enforced));
        if enforce == Enforce::Advisory {
            if let Some(adv) = parts.cfg.and_then(|cfg| cfg.advisory.as_ref()) {
                doc.insert("advisory_expires".into(), json!(adv.expires));
            }
        }
    }
    let mut warnings: Vec<String> = parts
        .plan
        .map(|p| p.pin_warnings.clone())
        .unwrap_or_default();
    if let Some(judged) = parts.judged {
        warnings.extend(judged.measured.ledger_warnings.iter().cloned());
    }
    if !warnings.is_empty() {
        doc.insert("warnings".into(), json!(warnings));
    }
}

fn row(
    id: &str,
    tier: u8,
    verdict: &str,
    argv: &[Vec<String>],
    seconds: f64,
    tool_version: Option<&str>,
) -> Map<String, Value> {
    let mut row = Map::new();
    row.insert("id".into(), json!(id));
    row.insert("tier".into(), json!(tier));
    row.insert("verdict".into(), json!(verdict));
    row.insert("argv".into(), json!(argv));
    row.insert("tool_version".into(), json!(tool_version));
    row.insert("seconds".into(), json!(seconds));
    row
}

/// A layer enabled above `--max-tier`: named, not judged.
fn above_range_row(parts: &Parts<'_>, id: &str, tier: u8) -> Map<String, Value> {
    let mut entry = row(id, tier, judge::above_range_verdict(), &[], 0.0, None);
    entry.insert(
        "detail".into(),
        json!(format!("above --max-tier {}", parts.opts.max_tier)),
    );
    entry
}

/// An enabled layer in range that this `--only` run did not select.
fn unselected_row(id: &str, tier: u8) -> Map<String, Value> {
    let mut entry = row(id, tier, judge::unreached_verdict(), &[], 0.0, None);
    entry.insert("detail".into(), json!("not selected by --only"));
    entry
}

/// Whether this `--only` run leaves an enabled layer in range unselected.
fn unselected(parts: &Parts<'_>, id: &str) -> bool {
    parts
        .plan
        .is_some_and(|plan| !plan.only.is_empty() && !plan.only.iter().any(|only| only == id))
}

/// The row of an enabled layer: above range, unselected by `--only`, the
/// laws row, or the layer's run.
fn enabled_row(parts: &Parts<'_>, layer: &Layer, tier: u8) -> Map<String, Value> {
    if tier > parts.opts.max_tier {
        above_range_row(parts, &layer.id, tier)
    } else if unselected(parts, &layer.id) {
        unselected_row(&layer.id, tier)
    } else if layer.id == "complexity" {
        complexity_row(parts, tier)
    } else if layer.id == "laws" {
        laws_row(parts, tier)
    } else {
        unit_row(parts, &layer.id, tier)
    }
}

/// One row per enabled layer, in `rust-tops.yaml` order, and the ids of the
/// layers that are off.
fn layer_rows(parts: &Parts<'_>) -> (Vec<Value>, Vec<String>) {
    let mut rows = Vec::new();
    let mut disabled = Vec::new();
    let Some(cfg) = parts.cfg else {
        return (rows, disabled);
    };
    for layer in &cfg.layers {
        if !layer.enabled {
            disabled.push(layer.id.clone());
            continue;
        }
        let tier = crate::tiers::tier_for(layer);
        let mut entry = enabled_row(parts, layer, tier);
        if let Some(Some(What::Shared(from))) = parts.plan.map(|plan| {
            plan.units
                .iter()
                .find(|unit| unit.layer.id == layer.id)
                .map(|unit| &unit.what)
        }) {
            entry.insert("took_from".into(), json!(from));
        }
        rows.push(Value::Object(entry));
    }
    (rows, disabled)
}

/// The numbers a layer's floors, or its survivors, were judged on.
fn judged_numbers(parts: &Parts<'_>, id: &str) -> Option<Value> {
    let judged = parts.judged?;
    match id {
        "coverage" => judged
            .measured
            .coverage
            .as_ref()
            .map(CoverageNumbers::to_json),
        "crap" => judged.measured.crap.as_ref().map(CrapNumbers::to_json),
        "static-lint" => judged
            .measured
            .static_lint
            .as_ref()
            .map(crate::lint_ratchet::StaticLintNumbers::to_json),
        "mutation" => judged
            .survivors
            .as_ref()
            .map(|found| found.ledger.to_json(found.max)),
        _ => None,
    }
}

fn complexity_row(parts: &Parts<'_>, tier: u8) -> Map<String, Value> {
    let Some(outcome) = parts.judged.and_then(|j| j.complexity.as_ref()) else {
        return row(
            "complexity",
            tier,
            judge::unreached_verdict(),
            &[],
            0.0,
            None,
        );
    };
    let verdict = if outcome.failed { "fail" } else { "pass" };
    let version = format!("cargo-tops {}", env!("CARGO_PKG_VERSION"));
    let mut entry = row(
        "complexity",
        tier,
        verdict,
        &[],
        outcome.seconds,
        Some(&version),
    );
    entry.insert("judged".into(), json!({ "complexity": outcome.json }));
    entry
}

fn unit_row(parts: &Parts<'_>, id: &str, tier: u8) -> Map<String, Value> {
    let (Some(plan), Some(done)) = (parts.plan, parts.done) else {
        return row(id, tier, judge::unreached_verdict(), &[], 0.0, None);
    };
    let numbers = judged_numbers(parts, id);
    let verdict = judge::layer_verdict(done, parts.judged, id);
    let version = done.tool_version(id);
    let mut entry = row(
        id,
        tier,
        verdict,
        &plan.argv_of(id),
        done.seconds(id),
        version.as_deref(),
    );
    if let Some(numbers) = numbers {
        entry.insert("judged".into(), numbers);
    }
    if let Some(detail) = layer_detail(plan, done, id) {
        entry.insert("detail".into(), json!(detail));
    }
    if id == "mutation" {
        name_the_base(plan, done, &mut entry);
    }
    entry
}

/// The mutation row names the base the diff started from and where it came
/// from (`flag`, `key` or `origin/HEAD`), under `judged.base`. When the
/// layer stopped before `cargo mutants`, `detail` says why, in the words the
/// run printed. A dry run has no run, so a base that is missing or not a
/// commit is worded by [`steps::stop_note`] from the plan alone.
fn name_the_base(plan: &GatePlan<'_>, done: &Executed<'_>, entry: &mut Map<String, Value>) {
    let Some(What::Mutation(mutation)) = plan
        .units
        .iter()
        .find(|unit| unit.layer.id == "mutation")
        .map(|unit| &unit.what)
    else {
        return;
    };
    let base = match &mutation.base {
        Base::Found { source, name } => json!({ "ref": name, "source": source.report_name() }),
        Base::Unresolved { source, name } => {
            json!({ "ref": name, "source": source.report_name(), "resolved": false })
        }
        Base::Missing { tried, .. } => json!({ "ref": null, "source": null, "tried": tried }),
    };
    put_judged(entry, "base", base);
    // A run that stopped says why in its own words. A row with no such note
    // (a missing tool, a dry run) names the base's fault and no outcome.
    if let Some(detail) = run_note(done, "mutation").or_else(|| steps::base_finding(&mutation.base))
    {
        entry.insert("detail".into(), json!(detail));
    }
}

/// Why a layer has no plain pass or fail: no command is mapped for it, or
/// its run kept a note (the credit evidence of `property` and `acceptance`).
fn layer_detail(plan: &GatePlan<'_>, done: &Executed<'_>, id: &str) -> Option<String> {
    let unmapped = plan.units.iter().any(|unit| {
        if unit.layer.id != id || unit.refusal.is_some() {
            return false;
        }
        matches!(unit.what, What::NotRun)
    });
    if unmapped {
        return Some("enabled and no command is mapped".to_string());
    }
    done.exemption(id)
        .map(str::to_string)
        .or_else(|| run_note(done, id))
}

/// The note `layer`'s run kept: why it stopped, in the words the report and
/// the failure line both use.
fn run_note(done: &Executed<'_>, layer: &str) -> Option<String> {
    done.runs
        .iter()
        .find(|run| run.layer == layer)
        .and_then(|run| run.note.clone())
}

/// Set `key` in the row's `judged` object, keeping what else is there.
fn put_judged(entry: &mut Map<String, Value>, key: &str, value: Value) {
    let judged = entry
        .entry("judged".to_string())
        .or_insert_with(|| json!({}));
    if let Some(map) = judged.as_object_mut() {
        map.insert(key.to_string(), value);
    }
}

/// The laws layer runs no command, so its `argv` is empty. Its version is the
/// judge's, once it has judged.
fn laws_row(parts: &Parts<'_>, tier: u8) -> Map<String, Value> {
    let verdict = judge::laws_verdict(parts.judged);
    let (seconds, version) = parts
        .judged
        .filter(|judged| judged.judged)
        .map_or((0.0, None), |judged| {
            (judged.laws_seconds, Some(laws::JUDGE))
        });
    row("laws", tier, verdict, &[], seconds, version)
}

fn read_cases(report_dir: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(report_dir.join("cases.json")).ok()?).ok()
}

/// The laws as `cases.json` has them, how many were checked, and the total.
/// Without a `cases.json` from this gate there are none to show.
fn law_rows(parts: &Parts<'_>) -> (Vec<Value>, usize, Option<usize>) {
    let total = parts.judged.map(|judged| judged.law_total);
    let ran = parts.judged.is_some_and(|judged| judged.judged);
    let cases = ran.then(|| read_cases(&parts.report_dir)).flatten();
    let Some(list) = cases
        .as_ref()
        .and_then(|cases| cases.get("laws"))
        .and_then(Value::as_array)
    else {
        return (Vec::new(), 0, total);
    };
    let rows: Vec<Value> = list
        .iter()
        .map(|law| {
            let mut row = json!({
                "law": law.get("law"),
                "status": law.get("status"),
                "verdict": law.get("verdict"),
                "reason_code": law.get("reason_code"),
                "reason": law.get("reason"),
            });
            if let Some(required) = law.get("required") {
                if let Some(object) = row.as_object_mut() {
                    object.insert("required".into(), required.clone());
                }
            }
            row
        })
        .collect();
    let checked = list
        .iter()
        .filter(|law| law.get("status").and_then(Value::as_str) == Some("checked"))
        .count();
    (rows, checked, Some(list.len()))
}

#[cfg(test)]
mod tests {
    use super::super::execute::{Executed, Timing};
    use super::super::judge::Judgement;
    use super::super::tests::Scratch;
    use super::{
        clear, mutation_budget, ok_line, put_judged, Mode, MutationBudget, Options, REPORT,
    };
    use crate::floors;
    use serde_json::{json, Map};
    use std::fs;
    use std::time::SystemTime;

    fn judged_with(commands: usize, vacuous: usize) -> Judgement {
        Judgement {
            failed: Vec::new(),
            evaluated: String::new(),
            count: String::new(),
            commands,
            vacuous,
            exempt_commands: 0,
            measured: floors::Judged::default(),
            laws_seconds: 0.0,
            judged: true,
            laws_failed: false,
            environment: false,
            law_total: 0,
            survivors: None,
            complexity: None,
        }
    }

    #[test]
    fn judged_numbers_includes_static_lint_debt_counts() {
        use super::judged_numbers;
        use crate::lint_ratchet::StaticLintNumbers;

        let mut judged = judged_with(0, 0);
        judged.measured.static_lint = Some(StaticLintNumbers {
            lint_keys: 4,
            suppression_keys: 2,
            lint_problems: 1,
            suppression_problems: 0,
            warnings: vec!["warn".into()],
        });
        let parts = super::Parts {
            dir: std::path::Path::new("."),
            cfg: None,
            opts: super::super::Options {
                max_tier: 1,
                mode: super::super::Mode::Run,
                only: &[],
                core_exit_codes: false,
            },
            kind: super::Kind::Pass,
            enforced: true,
            error: None,
            plan: None,
            done: None,
            judged: Some(&judged),
            budget: None,
            wall_seconds: None,
            report_dir: std::path::PathBuf::from("target/rust-tops"),
        };
        let nums = judged_numbers(&parts, "static-lint").expect("numbers");
        assert_eq!(nums.get("lints"), Some(&serde_json::json!(4)));
        assert_eq!(nums.get("suppressions"), Some(&serde_json::json!(2)));
        assert_eq!(nums.get("lint_problems"), Some(&serde_json::json!(1)));
        assert!(judged_numbers(&parts, "coverage").is_none());
    }

    fn executed_with(layers: &[(&str, f64)]) -> Executed<'static> {
        let timing = layers
            .iter()
            .map(|(layer, seconds)| Timing {
                layer: (*layer).to_string(),
                began: SystemTime::UNIX_EPOCH,
                seconds: *seconds,
                tool_version: None,
            })
            .collect();
        Executed {
            started: SystemTime::UNIX_EPOCH,
            runs: Vec::new(),
            timing,
            shared: Vec::new(),
            not_run: Vec::new(),
            listed: 0,
            found: None,
            exempt: Vec::new(),
        }
    }

    #[test]
    fn mutation_budget_needs_a_live_run_with_a_mutation_timing_row() {
        let yaml = r#"protocol: { id: rust-tops, version: "2.0.0" }
crate: { name: demo, class: library-core }
layers: []
gates: { coverage: {}, crap: {}, mutation: { unexplained_survivors_max: 0, pr_budget_seconds: 900 } }
density: {}"#;
        let cfg: crate::config::TopsConfig = serde_saphyr::from_str(yaml).expect("cfg");
        let live = Options {
            max_tier: 1,
            mode: Mode::Run,
            only: &[],
            core_exit_codes: false,
        };
        let dry = Options {
            max_tier: 1,
            mode: Mode::DryRun,
            only: &[],
            core_exit_codes: false,
        };
        assert!(mutation_budget(&cfg, live, &executed_with(&[])).is_none());
        assert!(mutation_budget(&cfg, live, &executed_with(&[("static-lint", 1.0)])).is_none());
        let only = executed_with(&[("mutation", 12.5)]);
        let budget = mutation_budget(&cfg, live, &only).expect("budget");
        assert_eq!(budget.budget_seconds, 900);
        assert!(budget.within_budget);
        assert!(mutation_budget(&cfg, dry, &only).is_none());
    }

    #[test]
    fn mutation_budget_json_and_lines_cover_within_and_over_budget() {
        let within = MutationBudget::new(600, 42.34);
        assert!(within.within_budget);
        assert_eq!(
            within.line(),
            "mutation budget: 42.3s / 600s (within budget)"
        );
        assert_eq!(
            within.to_json(),
            json!({"budget_seconds": 600, "elapsed_seconds": 42.34, "within_budget": true})
        );
        let over = MutationBudget::new(600, 645.08);
        assert!(!over.within_budget);
        assert_eq!(
            over.line(),
            "mutation budget: 645.1s / 600s (over budget — advisory; missed mutants still fail)"
        );
        assert_eq!(
            over.to_json(),
            json!({"budget_seconds": 600, "elapsed_seconds": 645.08, "within_budget": false})
        );
    }

    #[test]
    fn ok_line_agrees_with_ran_commands_when_laws_ran() {
        assert_eq!(ok_line(&judged_with(9, 0)), "ok: 9 command(s) passed");
        assert_eq!(
            ok_line(&judged_with(9, 1)),
            "ok: 8 command(s) passed, 1 vacuous (counted for no law)"
        );
    }

    #[test]
    fn a_report_an_earlier_gate_left_is_cleared() {
        let scratch = Scratch::new("clear");
        fs::write(scratch.0.join(REPORT), "{}").expect("write");
        clear(&scratch.0);
        assert!(!scratch.0.join(REPORT).exists());
    }

    #[test]
    fn a_judged_key_is_added_beside_the_ones_already_there() {
        let mut row = Map::new();
        put_judged(&mut row, "base", json!({ "ref": "x" }));
        assert_eq!(row.get("judged"), Some(&json!({ "base": { "ref": "x" } })));
        put_judged(&mut row, "caught", json!(3));
        assert_eq!(
            row.get("judged"),
            Some(&json!({ "base": { "ref": "x" }, "caught": 3 }))
        );
    }

    #[test]
    fn unwritable_report_exits_three_even_when_unenforced() {
        let scratch = Scratch::new("unwritable-adv");
        let blocker = scratch.0.join("not-a-dir");
        fs::write(&blocker, "x").expect("write blocker");
        let opts = super::super::Options {
            max_tier: 1,
            mode: super::super::Mode::Run,
            only: &[],
            core_exit_codes: false,
        };
        let parts = super::Parts {
            dir: &scratch.0,
            cfg: None,
            opts,
            kind: super::Kind::Failed,
            enforced: false,
            error: None,
            plan: None,
            done: None,
            judged: None,
            budget: None,
            wall_seconds: None,
            report_dir: blocker,
        };
        let (code, unwritten) = super::write_report(&parts);
        assert!(unwritten.is_some());
        assert_eq!(code, std::process::ExitCode::from(3));
    }

    #[test]
    fn advisory_mask_and_banner_only_trigger_on_written_run_findings() {
        let yaml = r#"protocol: { id: rust-tops, version: "2.0.0" }
enforce: advisory
advisory: { expires: "2999-01-01", reason: "adopting on legacy crate" }
crate: { name: demo, class: library-core }
layers: []
gates: { coverage: {}, crap: {}, mutation: { unexplained_survivors_max: 0 } }
density: {}"#;
        let cfg: crate::config::TopsConfig = serde_saphyr::from_str(yaml).expect("cfg");
        let run = super::super::Options {
            max_tier: 1,
            mode: super::super::Mode::Run,
            only: &[],
            core_exit_codes: false,
        };
        let dry = super::super::Options {
            max_tier: 1,
            mode: super::super::Mode::DryRun,
            only: &[],
            core_exit_codes: false,
        };
        for kind in [super::Kind::Failed, super::Kind::Pass] {
            assert!(!super::mask_advisory(&cfg, dry, kind));
            assert!(super::mask_advisory(&cfg, run, kind));
        }
    }

    fn empty_judgement() -> crate::gate::judge::Judgement {
        crate::gate::judge::Judgement {
            failed: vec![],
            evaluated: String::new(),
            count: String::new(),
            commands: 0,
            vacuous: 0,
            exempt_commands: 0,
            measured: crate::floors::Judged::default(),
            laws_seconds: 0.0,
            judged: false,
            laws_failed: false,
            environment: false,
            law_total: 0,
            survivors: None,
            complexity: None,
        }
    }

    #[test]
    fn core_exit_codes_finish_kind_and_ci_policy_constants() {
        let yaml = r#"protocol: { id: rust-tops, version: "2.0.0" }
enforce: advisory
advisory: { expires: "2020-01-01", reason: "old" }
crate: { name: demo, class: library-core }
layers: []
gates: { coverage: {}, crap: {}, mutation: { unexplained_survivors_max: 0 } }
density: {}"#;
        let cfg: crate::config::TopsConfig = serde_saphyr::from_str(yaml).expect("cfg");
        let core_run = super::super::Options {
            max_tier: 1,
            mode: super::super::Mode::Run,
            only: &[],
            core_exit_codes: true,
        };
        for kind in [super::Kind::Config, super::Kind::CiPolicy, super::Kind::Env] {
            assert!(!super::mask_advisory(&cfg, core_run, kind));
        }
        assert_eq!(super::kind_from_code(3), super::Kind::Env);
        assert_eq!(super::Kind::CiPolicy.code(), 4);
        assert_eq!(super::Kind::CiPolicy.name(), "ci-policy-refusal");
        let mismatch = crate::gate::execute::Executed {
            runs: vec![crate::facts::Run {
                layer: "static-lint".into(),
                cmd: String::new(),
                step: String::new(),
                outcome: crate::facts::Outcome::ToolMismatch,
                note: Some("pin".into()),
            }],
            ..executed_with(&[])
        };
        let empty = empty_judgement();
        assert_eq!(
            super::finish_kind(&cfg, core_run, &mismatch, &empty),
            super::Kind::Config
        );
        assert_eq!(
            super::finish_kind(&cfg, core_run, &executed_with(&[]), &empty),
            super::Kind::Failed
        );
    }
    #[test]
    fn layer_and_law_counts_cover_all_variants() {
        let layers = vec![
            json!({"verdict": "pass"}),
            json!({"verdict": "fail"}),
            json!({"verdict": "exempt"}),
            json!({"verdict": "vacuous"}),
            json!({"verdict": "not-run"}),
            json!({"verdict": "not-reached"}),
            json!({"verdict": "tool-missing"}),
            json!({"verdict": "tool-mismatch"}),
            json!({"verdict": "not-evaluated"}),
            json!({"verdict": "other"}),
        ];
        assert_eq!(
            super::layer_counts(&layers, 2),
            json!({
                "in_range": 10, "ran": 4, "passed": 1, "failed": 1,
                "skipped": 2, "exempt": 1, "not_run": 1, "not_reached": 1,
                "vacuous": 1, "tool_missing": 1, "tool_mismatch": 1, "not_evaluated": 1,
            })
        );
        let laws = vec![
            json!({"verdict": "Allow", "required": true}),
            json!({"verdict": "Ack", "required": false}),
            json!({"verdict": "Refuse", "required": true}),
            json!({"verdict": null, "required": true}),
            json!({"verdict": null, "required": false}),
        ];
        assert_eq!(
            super::law_counts(&laws),
            json!({
                "required": 3, "allowed": 1, "acked": 1, "ack_missing": 0,
                "refused": 1, "not_evaluated": 2, "required_not_evaluated": 1, "ratchet_held": 0,
            })
        );
    }

    #[test]
    fn tops_core_envelope_outcomes_dedup_and_scope() {
        assert_eq!(
            super::run_outcome_and_cause(super::Kind::Pass),
            ("pass", "pass")
        );
        assert_eq!(
            super::run_outcome_and_cause(super::Kind::Failed),
            ("fail", "gate_failure")
        );
        assert_eq!(
            super::run_outcome_and_cause(super::Kind::Config),
            ("not-run", "config_error")
        );
        assert_eq!(
            super::run_outcome_and_cause(super::Kind::Env),
            ("not-run", "env_error")
        );
        assert_eq!(
            super::run_outcome_and_cause(super::Kind::CiPolicy),
            ("not-run", "ci_policy_refusal")
        );
        assert_eq!(
            super::unique_count(&["a".into(), "a".into(), "b".into()]),
            2
        );
    }

    #[test]
    fn tops_core_envelope_workspace_and_partial_only() {
        let yaml = r#"protocol: { id: rust-tops, version: "2.3.0" }
enforce: advisory
advisory: { expires: "2999-01-01", reason: "ok" }
crate: { name: ws, class: workspace-root }
layers:
  - { id: static-lint, enabled: true, tier: 0 }
  - { id: unit, enabled: true, tier: 1 }
  - { id: fuzz, enabled: true, tier: 3 }
  - { id: miri, enabled: false, tier: 0 }
gates: { coverage: {}, crap: {}, mutation: { unexplained_survivors_max: 0 } }
density: {}"#;
        let cfg: crate::config::TopsConfig = serde_saphyr::from_str(yaml).expect("cfg");
        let only = vec!["static-lint".to_string()];
        let parts = parts_with_only(&cfg, &only);
        let env =
            super::tops_core_envelope(&parts, super::Kind::Pass, 0, "2026-12-26", &[], 0, &[], &[]);
        assert_eq!(env.get("unit_kind"), Some(&json!("workspace")));
        assert_eq!(env.get("exit_code_compat"), Some(&json!("v1-core")));
        assert_eq!(env.get("excluded_required_count"), Some(&json!(1)));
        assert_eq!(env.get("scope_complete"), Some(&json!(false)));
        assert_eq!(env.get("only"), Some(&json!(["static-lint"])));
        assert_eq!(env.get("advisory_expires"), Some(&json!("2999-01-01")));
        assert_eq!(env.get("members_summary"), Some(&json!(null)));
    }

    fn parts_with_only<'a>(
        cfg: &'a crate::config::TopsConfig,
        only: &'a [String],
    ) -> super::Parts<'a> {
        super::Parts {
            dir: std::path::Path::new("."),
            cfg: Some(cfg),
            opts: super::super::Options {
                max_tier: 1,
                mode: super::super::Mode::Run,
                only,
                core_exit_codes: true,
            },
            kind: super::Kind::Pass,
            enforced: true,
            error: None,
            plan: None,
            done: None,
            judged: None,
            budget: None,
            wall_seconds: Some(0.1),
            report_dir: std::path::PathBuf::from("."),
        }
    }

    #[test]
    fn excluded_required_count_and_document_include_tops_core() {
        let yaml = r#"protocol: { id: rust-tops, version: "2.3.0" }
enforce: hard
crate: { name: ws, class: workspace-root }
layers:
  - { id: static-lint, enabled: true, tier: 0 }
  - { id: unit, enabled: true, tier: 1 }
  - { id: fuzz, enabled: true, tier: 3 }
  - { id: miri, enabled: false, tier: 0 }
gates: { coverage: {}, crap: {}, mutation: { unexplained_survivors_max: 0 } }
density: {}"#;
        let cfg: crate::config::TopsConfig = serde_saphyr::from_str(yaml).expect("cfg");
        let o1 = vec!["static-lint".to_string()];
        let o2 = vec!["static-lint".to_string(), "unit".to_string()];
        let o3 = vec!["fuzz".to_string()];
        let empty: Vec<String> = Vec::new();
        assert_eq!(
            super::excluded_required_count(&parts_with_only(&cfg, &o1)),
            1
        );
        assert_eq!(
            super::excluded_required_count(&parts_with_only(&cfg, &o2)),
            0
        );
        assert_eq!(
            super::excluded_required_count(&parts_with_only(&cfg, &empty)),
            0
        );
        assert_eq!(
            super::excluded_required_count(&parts_with_only(&cfg, &o3)),
            2
        );
        let doc = super::document(&parts_with_only(&cfg, &empty), super::Kind::Pass, 0);
        assert!(doc
            .get("tops_core")
            .is_some_and(serde_json::Value::is_object));
    }
}
