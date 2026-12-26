//! Turn what ran into verdicts: the floors, the CRAP ratchet, the laws, the
//! command count and the list of problems.
use std::fs;
use std::path::Path;
use std::time::Instant;

use super::execute::Executed;
use super::plan::GatePlan;
use super::{Fault, Mode};
use crate::config::{self, TopsConfig};
use crate::facts::{self, Outcome, Run};
use crate::mutation::Ledger;
use crate::scope::crate_root;
use crate::{config_path, exemptions, floors, laws, mutation, steps};

/// What the judging found.
pub(crate) struct Judgement {
    /// One line per problem. Any problem fails the gate.
    pub(crate) failed: Vec<String>,
    /// The `laws evaluated:` line.
    pub(crate) evaluated: String,
    /// The `count:` line.
    pub(crate) count: String,
    /// Commands that ran: a missing tool ran none, and the laws layer runs none.
    pub(crate) commands: usize,
    pub(crate) vacuous: usize,
    /// Commands that ran for a layer a record then excused.
    pub(crate) exempt_commands: usize,
    /// The numbers the coverage floors and the CRAP ratchet judged.
    pub(crate) measured: floors::Judged,
    pub(crate) laws_seconds: f64,
    /// Whether this gate judged the laws.
    pub(crate) judged: bool,
    pub(crate) laws_failed: bool,
    /// A command's tool was missing: the verdict rests on the environment.
    pub(crate) environment: bool,
    /// The laws in the table, checked or not.
    pub(crate) law_total: usize,
    /// The survivors `cargo mutants` left, sorted by the records that cover
    /// them, when it finished.
    pub(crate) survivors: Option<Survivors>,
    /// Result of the in-process tier-0 `complexity` layer, when enabled.
    pub(crate) complexity: Option<crate::complexity::GateOutcome>,
}

impl Judgement {
    /// Whether a floor, or the survivor maximum, of layer `id` was missed.
    pub(crate) fn missed(&self, id: &str) -> bool {
        match id {
            "coverage" => self.measured.coverage_problems > 0,
            "crap" => self.measured.crap_problems > 0,
            "complexity" => self.complexity.as_ref().is_some_and(|c| c.failed),
            "static-lint" => self.measured.static_lint_problems > 0,
            "mutation" => self
                .survivors
                .as_ref()
                .is_some_and(|found| !found.ledger.passes(found.max)),
            _ => false,
        }
    }
}

/// The mutation ledger and the maximum it was judged against.
pub(crate) struct Survivors {
    pub(crate) ledger: Ledger,
    pub(crate) max: i64,
}

/// What `judge` reads.
struct Inputs<'p, 'a> {
    dir: &'p Path,
    cfg: &'p TopsConfig,
    plan: &'p GatePlan<'a>,
    done: &'p Executed<'a>,
}

/// The in-process layers that ran and need no command.
#[derive(Clone, Copy, Default)]
pub(crate) struct InProcess {
    pub(crate) laws: bool,
    pub(crate) crap: bool,
    pub(crate) complexity: bool,
}

/// What the laws layer did.
struct LawsOutcome {
    evaluated: String,
    judged: bool,
    failed: bool,
    seconds: f64,
    total: usize,
}

/// Judge `done`. A dry run judges nothing: it is never a pass.
pub(crate) fn judge(
    dir: &Path,
    cfg: &TopsConfig,
    plan: &GatePlan<'_>,
    done: &Executed<'_>,
    mode: Mode,
) -> Result<Judgement, Fault> {
    let total = laws::law_total();
    if mode == Mode::DryRun {
        return Ok(dry_judgement(cfg, plan, done, total));
    }
    let inputs = Inputs {
        dir,
        cfg,
        plan,
        done,
    };
    let mut failed = run_problems(done);
    let survivors = judge_survivors(&inputs, &mut failed);
    // The coverage floors and the CRAP ratchet, on the reports just written.
    let measured = floors::judge(dir, cfg, &done.runs, &plan.report, &plan.base);
    failed.extend(measured.problems.iter().cloned());
    for warning in &measured.ledger_warnings {
        println!("warning: {warning}");
    }
    add_expired(cfg, &mut failed);
    if let Some(problem) = cfg.expired_advisory(&exemptions::today()) {
        failed.push(problem);
    }
    let complexity = judge_complexity(&inputs, &mut failed);
    let laws = judge_laws(&inputs, total, &mut failed)?;
    Ok(finish(
        &inputs, failed, measured, laws, survivors, complexity,
    ))
}

