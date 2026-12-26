//! Run a plan: each command in order, timed. A dry run lists the commands
//! and runs none.
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{ChildStderr, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Instant, SystemTime};

use anyhow::{anyhow, Context, Result};

use super::plan::{GatePlan, Unit, What};
use super::{Fault, Mode};
use crate::config::Layer;
use crate::evidence;
use crate::facts::{Outcome, Run};
use crate::lock::{self, Line};
use crate::mutation::{self, Outcomes};
use crate::scratch::Scratch;
use crate::steps::{self, Base, Kind, MutationPlan, Step};
use crate::{laws, TOOL_LOCK};

/// When a layer's commands began, as wall time and as a stopwatch.
struct Clock {
    began: SystemTime,
    watch: Instant,
}

impl Clock {
    fn start() -> Self {
        Self {
            began: SystemTime::now(),
            watch: Instant::now(),
        }
    }
}

/// Wall time and tool version of one layer's commands.
pub(crate) struct Timing {
    pub(crate) layer: String,
    /// When its commands began: a report older than this is not theirs.
    pub(crate) began: SystemTime,
    pub(crate) seconds: f64,
    pub(crate) tool_version: Option<String>,
}

/// What the commands did.
pub(crate) struct Executed<'a> {
    pub(crate) started: SystemTime,
    pub(crate) runs: Vec<Run>,
    pub(crate) timing: Vec<Timing>,
    /// Layers that add no command, each with the layer whose run it takes.
    pub(crate) shared: Vec<(&'a str, &'static str)>,
    /// Enabled, in range, and no plan: a skip is never a pass (H-37).
    pub(crate) not_run: Vec<String>,
    /// Commands named, whether or not they ran.
    pub(crate) listed: usize,
    /// What `cargo mutants` left in this run's `outcomes.json`: `None` when it
    /// did not finish, `Err` when the file is not the shape [`mutation`] reads.
    pub(crate) found: Option<Result<Outcomes, String>>,
    /// Presence layers whose missing test a record excused, each with the
    /// words that say so. Their runs are `Vacuous`: no evidence of anything.
    pub(crate) exempt: Vec<(String, String)>,
}

/// `cargo` subcommands that have no `--version` of their own.
const CARGO_BUILTINS: [&str; 6] = ["test", "build", "check", "doc", "run", "bench"];

/// The first line `<tool> --version` prints, or `None` when the tool does
/// not answer. A `cargo` subcommand asks itself; a built-in asks `cargo`.
fn version_of(dir: &Path, argv: &[String], cache: &mut Answers) -> Option<String> {
    let (program, rest) = argv.split_first()?;
    ask_cached(
        dir,
        &version_ask(program, rest.first().map(String::as_str)),
        cache,
    )
    .ok()
    .filter(|line| !line.is_empty())
}

/// What each version command answered: its first non-empty line, or why it did
/// not answer.
type Answers = HashMap<String, Result<String, String>>;

/// The first line `asks` prints (empty when it prints none), or why it did not
/// answer within the limit. Each distinct argv is run once per gate, so a
/// pinned tool the gate checked and the version the report names come from
/// the same answer.
fn ask_cached(dir: &Path, asks: &[&str], cache: &mut Answers) -> Result<String, String> {
    cache
        .entry(asks.join(" "))
        .or_insert_with(|| {
            lock::run_probe(dir, asks, lock::PROBE_LIMIT).map(|out| {
                out.lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or_default()
                    .to_string()
            })
        })
        .clone()
}

/// The argv that asks `program` for its version, given its first argument.
fn version_ask<'a>(program: &'a str, first: Option<&'a str>) -> Vec<&'a str> {
    match (program, first) {
        ("cargo", Some(sub)) if !sub.starts_with('-') && !CARGO_BUILTINS.contains(&sub) => {
            vec!["cargo", sub, "--version"]
        }
        ("cargo", _) => vec!["cargo", "--version"],
        (other, _) => vec![other, "--version"],
    }
}

/// The first tool step of `chain`: the command whose version names the layer.
fn first_tool(chain: &[Step]) -> Option<&[String]> {
    chain
        .iter()
        .find(|step| step.kind == Kind::Tool)
        .map(|step| step.argv.as_slice())
}

/// Execute `plan`. Every command prints its `==>` line first, then runs.
pub(crate) fn run<'a>(dir: &Path, plan: &GatePlan<'a>, mode: Mode) -> Result<Executed<'a>, Fault> {
    let live = mode == Mode::Run;
    let guards = live_tmp(dir, mode)?;
    let mut runner = Runner {
        dir,
        plan,
        live,
        tmp: guards.tmp.as_ref().map(|scratch| scratch.0.clone()),
        test_tmp: guards.test.as_ref().map(|scratch| scratch.0.clone()),
        done: Executed {
            started: SystemTime::now(),
            runs: Vec::new(),
            timing: Vec::new(),
            shared: Vec::new(),
            not_run: Vec::new(),
            listed: 0,
            found: None,
            exempt: Vec::new(),
        },
        versions: HashMap::new(),
        asked: HashMap::new(),
    };
    if live {
        clear_junit_evidence(dir, plan)?;
    }
    announce(plan);
    if runner.parallel_eligible() {
        runner.run_parallel()?;
    } else {
        runner.run_sequential()?;
    }
    if runner.live {
        runner.take_shared();
    } else {
        runner.list_laws();
    }
    Ok(runner.done)
}

/// Run the native `syn` CRAP engine in-process for the `crap` layer, reading
/// the same run's `lcov.info` and writing canonical `crap.json`.
pub(crate) fn run_crap(
    dir: &Path,
    cfg: &crate::config::TopsConfig,
    plan: &GatePlan<'_>,
    done: &mut Executed<'_>,
    mode: Mode,
) {
    if mode != Mode::Run || !plan.crap_on {
        return;
    }
    let clock = Clock::start();
    let lcov = plan.report.join(steps::LCOV);
    let crap = plan.report.join(steps::CRAP);
    let globs = cfg.gates.coverage.exclude_globs.clone().unwrap_or_default();
    let result = crate::crap_syn::analyze_project(dir, &cfg.crate_.name, &globs, &lcov).and_then(
        |entries| {
            let count = entries.len();
            crate::crap_syn::write_report(&crap, &entries)?;
            Ok(count)
        },
    );
    let (outcome, note) = match result {
        Ok(count) => {
            println!(
                "[crap] native syn engine scored {count} production function(s) into {}",
                crap.display()
            );
            (Outcome::Passed, None)
        }
        Err(err) => (Outcome::Failed, Some(err)),
    };
    let run = Run {
        layer: "crap".into(),
        cmd: String::new(),
        step: "native syn CRAP".into(),
        outcome,
        note,
    };
    done.record(run, &clock, Some(crate::crap_syn::JUDGE.to_string()));
}

/// Print the pins' warnings and a retired runner's, before any command runs.
fn announce(plan: &GatePlan<'_>) {
    for warning in &plan.pin_warnings {
        println!("{warning}");
    }
}

/// One temp dir for every step of this run, under the target directory.
/// Dropping the guard removes it on return, error and panic unwind.
fn per_run_tmp(dir: &Path) -> Result<Option<(Scratch, Scratch)>, Fault> {
    let artifact_dir = std::path::absolute(laws::artifact_dir(dir)).map_err(|err| {
        Fault::env(anyhow::anyhow!(
            "resolve the target dir of {}: {err}",
            dir.display()
        ))
    })?;
    let tmp = Scratch::under(&artifact_dir, "tmp").map_err(|err| {
        Fault::env(anyhow::anyhow!(
            "create a run temp dir under {}: {err}",
            artifact_dir.display()
        ))
    })?;
    let test_tmp = Scratch::under(&test_root(), "cargo-tops-gate-test")
        .map_err(|err| Fault::env(anyhow::anyhow!("create a test temp dir: {err}")))?;
    Ok(Some((tmp, test_tmp)))
}

