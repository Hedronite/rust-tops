//! The plan of one gate run: which layers run, with which commands, and
//! which take another layer's run. Nothing here runs a layer.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::anyhow;

use super::Fault;
use crate::config::{self, TopsConfig};
use crate::exemptions::{self, Excuse};
use crate::facts::{Outcome, Run};
use crate::lock::{self, nearest, Row};
use crate::{credit, laws, steps, TOOL_LOCK};
use anyhow::Result;
use steps::{Base, Kind, MutationPlan, Step};

/// The pinned tools each layer needs, with the pin of each.
pub(crate) type LayerPins = Vec<(String, Vec<(&'static Row, String)>)>;

/// What a layer runs.
pub(crate) enum Plan {
    /// Each chain runs on its own. Inside a chain only a pass continues.
    Chains(Vec<Vec<Step>>),
    /// The diff, judged, then `cargo mutants` on a non-empty diff.
    Mutation(Box<MutationPlan>),
    /// The layer cannot run here: its note names the cause and fix.
    Refused(Box<Refusal>),
}

/// Why a layer cannot run here, and the outcome class it reports.
pub(crate) struct Refusal {
    pub(crate) outcome: Outcome,
    pub(crate) note: String,
}

/// The test commands of the enabled layers in range, which decide whether a
/// layer runs its own or takes another layer's run ([`credit`]). A layer
/// that is off or above the range has no command here, so nothing takes its
/// run.
pub(crate) struct TestCommands {
    pub(crate) coverage_in_range: bool,
    pub(crate) coverage: Vec<String>,
    pub(crate) unit: Vec<String>,
    pub(crate) integration: Vec<String>,
}

impl TestCommands {
    pub(crate) fn new(
        enabled: &[&config::Layer],
        dir: &Path,
        cfg: &TopsConfig,
        report: &Path,
        filters: &Filters,
    ) -> Self {
        let argv = |id: &str| {
            enabled
                .iter()
                .find(|layer| layer.id == id)
                .and_then(|layer| tool_plan(layer, report, filters, dir, cfg))
                .and_then(|plan| match plan {
                    Plan::Chains(chains) => chains
                        .into_iter()
                        .flatten()
                        .find(|step| step.kind == Kind::Tool),
                    Plan::Mutation(_) | Plan::Refused(_) => None,
                })
                .map(|step| step.argv)
                .unwrap_or_default()
        };
        Self {
            coverage_in_range: enabled.iter().any(|layer| layer.id == "coverage"),
            coverage: argv("coverage"),
            unit: argv("unit"),
            integration: argv("integration"),
        }
    }

    pub(crate) fn query<'a>(&'a self, layer: &'a str, runs: &[Run]) -> credit::Query<'a> {
        let outcome = |id: &str| {
            runs.iter()
                .find(|run| run.layer == id)
                .map(|run| match run.outcome {
                    Outcome::Passed => credit::Outcome::Passed,
                    Outcome::ToolMissing | Outcome::ToolMismatch => credit::Outcome::ToolMissing,
                    // A test run is never Vacuous; if one were, it is no pass.
                    Outcome::Failed | Outcome::Vacuous => credit::Outcome::Failed,
                })
        };
        credit::Query {
            layer,
            coverage_in_range: self.coverage_in_range,
            coverage_argv: &self.coverage,
            coverage_outcome: outcome("coverage"),
            unit_argv: &self.unit,
            integration_argv: &self.integration,
            unit_outcome: outcome("unit"),
        }
    }

    /// The layer whose run `layer` takes, or `None` when it runs its own.
    /// Credit from coverage is only possible in range, and from `unit` only
    /// out of it, so the range names the source.
    pub(crate) fn shared_from(&self, layer: &str) -> Option<&'static str> {
        if credit::runs_itself(&self.query(layer, &[])) {
            None
        } else if self.coverage_in_range {
            Some("coverage")
        } else {
            Some("unit")
        }
    }

    /// The run `layer` records once `from` has run: `from`'s command, and the
    /// outcome [`credit::recorded_outcome`] gives. A source that did not run
    /// is not a pass.
    pub(crate) fn take(&self, layer: &str, from: &str, runs: &[Run]) -> Run {
        let outcome = match credit::recorded_outcome(&self.query(layer, runs)) {
            Some(credit::Outcome::Passed) => Outcome::Passed,
            Some(credit::Outcome::ToolMissing) => Outcome::ToolMissing,
            Some(credit::Outcome::Failed) | None => Outcome::Failed,
        };
        let source = runs.iter().find(|run| run.layer == from);
        // A source that stopped on a pinned tool's version says so in the
        // words it used, not as a missing tool.
        let mismatch = source.filter(|run| run.outcome == Outcome::ToolMismatch);
        Run {
            layer: layer.to_string(),
            cmd: source.map(|run| run.cmd.clone()).unwrap_or_default(),
            step: source.map(|run| run.step.clone()).unwrap_or_default(),
            outcome: mismatch.map_or(outcome, |run| run.outcome),
            note: mismatch.and_then(|run| run.note.clone()),
        }
    }
}

/// The `[tools]` pins of the `rust-tops.lock` that applies to `dir`: its own, or
/// else the nearest one up to the workspace root. No lock file is no pins. A lock
/// that cannot be read, parsed or read as pins, or has no `[tools]` table, is
/// an error.
fn lock_pins(dir: &Path) -> Result<std::collections::BTreeMap<String, String>> {
    let at = nearest::inherited(dir, |at| std::fs::symlink_metadata(at.join(TOOL_LOCK)).ok())
        .map_or_else(|| dir.to_path_buf(), |(at, _)| at);
    Ok(lock::lock_file_pins(&at)?.unwrap_or_default())
}

pub(crate) fn tool(argv: &[&str]) -> Vec<Step> {
    vec![Step::tool(argv.iter().copied())]
}

/// The layers whose commands do not depend on where the report goes: each
/// is a list of chains of one tool step. `security-advisory` runs
/// `advisories`; `static-lint` runs the other kinds, so each kind runs once.
const TOOL_LAYERS: &[(&str, &[&[&str]])] = &[
    ("unit", &[&NEXTEST]),
    ("integration", &[&NEXTEST]),
    (
        "doc",
        &[&["cargo", "test", "--doc", "--workspace", "--all-features"]],
    ),
    (
        "security-advisory",
        &[&["cargo", "deny", "check", "advisories"]],
    ),
];

/// The name prefixes `property`, `acceptance`, `snapshot` and `compile-fail`
/// select tests by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Filters {
    pub(crate) property: String,
    pub(crate) acceptance: String,
    pub(crate) snapshot: String,
    pub(crate) compile_fail: String,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            property: "property".to_string(),
            acceptance: "acceptance".to_string(),
            snapshot: "snapshot".to_string(),
            compile_fail: "compile_fail".to_string(),
        }
    }
}