/// One problem for every exemption record that has expired, or whose date
/// is not a day, whatever its layer and whether or not the layer ran (§19).
pub(crate) fn expired_problems(cfg: &TopsConfig) -> Vec<String> {
    let today = exemptions::today();
    let records = cfg.exemptions.as_ref();
    let mut layers: Vec<&str> = Vec::new();
    for layer in records
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("layer")?.as_str())
    {
        if !layers.contains(&layer) {
            layers.push(layer);
        }
    }
    layers
        .into_iter()
        .flat_map(|layer| {
            exemptions::for_layer(records, layer)
                .into_iter()
                .filter(|record| !record.live(&today))
                .map(|record| record.expired_problem(layer))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Add each expired record to `failed`. A record a floor already named is
/// not named twice.
fn add_expired(cfg: &TopsConfig, failed: &mut Vec<String>) {
    for problem in expired_problems(cfg) {
        if !failed.contains(&problem) {
            failed.push(problem);
        }
    }
}

/// The crate's directory under the workspace root, which is what the
/// `file` of a mutant is relative to. Empty for a crate at the root.
fn crate_prefix(dir: &Path, name: &str) -> String {
    let Some(root) = laws::workspace_root(dir) else {
        return String::new();
    };
    crate_root(dir, name)
        .strip_prefix(&root)
        .map(|rest| rest.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The survivors of this run's `cargo mutants`, matched to the live
/// `layer: mutation` records, and the problem when more than
/// `unexplained_survivors_max` are left. An outcomes file that could not be
/// read is already the layer's failure.
fn judge_survivors(inputs: &Inputs<'_, '_>, failed: &mut Vec<String>) -> Option<Survivors> {
    let Some(Ok(found)) = &inputs.done.found else {
        return None;
    };
    let cfg = inputs.cfg;
    let today = exemptions::today();
    let mut live = exemptions::for_layer(cfg.exemptions.as_ref(), "mutation");
    live.retain(|record| record.live(&today));
    let prefix = crate_prefix(inputs.dir, &cfg.crate_.name);
    let max = cfg.gates.mutation.unexplained_survivors_max;
    let ledger = mutation::explain(found, &live, &prefix);
    failed.extend(ledger.problem(max));
    Some(Survivors { ledger, max })
}

/// Nothing ran, so the count is short for every layer: a dry run lists the
/// commands and is never a pass.
fn dry_judgement(
    cfg: &TopsConfig,
    plan: &GatePlan<'_>,
    done: &Executed<'_>,
    total: usize,
) -> Judgement {
    let (count, _) = command_count(
        0,
        &plan.enabled,
        &[],
        InProcess::default(),
        plan.max_tier,
        &done.shared,
    );
    let mut failed = done.not_run.clone();
    failed.push(count.clone());
    add_expired(cfg, &mut failed);
    if let Some(problem) = cfg.expired_advisory(&exemptions::today()) {
        failed.push(problem);
    }
    Judgement {
        failed,
        evaluated: format!("laws evaluated: 0/{total} (dry run: no law was judged)"),
        count,
        commands: 0,
        vacuous: 0,
        exempt_commands: 0,
        measured: floors::Judged::default(),
        laws_seconds: 0.0,
        judged: false,
        laws_failed: false,
        environment: false,
        law_total: total,
        survivors: None,
        complexity: None,
    }
}

/// A layer that never ran, and every run that did not pass.
fn run_problems(done: &Executed<'_>) -> Vec<String> {
    let mut failed: Vec<String> = done.not_run.clone();
    failed.extend(done.runs.iter().filter_map(|run| {
        match done.shared.iter().find(|(layer, _)| *layer == run.layer) {
            Some((_, from)) if run.note.is_none() => run.outcome.fails_the_gate().then(|| {
                format!(
                    "{}: no command of its own; the {from} run it took is {}",
                    run.layer, run.outcome
                )
            }),
            _ => run_failure(run),
        }
    }));
    failed
}

/// The vacuous and exempt command counts a finished gate reports.
fn run_counts(done: &Executed<'_>) -> (usize, usize) {
    let vacuous = done
        .runs
        .iter()
        .filter(|run| run.outcome == Outcome::Vacuous && !done.is_exempt(&run.layer))
        .count();
    let exempt = done
        .runs
        .iter()
        .filter(|run| done.is_exempt(&run.layer))
        .filter(|run| !done.shared.iter().any(|(layer, _)| *layer == run.layer))
        .count();
    (vacuous, exempt)
}

/// The count line, the short-count problem and the totals.
fn finish(
    inputs: &Inputs<'_, '_>,
    mut failed: Vec<String>,
    measured: floors::Judged,
    laws: LawsOutcome,
    survivors: Option<Survivors>,
    complexity: Option<crate::complexity::GateOutcome>,
) -> Judgement {
    let (plan, done) = (inputs.plan, inputs.done);
    let commands = ran_commands(&done.runs, &done.shared);
    let (vacuous, exempt_commands) = run_counts(done);
    let in_process = InProcess {
        laws: laws.judged,
        crap: done.runs.iter().any(|run| run.layer == "crap"),
        complexity: complexity.is_some(),
    };
    let (count, short) = command_count(
        commands,
        &plan.enabled,
        &done.runs,
        in_process,
        plan.max_tier,
        &done.shared,
    );
    if short {
        failed.push(count.clone());
    }
    Judgement {
        failed,
        evaluated: laws.evaluated,
        count,
        commands,
        vacuous,
        exempt_commands,
        measured,
        laws_seconds: laws.seconds,
        judged: laws.judged,
        laws_failed: laws.failed,
        environment: done.runs.iter().any(|run| run.outcome.lacks_tool()),
        law_total: laws.total,
        survivors,
        complexity,
    }
}

/// The verdict of a layer's runs: a failure outranks a missing tool, which
/// outranks a tool at another version than its pin, which outranks a vacuous
/// run.
fn runs_verdict(runs: &[&Run]) -> &'static str {
    let any = |outcome: Outcome| runs.iter().any(|run| run.outcome == outcome);
    if any(Outcome::Failed) {
        "fail"
    } else if any(Outcome::ToolMissing) {
        "tool-missing"
    } else if any(Outcome::ToolMismatch) {
        "tool-mismatch"
    } else if any(Outcome::Vacuous) {
        "vacuous"
    } else {
        "pass"
    }
}

/// The verdict of a layer enabled above `--max-tier`: it is not judged.
pub(crate) fn above_range_verdict() -> &'static str {
    "not-evaluated"
}

/// The verdict of a row the run never reached (a fault before it ran).
pub(crate) fn unreached_verdict() -> &'static str {
    "not-run"
}

/// The verdict of the laws layer: `not-run` unless this gate judged it.
pub(crate) fn laws_verdict(judged: Option<&Judgement>) -> &'static str {
    match judged.filter(|judged| judged.judged) {
        None => "not-run",
        Some(judged) if judged.laws_failed => "fail",
        Some(_) => "pass",
    }
}

