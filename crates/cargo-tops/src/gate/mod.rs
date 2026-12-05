//! `cargo tops gate`: plan, execute, judge, report.
//!
//! - [`plan`] decides which layers run and with what, and runs nothing.
//! - [`execute`] runs the commands and times them.
//! - [`judge`] turns the runs, the floors and the laws into problems.
//! - [`report`] prints the summary, writes `report.json` and picks the exit
//!   code.
//!
//! Exit codes: 0 pass; 1 the gate ran and failed (a dry run included, and an
//! expired exemption); 2 the config or the request cannot be gated
//! (`rust-tops.yaml` missing or failing check, `rust-tops.lock` unreadable,
//! no enabled layer at or below `--max-tier`); 3 the environment (a required
//! tool or `cargo metadata` is missing, a pinned tool prints another version
//! than its pin in `rust-tops.lock`, or `report.json` cannot be written).
//! Where more than one applies, 2 wins over 3, and 3 over 1; every problem is
//! still listed in the report.
use std::path::Path;
use std::process::ExitCode;

use crate::config::TopsConfig;
use crate::laws;

pub(crate) mod execute;
pub(crate) mod judge;
pub(crate) mod plan;
pub(crate) mod report;

/// Whether the gate runs its commands or only lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Run,
    DryRun,
}

impl From<bool> for Mode {
    /// `true` is `--dry-run`.
    fn from(dry_run: bool) -> Self {
        if dry_run {
            Self::DryRun
        } else {
            Self::Run
        }
    }
}

/// What `gate` was asked for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    pub(crate) max_tier: u8,
    pub(crate) mode: Mode,
}

/// Why a gate could not reach a verdict from its commands.
pub(crate) struct Fault {
    /// `true` for the config (exit 2), `false` for the environment (exit 3).
    pub(crate) config: bool,
    pub(crate) error: anyhow::Error,
}

impl Fault {
    pub(crate) fn config(error: anyhow::Error) -> Self {
        Self {
            config: true,
            error,
        }
    }

    pub(crate) fn env(error: anyhow::Error) -> Self {
        Self {
            config: false,
            error,
        }
    }
}

/// Run the gate for `cfg` under `dir`: always writes `report.json`.
/// `base_flag` is `--base`, the first source of the mutation base.
pub(crate) fn run(
    dir: &Path,
    cfg: &TopsConfig,
    opts: Options,
    base_flag: Option<&str>,
) -> ExitCode {
    // A gate resolves `cargo metadata` afresh, once per project.
    laws::begin_gate();
    let plan = match plan::build(dir, cfg, opts.max_tier, base_flag) {
        Ok(plan) => plan,
        Err(fault) => return report::fault(dir, Some(cfg), opts, None, &fault),
    };
    // A report from an earlier gate must never read as this one's.
    report::clear(&plan.report);
    println!(
        "rust-tops gate: {} ({}) max-tier={}",
        cfg.crate_.name, cfg.crate_.class, opts.max_tier
    );
    carry_out(dir, cfg, &plan, opts)
        .unwrap_or_else(|fault| report::fault(dir, Some(cfg), opts, Some(&plan), &fault))
}

/// Run the plan's commands, judge what ran and write the report.
fn carry_out(
    dir: &Path,
    cfg: &TopsConfig,
    plan: &plan::GatePlan<'_>,
    opts: Options,
) -> Result<ExitCode, Fault> {
    report::announce_skipped(plan);
    drop_old_coverage(plan, opts.mode)?;
    let done = execute::run(dir, plan, opts.mode)?;
    let judged = judge::judge(dir, cfg, plan, &done, opts.mode)?;
    Ok(report::finish(dir, cfg, opts, plan, &done, &judged))
}

/// Before any command, a run with a coverage or crap layer removes the
/// coverage files an earlier gate left ([`crate::steps::clear_coverage`]), even
/// when a pinned tool then stops the layer. A dry run removes nothing.
fn drop_old_coverage(plan: &plan::GatePlan<'_>, mode: Mode) -> Result<(), Fault> {
    let used = plan
        .units
        .iter()
        .any(|unit| matches!(unit.layer.id.as_str(), "coverage" | "crap"));
    if used && mode == Mode::Run {
        crate::steps::clear_coverage(&plan.report).map_err(Fault::env)?;
    }
    Ok(())
}