/// The guards a live run holds for its two temp roots.
struct RunTmp {
    tmp: Option<Scratch>,
    test: Option<Scratch>,
}

fn live_tmp(dir: &Path, mode: Mode) -> Result<RunTmp, Fault> {
    if mode != Mode::Run {
        return Ok(RunTmp {
            tmp: None,
            test: None,
        });
    }
    let Some((tmp, test)) = per_run_tmp(dir)? else {
        return Ok(RunTmp {
            tmp: None,
            test: None,
        });
    };
    Ok(RunTmp {
        tmp: Some(tmp),
        test: Some(test),
    })
}

/// The root a gate's test fixtures grow under: the inherited temp directory,
/// unless it sits inside a cargo tree (then the OS temp root).
fn test_root() -> PathBuf {
    let temp = std::env::temp_dir();
    #[cfg(unix)]
    if temp.ancestors().any(|at| at.join("Cargo.toml").is_file()) {
        return PathBuf::from("/tmp");
    }
    temp
}

/// What one unit's pin checks decided before the lanes start.
#[derive(Default)]
struct PinCheck {
    header: Option<String>,
    stop: Option<PinStop>,
}

struct PinStop {
    line: String,
    run: Run,
    timing: Timing,
}

struct LaneJob<'p, 'a> {
    index: usize,
    layer: &'a Layer,
    chains: &'p [Vec<Step>],
    pin: PinCheck,
}

struct CompletedUnit {
    index: usize,
    runs: Vec<Run>,
    timings: Vec<Timing>,
    stdout: PathBuf,
    stderr: PathBuf,
}

struct LaneResult {
    units: Vec<CompletedUnit>,
}

/// Raw stdout/stderr captured for one unit while lanes run.
struct UnitCapture {
    stdout_path: PathBuf,
    stderr_path: PathBuf,
    stdout: File,
    stderr: File,
}

impl UnitCapture {
    fn new(dir: &Path, index: usize) -> Result<Self> {
        let stdout_path = dir.join(format!("gate-unit-{index}.stdout"));
        let stderr_path = dir.join(format!("gate-unit-{index}.stderr"));
        let stdout = File::create(&stdout_path)
            .with_context(|| format!("create {}", stdout_path.display()))?;
        let stderr = File::create(&stderr_path)
            .with_context(|| format!("create {}", stderr_path.display()))?;
        Ok(Self {
            stdout_path,
            stderr_path,
            stdout,
            stderr,
        })
    }

    fn line(&mut self, text: &str) -> Result<()> {
        writeln!(self.stdout, "{text}")
            .with_context(|| format!("write {}", self.stdout_path.display()))
    }

    fn stdio(&mut self) -> Result<(Stdio, Stdio)> {
        self.stdout
            .flush()
            .with_context(|| format!("flush {}", self.stdout_path.display()))?;
        self.stderr
            .flush()
            .with_context(|| format!("flush {}", self.stderr_path.display()))?;
        let out = self
            .stdout
            .try_clone()
            .with_context(|| format!("clone {}", self.stdout_path.display()))?;
        let err = self
            .stderr
            .try_clone()
            .with_context(|| format!("clone {}", self.stderr_path.display()))?;
        Ok((Stdio::from(out), Stdio::from(err)))
    }

    fn into_paths(self) -> (PathBuf, PathBuf) {
        (self.stdout_path, self.stderr_path)
    }
}

/// Where a spawned step writes its output.
enum Sink<'a> {
    Inherit,
    Captured(&'a mut UnitCapture),
}

fn say(sink: &mut Sink<'_>, line: &str) -> Result<()> {
    match sink {
        Sink::Inherit => {
            println!("{line}");
            Ok(())
        }
        Sink::Captured(capture) => capture.line(line),
    }
}

fn replay_stream(path: &Path, to: &mut impl Write) -> Result<(), Fault> {
    let mut from =
        File::open(path).map_err(|err| Fault::env(anyhow!("read {}: {err}", path.display())))?;
    std::io::copy(&mut from, to)
        .map_err(|err| Fault::env(anyhow!("replay {}: {err}", path.display())))?;
    to.flush()
        .map_err(|err| Fault::env(anyhow!("flush output: {err}")))?;
    Ok(())
}

fn replay_capture(stdout: &Path, stderr: &Path) -> Result<(), Fault> {
    replay_stream(stdout, &mut std::io::stdout().lock())?;
    replay_stream(stderr, &mut std::io::stderr().lock())
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(parts.last(), Some(Component::Normal(_))) => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.into_iter().collect()
}

fn target_path(dir: &Path, raw: Option<&str>, fallback: &Path) -> PathBuf {
    match raw.filter(|value| !value.is_empty()) {
        Some(value) => {
            let path = Path::new(value);
            let joined = if path.is_absolute() {
                path.to_path_buf()
            } else {
                dir.join(path)
            };
            normalize_path(&joined)
        }
        None => normalize_path(fallback),
    }
}

fn coverage_targets(
    dir: &Path,
    ordinary: &Path,
    target: Option<&str>,
    build: Option<&str>,
) -> (PathBuf, PathBuf) {
    let default = ordinary.join("llvm-cov-target");
    (
        target_path(dir, target, &default),
        target_path(dir, build, &default),
    )
}

fn coverage_targets_distinct(dir: &Path, plan: &GatePlan<'_>) -> bool {
    let ordinary = plan
        .report
        .parent()
        .map_or_else(|| PathBuf::from("target"), normalize_path);
    let target = std::env::var("CARGO_LLVM_COV_TARGET_DIR").ok();
    let build = std::env::var("CARGO_LLVM_COV_BUILD_DIR").ok();
    let (target, build) = coverage_targets(dir, &ordinary, target.as_deref(), build.as_deref());
    target != ordinary && build != ordinary
}

const LANE_B: [&str; 3] = ["static-lint", "doc", "security-advisory"];

fn has_coverage(plan: &GatePlan<'_>) -> bool {
    plan.units
        .iter()
        .any(|unit| unit.layer.id == "coverage" && matches!(&unit.what, What::Chains(_)))
}

fn has_lane_b(plan: &GatePlan<'_>) -> bool {
    plan.units.iter().any(|unit| {
        LANE_B.contains(&unit.layer.id.as_str()) && matches!(&unit.what, What::Chains(_))
    })
}

fn lane_jobs<'p, 'a>(
    plan: &'p GatePlan<'a>,
    checks: &mut [Option<PinCheck>],
) -> (Vec<LaneJob<'p, 'a>>, Vec<LaneJob<'p, 'a>>) {
    let mut lane_a = Vec::new();
    let mut lane_b = Vec::new();
    for (index, unit) in plan.units.iter().enumerate() {
        let is_a = unit.layer.id == "coverage";
        let is_b = LANE_B.contains(&unit.layer.id.as_str());
        if !is_a && !is_b {
            continue;
        }
        let What::Chains(chains) = &unit.what else {
            continue;
        };
        let Some(pin) = checks.get_mut(index).and_then(Option::take) else {
            continue;
        };
        let job = LaneJob {
            index,
            layer: unit.layer,
            chains,
            pin,
        };
        if is_a {
            lane_a.push(job);
        } else {
            lane_b.push(job);
        }
    }
    (lane_a, lane_b)
}

fn clear_junit_evidence(dir: &Path, plan: &GatePlan<'_>) -> Result<(), Fault> {
    if !has_coverage(plan) {
        return Ok(());
    }
    let root = laws::workspace_root(dir).unwrap_or_else(|| dir.to_path_buf());
    let Ok(path) = evidence::junit_path(&root) else {
        return Ok(());
    };
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(Fault::env(anyhow!("remove {}: {err}", path.display()))),
    }
}