enum Floor {
    Met,
    Missed,
}

/// The row verdict of layer `id`: `not-run` when nothing ran for it,
/// otherwise its worst run. A run that passed still fails the row when its
/// floors, or its survivors, did not.
pub(crate) fn layer_verdict(
    done: &Executed<'_>,
    judged: Option<&Judgement>,
    id: &str,
) -> &'static str {
    let runs: Vec<&Run> = done.runs.iter().filter(|run| run.layer == id).collect();
    let floor = if judged.is_some_and(|judged| judged.missed(id)) {
        Floor::Missed
    } else {
        Floor::Met
    };
    if done.is_exempt(id) {
        return "exempt";
    }
    row_verdict(&runs, floor)
}

/// The row verdict of one layer's runs, given whether its floors or
/// survivors were missed.
fn row_verdict(runs: &[&Run], floor: Floor) -> &'static str {
    if runs.is_empty() {
        return "not-run";
    }
    match (runs_verdict(runs), floor) {
        ("pass", Floor::Missed) => "fail",
        (verdict, _) => verdict,
    }
}

/// A report from an earlier gate must not be counted for this one.
fn clear_cases(cases: &Path) -> Result<(), Fault> {
    match fs::remove_file(cases) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(Fault::env(
            anyhow::Error::new(err).context(format!("remove {}", cases.display())),
        )),
        _ => Ok(()),
    }
}