impl Filters {
    pub(crate) fn of(gates: &config::Gates) -> Self {
        Self {
            property: gates.test_filter("property"),
            acceptance: gates.test_filter("acceptance"),
            snapshot: gates.test_filter("snapshot"),
            compile_fail: gates.test_filter("compile-fail"),
        }
    }

    /// The prefix of `layer`, for the layers that select tests by name.
    pub(crate) fn for_layer(&self, layer: &str) -> Option<&str> {
        match layer {
            "property" => Some(&self.property),
            "acceptance" => Some(&self.acceptance),
            "snapshot" => Some(&self.snapshot),
            "compile-fail" => Some(&self.compile_fail),
            _ => None,
        }
    }
}

/// The shared nextest run, narrowed to the tests with a `::`-separated name
/// segment that starts with `filter` (HN-L2, a word of `[A-Za-z0-9_]`). The same rule reads the JUnit
/// report of a credited run, so credit equals running.
fn selected_tests(filter: &str) -> Vec<Step> {
    // `check` holds a filter to `[A-Za-z0-9_]+`, which is a regex literal.
    let expr = format!("test(/(^|::){filter}/)");
    let argv = NEXTEST.iter().map(|arg| (*arg).to_string()).chain([
        "--no-tests=fail".to_string(),
        "-E".to_string(),
        expr,
    ]);
    vec![Step::tool(argv)]
}

/// The test run `unit` and `integration` share.
const NEXTEST: [&str; 7] = [
    "cargo",
    "nextest",
    "run",
    "--workspace",
    "--all-features",
    "--profile",
    "ci",
];

/// `report` is [`laws::artifact_dir`]: the coverage LCOV, the CRAP report
/// and the mutation diff are written there. `base` is where the mutation
/// diff starts.
pub(crate) fn plan_for(
    layer: &config::Layer,
    dir: &Path,
    cfg: &TopsConfig,
    report: &Path,
    base: &Base,
    filters: &Filters,
) -> Option<Plan> {
    if layer.id == "mutation" {
        Some(Plan::Mutation(MutationPlan::new(report, base.clone())))
    } else if layer.id == "coverage" && cfg.gates.coverage.patch_line_min_pct.is_some() {
        Some(Plan::Chains(vec![steps::coverage_steps_with_patch(
            report, base,
        )]))
    } else {
        tool_plan(layer, report, filters, dir, cfg)
    }
}

/// The plan of every layer but `mutation`, which also needs a base.
fn tool_plan(
    layer: &config::Layer,
    report: &Path,
    filters: &Filters,
    dir: &Path,
    cfg: &TopsConfig,
) -> Option<Plan> {
    let id = layer.id.as_str();
    if let Some(plan) = deep_plan(id, dir, cfg) {
        return Some(plan);
    }
    match id {
        "coverage" => Some(Plan::Chains(vec![steps::coverage_steps(report)])),
        "static-lint" => Some(Plan::Chains(static_lint_chains(dir, cfg, report))),
        "property" | "acceptance" | "snapshot" | "compile-fail" => filters
            .for_layer(id)
            .map(|filter| Plan::Chains(vec![selected_tests(filter)])),
        _ => TOOL_LAYERS
            .iter()
            .find(|(layer_id, _)| *layer_id == id)
            .map(|(_, chains)| Plan::Chains(chains.iter().map(|argv| tool(argv)).collect())),
    }
}

const FUZZ_MANIFEST_NOTE: &str =
    "fuzz: `fuzz/Cargo.toml` is missing or a symlink; add a fuzz crate with a real \
     manifest or disable the fuzz layer";
const FUZZ_TARGETS_NOTE: &str =
    "fuzz: no fuzz targets under `fuzz/fuzz_targets/`; add a `fuzz_target!` target \
     or disable the fuzz layer";
const KANI_HARNESS_NOTE: &str = "formal-kani: no `#[kani::proof]` harness found in crate sources; \
     add a `#[kani::proof]` harness or disable the formal-kani layer";