/// The state of one execution.
struct Runner<'p, 'a> {
    dir: &'p Path,
    plan: &'p GatePlan<'a>,
    /// `false` for a dry run: commands are listed, never run.
    live: bool,
    done: Executed<'a>,
    /// The per-run `TMPDIR`, passed to every spawned step.
    tmp: Option<std::path::PathBuf>,
    /// The per-run test root, passed to every spawned step so a killed test
    /// child's fixtures are still removed.
    test_tmp: Option<std::path::PathBuf>,
    versions: Answers,
    /// What each pinned tool answered, asked once per gate.
    asked: HashMap<&'static str, Line>,
}

impl<'p, 'a> Runner<'p, 'a> {
    fn run_sequential(&mut self) -> Result<(), Fault> {
        let plan = self.plan;
        for unit in &plan.units {
            // A layer that needs no pinned tool has no pins to ask.
            if !self.pinned_tools_stop(unit.layer) {
                self.unit(unit)?;
            }
        }
        Ok(())
    }

    fn parallel_eligible(&self) -> bool {
        self.live
            && self.tmp.is_some()
            && has_coverage(self.plan)
            && has_lane_b(self.plan)
            && coverage_targets_distinct(self.dir, self.plan)
    }

    fn precheck_pins(&mut self, layer: &Layer) -> PinCheck {
        if self.plan.pins_of(&layer.id).is_empty() {
            return PinCheck::default();
        }
        let header = pin_header(self.plan, layer);
        let clock = Clock::start();
        let stop = self.ask_pins(layer).map(|run| PinStop {
            line: pin_stop_line(&run),
            run,
            timing: Timing {
                layer: layer.id.clone(),
                began: clock.began,
                seconds: clock.watch.elapsed().as_secs_f64(),
                tool_version: None,
            },
        });
        PinCheck {
            header: Some(header),
            stop,
        }
    }

    fn precheck_units(&mut self, plan: &'p GatePlan<'a>) -> Vec<Option<PinCheck>> {
        let mut checks = Vec::with_capacity(plan.units.len());
        for unit in &plan.units {
            let layer = unit.layer;
            checks.push(Some(self.precheck_pins(layer)));
        }
        checks
    }

    fn run_parallel(&mut self) -> Result<(), Fault> {
        let plan = self.plan;
        let dir = self.dir;
        let Some(tmp) = self.tmp.clone() else {
            return self.run_sequential();
        };
        let mut checks = self.precheck_units(plan);
        let (lane_a, lane_b) = lane_jobs(plan, &mut checks);
        let test_tmp = self.test_tmp.clone();
        let versions_a = self.versions.clone();
        let versions_b = self.versions.clone();
        let (left, right) = thread::scope(|scope| {
            let a = scope.spawn(|| {
                LaneRunner {
                    dir,
                    tmp: &tmp,
                    test_tmp: test_tmp.as_deref(),
                    versions: versions_a,
                }
                .run(lane_a)
            });
            let b = scope.spawn(|| {
                LaneRunner {
                    dir,
                    tmp: &tmp,
                    test_tmp: test_tmp.as_deref(),
                    versions: versions_b,
                }
                .run(lane_b)
            });
            (joined(a), joined(b))
        });
        let left = left?;
        let right = right?;
        let mut completed: Vec<CompletedUnit> = left.units;
        completed.extend(right.units);
        completed.sort_by_key(|unit| unit.index);
        self.replay_and_run(plan, &mut checks, completed)
    }

    fn replay_and_run(
        &mut self,
        plan: &'p GatePlan<'a>,
        checks: &mut [Option<PinCheck>],
        completed: Vec<CompletedUnit>,
    ) -> Result<(), Fault> {
        let mut completed = completed.into_iter().peekable();
        for (index, unit) in plan.units.iter().enumerate() {
            if let Some(done) = completed.next_if(|done| done.index == index) {
                replay_capture(&done.stdout, &done.stderr)?;
                self.done.runs.extend(done.runs);
                self.done.timing.extend(done.timings);
            } else {
                let pin = checks
                    .get_mut(index)
                    .and_then(Option::take)
                    .unwrap_or_default();
                self.run_prechecked(unit, pin)?;
            }
        }
        Ok(())
    }

    fn run_prechecked(&mut self, unit: &Unit<'a>, pin: PinCheck) -> Result<(), Fault> {
        let PinCheck { header, stop } = pin;
        if let Some(header) = header {
            println!("{header}");
        }
        if let Some(stop) = stop {
            println!("{}", stop.line);
            self.done.push(stop.run, stop.timing);
            return Ok(());
        }
        self.unit(unit)
    }

    fn unit(&mut self, unit: &Unit<'a>) -> Result<(), Fault> {
        let layer = unit.layer;
        if let Some(refusal) = &unit.refusal {
            self.refused(layer, refusal.outcome, &refusal.note);
            return Ok(());
        }
        match &unit.what {
            What::Mutation(mutation) => self.mutation(layer, mutation),
            What::Chains(chains) => self.chains(layer, chains),
            What::Shared(from) => {
                self.shared(layer, from);
                Ok(())
            }
            What::NotRun => {
                self.not_run(layer);
                Ok(())
            }
        }
    }

    fn chains(&mut self, layer: &Layer, chains: &[Vec<Step>]) -> Result<(), Fault> {
        for chain in chains {
            self.chain(layer, chain)?;
        }
        Ok(())
    }

    /// Asks each pinned tool `layer` needs for its version, before any of the
    /// layer's commands ([`Runner::ask_pins`]). `true` when the layer stopped
    /// on one. A dry run only names the pins.
    fn pinned_tools_stop(&mut self, layer: &Layer) -> bool {
        if self.plan.pins_of(&layer.id).is_empty() {
            return false;
        }
        println!("{}", pin_header(self.plan, layer));
        if !self.live {
            return false;
        }
        let clock = Clock::start();
        let Some(run) = self.ask_pins(layer) else {
            return false;
        };
        println!("{}", pin_stop_line(&run));
        self.done.record(run, &clock, None);
        true
    }

    /// The run that stands for `layer` when a pinned tool it needs is at
    /// another version ([`Outcome::ToolMismatch`]) or will not answer
    /// ([`Outcome::ToolMissing`]), the note carrying every such tool in the
    /// words of [`lock::Line::text`]; `None` when every tool answers with its
    /// pin. Each tool is asked once per gate.
    fn ask_pins(&mut self, layer: &Layer) -> Option<Run> {
        let dir = self.dir;
        let mut stops = Vec::new();
        for (row, pin) in self.plan.pins_of(&layer.id) {
            let line = self.asked.entry(row.key).or_insert_with(|| {
                lock::check_row(row, pin, &mut |argv| {
                    ask_cached(dir, argv, &mut self.versions)
                })
            });
            stops.extend(line.stop());
        }
        let first = stops.first()?;
        let note: Vec<&str> = stops.iter().map(|stop| stop.text.as_str()).collect();
        let outcome = if stops.iter().any(|stop| stop.mismatch) {
            Outcome::ToolMismatch
        } else {
            Outcome::ToolMissing
        };
        Some(pin_stop_run(
            &layer.id,
            outcome,
            &first.asked,
            note.join("; "),
        ))
    }

    fn shared(&mut self, layer: &'a Layer, from: &'static str) {
        println!(
            "\n==> [{}] no command of its own: it takes the {from} run's outcome",
            layer.id
        );
        self.done.shared.push((&layer.id, from));
    }

    fn not_run(&mut self, layer: &Layer) {
        let tier = crate::tiers::tier_for(layer);
        println!(
            "\nNotRun [{}]: enabled at tier {tier} (<= --max-tier {}) and no command is mapped",
            layer.id, self.plan.max_tier
        );
        self.done.not_run.push(format!(
            "{}: NotRun (enabled at tier {tier}, no command mapped; disable it or lower --max-tier)",
            layer.id
        ));
    }