/// What the fact readers of the laws layer see.
fn laws_ctx<'i>(inputs: &Inputs<'i, '_>) -> facts::Ctx<'i> {
    let Inputs {
        dir,
        cfg,
        plan,
        done,
    } = *inputs;
    let yaml = fs::read_to_string(config_path(dir))
        .ok()
        .and_then(|raw| facts::parse_yaml(&raw).ok())
        .unwrap_or_default();
    let source = crate::source_facts::scan(dir, cfg, &yaml);
    facts::Ctx {
        dir,
        cfg,
        yaml,
        max_tier: plan.max_tier,
        runs: &done.runs,
        artifacts: &plan.report,
        started: done.started,
        workflows: facts::load_workflows(dir),
        source,
    }
}

/// The laws layer: the cases chosen from the reports the other layers wrote,
/// judged in this process.
fn judge_complexity(
    inputs: &Inputs<'_, '_>,
    failed: &mut Vec<String>,
) -> Option<crate::complexity::GateOutcome> {
    if !inputs.plan.complexity_on {
        return None;
    }
    let base = match &inputs.plan.base {
        steps::Base::Found { name, .. } => Some(name.as_str()),
        _ => None,
    };
    let outcome = crate::complexity::judge_gate(inputs.dir, inputs.cfg, base);
    failed.extend(outcome.problems.iter().cloned());
    Some(outcome)
}

fn judge_laws(
    inputs: &Inputs<'_, '_>,
    total: usize,
    failed: &mut Vec<String>,
) -> Result<LawsOutcome, Fault> {
    if !inputs.plan.laws_on {
        return Ok(LawsOutcome {
            evaluated: format!("laws evaluated: 0/{total} (laws layer off)"),
            judged: false,
            failed: false,
            seconds: 0.0,
            total,
        });
    }
    let cases = inputs.plan.report.join("cases.json");
    clear_cases(&cases)?;
    let ctx = laws_ctx(inputs);
    let _source_reason = ctx.source.not_evaluated_reason();
    let clock = Instant::now();
    let problems = laws::run(&ctx).map_err(Fault::env)?;
    let seconds = clock.elapsed().as_secs_f64();
    let outcome_failed = !problems.is_empty();
    failed.extend(problems);
    // `cases.json` was removed above, so this one is this run's.
    let (checked, of) = laws_evaluated(&cases).unwrap_or((0, total));
    Ok(LawsOutcome {
        evaluated: format!("laws evaluated: {checked}/{of}"),
        judged: true,
        failed: outcome_failed,
        seconds,
        total,
    })
}

/// Commands that ran: each run whose tool was found. A layer that took
/// another layer's run ran none, and the laws layer runs none.
pub(crate) fn ran_commands(runs: &[Run], shared: &[(&str, &str)]) -> usize {
    runs.iter()
        .filter(|run| !run.outcome.lacks_tool() && run.ran())
        .filter(|run| run.layer != "crap")
        .filter(|run| !shared.iter().any(|(layer, _)| *layer == run.layer))
        .count()
}

/// Whether `run` is a found command that belongs to layer `id`.
fn run_counts_for(run: &Run, id: &str) -> bool {
    run.layer == id && !run.outcome.lacks_tool() && run.ran()
}

/// Whether `runs` holds no found command for layer `id`.
fn layer_without_command(id: &str, runs: &[Run]) -> bool {
    !runs.iter().any(|run| run_counts_for(run, id))
}

/// The clauses naming layers that took the coverage or unit run.
fn took_clauses(shared: &[(&str, &str)]) -> String {
    let mut clauses = String::new();
    for from in ["coverage", "unit"] {
        let took: Vec<&str> = shared
            .iter()
            .filter(|(_, source)| *source == from)
            .map(|(layer, _)| *layer)
            .collect();
        if !took.is_empty() {
            clauses.push_str(&format!("; {} took the {from} run", took.join(", ")));
        }
    }
    clauses
}

/// The `count:` line, and whether it is short: an enabled layer in range
/// ran no command (NotRun, a missing tool, or a dry run). Every run belongs
/// to one enabled layer, so fewer commands than layers is always short. A
/// short count fails the gate. The judged laws layer is covered without a
/// command, and the line says so.
fn layer_unrun(id: &str, runs: &[Run], in_process: InProcess) -> bool {
    match id {
        "laws" => !in_process.laws,
        "crap" => !in_process.crap,
        "complexity" => !in_process.complexity,
        _ => layer_without_command(id, runs),
    }
}