/// The tier 3–5 runners with their own preflight, discovery and guard rules.
fn deep_plan(id: &str, dir: &Path, cfg: &TopsConfig) -> Option<Plan> {
    match id {
        "miri" => {
            let nightly = lock::nearest_lock(dir)
                .and_then(|path| fs::read_to_string(path).ok())
                .and_then(|text| lock::nightly_pin(&text).ok().flatten())
                .filter(|value| lock::valid_nightly(value))
                .unwrap_or_default();
            let toolchain = format!("+{nightly}");
            let hint = format!(
                "install the dated nightly and Miri: `rustup toolchain install {nightly} --component miri,rust-src`"
            );
            Some(Plan::Chains(vec![vec![
                Step::probe(
                    ["cargo", toolchain.as_str(), "miri", "--version"],
                    Some("miri "),
                    hint.as_str(),
                ),
                Step::command([
                    "cargo",
                    toolchain.as_str(),
                    "miri",
                    "test",
                    "--lib",
                    "--workspace",
                    "--all-features",
                ]),
            ]]))
        }
        "fuzz" => Some(fuzz_plan(dir, cfg)),
        "bench-callgrind" => Some(callgrind_plan_for(std::env::consts::OS)),
        "formal-kani" => Some(kani_plan(dir, cfg)),
        _ => None,
    }
}

/// The `[notes] nightly` of the lock that applies to `dir`, checked when Miri
/// or fuzz is enabled in range. Missing, undated or unreadable is a config
/// fault (exit 2) naming `[notes] nightly` and the fix.
fn nightly_checked(dir: &Path) -> Result<(), Fault> {
    let Some(path) = lock::nearest_lock(dir) else {
        return Err(Fault::config(anyhow!(
            "rust-tops.lock: [notes] nightly is missing; {}",
            lock::NIGHTLY_FIX
        )));
    };
    let text = fs::read_to_string(&path).map_err(|err| {
        Fault::config(anyhow!(
            "{}: read: {err}; {}",
            path.display(),
            lock::NIGHTLY_FIX
        ))
    })?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("rust-tops.lock");
    match lock::nightly_pin(&text) {
        Ok(Some(value)) if lock::valid_nightly(&value) => Ok(()),
        Ok(value) => Err(Fault::config(anyhow!(
            "{}",
            lock::nightly_problem(name, value.as_deref())
        ))),
        Err(err) => Err(Fault::config(anyhow!(
            "{}: {err:#}; {}",
            path.display(),
            lock::NIGHTLY_FIX
        ))),
    }
}

/// Deep-layer config rules: fuzz honours only `libfuzzer`, and Miri/fuzz need
/// a dated `[notes] nightly` in range.
fn deep_validate(enabled: &[&config::Layer], dir: &Path, cfg: &TopsConfig) -> Result<(), Fault> {
    if enabled.iter().any(|layer| layer.id == "fuzz") {
        let engine = cfg.gates.fuzz_engine();
        if engine != "libfuzzer" {
            return Err(Fault::config(anyhow!(
                "gates.fuzz.engine `{engine}` is not supported; only `libfuzzer` is implemented \
                 (set gates.fuzz.engine: libfuzzer or disable the fuzz layer)"
            )));
        }
    }
    if enabled
        .iter()
        .any(|layer| matches!(layer.id.as_str(), "miri" | "fuzz"))
    {
        nightly_checked(dir)?;
    }
    Ok(())
}

/// The sorted, deduplicated fuzz target names under `fuzz/fuzz_targets/`.
struct FuzzTargets(Vec<String>);

fn fuzz_targets(dir: &Path) -> FuzzTargets {
    let Ok(entries) = fs::read_dir(dir.join("fuzz/fuzz_targets")) else {
        return FuzzTargets(Vec::new());
    };
    let names = entries.flatten().filter_map(|entry| {
        let path = entry.path();
        let kind = entry.file_type().ok()?;
        let stem = path.file_stem()?.to_str()?;
        (kind.is_file() && path.extension()? == "rs").then(|| stem.to_string())
    });
    FuzzTargets(names.collect::<BTreeSet<_>>().into_iter().collect())
}

/// The fuzz layer: refuse a missing or symlinked manifest or an empty target
/// list (a layer failure, never vacuous), else bounded runs per target.
fn fuzz_plan(dir: &Path, cfg: &TopsConfig) -> Plan {
    let manifest = dir.join("fuzz").join("Cargo.toml");
    let regular = fs::symlink_metadata(&manifest).is_ok_and(|meta| meta.file_type().is_file());
    if !regular {
        return Plan::Refused(Box::new(Refusal {
            outcome: Outcome::Failed,
            note: FUZZ_MANIFEST_NOTE.to_string(),
        }));
    }
    let targets = fuzz_targets(dir).0;
    if targets.is_empty() {
        return Plan::Refused(Box::new(Refusal {
            outcome: Outcome::Failed,
            note: FUZZ_TARGETS_NOTE.to_string(),
        }));
    }
    let nightly = lock::nearest_lock(dir)
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| lock::nightly_pin(&text).ok().flatten())
        .filter(|value| lock::valid_nightly(value))
        .unwrap_or_default();
    let toolchain = format!("+{nightly}");
    let hint = format!("install nightly {nightly} and cargo-fuzz 0.13.2");
    let budget = format!("-max_total_time={}", cfg.gates.fuzz_pr_smoke_seconds());
    let mut steps = vec![Step::probe(
        ["cargo", toolchain.as_str(), "fuzz", "--version"],
        None,
        hint.as_str(),
    )];
    for target in &targets {
        steps.push(Step::tool([
            "cargo",
            toolchain.as_str(),
            "fuzz",
            "run",
            target.as_str(),
            "--",
            budget.as_str(),
        ]));
    }
    Plan::Chains(vec![steps])
}

/// Callgrind is Linux/Valgrind-only: on any other host the layer stops as a
/// missing tool with the platform and install hint; it never falls back.
fn callgrind_plan_for(os: &str) -> Plan {
    if os == "linux" {
        return Plan::Chains(vec![vec![
            Step::probe(
                ["valgrind", "--version"],
                None,
                "bench-callgrind needs Linux and valgrind: `sudo apt-get install -y --no-install-recommends valgrind`",
            ),
            Step::tool(["cargo", "bench", "--workspace", "--bench", "hot"]),
        ]]);
    }
    Plan::Refused(Box::new(Refusal {
        outcome: Outcome::ToolMissing,
        note: format!(
            "bench-callgrind needs Linux and valgrind; this host is {os} \
             (run on Linux CI with `sudo apt-get install -y --no-install-recommends valgrind`)"
        ),
    }))
}