    /// A layer that cannot run at all on this host or crate: its note names
    /// the cause and fix, and the outcome decides the gate's exit class.
    fn refused(&mut self, layer: &Layer, outcome: Outcome, note: &str) {
        let label = if outcome.lacks_tool() {
            "tool-missing"
        } else {
            "fail"
        };
        println!("\n{label} [{}]: {note}", layer.id);
        let run = Run {
            layer: layer.id.clone(),
            cmd: String::new(),
            step: String::new(),
            outcome,
            note: Some(note.to_string()),
        };
        self.done.record(run, &Clock::start(), None);
    }

    fn mutation(&mut self, layer: &Layer, mutation: &MutationPlan) -> Result<(), Fault> {
        println!(
            "\n==> [{}] {} && {}",
            layer.id,
            mutation.diff.display(),
            mutation.mutants.display()
        );
        self.done.listed += 1;
        if self.live {
            let clock = Clock::start();
            let Mutated { run, found } = run_mutation(
                self.dir,
                &layer.id,
                mutation,
                self.tmp.as_deref(),
                self.test_tmp.as_deref(),
            )
            .map_err(Fault::env)?;
            self.done.found = found;
            // The tool is asked for its version only when it ran: a vacuous
            // or failed diff runs no `cargo mutants`.
            let version = (run.outcome != Outcome::ToolMissing
                && run.cmd.contains(&mutation.mutants.display()))
            .then(|| version_of(self.dir, &mutation.mutants.argv, &mut self.versions))
            .flatten();
            self.done.record(run, &clock, version);
        }
        Ok(())
    }

    fn chain(&mut self, layer: &Layer, chain: &[Step]) -> Result<(), Fault> {
        println!(
            "\n==> [{}] {}",
            layer.id,
            chain
                .iter()
                .map(Step::display)
                .collect::<Vec<_>>()
                .join(" && ")
        );
        self.done.listed += 1;
        if !self.live {
            return Ok(());
        }
        let clock = Clock::start();
        let (mut run, code) = run_chain_code(
            self.dir,
            &layer.id,
            chain,
            self.tmp.as_deref(),
            self.test_tmp.as_deref(),
        )
        .map_err(Fault::env)?;
        // `cargo nextest` run with `--no-tests=fail` exits 4 when its filter
        // selects no test.
        if run.outcome == Outcome::Failed && code == Some(NO_TESTS_RUN) {
            if let Some(why) = self.excused(&layer.id) {
                self.excuse(&mut run, why);
            }
        }
        let version = first_tool(chain)
            .filter(|_| run.outcome != Outcome::ToolMissing)
            .and_then(|argv| version_of(self.dir, argv, &mut self.versions));
        self.done.record(run, &clock, version);
        Ok(())
    }

    /// What to say of `layer` having no test, when a live record excuses it.
    fn excused(&self, layer: &str) -> Option<String> {
        let excuse = self
            .plan
            .excuses
            .iter()
            .find(|excuse| excuse.layer == layer)?;
        let filter = self.plan.filters.for_layer(layer)?;
        Some(format!(
            "no test matches `{filter}`; excused by {}",
            excuse.named()
        ))
    }

    /// `run` is no evidence and no failure.
    fn excuse(&mut self, run: &mut Run, why: String) {
        println!("[{}] exempt: {why}", run.layer);
        run.outcome = Outcome::Vacuous;
        run.note = None;
        self.done.exempt.push((run.layer.clone(), why));
    }

    /// A dry run names what the in-process layers would do.
    fn list_laws(&self) {
        if self.plan.crap_on {
            println!(
                "\n==> [crap] {} scores production functions from lcov.info; no command runs",
                crate::crap_syn::JUDGE
            );
        }
        if self.plan.laws_on {
            println!(
                "\n==> [laws] {} judges the cases; no command runs",
                laws::JUDGE
            );
        }
    }

    /// The run `layer` takes from `from`. `property`, `acceptance`,
    /// `snapshot` and `compile-fail` pass only when that run also wrote a
    /// JUnit report holding a passed test they select by name; the report is
    /// read, never produced (HN-P3).
    fn credited(&mut self, layer: &str, from: &str) -> Run {
        let mut run = self.plan.tests.take(layer, from, &self.done.runs);
        let Some(filter) = self.plan.filters.for_layer(layer) else {
            return run;
        };
        if run.outcome != Outcome::Passed {
            return run;
        }
        let root = laws::workspace_root(self.dir).unwrap_or_else(|| self.dir.to_path_buf());
        // A report older than the credited run's own start is not its report.
        let since = self
            .done
            .timing
            .iter()
            .find(|timing| timing.layer == from)
            .map_or(self.done.started, |timing| timing.began);
        if let Err(why) = evidence::credit(layer, &root, filter, since) {
            let excused = why.contains(evidence::NO_MATCH);
            match self.excused(layer).filter(|_| excused) {
                Some(said) => self.excuse(&mut run, said),
                None => {
                    run.outcome = Outcome::Failed;
                    run.note = Some(why);
                }
            }
        }
        run
    }

    /// A layer that adds no command records its source's run.
    fn take_shared(&mut self) {
        for (layer, from) in self.done.shared.clone() {
            let run = self.credited(layer, from);
            match &run.note {
                // `excuse` has said why.
                None if self.done.is_exempt(layer) => {}
                Some(note) => {
                    println!("[{layer}] took the {from} run, but it is no credit: {note}");
                }
                None => println!("[{layer}] took the {from} run's outcome: {}", run.outcome),
            }
            self.done.runs.push(run);
            self.done.timing.push(Timing {
                layer: layer.to_string(),
                began: SystemTime::now(),
                seconds: 0.0,
                tool_version: None,
            });
        }
    }
}

/// One lane's own execution state and version answers.
struct LaneRunner<'p> {
    dir: &'p Path,
    tmp: &'p Path,
    test_tmp: Option<&'p Path>,
    versions: Answers,
}

impl<'p> LaneRunner<'p> {
    fn run<'a>(&mut self, jobs: Vec<LaneJob<'p, 'a>>) -> Result<LaneResult, Fault> {
        let mut units = Vec::with_capacity(jobs.len());
        for job in jobs {
            units.push(self.unit(job)?);
        }
        Ok(LaneResult { units })
    }

    fn unit<'a>(&mut self, job: LaneJob<'p, 'a>) -> Result<CompletedUnit, Fault> {
        let mut capture = UnitCapture::new(self.tmp, job.index).map_err(Fault::env)?;
        let mut runs = Vec::new();
        let mut timings = Vec::new();
        if let Some(header) = &job.pin.header {
            capture.line(header).map_err(Fault::env)?;
        }
        if let Some(stop) = job.pin.stop {
            capture.line(&stop.line).map_err(Fault::env)?;
            runs.push(stop.run);
            timings.push(stop.timing);
        } else {
            let (mut chain_runs, mut chain_timings) =
                self.chains(job.layer, job.chains, &mut capture)?;
            runs.append(&mut chain_runs);
            timings.append(&mut chain_timings);
        }
        let (stdout, stderr) = capture.into_paths();
        Ok(CompletedUnit {
            index: job.index,
            runs,
            timings,
            stdout,
            stderr,
        })
    }

    fn chains(
        &mut self,
        layer: &Layer,
        chains: &[Vec<Step>],
        capture: &mut UnitCapture,
    ) -> Result<(Vec<Run>, Vec<Timing>), Fault> {
        let mut runs = Vec::new();
        let mut timings = Vec::new();
        for chain in chains {
            let line = format!(
                "\n==> [{}] {}",
                layer.id,
                chain
                    .iter()
                    .map(Step::display)
                    .collect::<Vec<_>>()
                    .join(" && ")
            );
            capture.line(&line).map_err(Fault::env)?;
            let clock = Clock::start();
            let (run, _code) = {
                let mut sink = Sink::Captured(capture);
                run_chain_code_with(
                    self.dir,
                    &layer.id,
                    chain,
                    Some(self.tmp),
                    self.test_tmp,
                    &mut sink,
                )
                .map_err(Fault::env)?
            };
            let version = first_tool(chain)
                .filter(|_| run.outcome != Outcome::ToolMissing)
                .and_then(|argv| version_of(self.dir, argv, &mut self.versions));
            timings.push(Timing {
                layer: layer.id.clone(),
                began: clock.began,
                seconds: clock.watch.elapsed().as_secs_f64(),
                tool_version: version,
            });
            runs.push(run);
        }
        Ok((runs, timings))
    }
}

