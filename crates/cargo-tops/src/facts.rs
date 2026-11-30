//! Case selection for the `laws` layer (protocol 1.1.0, §3.1).
//!
//! Each [`LawFact`] names one law in `LAWS.bend`, its verdict function, and
//! the two constructors of its case type: `met` when the adopter shows the
//! fact the law asks for, `unmet` when it does not. `choose` reads files or
//! this gate run and returns that fact, or `NotEvaluated` when there is
//! nothing to read. Which constructor `LAWS.bend` refuses is `bend`'s answer;
//! nothing in this module knows it.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::config::TopsConfig;
use crate::profiles;
use crate::steps;
pub(crate) use crate::steps::Outcome;

/// One chain of steps `gate` ran, or could not run, for a layer.
pub(crate) struct Run {
    pub layer: String,
    /// The steps that ran, joined with `&&`. A step the chain never reached
    /// is not here.
    pub cmd: String,
    /// The last step that ran: the one that decided `outcome`.
    pub step: String,
    pub outcome: Outcome,
    /// Why the layer stopped, when it stopped on something no command
    /// reported: the mutation base. The report prints it as the layer's
    /// detail and its problem, in place of "`step` failed".
    pub note: Option<String>,
}

impl Run {
    /// Whether a command ran. A layer that stopped on its note before any
    /// command has an empty `cmd` and a note.
    pub(crate) fn ran(&self) -> bool {
        !self.cmd.is_empty() || self.note.is_none()
    }
}

/// A run some law may count: `Passed`, `Failed` or `ToolMissing`, never
/// `Vacuous`.
fn counted(run: &Run) -> bool {
    run.outcome.counts_for_a_law()
}

pub(crate) struct Workflow {
    pub rel: String,
    pub doc: Value,
}

/// `.github/workflows/*.yml` in the adopter repo.
pub(crate) enum Workflows {
    Absent,
    Parsed(Vec<Workflow>),
    Broken(String),
}

pub(crate) struct Ctx<'a> {
    pub dir: &'a Path,
    pub cfg: &'a TopsConfig,
    /// `rust-tops.yaml` as a tree, for keys `TopsConfig` does not type.
    pub yaml: Value,
    pub max_tier: u8,
    pub runs: &'a [Run],
    /// Where this gate's coverage and crap layers write [`ARTIFACTS`]:
    /// `laws::artifact_dir`, which a nonempty `CARGO_TARGET_DIR` moves.
    pub artifacts: &'a Path,
    pub started: SystemTime,
    pub workflows: Workflows,
}

/// `cases.json` `reason_code` for a law this release cannot read.
pub(crate) const NO_FACT_READER: &str = "no_fact_reader";

/// `cases.json` `reason_code` for a law whose reader had nothing to read
/// on this run (a layer did not run, a file was absent, a tier had no match).
pub(crate) const RUN_DEPENDENT: &str = "run_dependent";

pub(crate) enum Choice {
    Fact { met: bool, read: Vec<String> },
    NotEvaluated { reason: String, code: &'static str },
}

pub(crate) struct LawFact {
    pub law: &'static str,
    pub fun: &'static str,
    pub met: &'static str,
    pub unmet: &'static str,
    pub choose: fn(&Ctx) -> Choice,
}

impl LawFact {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "already in this crate when the strict table was turned on"
    )]
    pub(crate) fn ctor(&self, met: bool) -> &'static str {
        if met {
            self.met
        } else {
            self.unmet
        }
    }
}

/// Every law this slice can read a fact for, in `LAWS.bend` order.
pub(crate) const FACTS: &[LawFact] = &[
    LawFact {
        law: "ci_matrix_matches_class",
        fun: "class_job_verdict",
        met: "ClassJobPresent",
        unmet: "ClassJobMissing",
        choose: class_jobs,
    },
    LawFact {
        law: "fmt_is_tier0",
        fun: "fmt_verdict",
        met: "FmtTier0",
        unmet: "FmtUngated",
        choose: fmt_is_tier0,
    },
    LawFact {
        law: "lock_honesty",
        fun: "lock_verdict",
        met: "LockHonest",
        unmet: "LockDrift",
        choose: lock_honesty,
    },
    LawFact {
        law: "msrv_enforced",
        fun: "msrv_job_verdict",
        met: "MsrvJobPresent",
        unmet: "MsrvJobMissing",
        choose: msrv_enforced,
    },
    LawFact {
        law: "clippy_toolchain_pinned",
        fun: "clippy_pin_verdict",
        met: "ClippyPinned",
        unmet: "ClippyUnpinned",
        choose: clippy_toolchain_pinned,
    },
    LawFact {
        law: "no_pedantic_group",
        fun: "pedantic_verdict",
        met: "PerLint",
        unmet: "PedanticGroup",
        choose: no_pedantic_group,
    },
    LawFact {
        law: "baseline_green_before_mutants",
        fun: "baseline_verdict",
        met: "BaselineGreen",
        unmet: "BaselineSkip",
        choose: baseline_green,
    },
    LawFact {
        law: "record_only_artifacts_are_nonempty",
        fun: "record_verdict",
        met: "RecordNonempty",
        unmet: "RecordEmpty",
        choose: record_nonempty,
    },
    LawFact {
        law: "missing_tool_not_green",
        fun: "tool_verdict",
        met: "ToolPresent",
        unmet: "ToolMissing",
        choose: tool_present,
    },
    LawFact {
        law: "crap_wires_coverage",
        fun: "crap_wire_verdict",
        met: "CrapWired",
        unmet: "CrapUnwired",
        choose: crap_wires_coverage,
    },
    LawFact {
        law: "coverage_features_match_workspace",
        fun: "coverage_feat_verdict",
        met: "CoverageMatch",
        unmet: "CoverageNarrow",
        choose: coverage_features,
    },
    LawFact {
        law: "perf_without_runner_is_not_gate",
        fun: "perf_verdict",
        met: "PerfMeasured",
        unmet: "PerfNoRunner",
        choose: perf_runner,
    },
    LawFact {
        law: "artifact_check_is_its_own_step",
        fun: "artifact_step_verdict",
        met: "ArtifactOwnStep",
        unmet: "ArtifactFolded",
        choose: artifact_own_step,
    },
    LawFact {
        law: "drop_in_is_a_floor_not_a_ceiling",
        fun: "drop_in_verdict",
        met: "DropInFloor",
        unmet: "DropInCeiling",
        choose: drop_in_floor,
    },
    LawFact {
        law: "single_deny_site",
        fun: "deny_verdict",
        met: "DenySingle",
        unmet: "DenyDouble",
        choose: single_deny_site,
    },
];

pub(crate) fn find(law: &str) -> Option<&'static LawFact> {
    FACTS.iter().find(|fact| fact.law == law)
}

/// Laws a pack declares: its `law <name>:` lines, read the way the `laws`
/// layer reads them. The denominator of `laws evaluated: N/<count>`.
pub(crate) fn pack_law_count(pack: &str) -> usize {
    pack.lines()
        .filter(|line| {
            line.strip_prefix("law ")
                .and_then(|rest| rest.strip_suffix(':'))
                .is_some()
        })
        .count()
}

/// Why a law with no [`LawFact`] is `not-evaluated`.
pub(crate) fn not_evaluated(law: &str) -> &'static str {
    match law {
        "evidence_not_self_served" => {
            "intent is not readable: no file shows that a test was taken from the implementation"
        }
        "report_names_its_argv" => {
            "the only gate report is cargo-tops' own; a case chosen from it would grade the grader"
        }
        "mutant_kill_without_scar" => {
            "a scar is an edit to a production fn; reading it needs the diff and a Rust parser"
        }
        "every_cfg_is_seen_by_ci" | "every_cfg_target_has_a_lane" => {
            "cfg sites live in Rust source; no source scanner in this slice"
        }
        "job_declares_merge_semantics" => {
            "no written convention names blocks_merge, cadence, or die in a workflow"
        }
        "sysdeps_before_all_features" => {
            "which headers a build.rs probes is not in any file this gate reads"
        }
        "class_declared_before_edit"
        | "no_sealed_class_data_in_side_channels"
        | "measurement_is_isolated" => "no fact to read yet",
        "no_source_text_assertions"
        | "contract_lives_near_its_owner"
        | "no_write_only_state"
        | "pub_contract_doc_example"
        | "zeroize_confidential_buffers"
        | "constant_time_tag_cmp"
        | "library_public_oracle"
        | "fuzz_untrusted_ingress"
        | "no_unowned_hardening_todo"
        | "cap_is_named_or_it_is_a_bug" => "source law: needs a Rust parser (second slice)",
        _ => "no fact for this law in this release",
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "already in this crate when the strict table was turned on"
)]
fn fact(met: bool, read: Vec<String>) -> Choice {
    Choice::Fact { met, read }
}

fn not_evaluated_owned(reason: String) -> Choice {
    Choice::NotEvaluated {
        reason,
        code: RUN_DEPENDENT,
    }
}

fn not_evaluated_because(reason: &str) -> Choice {
    not_evaluated_owned(reason.to_string())
}

/// Run `body` on the parsed workflows, or say why there are none.
fn with_workflows(ctx: &Ctx, body: impl FnOnce(&[Workflow], Vec<String>) -> Choice) -> Choice {
    match &ctx.workflows {
        Workflows::Absent => not_evaluated_because("no workflow under .github/workflows"),
        Workflows::Broken(err) => not_evaluated_owned(format!("workflow did not parse: {err}")),
        Workflows::Parsed(wfs) => body(wfs, wfs.iter().map(|wf| wf.rel.clone()).collect()),
    }
}