/// Kani needs at least one `#[kani::proof]` harness in crate sources,
/// including `#[cfg(kani)]` modules; a zero-harness exit 0 is never a proof.
fn kani_plan(dir: &Path, cfg: &TopsConfig) -> Plan {
    if !has_kani_proof(dir) {
        return Plan::Refused(Box::new(Refusal {
            outcome: Outcome::Failed,
            note: KANI_HARNESS_NOTE.to_string(),
        }));
    }
    let bound = cfg.gates.formal_unwind_bound().to_string();
    Plan::Chains(vec![vec![Step::tool([
        "cargo",
        "kani",
        "-p",
        cfg.crate_.name.as_str(),
        "--default-unwind",
        bound.as_str(),
    ])]])
}

/// Whether a regular `.rs` source under `dir` (not a symlink, not an excluded
/// tree) holds a `#[kani::proof]` attribute.
fn has_kani_proof(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let Ok(kind) = entry.file_type() else {
            return false;
        };
        let path = entry.path();
        if kind.is_dir() {
            let excluded = matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some(
                    "target" | ".git" | "tests" | "benches" | "examples" | "fuzz" | "node_modules"
                )
            );
            if excluded {
                return false;
            }
            return has_kani_proof(&path);
        }
        if !kind.is_file() {
            return false;
        }
        if path.extension().is_none_or(|ext| ext != "rs") {
            return false;
        }
        fs::read_to_string(&path).is_ok_and(|text| text.contains("#[kani::proof"))
    })
}

fn static_lint_chains(dir: &Path, cfg: &TopsConfig, report: &Path) -> Vec<Vec<Step>> {
    let fmt = tool(&["cargo", "fmt", "--all", "--", "--check"]);
    let clippy = clippy_chain(dir, cfg, report);
    let deny = tool(&["cargo", "deny", "check", "bans", "licenses", "sources"]);
    vec![fmt, clippy, deny]
}

fn clippy_chain(dir: &Path, cfg: &TopsConfig, report: &Path) -> Vec<Step> {
    if crate::lint_ratchet::use_cap_lints_warn(cfg, dir) {
        let stream = report.join(crate::lint_ratchet::CLIPPY_STREAM);
        let parent = stream
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| report.display().to_string());
        let shell = format!(
            "mkdir -p '{parent}' && cargo clippy --workspace --all-targets --all-features \
             --message-format=json -- --cap-lints warn > '{}' 2>&1; status=$?; cat '{}'; \
             exit $status",
            stream.display(),
            stream.display()
        );
        vec![
            Step::tool(["cargo", "clippy", "--version"]),
            Step::command(["sh", "-c", shell.as_str()]),
        ]
    } else {
        tool(&[
            "cargo",
            "clippy",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--",
            "-D",
            "warnings",
        ])
    }
}

/// What one enabled layer does in this gate.
pub(crate) enum What {
    /// Each chain runs on its own.
    Chains(Vec<Vec<Step>>),
    /// The diff, judged, then `cargo mutants` on a non-empty diff.
    Mutation(Box<MutationPlan>),
    /// No command of its own: it takes the run of the named layer.
    Shared(&'static str),
    /// Enabled, in range, and no command is mapped: a skip is never a pass.
    NotRun,
}

/// One enabled layer in range, other than `laws`, and what it does.
pub(crate) struct Unit<'a> {
    pub(crate) layer: &'a config::Layer,
    pub(crate) what: What,
    /// The layer cannot run here: its outcome and note.
    pub(crate) refusal: Option<Box<Refusal>>,
}

/// Everything a gate decides before it runs a command.
pub(crate) struct GatePlan<'a> {
    pub(crate) max_tier: u8,
    /// Enabled layers at or below the max tier, in `rust-tops.yaml` order.
    pub(crate) enabled: Vec<&'a config::Layer>,
    /// Enabled layers above the max tier: named, never judged.
    pub(crate) above: Vec<&'a str>,
    /// Layers turned off: named, never run.
    pub(crate) disabled: Vec<&'a str>,
    /// The `--only` layers selected, normalized to `rust-tops.yaml` order;
    /// empty when the run selects every enabled layer in range.
    pub(crate) only: Vec<String>,
    pub(crate) laws_on: bool,
    /// The `crap` layer is enabled and runs in-process.
    pub(crate) crap_on: bool,
    /// The coverage LCOV, CRAP report, mutation diff, laws report and
    /// `report.json` live here, as an absolute path.
    pub(crate) report: PathBuf,
    /// The base the mutation or patch diff starts from.
    pub(crate) base: Base,
    pub(crate) tests: TestCommands,
    /// The name prefixes of `property`, `acceptance`, `snapshot` and
    /// `compile-fail`.
    pub(crate) filters: Filters,
    /// The pinned tools each running layer needs, asked before the layer's
    /// commands run. A layer with none is absent.
    pub(crate) pins: LayerPins,
    /// What to say about keys of the lock that nothing will check.
    pub(crate) pin_warnings: Vec<String>,
    /// The live records that excuse a selecting layer a missing test.
    pub(crate) excuses: Vec<Excuse>,
    pub(crate) units: Vec<Unit<'a>>,
}