fn joined<T>(handle: thread::ScopedJoinHandle<'_, Result<T, Fault>>) -> Result<T, Fault> {
    match handle.join() {
        Ok(result) => result,
        Err(_) => Err(Fault::env(anyhow!("gate lane thread panicked"))),
    }
}

impl Executed<'_> {
    pub(crate) fn is_exempt(&self, layer: &str) -> bool {
        self.exempt.iter().any(|(id, _)| id == layer)
    }

    /// Why `layer` is exempt, when it is.
    pub(crate) fn exemption(&self, layer: &str) -> Option<&str> {
        self.exempt
            .iter()
            .find(|(id, _)| id == layer)
            .map(|(_, why)| why.as_str())
    }

    fn push(&mut self, run: Run, timing: Timing) {
        self.timing.push(timing);
        self.runs.push(run);
    }

    /// Keep `run` with the time since `clock` and the tool's version.
    fn record(&mut self, run: Run, clock: &Clock, tool_version: Option<String>) {
        let timing = Timing {
            layer: run.layer.clone(),
            began: clock.began,
            seconds: clock.watch.elapsed().as_secs_f64(),
            tool_version,
        };
        self.push(run, timing);
    }

    /// Seconds spent on `layer`, over all its commands.
    pub(crate) fn seconds(&self, layer: &str) -> f64 {
        self.timing
            .iter()
            .filter(|timing| timing.layer == layer)
            .map(|timing| timing.seconds)
            .sum::<f64>()
            // An empty float sum is -0.0; a layer that never ran took 0.0.
            + 0.0
    }

    /// The tool versions seen for `layer`, once each, joined.
    pub(crate) fn tool_version(&self, layer: &str) -> Option<String> {
        let mut seen: Vec<&str> = Vec::new();
        for version in self
            .timing
            .iter()
            .filter(|timing| timing.layer == layer)
            .filter_map(|timing| timing.tool_version.as_deref())
        {
            if !seen.contains(&version) {
                seen.push(version);
            }
        }
        (!seen.is_empty()).then(|| seen.join("; "))
    }
}

/// The steps that ran, joined, and the outcome of the last one.
pub(crate) fn finish(layer: &str, ran: &[String], outcome: Outcome) -> Run {
    Run {
        layer: layer.to_string(),
        cmd: ran.join(" && "),
        step: ran.last().cloned().unwrap_or_default(),
        outcome,
        note: None,
    }
}

/// What `cargo nextest` exits with when no test was selected.
const NO_TESTS_RUN: i32 = 4;

/// One step's outcome, exit code and failure note.
struct StepCode {
    outcome: Outcome,
    code: Option<i32>,
    note: Option<String>,
}

/// The run of `chain`, and the exit code of the last step, when it exited.
fn run_chain_code(
    dir: &Path,
    layer: &str,
    chain: &[Step],
    tmp: Option<&Path>,
    test_tmp: Option<&Path>,
) -> Result<(Run, Option<i32>)> {
    let mut sink = Sink::Inherit;
    run_chain_code_with(dir, layer, chain, tmp, test_tmp, &mut sink)
}

fn run_chain_code_with(
    dir: &Path,
    layer: &str,
    chain: &[Step],
    tmp: Option<&Path>,
    test_tmp: Option<&Path>,
    sink: &mut Sink<'_>,
) -> Result<(Run, Option<i32>)> {
    let mut ran = Vec::new();
    let mut last = StepCode {
        outcome: Outcome::Passed,
        code: None,
        note: None,
    };
    for step in chain {
        ran.push(step.display());
        last = run_step_code_with(dir, step, tmp, test_tmp, sink)?;
        if steps::chain_continues(last.outcome) {
            continue;
        }
        break;
    }
    let mut run = finish(layer, &ran, last.outcome);
    run.note = last.note;
    Ok((run, last.code))
}

fn pin_header(plan: &GatePlan<'_>, layer: &Layer) -> String {
    let named: Vec<String> = plan
        .pins_of(&layer.id)
        .iter()
        .map(|(row, pin)| format!("{} {pin}", row.key))
        .collect();
    format!(
        "\n==> [{}] {TOOL_LOCK} pins, asked first: {}",
        layer.id,
        named.join(", ")
    )
}

fn pin_stop_line(run: &Run) -> String {
    let label = if run.outcome == Outcome::ToolMismatch {
        "tool-mismatch"
    } else {
        "tool-missing"
    };
    format!(
        "{label} [{}]: {}",
        run.layer,
        run.note.as_deref().unwrap_or_default()
    )
}

/// A layer that stopped because a pinned tool prints another version than its
/// pin (`outcome` is a mismatch) or would not answer (a missing tool). The same `note` is the stdout line,
/// the layer's detail and its problem.
fn pin_stop_run(layer: &str, outcome: Outcome, asked: &str, note: String) -> Run {
    Run {
        layer: layer.to_string(),
        cmd: String::new(),
        step: asked.to_string(),
        outcome,
        note: Some(note),
    }
}

/// A mutation layer's run, and what its `outcomes.json` held.
pub(crate) struct Mutated {
    pub(crate) run: Run,
    pub(crate) found: Option<Result<Outcomes, String>>,
}

impl Mutated {
    fn without_outcomes(run: Run) -> Self {
        Self { run, found: None }
    }
}

/// The first mutation tool missing from `PATH`: `cargo-mutants`, then
/// `cargo-nextest` (PROTOCOL.md §8.3, §14.5).
fn missing_mutation_tool(plan: &MutationPlan) -> Option<steps::MissingTool> {
    let nextest = ["cargo".to_string(), "nextest".to_string()];
    for argv in [plan.mutants.argv.as_slice(), &nextest[..]] {
        if let Err(missing) = steps::check_tool(argv) {
            return Some(missing);
        }
    }
    None
}

/// `cargo-mutants` and `cargo-nextest` are looked up before the diff, so an
/// empty diff cannot hide a missing tool. A base that was named and is not a
/// commit fails the layer before any command runs. A failed diff is `Failed`;
/// nothing waives it. An empty one is `Vacuous` and `cargo mutants` does not
/// run, except that no base at all fails under CI. [`steps::stop_note`] words
/// every one of these stops. When `cargo mutants` runs, an `outcomes.json`
/// from an earlier run is removed first, and exit 0, 2 (missed) and 3
/// (timeouts) are a finished run whose ledger the judge reads.
pub(crate) fn run_mutation(
    dir: &Path,
    layer: &str,
    plan: &MutationPlan,
    tmp: Option<&Path>,
    test_tmp: Option<&Path>,
) -> Result<Mutated> {
    if let Some(missing) = missing_mutation_tool(plan) {
        println!("{missing}");
        return Ok(Mutated::without_outcomes(finish(
            layer,
            &[plan.mutants.display()],
            Outcome::ToolMissing,
        )));
    }
    if matches!(plan.base, Base::Unresolved { .. }) {
        return Ok(Mutated::without_outcomes(stopped(
            layer,
            &[],
            &plan.base,
            Outcome::Failed,
        )));
    }
    let mut ran = vec![plan.diff.display()];
    let diff_ok = run_step(dir, &plan.diff, tmp, test_tmp)? == Outcome::Passed;
    let diff = steps::judge_diff(diff_ok, &plan.diff_path);
    let Some(mutants) = plan.after_diff(diff) else {
        return Ok(Mutated::without_outcomes(stopped(
            layer, &ran, &plan.base, diff,
        )));
    };
    ran.push(mutants.display());
    mutation::clear(&plan.output)?;
    let ended = run_mutants(dir, mutants, tmp, test_tmp)?;
    Ok(settled(
        finish(layer, &ran, ended.outcome),
        &ended,
        &plan.output,
    ))
}