fn append_in_process(line: &mut String, in_process: InProcess) {
    for (on, name) in [
        (in_process.crap, "crap"),
        (in_process.complexity, "complexity"),
        (in_process.laws, "laws"),
    ] {
        if on {
            line.push_str(&format!("; {name} judged in-process, no command"));
        }
    }
}

pub(crate) fn command_count(
    ran: usize,
    enabled: &[&config::Layer],
    runs: &[Run],
    in_process: InProcess,
    max_tier: u8,
    shared: &[(&str, &str)],
) -> (String, bool) {
    let none: Vec<&str> = enabled
        .iter()
        .map(|layer| layer.id.as_str())
        .filter(|id| layer_unrun(id, runs, in_process))
        .collect();
    let mut line = format!(
        "count: {ran} command(s) ran; {} of {} enabled layer(s) at tier <= {max_tier} ran one",
        enabled.len() - none.len(),
        enabled.len()
    );
    line.push_str(&took_clauses(shared));
    append_in_process(&mut line, in_process);
    if none.is_empty() {
        (line, false)
    } else {
        (format!("{line}; none ran for: {}", none.join(", ")), true)
    }
}

/// `(checked, total)` from the `cases.json` the laws layer just wrote. A law
/// is evaluated when it has a case to judge.
pub(crate) fn laws_evaluated(cases: &Path) -> Option<(usize, usize)> {
    let raw = fs::read_to_string(cases).ok()?;
    let report: serde_json::Value = serde_json::from_str(&raw).ok()?;

    let laws = report.get("laws").and_then(serde_json::Value::as_array)?;
    let checked = laws
        .iter()
        .filter(|law| law.get("status").and_then(serde_json::Value::as_str) == Some("checked"))
        .count();
    Some((checked, laws.len()))
}

pub(crate) fn run_failure(run: &Run) -> Option<String> {
    match run.outcome {
        Outcome::Passed | Outcome::Vacuous => None,
        Outcome::Failed | Outcome::ToolMismatch | Outcome::ToolMissing => {
            Some(format!("{}: {}", run.layer, failure_words(run)))
        }
    }
}