impl GatePlan<'_> {
    /// The pinned tools `layer` needs, as the argv that asks each for its
    /// version, once per argv.
    pub(crate) fn asked(&self, layer: &str) -> Vec<Vec<String>> {
        let mut asked: Vec<Vec<String>> = Vec::new();
        for (row, _) in self.pins_of(layer) {
            let argv: Vec<String> = row.argv.iter().map(|word| (*word).to_string()).collect();
            if !asked.contains(&argv) {
                asked.push(argv);
            }
        }
        asked
    }

    /// The pinned tools `layer` needs, each with its pin.
    pub(crate) fn pins_of(&self, layer: &str) -> &[(&'static Row, String)] {
        self.pins
            .iter()
            .find(|(id, _)| id == layer)
            .map_or(&[], |(_, pins)| pins.as_slice())
    }

    /// The commands of `layer` as argv lists, in the order they run.
    pub(crate) fn argv_of(&self, layer: &str) -> Vec<Vec<String>> {
        let Some(unit) = self.units.iter().find(|unit| unit.layer.id == layer) else {
            return Vec::new();
        };
        match &unit.what {
            What::Chains(chains) => self
                .asked(layer)
                .into_iter()
                .chain(chains.iter().flatten().map(|step| step.argv.clone()))
                .collect(),
            What::Mutation(plan) => self
                .asked(layer)
                .into_iter()
                .chain([plan.diff.argv.clone(), plan.mutants.argv.clone()])
                .collect(),
            What::Shared(from) => self.argv_of(from),
            What::NotRun => Vec::new(),
        }
    }
}

/// Enabled layers at or below `max_tier`, in `rust-tops.yaml` order.
fn in_range(cfg: &TopsConfig, max_tier: u8) -> Vec<&config::Layer> {
    cfg.layers
        .iter()
        .filter(|l| l.enabled && crate::tiers::tier_for(l) <= max_tier)
        .collect()
}

/// The distinct ids of an `--only` request, in the order given.
fn wanted_ids(only: &[String]) -> Vec<&str> {
    let mut ids: Vec<&str> = Vec::new();
    for id in only {
        if !ids.contains(&id.as_str()) {
            ids.push(id.as_str());
        }
    }
    ids
}

/// Refuse an `--only` id that is unknown, disabled, or above `max_tier`.
fn check_only(cfg: &TopsConfig, id: &str, max_tier: u8) -> Result<(), Fault> {
    let Some(layer) = cfg.layers.iter().find(|layer| layer.id == id) else {
        let available: Vec<&str> = cfg.layers.iter().map(|layer| layer.id.as_str()).collect();
        return Err(Fault::config(anyhow!(
            "unknown layer `{id}` in --only; available layers: {}",
            available.join(", ")
        )));
    };
    if !layer.enabled {
        return Err(Fault::config(anyhow!(
            "layer `{id}` is disabled (enabled: false) in rust-tops.yaml; cannot select it with --only"
        )));
    }
    let tier = crate::tiers::tier_for(layer);
    if tier > max_tier {
        return Err(Fault::config(anyhow!(
            "layer `{id}` is at tier {tier}, above --max-tier {max_tier}; cannot select it with --only"
        )));
    }
    Ok(())
}

/// Refuse `--only crap` without `coverage`: `cargo crap` reads the LCOV that
/// only the coverage layer writes.
fn check_crap_needs_coverage(wanted: &[&str]) -> Result<(), Fault> {
    if wanted.contains(&"crap") && !wanted.contains(&"coverage") {
        return Err(Fault::config(anyhow!(
            "--only crap requires coverage: crap reads lcov.info from coverage; include coverage or run without --only"
        )));
    }
    Ok(())
}

/// The layers an `--only` request selects, validated and in `rust-tops.yaml`
/// order.
fn only_in_range<'a>(
    cfg: &'a TopsConfig,
    only: &[String],
    max_tier: u8,
) -> Result<Vec<&'a config::Layer>, Fault> {
    let wanted = wanted_ids(only);
    wanted
        .iter()
        .try_for_each(|id| check_only(cfg, id, max_tier))?;
    check_crap_needs_coverage(&wanted)?;
    Ok(cfg
        .layers
        .iter()
        .filter(|layer| wanted.contains(&layer.id.as_str()))
        .collect())
}

/// The layers a gate run selects: `--only` when given, else every enabled
/// layer at or below `max_tier`.
fn selected<'a>(
    cfg: &'a TopsConfig,
    max_tier: u8,
    only: &[String],
) -> Result<Vec<&'a config::Layer>, Fault> {
    if !only.is_empty() {
        return only_in_range(cfg, only, max_tier);
    }
    let enabled = in_range(cfg, max_tier);
    if enabled.is_empty() {
        return Err(Fault::config(anyhow!(
            "no enabled layers at or below tier {max_tier}"
        )));
    }
    Ok(enabled)
}

/// The ids of the layers `keep` selects.
fn ids(cfg: &TopsConfig, keep: impl Fn(&config::Layer) -> bool) -> Vec<&str> {
    cfg.layers
        .iter()
        .filter(|layer| keep(layer))
        .map(|layer| layer.id.as_str())
        .collect()
}

/// The report directory as an absolute path. The laws report, the mutation
/// diff, the LCOV and the CRAP report share it, a nonempty `CARGO_TARGET_DIR`
/// moves it, and steps run with `dir` as the working directory, so it must
/// not be relative to the caller's.
fn report_dir(dir: &Path) -> Result<PathBuf, Fault> {
    let report = std::path::absolute(laws::artifact_dir(dir)).map_err(|err| {
        Fault::env(
            anyhow::Error::new(err).context(format!("resolve the report dir of {}", dir.display())),
        )
    })?;
    if laws::metadata_unavailable(dir) {
        return Err(Fault::env(anyhow!(
            "cargo metadata is unavailable for {}: no target directory to report into",
            dir.display()
        )));
    }
    Ok(report)
}