/// The run of `cargo mutants` once it ended. A command that failed says what
/// its exit means; one that finished (exit 0, 2 or 3) is judged from the
/// outcomes it wrote.
fn settled(mut run: Run, ended: &Ended, output: &Path) -> Mutated {
    if ended.outcome != Outcome::Passed {
        // A missing tool has its own line; a failed run says what its exit means.
        run.note = (ended.outcome == Outcome::Failed)
            .then(|| format!("`{}` {}", run.step, exit_meaning(ended.code)));
        return Mutated::without_outcomes(run);
    }
    let found = mutation::read(output, ended.code.unwrap_or_default(), &ended.stderr);
    if let Err(why) = &found {
        run.outcome = Outcome::Failed;
        run.note = Some(why.clone());
    }
    Mutated {
        run,
        found: Some(found),
    }
}

/// What a failed `cargo mutants` exit means, in cargo-mutants' own terms.
fn exit_meaning(code: Option<i32>) -> String {
    match code {
        Some(1) => "exited 1: it was given arguments it does not accept".to_string(),
        Some(4) => {
            "exited 4: the tests fail in the unmutated tree, so no mutant was tested".to_string()
        }
        Some(code) => format!("exited {code}"),
        None => "was ended by a signal".to_string(),
    }
}

/// The run of a layer that stopped on its base or its diff: prints the
/// note and keeps it with the run, so the report says the same. A diff
/// command that ran and failed is named in the kept note, since it did fail;
/// a base that was never tried, or an empty diff, names no command.
fn stopped(layer: &str, ran: &[String], base: &Base, diff: Outcome) -> Run {
    let (outcome, note) = steps::stop_note(base, diff)
        .unwrap_or_else(|| (diff, format!("the mutation diff ended as {diff}")));
    println!("{outcome}: {note}");
    let command_failed = diff == Outcome::Failed && !matches!(base, Base::Unresolved { .. });
    let kept = match ran.last() {
        Some(step) if command_failed => format!("`{step}` failed: {note}"),
        _ => note,
    };
    Run {
        note: Some(kept),
        ..finish(layer, ran, outcome)
    }
}

pub(crate) fn run_step(
    dir: &Path,
    step: &Step,
    tmp: Option<&Path>,
    test_tmp: Option<&Path>,
) -> Result<Outcome> {
    let mut sink = Sink::Inherit;
    run_step_code_with(dir, step, tmp, test_tmp, &mut sink).map(|end| end.outcome)
}

fn run_step_code_with(
    dir: &Path,
    step: &Step,
    tmp: Option<&Path>,
    test_tmp: Option<&Path>,
    sink: &mut Sink<'_>,
) -> Result<StepCode> {
    if step.hint.is_some() {
        return probe_step(dir, step, tmp, test_tmp, sink);
    }
    match unstarted(dir, step) {
        Some((outcome, Some(line))) => {
            say(sink, &line)?;
            Ok(StepCode {
                outcome,
                code: None,
                note: None,
            })
        }
        Some((outcome, None)) => Ok(StepCode {
            outcome,
            code: None,
            note: None,
        }),
        None => {
            let (outcome, code) = ended_as(&spawn_with(dir, step, tmp, test_tmp, sink)?);
            Ok(StepCode {
                outcome,
                code,
                note: None,
            })
        }
    }
}

/// A preflight probe: exit 0 and, when `expect` is given, a first line that
/// starts with it. Missing tools and refused versions stop the layer.
fn probe_step(
    dir: &Path,
    step: &Step,
    tmp: Option<&Path>,
    test_tmp: Option<&Path>,
    sink: &mut Sink<'_>,
) -> Result<StepCode> {
    let Some((program, args)) = step.program() else {
        return Ok(StepCode {
            outcome: Outcome::Failed,
            code: None,
            note: None,
        });
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    step_env(&mut command, tmp, test_tmp);
    let output = match command.output() {
        Ok(output) => output,
        Err(err) => {
            if err.kind() == std::io::ErrorKind::NotFound {
                let note = probe_note(step, "missing ", &format!("`{}` not found", step.display()));
                return probe_said(sink, Outcome::ToolMissing, None, note);
            }
            return Err(err).with_context(|| format!("spawn: {}", step.display()));
        }
    };
    judge_probe(step, &output, sink)
}

/// Judge a probe's output: a failed exit is `ToolMissing`; exit 0 whose first
/// line lacks `expect` is `ToolMismatch`; otherwise `Passed`.
fn judge_probe(
    step: &Step,
    output: &std::process::Output,
    sink: &mut Sink<'_>,
) -> Result<StepCode> {
    let code = output.status.code();
    if !output.status.success() {
        let why = match code {
            Some(code) => format!("exited {code}"),
            None => "was ended by a signal".to_string(),
        };
        let note = probe_note(step, "missing ", &format!("`{}` {why}", step.display()));
        return probe_said(sink, Outcome::ToolMissing, code, note);
    }
    let Some(expect) = step.expect.as_deref() else {
        return Ok(StepCode {
            outcome: Outcome::Passed,
            code,
            note: None,
        });
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let first = stdout.lines().next().unwrap_or_default().trim();
    if first.starts_with(expect) {
        return Ok(StepCode {
            outcome: Outcome::Passed,
            code,
            note: None,
        });
    }
    let why = format!(
        "`{}` printed {first:?}, expected a line starting with {expect:?}",
        step.display()
    );
    let note = probe_note(step, "mismatch", &why);
    probe_said(sink, Outcome::ToolMismatch, code, note)
}

/// Say a probe's failure note and return the run outcome carrying it.
fn probe_said(
    sink: &mut Sink<'_>,
    outcome: Outcome,
    code: Option<i32>,
    note: String,
) -> Result<StepCode> {
    say(sink, &note)?;
    Ok(StepCode {
        outcome,
        code,
        note: Some(note),
    })
}

/// The failure note of a probe, with its install or setup hint.
fn probe_note(step: &Step, label: &str, why: &str) -> String {
    let hint = step
        .hint
        .as_deref()
        .map(|hint| format!("; {hint}"))
        .unwrap_or_default();
    format!("{label} {}: {why}{hint}", step.display())
}

/// What `step` comes to with nothing to run: an artifact check, or a tool
/// that is not there.
fn unstarted(dir: &Path, step: &Step) -> Option<(Outcome, Option<String>)> {
    match step.kind {
        Kind::Artifact => Some((
            step.artifact_path().map_or(Outcome::Failed, |path| {
                steps::artifact_outcome(&dir.join(path))
            }),
            None,
        )),
        Kind::Tool => steps::check_tool(&step.argv)
            .err()
            .map(|missing| (Outcome::ToolMissing, Some(missing.to_string()))),
        Kind::Command => None,
    }
}

/// The outcome of a spawned step, and its exit code when it exited.
fn ended_as(spawned: &Spawned) -> (Outcome, Option<i32>) {
    match spawned {
        Spawned::Exited(status) if status.success() => (Outcome::Passed, status.code()),
        Spawned::Exited(status) => (Outcome::Failed, status.code()),
        Spawned::NoProgram => (Outcome::Failed, None),
        Spawned::Missing => (Outcome::ToolMissing, None),
    }
}

/// How `cargo mutants` ended: its outcome, exit code and what it printed.
struct Ended {
    outcome: Outcome,
    code: Option<i32>,
    stderr: String,
}

impl Ended {
    fn without_output(outcome: Outcome) -> Self {
        Self {
            outcome,
            code: None,
            stderr: String::new(),
        }
    }
}

/// `cargo mutants` exits 2 when mutants were missed and 3 when some timed
/// out: those and 0 are a finished run, judged by the ledger. Any other exit
/// is a failed command. What it prints to stderr is shown and kept, because
/// a run that found nothing to mutate says so there and writes no file.
fn run_mutants(
    dir: &Path,
    step: &Step,
    tmp: Option<&Path>,
    test_tmp: Option<&Path>,
) -> Result<Ended> {
    let Some((program, args)) = step.program() else {
        return Ok(Ended::without_output(Outcome::Failed));
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::piped());
    step_env(&mut command, tmp, test_tmp);
    isolate_worker_builds(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            println!(
                "{}",
                steps::MissingTool {
                    binary: program.to_string()
                }
            );
            return Ok(Ended::without_output(Outcome::ToolMissing));
        }
        Err(err) => return Err(err).with_context(|| format!("spawn: {}", step.display())),
    };
    let stderr = tee(child.stderr.take());
    let status = child
        .wait()
        .with_context(|| format!("wait: {}", step.display()))?;
    let code = status.code();
    Ok(Ended {
        outcome: mutants_outcome(code),
        code,
        stderr,
    })
}

/// Point a step at this run's temp dirs.
fn step_env(command: &mut Command, tmp: Option<&Path>, test_tmp: Option<&Path>) {
    if let Some(tmp) = tmp {
        command.env("TMPDIR", tmp);
    }
    if let Some(test_tmp) = test_tmp {
        command.env("CARGO_TOPS_TEST_TMPDIR", test_tmp);
    }
}

/// Cargo build overrides passed to each `cargo-mutants` worker. The paths are
/// relative so every worker resolves them inside its own copy under `TMPDIR`;
/// an absolute path would be shared by all workers (cargo-mutants #680).
fn worker_build_args() -> [(&'static str, &'static str); 2] {
    [
        ("build.target-dir", "mutants-target"),
        ("build.build-dir", "mutants-build"),
    ]
}

/// Keep inherited Cargo build directories out of the `cargo-mutants` child
/// and pass relative config overrides to its cargo calls.
fn isolate_worker_builds(command: &mut Command) {
    for key in [
        "CARGO_TARGET_DIR",
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_BUILD_BUILD_DIR",
    ] {
        command.env_remove(key);
    }
    for (key, value) in worker_build_args() {
        command.arg("--cargo-arg=--config");
        command.arg(format!("--cargo-arg={key}=\"{value}\""));
    }
}

/// The outcome of a finished `cargo mutants`: 0, 2 and 3 are a completed run.
fn mutants_outcome(code: Option<i32>) -> Outcome {
    if matches!(code, Some(0 | 2 | 3)) {
        Outcome::Passed
    } else {
        Outcome::Failed
    }
}

/// Everything `pipe` yields, passed on to our own stderr as it comes.
fn tee(pipe: Option<ChildStderr>) -> String {
    let Some(pipe) = pipe else {
        return String::new();
    };
    let mut kept = String::new();
    for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line).into_owned();
        eprintln!("{line}");
        kept.push_str(&line);
        kept.push('\n');
    }
    kept
}