pub(crate) fn parse_yaml(raw: &str) -> Result<Value, String> {
    serde_saphyr::from_str_with_options(
        raw,
        serde_saphyr::options! {
            strict_booleans: true,
        },
    )
    .map_err(|err| err.to_string())
}

pub(crate) fn load_workflows(dir: &Path) -> Workflows {
    let Ok(entries) = fs::read_dir(dir.join(".github/workflows")) else {
        return Workflows::Absent;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("yml" | "yaml")
            )
        })
        .collect();
    paths.sort();
    if paths.is_empty() {
        return Workflows::Absent;
    }
    let mut parsed = Vec::with_capacity(paths.len());
    for path in paths {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rel = format!(".github/workflows/{name}");
        let doc = fs::read_to_string(&path)
            .map_err(|err| err.to_string())
            .and_then(|raw| parse_yaml(&raw));
        match doc {
            Ok(doc) => parsed.push(Workflow { rel, doc }),
            Err(err) => return Workflows::Broken(format!("{rel}: {err}")),
        }
    }
    Workflows::Parsed(parsed)
}

fn yaml_at<'v>(root: &'v Value, keys: &[&str]) -> Option<&'v Value> {
    keys.iter().try_fold(root, |node, key| node.get(key))
}

fn jobs(wf: &Workflow) -> impl Iterator<Item = (&str, &Value)> {
    wf.doc
        .get("jobs")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(id, job)| (id.as_str(), job))
}