/// The diff base, looked up when a mutation layer is in range or a patch
/// floor is configured.
fn base_for(
    enabled: &[&config::Layer],
    dir: &Path,
    flag: Option<&str>,
    key: Option<&str>,
    cfg: &TopsConfig,
) -> Base {
    if cfg.gates.coverage.patch_line_min_pct.is_some()
        || enabled.iter().any(|layer| layer.id == "mutation")
    {
        steps::resolve_base(dir, flag, key)
    } else {
        Base::unused()
    }
}

/// What each enabled layer other than `laws` does.
#[expect(
    clippy::too_many_arguments,
    reason = "units_of carries every plan input needed to classify enabled layers"
)]
fn units_of<'a>(
    enabled: &[&'a config::Layer],
    dir: &Path,
    cfg: &'a TopsConfig,
    tests: &TestCommands,
    report: &Path,
    base: &Base,
    filters: &Filters,
) -> Vec<Unit<'a>> {
    enabled
        .iter()
        .copied()
        .filter(|layer| layer.id != "laws" && layer.id != "crap")
        .map(|layer| {
            let plan = plan_for(layer, dir, cfg, report, base, filters);
            let (plan, refusal) = match plan {
                Some(Plan::Refused(refusal)) => (None, Some(refusal)),
                other => (other, None),
            };
            Unit {
                layer,
                what: unit_what(layer, tests, plan),
                refusal,
            }
        })
        .collect()
}

/// What one enabled layer does: take another run, run a plan, stop with a
/// note, or fail closed as NotRun.
fn unit_what(layer: &config::Layer, tests: &TestCommands, plan: Option<Plan>) -> What {
    match (tests.shared_from(&layer.id), plan) {
        (Some(from), _) => What::Shared(from),
        (None, Some(Plan::Chains(chains))) => What::Chains(chains),
        (None, Some(Plan::Mutation(plan))) => What::Mutation(plan),
        (None, Some(Plan::Refused(_)) | None) => What::NotRun,
    }
}