/// How a spawned command ended.
enum Spawned {
    Exited(ExitStatus),
    /// The program is not there; the missing-tool line is already printed.
    Missing,
    /// The step names no program.
    NoProgram,
}

fn spawn_with(
    dir: &Path,
    step: &Step,
    tmp: Option<&Path>,
    test_tmp: Option<&Path>,
    sink: &mut Sink<'_>,
) -> Result<Spawned> {
    let Some((program, args)) = step.program() else {
        return Ok(Spawned::NoProgram);
    };
    let mut command = Command::new(program);
    command.args(args).current_dir(dir).stdin(Stdio::null());
    step_env(&mut command, tmp, test_tmp);
    if let Sink::Captured(capture) = sink {
        let (stdout, stderr) = capture.stdio()?;
        command.stdout(stdout).stderr(stderr);
    }
    match command.status() {
        Ok(status) => Ok(Spawned::Exited(status)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let missing = steps::MissingTool {
                binary: program.to_string(),
            };
            say(sink, &missing.to_string())?;
            Ok(Spawned::Missing)
        }
        Err(err) => Err(err).with_context(|| format!("spawn: {}", step.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        exit_meaning, isolate_worker_builds, run_mutants, run_step, version_ask, worker_build_args,
        Executed, Timing,
    };
    use crate::config::Layer;
    use crate::facts::Outcome;
    use crate::gate::plan::{Filters, GatePlan, TestCommands, Unit, What};
    use crate::steps::Step;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one test asserts relative config args and removal of three inherited Cargo env vars"
    )]
    fn workers_lose_inherited_build_vars_and_get_relative_config_args() {
        let vars = worker_build_args();
        assert_eq!(
            vars,
            [
                ("build.target-dir", "mutants-target"),
                ("build.build-dir", "mutants-build"),
            ]
        );
        assert!(
            vars.iter()
                .all(|(_, value)| !Path::new(value).is_absolute()),
            "absolute paths would be shared by every cargo-mutants worker"
        );
        let mut command = std::process::Command::new("cargo");
        for key in [
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_TARGET_DIR",
            "CARGO_BUILD_BUILD_DIR",
        ] {
            command.env(key, "/shared");
        }
        isolate_worker_builds(&mut command);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "--cargo-arg=--config",
                "--cargo-arg=build.target-dir=\"mutants-target\"",
                "--cargo-arg=--config",
                "--cargo-arg=build.build-dir=\"mutants-build\"",
            ]
        );
        for key in [
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_TARGET_DIR",
            "CARGO_BUILD_BUILD_DIR",
        ] {
            assert!(
                command
                    .get_envs()
                    .any(|(name, value)| name == key && value.is_none()),
                "{key} is not removed from the cargo-mutants child"
            );
        }
    }

    #[test]
    fn a_plugin_asks_itself_and_a_built_in_asks_cargo() {
        assert_eq!(
            version_ask("cargo", Some("deny")),
            ["cargo", "deny", "--version"]
        );
        for built_in in ["test", "build", "check", "doc", "run", "bench"] {
            assert_eq!(
                version_ask("cargo", Some(built_in)),
                ["cargo", "--version"],
                "{built_in}"
            );
        }
        assert_eq!(
            version_ask("cargo", Some("--version")),
            ["cargo", "--version"]
        );
        assert_eq!(version_ask("cargo", None), ["cargo", "--version"]);
        assert_eq!(version_ask("nu", Some("run")), ["nu", "--version"]);
    }

    fn timing(layer: &str, seconds: f64) -> Timing {
        Timing {
            layer: layer.to_string(),
            began: SystemTime::UNIX_EPOCH,
            seconds,
            tool_version: None,
        }
    }

    #[test]
    fn a_layer_is_timed_over_its_own_commands_only() {
        let done = Executed {
            started: SystemTime::now(),
            runs: Vec::new(),
            timing: vec![timing("a", 1.5), timing("b", 4.0), timing("a", 2.0)],
            shared: Vec::new(),
            not_run: Vec::new(),
            listed: 0,
            found: None,
            exempt: Vec::new(),
        };
        assert!((done.seconds("a") - 3.5).abs() < 1e-9);
        assert!((done.seconds("b") - 4.0).abs() < 1e-9);
        // A layer that never ran took 0.0, not -0.0.
        assert!(done.seconds("c").abs() < 1e-9 && done.seconds("c").is_sign_positive());
    }

    #[test]
    fn a_missing_program_is_a_missing_tool_and_any_other_spawn_error_is_not() {
        let scratch = super::super::tests::Scratch::new("exec");
        let missing = Step::command([scratch.0.join("no-such-program").display().to_string()]);
        assert_eq!(
            run_step(Path::new("."), &missing, None, None)
                .expect("a missing program is an outcome"),
            Outcome::ToolMissing
        );
        // A file with no execute bit exists but cannot be spawned.
        let plain = scratch.0.join("plain");
        fs::write(&plain, "x").expect("write");
        let blocked = Step::command([plain.display().to_string()]);
        let err = run_step(Path::new("."), &blocked, None, None).expect_err("not spawnable");
        assert!(format!("{err:#}").contains("spawn"), "{err:#}");
    }

    #[test]
    fn a_step_that_reads_stdin_gets_an_immediate_eof() {
        let began = std::time::Instant::now();
        let step = Step::command([
            "sh".to_string(),
            "-c".to_string(),
            "read line || exit 0; exit 9".to_string(),
        ]);
        assert_eq!(
            run_step(Path::new("."), &step, None, None).expect("it ran"),
            Outcome::Passed,
            "a step that reads stdin reads EOF, not a prompt"
        );
        assert!(
            began.elapsed() < std::time::Duration::from_secs(5),
            "the read did not wait for input"
        );
    }

    #[test]
    fn cargo_mutants_exits_0_2_and_3_are_a_finished_run() {
        let wants = [
            (0, Outcome::Passed),
            (1, Outcome::Failed),
            (2, Outcome::Passed),
            (3, Outcome::Passed),
            (4, Outcome::Failed),
            (101, Outcome::Failed),
        ];
        for (code, want) in wants {
            let step = Step::command(["sh".to_string(), "-c".to_string(), format!("exit {code}")]);
            let got = run_mutants(Path::new("."), &step, None, None).expect("it ran");
            assert_eq!(got.outcome, want, "exit {code}");
            assert_eq!(got.code, Some(code), "exit {code}");
            // Any other command still fails on every nonzero exit.
            let plain = run_step(Path::new("."), &step, None, None).expect("it ran");
            let plain_want = if code == 0 {
                Outcome::Passed
            } else {
                Outcome::Failed
            };
            assert_eq!(plain, plain_want, "exit {code}");
        }
        let nowhere = Step::command(["/no/such/program/here"]);
        assert_eq!(
            run_mutants(Path::new("."), &nowhere, None, None)
                .expect("an outcome")
                .outcome,
            Outcome::ToolMissing
        );
    }

    #[test]
    fn a_mutants_spawn_error_is_an_error_and_a_signal_is_named() {
        let scratch = super::super::tests::Scratch::new("mutexec");
        let plain = scratch.0.join("plain");
        fs::write(&plain, "x").expect("write");
        let blocked = Step::command([plain.display().to_string()]);
        let err = run_mutants(Path::new("."), &blocked, None, None)
            .err()
            .expect("not spawnable");
        assert!(format!("{err:#}").contains("spawn"), "{err:#}");
        let killed = Step::command(["sh".to_string(), "-c".to_string(), "kill -9 $$".to_string()]);
        let ended = run_mutants(Path::new("."), &killed, None, None).expect("it ran");
        assert_eq!((ended.outcome, ended.code), (Outcome::Failed, None));
        assert!(exit_meaning(None).contains("signal"));
        assert!(exit_meaning(Some(4)).contains("unmutated tree"));
        assert!(exit_meaning(Some(1)).contains("exited 1"));
        assert_eq!(exit_meaning(Some(77)), "exited 77");
    }

    #[test]
    fn target_paths_normalize_and_compare_cleanly() {
        let dir = Path::new("/work/project");
        assert_eq!(
            super::normalize_path(Path::new("/work/./project/../project/target")),
            PathBuf::from("/work/project/target")
        );
        assert_eq!(
            super::normalize_path(Path::new("../a/../b")),
            PathBuf::from("../b")
        );
        assert_eq!(
            super::normalize_path(Path::new("/../a")),
            PathBuf::from("/../a")
        );
        let default = dir.join("target/llvm-cov-target");
        assert_eq!(super::target_path(dir, None, &default), default);
        assert_eq!(super::target_path(dir, Some(""), &default), default);
        assert_eq!(
            super::target_path(dir, Some("target"), &default),
            dir.join("target")
        );
        assert_eq!(
            super::target_path(dir, Some("/tmp/cov"), &default),
            PathBuf::from("/tmp/cov")
        );
        let ordinary = dir.join("target");
        let (target, build) =
            super::coverage_targets(dir, &ordinary, Some("target"), Some("/tmp/build"));
        assert_eq!(target, ordinary);
        assert_eq!(build, PathBuf::from("/tmp/build"));
    }

    #[test]
    fn capture_replays_raw_bytes_and_reports_unreadable_paths() {
        let scratch = super::super::tests::Scratch::new("capture");
        let mut capture = super::UnitCapture::new(&scratch.0, 2)
            .map_err(|fault| format!("{fault:#}"))
            .expect("capture files");
        capture.line("out").expect("write line");
        {
            let mut sink = super::Sink::Captured(&mut capture);
            super::say(&mut sink, "missing line").expect("say line");
        }
        let _handles = capture
            .stdio()
            .map_err(|fault| format!("{fault:#}"))
            .expect("capture stdio");
        let (stdout, stderr) = capture.into_paths();
        let mut bytes = Vec::new();
        assert!(super::replay_stream(&stdout, &mut bytes).is_ok());
        assert_eq!(bytes, b"out\nmissing line\n");
        let mut errors = Vec::new();
        assert!(super::replay_stream(&stderr, &mut errors).is_ok());
        assert!(errors.is_empty());
        assert!(super::replay_stream(Path::new("/no/such/capture"), &mut bytes).is_err());
        assert!(super::UnitCapture::new(Path::new("/no/such/capture-dir"), 0).is_err());
    }

    fn layer(id: &'static str) -> &'static Layer {
        Box::leak(Box::new(Layer {
            id: id.to_string(),
            enabled: true,
            tier: Some(0),
        }))
    }

    fn plan_with(units: Vec<Unit<'static>>) -> GatePlan<'static> {
        GatePlan {
            max_tier: 1,
            enabled: Vec::new(),
            above: Vec::new(),
            disabled: Vec::new(),
            only: Vec::new(),
            laws_on: false,
            crap_on: false,
            complexity_on: false,
            report: PathBuf::from("/tmp/rust-tops"),
            base: crate::steps::Base::unused(),
            tests: TestCommands {
                coverage_in_range: false,
                coverage: Vec::new(),
                unit: Vec::new(),
                integration: Vec::new(),
            },
            filters: Filters::default(),
            pins: Vec::new(),
            pin_warnings: Vec::new(),
            excuses: Vec::new(),
            units,
        }
    }

    fn one_unit(layer: &'static Layer, what: What) -> GatePlan<'static> {
        plan_with(vec![Unit {
            layer,
            what,
            refusal: None,
        }])
    }

    #[test]
    fn lane_helpers_require_chain_coverage_and_lane_b() {
        let coverage = layer("coverage");
        let lint = layer("static-lint");
        let chains = || What::Chains(Vec::new());
        assert!(super::has_coverage(&one_unit(coverage, chains())));
        assert!(!super::has_coverage(&one_unit(lint, chains())));
        assert!(!super::has_coverage(&one_unit(coverage, What::NotRun)));
        assert!(super::has_lane_b(&one_unit(lint, chains())));
        assert!(!super::has_lane_b(&one_unit(coverage, chains())));
        assert!(!super::has_lane_b(&one_unit(lint, What::NotRun)));
    }

    #[test]
    fn clear_junit_evidence_ignores_non_coverage_and_reports_remove_errors() {
        let scratch = super::super::tests::Scratch::new("junit-clear");
        let root = scratch.0.as_path();
        fs::create_dir_all(root.join(".config")).expect("mkdir .config");
        fs::write(
            root.join(".config/nextest.toml"),
            "[profile.ci.junit]\npath = \"junit.xml\"\n",
        )
        .expect("write nextest config");
        fs::create_dir_all(root.join("target/nextest/ci/junit.xml"))
            .expect("make junit path a dir");
        let coverage = layer("coverage");
        let lint = layer("static-lint");
        let coverage_plan = one_unit(coverage, What::Chains(Vec::new()));
        assert!(super::clear_junit_evidence(root, &coverage_plan).is_err());
        let lint_plan = one_unit(lint, What::Chains(Vec::new()));
        assert!(super::clear_junit_evidence(root, &lint_plan).is_ok());
    }
}