/// What failed, in the words the run kept (a note), or for a command whose
/// tool is not on `PATH` the way that is said, or the step that failed.
fn failure_words(run: &Run) -> String {
    match (&run.note, run.outcome) {
        (Some(note), _) => note.clone(),
        (None, Outcome::ToolMissing) => steps::MissingTool {
            binary: steps::tool_binary(std::slice::from_ref(&run.step))
                .unwrap_or_else(|| run.step.clone()),
        }
        .to_string(),
        (None, _) => format!("`{}` failed", run.step),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Scratch;
    use super::{clear_cases, crate_prefix, laws_verdict, Judgement};
    use crate::floors;
    use std::fs;

    #[test]
    fn a_cases_file_from_an_earlier_gate_is_removed() {
        let scratch = Scratch::new("cases-old");
        let cases = scratch.0.join("cases.json");
        fs::write(&cases, "{}").expect("write");
        assert!(clear_cases(&cases).is_ok());
        assert!(!cases.exists());
    }

    #[test]
    fn no_cases_file_is_nothing_to_clear() {
        let scratch = Scratch::new("cases-none");
        assert!(clear_cases(&scratch.0.join("cases.json")).is_ok());
    }

    #[test]
    fn a_cases_path_that_cannot_be_removed_is_an_environment_fault() {
        let scratch = Scratch::new("cases-stuck");
        let cases = scratch.0.join("cases.json");
        fs::create_dir_all(cases.join("inside")).expect("mkdir");
        let Err(fault) = clear_cases(&cases) else {
            unreachable!("a directory is not a report");
        };
        assert!(!fault.config);
        assert!(
            format!("{:#}", fault.error).contains("remove"),
            "{:#}",
            fault.error
        );
    }

    #[test]
    fn a_crate_under_the_workspace_root_is_named_by_its_directory() {
        let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace");
        assert_eq!(crate_prefix(&workspace, "cargo-tops"), "crates/cargo-tops");
        // No such package, or no cargo project here: the gate directory.
        assert_eq!(crate_prefix(&workspace, "no-such-package"), "");
        let empty = Scratch::new("prefix-none");
        assert_eq!(crate_prefix(&empty.0, "cargo-tops"), "");
    }

    /// A judgement of a run in which the laws layer did not run.
    fn quiet() -> Judgement {
        Judgement {
            failed: Vec::new(),
            evaluated: String::new(),
            count: String::new(),
            commands: 0,
            vacuous: 0,
            exempt_commands: 0,
            measured: floors::Judged::default(),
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
    fn missed_reports_only_the_static_lint_floor_when_it_has_problems() {
        let mut judged = quiet();
        assert!(!judged.missed("static-lint"));
        judged.measured.static_lint_problems = 1;
        assert!(judged.missed("static-lint"));
        assert!(!judged.missed("coverage"));
        judged.measured.static_lint_problems = 0;
        assert!(!judged.missed("static-lint"));
    }

    #[test]
    fn command_count_reads_only_the_enabled_slice_it_is_given() {
        let laws: crate::config::Layer =
            serde_saphyr::from_str("{ id: laws, enabled: true, tier: 0, runner: cargo-tops }")
                .expect("layer");
        let selected = [&laws];
        assert_eq!(
            super::command_count(0, &selected, &[], super::InProcess { laws: true, crap: false, complexity: false }, 1, &[]),
            (
                "count: 0 command(s) ran; 1 of 1 enabled layer(s) at tier <= 1 ran one; laws judged in-process, no command".to_string(),
                false
            )
        );
    }

    #[test]
    fn command_count_names_took_runs_and_missing_layers() {
        let unit: crate::config::Layer =
            serde_saphyr::from_str("{ id: unit, enabled: true, tier: 1, runner: cargo nextest }")
                .expect("layer");
        let selected = [&unit];
        let (line, short) = super::command_count(
            0,
            &selected,
            &[],
            super::InProcess::default(),
            1,
            &[("unit", "coverage")],
        );
        assert!(short, "{line}");
        assert_eq!(
            line,
            "count: 0 command(s) ran; 0 of 1 enabled layer(s) at tier <= 1 ran one; unit took the coverage run; none ran for: unit"
        );
        let laws: crate::config::Layer =
            serde_saphyr::from_str("{ id: laws, enabled: true, tier: 0, runner: cargo-tops }")
                .expect("layer");
        let selected = [&laws];
        let (line, short) =
            super::command_count(0, &selected, &[], super::InProcess::default(), 0, &[]);
        assert!(short, "{line}");
        assert_eq!(
            line,
            "count: 0 command(s) ran; 0 of 1 enabled layer(s) at tier <= 0 ran one; none ran for: laws"
        );
    }

    #[test]
    fn the_laws_row_is_not_run_until_the_laws_are_judged_and_then_pass_or_fail() {
        assert_eq!(laws_verdict(None), "not-run");
        assert_eq!(laws_verdict(Some(&quiet())), "not-run");
        let failed_but_not_judged = Judgement {
            laws_failed: true,
            ..quiet()
        };
        assert_eq!(laws_verdict(Some(&failed_but_not_judged)), "not-run");
        let passed = Judgement {
            judged: true,
            ..quiet()
        };
        assert_eq!(laws_verdict(Some(&passed)), "pass");
        let failed = Judgement {
            judged: true,
            laws_failed: true,
            ..quiet()
        };
        assert_eq!(laws_verdict(Some(&failed)), "fail");
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_cases_file_is_removed_and_its_target_kept() {
        let scratch = Scratch::new("cases-linked");
        let target = scratch.0.join("kept.json");
        let cases = scratch.0.join("cases.json");
        fs::write(&target, "kept").expect("write");
        std::os::unix::fs::symlink(&target, &cases).expect("symlink");
        assert!(clear_cases(&cases).is_ok());
        assert!(fs::symlink_metadata(&cases).is_err());
        assert_eq!(fs::read_to_string(&target).expect("read"), "kept");
    }

    #[derive(serde::Deserialize)]
    struct JudgeCorpus {
        cases: Vec<JudgeCase>,
    }

    #[derive(serde::Deserialize)]
    struct JudgeCase {
        #[serde(rename = "fn")]
        func: String,
        input: JudgeInput,
        expect: serde_json::Value,
    }

    #[derive(serde::Deserialize)]
    struct JudgeInput {
        #[serde(default)]
        runs: Vec<String>,
        #[serde(default)]
        missed: bool,
    }

    fn parse_outcome(name: &str) -> super::Outcome {
        match name {
            "Passed" => super::Outcome::Passed,
            "Failed" => super::Outcome::Failed,
            "ToolMissing" => super::Outcome::ToolMissing,
            "ToolMismatch" => super::Outcome::ToolMismatch,
            "Vacuous" => super::Outcome::Vacuous,
            other => {
                assert_eq!(other, "", "unknown outcome in corpus: {other}");
                super::Outcome::Passed
            }
        }
    }

    fn make_runs(names: &[String]) -> Vec<super::Run> {
        names
            .iter()
            .map(|name| super::Run {
                layer: "unit".to_string(),
                cmd: String::new(),
                step: String::new(),
                outcome: parse_outcome(name),
                note: None,
            })
            .collect()
    }

    fn check_judge_case(case: &JudgeCase) -> (usize, usize, usize) {
        let owned = make_runs(&case.input.runs);
        let refs: Vec<&super::Run> = owned.iter().collect();
        match case.func.as_str() {
            "runs_verdict" => {
                let expect = case.expect.as_str().expect("runs_verdict expect str");
                assert_eq!(
                    super::runs_verdict(&refs),
                    expect,
                    "runs_verdict {:?}",
                    case.input.runs
                );
                (1, 0, 0)
            }
            "layer_verdict" => {
                let expect = case.expect.as_str().expect("layer_verdict expect str");
                let floor = if case.input.missed {
                    super::Floor::Missed
                } else {
                    super::Floor::Met
                };
                assert_eq!(
                    super::row_verdict(&refs, floor),
                    expect,
                    "layer_verdict {:?} missed={}",
                    case.input.runs,
                    case.input.missed
                );
                (0, 1, 0)
            }
            "live" => (0, 0, 1),
            other => {
                assert_eq!(other, "", "unexpected fn in corpus: {other}");
                (0, 0, 0)
            }
        }
    }

    /// A regenerated corpus cannot move the core cases unseen. The digest is
    /// that of `jq -S .cases conformance/tops_core.json`: keys sorted, two
    /// spaces, and a final newline.
    #[test]
    fn the_core_cases_of_the_corpus_are_pinned() {
        use sha2::{Digest, Sha256};
        let raw = include_str!("../../../../conformance/tops_core.json");
        let corpus: serde_json::Value = serde_json::from_str(raw).expect("parse tops_core.json");
        let cases = corpus.get("cases").expect("a cases array");
        assert_eq!(cases.as_array().map(Vec::len), Some(3_335));
        let canonical = format!("{}\n", serde_json::to_string_pretty(cases).expect("json"));
        assert_eq!(
            format!("{:x}", Sha256::digest(canonical.as_bytes())),
            "f1ddf2d702813e4bd89a0151c4baf61f51c7c241574bbded8a796a99d8f6d8e2"
        );
    }

    #[test]
    fn corpus_matches_runs_verdict_and_layer_verdict() {
        let raw = include_str!("../../../../conformance/tops_core.json");
        let corpus: JudgeCorpus = serde_json::from_str(raw).expect("parse tops_core.json");
        assert_eq!(
            corpus.cases.len(),
            3_335,
            "expected 3,335 total corpus cases"
        );
        let (mut runs_count, mut layer_count, mut live_count) = (0usize, 0usize, 0usize);
        for case in &corpus.cases {
            let (r, l, v) = check_judge_case(case);
            runs_count += r;
            layer_count += l;
            live_count += v;
        }
        assert_eq!(runs_count, 781, "expected 781 runs_verdict cases");
        assert_eq!(layer_count, 1_562, "expected 1,562 layer_verdict cases");
        assert_eq!(
            runs_count + layer_count + live_count,
            3_335,
            "unaccounted corpus cases"
        );
    }

    #[test]
    fn missed_and_layer_unrun_cover_complexity_and_crap() {
        let mut failed = quiet();
        assert!(!failed.missed("complexity"));
        failed.complexity = Some(crate::complexity::GateOutcome {
            json: serde_json::json!({}),
            problems: vec!["bad".into()],
            failed: true,
            seconds: 0.0,
        });
        assert!(failed.missed("complexity"));
        let crap_only = super::InProcess {
            laws: false,
            crap: true,
            complexity: false,
        };
        assert!(!super::layer_unrun("crap", &[], crap_only));
        assert!(super::layer_unrun("complexity", &[], crap_only));
    }
}