/// The pinned tools each unit that runs a command needs, and the warnings
/// about the lock's keys that nothing will check. The lock is read only when
/// some such layer needs a tool; one that cannot be read is a
/// [`Fault::config`].
fn pins_of_units(dir: &Path, units: &[Unit<'_>]) -> Result<(LayerPins, Vec<String>), Fault> {
    let running: Vec<&str> = units
        .iter()
        .filter(|unit| matches!(unit.what, What::Chains(_) | What::Mutation(_)))
        .map(|unit| unit.layer.id.as_str())
        .filter(|id| !lock::tools_for([*id]).is_empty())
        .collect();
    if running.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let pins = lock_pins(dir).map_err(Fault::config)?;
    let warnings = lock::pin_warnings(&pins, &lock::tools_for(running.iter().copied()));
    let layers = running
        .into_iter()
        .map(|id| (id.to_string(), lock::pins_for([id], &pins)))
        .filter(|(_, needed)| !needed.is_empty())
        .collect();
    Ok((layers, warnings))
}

/// The plan for `cfg` at `max_tier`. `base` is the `--base` flag; with a
/// mutation layer in range it and `gates.base_ref` decide where the diff
/// starts. A config the gate cannot plan from is
/// a [`Fault::config`]; a project whose Cargo metadata cannot be read, or
/// whose report directory cannot be resolved, is a [`Fault::env`].
pub(crate) fn build<'a>(
    dir: &Path,
    cfg: &'a TopsConfig,
    max_tier: u8,
    base_flag: Option<&str>,
    only: &[String],
) -> Result<GatePlan<'a>, Fault> {
    let enabled = selected(cfg, max_tier, only)?;
    deep_validate(&enabled, dir, cfg)?;
    let only_ids = if only.is_empty() {
        Vec::new()
    } else {
        enabled.iter().map(|layer| layer.id.clone()).collect()
    };
    let report = report_dir(dir)?;
    let filters = Filters::of(&cfg.gates);
    let tests = TestCommands::new(&enabled, dir, cfg, &report, &filters);
    let base = base_for(&enabled, dir, base_flag, cfg.gates.base_ref.as_deref(), cfg);
    let units = units_of(&enabled, dir, cfg, &tests, &report, &base, &filters);
    let (pins, pin_warnings) = pins_of_units(dir, &units)?;
    Ok(GatePlan {
        max_tier,
        laws_on: enabled.iter().any(|l| l.id == "laws"),
        crap_on: enabled.iter().any(|l| l.id == "crap"),
        // Enabled layers above the range are not judged, so they cannot
        // fail the gate. The run names them.
        above: ids(cfg, |l| l.enabled && crate::tiers::tier_for(l) > max_tier),
        // A layer turned off still shows in the run: it is not run, not omitted.
        disabled: ids(cfg, |l| !l.enabled),
        only: only_ids,
        units,
        enabled,
        report,
        base,
        tests,
        filters,
        pins,
        pin_warnings,
        excuses: exemptions::excuses(
            exemptions::presence_records(&cfg.protocol.version, cfg.exemptions.as_ref()),
            &exemptions::today(),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        base_for, pins_of_units, plan_for, Filters, GatePlan, Plan, TestCommands, Unit, What,
    };
    use crate::config::Layer;
    use crate::steps::{Base, BaseSource};
    use std::path::Path;
    use std::path::PathBuf;
    use std::process::Command;

    fn layer(id: &str) -> Layer {
        serde_saphyr::from_str(&format!(
            "{{ id: {id}, enabled: true, tier: 0, runner: x }}"
        ))
        .expect("layer")
    }

    fn ratchet_cfg() -> crate::config::TopsConfig {
        crate::config::TopsConfig {
            protocol: crate::config::Protocol {
                id: "rust-tops".into(),
                version: "2.0.0".into(),
            },
            enforce: Some(crate::config::Enforce::Ratchet),
            advisory: None,
            baseline: None,
            crate_: crate::config::Crate {
                name: "x".into(),
                class: "library-core".into(),
                hot_paths: Vec::new(),
            },
            layers: Vec::new(),
            gates: crate::config::Gates {
                coverage: crate::config::CoverageGate {
                    line_min_pct: None,
                    region_min_pct: None,
                    per_file_line_min_pct: None,
                    exclude_globs: None,
                    patch_line_min_pct: None,
                },
                crap: crate::config::CrapGate { threshold: None },
                mutation: crate::config::MutationGate {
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
            },
            density: serde_json::json!({}),
            performance: None,
            agent: None,
            exemptions: None,
        }
    }

    #[test]
    fn the_ratchet_clippy_step_is_posix_sh() {
        let scratch = super::super::tests::Scratch::new("posix-clippy");
        let report = scratch.0.join("target/rust-tops");
        let chains = super::clippy_chain(&scratch.0, &ratchet_cfg(), &report);
        let script = chains
            .last()
            .and_then(|step| step.argv.last())
            .expect("the clippy step has a script");
        for bashism in ["PIPESTATUS", "pipefail", "[[", "set -o"] {
            assert!(!script.contains(bashism), "{bashism} in {script}");
        }
        assert!(script.contains("--cap-lints warn"), "{script}");
        if std::process::Command::new("sh")
            .args(["-c", "command -v dash"])
            .output()
            .is_ok_and(|out| out.status.success())
        {
            let parsed = std::process::Command::new("dash")
                .args(["-n", "-c", script])
                .output()
                .expect("dash");
            assert!(parsed.status.success(), "{script}");
        }
    }

    #[test]
    fn the_base_is_looked_up_only_with_a_mutation_layer_in_range() {
        let scratch = super::super::tests::Scratch::new("base-for");
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .current_dir(&scratch.0)
                .output()
                .expect("spawn git");
            assert!(out.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let mutation = layer("mutation");
        let unit = layer("unit");
        let found = Base::Found {
            source: BaseSource::Flag,
            name: "HEAD".to_string(),
        };
        assert_eq!(
            base_for(&[&mutation], &scratch.0, Some("HEAD"), None, &ratchet_cfg()),
            found
        );
        assert_eq!(
            base_for(
                &[&unit, &mutation],
                &scratch.0,
                Some("HEAD"),
                None,
                &ratchet_cfg()
            ),
            found
        );
        assert_eq!(
            base_for(&[&unit], &scratch.0, Some("HEAD"), None, &ratchet_cfg()),
            Base::unused()
        );
        assert_eq!(
            base_for(&[], &scratch.0, Some("HEAD"), None, &ratchet_cfg()),
            Base::unused()
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "selecting layer filters share one plan assertion table"
    )]
    fn the_selecting_layers_run_only_tests_with_a_name_prefix() {
        let filters = Filters {
            property: "prop_".to_string(),
            acceptance: "journey_9".to_string(),
            snapshot: "snap_".to_string(),
            compile_fail: "cf_".to_string(),
        };
        let shared = ["cargo", "nextest", "run", "--workspace", "--all-features"]
            .into_iter()
            .chain(["--profile", "ci", "--no-tests=fail", "-E"]);
        for (id, expr) in [
            ("property", "test(/(^|::)prop_/)"),
            ("acceptance", "test(/(^|::)journey_9/)"),
            ("snapshot", "test(/(^|::)snap_/)"),
            ("compile-fail", "test(/(^|::)cf_/)"),
        ] {
            let Some(Plan::Chains(chains)) = plan_for(
                &layer(id),
                Path::new("."),
                &crate::config::TopsConfig {
                    protocol: crate::config::Protocol {
                        id: "rust-tops".into(),
                        version: "2.0.0".into(),
                    },
                    enforce: None,
                    advisory: None,
                    baseline: None,
                    crate_: crate::config::Crate {
                        name: "x".into(),
                        class: "library-core".into(),
                        hot_paths: Vec::new(),
                    },
                    layers: Vec::new(),
                    gates: crate::config::Gates {
                        coverage: crate::config::CoverageGate {
                            line_min_pct: None,
                            region_min_pct: None,
                            per_file_line_min_pct: None,
                            exclude_globs: None,
                            patch_line_min_pct: None,
                        },
                        crap: crate::config::CrapGate { threshold: None },
                        mutation: crate::config::MutationGate {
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
                    },
                    density: serde_json::json!({}),
                    performance: None,
                    agent: None,
                    exemptions: None,
                },
                &PathBuf::new(),
                &Base::unused(),
                &filters,
            ) else {
                unreachable!("{id} has no plan");
            };
            let argv: Vec<String> = chains
                .into_iter()
                .flatten()
                .flat_map(|step| step.argv)
                .collect();
            let want: Vec<String> = shared.clone().chain([expr]).map(str::to_string).collect();
            assert_eq!(argv, want, "{id}");
        }
    }

    #[test]
    fn only_the_four_selecting_layers_have_a_filter() {
        let filters = Filters::default();
        assert_eq!(filters.for_layer("property"), Some("property"));
        assert_eq!(filters.for_layer("acceptance"), Some("acceptance"));
        assert_eq!(filters.for_layer("snapshot"), Some("snapshot"));
        assert_eq!(filters.for_layer("compile-fail"), Some("compile_fail"));
        assert_eq!(filters.for_layer("unit"), None);
        assert_eq!(filters.for_layer("integration"), None);
    }

    fn only_cfg() -> crate::config::TopsConfig {
        serde_saphyr::from_str(
            r#"
protocol: {id: rust-tops, version: "2.0.0"}
crate: {name: demo, class: library-core}
goals: {tests: "x", errors: "x", invariants: "x", performance: "x"}
layers:
  - {id: coverage, enabled: true, tier: 0, runner: x}
  - {id: static-lint, enabled: true, tier: 0, runner: x}
  - {id: unit, enabled: true, tier: 0, runner: x}
  - {id: crap, enabled: true, tier: 0, runner: x}
  - {id: fuzz, enabled: false, tier: 3, runner: x}
  - {id: formal-kani, enabled: true, tier: 4, runner: x}
gates: {coverage: {}, crap: {}, mutation: {unexplained_survivors_max: 0}}
density: {}
"#,
        )
        .expect("cfg")
    }

    fn selected_ids(cfg: &crate::config::TopsConfig, only: &[&str]) -> Vec<String> {
        let requested: Vec<String> = only.iter().map(|id| (*id).to_string()).collect();
        super::selected(cfg, 1, &requested)
            .ok()
            .expect("selected")
            .into_iter()
            .map(|layer| layer.id.clone())
            .collect()
    }

    #[test]
    fn only_deduplicates_and_normalizes_to_config_order() {
        let cfg = only_cfg();
        assert_eq!(
            selected_ids(&cfg, &["crap", "coverage", "crap"]),
            ["coverage", "crap"]
        );
        assert_eq!(
            selected_ids(&cfg, &["unit", "static-lint", "unit"]),
            ["static-lint", "unit"]
        );
        assert_eq!(
            selected_ids(&cfg, &[]),
            ["coverage", "static-lint", "unit", "crap"]
        );
        assert_eq!(
            super::selected(&cfg, 4, &["formal-kani".to_string()])
                .ok()
                .expect("in range")
                .iter()
                .map(|layer| layer.id.as_str())
                .collect::<Vec<_>>(),
            ["formal-kani"]
        );
    }

    #[test]
    fn only_refuses_unknown_disabled_above_tier_and_crap_alone() {
        let cfg = only_cfg();
        let fault = |only: &[&str]| {
            let requested: Vec<String> = only.iter().map(|id| (*id).to_string()).collect();
            match super::selected(&cfg, 1, &requested) {
                Err(fault) => fault,
                Ok(_) => unreachable!("expected config fault"),
            }
        };
        let unknown = fault(&["bogus"]);
        assert!(unknown.config);
        let msg = format!("{:#}", unknown.error);
        assert!(msg.contains("unknown layer `bogus`"), "{msg}");
        assert!(msg.contains("coverage, static-lint, unit, crap"), "{msg}");
        let disabled = format!("{:#}", fault(&["fuzz"]).error);
        assert!(disabled.contains("layer `fuzz` is disabled"), "{disabled}");
        let above = format!("{:#}", fault(&["formal-kani"]).error);
        assert!(
            above.contains("layer `formal-kani` is at tier 4, above --max-tier 1"),
            "{above}"
        );
        let crap = format!("{:#}", fault(&["crap"]).error);
        assert!(
            crap.contains(
                "crap reads lcov.info from coverage; include coverage or run without --only"
            ),
            "{crap}"
        );
    }

    #[test]
    fn a_layer_with_no_unit_in_the_plan_has_no_commands() {
        let plan = GatePlan {
            max_tier: 0,
            enabled: Vec::new(),
            above: Vec::new(),
            disabled: Vec::new(),
            only: Vec::new(),
            laws_on: false,
            crap_on: false,
            report: PathBuf::new(),
            base: Base::unused(),
            tests: TestCommands {
                coverage_in_range: false,
                coverage: Vec::new(),
                unit: Vec::new(),
                integration: Vec::new(),
            },
            filters: super::Filters::default(),
            pins: Vec::new(),
            pin_warnings: Vec::new(),
            excuses: Vec::new(),
            units: Vec::new(),
        };
        assert!(plan.argv_of("static-lint").is_empty());
    }

    #[test]
    fn the_lock_is_read_only_when_a_running_layer_needs_a_pinned_tool() {
        let dir = crate::scratch::Scratch::temp(&format!(
            "cargo-tops-plan-lock-{:?}",
            std::thread::current().id()
        ))
        .expect("scratch");
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("rust-tops.lock"), "[tools\n").expect("write lock");
        // No tool of a layer that needs none, and a layer that runs nothing,
        // read nothing: a lock that does not parse is not in the way.
        let miri = layer("miri");
        let none = vec![Unit {
            layer: &miri,
            what: What::NotRun,
            refusal: None,
        }];
        assert!(pins_of_units(&dir, &none)
            .is_ok_and(|(pins, warnings)| pins.is_empty() && warnings.is_empty()));
        // A running layer that needs a pinned tool reads it.
        let lint = layer("static-lint");
        let some = vec![Unit {
            layer: &lint,
            what: What::Chains(Vec::new()),
            refusal: None,
        }];
        assert!(pins_of_units(&dir, &some).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn callgrind_runs_only_on_linux_and_stops_with_a_hint_elsewhere() {
        assert!(matches!(
            super::callgrind_plan_for("linux"),
            Plan::Chains(chains) if chains.len() == 1
        ));
        let Plan::Refused(refusal) = super::callgrind_plan_for("macos") else {
            unreachable!("macos is not linux");
        };
        assert_eq!(refusal.outcome, crate::facts::Outcome::ToolMissing);
        let note = &refusal.note;
        assert!(
            note.contains("Linux") && note.contains("valgrind"),
            "{note}"
        );
        assert!(note.contains("macos"), "{note}");
    }
}