/// The config could not be loaded or failed `check`: exit 2. The report is
/// written when `dir` exists, so the target is known.
pub(crate) fn config_error(dir: &Path, error: &anyhow::Error, opts: Options) -> ExitCode {
    laws::begin_gate();
    eprintln!("error: {error:#}");
    report::config_invalid(dir, error, opts)
}

#[cfg(test)]
mod tests {
    use super::judge::{command_count, ran_commands};
    use super::plan::{plan_for, Filters, Plan, TestCommands};
    use crate::facts::{Outcome, Run};
    use crate::steps::{self, Base, Kind, Step};
    use crate::{config, credit};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Unique per-test scratch directory cleaned up on Drop.
    pub(super) struct Scratch(pub(super) PathBuf);

    impl Scratch {
        pub(super) fn new(name: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "cargo-tops-gate-{name}-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("mkdir");
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn layer(id: &str) -> config::Layer {
        serde_saphyr::from_str(&format!(
            "{{ id: {id}, enabled: true, tier: 0, runner: x }}"
        ))
        .expect("layer")
    }

    fn stub_cfg() -> config::TopsConfig {
        config::TopsConfig {
            protocol: config::Protocol {
                id: "rust-tops".into(),
                version: "1.5.0".into(),
            },
            enforce: None,
            advisory: None,
            baseline: None,
            crate_: config::Crate {
                name: "demo".into(),
                class: "library-core".into(),
            },
            goals: serde_json::json!({}),
            layers: Vec::new(),
            gates: config::Gates {
                coverage: config::CoverageGate {
                    line_min_pct: None,
                    region_min_pct: None,
                    per_file_line_min_pct: None,
                    exclude_globs: None,
                },
                crap: config::CrapGate {
                    threshold_agent: None,
                    threshold_production: None,
                    fail_on: None,
                    baseline: None,
                },
                mutation: config::MutationGate {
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

    fn chains(id: &str) -> Vec<Vec<Step>> {
        match plan_for(
            &layer(id),
            Path::new("/r"),
            &stub_cfg(),
            Path::new("/r"),
            &Base::unused(),
            &Filters::default(),
        ) {
            Some(Plan::Chains(chains)) => chains,
            _ => panic!("{id} has no chains"),
        }
    }

    fn tool_step(chain: &[Step]) -> &Step {
        chain
            .iter()
            .find(|step| step.kind == Kind::Tool)
            .expect("a tool step")
    }

    #[test]
    fn the_g0_strings_name_the_tool_they_run() {
        let coverage = "mkdir -p target/coverage && cargo llvm-cov nextest --workspace --all-features --profile ci --lcov --output-path target/coverage/lcov.info && test -s target/coverage/lcov.info";
        let mutation = "sh -c 'git diff base...HEAD --unified=0 > /tmp/rust-tops.diff; cargo mutants --in-diff /tmp/rust-tops.diff -j 2'";
        assert_eq!(
            steps::tool_binary(&[coverage.to_string()]).as_deref(),
            Some("cargo-llvm-cov")
        );
        assert_eq!(
            steps::tool_binary(&[mutation.to_string()]).as_deref(),
            Some("cargo-mutants")
        );
    }

    #[test]
    fn coverage_and_crap_check_their_own_binary() {
        let coverage = chains("coverage");
        assert_eq!(coverage.len(), 1);
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let tops_idx_1285_44 = coverage[0].clone();
        assert_eq!(
            steps::tool_binary(&tool_step(&tops_idx_1285_44).argv).as_deref(),
            Some("cargo-llvm-cov")
        );
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let tops_idx_1293_13 = coverage[0].clone();
        assert_eq!(
            tops_idx_1293_13.last().map(|step| step.kind),
            Some(Kind::Artifact)
        );
        let crap = chains("crap");
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let tops_idx_1302_44 = crap[0].clone();
        assert_eq!(
            steps::tool_binary(&tool_step(&tops_idx_1302_44).argv).as_deref(),
            Some("cargo-crap")
        );
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let tops_idx_1310_13 = crap[0].clone();
        assert_eq!(
            tops_idx_1310_13.last().and_then(Step::artifact_path),
            Some(Path::new("/r/crap.json"))
        );
    }

    #[test]
    fn coverage_and_crap_write_under_the_artifact_dir() {
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let coverage: Vec<String> = chains("coverage")[0].iter().map(Step::display).collect();
        assert_eq!(
            coverage,
            [
                "mkdir -p /r",
                "cargo llvm-cov nextest --workspace --all-features --profile ci --lcov --output-path /r/lcov.info",
                "test -s /r/lcov.info",
                "cargo llvm-cov report --json --summary-only --output-path /r/coverage.json",
                "test -s /r/coverage.json",
            ]
        );
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let crap: Vec<String> = chains("crap")[0].iter().map(Step::display).collect();
        assert_eq!(
            crap,
            [
                "cargo crap --lcov /r/lcov.info --format json --output /r/crap.json",
                "test -s /r/crap.json",
            ]
        );
    }

    fn argv(words: &str) -> Vec<String> {
        words.split_whitespace().map(str::to_string).collect()
    }

    const COVERAGE: &str = "cargo llvm-cov nextest --workspace --all-features --profile ci --lcov";
    const UNIT: &str = "cargo nextest run --workspace --all-features --profile ci";

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "already in this crate when the strict table was turned on"
    )]
    fn tests_with(in_range: bool, coverage: &str, integration: &str) -> TestCommands {
        TestCommands {
            coverage_in_range: in_range,
            coverage: argv(coverage),
            unit: argv(UNIT),
            integration: argv(integration),
        }
    }

    fn run(layer: &str, outcome: Outcome) -> Run {
        Run {
            layer: layer.to_string(),
            cmd: format!("{layer} cmd"),
            step: format!("{layer} step"),
            outcome,
            note: None,
        }
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
    fn the_shipped_test_commands_share_one_coverage_run() {
        let layers: Vec<config::Layer> = ["unit", "integration", "coverage", "property"]
            .into_iter()
            .map(layer)
            .collect();
        let enabled: Vec<&config::Layer> = layers.iter().collect();
        let tests = TestCommands::new(
            &enabled,
            Path::new("/r"),
            &stub_cfg(),
            Path::new("/r"),
            &Filters::default(),
        );
        assert!(tests.coverage_in_range);
        assert!(
            credit::coverage_grants_credit(&tests.coverage),
            "{:?}",
            tests.coverage
        );
        assert_eq!(tests.unit, tests.integration);
        for id in ["unit", "integration", "property"] {
            assert_eq!(tests.shared_from(id), Some("coverage"), "{id}");
        }
        for id in ["coverage", "doc", "static-lint", "crap"] {
            assert_eq!(tests.shared_from(id), None, "{id}");
        }
        // Out of range, nothing names a coverage command and none is shared.
        let unit_only: Vec<&config::Layer> = enabled
            .iter()
            .copied()
            .filter(|l| l.id != "coverage")
            .collect();
        let tests = TestCommands::new(
            &unit_only,
            Path::new("/r"),
            &stub_cfg(),
            Path::new("/r"),
            &Filters::default(),
        );
        assert!(!tests.coverage_in_range);
        assert!(tests.coverage.is_empty());
        assert_eq!(tests.shared_from("integration"), Some("unit"));
        assert_eq!(tests.shared_from("unit"), None);
        assert_eq!(tests.shared_from("property"), None);
    }

    #[test]
    fn a_coverage_command_missing_a_flag_shares_nothing() {
        for missing in ["--workspace", "--all-features", "--profile ci"] {
            let coverage = COVERAGE.replace(&format!(" {missing}"), "");
            let tests = tests_with(true, &coverage, UNIT);
            for id in ["unit", "integration", "property"] {
                assert_eq!(tests.shared_from(id), None, "{missing}: {id}");
            }
        }
        let tests = tests_with(
            true,
            &COVERAGE.replace("--profile ci", "--profile default"),
            UNIT,
        );
        assert_eq!(tests.shared_from("unit"), None);
    }

    #[test]
    fn integration_takes_unit_only_when_its_command_is_unit_s() {
        let tests = tests_with(false, COVERAGE, UNIT);
        assert_eq!(tests.shared_from("integration"), Some("unit"));
        let tests = tests_with(false, COVERAGE, &format!("{UNIT} --test it"));
        assert_eq!(tests.shared_from("integration"), None);
        // Unit off or out of range: no unit command, so integration runs.
        let mut tests = tests_with(false, COVERAGE, UNIT);
        tests.unit.clear();
        assert_eq!(tests.shared_from("integration"), None);
    }

    #[test]
    fn a_shared_layer_records_its_source_run_and_no_source_is_no_pass() {
        let tests = tests_with(true, COVERAGE, UNIT);
        for outcome in [Outcome::Passed, Outcome::Failed, Outcome::ToolMissing] {
            let took = tests.take("unit", "coverage", &[run("coverage", outcome)]);
            assert_eq!(took.outcome, outcome);
            assert_eq!(took.layer, "unit");
            assert_eq!(took.cmd, "coverage cmd");
            assert_eq!(took.step, "coverage step");
        }
        let took = tests.take("unit", "coverage", &[run("coverage", Outcome::Vacuous)]);
        assert_eq!(took.outcome, Outcome::Failed);
        let took = tests.take("property", "coverage", &[run("unit", Outcome::Passed)]);
        assert_eq!(took.outcome, Outcome::Failed);
        assert_eq!(took.cmd, "");
        let tests = tests_with(false, COVERAGE, UNIT);
        let took = tests.take("integration", "unit", &[run("unit", Outcome::Failed)]);
        assert_eq!(took.outcome, Outcome::Failed);
        assert_eq!(took.cmd, "unit cmd");
    }

    #[test]
    fn a_shared_run_is_not_a_command_and_its_source_is_named() {
        let runs = [
            run("coverage", Outcome::Passed),
            run("unit", Outcome::Passed),
            run("doc", Outcome::ToolMissing),
        ];
        assert_eq!(ran_commands(&runs, &[("unit", "coverage")]), 1);
        assert_eq!(ran_commands(&runs, &[]), 2);
        let layers: Vec<config::Layer> =
            ["coverage", "unit", "doc"].into_iter().map(layer).collect();
        let enabled: Vec<&config::Layer> = layers.iter().collect();
        let (line, short) = command_count(1, &enabled, &runs, false, 1, &[("unit", "coverage")]);
        assert!(short);
        assert_eq!(
            line,
            "count: 1 command(s) ran; 2 of 3 enabled layer(s) at tier <= 1 ran one; unit took the coverage run; none ran for: doc"
        );
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let (line, short) =
            command_count(2, &enabled[..2], &runs, false, 1, &[("unit", "coverage")]);
        assert!(!short);
        assert!(
            line.ends_with("ran one; unit took the coverage run"),
            "{line}"
        );
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let (line, _) = command_count(2, &enabled[..2], &runs, false, 1, &[("unit", "unit")]);
        assert!(line.ends_with("ran one; unit took the unit run"), "{line}");
    }

    #[test]
    fn a_judged_laws_layer_is_covered_without_a_command() {
        let runs = [run("unit", Outcome::Passed)];
        let layers: Vec<config::Layer> = ["unit", "laws"].into_iter().map(layer).collect();
        let enabled: Vec<&config::Layer> = layers.iter().collect();
        assert_eq!(ran_commands(&runs, &[]), 1);
        assert_eq!(
            command_count(1, &enabled, &runs, true, 0, &[]),
            (
                "count: 1 command(s) ran; 2 of 2 enabled layer(s) at tier <= 0 ran one; laws judged in-process, no command".to_string(),
                false
            )
        );
        assert_eq!(
            command_count(1, &enabled, &runs, false, 0, &[]),
            (
                "count: 1 command(s) ran; 1 of 2 enabled layer(s) at tier <= 0 ran one; none ran for: laws".to_string(),
                true
            )
        );
    }

    #[test]
    fn the_mutation_diff_uses_merge_base_and_the_report_dir() {
        let report = Path::new("/work/target/rust-tops");
        let base = Base::Found {
            source: steps::BaseSource::Flag,
            name: "origin/trunk".to_string(),
        };
        let Some(Plan::Mutation(plan)) = plan_for(
            &layer("mutation"),
            Path::new("/w"),
            &stub_cfg(),
            report,
            &base,
            &Filters::default(),
        ) else {
            panic!("mutation has no plan");
        };
        assert_eq!(plan.diff_path, report.join("rust-tops.diff"));
        let script = plan.diff.argv.join(" ");
        assert!(
            script.contains("git merge-base 'origin/trunk' HEAD"),
            "{script}"
        );
        assert!(!script.contains("origin/main"), "{script}");
        assert!(script.contains("&& git diff"), "{script}");
        assert!(!script.contains("mutants"), "{script}");
        assert!(!script.contains("/tmp"), "{script}");
        assert!(plan
            .mutants
            .argv
            .contains(&"/work/target/rust-tops/rust-tops.diff".to_string()));
        assert_eq!(
            steps::tool_binary(&plan.mutants.argv).as_deref(),
            Some("cargo-mutants")
        );
    }

    #[test]
    fn no_mapped_layer_writes_under_tmp() {
        for id in [
            "static-lint",
            "unit",
            "integration",
            "doc",
            "coverage",
            "crap",
            "property",
            "security-advisory",
        ] {
            for chain in chains(id) {
                for step in chain {
                    assert!(!step.display().contains("/tmp"), "{id}: {}", step.display());
                }
            }
        }
    }

    #[test]
    fn unmapped_layers_have_no_plan() {
        for id in [
            "fuzz",
            "miri",
            "sanitizer",
            "bench-criterion",
            "bench-callgrind",
            "density-audit",
            "laws",
        ] {
            assert!(
                plan_for(
                    &layer(id),
                    Path::new("/r"),
                    &stub_cfg(),
                    Path::new("/r"),
                    &Base::unused(),
                    &Filters::default(),
                )
                .is_none(),
                "{id}"
            );
        }
    }

    #[test]
    fn formal_kani_runs_cargo_kani() {
        let kani = chains("formal-kani");
        assert_eq!(kani.len(), 1);
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let step = tool_step(&kani[0]);
        assert_eq!(step.argv, ["cargo", "kani", "--workspace"]);
        assert_eq!(
            steps::tool_binary(&step.argv).as_deref(),
            Some("cargo-kani")
        );
    }

    #[test]
    fn a_failed_diff_is_failed_even_over_a_stale_diff() {
        let scratch = Scratch::new("diff");
        let stale = scratch.0.join("stale.diff");
        fs::write(&stale, "+changed\n").expect("write");
        let empty = scratch.0.join("empty.diff");
        fs::write(&empty, "").expect("write");
        assert_eq!(steps::judge_diff(false, &stale), Outcome::Failed);
        assert_eq!(steps::judge_diff(false, &empty), Outcome::Failed);
        assert_eq!(steps::judge_diff(true, &empty), Outcome::Vacuous);
        assert_eq!(steps::judge_diff(true, &stale), Outcome::Passed);
        assert_eq!(
            steps::judge_diff(true, &scratch.0.join("absent")),
            Outcome::Failed
        );
        assert!(!Outcome::Vacuous.fails_the_gate());
        assert!(!Outcome::Vacuous.counts_for_a_law());
    }

    #[test]
    fn a_config_fault_is_marked_and_an_environment_fault_is_not() {
        let config = super::Fault::config(anyhow::anyhow!("bad key"));
        assert!(config.config);
        assert_eq!(config.error.to_string(), "bad key");
        assert!(!super::Fault::env(anyhow::anyhow!("x")).config);
    }
}