fn steps(job: &Value) -> &[Value] {
    job.get("steps")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Job id and `name:`, lowercased, for keyword matches.
fn job_labels(wfs: &[Workflow]) -> Vec<String> {
    wfs.iter()
        .flat_map(jobs)
        .map(|(id, job)| {
            let name = job.get("name").and_then(Value::as_str).unwrap_or("");
            format!("{id} {name}").to_lowercase()
        })
        .collect()
}

fn job_segments(job: &Value) -> Vec<Vec<String>> {
    steps(job)
        .iter()
        .filter_map(|step| step.get("run").and_then(Value::as_str))
        .flat_map(segments)
        .collect()
}

fn wf_segments(wfs: &[Workflow]) -> Vec<Vec<String>> {
    wfs.iter()
        .flat_map(jobs)
        .flat_map(|(_, job)| job_segments(job))
        .collect()
}

/// Shell commands in a `run:` block: comment lines dropped, backslash
/// continuations joined, then split on `&&`, `||`, `;` and `|`.
pub(crate) fn segments(run: &str) -> Vec<Vec<String>> {
    let mut logical = Vec::new();
    let mut current = String::new();
    for line in run.lines() {
        let trimmed = line.trim();
        if current.is_empty() && trimmed.starts_with('#') {
            continue;
        }
        match trimmed.strip_suffix('\\') {
            Some(head) => {
                current.push_str(head);
                current.push(' ');
            }
            None => {
                current.push_str(trimmed);
                logical.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        logical.push(current);
    }
    logical
        .iter()
        .flat_map(|line| {
            line.replace("&&", ";")
                .replace("||", ";")
                .split([';', '|'])
                .map(|part| {
                    part.split_whitespace()
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .filter(|tokens| !tokens.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// `cargo [+toolchain] <sub>`, after any `VAR=value` prefixes.
fn cargo_sub(segment: &[String]) -> Option<&str> {
    let mut tokens = segment.iter().skip_while(|token| token.contains('='));
    if tokens.next()? != "cargo" {
        return None;
    }
    tokens
        .find(|token| !token.starts_with('+') && !token.starts_with('-'))
        .map(String::as_str)
}

fn has(segment: &[String], flag: &str) -> bool {
    segment.iter().any(|token| token == flag)
}

/// Tokens of a flags string or TOML array text: quotes, commas and brackets
/// are separators.
pub(crate) fn flag_tokens(raw: &str) -> Vec<String> {
    raw.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']'))
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

/// `CARGO_ENCODED_RUSTFLAGS` segments (unit separator); empty runs are dropped.
pub(crate) fn cargo_encoded_flag_parts(encoded: &str) -> impl Iterator<Item = &str> {
    encoded.split('\x1f').filter(|part| !part.is_empty())
}

const ENABLE: &[&str] = &["-W", "--warn", "-D", "--deny", "-F", "--forbid"];
const DENY: &[&str] = &["-D", "--deny", "-F", "--forbid"];

/// `-D lint`, `-Dlint`, `--deny lint`, `--deny=lint`, for each level given.
pub(crate) fn sets_level(tokens: &[String], levels: &[&str], lint: &str) -> bool {
    tokens.iter().enumerate().any(|(i, token)| {
        levels.iter().any(|level| {
            let joined = if level.starts_with("--") {
                format!("{level}={lint}")
            } else {
                format!("{level}{lint}")
            };
            *token == joined
                || (token == level && tokens.get(i + 1).is_some_and(|next| next == lint))
        })
    })
}

fn read_text(dir: &Path, rel: &str, read: &mut Vec<String>) -> Option<String> {
    let raw = fs::read_to_string(dir.join(rel)).ok()?;
    read.push(rel.to_string());
    Some(raw)
}

fn read_toml(dir: &Path, rel: &str, read: &mut Vec<String>) -> Option<toml::Table> {
    read_text(dir, rel, read)?.parse::<toml::Table>().ok()
}

/// `[lints.<tool>]` or `[workspace.lints.<tool>]` sets one of `names` to one
/// of `levels`, as a string or as `{ level = ... }`.
pub(crate) fn manifest_lint(
    manifest: &toml::Table,
    tool: &str,
    names: &[&str],
    levels: &[&str],
) -> bool {
    let tables = [
        manifest.get("lints"),
        manifest.get("workspace").and_then(|ws| ws.get("lints")),
    ];
    tables
        .iter()
        .flatten()
        .filter_map(|lints| lints.get(tool))
        .any(|lints| {
            names
                .iter()
                .filter_map(|name| lints.get(name))
                .any(|value| {
                    let level = value
                        .as_str()
                        .or_else(|| value.get("level").and_then(toml::Value::as_str));
                    level.is_some_and(|level| levels.contains(&level))
                })
        })
}

/// Every `rustflags` value in a Cargo config, as flag tokens.
fn rustflags_tokens(table: &toml::Table) -> Vec<String> {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "already in this crate when the strict table was turned on"
    )]
    fn walk(value: &toml::Value, under_rustflags: bool, out: &mut Vec<String>) {
        match value {
            toml::Value::String(s) if under_rustflags => out.extend(flag_tokens(s)),
            toml::Value::Array(items) => items
                .iter()
                .for_each(|item| walk(item, under_rustflags, out)),
            toml::Value::Table(table) => {
                for (key, child) in table {
                    walk(child, under_rustflags || key == "rustflags", out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&toml::Value::Table(table.clone()), false, &mut out);
    out
}

const CARGO_CONFIGS: [&str; 2] = [".cargo/config.toml", ".cargo/config"];

pub(crate) fn cargo_config_tokens(dir: &Path, read: &mut Vec<String>) -> Vec<String> {
    CARGO_CONFIGS
        .iter()
        .filter_map(|rel| read_toml(dir, rel, read))
        .flat_map(|table| rustflags_tokens(&table))
        .collect()
}

fn layer_ran(ctx: &Ctx, layer: &str) -> bool {
    ctx.runs
        .iter()
        .any(|run| run.layer == layer && matches!(run.outcome, Outcome::Passed | Outcome::Failed))
}

/// H-06. Jobs a class must show, from §4 ("required" in the fuzz, Miri,
/// Kani and Callgrind columns; loom for concurrency-runtime) on top of the
/// §17 jobs every PR runs.
pub(crate) fn class_keywords(class: &str) -> Option<&'static [&'static str]> {
    Some(match class {
        "library-core" | "library-util" | "binary-cli" | "binary-service" | "proc-macro"
        | "workspace-root" => &["clippy", "nextest", "coverage"],
        "parser-codec" => &["clippy", "nextest", "coverage", "fuzz"],
        "concurrency-runtime" => &["clippy", "nextest", "coverage", "miri", "loom"],
        "unsafe-kernel" => &["clippy", "nextest", "coverage", "miri", "kani", "callgrind"],
        "ffi-bridge" => &["clippy", "nextest", "coverage", "fuzz", "miri"],
        "no-std-embedded" => &["clippy", "nextest", "coverage", "miri"],
        _ => return None,
    })
}

fn class_jobs(ctx: &Ctx) -> Choice {
    let Some(keywords) = class_keywords(&ctx.cfg.crate_.class) else {
        return not_evaluated_owned(format!("class {} has no row in §4", ctx.cfg.crate_.class));
    };
    with_workflows(ctx, |wfs, mut read| {
        let labels = job_labels(wfs);
        let met = keywords
            .iter()
            .all(|word| labels.iter().any(|label| label.contains(word)));
        read.insert(0, "rust-tops.yaml".into());
        fact(met, read)
    })
}

/// H-22. `static-lint` is an enabled tier-0 layer with `fmt_check`, and every
/// workflow set, when there is one, runs `cargo fmt --check`.
fn fmt_is_tier0(ctx: &Ctx) -> Choice {
    let tier0 = ctx.cfg.layers.iter().any(|layer| {
        layer.id == "static-lint" && layer.enabled && crate::tiers::tier_of(&layer.id) == Some(0)
    });
    let fmt_check =
        yaml_at(&ctx.yaml, &["gates", "lint", "fmt_check"]).and_then(Value::as_bool) != Some(false);
    let mut read = vec!["rust-tops.yaml".to_string()];
    let in_ci = match &ctx.workflows {
        Workflows::Absent => true,
        Workflows::Broken(err) => {
            return not_evaluated_owned(format!("workflow did not parse: {err}"))
        }
        Workflows::Parsed(wfs) => {
            read.extend(wfs.iter().map(|wf| wf.rel.clone()));
            wf_segments(wfs)
                .iter()
                .any(|seg| cargo_sub(seg) == Some("fmt") && has(seg, "--check"))
        }
    };
    fact(tier0 && fmt_check && in_ci, read)
}

fn git(dir: &Path, args: &[&str]) -> Option<(i32, String)> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    Some((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

/// H-23. The nearest `Cargo.lock` is tracked and still equals `HEAD` after
/// this gate's Cargo commands, which rewrite a stale lock. When the project
/// has a `rust-tops.lock`, whose pins the crap layer holds the tool to, it
/// is tracked and equals `HEAD` too. No `rust-tops.lock` is no drift:
/// `init` does not write one.
fn lock_honesty(ctx: &Ctx) -> Choice {
    let Some((0, top)) = git(ctx.dir, &["rev-parse", "--show-toplevel"]) else {
        return not_evaluated_because("not a git work tree");
    };
    let top = PathBuf::from(top.trim());
    let dir = fs::canonicalize(ctx.dir).unwrap_or_else(|_| ctx.dir.to_path_buf());
    let lock = dir
        .ancestors()
        .take_while(|ancestor| ancestor.starts_with(&top))
        .map(|ancestor| ancestor.join("Cargo.lock"))
        .find(|path| path.is_file());
    let Some(lock) = lock else {
        return fact(false, vec!["Cargo.lock (absent)".into()]);
    };
    let tools = dir.join(crate::TOOL_LOCK);
    let read: Vec<String> = [Some(lock), tools.is_file().then_some(tools)]
        .into_iter()
        .flatten()
        .map(|path| {
            path.strip_prefix(&top)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    for rel in read.clone() {
        match git(&top, &["ls-files", "--error-unmatch", "--", &rel]) {
            Some((0, _)) => {}
            Some(_) => return fact(false, read),
            None => return not_evaluated_because("git did not run"),
        }
        match git(&top, &["diff", "--quiet", "HEAD", "--", &rel]) {
            Some((0, _)) => {}
            Some((1, _)) => return fact(false, read),
            _ => return not_evaluated_because("git diff HEAD did not answer (no commit yet?)"),
        }
    }
    fact(true, read)
}

/// H-24. Some workflow job is an MSRV job.
fn msrv_enforced(ctx: &Ctx) -> Choice {
    with_workflows(ctx, |wfs, read| {
        fact(
            job_labels(wfs).iter().any(|label| label.contains("msrv")),
            read,
        )
    })
}

/// `1.85`, `1.85.0`, or a dated channel such as `nightly-2026-10-01`.
fn versioned(channel: &str) -> bool {
    let channel = channel.trim();
    if let Some(date) = ["stable-", "beta-", "nightly-"]
        .iter()
        .find_map(|p| channel.strip_prefix(p))
    {
        return date.len() == 10
            && date.bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            });
    }
    let parts: Vec<&str> = channel.split('.').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn toolchain_channel(raw: &str) -> Option<String> {
    if let Ok(table) = raw.parse::<toml::Table>() {
        return table
            .get("toolchain")?
            .get("channel")?
            .as_str()
            .map(str::to_string);
    }
    raw.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
}

/// A toolchain step with a versioned `toolchain:` input or a versioned
/// `dtolnay/rust-toolchain@<ref>`.
fn job_pins_toolchain(job: &Value) -> bool {
    steps(job).iter().any(|step| {
        let input = yaml_at(step, &["with", "toolchain"]).and_then(Value::as_str);
        let reference = step
            .get("uses")
            .and_then(Value::as_str)
            .and_then(|uses| uses.strip_prefix("dtolnay/rust-toolchain@"));
        input.is_some_and(versioned) || reference.is_some_and(versioned)
    })
}

/// H-25. A rust-toolchain file names a version; without one, every workflow
/// job that runs clippy installs a versioned toolchain.
fn clippy_toolchain_pinned(ctx: &Ctx) -> Choice {
    for name in ["rust-toolchain.toml", "rust-toolchain"] {
        if let Ok(raw) = fs::read_to_string(ctx.dir.join(name)) {
            let pinned = toolchain_channel(&raw).as_deref().is_some_and(versioned);
            return fact(pinned, vec![name.to_string()]);
        }
    }
    let absent = "rust-toolchain.toml (absent)".to_string();
    match &ctx.workflows {
        Workflows::Absent => fact(false, vec![absent, ".github/workflows (absent)".into()]),
        Workflows::Broken(err) => not_evaluated_owned(format!("workflow did not parse: {err}")),
        Workflows::Parsed(wfs) => {
            let clippy_jobs: Vec<&Value> = wfs
                .iter()
                .flat_map(jobs)
                .map(|(_, job)| job)
                .filter(|job| {
                    job_segments(job)
                        .iter()
                        .any(|seg| cargo_sub(seg) == Some("clippy"))
                })
                .collect();
            let pinned =
                !clippy_jobs.is_empty() && clippy_jobs.iter().all(|job| job_pins_toolchain(job));
            let mut read = vec![absent];
            read.extend(wfs.iter().map(|wf| wf.rel.clone()));
            fact(pinned, read)
        }
    }
}

const GROUPS: [&str; 2] = ["clippy::pedantic", "clippy::restriction"];

/// H-26. No `clippy::pedantic` or `clippy::restriction` turned on as a group
/// in `rust-tops.yaml`, `Cargo.toml` lints, Cargo config rustflags, or a
/// workflow command. Crate attributes in source are not read.
fn no_pedantic_group(ctx: &Ctx) -> Choice {
    let mut read = vec!["rust-tops.yaml".to_string()];
    let mut group = yaml_at(&ctx.yaml, &["gates", "lint", "clippy_deny"])
        .and_then(Value::as_array)
        .is_some_and(|lints| {
            lints
                .iter()
                .any(|lint| lint.as_str().is_some_and(|s| GROUPS.contains(&s)))
        });
    if let Some(manifest) = read_toml(ctx.dir, "Cargo.toml", &mut read) {
        group |= manifest_lint(
            &manifest,
            "clippy",
            &["pedantic", "restriction"],
            &["warn", "deny", "forbid"],
        );
    }
    let flags = cargo_config_tokens(ctx.dir, &mut read);
    group |= GROUPS.iter().any(|g| sets_level(&flags, ENABLE, g));
    match &ctx.workflows {
        Workflows::Absent => {}
        Workflows::Broken(err) => {
            return not_evaluated_owned(format!("workflow did not parse: {err}"))
        }
        Workflows::Parsed(wfs) => {
            read.extend(wfs.iter().map(|wf| wf.rel.clone()));
            group |= wf_segments(wfs)
                .iter()
                .any(|seg| GROUPS.iter().any(|g| sets_level(seg, ENABLE, g)));
        }
    }
    fact(!group, read)
}

fn skips_baseline(tokens: &[String]) -> bool {
    tokens.windows(2).any(|pair| {
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let left = &pair[0];
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let right = &pair[1];
        *left == "--baseline" && *right == "skip"
    }) || tokens.iter().any(|token| token == "--baseline=skip")
}

/// H-30. No `cargo mutants` argv this gate ran or a workflow runs skips the
/// baseline. A vacuous mutation run never reached `cargo mutants`.
fn baseline_green(ctx: &Ctx) -> Choice {
    let mut argvs: Vec<Vec<String>> = ctx
        .runs
        .iter()
        .filter(|run| run.layer == "mutation" && counted(run))
        .flat_map(|run| segments(&run.cmd))
        .filter(|seg| cargo_sub(seg) == Some("mutants"))
        .map(|seg| flag_tokens(&seg.join(" ")))
        .collect();
    let mut read = Vec::new();
    if !argvs.is_empty() {
        read.push("gate: mutation layer".to_string());
    }
    match &ctx.workflows {
        Workflows::Absent => {}
        Workflows::Broken(err) => {
            return not_evaluated_owned(format!("workflow did not parse: {err}"))
        }
        Workflows::Parsed(wfs) => {
            let found: Vec<Vec<String>> = wf_segments(wfs)
                .into_iter()
                .filter(|seg| cargo_sub(seg) == Some("mutants"))
                .collect();
            if !found.is_empty() {
                read.extend(wfs.iter().map(|wf| wf.rel.clone()));
                argvs.extend(found);
            }
        }
    }
    if argvs.is_empty() {
        return not_evaluated_because("no cargo mutants command ran or appears in a workflow");
    }
    fact(!argvs.iter().any(|argv| skips_baseline(argv)), read)
}

/// Each layer's artifact, under [`Ctx::artifacts`].
const ARTIFACTS: [(&str, &str); 2] = [("coverage", steps::LCOV), ("crap", steps::CRAP)];

/// H-35. Each artifact a coverage or crap run in this gate records is
/// present and nonempty.
fn record_nonempty(ctx: &Ctx) -> Choice {
    let read: Vec<String> = ARTIFACTS
        .iter()
        .filter(|(layer, _)| layer_ran(ctx, layer))
        .map(|(_, name)| ctx.artifacts.join(name).display().to_string())
        .collect();
    if read.is_empty() {
        return not_evaluated_because("neither the coverage nor the crap layer ran in this gate");
    }
    let met = read
        .iter()
        .all(|path| fs::metadata(ctx.dir.join(path)).is_ok_and(|meta| meta.len() > 0));
    fact(met, read)
}

/// H-37. Every tool a command in this gate needed was on `PATH`. Vacuous
/// runs count for no law, so they are not read.
fn tool_present(ctx: &Ctx) -> Choice {
    let runs: Vec<&Run> = ctx.runs.iter().filter(|run| counted(run)).collect();
    if runs.is_empty() {
        return not_evaluated_because("no command ran in this gate");
    }
    let met = runs.iter().all(|run| run.outcome != Outcome::ToolMissing);
    fact(met, vec!["gate: tool lookup".into()])
}

/// H-43. The crap run read an LCOV that this gate's coverage run wrote.
fn crap_wires_coverage(ctx: &Ctx) -> Choice {
    if !layer_ran(ctx, "crap") {
        return not_evaluated_because("the crap layer did not run in this gate");
    }
    let lcov = ctx.artifacts.join(ARTIFACTS[0].1);
    // Two seconds of slack for filesystems that store whole-second mtimes.
    let since = ctx
        .started
        .checked_sub(Duration::from_secs(2))
        .unwrap_or(ctx.started);
    let fresh = fs::metadata(ctx.dir.join(&lcov))
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| modified >= since);
    let covered = ctx
        .runs
        .iter()
        .any(|run| run.layer == "coverage" && run.outcome == Outcome::Passed);
    fact(
        covered && fresh,
        vec![lcov.display().to_string(), "gate: coverage layer".into()],
    )
}

/// H-45. Workflow coverage runs with every `--all-features` / `--workspace`
/// flag a workflow test run uses.
fn coverage_features(ctx: &Ctx) -> Choice {
    with_workflows(ctx, |wfs, read| {
        let segs = wf_segments(wfs);
        let coverage: Vec<&Vec<String>> = segs
            .iter()
            .filter(|seg| cargo_sub(seg) == Some("llvm-cov"))
            .collect();
        let tests: Vec<&Vec<String>> = segs
            .iter()
            .filter(|seg| match cargo_sub(seg) {
                Some("nextest") => true,
                Some("test") => !has(seg, "--doc"),
                _ => false,
            })
            .collect();
        if coverage.is_empty() || tests.is_empty() {
            return not_evaluated_because(
                "workflows lack a cargo llvm-cov run or a test run to compare",
            );
        }
        let narrow = ["--all-features", "--workspace"].iter().any(|flag| {
            tests.iter().any(|seg| has(seg, flag)) && coverage.iter().any(|seg| !has(seg, flag))
        });
        fact(!narrow, read)
    })
}

const PERF_LAYERS: [&str; 2] = ["bench-criterion", "bench-callgrind"];

/// H-46. Every enabled performance layer in range ran a command that passed.
fn perf_runner(ctx: &Ctx) -> Choice {
    let layers: Vec<&str> = ctx
        .cfg
        .layers
        .iter()
        .filter(|layer| {
            layer.enabled && crate::tiers::tier_of(&layer.id).is_some_and(|t| t <= ctx.max_tier)
        })
        .map(|layer| layer.id.as_str())
        .filter(|id| PERF_LAYERS.contains(id))
        .collect();
    if layers.is_empty() {
        return not_evaluated_because("no performance layer is enabled at or below this tier");
    }
    let measured = layers.iter().all(|id| {
        ctx.runs
            .iter()
            .any(|run| run.layer == *id && run.outcome == Outcome::Passed)
    });
    fact(
        measured,
        vec!["rust-tops.yaml".into(), "gate: performance layers".into()],
    )
}

/// H-50. No `test -s` is an argument of a cargo command (a backslash
/// continuation folds it in), and at least one stands on its own.
fn artifact_own_step(ctx: &Ctx) -> Choice {
    with_workflows(ctx, |wfs, read| {
        let segs = wf_segments(wfs);
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let is_check = |pair: &[String]| pair[0] == "test" && pair[1] == "-s";
        let folded = segs
            .iter()
            .any(|seg| cargo_sub(seg).is_some() && seg.windows(2).any(is_check));
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let own = segs.iter().any(|seg| seg.len() >= 2 && is_check(&seg[..2]));
        if !folded && !own {
            return not_evaluated_because("no test -s artifact check in a workflow");
        }
        fact(!folded, read)
    })
}

/// The job ids of the drop-in workflow `cargo tops init` writes.
pub(crate) fn floor_jobs() -> Vec<String> {
    parse_yaml(profiles::WORKFLOW_YML)
        .ok()
        .and_then(|doc| {
            doc.get("jobs")
                .and_then(Value::as_object)
                .map(|jobs| jobs.keys().cloned().collect())
        })
        .unwrap_or_default()
}

/// H-52. Every job of the drop-in workflow is still a job somewhere.
fn drop_in_floor(ctx: &Ctx) -> Choice {
    let floor = floor_jobs();
    if floor.is_empty() {
        return not_evaluated_because("the drop-in workflow template did not parse");
    }
    with_workflows(ctx, |wfs, read| {
        let present: Vec<&str> = wfs.iter().flat_map(jobs).map(|(id, _)| id).collect();
        fact(floor.iter().all(|id| present.contains(&id.as_str())), read)
    })
}

fn env_values<'v>(wf: &'v Workflow, key: &'v str) -> impl Iterator<Item = &'v str> {
    let job_values = jobs(wf).flat_map(|(_, job)| {
        std::iter::once(job.get("env")).chain(steps(job).iter().map(|step| step.get("env")))
    });
    std::iter::once(wf.doc.get("env"))
        .chain(job_values)
        .flatten()
        .filter_map(move |env| env.get(key))
        .filter_map(Value::as_str)
}

/// H-53. `-D warnings` has no second site: not in workflow `RUSTFLAGS`, Cargo
/// config rustflags, or `Cargo.toml` `[lints.rust] warnings`.
fn single_deny_site(ctx: &Ctx) -> Choice {
    let mut read = Vec::new();
    let mut extra = false;
    if let Some(manifest) = read_toml(ctx.dir, "Cargo.toml", &mut read) {
        extra |= manifest_lint(&manifest, "rust", &["warnings"], &["deny", "forbid"]);
    }
    extra |= sets_level(&cargo_config_tokens(ctx.dir, &mut read), DENY, "warnings");
    match &ctx.workflows {
        Workflows::Absent => {}
        Workflows::Broken(err) => {
            return not_evaluated_owned(format!("workflow did not parse: {err}"))
        }
        Workflows::Parsed(wfs) => {
            read.extend(wfs.iter().map(|wf| wf.rel.clone()));
            extra |= wfs.iter().any(|wf| {
                env_values(wf, "RUSTFLAGS")
                    .any(|flags| sets_level(&flag_tokens(flags), DENY, "warnings"))
            });
        }
    }
    if read.is_empty() {
        return not_evaluated_because("no Cargo.toml, Cargo config, or workflow to read");
    }
    fact(!extra, read)
}

/// Every lint group a manifest or a flag can name. A manifest key is the bare
/// name; a flag names the tool (`clippy::pedantic`), which `group_member`
/// strips.
const GROUP_NAMES: [&str; 11] = [
    "warnings",
    "all",
    "correctness",
    "suspicious",
    "style",
    "complexity",
    "perf",
    "pedantic",
    "restriction",
    "nursery",
    "cargo",
];

/// Clippy's group membership for every lint the strict table turns on, and
/// whether the lint is warn by default so `-A warnings` lowers it. A group
/// lowers only the table lints it actually contains: `clippy::cargo` contains
/// none of them, and `clippy::all` does not contain the pedantic or
/// restriction rows. `every_table_lint_has_a_group_entry` keeps this in step
/// with the table.
const LINT_GROUPS: [(&str, &[&str], bool); 33] = [
    ("ptr_arg", &["all", "style"], true),
    ("too_many_arguments", &["all", "complexity"], true),
    ("redundant_clone", &["all", "perf"], true),
    ("needless_pass_by_value", &["pedantic"], false),
    ("implicit_clone", &["pedantic"], false),
    ("missing_errors_doc", &["pedantic"], false),
    ("needless_collect", &["pedantic"], false),
    ("missing_panics_doc", &["pedantic"], false),
    ("missing_assert_message", &["pedantic"], false),
    ("fn_params_excessive_bools", &["pedantic"], false),
    ("struct_excessive_bools", &["pedantic"], false),
    ("wildcard_imports", &["pedantic"], false),
    ("cast_possible_truncation", &["pedantic"], false),
    ("cast_sign_loss", &["pedantic"], false),
    ("too_many_lines", &["pedantic"], false),
    ("unwrap_used", &["restriction"], false),
    ("expect_used", &["restriction"], false),
    ("panic_in_result_fn", &["restriction"], false),
    ("indexing_slicing", &["restriction"], false),
    ("let_underscore_must_use", &["restriction"], false),
    ("panic", &["restriction"], false),
    ("allow_attributes", &["restriction"], false),
    ("allow_attributes_without_reason", &["restriction"], false),
    ("undocumented_unsafe_blocks", &["restriction"], false),
    ("multiple_unsafe_ops_per_block", &["restriction"], false),
    ("clone_on_ref_ptr", &["restriction"], false),
    ("rc_buffer", &["restriction"], false),
    ("exhaustive_enums", &["restriction"], false),
    ("string_add", &["restriction"], false),
    ("dbg_macro", &["restriction"], false),
    ("todo", &["restriction"], false),
    ("print_stdout", &["restriction"], false),
    ("print_stderr", &["restriction"], false),
];

/// Whether `group` (bare or `clippy::`-prefixed) contains `lint`. `warnings`
/// is the warn-by-default set, which is `clippy::all` and not the groups the
/// table names itself.
fn group_member(group: &str, lint: &str) -> bool {
    let group = group.strip_prefix("clippy::").unwrap_or(group);
    match group {
        "warnings" => LINT_GROUPS
            .iter()
            .any(|(name, _, warning)| *name == lint && *warning),
        _ => LINT_GROUPS
            .iter()
            .any(|(name, groups, _)| *name == lint && groups.contains(&group)),
    }
}
/// Cargo config files under a project directory and under `CARGO_HOME`, in
/// the order cargo merges them: the legacy file first, `config.toml` after.
const PROJECT_CONFIGS: [&str; 2] = [".cargo/config", ".cargo/config.toml"];
const HOME_CONFIGS: [&str; 2] = ["config", "config.toml"];
const ALLOW_FLAGS: [&str; 2] = ["--allow", "-A"];

/// The instance directory made absolute and symlink-free, or the problem that
/// says why it could not be.
fn instance_dir(dir: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    fs::canonicalize(&absolute).map_err(|err| format!("{}: {err}", absolute.display()))
}

fn home_config_dir() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")))
}

/// Every config file the floor reads: both names in the home directory and in
/// every ancestor of the canonical instance. The floor is fail-closed and does
/// not model cargo's precedence — a legacy `config` beats `config.toml` in one
/// directory, and `[target.*]` beats `[build]` — so a lowering in any of them
/// fails even where a nearer file or a later raising token would win in a real
/// build. That closes every precedence case, found or not.
fn cargo_config_files(start: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = home_config_dir()
        .into_iter()
        .flat_map(|home| HOME_CONFIGS.iter().map(move |rel| home.join(rel)))
        .collect();
    let mut ancestors: Vec<&Path> = start.ancestors().collect();
    ancestors.reverse();
    files.extend(
        ancestors
            .into_iter()
            .flat_map(|dir| PROJECT_CONFIGS.iter().map(move |rel| dir.join(rel))),
    );
    files.retain(|file| file.is_file());
    files
}

fn config_file_flags(file: &Path) -> Vec<String> {
    fs::read_to_string(file)
        .ok()
        .and_then(|raw| raw.parse::<toml::Table>().ok())
        .map(|table| rustflags_tokens(&table))
        .unwrap_or_default()
}

/// One `rustflags` token and the file or variable that carries it.
struct FlagOrigin {
    token: String,
    source: String,
}

/// Cargo's rustflags variables: the two the compiler reads, the `[build]`
/// override, and every per-target `[target.*]` override. The floor reads them
/// all, fail-closed, and names the one that lowers.
fn env_flag_var(key: &str) -> bool {
    matches!(
        key,
        "RUSTFLAGS" | "CARGO_ENCODED_RUSTFLAGS" | "CARGO_BUILD_RUSTFLAGS"
    ) || (key.starts_with("CARGO_TARGET_") && key.ends_with("_RUSTFLAGS"))
}

fn env_flags() -> Vec<FlagOrigin> {
    let vars = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    env_flags_from(vars)
}

/// Sorted by variable name, so a run reads the same order and names the same
/// variable every time; each variable's own tokens stay in order, so a
/// separate `-A` and its lint stay adjacent.
fn env_flags_from(mut vars: Vec<(String, String)>) -> Vec<FlagOrigin> {
    vars.retain(|(name, _)| env_flag_var(name));
    vars.sort();
    vars.into_iter()
        .flat_map(|(source, raw)| env_origins(&source, &raw))
        .collect()
}

fn env_origins(source: &str, raw: &str) -> Vec<FlagOrigin> {
    let tokens: Vec<String> = if source == "CARGO_ENCODED_RUSTFLAGS" {
        cargo_encoded_flag_parts(raw)
            .flat_map(flag_tokens)
            .collect()
    } else {
        flag_tokens(raw)
    };
    tokens
        .into_iter()
        .map(|token| FlagOrigin {
            token,
            source: source.to_string(),
        })
        .collect()
}

fn config_flags(start: &Path) -> Vec<FlagOrigin> {
    cargo_config_files(start)
        .into_iter()
        .flat_map(|file| {
            let source = file.display().to_string();
            config_file_flags(&file)
                .into_iter()
                .map(move |token| FlagOrigin {
                    token,
                    source: source.clone(),
                })
        })
        .collect()
}

/// Every lowering source the floor scans: the environment, then each config
/// file. The order carries no meaning; a lowering anywhere fails.
fn lowering_flags(start: &Path) -> Vec<FlagOrigin> {
    let mut flags = env_flags();
    flags.extend(config_flags(start));
    flags
}

/// The value after a flag: `-A` and `-Afoo` for short forms, `--allow` and
/// `--allow=foo` for long ones.
fn strip_flag<'a>(token: &'a str, flags: &[&str]) -> Option<&'a str> {
    flags.iter().find_map(|flag| {
        let rest = token.strip_prefix(flag)?;
        if flag.starts_with("--") {
            return rest.strip_prefix('=').or(rest.is_empty().then_some(rest));
        }
        Some(rest)
    })
}

fn covers(name: &str, lint: &str, full: &str) -> bool {
    name == lint || name == full || group_member(name, lint)
}

/// `Some(true)` for `--cap-lints allow`, `Some(false)` for another value,
/// `None` when the token is not a cap.
fn cap_value(token: &str, next: Option<&str>) -> Option<bool> {
    if token == "--cap-lints" {
        return Some(next == Some("allow"));
    }
    token
        .strip_prefix("--cap-lints=")
        .map(|value| value == "allow")
}

/// The lowering one token states for `lint`, when it does: an `-A`/`--allow`
/// naming the lint or a group that contains it, or `--cap-lints allow`.
fn lowering_token(token: &str, next: Option<&str>, lint: &str, full: &str) -> Option<String> {
    if let Some(rest) = strip_flag(token, &ALLOW_FLAGS) {
        let name = if rest.is_empty() { next? } else { rest };
        return covers(name, lint, full).then(|| {
            if rest.is_empty() {
                format!("{token} {name}")
            } else {
                token.to_string()
            }
        });
    }
    (cap_value(token, next) == Some(true)).then(|| token.to_string())
}

/// The first lowering of `lint` anywhere: the source and the token that states
/// it. A raising token never cancels one, so this is a search across every
/// source, not a precedence walk.
fn lint_lowering(flags: &[FlagOrigin], lint: &str) -> Option<(String, String)> {
    let full = format!("clippy::{lint}");
    flags.iter().enumerate().find_map(|(i, entry)| {
        let next = flags.get(i + 1).map(|entry| entry.token.as_str());
        lowering_token(&entry.token, next, lint, &full).map(|token| (entry.source.clone(), token))
    })
}

/// The level `[lints.<tool>]` or `[workspace.lints.<tool>]` gives `name`, as
/// a string or as `{ level = ... }`.
pub(crate) fn manifest_level(
    manifest: Option<&toml::Table>,
    tool: &str,
    name: &str,
) -> Option<String> {
    let manifest = manifest?;
    let tables = [
        manifest.get("lints"),
        manifest.get("workspace").and_then(|ws| ws.get("lints")),
    ];
    tables
        .iter()
        .flatten()
        .filter_map(|lints| lints.get(tool))
        .find_map(|lints| {
            let value = lints.get(name)?;
            value
                .as_str()
                .or_else(|| value.get("level").and_then(toml::Value::as_str))
                .map(str::to_string)
        })
}

/// The workspace root manifest, when `dir`'s own manifest defers its table
/// with `[lints] workspace = true`. `dir` is canonical: a relative `.` has no
/// parent to walk to, and a symlink has the wrong ones.
fn member_workspace(
    dir: &Path,
    manifest: Option<&toml::Table>,
    read: &mut Vec<String>,
) -> Option<toml::Table> {
    let deferred = manifest
        .and_then(|m| m.get("lints"))
        .and_then(|lints| lints.get("workspace"))
        .and_then(toml::Value::as_bool)
        == Some(true);
    if !deferred {
        return None;
    }
    dir.ancestors()
        .skip(1)
        .filter_map(|ancestor| read_toml(ancestor, "Cargo.toml", read))
        .find(|table| table.get("workspace").is_some())
}

/// Whether a manifest group at `allow` lowers `lint`. Only the groups that
/// contain the lint count, so `all = "allow"` leaves the pedantic and
/// restriction rows alone and `cargo = "allow"` lowers nothing.
fn group_lowered(
    lint: &str,
    manifest: Option<&toml::Table>,
    workspace: Option<&toml::Table>,
) -> bool {
    GROUP_NAMES.iter().any(|group| {
        group_member(group, lint)
            && ["clippy", "rust"].iter().any(|tool| {
                manifest_level(manifest, tool, group).as_deref() == Some("allow")
                    || manifest_level(workspace, tool, group).as_deref() == Some("allow")
            })
    })
}

/// `all` at warn or deny in the instance or workspace table enables the group
/// members the table does not name itself.
fn all_group_enabled(manifest: Option<&toml::Table>, workspace: Option<&toml::Table>) -> bool {
    ["clippy", "rust"].iter().any(|tool| {
        matches!(
            manifest_level(manifest, tool, "all")
                .or_else(|| manifest_level(workspace, tool, "all"))
                .as_deref(),
            Some("warn" | "deny")
        )
    })
}

struct FloorTables<'a> {
    named: &'a BTreeSet<String>,
    all_enabled: bool,
    flags: &'a [FlagOrigin],
    manifest: Option<&'a toml::Table>,
    workspace: Option<&'a toml::Table>,
}

fn lint_enabled(lint: &str, tables: &FloorTables<'_>) -> bool {
    let level = manifest_level(tables.manifest, "clippy", lint)
        .or_else(|| manifest_level(tables.workspace, "clippy", lint));
    matches!(level.as_deref(), Some("warn" | "deny"))
        || (!tables.named.contains(lint) && tables.all_enabled)
}

/// What lowers `lint` and where: the file or variable and the token.
fn lowering_source(lint: &str, tables: &FloorTables<'_>) -> Option<String> {
    lint_lowering(tables.flags, lint).map(|(source, token)| format!("{source} (`{token}`)"))
}

fn problem_line(lint: &str, source: Option<&str>, class: &str) -> String {
    match source {
        Some(source) => format!(
            "gates.lint: clippy::{lint} is lowered by {source} below the tops-strict table \
             for class {class} (PROTOCOL.md §2.3)"
        ),
        None => format!(
            "gates.lint: clippy::{lint} is missing, allowed or capped below the tops-strict table \
             for class {class} (PROTOCOL.md §2.3)"
        ),
    }
}

fn lint_problem(lint: &str, tables: &FloorTables<'_>, class: &str) -> Option<String> {
    let source = lowering_source(lint, tables);
    let grouped = group_lowered(lint, tables.manifest, tables.workspace);
    if lint_enabled(lint, tables) && source.is_none() && !grouped {
        return None;
    }
    Some(problem_line(lint, source.as_deref(), class))
}

/// Strict-table lint floor (L3): refuses a lint the class-filtered table sets
/// to warn or deny that is missing, set to `allow`, or lowered by a group, a
/// flag or `--cap-lints allow`, when `enforce` is set. The floor is
/// fail-closed: it reads `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, and the
/// `[build]`/`[target.*]` rustflags of both `.cargo` config names from the home
/// directory down to the instance, and a lowering in any of them fails rather
/// than model cargo's precedence: a lowering anywhere fails, because
/// a legacy `config` shadowing `config.toml` and `[target.*]` outranking
/// `[build]` are precedence rules a pass would depend on.
pub(crate) fn strict_lint_floor_problems(dir: &Path, cfg: &TopsConfig) -> Vec<String> {
    if cfg.enforce.is_none() {
        return Vec::new();
    }
    let Ok(start) = instance_dir(dir) else {
        return vec![format!(
            "gates.lint: cannot resolve {} to read its [lints] table (PROTOCOL.md §2.3)",
            dir.display()
        )];
    };
    let library_only = profiles::library_only(&cfg.crate_.class);
    let required = crate::strict_lints::enabled_clippy_lints(profiles::TOPS_STRICT, library_only);
    let named = crate::strict_lints::named_clippy_lints(profiles::TOPS_STRICT, library_only);
    let exempt = crate::lint_ratchet::live_exemptions(cfg, &crate::exemptions::today());
    let mut read = Vec::new();
    let manifest = read_toml(&start, "Cargo.toml", &mut read);
    let workspace = member_workspace(&start, manifest.as_ref(), &mut read);
    let flags = lowering_flags(&start);
    let tables = FloorTables {
        named: &named,
        all_enabled: all_group_enabled(manifest.as_ref(), workspace.as_ref()),
        flags: &flags,
        manifest: manifest.as_ref(),
        workspace: workspace.as_ref(),
    };
    required
        .iter()
        .filter(|lint| {
            !exempt
                .iter()
                .any(|e| e.symbol.as_deref() == Some(lint.as_str()) && e.path == "**")
        })
        .filter_map(|lint| lint_problem(lint, &tables, &cfg.crate_.class))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    fn run(layer: &str, cmd: &str, outcome: Outcome) -> Run {
        Run {
            layer: layer.into(),
            cmd: cmd.into(),
            step: cmd.into(),
            outcome,
            note: None,
        }
    }

    #[test]
    fn a_run_with_a_note_and_no_command_ran_nothing() {
        let mut stopped = run("mutation", "", Outcome::Failed);
        assert!(stopped.ran());
        stopped.note = Some("why".to_string());
        assert!(!stopped.ran());
        stopped.cmd = "git x".to_string();
        assert!(stopped.ran());
        assert!(run("unit", "cargo nextest", Outcome::Passed).ran());
    }

    fn ctx_with<'a>(cfg: &'a TopsConfig, runs: &'a [Run]) -> Ctx<'a> {
        Ctx {
            dir: Path::new("."),
            cfg,
            yaml: Value::Null,
            max_tier: 1,
            runs,
            artifacts: Path::new("target/rust-tops"),
            started: SystemTime::now(),
            workflows: Workflows::Absent,
        }
    }

    fn cfg() -> TopsConfig {
        serde_saphyr::from_str(include_str!("../templates/rust-tops.example.yaml"))
            .expect("template parses")
    }

    #[test]
    fn fmt_at_tier_zero_is_not_evaluated_when_a_workflow_does_not_parse() {
        let cfg = cfg();
        let ctx = Ctx {
            workflows: Workflows::Broken("ci.yml: bad".into()),
            ..ctx_with(&cfg, &[])
        };
        let Choice::NotEvaluated { reason, .. } = fmt_is_tier0(&ctx) else {
            panic!("a workflow that does not parse is not a verdict");
        };
        assert_eq!(reason, "workflow did not parse: ci.yml: bad");
        let ctx = ctx_with(&cfg, &[]);
        assert!(matches!(fmt_is_tier0(&ctx), Choice::Fact { met: true, .. }));
    }

    #[test]
    fn the_shipped_pack_declares_53_laws() {
        assert_eq!(pack_law_count(profiles::LAWS_BEND), 53);
    }

    #[test]
    fn a_vacuous_run_counts_for_no_law() {
        let cfg = cfg();
        let runs = [run(
            "mutation",
            "sh -c git diff && cargo mutants --in-diff d -j 2",
            Outcome::Vacuous,
        )];
        let ctx = ctx_with(&cfg, &runs);
        assert!(matches!(tool_present(&ctx), Choice::NotEvaluated { .. }));
        assert!(matches!(baseline_green(&ctx), Choice::NotEvaluated { .. }));
        assert!(!layer_ran(&ctx, "mutation"));
    }

    #[test]
    fn crap_is_wired_only_to_a_fresh_lcov_from_a_passed_coverage_run() {
        let cfg = cfg();
        let dir =
            std::env::temp_dir().join(format!("cargo-tops-crap-wired-{}", std::process::id()));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let wired = |coverage: Outcome| {
            let runs = [
                run("coverage", "cargo llvm-cov nextest", coverage),
                run("crap", "cargo crap", Outcome::Passed),
            ];
            let ctx = Ctx {
                artifacts: &dir,
                ..ctx_with(&cfg, &runs)
            };
            matches!(crap_wires_coverage(&ctx), Choice::Fact { met: true, .. })
        };
        // The coverage run passed, but no LCOV is under the artifact dir.
        assert!(!wired(Outcome::Passed));
        fs::write(dir.join(steps::LCOV), "lcov\n").expect("write lcov");
        assert!(wired(Outcome::Passed));
        // A fresh LCOV beside a failed coverage run is not wired.
        assert!(!wired(Outcome::Failed));
        #[expect(
            clippy::let_underscore_must_use,
            reason = "already in this crate when the strict table was turned on"
        )]
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_tool_beside_a_vacuous_run_is_still_read() {
        let cfg = cfg();
        let runs = [
            run("mutation", "sh -c git diff", Outcome::Vacuous),
            run("coverage", "cargo llvm-cov nextest", Outcome::ToolMissing),
        ];
        let ctx = ctx_with(&cfg, &runs);
        assert!(matches!(
            tool_present(&ctx),
            Choice::Fact { met: false, .. }
        ));
        assert!(!layer_ran(&ctx, "coverage"));
    }

    #[test]
    fn baseline_green_reads_only_the_cargo_mutants_segment_that_ran() {
        let cfg = cfg();
        let diff_only = [run("mutation", "sh -c git merge-base", Outcome::Failed)];
        assert!(matches!(
            baseline_green(&ctx_with(&cfg, &diff_only)),
            Choice::NotEvaluated { .. }
        ));
        let skip = [run(
            "mutation",
            "sh -c git diff && cargo mutants --baseline skip --in-diff d",
            Outcome::Passed,
        )];
        assert!(matches!(
            baseline_green(&ctx_with(&cfg, &skip)),
            Choice::Fact { met: false, .. }
        ));
        let green = [run(
            "mutation",
            "sh -c git diff && cargo mutants --in-diff d -j 2",
            Outcome::Passed,
        )];
        assert!(matches!(
            baseline_green(&ctx_with(&cfg, &green)),
            Choice::Fact { met: true, .. }
        ));
    }

    #[test]
    fn every_fact_names_a_law_its_function_and_both_constructors() {
        let pack = profiles::LAWS_BEND;
        for fact in FACTS {
            assert!(
                pack.contains(&format!("\nlaw {}:\n", fact.law)),
                "{} is not a law",
                fact.law
            );
            assert!(
                pack.contains(&format!("{{{}(", fact.fun)),
                "law {} does not call {}",
                fact.law,
                fact.fun
            );
            let def = format!("def {}(x: ", fact.fun);
            let typ = pack
                .split(&def)
                .nth(1)
                .and_then(|rest| rest.split(')').next())
                .unwrap_or_else(|| panic!("{} has no one-argument def", fact.fun));
            let block = pack
                .split(&format!("type {typ} is Data:\n"))
                .nth(1)
                .and_then(|rest| rest.split("\n\n").next())
                .unwrap_or_else(|| panic!("type {typ} is missing"));
            let ctors: Vec<&str> = block
                .lines()
                .map(|line| line.trim().trim_end_matches("{}"))
                .collect();
            assert_eq!(ctors.len(), 2, "{typ} is not a two-constructor case");
            assert!(
                ctors.contains(&fact.met) && ctors.contains(&fact.unmet),
                "{typ} is {ctors:?}, not {}/{}",
                fact.met,
                fact.unmet
            );
            assert_ne!(fact.met, fact.unmet);
        }
    }

    #[test]
    fn facts_follow_pack_order() {
        let order: Vec<&str> = profiles::LAWS_BEND
            .lines()
            .filter_map(|line| {
                line.strip_prefix("law ")
                    .and_then(|rest| rest.strip_suffix(':'))
            })
            .collect();
        let positions: Vec<usize> = FACTS
            .iter()
            .map(|fact| {
                order
                    .iter()
                    .position(|law| *law == fact.law)
                    .expect("law in pack")
            })
            .collect();
        assert!(
            positions.windows(2).all(|pair| {
                #[expect(
                    clippy::indexing_slicing,
                    reason = "already in this crate when the strict table was turned on"
                )]
                let left = &pair[0];
                #[expect(
                    clippy::indexing_slicing,
                    reason = "already in this crate when the strict table was turned on"
                )]
                let right = &pair[1];
                left < right
            }),
            "FACTS out of LAWS.bend order"
        );
    }

    #[test]
    fn evidence_not_self_served_has_no_fact() {
        assert!(find("evidence_not_self_served").is_none());
        assert!(not_evaluated("evidence_not_self_served").starts_with("intent is not readable"));
    }

    #[test]
    fn segments_join_continuations_and_split_separators() {
        let run = "mkdir -p target/coverage\ncargo llvm-cov nextest --workspace \\\n  --lcov --output-path x\ntest -s x\n# comment\ncargo crap --lcov x && test -s y";
        assert_eq!(
            segments(run),
            vec![
                seg("mkdir -p target/coverage"),
                seg("cargo llvm-cov nextest --workspace --lcov --output-path x"),
                seg("test -s x"),
                seg("cargo crap --lcov x"),
                seg("test -s y"),
            ]
        );
    }

    #[test]
    fn a_continued_test_s_is_cargo_argv() {
        let segs = segments("cargo llvm-cov --lcov --output-path x \\\n  test -s x");
        assert_eq!(segs.len(), 1);
        #[expect(
            clippy::indexing_slicing,
            reason = "already in this crate when the strict table was turned on"
        )]
        let tops_idx_1265_31 = &segs[0];
        assert_eq!(cargo_sub(tops_idx_1265_31), Some("llvm-cov"));
        assert!(tops_idx_1265_31.windows(2).any(|pair| {
            #[expect(
                clippy::indexing_slicing,
                reason = "already in this crate when the strict table was turned on"
            )]
            let left = &pair[0];
            #[expect(
                clippy::indexing_slicing,
                reason = "already in this crate when the strict table was turned on"
            )]
            let right = &pair[1];
            *left == "test" && *right == "-s"
        }));
    }

    #[test]
    fn cargo_sub_skips_toolchain_flags_and_env_prefixes() {
        assert_eq!(
            cargo_sub(&seg("cargo +nightly fmt --all -- --check")),
            Some("fmt")
        );
        assert_eq!(
            cargo_sub(&seg("RUSTFLAGS=-Dwarnings cargo build")),
            Some("build")
        );
        assert_eq!(cargo_sub(&seg("cargo --locked check")), Some("check"));
        assert_eq!(cargo_sub(&seg("test -s x")), None);
    }

    #[test]
    fn lint_levels_in_every_spelling() {
        for flags in [
            "-D warnings",
            "-Dwarnings",
            "--deny warnings",
            "--deny=warnings",
            "-F warnings",
        ] {
            assert!(sets_level(&flag_tokens(flags), DENY, "warnings"), "{flags}");
        }
        assert!(!sets_level(&flag_tokens("-W warnings"), DENY, "warnings"));
        assert!(!sets_level(
            &flag_tokens("-A clippy::pedantic"),
            ENABLE,
            "clippy::pedantic"
        ));
        assert!(sets_level(
            &flag_tokens(r#"["-W", "clippy::pedantic"]"#),
            ENABLE,
            "clippy::pedantic"
        ));
    }

    #[test]
    fn versioned_channels() {
        for pinned in ["1.85", "1.99.1", "nightly-2026-10-01", "stable-2026-01-31"] {
            assert!(versioned(pinned), "{pinned}");
        }
        for loose in [
            "stable",
            "nightly",
            "beta",
            "1",
            "1.x",
            "nightly-2026-1-1",
            "{MSRV}",
        ] {
            assert!(!versioned(loose), "{loose}");
        }
    }

    #[test]
    fn toolchain_channel_reads_toml_and_legacy_files() {
        assert_eq!(
            toolchain_channel("[toolchain]\nchannel = \"1.99.1\"\n").as_deref(),
            Some("1.99.1")
        );
        assert_eq!(
            toolchain_channel("# pin\n1.85.0\n").as_deref(),
            Some("1.85.0")
        );
        assert_eq!(toolchain_channel("[toolchain]\ncomponents = []\n"), None);
    }

    #[test]
    fn manifest_lints_as_strings_and_tables() {
        let manifest: toml::Table =
            "[workspace.lints.clippy]\npedantic = { level = \"warn\", priority = -1 }\n[lints.rust]\nwarnings = \"deny\"\n"
                .parse()
                .expect("toml");
        assert!(manifest_lint(
            &manifest,
            "clippy",
            &["pedantic"],
            &["warn", "deny", "forbid"]
        ));
        assert!(manifest_lint(
            &manifest,
            "rust",
            &["warnings"],
            &["deny", "forbid"]
        ));
        let allowed: toml::Table = "[lints.clippy]\npedantic = \"allow\"\n"
            .parse()
            .expect("toml");
        assert!(!manifest_lint(
            &allowed,
            "clippy",
            &["pedantic"],
            &["warn", "deny", "forbid"]
        ));
    }

    #[test]
    fn rustflags_under_any_table() {
        let config: toml::Table =
            "[build]\nrustflags = [\"-D\", \"warnings\"]\n[target.x86_64-unknown-linux-gnu]\nrustflags = \"-W clippy::pedantic\"\n[env]\nOTHER = \"-D warnings\"\n"
                .parse()
                .expect("toml");
        assert_eq!(
            rustflags_tokens(&config),
            seg("-D warnings -W clippy::pedantic")
        );
    }

    #[test]
    fn drop_in_template_parses_to_its_floor_jobs() {
        let floor = floor_jobs();
        for id in [
            "fmt-clippy-deny",
            "nextest",
            "msrv",
            "feature-matrix",
            "coverage-crap",
        ] {
            assert!(
                floor.iter().any(|job| job == id),
                "{id} missing from {floor:?}"
            );
        }
    }

    #[test]
    fn baseline_skip_spellings() {
        assert!(skips_baseline(&seg("cargo mutants --baseline skip")));
        assert!(skips_baseline(&seg("cargo mutants --baseline=skip")));
        assert!(!skips_baseline(&seg("cargo mutants --baseline keep")));
        assert!(!skips_baseline(&seg("cargo mutants skip")));
        assert!(!skips_baseline(&seg("cargo mutants --in-diff d")));
    }

    #[test]
    fn every_init_class_has_a_section_4_row() {
        for class in [
            "library-core",
            "parser-codec",
            "no-std-embedded",
            "unsafe-kernel",
            "binary-cli",
        ] {
            assert!(class_keywords(class).is_some(), "{class}");
        }
        assert!(class_keywords("made-up").is_none());
    }

    #[test]
    fn cap_lints_allow_needs_allow_level() {
        assert_eq!(cap_value("--cap-lints", Some("allow")), Some(true));
        assert_eq!(cap_value("--cap-lints=allow", None), Some(true));
        assert_eq!(cap_value("--cap-lints", Some("warn")), Some(false));
        assert_eq!(cap_value("--cap-lints=allowish", None), Some(false));
        assert_eq!(cap_value("--cap-lints", None), Some(false));
        assert_eq!(cap_value("-A", Some("allow")), None);
    }

    fn origins(line: &str) -> Vec<FlagOrigin> {
        line.split_whitespace()
            .map(|token| FlagOrigin {
                token: token.to_string(),
                source: "RUSTFLAGS".to_string(),
            })
            .collect()
    }

    #[test]
    fn a_raising_token_never_cancels_a_lowering() {
        let flags = origins("-A clippy::unwrap_used -W clippy::unwrap_used");
        assert!(lint_lowering(&flags, "unwrap_used").is_some());
        let raising = origins("-W clippy::unwrap_used -D clippy::unwrap_used");
        assert_eq!(lint_lowering(&raising, "unwrap_used"), None);
    }
    #[test]
    fn a_group_allow_covers_the_table_lints() {
        let all = origins("-A clippy::all");
        assert!(lint_lowering(&all, "ptr_arg").is_some());
        assert_eq!(lint_lowering(&all, "unwrap_used"), None);
        let joined = origins("--allow=warnings");
        assert!(lint_lowering(&joined, "ptr_arg").is_some());
        assert_eq!(lint_lowering(&joined, "unwrap_used"), None);
        let short = origins("-Aclippy::unwrap_used");
        assert!(lint_lowering(&short, "unwrap_used").is_some());
        let other = origins("-A clippy::unwrap_used");
        assert!(lint_lowering(&other, "panic").is_none());
    }
    #[test]
    fn a_group_covers_only_its_own_lints() {
        assert!(!group_member("cargo", "unwrap_used"));
        assert!(!group_member("pedantic", "unwrap_used"));
        assert!(group_member("pedantic", "needless_pass_by_value"));
        assert!(group_member("restriction", "unwrap_used"));
        assert!(!group_member("nursery", "unwrap_used"));
        assert!(group_member("all", "ptr_arg"));
        assert!(!group_member("all", "unwrap_used"));
        assert!(group_member("warnings", "ptr_arg"));
        assert!(!group_member("warnings", "unwrap_used"));
        let cargo = origins("-A clippy::cargo");
        assert_eq!(lint_lowering(&cargo, "unwrap_used"), None);
        let pedantic = origins("-A clippy::pedantic");
        assert_eq!(lint_lowering(&pedantic, "unwrap_used"), None);
        assert!(lint_lowering(&pedantic, "needless_pass_by_value").is_some());
    }

    #[test]
    fn an_encoded_only_lowering_names_its_variable() {
        let vars = vec![(
            "CARGO_ENCODED_RUSTFLAGS".to_string(),
            "-A\u{1f}clippy::unwrap_used".to_string(),
        )];
        let flags = env_flags_from(vars);
        let (source, token) = lint_lowering(&flags, "unwrap_used").expect("lowered");
        assert_eq!(source, "CARGO_ENCODED_RUSTFLAGS");
        assert_eq!(token, "-A clippy::unwrap_used");
    }

    #[test]
    fn build_and_target_variables_lower_like_rustflags() {
        assert!(env_flag_var("CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS"));
        assert!(!env_flag_var(
            "CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTDOCFLAGS"
        ));
        assert!(!env_flag_var("RUSTDOCFLAGS"));
        let vars = vec![
            (
                "CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS".to_string(),
                "-A clippy::unwrap_used".to_string(),
            ),
            (
                "CARGO_BUILD_RUSTFLAGS".to_string(),
                "-D clippy::unwrap_used".to_string(),
            ),
        ];
        let flags = env_flags_from(vars);
        let (source, _) = lint_lowering(&flags, "unwrap_used").expect("lowered");
        assert_eq!(source, "CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS");
        let build_only = env_flags_from(vec![(
            "CARGO_BUILD_RUSTFLAGS".to_string(),
            "-A clippy::unwrap_used".to_string(),
        )]);
        assert!(lint_lowering(&build_only, "unwrap_used").is_some());
    }

    #[test]
    fn only_cargo_rustflags_variables_are_read() {
        assert!(!env_flag_var("CARGO_TARGET_FOO"));
        assert!(!env_flag_var("OTHER_RUSTFLAGS"));
        let vars = vec![
            (
                "CARGO_TARGET_FOO".to_string(),
                "-A clippy::unwrap_used".to_string(),
            ),
            (
                "RUSTDOCFLAGS".to_string(),
                "-A clippy::unwrap_used".to_string(),
            ),
            (
                "OTHER_RUSTFLAGS".to_string(),
                "-A clippy::unwrap_used".to_string(),
            ),
        ];
        assert!(
            lint_lowering(&env_flags_from(vars), "unwrap_used").is_none(),
            "a variable cargo does not read lowers nothing"
        );
    }

    #[test]
    fn every_table_lint_has_a_group_entry() {
        for library_only in [true, false] {
            for lint in crate::strict_lints::enabled_clippy_lints(
                crate::profiles::TOPS_STRICT,
                library_only,
            ) {
                assert!(
                    LINT_GROUPS.iter().any(|(name, ..)| *name == lint),
                    "{lint} needs a LINT_GROUPS entry"
                );
            }
        }
    }

    #[test]
    fn a_cap_allow_lowers_every_lint() {
        let flags = origins("--cap-lints allow --cap-lints warn");
        assert!(lint_lowering(&flags, "unwrap_used").is_some());
        let raising = origins("--cap-lints warn");
        assert_eq!(lint_lowering(&raising, "unwrap_used"), None);
        let joined = origins("--cap-lints=allow");
        assert!(lint_lowering(&joined, "unwrap_used").is_some());
    }
    #[test]
    fn config_files_are_read_from_the_home_and_every_ancestor() {
        let base = std::env::temp_dir().join(format!("tops-config-walk-{}", std::process::id()));
        fs::remove_dir_all(&base).ok();
        let home = base.join("home");
        let root = base.join("ws");
        let member = root.join("m");
        for dir in [&home, &root.join(".cargo"), &member] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::create_dir_all(root.join(".cargo")).expect("root cargo");
        fs::write(
            root.join(".cargo/config.toml"),
            "[build]\nrustflags = [\"-A\", \"clippy::unwrap_used\"]\n",
        )
        .expect("root");
        fs::write(root.join(".cargo/config"), "[net]\noffline = false\n").expect("legacy");
        fs::write(
            member.join("Cargo.toml"),
            "[package]\nname=\"m\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        let start = instance_dir(&member).expect("canonical member");
        let files = cargo_config_files(&start);
        let toml = fs::canonicalize(root.join(".cargo/config.toml")).expect("canonical config");
        assert!(files.contains(&toml), "{files:?}");
        let legacy = fs::canonicalize(root.join(".cargo/config")).expect("canonical legacy");
        assert!(files.contains(&legacy), "both names are read: {files:?}");
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn cargo_encoded_flag_parts_drop_empty_runs() {
        let parts: Vec<_> =
            cargo_encoded_flag_parts("\x1f-A\x1f\x1fclippy::unwrap_used\x1f").collect();
        assert_eq!(parts, ["-A", "clippy::unwrap_used"]);
    }

    #[test]
    fn static_lint_exemption_needs_both_symbol_and_global_path() {
        use crate::config::Enforce;
        use serde_json::json;

        let dir = std::env::temp_dir().join(format!("tops-lint-exempt-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n[lints.clippy]\nunwrap_used = \"allow\"\n",
        )
        .expect("toml");
        let mut cfg = cfg();
        cfg.enforce = Some(Enforce::Ratchet);
        cfg.exemptions = Some(json!([
            {
                "layer": "static-lint",
                "path": "src/*.rs",
                "symbol": "unwrap_used",
                "expires": "2099-06-01"
            },
            {
                "layer": "static-lint",
                "path": "**",
                "symbol": "todo",
                "expires": "2099-06-01"
            }
        ]));
        let problems = strict_lint_floor_problems(&dir, &cfg);
        fs::remove_dir_all(&dir).ok();
        assert!(
            problems.iter().any(|p| p.contains("unwrap_used")),
            "narrow path and wrong symbol must not excuse manifest allow: {problems:?}"
        );
    }

    #[test]
    fn global_static_lint_exemption_skips_that_lint_only() {
        use crate::config::Enforce;
        use serde_json::json;

        let dir =
            std::env::temp_dir().join(format!("tops-lint-exempt-global-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n[lints.clippy]\nunwrap_used = \"allow\"\ntodo = \"allow\"\n",
        )
        .expect("toml");
        let mut cfg = cfg();
        cfg.enforce = Some(Enforce::Ratchet);
        cfg.exemptions = Some(json!([{
            "layer": "static-lint",
            "path": "**",
            "symbol": "unwrap_used",
            "expires": "2099-06-01"
        }]));
        let problems = strict_lint_floor_problems(&dir, &cfg);
        fs::remove_dir_all(&dir).ok();
        assert!(
            !problems.iter().any(|p| p.contains("unwrap_used")),
            "global symbol match must excuse: {problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains("todo")),
            "other allows still fail: {problems:?}"
        );
    }

    #[test]
    fn cap_lints_allow_without_manifest_allow_still_trips() {
        use crate::config::Enforce;

        let dir = std::env::temp_dir().join(format!("tops-cap-only-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::create_dir_all(dir.join(".cargo")).expect("cargo");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"demo\"\nversion=\"0.0.0\"\n",
        )
        .expect("toml");
        fs::write(
            dir.join(".cargo/config.toml"),
            "[build]\nrustflags = [\"--cap-lints\", \"allow\"]\n",
        )
        .expect("config");
        let mut cfg = cfg();
        cfg.enforce = Some(Enforce::Ratchet);
        let problems = strict_lint_floor_problems(&dir, &cfg);
        fs::remove_dir_all(&dir).ok();
        assert!(!problems.is_empty(), "cap-lints allow must lower the floor");
        assert!(
            problems.iter().any(|p| p.contains("clippy::")),
            "{problems:?}"
        );
    }
}
