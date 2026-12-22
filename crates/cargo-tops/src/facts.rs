//! Case selection for the `laws` layer (protocol 1.1.0, §3.1).
//!
//! Each [`LawFact`] names one law of the table [`crate::laws`] embeds, its
//! verdict function, and the two constructors of its case type: `met` when the
//! adopter shows the fact the law asks for, `unmet` when it does not.
//! `choose` reads files or this gate run and returns that fact, or
//! `NotEvaluated` when there is nothing to read. Which constructor is refused
//! is the table's answer; nothing in this module knows it.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::config::TopsConfig;
use crate::lock::nearest;
use crate::profiles;
use crate::source_facts::SourceSnapshot;
use crate::steps;
pub(crate) use crate::steps::Outcome;

mod commands;
mod source;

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

impl Workflows {
    /// The parsed workflows, `None` when absent, or why they did not parse.
    fn checked(&self) -> Result<Option<&[Workflow]>, String> {
        match self {
            Self::Absent => Ok(None),
            Self::Broken(err) => Err(format!("workflow did not parse: {err}")),
            Self::Parsed(wfs) => Ok(Some(wfs)),
        }
    }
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
    /// Source facts scanned once for this laws run.
    pub source: SourceSnapshot,
}

/// `cases.json` `reason_code` for a law this release cannot read.
pub(crate) const NO_FACT_READER: &str = "no_fact_reader";

/// `cases.json` `reason_code` for a law whose reader had nothing to read
/// on this run (a layer did not run, a file was absent, a tier had no match).
pub(crate) const RUN_DEPENDENT: &str = "run_dependent";

pub(crate) enum Choice {
    Fact {
        met: bool,
        read: Vec<String>,
    },
    Args {
        args: Vec<&'static str>,
        read: Vec<String>,
    },
    NotEvaluated {
        reason: String,
        code: &'static str,
    },
}

pub(crate) struct LawFact {
    pub law: &'static str,
    pub fun: &'static str,
    pub met: &'static str,
    pub unmet: &'static str,
    pub choose: fn(&Ctx<'_>) -> Choice,
}

impl LawFact {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "LawFact::ctor selects the met or unmet case name from the law table"
    )]
    pub(crate) fn ctor(&self, met: bool) -> &'static str {
        if met {
            self.met
        } else {
            self.unmet
        }
    }
}

/// Every law this slice can read a fact for, in the table's order.
pub(crate) const FACTS: &[LawFact] = &[
    LawFact {
        law: "no_source_text_assertions",
        fun: "source_assert_verdict",
        met: "StructuralAssert",
        unmet: "SourceGrep",
        choose: source::source_assert_verdict,
    },
    LawFact {
        law: "ci_matrix_matches_class",
        fun: "class_job_verdict",
        met: "ClassJobPresent",
        unmet: "ClassJobMissing",
        choose: class_jobs,
    },
    LawFact {
        law: "no_unowned_hardening_todo",
        fun: "hardening_verdict",
        met: "HardeningOwned",
        unmet: "HardeningUnowned",
        choose: source::hardening_verdict,
    },
    LawFact {
        law: "contract_lives_near_its_owner",
        fun: "contract_verdict",
        met: "ContractNear",
        unmet: "ContractFar",
        choose: source::contract_verdict,
    },
    LawFact {
        law: "no_write_only_state",
        fun: "write_only_verdict",
        met: "FieldRead",
        unmet: "WriteOnlyField",
        choose: source::write_only_verdict,
    },
    LawFact {
        law: "fuzz_untrusted_ingress",
        fun: "fuzz_verdict",
        met: "UntrustedFuzzed",
        unmet: "UntrustedNoFuzz",
        choose: source::fuzz_verdict,
    },
    LawFact {
        law: "roundtrip_property",
        fun: "roundtrip_verdict",
        met: "RoundtripProperty",
        unmet: "FixturesOnly",
        choose: source::roundtrip_verdict,
    },
    LawFact {
        law: "constant_time_tag_cmp",
        fun: "tag_cmp_verdict",
        met: "TagConstantTime",
        unmet: "TagEqCmp",
        choose: source::tag_cmp_verdict,
    },
    LawFact {
        law: "zeroize_confidential_buffers",
        fun: "zeroize_verdict",
        met: "BufferZeroized",
        unmet: "BufferPlain",
        choose: source::zeroize_verdict,
    },
    LawFact {
        law: "pub_contract_doc_example",
        fun: "doc_verdict",
        met: "DocExampleOrSkip",
        unmet: "DocMissing",
        choose: source::doc_verdict,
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
        law: "every_cfg_target_has_a_lane",
        fun: "cfg_target_verdict",
        met: "EveryTargetLane",
        unmet: "LinuxOnlyCfg",
        choose: source::cfg_target_verdict,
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

const SOURCE_LAW_REASON: &str = "source law: needs a Rust parser (second slice)";
const NO_READER_YET: &str = "no fact to read yet";
const CFG_SITES_REASON: &str = "cfg sites live in Rust source; no source scanner in this slice";

/// Why a law with no [`LawFact`] is `not-evaluated`, by law name.
const NOT_EVALUATED_REASONS: &[(&str, &str)] = &[
    (
        "evidence_not_self_served",
        "intent is not readable: no file shows that a test was taken from the implementation",
    ),
    (
        "report_names_its_argv",
        "the only gate report is cargo-tops' own; a case chosen from it would grade the grader",
    ),
    (
        "mutant_kill_without_scar",
        "a scar is an edit to a production fn; reading it needs the diff and a Rust parser",
    ),
    ("every_cfg_is_seen_by_ci", CFG_SITES_REASON),
    (
        "job_declares_merge_semantics",
        "no written convention names blocks_merge, cadence, or die in a workflow",
    ),
    (
        "sysdeps_before_all_features",
        "which headers a build.rs probes is not in any file this gate reads",
    ),
    ("class_declared_before_edit", NO_READER_YET),
    ("no_sealed_class_data_in_side_channels", NO_READER_YET),
    ("measurement_is_isolated", NO_READER_YET),
    ("library_public_oracle", SOURCE_LAW_REASON),
    ("cap_is_named_or_it_is_a_bug", SOURCE_LAW_REASON),
];

/// The default reason for a law with no entry in [`NOT_EVALUATED_REASONS`].
const NO_FACT_REASON: &str = "no fact for this law in this release";

/// Why a law with no [`LawFact`] is `not-evaluated`.
pub(crate) fn not_evaluated(law: &str) -> &'static str {
    NOT_EVALUATED_REASONS
        .iter()
        .find(|(name, _)| *name == law)
        .map_or(NO_FACT_REASON, |(_, reason)| *reason)
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "fact builds the two-state Choice::Fact result for a law"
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
fn with_workflows(ctx: &Ctx<'_>, body: impl FnOnce(&[Workflow], Vec<String>) -> Choice) -> Choice {
    match &ctx.workflows {
        Workflows::Absent => no_workflow(ctx.dir),
        Workflows::Broken(err) => not_evaluated_owned(format!("workflow did not parse: {err}")),
        Workflows::Parsed(wfs) => body(wfs, wfs.iter().map(|wf| wf.rel.clone()).collect()),
    }
}

fn no_workflow(dir: &Path) -> Choice {
    match commands::ci_system(dir) {
        commands::CiSystem::Other => not_evaluated_because(
            "no GitHub Actions workflow; another CI system is not evaluated (Q10)",
        ),
        commands::CiSystem::None | commands::CiSystem::GitHubActions => {
            not_evaluated_because("no workflow under .github/workflows")
        }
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

/// The workflows that apply to `dir`: its own, or else the nearest
/// `.github/workflows` that holds one, up to the workspace root. Each is named
/// from `dir`.
pub(crate) fn load_workflows(dir: &Path) -> Workflows {
    nearest::inherited(dir, |at| {
        let above = at != dir;
        let prefix = if above {
            let here = dir.canonicalize().ok()?;
            nearest::shown(at, &here)
        } else {
            String::new()
        };
        let found = workflows_in(at, &prefix);
        (!matches!(found, Workflows::Absent)).then_some(found)
    })
    .map_or(Workflows::Absent, |(_, found)| found)
}

/// The workflows in `dir/.github/workflows`, each named after `prefix`.
fn workflows_in(dir: &Path, prefix: &str) -> Workflows {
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
        let rel = format!("{prefix}.github/workflows/{name}");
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

fn starts_comment(current: &str, line: &str) -> bool {
    current.is_empty() && line.starts_with('#')
}

/// The `run:` lines after dropping comments and joining backslash
/// continuations.
fn logical_lines(run: &str) -> Vec<String> {
    let mut logical = Vec::new();
    let mut current = String::new();
    for line in run.lines() {
        let trimmed = line.trim();
        if starts_comment(&current, trimmed) {
            continue;
        }
        append_line(&mut logical, &mut current, trimmed);
    }
    if !current.is_empty() {
        logical.push(current);
    }
    logical
}

fn append_line(logical: &mut Vec<String>, current: &mut String, trimmed: &str) {
    match trimmed.strip_suffix('\\') {
        Some(head) => {
            current.push_str(head);
            current.push(' ');
        }
        None => {
            current.push_str(trimmed);
            logical.push(std::mem::take(current));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Quote {
    #[default]
    None,
    Single,
    Double,
}

/// The operator before a shell segment on its logical line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum ShellOp {
    #[default]
    Start,
    And,
    Or,
    Semi,
    Pipe,
}

/// One shell command segment: its words, whether a word can expand at run
/// time, its logical line in the `run:` block, and the operator before it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ShellSegment {
    words: Vec<String>,
    opaque: bool,
    line: usize,
    op: ShellOp,
}

#[derive(Default)]
struct ShellState {
    segments: Vec<ShellSegment>,
    words: Vec<String>,
    word: String,
    in_word: bool,
    opaque: bool,
    quote: Quote,
    escape: bool,
    line: usize,
    op: ShellOp,
}

impl ShellState {
    fn step(&mut self, ch: char, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> bool {
        if self.escape {
            self.escaped(ch);
            return false;
        }
        match self.quote {
            Quote::Single => self.single(ch),
            Quote::Double => self.double(ch),
            Quote::None => return self.unquoted(ch, chars),
        }
        false
    }

    fn escaped(&mut self, ch: char) {
        self.escape = false;
        self.word_char(ch);
    }

    fn single(&mut self, ch: char) {
        if ch == '\'' {
            self.quote = Quote::None;
        } else {
            self.word_char(ch);
        }
    }

    fn double(&mut self, ch: char) {
        if ch == '"' {
            self.quote = Quote::None;
        } else if ch == '\\' {
            self.escape_next();
        } else {
            self.plain(ch);
        }
    }

    fn unquoted(&mut self, ch: char, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> bool {
        if ch.is_whitespace() {
            self.end_word();
            return false;
        }
        if self.comment(ch) {
            return true;
        }
        if self.quote_or_escape(ch) {
            return false;
        }
        if matches!(ch, ';' | '|' | '&') {
            self.operator(ch, chars);
        } else {
            self.plain(ch);
        }
        false
    }

    fn comment(&self, ch: char) -> bool {
        ch == '#' && !self.in_word
    }

    fn quote_or_escape(&mut self, ch: char) -> bool {
        match ch {
            '\'' => self.open_quote(Quote::Single),
            '"' => self.open_quote(Quote::Double),
            '\\' => self.escape_next(),
            _ => return false,
        }
        true
    }

    fn operator(&mut self, ch: char, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
        match ch {
            '&' => self.ampersand(chars),
            '|' => {
                let op = if chars.peek() == Some(&'|') {
                    chars.next();
                    ShellOp::Or
                } else {
                    ShellOp::Pipe
                };
                self.end_segment(op);
            }
            _ => self.end_segment(ShellOp::Semi),
        }
    }

    fn ampersand(&mut self, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
        if chars.peek() == Some(&'&') {
            chars.next();
            self.end_segment(ShellOp::And);
        } else {
            self.word_char('&');
        }
    }

    fn open_quote(&mut self, quote: Quote) {
        self.in_word = true;
        self.quote = quote;
    }

    fn escape_next(&mut self) {
        self.in_word = true;
        self.escape = true;
    }

    fn plain(&mut self, ch: char) {
        if matches!(ch, '$' | '`') {
            self.opaque = true;
        }
        self.word_char(ch);
    }

    fn word_char(&mut self, ch: char) {
        self.in_word = true;
        self.word.push(ch);
    }

    fn end_word(&mut self) {
        if self.in_word {
            self.words.push(std::mem::take(&mut self.word));
            self.in_word = false;
        }
    }

    fn end_segment(&mut self, next_op: ShellOp) {
        self.end_word();
        if self.words.is_empty() {
            return;
        }
        self.segments.push(ShellSegment {
            words: std::mem::take(&mut self.words),
            opaque: self.opaque,
            line: self.line,
            op: self.op,
        });
        self.op = next_op;
        self.opaque = false;
    }

    fn finish(mut self) -> Vec<ShellSegment> {
        self.end_segment(ShellOp::Start);
        self.segments
    }
}

fn split_segments(line: &str, line_no: usize) -> Vec<ShellSegment> {
    let mut state = ShellState {
        line: line_no,
        ..ShellState::default()
    };
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if state.step(ch, &mut chars) {
            break;
        }
    }
    state.finish()
}

fn shell_segments(run: &str) -> Vec<ShellSegment> {
    logical_lines(run)
        .iter()
        .enumerate()
        .flat_map(|(line_no, line)| split_segments(line, line_no))
        .collect()
}

/// Shell commands in a `run:` block: comment lines dropped, backslash
/// continuations joined, then split on unquoted `&&`, `||`, `;` and `|`.
#[cfg(test)]
pub(crate) fn segments(run: &str) -> Vec<Vec<String>> {
    shell_segments(run)
        .into_iter()
        .map(|segment| segment.words)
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

/// Whether a segment is `cargo tops gate ...`.
#[cfg(test)]
fn is_tops_gate(segment: &[String]) -> bool {
    if cargo_sub(segment) != Some("tops") {
        return false;
    }
    let mut tokens = segment.iter().skip_while(|token| token.as_str() != "tops");
    let _ = tokens.next();
    tokens.next().map(String::as_str) == Some("gate")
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

/// Every `rustflags` value in a Cargo config, as flag tokens.
fn rustflags_tokens(table: &toml::Table) -> Vec<String> {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "recursive rustflags walk carries whether the node is under rustflags"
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

fn layer_ran(ctx: &Ctx<'_>, layer: &str) -> bool {
    ctx.runs
        .iter()
        .any(|run| run.layer == layer && matches!(run.outcome, Outcome::Passed | Outcome::Failed))
}

const CORE_KEYWORDS: &[&str] = &["clippy", "nextest", "coverage"];

/// Each class's required workflow job keywords.
const CLASS_KEYWORDS: &[(&str, &[&str])] = &[
    ("library-core", CORE_KEYWORDS),
    ("library-util", CORE_KEYWORDS),
    ("binary-cli", CORE_KEYWORDS),
    ("binary-service", CORE_KEYWORDS),
    ("proc-macro", CORE_KEYWORDS),
    ("workspace-root", CORE_KEYWORDS),
    ("parser-codec", &["clippy", "nextest", "coverage", "fuzz"]),
    (
        "concurrency-runtime",
        &["clippy", "nextest", "coverage", "miri", "loom"],
    ),
    (
        "unsafe-kernel",
        &["clippy", "nextest", "coverage", "miri", "kani", "callgrind"],
    ),
    (
        "ffi-bridge",
        &["clippy", "nextest", "coverage", "fuzz", "miri"],
    ),
    (
        "no-std-embedded",
        &["clippy", "nextest", "coverage", "miri"],
    ),
];

/// H-06. Jobs a class must show, from §4 ("required" in the fuzz, Miri,
/// Kani and Callgrind columns; loom for concurrency-runtime) on top of the
/// §17 jobs every PR runs.
pub(crate) fn class_keywords(class: &str) -> Option<&'static [&'static str]> {
    CLASS_KEYWORDS
        .iter()
        .find(|(name, _)| *name == class)
        .map(|(_, keywords)| *keywords)
}

fn class_jobs(ctx: &Ctx<'_>) -> Choice {
    let Some(keywords) = class_keywords(&ctx.cfg.crate_.class) else {
        return not_evaluated_owned(format!("class {} has no row in §4", ctx.cfg.crate_.class));
    };
    with_workflows(ctx, |wfs, mut read| {
        read.insert(0, "rust-tops.yaml".into());
        fact(commands::class_commands_match(wfs, keywords), read)
    })
}

/// Whether the instance enables `static-lint` at its fixed tier 0.
fn static_lint_tier0(cfg: &TopsConfig) -> bool {
    cfg.layers.iter().any(|layer| {
        layer.id == "static-lint" && layer.enabled && crate::tiers::tier_of(&layer.id) == Some(0)
    })
}

/// H-22. `static-lint` is an enabled tier-0 layer with `fmt_check`, and the
/// GitHub Actions workflows run `cargo fmt --check` or a live gate with
/// `static-lint`, unless the command is neutralized or only echoed.
fn fmt_is_tier0(ctx: &Ctx<'_>) -> Choice {
    let tier0 = static_lint_tier0(ctx.cfg);
    let fmt_check =
        yaml_at(&ctx.yaml, &["gates", "lint", "fmt_check"]).and_then(Value::as_bool) != Some(false);
    with_workflows(ctx, |wfs, mut read| {
        read.insert(0, "rust-tops.yaml".into());
        fact(
            tier0 && fmt_check && commands::fmt_workflow_gated(wfs),
            read,
        )
    })
}

/// git in `dir` with optional locks off: no read here refreshes or rewrites
/// `.git/index`.
fn read_git(dir: &Path, args: &[&str]) -> Option<(i32, Vec<u8>)> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    Some((out.status.code()?, out.stdout))
}

fn stdout_line(out: &[u8]) -> String {
    String::from_utf8_lossy(out).trim().to_string()
}

/// The single stage-0 record of `git ls-files --stage -z`, as `(mode, sha)`.
/// A merge conflict writes more than one stage and an untracked path writes
/// none; both are not a single tracked file.
fn stage_entry(out: &[u8]) -> Option<(String, String)> {
    let text = String::from_utf8_lossy(out);
    let mut records = text.split('\0').filter(|record| !record.is_empty());
    let record = records.next()?;
    if records.next().is_some() {
        return None;
    }
    let (meta, _path) = record.split_once('\t')?;
    let mut fields = meta.split(' ');
    let mode = fields.next()?.to_string();
    let sha = fields.next()?.to_string();
    let stage = fields.next()?;
    (stage == "0").then_some((mode, sha))
}

/// The single blob record of `git ls-tree -z HEAD -- <rel>`, as `(mode, sha)`.
fn tree_entry(out: &[u8]) -> Option<(String, String)> {
    let text = String::from_utf8_lossy(out);
    let mut records = text.split('\0').filter(|record| !record.is_empty());
    let record = records.next()?;
    if records.next().is_some() {
        return None;
    }
    let (meta, _path) = record.split_once('\t')?;
    let mut fields = meta.split(' ');
    let mode = fields.next()?.to_string();
    if fields.next()? != "blob" {
        return None;
    }
    let sha = fields.next()?.to_string();
    Some((mode, sha))
}

/// Whether the working tree holds a regular file at `rel` whose executable
/// bit agrees with `mode`. A symlink is never a regular file, even when its
/// target hashes the same.
fn worktree_matches(top: &Path, rel: &str, mode: &str) -> bool {
    if mode != "100644" && mode != "100755" {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(top.join(rel)) else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (mode == "100755") == (meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// H-23. The nearest `Cargo.lock` is tracked and still equals `HEAD` after
/// this gate's Cargo commands, which rewrite a stale lock. When the project
/// has a `rust-tops.lock`, whose pins the crap layer holds the tool to, it
/// is tracked and equals `HEAD` too. No `rust-tops.lock` is no drift:
/// `init` does not write one.
fn lock_honesty(ctx: &Ctx<'_>) -> Choice {
    let Some((0, top)) = read_git(ctx.dir, &["rev-parse", "--show-toplevel"]) else {
        return not_evaluated_because("not a git work tree");
    };
    let top = PathBuf::from(stdout_line(&top));
    let dir = fs::canonicalize(ctx.dir).unwrap_or_else(|_| ctx.dir.to_path_buf());
    let lock = dir
        .ancestors()
        .take_while(|ancestor| ancestor.starts_with(&top))
        .map(|ancestor| ancestor.join("Cargo.lock"))
        .find(|path| path.is_file());
    let Some(lock) = lock else {
        return fact(false, vec!["Cargo.lock (absent)".into()]);
    };
    let tools = nearest::inherited(&dir, |at| {
        Some(at.join(crate::TOOL_LOCK)).filter(|path| path.is_file())
    })
    .map(|(_, path)| path);
    let read: Vec<String> = [Some(lock), tools]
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
        match honest_at(&top, &rel) {
            Ok(true) => {}
            Ok(false) => return fact(false, read),
            Err(reason) => return not_evaluated_because(reason),
        }
    }
    fact(true, read)
}

/// Whether `rel` is tracked at `HEAD`, equals it in the index and the working
/// tree, and is the same kind of file. `Err` is why git could not answer.
fn honest_at(top: &Path, rel: &str) -> Result<bool, &'static str> {
    let Some(index) = index_fact(top, rel)? else {
        return Ok(false);
    };
    let Some(head) = head_fact(top, rel)? else {
        return Ok(false);
    };
    let Some(work) = worktree_fact(top, rel)? else {
        return Ok(false);
    };
    Ok(agrees(top, rel, &index, &head, &work))
}

/// The stage-0 `(mode, sha)` the index holds for `rel`, or `None` when it is
/// not a single tracked file.
fn index_fact(top: &Path, rel: &str) -> Result<Option<(String, String)>, &'static str> {
    let Some((code, stage)) = read_git(top, &["ls-files", "--stage", "-z", "--", rel]) else {
        return Err("git did not run");
    };
    Ok((code == 0).then(|| stage_entry(&stage)).flatten())
}

/// The `(mode, sha)` `HEAD` holds for `rel`, or `None` when it is absent.
fn head_fact(top: &Path, rel: &str) -> Result<Option<(String, String)>, &'static str> {
    let Some((code, _)) = read_git(top, &["rev-parse", "--verify", "-q", "HEAD"]) else {
        return Err("git did not run");
    };
    if code != 0 {
        return Err("git diff HEAD did not answer (no commit yet?)");
    }
    let at_head = format!("HEAD:./{rel}");
    let Some((code, head)) = read_git(top, &["rev-parse", "--verify", "-q", &at_head]) else {
        return Err("git did not run");
    };
    if code != 0 {
        return Ok(None);
    }
    let head_sha = stdout_line(&head);
    let Some((code, tree)) = read_git(top, &["ls-tree", "-z", "HEAD", "--", rel]) else {
        return Err("git did not run");
    };
    let Some((head_mode, tree_sha)) = (code == 0).then(|| tree_entry(&tree)).flatten() else {
        return Ok(None);
    };
    Ok((tree_sha == head_sha).then_some((head_mode, head_sha)))
}

/// The working tree's blob sha for `rel`, or `None` when it cannot be read.
fn worktree_fact(top: &Path, rel: &str) -> Result<Option<String>, &'static str> {
    let Some((code, object)) = read_git(top, &["hash-object", "--", rel]) else {
        return Err("git did not run");
    };
    Ok((code == 0).then(|| stdout_line(&object)))
}

/// Whether the index, `HEAD` and the working tree name the same regular file
/// with the same mode.
fn agrees(
    top: &Path,
    rel: &str,
    index: &(String, String),
    head: &(String, String),
    work: &str,
) -> bool {
    index.0 == head.0 && index.1 == head.1 && work == head.1 && worktree_matches(top, rel, &head.0)
}

/// H-24. A workflow job pins or uses the declared MSRV toolchain and runs a
/// real cargo check/build/test/nextest/clippy command.
fn msrv_enforced(ctx: &Ctx<'_>) -> Choice {
    let expected = commands::is_msrv_target(ctx);
    let channel = commands::file_channel(ctx.dir);
    with_workflows(ctx, |wfs, read| {
        let Some(expected) = expected.as_deref() else {
            return not_evaluated_because("no declared MSRV or toolchain channel");
        };
        fact(
            commands::msrv_jobs_match(wfs, expected, channel.as_deref()),
            read,
        )
    })
}

/// A channel date is `YYYY-MM-DD`, with digits everywhere else.
fn dated_channel(date: &str) -> bool {
    date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// A numeric channel has two or three non-empty ASCII digit parts.
fn numeric_channel(channel: &str) -> bool {
    let parts: Vec<&str> = channel.split('.').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// `1.85`, `1.85.0`, or a dated channel such as `nightly-2026-10-01`.
fn versioned(channel: &str) -> bool {
    let channel = channel.trim();
    if let Some(date) = ["stable-", "beta-", "nightly-"]
        .iter()
        .find_map(|p| channel.strip_prefix(p))
    {
        return dated_channel(date);
    }
    numeric_channel(channel)
}

pub(crate) fn toolchain_channel(raw: &str) -> Option<String> {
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

/// The toolchain file that applies to `dir`, named from it, and its text: the
/// nearest directory up to the workspace root with a file that reads.
fn toolchain_text(dir: &Path) -> Option<(String, String)> {
    let (at, (name, raw)) = nearest::inherited(dir, |at| {
        ["rust-toolchain.toml", "rust-toolchain"]
            .into_iter()
            .find_map(|name| Some((name, fs::read_to_string(at.join(name)).ok()?)))
    })?;
    let named = if at == dir {
        name.to_string()
    } else {
        nearest::shown(&at.join(name), &dir.canonicalize().ok()?)
    };
    Some((named, raw))
}

/// H-25. A rust-toolchain file names a version; without one, every workflow
/// job that runs clippy or `cargo tops gate` installs a versioned toolchain.
fn clippy_toolchain_pinned(ctx: &Ctx<'_>) -> Choice {
    if let Some((name, raw)) = toolchain_text(ctx.dir) {
        let pinned = toolchain_channel(&raw).as_deref().is_some_and(versioned);
        return fact(pinned, vec![name]);
    }
    let absent = "rust-toolchain.toml (absent)".to_string();
    let wfs = match ctx.workflows.checked() {
        Ok(Some(wfs)) => wfs,
        Ok(None) => return no_workflow(ctx.dir),
        Err(reason) => return not_evaluated_owned(reason),
    };
    let mut read = vec![absent];
    read.extend(wfs.iter().map(|wf| wf.rel.clone()));
    fact(commands::clippy_jobs_pinned(wfs, None), read)
}

const GROUPS: [&str; 2] = ["clippy::pedantic", "clippy::restriction"];

/// H-26. No `clippy::pedantic` or `clippy::restriction` turned on as a group
/// in `rust-tops.yaml` (`gates.lint.clippy_deny`), `Cargo.toml` lints, Cargo
/// config rustflags, workflow environment, or a workflow command. Crate
/// attributes in source are not read.
fn no_pedantic_group(ctx: &Ctx<'_>) -> Choice {
    let mut read = vec!["rust-tops.yaml".to_string()];
    match commands::pedantic_group(ctx, &mut read) {
        Ok(group) => fact(!group, read),
        Err(reason) => not_evaluated_owned(reason),
    }
}

fn skips_baseline(tokens: &[String]) -> bool {
    tokens.windows(2).any(|pair| {
        pair.first().map(String::as_str) == Some("--baseline")
            && pair.get(1).map(String::as_str) == Some("skip")
    }) || tokens.iter().any(|token| token == "--baseline=skip")
}

fn gate_mutant_argvs(ctx: &Ctx<'_>) -> (Vec<ShellSegment>, Vec<String>) {
    let argvs: Vec<ShellSegment> = ctx
        .runs
        .iter()
        .filter(|run| run.layer == "mutation" && counted(run))
        .flat_map(|run| shell_segments(&run.cmd))
        .filter(|seg| cargo_sub(&seg.words) == Some("mutants"))
        .collect();
    let read = match argvs.is_empty() {
        true => Vec::new(),
        false => vec!["gate: mutation layer".to_string()],
    };
    (argvs, read)
}

fn workflow_mutant_argvs(wfs: &[Workflow]) -> Vec<ShellSegment> {
    wfs.iter()
        .flat_map(jobs)
        .flat_map(|(_, job)| steps(job))
        .filter_map(|step| step.get("run").and_then(Value::as_str))
        .flat_map(shell_segments)
        .filter(|seg| cargo_sub(&seg.words) == Some("mutants"))
        .collect()
}

fn append_workflow_mutant_argvs(
    ctx: &Ctx<'_>,
    argvs: &mut Vec<ShellSegment>,
    read: &mut Vec<String>,
) -> Result<(), String> {
    let Some(wfs) = ctx.workflows.checked()? else {
        return Ok(());
    };
    let found = workflow_mutant_argvs(wfs);
    if found.is_empty() {
        return Ok(());
    }
    read.extend(wfs.iter().map(|wf| wf.rel.clone()));
    argvs.extend(found);
    Ok(())
}

/// H-30. No `cargo mutants` argv this gate ran or a workflow runs skips the
/// baseline. A vacuous mutation run never reached `cargo mutants`.
fn baseline_green(ctx: &Ctx<'_>) -> Choice {
    let (mut argvs, mut read) = gate_mutant_argvs(ctx);
    if let Err(reason) = append_workflow_mutant_argvs(ctx, &mut argvs, &mut read) {
        return not_evaluated_owned(reason);
    }
    if argvs.is_empty() {
        return not_evaluated_because("no cargo mutants command ran or appears in a workflow");
    }
    if argvs.iter().any(|argv| skips_baseline(&argv.words)) {
        return fact(false, read);
    }
    if argvs.iter().any(|argv| argv.opaque) {
        return not_evaluated_owned(
            "a cargo mutants command contains an opaque shell expansion".into(),
        );
    }
    fact(true, read)
}

/// Each layer's artifact, under [`Ctx::artifacts`].
const ARTIFACTS: [(&str, &str); 2] = [("coverage", steps::LCOV), ("crap", steps::CRAP)];

/// H-35. Each artifact a coverage or crap run in this gate records is
/// present and nonempty.
fn record_nonempty(ctx: &Ctx<'_>) -> Choice {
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
fn tool_present(ctx: &Ctx<'_>) -> Choice {
    let runs: Vec<&Run> = ctx.runs.iter().filter(|run| counted(run)).collect();
    if runs.is_empty() {
        return not_evaluated_because("no command ran in this gate");
    }
    let met = runs.iter().all(|run| !run.outcome.lacks_tool());
    fact(met, vec!["gate: tool lookup".into()])
}

/// H-43. The crap run read an LCOV that this gate's coverage run wrote.
fn crap_wires_coverage(ctx: &Ctx<'_>) -> Choice {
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
/// flag a workflow test run uses, or a live gate runs coverage.
fn coverage_features(ctx: &Ctx<'_>) -> Choice {
    with_workflows(ctx, |wfs, read| match commands::coverage_features(wfs) {
        Some(met) => fact(met, read),
        None => {
            not_evaluated_because("workflows lack a cargo llvm-cov run or a test run to compare")
        }
    })
}

const PERF_LAYERS: [&str; 2] = ["bench-criterion", "bench-callgrind"];

/// H-46. Every enabled performance layer in range ran a command that passed.
fn perf_runner(ctx: &Ctx<'_>) -> Choice {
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

/// H-50. No `test -s` is an argument of a cargo command or chained to one on
/// the same logical line; a real standalone `test -s <path>` or a live gate
/// running coverage or crap covers the artifacts.
fn artifact_own_step(ctx: &Ctx<'_>) -> Choice {
    with_workflows(ctx, |wfs, read| match commands::artifact_check(wfs) {
        commands::ArtifactCheck::Folded => fact(false, read),
        commands::ArtifactCheck::Covered => fact(true, read),
        commands::ArtifactCheck::Missing => {
            not_evaluated_because("no test -s artifact check in a workflow")
        }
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

/// H-52. The drop-in floor jobs run real commands: an `msrv` job checks the
/// declared toolchain and `tops-gate` (or a `tops-gate-member` matrix plus a
/// `tops-gate` fan-in that needs it) runs a live full gate.
fn drop_in_floor(ctx: &Ctx<'_>) -> Choice {
    if floor_jobs().is_empty() {
        return not_evaluated_because("the drop-in workflow template did not parse");
    }
    let expected = commands::is_msrv_target(ctx);
    let channel = commands::file_channel(ctx.dir);
    with_workflows(ctx, |wfs, read| {
        fact(
            commands::drop_in_floor_ok(wfs, expected.as_deref(), channel.as_deref()),
            read,
        )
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

fn manifest_denies_warnings(ctx: &Ctx<'_>, read: &mut Vec<String>) -> bool {
    let Some(manifest) = read_toml(ctx.dir, "Cargo.toml", read) else {
        return false;
    };
    applied_level(ctx.dir, &manifest, "rust", "warnings", read)
        .is_some_and(|level| matches!(level.as_str(), "deny" | "forbid"))
}

/// H-53. `-D warnings` has no second site: not in workflow rustflags or
/// command prefixes, Cargo config rustflags, or `Cargo.toml` `[lints.rust]
/// warnings`. With no GitHub Actions workflow the workflow site cannot be read,
/// so it is not evaluated unless a file already refuses; non-GitHub CI is not
/// evaluated (Q10).
fn single_deny_site(ctx: &Ctx<'_>) -> Choice {
    let mut read = Vec::new();
    let manifest = manifest_denies_warnings(ctx, &mut read);
    let config = sets_level(
        &commands::config_flag_tokens(ctx.dir, &mut read),
        DENY,
        "warnings",
    );
    if manifest || config {
        return fact(false, read);
    }
    match &ctx.workflows {
        Workflows::Absent => no_workflow(ctx.dir),
        Workflows::Broken(err) => not_evaluated_owned(format!("workflow did not parse: {err}")),
        Workflows::Parsed(wfs) => {
            read.extend(wfs.iter().map(|wf| wf.rel.clone()));
            fact(!commands::workflow_denies_warnings(wfs), read)
        }
    }
}

/// Every group name `cargo clippy -- -W help` lists: clippy's ten and the
/// rustc groups. `warnings` is the only one that holds every lint set to
/// warn; a group holds the table lints its listing names, and a name here is
/// a group that may hold none.
const GROUP_NAMES: [&str; 23] = [
    "warnings",
    "all",
    "cargo",
    "complexity",
    "correctness",
    "nursery",
    "pedantic",
    "perf",
    "restriction",
    "style",
    "suspicious",
    "deprecated-safe",
    "future-incompatible",
    "keyword-idents",
    "let-underscore",
    "nonstandard-style",
    "refining-impl-trait",
    "rust-2018-compatibility",
    "rust-2018-idioms",
    "rust-2021-compatibility",
    "rust-2024-compatibility",
    "unknown-or-malformed-diagnostic-attributes",
    "unused",
];

/// Clippy's group membership for every lint the strict table turns on, and
/// whether the lint is warn by default so `-A warnings` lowers it.
///
/// Generated from `cargo clippy -- -W help` on clippy 0.1.99 (rustc 1.99.1),
/// "Lint groups loaded by this crate"; the `lint_groups_match_the_pinned_clippy`
/// test re-reads that listing and fails when this drifts with a toolchain
/// bump. A group lowers only the table lints its listing contains: `cargo`
/// contains none, and `all` does not contain the pedantic, restriction or
/// nursery rows.
const LINT_GROUPS: [(&str, &[&str], bool); 38] = [
    ("ptr_arg", &["all", "style"], true),
    ("too_many_arguments", &["all", "complexity"], true),
    ("needless_pass_by_value", &["pedantic"], false),
    ("implicit_clone", &["pedantic"], false),
    ("missing_errors_doc", &["pedantic"], false),
    ("unwrap_used", &["restriction"], false),
    ("expect_used", &["restriction"], false),
    ("panic_in_result_fn", &["restriction"], false),
    ("indexing_slicing", &["restriction"], false),
    ("let_underscore_must_use", &["restriction"], false),
    ("needless_collect", &["nursery"], false),
    ("panic", &["restriction"], false),
    ("missing_panics_doc", &["pedantic"], false),
    ("missing_assert_message", &["restriction"], false),
    ("allow_attributes", &["restriction"], false),
    ("allow_attributes_without_reason", &["restriction"], false),
    ("undocumented_unsafe_blocks", &["restriction"], false),
    ("multiple_unsafe_ops_per_block", &["restriction"], false),
    ("fn_params_excessive_bools", &["pedantic"], false),
    ("struct_excessive_bools", &["pedantic"], false),
    ("clone_on_ref_ptr", &["restriction"], false),
    ("redundant_clone", &["nursery"], false),
    ("rc_buffer", &["restriction"], false),
    ("exhaustive_enums", &["restriction"], false),
    ("string_add", &["restriction"], false),
    ("wildcard_imports", &["pedantic"], false),
    ("dbg_macro", &["restriction"], false),
    ("todo", &["restriction"], false),
    ("print_stdout", &["restriction"], false),
    ("print_stderr", &["restriction"], false),
    ("cast_possible_truncation", &["pedantic"], false),
    ("cast_sign_loss", &["pedantic"], false),
    ("too_many_lines", &["pedantic"], false),
    // rustc rows: group membership from the same listing, membership only.
    (
        "unsafe_op_in_unsafe_fn",
        &["rust-2024-compatibility"],
        false,
    ),
    ("missing_debug_implementations", &[], false),
    ("missing_docs", &[], false),
    ("unreachable_pub", &[], false),
    ("rust_2018_idioms", &[], false),
];

/// Whether `group` (bare or `clippy::`-prefixed, snake or kebab case)
/// contains `lint`, the table's own spelling. `warnings` holds every lint set
/// to warn by default.
fn group_member(group: &str, lint: &str) -> bool {
    let bare = group.strip_prefix("clippy::").unwrap_or(group);
    let group = bare.replace('_', "-");
    match group.as_str() {
        // `warnings` is every lint the table sets to warn or deny: the table
        // supplies the level, so every row it names is a member.
        "warnings" => LINT_GROUPS.iter().any(|(name, ..)| *name == lint),
        _ => LINT_GROUPS
            .iter()
            .any(|(name, groups, _)| *name == lint && groups.contains(&group.as_str())),
    }
}

/// Every lint name the pinned listing prints, bare and kebab-case (rustc and
/// clippy alike), as data generated from `cargo clippy -- -W help` on clippy
/// 0.1.99 (rustc 1.99.1). The floor tells a lint, which lowers only itself,
/// from a group, which lowers its members, from a name it does not know, which
/// fails closed; `the_committed_group_table_equals_the_pinned_clippy_listing`
/// re-reads the listing and fails when this drifts.
const CLIPPY_LINTS: &str = "\
    aarch64-softfloat-neon absolute-paths absolute-paths-not-starting-with-crate
    absurd-extreme-comparisons alloc-instead-of-core allow-attributes
    allow-attributes-without-reason almost-complete-range almost-swapped
    ambiguous-associated-items ambiguous-derive-helpers ambiguous-glob-imported-traits
    ambiguous-glob-imports ambiguous-glob-reexports ambiguous-import-visibilities
    ambiguous-negative-literals ambiguous-panic-imports ambiguous-wide-pointer-comparisons
    anonymous-parameters approx-constant arbitrary-source-item-ordering
    arc-with-non-send-sync arithmetic-overflow arithmetic-side-effects array-into-iter
    as-conversions as-pointer-underscore as-ptr-cast-mut as-underscore asm-sub-register
    assert-is-empty assertions-on-constants assertions-on-result-states assign-op-pattern
    assigning-clones async-fn-in-trait async-yields-async await-holding-invalid-type
    await-holding-lock await-holding-refcell-ref bad-asm-style bad-bit-mask
    bare-trait-objects big-endian-bytes binary-asm-labels bind-instead-of-map
    bindings-with-variant-name blanket-clippy-restriction-lints block-scrutinee
    blocks-in-conditions bool-assert-comparison bool-comparison bool-to-int-with-if
    borrow-as-ptr borrow-deref-ref borrow-interior-mutable-const borrowed-box box-collection
    box-default boxed-local boxed-slice-into-iter branches-sharing-code
    break-with-label-and-loop builtin-type-shadow by-ref-peekable-peek byte-char-slices
    bytes-count-to-len bytes-nth c-void-returns cargo-common-metadata
    case-sensitive-file-extension-comparisons cast-abs-to-unsigned cast-enum-constructor
    cast-enum-truncation cast-lossless cast-nan-to-int cast-possible-truncation
    cast-possible-wrap cast-precision-loss cast-ptr-alignment cast-sign-loss
    cast-slice-different-sizes cast-slice-from-raw-parts cfg-not-test
    char-indices-as-byte-indices char-lit-as-u8 chars-last-cmp chars-next-cmp
    checked-conversions chunks-exact-to-as-chunks clashing-extern-declarations
    clear-with-drain clone-on-copy clone-on-ref-ptr cloned-instead-of-copied
    cloned-ref-to-slice-refs closure-returning-async-block cmp-null cmp-owned
    coerce-container-to-any cognitive-complexity coherence-leak-check collapsible-else-if
    collapsible-if collapsible-match collapsible-str-replace collection-is-never-read
    comparison-chain comparison-to-empty conflicting-repr-hints confusable-idents
    confusing-method-to-numeric-cast const-evaluatable-unchecked const-is-empty
    const-item-interior-mutations const-item-mutation copy-iterator crate-in-macro-def
    create-dir crosspointer-transmute dangerous-implicit-autorefs
    dangling-pointers-from-locals dangling-pointers-from-temporaries dbg-macro dead-code
    dead-code-pub-in-binary debug-assert-with-mut-call decimal-bitwise-operands
    decimal-literal-representation declare-interior-mutable-const
    default-constructed-unit-structs default-instead-of-iter-empty default-numeric-fallback
    default-overrides-default-fields default-trait-access default-union-representation
    definition-in-module-root dependency-on-unit-never-type-fallback deprecated
    deprecated-cfg-attr deprecated-clippy-cfg-attr deprecated-in-future
    deprecated-llvm-intrinsic deprecated-safe-2024 deprecated-semver
    deprecated-where-clause-location deref-addrof deref-by-slicing deref-into-dyn-supertrait
    deref-nullptr derivable-impls derive-ord-xor-partial-ord derive-partial-eq-without-eq
    derived-hash-with-manual-eq disallowed-fields disallowed-macros disallowed-methods
    disallowed-names disallowed-script-idents disallowed-types diverging-sub-expression
    doc-broken-link doc-comment-double-space-linebreaks doc-include-without-cfg
    doc-lazy-continuation doc-link-code doc-link-with-quotes doc-markdown doc-nested-refdefs
    doc-overindented-list-items doc-paragraphs-missing-punctuation doc-suspicious-footnotes
    double-comparisons double-ended-iterator-last double-must-use double-negations
    double-parens drain-collect drop-bounds drop-non-drop dropping-copy-types
    dropping-references duplicate-features duplicate-macro-attributes duplicate-mod
    duplicate-tools duplicate-underscore-argument duplicated-attributes
    duration-suboptimal-units duration-subsec dyn-drop eager-transmute
    edition-2024-expr-fragment-specifier elidable-lifetime-names elided-lifetimes-in-paths
    ellipsis-inclusive-range-patterns else-if-without-else empty-docs empty-drop
    empty-enum-variants-with-brackets empty-enums empty-line-after-doc-comments
    empty-line-after-outer-attr empty-loop empty-structs-with-brackets
    enum-clike-unportable-variant enum-glob-use enum-intrinsics-non-enums enum-variant-names
    eq-op equatable-if-let erasing-op err-expect error-impl-error excessive-nesting
    excessive-precision exhaustive-enums exhaustive-structs exit expect-fun-call expect-used
    expl-impl-clone-on-copy explicit-auto-deref explicit-builtin-cfgs-in-flags
    explicit-counter-loop explicit-deref-methods explicit-into-iter-loop explicit-iter-loop
    explicit-outlives-requirements explicit-write exported-private-dependencies
    extend-with-drain extra-unused-lifetimes extra-unused-type-parameters fallible-impl-from
    ffi-unwind-calls field-reassign-with-default field-scoped-visibility-modifiers
    filetype-is-file filter-map-bool-then filter-map-identity filter-map-next filter-next
    flat-map-identity flat-map-option float-arithmetic float-cmp float-cmp-const
    float-equality-without-abs float-literal-f32-fallback fn-params-excessive-bools
    fn-to-numeric-cast fn-to-numeric-cast-any fn-to-numeric-cast-with-truncation for-kv-map
    for-loops-over-fallibles for-unbounded-range forbidden-lint-groups forget-non-drop
    forgetting-copy-types forgetting-references format-collect format-in-format-args
    format-push-string four-forward-slashes from-over-into from-raw-with-void-ptr
    from-str-radix-10 function-casts-as-integer function-item-references future-not-send
    get-first get-last-with-len get-unwrap hidden-glob-reexports host-endian-bytes
    identity-op if-let-mutex if-let-rescope if-not-else if-same-then-else
    if-then-some-else-none ifs-same-cond ignore-without-reason ignored-unit-patterns
    ill-formed-attribute-input impl-hash-borrow-with-str-and-bytes impl-trait-in-params
    impl-trait-overcaptures impl-trait-redundant-captures implicit-clone implicit-hasher
    implicit-provenance-casts implicit-return implicit-saturating-add
    implicit-saturating-sub implied-bounds-in-impls impossible-comparisons imprecise-flops
    improper-ctypes improper-ctypes-definitions improper-gpu-kernel-arg incompatible-msrv
    incomplete-features incomplete-include inconsistent-digit-grouping
    inconsistent-struct-constructor index-refutable-slice indexing-slicing
    ineffective-bit-mask ineffective-open-options ineffective-unstable-trait-impl
    inefficient-to-string infallible-destructuring-match infallible-try-from infinite-iter
    infinite-loop inherent-to-string inherent-to-string-shadow-display init-numbered-fields
    inline-always inline-asm-x86-att-syntax inline-asm-x86-intel-syntax
    inline-fn-without-body inline-modules inline-no-sanitize inline-trait-bounds
    inspect-for-each int-plus-one integer-division integer-division-remainder-used
    integer-to-ptr-transmutes internal-eq-trait-method-impls internal-features
    into-iter-on-ref into-iter-without-iter invalid-atomic-ordering invalid-doc-attributes
    invalid-from-utf8 invalid-from-utf8-unchecked invalid-macro-export-arguments
    invalid-nan-comparisons invalid-null-arguments invalid-reference-casting invalid-regex
    invalid-runtime-symbol-definitions invalid-type-param-default invalid-upcast-comparisons
    invalid-value inverted-saturating-sub invisible-characters io-other-error ip-constant
    irrefutable-let-patterns is-digit-ascii-radix items-after-statements
    items-after-test-module iter-cloned-collect iter-count iter-filter-is-ok
    iter-filter-is-some iter-kv-map iter-next-loop iter-next-slice
    iter-not-returning-iterator iter-nth iter-nth-zero iter-on-empty-collections
    iter-on-single-items iter-out-of-bounds iter-over-hash-type iter-overeager-cloned
    iter-skip-next iter-skip-zero iter-with-drain iter-without-into-iter
    iterator-step-by-zero join-absolute-paths just-underscores-and-digits
    keyword-idents-2018 keyword-idents-2024 large-assignments large-const-arrays
    large-digit-groups large-enum-variant large-futures large-include-file
    large-stack-arrays large-stack-frames large-types-passed-by-value
    late-bound-lifetime-arguments legacy-derive-helpers legacy-numeric-constants
    len-without-is-empty len-zero let-and-return let-underscore-drop let-underscore-future
    let-underscore-lock let-underscore-must-use let-underscore-untyped let-unit-value
    let-with-type-underscore lines-filter-map-ok linkedlist linker-info linker-messages
    lint-groups-priority literal-string-with-formatting-args little-endian-bytes
    long-running-const-eval lossy-float-literal
    macro-expanded-macro-exports-accessed-by-absolute-paths macro-metavars-in-unsafe
    macro-use-extern-crate macro-use-imports main-recursion malformed-diagnostic-attributes
    malformed-diagnostic-filters malformed-diagnostic-format-literals manual-abs-diff
    manual-assert manual-assert-eq manual-async-fn manual-bit-width manual-bits
    manual-c-str-literals manual-checked-ops manual-clamp manual-clear manual-contains
    manual-dangling-ptr manual-div-ceil manual-filter manual-filter-map manual-find
    manual-find-map manual-flatten manual-hash-one manual-ignore-case-cmp manual-ilog2
    manual-inspect manual-instant-elapsed manual-is-ascii-check manual-is-finite
    manual-is-infinite manual-is-multiple-of manual-is-power-of-two manual-is-variant-and
    manual-isolate-lowest-one manual-let-else manual-main-separator-str manual-map
    manual-memcpy manual-midpoint manual-next-back manual-non-exhaustive manual-noop-waker
    manual-ok-err manual-ok-or manual-option-as-slice manual-option-zip
    manual-pattern-char-comparison manual-pop-if manual-range-contains manual-range-patterns
    manual-rem-euclid manual-repeat-n manual-retain manual-rotate
    manual-saturating-arithmetic manual-slice-fill manual-slice-size-calculation
    manual-split-once manual-str-repeat manual-string-new manual-strip manual-swap
    manual-take manual-try-fold manual-unwrap-or manual-unwrap-or-default
    manual-while-let-some many-single-char-names map-all-any-identity map-clone
    map-collect-result-unit map-entry map-err-ignore map-flatten map-identity
    map-or-identity map-unit-fn map-unwrap-or map-with-unused-argument-over-ranges
    match-as-ref match-bool match-like-matches-macro match-overlapping-arm match-ref-pats
    match-result-ok match-same-arms match-single-binding match-str-case-mismatch
    match-wild-err-arm match-wildcard-for-single-variants maybe-infinite-iter mem-forget
    mem-replace-option-with-none mem-replace-option-with-some mem-replace-with-default
    mem-replace-with-uninit meta-variable-misuse method-call-on-diverging-infer-var
    min-ident-chars min-max mismatched-bit-width-type mismatched-lifetime-syntaxes
    mismatching-type-param-order misnamed-getters misplaced-diagnostic-attributes
    misrefactored-assign-op missing-abi missing-assert-message missing-asserts-for-indexing
    missing-const-for-fn missing-const-for-thread-local missing-copy-implementations
    missing-debug-implementations missing-docs missing-docs-in-private-items
    missing-enforced-import-renames missing-errors-doc missing-fields-in-debug
    missing-gpu-kernel-export-name missing-inline-in-public-items missing-panics-doc
    missing-safety-doc missing-spin-loop missing-trait-methods missing-transmute-annotations
    missing-unsafe-on-extern mistyped-literal-suffixes mixed-attributes-style
    mixed-case-hex-literals mixed-read-write-in-expression mixed-script-confusables
    mod-module-files module-inception module-name-repetitions modulo-arithmetic modulo-one
    multi-assignments multiple-bound-locations multiple-crate-versions
    multiple-inherent-impl multiple-supertrait-upcastable multiple-unsafe-ops-per-block
    must-not-suspend must-use-candidate must-use-unit mut-from-ref mut-mut mut-mutex-lock
    mut-range-bound mutable-key-type mutable-transmutes mutex-atomic mutex-integer
    naive-bytecount named-arguments-used-positionally named-asm-labels
    needless-arbitrary-self-type needless-as-bytes needless-bitwise-bool needless-bool
    needless-bool-assign needless-borrow needless-borrowed-reference
    needless-borrows-for-generic-args needless-character-iteration needless-collect
    needless-continue needless-doctest-main needless-else needless-for-each needless-ifs
    needless-late-init needless-lifetimes needless-match needless-maybe-sized
    needless-option-as-deref needless-option-take needless-parens-on-range-literals
    needless-pass-by-ref-mut needless-pass-by-value needless-pub-self needless-question-mark
    needless-range-loop needless-raw-string-hashes needless-raw-strings needless-return
    needless-return-with-question-mark needless-splitn needless-type-cast needless-update
    neg-cmp-op-on-partial-ord neg-multiply negative-feature-names never-loop
    never-type-fallback-flowing-into-unsafe new-ret-no-self new-without-default no-effect
    no-effect-replace no-effect-underscore-binding no-mangle-const-items
    no-mangle-with-rust-abi non-ascii-idents non-ascii-literal non-camel-case-types
    non-canonical-clone-impl non-canonical-partial-ord-impl non-contiguous-range-endpoints
    non-exhaustive-omitted-patterns non-fmt-panics non-local-definitions non-minimal-cfg
    non-octal-unix-permissions non-send-fields-in-send-ty non-shorthand-field-patterns
    non-snake-case non-std-lazy-statics non-upper-case-globals non-zero-suggestions
    nonminimal-bool nonnull-unchecked-on-box-ptr nonsensical-open-options
    nonstandard-macro-braces noop-method-call not-unsafe-ptr-arg-deref obfuscated-if-else
    octal-escapes ok-expect only-used-in-recursion op-ref opaque-hidden-inferred-bound
    option-as-ref-cloned option-as-ref-deref option-env-unwrap option-filter-map
    option-if-let-else option-map-or-none option-map-unit-fn option-option or-fun-call
    or-then-unwrap out-of-bounds-indexing out-of-scope-macro-calls overflowing-literals
    overlapping-range-endpoints overly-complex-bool-expr owned-cow panic panic-in-result-fn
    panicking-overflow-checks panicking-unwrap partial-pub-fields partialeq-ne-impl
    partialeq-to-none path-buf-push-overwrite path-ends-with-ext path-statements
    pathbuf-init-then-push pattern-type-mismatch patterns-in-fns-without-body
    permissions-set-readonly-false pointer-format pointers-in-nomem-asm-block
    possible-missing-comma possible-missing-else precedence precedence-bits
    print-in-format-impl print-literal print-stderr print-stdout print-with-newline
    println-empty-string private-bounds private-interfaces
    proc-macro-derive-resolution-fallback ptr-arg ptr-as-ptr ptr-cast-constness ptr-eq
    ptr-offset-by-literal ptr-offset-with-cast ptr-to-integer-transmute-in-consts
    pub-underscore-fields pub-use pub-use-of-private-extern-crate pub-with-shorthand
    pub-without-shorthand question-mark question-mark-used range-minus-one range-plus-one
    range-zip-with-len raw-borrows-via-references rc-buffer rc-clone-in-vec-init rc-mutex
    read-line-without-trim read-zero-byte-vec readonly-write-lock
    recursion-depth-exceeding-limit recursive-format-impl redundant-allocation
    redundant-as-str redundant-async-block redundant-at-rest-pattern redundant-clone
    redundant-closure redundant-closure-call redundant-closure-for-method-calls
    redundant-comparisons redundant-else redundant-feature-names redundant-field-names
    redundant-guards redundant-imports redundant-iter-cloned redundant-lifetimes
    redundant-locals redundant-pattern redundant-pattern-matching redundant-pub-crate
    redundant-semicolons redundant-slicing redundant-static-lifetimes redundant-test-prefix
    redundant-type-annotations ref-as-ptr ref-binding-to-reference ref-option ref-option-ref
    ref-patterns refining-impl-trait-internal refining-impl-trait-reachable
    regex-creation-in-loops renamed-and-removed-lints renamed-function-params repeat-once
    repeat-vec-with-capacity replace-box repr-c-enums-larger-than-int
    repr-packed-without-abi reserve-after-initialization
    resolving-to-items-shadowing-supertrait-items rest-pat-in-fully-bound-structs
    rest-pattern-accessible-field result-filter-map result-large-err
    result-map-or-into-option result-map-unit-fn result-unit-err return-and-then
    return-self-not-must-use reversed-empty-ranges rtsan-nonblocking-async
    rust-2021-incompatible-closure-captures rust-2021-incompatible-or-patterns
    rust-2021-prefixes-incompatible-syntax rust-2021-prelude-collisions
    rust-2024-guarded-string-incompatible-syntax rust-2024-incompatible-pat
    rust-2024-prelude-collisions same-functions-in-if-condition same-item-push
    same-length-and-capacity same-name-method search-is-some seek-from-current
    seek-to-start-instead-of-rewind self-assignment self-constructor-from-outer-item
    self-named-constructors self-named-module-files self-only-used-in-recursion
    semicolon-if-nothing-returned semicolon-in-expressions-from-macros
    semicolon-in-expressions-from-non-local-macros semicolon-inside-block
    semicolon-outside-block separated-literal-suffix serde-api-misuse set-contains-or-insert
    shadow-reuse shadow-same shadow-unrelated shadowing-supertrait-items
    short-circuit-statement should-implement-trait should-panic-without-expect
    significant-drop-in-scrutinee significant-drop-tightening similar-names single-call-fn
    single-char-add-str single-char-lifetime-names single-char-pattern
    single-component-path-imports single-element-loop single-match single-match-else
    single-option-map single-range-in-vec-init single-use-lifetimes size-of-in-element-count
    size-of-ref skip-while-next sliced-string-as-bytes slow-vector-initialization
    some-filter special-module-name stable-features stable-sort-primitive static-mut-refs
    std-instead-of-alloc std-instead-of-core str-split-at-newline str-to-string string-add
    string-add-assign string-extend-chars string-from-utf8-as-bytes string-lit-as-bytes
    string-lit-chars-any string-slice strlen-on-c-strings struct-excessive-bools
    struct-field-names suboptimal-flops suspicious-arithmetic-impl
    suspicious-assignment-formatting suspicious-command-arg-space suspicious-doc-comments
    suspicious-double-ref-op suspicious-else-formatting suspicious-map
    suspicious-op-assign-impl suspicious-open-options suspicious-operation-groupings
    suspicious-runtime-symbol-definitions suspicious-splitn suspicious-to-owned
    suspicious-unary-op-formatting suspicious-xor-used-as-pow swap-ptr-to-ref
    swap-with-temporary tabs-in-doc-comments tail-call-track-caller tail-expr-drop-order
    temporary-assignment test-attr-in-doctest test-unstable-lint tests-outside-test-module
    text-direction-codepoint-in-comment text-direction-codepoint-in-literal to-digit-is-some
    to-string-in-format-args to-string-trait-impl todo too-long-first-doc-paragraph
    too-many-arguments too-many-lines toplevel-ref-arg trailing-empty-array
    trait-duplication-in-bounds transmute-bytes-to-str transmute-int-to-bool
    transmute-int-to-non-zero transmute-null-to-fn transmute-ptr-to-ptr transmute-ptr-to-ref
    transmute-undefined-repr transmutes-expressible-as-ptr-casts transmuting-null
    trim-split-whitespace trivial-bounds trivial-casts trivial-numeric-casts trivial-regex
    trivially-copy-pass-by-ref try-err tuple-array-conversions type-alias-bounds
    type-complexity type-id-on-box type-repetition-in-bounds tyvar-behind-raw-pointer
    unbuffered-bytes unchecked-time-subtraction uncommon-codepoints unconditional-panic
    unconditional-recursion uncovered-param-in-projection undocumented-unsafe-blocks
    undropped-manually-drops unexpected-cfgs unfulfilled-lint-expectations
    ungated-async-fn-track-caller unicode-not-nfc unimplemented uninhabited-references
    uninhabited-static uninit-assumed-init uninit-vec uninlined-format-args unit-arg
    unit-bindings unit-cmp unit-hash unit-return-expecting-ord unknown-crate-types
    unknown-diagnostic-attributes unknown-lints unnameable-test-items unnameable-types
    unnecessary-box-returns unnecessary-cast unnecessary-clippy-cfg
    unnecessary-debug-formatting unnecessary-fallible-conversions unnecessary-filter-map
    unnecessary-find-map unnecessary-first-then-check unnecessary-fold
    unnecessary-get-then-check unnecessary-join unnecessary-lazy-evaluations
    unnecessary-literal-bound unnecessary-literal-unwrap unnecessary-map-on-constructor
    unnecessary-map-or unnecessary-min-or-max unnecessary-mut-passed unnecessary-operation
    unnecessary-option-map-or-else unnecessary-owned-empty-strings unnecessary-rest-pattern
    unnecessary-result-map-or-else unnecessary-safety-comment unnecessary-safety-doc
    unnecessary-self-imports unnecessary-semicolon unnecessary-sort-by
    unnecessary-struct-initialization unnecessary-to-owned unnecessary-trailing-comma
    unnecessary-transmutes unnecessary-unwrap unnecessary-unwrap-unchecked unnecessary-wraps
    unneeded-field-pattern unneeded-struct-pattern unneeded-wildcard-pattern
    unnested-or-patterns unpredictable-function-pointer-comparisons
    unqualified-local-imports unreachable unreachable-cfg-select-predicates unreachable-code
    unreachable-patterns unreachable-pub unreadable-literal unsafe-attr-outside-unsafe
    unsafe-code unsafe-derive-deserialize unsafe-op-in-unsafe-fn unsafe-removed-from-name
    unseparated-literal-suffix unsound-collection-transmute unstable-features
    unstable-name-collisions unstable-syntax-pre-expansion unsupported-calling-conventions
    unused-allocation unused-assignments unused-associated-type-bounds unused-async
    unused-async-trait-impl unused-attributes unused-braces unused-comparisons
    unused-crate-dependencies unused-doc-comments unused-enumerate-index
    unused-extern-crates unused-features unused-format-specs unused-import-braces
    unused-imports unused-io-amount unused-labels unused-lifetimes unused-macro-rules
    unused-macros unused-must-use unused-mut unused-parens unused-peekable
    unused-qualifications unused-result-ok unused-results unused-rounding unused-self
    unused-trait-names unused-unit unused-unsafe unused-variables unused-visibilities
    unusual-byte-groupings unwrap-in-result unwrap-or-default unwrap-used
    upper-case-acronyms use-debug use-self used-underscore-binding used-underscore-items
    useless-asref useless-attribute useless-borrows-in-formatting useless-concat
    useless-conversion useless-deprecated useless-format useless-let-if-seq
    useless-nonzero-new-unchecked useless-ptr-null-checks useless-transmute useless-vec
    uses-power-alignment varargs-without-pattern variant-size-differences vec-box
    vec-init-then-push vec-resize-to-zero verbose-bit-mask verbose-file-reads
    volatile-composites waker-clone-wake warnings while-float while-immutable-condition
    while-let-loop while-let-on-iterator while-true wildcard-dependencies
    wildcard-enum-match-arm wildcard-imports wildcard-in-or-patterns with-capacity-zero
    write-literal write-with-newline writeln-empty-string wrong-self-convention
    wrong-transmute zero-divided-by-zero zero-prefixed-literal zero-ptr
    zero-repeat-side-effects zero-sized-map-values zombie-processes zst-offset
";

/// Whether `name` is a lint the pinned listing prints (`clippy::` optional,
/// snake or kebab case).
fn known_lint(name: &str) -> bool {
    let kebab = name.replace('_', "-");
    let bare = kebab.strip_prefix("clippy::").unwrap_or(&kebab);
    CLIPPY_LINTS.split_whitespace().any(|lint| lint == bare)
}

/// What a flag or a manifest key names for one lint.
enum Cover {
    /// The lint itself.
    Exact,
    /// A group the pinned listing shows contains the lint.
    Group,
    /// A name the pinned listing does not show as a group. The floor treats it
    /// as lowering every table lint and says so.
    Unknown,
}

fn cover(name: &str, lint: &str, full: &str) -> Option<Cover> {
    // rustc and clippy treat `-` and `_` as the same character in a lint name:
    // `-A clippy::unwrap-used` lowers `unwrap_used`, and `-A rust-2018-idioms`
    // lowers `rust_2018_idioms`. `lint` is the table's snake-case spelling and
    // `full` its `clippy::` form, so both sides are normalised once.
    let as_written = name.replace('-', "_");
    let bare = name.strip_prefix("clippy::").unwrap_or(name);
    if as_written == full || bare.replace('-', "_") == lint {
        return Some(Cover::Exact);
    }
    let group = bare.replace('_', "-");
    if GROUP_NAMES.contains(&group.as_str()) {
        return group_member(&group, lint).then_some(Cover::Group);
    }
    if known_lint(name) {
        return None;
    }
    Some(Cover::Unknown)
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

/// The level a `--cap-lints` token sets for every lint, and `None` when the
/// token is not a cap. `--cap-lints <level>` and `--cap-lints=<level>` alike.
fn cap_level(token: &str, next: Option<&str>) -> Option<String> {
    if token == "--cap-lints" {
        return next.map(str::to_string);
    }
    token.strip_prefix("--cap-lints=").map(str::to_string)
}

/// The lowering one token states for `lint`, when it does: an `-A`/`--allow`
/// naming the lint or a group that contains it, or a `--cap-lints` below the
/// level the row asks for.
fn lowering_token(
    token: &str,
    next: Option<&str>,
    lint: &str,
    full: &str,
    want_rank: u8,
) -> Option<String> {
    if let Some(rest) = strip_flag(token, &ALLOW_FLAGS) {
        let name = if rest.is_empty() { next? } else { rest };
        let shown = if rest.is_empty() {
            format!("{token} {name}")
        } else {
            token.to_string()
        };
        return match cover(name, lint, full)? {
            Cover::Unknown => Some(format!(
                "{shown}, a name the pinned clippy listing does not show as a group; \
                 treated as lowering every table lint"
            )),
            Cover::Exact | Cover::Group => Some(shown),
        };
    }
    let cap = cap_level(token, next)?;
    (level_rank(&cap) < want_rank).then(|| token.to_string())
}

/// The first lowering of `lint` anywhere: the source and the token that states
/// it. A raising token never cancels one, so this is a search across every
/// source, not a precedence walk.
fn lint_lowering(flags: &[FlagOrigin], lint: &str, want_rank: u8) -> Option<(String, String)> {
    let full = format!("clippy::{lint}");
    flags.iter().enumerate().find_map(|(i, entry)| {
        let next = flags.get(i + 1).map(|entry| entry.token.as_str());
        lowering_token(&entry.token, next, lint, &full, want_rank)
            .map(|token| (entry.source.clone(), token))
    })
}

/// How strict a lint level is. The table's rows are `warn` or `deny`; a
/// manifest at the same rank or above satisfies the row, so `forbid` does.
fn level_rank(level: &str) -> u8 {
    match level {
        "warn" => 1,
        // `forbid` is a `deny` that also refuses a nested lowering, and the
        // floor asks whether the manifest is below the row, not which of the
        // two the row spells.
        "deny" | "forbid" => 2,
        // `allow`, and a level the floor does not know, are not a pass.
        _ => 0,
    }
}

/// The level a manifest gives `name` in `tool`'s own `[lints]` table, as a
/// string or as `{ level = ... }`. `applied_level` adds the workspace table
/// that applies to the crate; the floor, `init` and the laws read through
/// these.
pub(crate) fn manifest_level(
    manifest: Option<&toml::Table>,
    tool: &str,
    name: &str,
) -> Option<String> {
    // Only the crate's own `[lints] table applies to it: a package that is
    // also a root inherits `[workspace.lints]` through its own defer line,
    // which `workspace_table` resolves.
    table_level(
        manifest
            .and_then(|manifest| manifest.get("lints"))
            .and_then(toml::Value::as_table),
        tool,
        name,
    )
}

/// The level a `[lints]` table gives `name` in `tool`, as a string or as
/// `{ level = ... }`. `workspace_table` hands out the `[lints]` table itself,
/// so this reader serves both a manifest's own table and a workspace's.
pub(crate) fn table_level(lints: Option<&toml::Table>, tool: &str, name: &str) -> Option<String> {
    // A key is matched under either spelling: `missing-docs` and `missing_docs`
    // name the same lint, and so do `rust-2018-idioms` and `rust_2018_idioms`.
    // Cargo accepts both spellings in one table, so a row held at `allow` in
    // one spelling and `warn` in the other is the lower level: the floor takes
    // the lowest rank it finds.
    let entries = lints?.get(tool)?.as_table()?;
    let want = name.replace('-', "_");
    entries
        .iter()
        .filter(|(key, _)| key.replace('-', "_") == want)
        .filter_map(|(_, value)| level_of(value))
        .min_by_key(|level| level_rank(level))
}

/// A manifest entry's level: a bare string, or the `level` of an inline table
/// like `{ level = "allow", priority = 1 }`.
pub(crate) fn level_of(value: &toml::Value) -> Option<String> {
    value
        .as_str()
        .or_else(|| value.get("level").and_then(toml::Value::as_str))
        .map(str::to_string)
}

/// The level a manifest gives `tool`'s `name`: its own `[lints]` table, or
/// the `[workspace.lints]` table that applies to it.
pub(crate) fn applied_level(
    dir: &Path,
    manifest: &toml::Table,
    tool: &str,
    name: &str,
    read: &mut Vec<String>,
) -> Option<String> {
    let workspace = workspace_table(dir, Some(manifest), read);
    manifest_level(Some(manifest), tool, name)
        .or_else(|| table_level(workspace.as_ref(), tool, name))
}

/// Whether this manifest defers its lints to the workspace: the one line
/// cargo needs before `[workspace.lints]` applies to a package.
fn defers(manifest: &toml::Table) -> bool {
    manifest
        .get("lints")
        .and_then(|lints| lints.get("workspace"))
        .and_then(toml::Value::as_bool)
        == Some(true)
}

/// The `[workspace.lints]` table that applies to the instance: a virtual
/// root's own table (it has no package to contradict, and its members inherit
/// it), or the table of the root a package defers to with
/// `[lints] workspace = true`.
pub(crate) fn workspace_table(
    dir: &Path,
    manifest: Option<&toml::Table>,
    read: &mut Vec<String>,
) -> Option<toml::Table> {
    let own = manifest?;
    // A virtual root's table is for its members, and a package that is also a
    // root takes its own through the defer line it carries for itself.
    let virtual_root = own.get("workspace").is_some() && own.get("package").is_none();
    let own_root = own.get("workspace").is_some() && defers(own);
    match virtual_root || own_root {
        true => own
            .get("workspace")
            .and_then(|workspace| workspace.get("lints"))
            .and_then(toml::Value::as_table)
            .cloned(),
        false => member_workspace(dir, manifest, read),
    }
}

/// The workspace root manifest, when `dir`'s own manifest defers its table
/// with `[lints] workspace = true`. `dir` is canonical: a relative `.` has no
/// parent to walk to, and a symlink has the wrong ones.
fn member_workspace(
    dir: &Path,
    manifest: Option<&toml::Table>,
    read: &mut Vec<String>,
) -> Option<toml::Table> {
    if !manifest.is_some_and(defers) {
        return None;
    }
    dir.ancestors()
        .skip(1)
        .filter_map(|ancestor| read_toml(ancestor, "Cargo.toml", read))
        .find(|table| table.get("workspace").is_some())
        .and_then(|root| {
            root.get("workspace")
                .and_then(|workspace| workspace.get("lints"))
                .and_then(toml::Value::as_table)
                .cloned()
        })
}

struct FloorTables<'a> {
    flags: &'a [FlagOrigin],
    manifest: Option<&'a toml::Table>,
    workspace: Option<&'a toml::Table>,
}

/// The level the manifest itself gives `name` in `tool`: its own table, or
/// the workspace table that applies to it. Groups are read separately, so a
/// row can be named, covered, or failed by one.
fn manifest_rank(tables: &FloorTables<'_>, tool: &str, name: &str) -> Option<u8> {
    manifest_level(tables.manifest, tool, name)
        .or_else(|| table_level(tables.workspace, tool, name))
        .map(|level| level_rank(&level))
}

/// One group entry in a `[lints]` table: the tool table it sits in, its name
/// (kebab case, `clippy::` dropped), the rank it is set at, and the text that
/// names it. `unknown` marks a name the pinned listing does not show as a
/// group or a lint: it covers every row, fail closed.
#[derive(Debug)]
struct GroupRow {
    tool: &'static str,
    group: String,
    rank: u8,
    unknown: bool,
    source: String,
}

/// Every group a `[lints]` table sets, own and inherited. The floor fails a
/// row whose lint sits in a group set below the row, whatever that group's
/// priority: cargo's ordering is not modelled, for the same reason the
/// rustflags floor fails on a lowering anywhere (PROTOCOL.md §2.3).
fn manifest_groups(tables: &FloorTables<'_>) -> Vec<GroupRow> {
    let own = tables
        .manifest
        .and_then(|manifest| manifest.get("lints"))
        .and_then(toml::Value::as_table);
    let mut groups = Vec::new();
    for (lints, prefix) in [(own, ""), (tables.workspace, "workspace.")] {
        let Some(lints) = lints else { continue };
        for tool in ["rust", "clippy"] {
            let Some(entries) = lints.get(tool).and_then(toml::Value::as_table) else {
                continue;
            };
            for (name, value) in entries {
                let Some(level) = level_of(value) else {
                    continue;
                };
                let Some((group, unknown)) = group_name(name) else {
                    continue;
                };
                groups.push(GroupRow {
                    tool,
                    group: group.clone(),
                    rank: level_rank(&level),
                    unknown,
                    source: format!("`[{prefix}lints.{tool}] {group} = \"{level}\"`"),
                });
            }
        }
    }
    groups
}

/// What a `[lints]` key names: a group (known, or unknown and therefore
/// covering every row), or nothing when the name is a lint, which lowers only
/// itself and is judged by its own row.
fn group_name(name: &str) -> Option<(String, bool)> {
    let bare = name.strip_prefix("clippy::").unwrap_or(name);
    let group = bare.replace('_', "-");
    if GROUP_NAMES.contains(&group.as_str()) {
        return Some((group, false));
    }
    match known_lint(name) {
        true => None,
        false => Some((group, true)),
    }
}

/// Whether a group setting covers a row. `warnings` holds every row set to
/// warn, clippy and rustc alike. Any other group covers the rows its pinned
/// listing contains, and only those: a group that holds no table row lowers
/// nothing. An unknown group covers every row, fail closed.
fn group_covers(entry: &GroupRow, row_tool: &str, lint: &str) -> bool {
    if entry.unknown || entry.group == "warnings" {
        return true;
    }
    match entry.tool == row_tool {
        true => group_member(&entry.group, lint),
        false => false,
    }
}

/// What lowers `lint` and where: the file or variable and the token.
fn lowering_source(lint: &str, want_rank: u8, tables: &FloorTables<'_>) -> Option<String> {
    lint_lowering(tables.flags, lint, want_rank)
        .map(|(source, token)| format!("{source} (`{token}`)"))
}

fn problem_line(tool: &str, lint: &str, source: Option<&str>, class: &str) -> String {
    let name = match tool {
        "clippy" => format!("clippy::{lint}"),
        _ => lint.to_string(),
    };
    match source {
        Some(source) => format!(
            "gates.lint: {name} is lowered by {source} below the tops-strict table \
             for class {class} (PROTOCOL.md §2.3)"
        ),
        None => format!(
            "gates.lint: {name} is at a level below the tops-strict table's, or the table is \
             missing it, for class {class} (PROTOCOL.md §2.3)"
        ),
    }
}

/// One row of the table against the manifest: a row at a rank above what the
/// manifest sets, lowered by a flag, or lowered by a group it sits in, is a
/// problem.
fn row_problem(
    tool: &str,
    lint: &str,
    want: &str,
    tables: &FloorTables<'_>,
    groups: &[GroupRow],
    class: &str,
) -> Option<String> {
    let want_rank = level_rank(want);
    let group_source = groups
        .iter()
        .find(|entry| entry.rank < want_rank && group_covers(entry, tool, lint))
        .map(|entry| entry.source.clone());
    let source = lowering_source(lint, want_rank, tables).or(group_source);
    let covered = groups
        .iter()
        .filter(|entry| group_covers(entry, tool, lint))
        .map(|entry| entry.rank)
        .max();
    let best = manifest_rank(tables, tool, lint)
        .into_iter()
        .chain(covered)
        .max();
    if source.is_none() && best.is_some_and(|rank| rank >= want_rank) {
        return None;
    }
    Some(problem_line(tool, lint, source.as_deref(), class))
}

/// The rows the floor requires for a class: the class-filtered template's own
/// rows, at the level it gives them. A row the table sets to `allow` is an
/// opt-out, not a requirement, and a member of `clippy::all` the table does
/// not name is not a row (PROTOCOL.md §2.3).
fn required_rows(
    table: &str,
    class: crate::strict_lints::ClassLints,
) -> Vec<crate::strict_lints::TableRow> {
    crate::strict_lints::table_rows(table, class)
        .into_iter()
        .filter(|row| level_rank(&row.level) > 0)
        .collect()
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
    let class = match library_only {
        true => crate::strict_lints::ClassLints::Library,
        false => crate::strict_lints::ClassLints::Application,
    };
    let required = required_rows(profiles::TOPS_STRICT, class);
    let exempt = crate::lint_ratchet::live_exemptions(cfg, &crate::exemptions::today());
    let mut read = Vec::new();
    let manifest = read_toml(&start, "Cargo.toml", &mut read);
    let workspace = workspace_table(&start, manifest.as_ref(), &mut read);
    let flags = lowering_flags(&start);
    let tables = FloorTables {
        flags: &flags,
        manifest: manifest.as_ref(),
        workspace: workspace.as_ref(),
    };
    let groups = manifest_groups(&tables);
    required
        .iter()
        .filter(|row| !exempted(&exempt, &row.key))
        .filter_map(|row| {
            row_problem(
                row.tool.name(),
                &row.key,
                &row.level,
                &tables,
                &groups,
                &cfg.crate_.class,
            )
        })
        .collect()
}

/// A live whole-crate exemption naming the lint lifts its row.
fn exempted(exempt: &[crate::exemptions::Exemption], lint: &str) -> bool {
    exempt
        .iter()
        .any(|record| record.symbol.as_deref() == Some(lint) && record.path == "**")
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
    fn the_floor_requires_the_tables_own_rows_only() {
        // The rows the table names at warn or deny are required; a row at
        // `allow` is an opt-out, and a member of `clippy::all` the table does
        // not name (`ptr_arg`) is not a row at all.
        let table =
            "[lints.clippy]\nprint_stdout = \"warn\"\nall = \"deny\"\nptr_arg = \"allow\"\n";
        let rows = required_rows(table, crate::strict_lints::ClassLints::Library);
        let keys: Vec<&str> = rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["print_stdout", "all"]);
    }
    #[test]
    fn a_group_covers_only_the_rows_its_listing_holds() {
        let all = GroupRow {
            tool: "clippy",
            group: "all".to_string(),
            rank: 1,
            unknown: false,
            source: String::new(),
        };
        // `unwrap_used` is a restriction lint: `all` does not contain it.
        assert!(!group_covers(&all, "clippy", "unwrap_used"));
        // `ptr_arg` is in `all`.
        assert!(group_covers(&all, "clippy", "ptr_arg"));
        // A clippy group does not cover a rust row.
        assert!(!group_covers(&all, "rust", "unsafe_op_in_unsafe_fn"));
        // `warnings` holds every row set to warn, whatever its tool.
        let warnings = GroupRow {
            tool: "rust",
            group: "warnings".to_string(),
            rank: 0,
            unknown: false,
            source: String::new(),
        };
        assert!(group_covers(&warnings, "clippy", "unwrap_used"));
        assert!(group_covers(&warnings, "rust", "missing_docs"));
    }
    #[test]
    fn a_rustc_group_covers_the_rows_it_holds_and_an_unknown_one_every_row() {
        // A rustc group covers the rows its listing holds, and only those.
        let compat = GroupRow {
            tool: "rust",
            group: "rust-2024-compatibility".to_string(),
            rank: 0,
            unknown: false,
            source: String::new(),
        };
        assert!(group_covers(&compat, "rust", "unsafe_op_in_unsafe_fn"));
        assert!(!group_covers(&compat, "rust", "missing_docs"));
        let unused = GroupRow {
            tool: "rust",
            group: "unused".to_string(),
            rank: 0,
            unknown: false,
            source: String::new(),
        };
        assert!(!group_covers(&unused, "rust", "missing_docs"));
        // A group no table row sits in covers nothing.
        let let_underscore = GroupRow {
            tool: "rust",
            group: "let-underscore".to_string(),
            rank: 0,
            unknown: false,
            source: String::new(),
        };
        assert!(!group_covers(&let_underscore, "rust", "missing_docs"));
        // A name the listing does not know covers every row.
        let unknown = GroupRow {
            tool: "rust",
            group: "no-such-group".to_string(),
            rank: 0,
            unknown: true,
            source: String::new(),
        };
        assert!(group_covers(&unknown, "clippy", "unwrap_used"));
        assert!(group_covers(&unknown, "rust", "missing_docs"));
    }
    #[test]
    fn a_manifest_pedantic_group_is_not_a_quiet_run() {
        let dir = crate::scratch::Scratch::temp("cargo-tops-h52").expect("scratch");
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lints.clippy]\npedantic = \"warn\"\n",
        )
        .expect("manifest");
        let cfg = cfg();
        let ctx = Ctx {
            dir: &dir,
            ..ctx_with(&cfg, &[])
        };
        let Choice::Fact { met: false, .. } = no_pedantic_group(&ctx) else {
            unreachable!("a manifest `[lints.clippy] pedantic = \"warn\"` is a pedantic run");
        };
        drop(std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn a_manifest_deny_of_warnings_is_a_second_deny_site() {
        let dir = crate::scratch::Scratch::temp("cargo-tops-h53").expect("scratch");
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lints.rust]\nwarnings = \"deny\"\n",
        )
        .expect("manifest");
        let cfg = cfg();
        let ctx = Ctx {
            dir: &dir,
            ..ctx_with(&cfg, &[])
        };
        let Choice::Fact { met: false, .. } = single_deny_site(&ctx) else {
            unreachable!("a manifest `[lints.rust] warnings = \"deny\"` is a second deny site");
        };
        drop(std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn ctx_carries_the_source_snapshot_default() {
        let cfg = cfg();
        let ctx = ctx_with(&cfg, &[]);
        assert_eq!(ctx.source, SourceSnapshot::Empty);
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
            source: SourceSnapshot::Empty,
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
            unreachable!("a workflow that does not parse is not a verdict");
        };
        assert_eq!(reason, "workflow did not parse: ci.yml: bad");
        let ctx = ctx_with(&cfg, &[]);
        assert!(matches!(fmt_is_tier0(&ctx), Choice::NotEvaluated { .. }));
    }

    /// The table's law names, in order.
    fn table_names() -> Vec<String> {
        let table = crate::laws::table().expect("the embedded table");
        table.laws.into_iter().map(|law| law.law).collect()
    }

    #[test]
    fn the_shipped_pack_declares_53_laws() {
        let names = table_names();
        assert_eq!(names.len(), 53);
        let listed: Vec<&str> = include_str!("../../../laws/NAMES").lines().collect();
        assert_eq!(names, listed, "the table is not in laws/NAMES order");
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
        let dir = crate::scratch::Scratch::temp("cargo-tops-crap-wired").expect("scratch");

        drop(fs::remove_dir_all(&dir));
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

        drop(fs::remove_dir_all(&dir));
    }

    /// These two laws are about the file itself. The gate removes an earlier
    /// run's files first, so one that is absent was not written: they refuse.
    #[test]
    fn an_absent_or_empty_artifact_refuses_the_laws_about_it() {
        let cfg = cfg();
        let dir = crate::scratch::Scratch::temp("cargo-tops-record").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("mkdir");
        let runs = [
            run("coverage", "cargo llvm-cov nextest", Outcome::Failed),
            run("crap", "cargo crap", Outcome::Failed),
        ];
        let ctx = Ctx {
            artifacts: &dir,
            ..ctx_with(&cfg, &runs)
        };
        let refused = |choice: Choice| matches!(choice, Choice::Fact { met: false, .. });
        assert!(refused(record_nonempty(&ctx)));
        assert!(refused(crap_wires_coverage(&ctx)));
        fs::write(dir.join(steps::LCOV), "lcov\n").expect("write lcov");
        assert!(refused(record_nonempty(&ctx)));
        fs::write(dir.join(steps::CRAP), "").expect("empty crap");
        assert!(refused(record_nonempty(&ctx)));
        fs::write(dir.join(steps::CRAP), "{}").expect("write crap");
        assert!(!refused(record_nonempty(&ctx)));
        fs::remove_dir_all(&dir).ok();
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

    fn workflow(yaml: &str) -> Workflow {
        Workflow {
            rel: ".github/workflows/ci.yml".to_string(),
            doc: parse_yaml(yaml).expect("workflow yaml parses"),
        }
    }

    #[test]
    fn checked_workflows_read_every_state() {
        assert!(matches!(Workflows::Absent.checked(), Ok(None)));
        assert!(Workflows::Broken("bad".into()).checked().is_err());
        assert!(Workflows::Parsed(vec![workflow("jobs: {}")])
            .checked()
            .is_ok_and(|parsed| parsed.is_some_and(|wfs| wfs.len() == 1)));
    }

    #[test]
    fn artifact_check_is_judged_only_when_it_stands_alone() {
        let cfg = cfg();
        let own = workflow(
            "jobs:\n  test:\n    steps:\n      - run: test -s target/rust-tops/lcov.info\n",
        );
        let ctx = Ctx {
            workflows: Workflows::Parsed(vec![own]),
            ..ctx_with(&cfg, &[])
        };
        assert!(
            matches!(artifact_own_step(&ctx), Choice::Fact { met: true, .. }),
            "standalone test -s is its own artifact step"
        );
        let other = workflow("jobs:\n  test:\n    steps:\n      - run: test -f Cargo.toml\n");
        let ctx = Ctx {
            workflows: Workflows::Parsed(vec![other]),
            ..ctx_with(&cfg, &[])
        };
        assert!(
            matches!(artifact_own_step(&ctx), Choice::NotEvaluated { .. }),
            "a non-artifact test is not the artifact check"
        );
    }

    #[test]
    fn clippy_jobs_need_a_versioned_toolchain() {
        let pinned = workflow(
            "jobs:\n  lint:\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.99.1\n      - run: cargo clippy -- -D warnings\n",
        );
        assert!(commands::clippy_jobs_pinned(&[pinned], None));
        let unpinned =
            workflow("jobs:\n  lint:\n    steps:\n      - run: cargo clippy -- -D warnings\n");
        assert!(!commands::clippy_jobs_pinned(&[unpinned], None));
        let no_clippy = workflow(
            "jobs:\n  test:\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.99.1\n      - run: cargo test\n",
        );
        assert!(!commands::clippy_jobs_pinned(&[no_clippy], None));
    }

    #[test]
    fn parsed_workflows_pin_clippy_and_state_their_rustflags() {
        let dir = crate::scratch::Scratch::temp("cargo-tops-wf-facts").expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("dir");
        let cfg = cfg();
        let pinned = workflow(
            "jobs:\n  lint:\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.99.1\n      - run: cargo clippy\n",
        );
        let ctx = Ctx {
            dir: &dir,
            workflows: Workflows::Parsed(vec![pinned]),
            ..ctx_with(&cfg, &[])
        };
        let Choice::Fact { met: true, .. } = clippy_toolchain_pinned(&ctx) else {
            unreachable!("a versioned clippy workflow toolchain is pinned");
        };
        let deny = workflow(
            "jobs:\n  test:\n    env:\n      RUSTFLAGS: \"-D warnings\"\n    steps:\n      - run: cargo test\n",
        );
        let ctx = Ctx {
            dir: &dir,
            workflows: Workflows::Parsed(vec![deny]),
            ..ctx_with(&cfg, &[])
        };
        let Choice::Fact { met: false, .. } = single_deny_site(&ctx) else {
            unreachable!("a workflow RUSTFLAGS deny is a second deny site");
        };
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tops_gate_segments_are_recognized_only_as_the_gate_subcommand() {
        assert!(is_tops_gate(&seg("cargo tops gate --max-tier 1")));
        assert!(is_tops_gate(&seg("VAR=x cargo +1.99.1 --locked tops gate")));
        assert!(!is_tops_gate(&seg("cargo tops lock --verify")));
        assert!(!is_tops_gate(&seg("cargo tops")));
        assert!(!is_tops_gate(&seg("cargo fmt --all -- --check")));
        assert!(!is_tops_gate(&seg("echo cargo tops gate")));
    }

    fn ctx_for_workflows<'a>(cfg: &'a TopsConfig, yaml: &str) -> Ctx<'a> {
        Ctx {
            workflows: Workflows::Parsed(vec![workflow(yaml)]),
            ..ctx_with(cfg, &[])
        }
    }

    #[test]
    fn class_jobs_lets_the_gate_cover_only_tier_zero_and_one_keywords() {
        let mut library = cfg();
        library.crate_.class = "library-core".to_string();
        let gate = "jobs:\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n";
        assert!(matches!(
            class_jobs(&ctx_for_workflows(&library, gate)),
            Choice::Fact { met: true, .. }
        ));
        let labels_only = "jobs:\n  clippy:\n    steps: []\n  nextest:\n    steps: []\n  coverage:\n    steps: []\n";
        assert!(matches!(
            class_jobs(&ctx_for_workflows(&library, labels_only)),
            Choice::Fact { met: false, .. }
        ));
        let legacy = "jobs:\n  clippy:\n    steps:\n      - run: cargo clippy -- -D warnings\n  nextest:\n    steps:\n      - run: cargo nextest run\n  coverage:\n    steps:\n      - run: cargo llvm-cov nextest --lcov\n";
        assert!(matches!(
            class_jobs(&ctx_for_workflows(&library, legacy)),
            Choice::Fact { met: true, .. }
        ));
        let missing = "jobs:\n  clippy:\n    steps:\n      - run: cargo clippy -- -D warnings\n  nextest:\n    steps:\n      - run: cargo nextest run\n";
        assert!(matches!(
            class_jobs(&ctx_for_workflows(&library, missing)),
            Choice::Fact { met: false, .. }
        ));
        let mut parser = cfg();
        parser.crate_.class = "parser-codec".to_string();
        assert!(matches!(
            class_jobs(&ctx_for_workflows(&parser, gate)),
            Choice::Fact { met: false, .. }
        ));
        let echo_fuzz = "jobs:\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n  fuzz-smoke:\n    steps:\n      - run: echo ok\n";
        assert!(matches!(
            class_jobs(&ctx_for_workflows(&parser, echo_fuzz)),
            Choice::Fact { met: false, .. }
        ));
        let with_fuzz = "jobs:\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n  fuzz-smoke:\n    steps:\n      - run: cargo +nightly fuzz run target\n";
        assert!(matches!(
            class_jobs(&ctx_for_workflows(&parser, with_fuzz)),
            Choice::Fact { met: true, .. }
        ));
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one test covers the direct fmt, gate, absent, disabled, and fmt_check-off paths"
    )]
    fn fmt_is_tier0_accepts_a_gate_segment_when_static_lint_is_enabled() {
        let base_cfg = cfg();
        let gate = "jobs:\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n";
        assert!(matches!(
            fmt_is_tier0(&ctx_for_workflows(&base_cfg, gate)),
            Choice::Fact { met: true, .. }
        ));
        let direct = "jobs:\n  fmt:\n    steps:\n      - run: cargo fmt --all -- --check\n";
        assert!(matches!(
            fmt_is_tier0(&ctx_for_workflows(&base_cfg, direct)),
            Choice::Fact { met: true, .. }
        ));
        let none = "jobs:\n  test:\n    steps:\n      - run: cargo test\n";
        assert!(matches!(
            fmt_is_tier0(&ctx_for_workflows(&base_cfg, none)),
            Choice::Fact { met: false, .. }
        ));
        let no_check = "jobs:\n  fmt:\n    steps:\n      - run: cargo fmt --all\n";
        assert!(matches!(
            fmt_is_tier0(&ctx_for_workflows(&base_cfg, no_check)),
            Choice::Fact { met: false, .. }
        ));
        let other_check = "jobs:\n  other:\n    steps:\n      - run: cargo check --check\n";
        assert!(matches!(
            fmt_is_tier0(&ctx_for_workflows(&base_cfg, other_check)),
            Choice::Fact { met: false, .. }
        ));
        let mut off = cfg();
        off.layers
            .iter_mut()
            .find(|layer| layer.id == "static-lint")
            .expect("static-lint")
            .enabled = false;
        assert!(matches!(
            fmt_is_tier0(&ctx_for_workflows(&off, gate)),
            Choice::Fact { met: false, .. }
        ));
        let mut ctx = ctx_for_workflows(&base_cfg, gate);
        ctx.yaml = serde_json::json!({"gates": {"lint": {"fmt_check": false}}});
        assert!(matches!(
            fmt_is_tier0(&ctx),
            Choice::Fact { met: false, .. }
        ));
    }

    #[test]
    fn clippy_toolchain_fallback_reads_gate_jobs_too() {
        let pinned_gate = workflow(
            "jobs:\n  tops-gate:\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.99.1\n      - run: cargo tops gate --max-tier 1\n",
        );
        assert!(commands::clippy_jobs_pinned(&[pinned_gate], None));
        let unpinned_gate = workflow(
            "jobs:\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n",
        );
        assert!(!commands::clippy_jobs_pinned(&[unpinned_gate], None));
        let dynamic_gate = workflow(
            "jobs:\n  tops-gate:\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: ${{ steps.toolchain.outputs.channel }}\n      - run: cargo tops gate --max-tier 1\n",
        );
        assert!(!commands::clippy_jobs_pinned(&[dynamic_gate], None));
        let pinned_lint_unpinned_gate = workflow(
            "jobs:\n  lint:\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.99.1\n      - run: cargo clippy\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n",
        );
        assert!(!commands::clippy_jobs_pinned(
            &[pinned_lint_unpinned_gate],
            None
        ));
        let pinned_lint_and_gate = workflow(
            "jobs:\n  lint:\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.99.1\n      - run: cargo clippy\n  tops-gate:\n    steps:\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.99.1\n      - run: cargo tops gate --max-tier 1\n",
        );
        assert!(commands::clippy_jobs_pinned(&[pinned_lint_and_gate], None));
    }

    #[test]
    fn coverage_features_allow_a_gate_only_workflow_but_refuse_disagreement() {
        let cfg = cfg();
        let gate = "jobs:\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n";
        assert!(matches!(
            coverage_features(&ctx_for_workflows(&cfg, gate)),
            Choice::Fact { met: true, .. }
        ));
        let disagree = "jobs:\n  cov:\n    steps:\n      - run: cargo llvm-cov nextest --lcov\n  test:\n    steps:\n      - run: cargo nextest run --workspace --all-features\n  gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n";
        assert!(matches!(
            coverage_features(&ctx_for_workflows(&cfg, disagree)),
            Choice::Fact { met: false, .. }
        ));
        let agree = "jobs:\n  cov:\n    steps:\n      - run: cargo llvm-cov nextest --workspace --all-features --lcov\n  test:\n    steps:\n      - run: cargo nextest run --workspace --all-features\n  gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n";
        assert!(matches!(
            coverage_features(&ctx_for_workflows(&cfg, agree)),
            Choice::Fact { met: true, .. }
        ));
        let legacy_narrow = "jobs:\n  cov:\n    steps:\n      - run: cargo llvm-cov nextest --lcov\n  test:\n    steps:\n      - run: cargo nextest run --workspace\n";
        assert!(matches!(
            coverage_features(&ctx_for_workflows(&cfg, legacy_narrow)),
            Choice::Fact { met: false, .. }
        ));
        let legacy_missing = "jobs:\n  test:\n    steps:\n      - run: cargo nextest run\n";
        assert!(matches!(
            coverage_features(&ctx_for_workflows(&cfg, legacy_missing)),
            Choice::NotEvaluated { .. }
        ));
        let gate_one_side = "jobs:\n  cov:\n    steps:\n      - run: cargo llvm-cov nextest --lcov\n  gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n";
        assert!(matches!(
            coverage_features(&ctx_for_workflows(&cfg, gate_one_side)),
            Choice::Fact { met: true, .. }
        ));
    }

    #[test]
    fn artifact_check_refuses_chaining_and_accepts_the_gate() {
        let cfg = cfg();
        let gate = "jobs:\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n";
        assert!(matches!(
            artifact_own_step(&ctx_for_workflows(&cfg, gate)),
            Choice::Fact { met: true, .. }
        ));
        let chained = "jobs:\n  tops-gate:\n    steps:\n      - run: cargo llvm-cov nextest --lcov && test -s target/coverage/lcov.info\n";
        assert!(matches!(
            artifact_own_step(&ctx_for_workflows(&cfg, chained)),
            Choice::Fact { met: false, .. }
        ));
        let chained_gate = "jobs:\n  gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n  cov:\n    steps:\n      - run: cargo llvm-cov nextest --lcov && test -s target/coverage/lcov.info\n";
        assert!(matches!(
            artifact_own_step(&ctx_for_workflows(&cfg, chained_gate)),
            Choice::Fact { met: false, .. }
        ));
        let folded = "jobs:\n  cov:\n    steps:\n      - run: |\n          cargo llvm-cov nextest --lcov \\\n            test -s target/coverage/lcov.info\n";
        assert!(matches!(
            artifact_own_step(&ctx_for_workflows(&cfg, folded)),
            Choice::Fact { met: false, .. }
        ));
        let none = "jobs:\n  test:\n    steps:\n      - run: cargo test\n";
        assert!(matches!(
            artifact_own_step(&ctx_for_workflows(&cfg, none)),
            Choice::NotEvaluated { .. }
        ));
    }

    #[test]
    fn drop_in_floor_passes_legacy_and_multi_member_but_not_a_missing_job() {
        let cfg = cfg();
        let pin = "      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.99.1\n";
        let legacy = format!("jobs:\n  fmt-clippy-deny:\n    steps:\n      - run: cargo fmt --all -- --check\n  nextest:\n    steps:\n      - run: cargo nextest run\n  msrv:\n    steps:\n{pin}      - run: cargo check --locked\n  feature-matrix:\n    steps:\n      - run: cargo check --no-default-features\n  coverage-crap:\n    steps:\n      - run: cargo llvm-cov nextest --lcov\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n");
        assert!(matches!(
            drop_in_floor(&ctx_for_workflows(&cfg, &legacy)),
            Choice::Fact { met: true, .. }
        ));
        let multi = format!("jobs:\n  msrv:\n    steps:\n{pin}      - run: cargo check --locked\n  tops-gate-member:\n    steps:\n      - run: cargo tops gate --max-tier 1\n  tops-gate:\n    needs: [tops-gate-member]\n    steps: []\n");
        assert!(matches!(
            drop_in_floor(&ctx_for_workflows(&cfg, &multi)),
            Choice::Fact { met: true, .. }
        ));
        let echo_ok = format!("jobs:\n  msrv:\n    steps:\n{pin}      - run: echo ok\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n");
        assert!(matches!(
            drop_in_floor(&ctx_for_workflows(&cfg, &echo_ok)),
            Choice::Fact { met: false, .. }
        ));
        let dry = format!("jobs:\n  msrv:\n    steps:\n{pin}      - run: cargo check\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1 --dry-run\n");
        assert!(matches!(
            drop_in_floor(&ctx_for_workflows(&cfg, &dry)),
            Choice::Fact { met: false, .. }
        ));
        let missing =
            "jobs:\n  tops-gate:\n    steps:\n      - run: cargo tops gate --max-tier 1\n";
        assert!(matches!(
            drop_in_floor(&ctx_for_workflows(&cfg, missing)),
            Choice::Fact { met: false, .. }
        ));
    }

    #[test]
    fn perf_runner_requires_every_enabled_perf_layer_to_pass() {
        let mut cfg = cfg();
        for layer in cfg.layers.iter_mut() {
            if layer.id == "bench-criterion" {
                layer.enabled = true;
            }
        }
        let passed = [
            run("bench-criterion", "cargo bench", Outcome::Passed),
            run("bench-callgrind", "cargo bench", Outcome::Passed),
        ];
        let ctx = Ctx {
            max_tier: 5,
            ..ctx_with(&cfg, &passed)
        };
        assert!(matches!(perf_runner(&ctx), Choice::Fact { met: true, .. }));
        let failed = [
            run("bench-criterion", "cargo bench", Outcome::Failed),
            run("bench-callgrind", "cargo bench", Outcome::Passed),
        ];
        let ctx = Ctx {
            max_tier: 5,
            ..ctx_with(&cfg, &failed)
        };
        assert!(matches!(perf_runner(&ctx), Choice::Fact { met: false, .. }));
        let ctx = Ctx {
            max_tier: 1,
            ..ctx_with(&cfg, &passed)
        };
        assert!(matches!(perf_runner(&ctx), Choice::NotEvaluated { .. }));
    }

    #[test]
    fn baseline_green_reads_workflow_mutants_too() {
        let cfg = cfg();
        let green = workflow(
            "jobs:\n  mutation:\n    steps:\n      - run: cargo mutants --in-diff d -j 2\n",
        );
        let ctx = Ctx {
            workflows: Workflows::Parsed(vec![green]),
            ..ctx_with(&cfg, &[])
        };
        assert!(matches!(
            baseline_green(&ctx),
            Choice::Fact { met: true, .. }
        ));
        let skip = workflow(
            "jobs:\n  mutation:\n    steps:\n      - run: cargo mutants --baseline skip --in-diff d\n",
        );
        let ctx = Ctx {
            workflows: Workflows::Parsed(vec![skip]),
            ..ctx_with(&cfg, &[])
        };
        assert!(matches!(
            baseline_green(&ctx),
            Choice::Fact { met: false, .. }
        ));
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

    fn assert_fuzz_cases(law: &crate::laws::TableLaw) {
        assert_eq!(law.cases.len(), 6);
        for case in &law.cases {
            let refuse = case.args == ["ParserCodec", "UntrustedNoFuzz"];
            assert_eq!(
                case.verdict == crate::laws::LawResult::Refuse,
                refuse,
                "{:?}",
                case.args
            );
            assert_ne!(case.verdict, crate::laws::LawResult::NotEvaluated);
        }
    }

    #[test]
    fn every_fact_names_a_law_its_function_and_both_constructors() {
        let table = crate::laws::table().expect("the embedded table");
        for fact in FACTS {
            let law = table
                .laws
                .iter()
                .find(|law| law.law == fact.law)
                .expect("fact names a law");
            assert_eq!(law.fun, fact.fun, "{}", fact.law);
            assert_ne!(fact.met, fact.unmet);
            if fact.law == "fuzz_untrusted_ingress" {
                assert_fuzz_cases(law);
                continue;
            }
            let mut inputs: Vec<&[String]> =
                law.cases.iter().map(|case| case.args.as_slice()).collect();
            inputs.sort();
            let mut ctors = [[fact.met.to_string()], [fact.unmet.to_string()]];
            ctors.sort();
            assert_eq!(inputs, ctors, "{}", fact.law);
            // A law's `unmet` case is the one the table does not allow.
            for case in &law.cases {
                let met = case.args == [fact.met];
                assert_eq!(
                    case.verdict == crate::laws::LawResult::Allow,
                    met,
                    "{}: {:?}",
                    fact.law,
                    case.args
                );
                assert_ne!(case.verdict, crate::laws::LawResult::NotEvaluated);
            }
        }
    }

    #[test]
    fn facts_follow_pack_order() {
        let order = table_names();
        let positions: Vec<usize> = FACTS
            .iter()
            .map(|fact| {
                order
                    .iter()
                    .position(|law| law == fact.law)
                    .expect("law in the table")
            })
            .collect();
        assert!(
            positions.windows(2).all(|pair| pair.first() < pair.last()),
            "FACTS out of the table's order"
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
    fn shell_segments_keep_or_and_pipe_operators() {
        let parsed = shell_segments("a || b | c");
        assert_eq!(parsed.get(1).expect("or rhs").op, ShellOp::Or);
        assert_eq!(parsed.get(2).expect("pipe rhs").op, ShellOp::Pipe);
    }

    fn shell(run: &str) -> (Vec<Vec<String>>, Vec<bool>) {
        let parsed = shell_segments(run);
        (
            parsed.iter().map(|segment| segment.words.clone()).collect(),
            parsed.iter().map(|segment| segment.opaque).collect(),
        )
    }

    fn tokens(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_string()).collect()
    }

    #[test]
    fn shell_splits_only_unquoted_separators() {
        assert_eq!(
            segments("echo  x && a || b; c | d & e;;"),
            vec![
                tokens(&["echo", "x"]),
                tokens(&["a"]),
                tokens(&["b"]),
                tokens(&["c"]),
                tokens(&["d", "&", "e"]),
            ]
        );
        assert_eq!(
            segments("echo 'a && b | c; d' \"e && f || g; h | i\""),
            vec![tokens(&["echo", "a && b | c; d", "e && f || g; h | i"])]
        );
        assert_eq!(segments("a&b"), vec![tokens(&["a&b"])]);
        assert_eq!(
            segments("a|b||c"),
            vec![tokens(&["a"]), tokens(&["b"]), tokens(&["c"])]
        );
    }

    #[test]
    fn shell_dequotes_fragments_and_escapes() {
        assert_eq!(
            segments(r#"--baseline='skip' --baseline="skip""#),
            vec![tokens(&["--baseline=skip", "--baseline=skip"])]
        );
        assert_eq!(
            segments(r#"echo a\ b \# \"q\" 'a\b' "a\"b\\c" '' """#),
            vec![tokens(&[
                "echo", "a b", "#", "\"q\"", "a\\b", "a\"b\\c", "", ""
            ])]
        );
        assert_eq!(
            segments("echo 'a\"b' \"c'd\""),
            vec![tokens(&["echo", "a\"b", "c'd"])]
        );
    }

    #[test]
    fn shell_comments_start_only_at_unquoted_word_start() {
        assert_eq!(
            segments("cargo mutants # never use --baseline skip"),
            vec![tokens(&["cargo", "mutants"])]
        );
        assert_eq!(
            segments("echo foo#bar '#baz' \"#qux\" a; # trailing"),
            vec![tokens(&["echo", "foo#bar", "#baz", "#qux", "a"]),]
        );
        assert_eq!(segments(r"echo \#hash"), vec![tokens(&["echo", "#hash"])]);
    }

    #[test]
    fn shell_marks_opaque_expansions_but_not_quoted_or_escaped_ones() {
        for (run, opaque) in [
            ("echo $VAR", true),
            ("echo ${VAR}", true),
            ("echo $(cmd)", true),
            ("echo `cmd`", true),
            ("echo \"$VAR\"", true),
            ("echo \"${VAR}\"", true),
            ("echo \"$(cmd)\"", true),
            ("echo \"`cmd`\"", true),
            ("echo '$VAR'", false),
            ("echo '`cmd`'", false),
            (r"echo \$VAR", false),
            (r#"echo "\$VAR""#, false),
            (r#"echo "\`cmd\`""#, false),
        ] {
            let (_, flags) = shell(run);
            assert_eq!(flags, vec![opaque], "{run}");
        }
        let (words, flags) = shell("cargo mutants --in-diff d && echo $X");
        let first = tokens(&["cargo", "mutants", "--in-diff", "d"]);
        assert_eq!(words.first(), Some(&first));
        assert_eq!(flags, vec![false, true]);
        assert_eq!(shell("echo '$VAR'").0, vec![tokens(&["echo", "$VAR"])]);
    }

    #[test]
    fn shell_unclosed_quotes_consume_to_end_of_line() {
        assert_eq!(
            shell(r#"echo "open"#),
            (vec![tokens(&["echo", "open"])], vec![false])
        );
        assert_eq!(
            shell("echo 'open"),
            (vec![tokens(&["echo", "open"])], vec![false])
        );
        assert_eq!(
            shell("echo \"open $X"),
            (vec![tokens(&["echo", "open $X"])], vec![true])
        );
    }

    #[test]
    fn baseline_green_marks_opaque_mutants_not_evaluated_unless_skip_is_explicit() {
        let cfg = cfg();
        for command in [
            "cargo mutants $ARGS",
            "cargo mutants --baseline \"$MODE\"",
            "cargo mutants --baseline=$(echo skip)",
        ] {
            let wf = workflow(&format!(
                "jobs:\n  mutation:\n    steps:\n      - run: {command}\n"
            ));
            let ctx = Ctx {
                workflows: Workflows::Parsed(vec![wf]),
                ..ctx_with(&cfg, &[])
            };
            assert!(
                matches!(baseline_green(&ctx), Choice::NotEvaluated { .. }),
                "{command}"
            );
        }
        let skip = workflow(
            "jobs:\n  mutation:\n    steps:\n      - run: cargo mutants --baseline skip $ARGS\n",
        );
        let ctx = Ctx {
            workflows: Workflows::Parsed(vec![skip]),
            ..ctx_with(&cfg, &[])
        };
        assert!(matches!(
            baseline_green(&ctx),
            Choice::Fact { met: false, .. }
        ));
        let run_with = [run(
            "mutation",
            "sh -c git diff && cargo mutants --baseline \"$MODE\"",
            Outcome::Passed,
        )];
        assert!(matches!(
            baseline_green(&ctx_with(&cfg, &run_with)),
            Choice::NotEvaluated { .. }
        ));
    }

    #[test]
    fn a_continued_test_s_is_cargo_argv() {
        let segs = segments("cargo llvm-cov --lcov --output-path x \\\n  test -s x");
        assert_eq!(segs.len(), 1);

        let seg = segs.first().expect("one segment");
        assert_eq!(cargo_sub(seg), Some("llvm-cov"));
        assert!(seg.windows(2).any(|pair| {
            pair.first().map(String::as_str) == Some("test")
                && pair.get(1).map(String::as_str) == Some("-s")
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
        for pinned in [
            "1.85",
            "1.85.0",
            "1.99.1",
            "nightly-2026-10-01",
            "stable-2026-01-31",
        ] {
            assert!(versioned(pinned), "{pinned}");
        }
        for loose in [
            "stable",
            "nightly",
            "beta",
            "1",
            "1.x",
            "1.2.3.4",
            "1..2",
            "nightly-2026-1-1",
            "nightly-2026/10-01",
            "nightly-2026-10/01",
            "nightly-2026-10-0a",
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
    fn a_level_is_read_from_the_table_that_applies() {
        let manifest: toml::Table =
            "[package]\nname = \"m\"\nversion = \"0.0.0\"\n\n[workspace.lints.clippy]\npedantic = { level = \"warn\", priority = -1 }\n[lints.rust]\nwarnings = \"deny\"\n"
                .parse()
                .expect("toml");
        let mut read = Vec::new();
        // A package's own `[workspace.lints]` does not apply to itself.
        assert_eq!(
            applied_level(Path::new("."), &manifest, "clippy", "pedantic", &mut read),
            None
        );
        assert_eq!(
            applied_level(Path::new("."), &manifest, "rust", "warnings", &mut read).as_deref(),
            Some("deny")
        );
    }

    #[test]
    fn a_group_entry_is_read_with_its_tool_and_rank() {
        let manifest: toml::Table =
            "[lints.clippy]\npedantic = { level = \"allow\", priority = 1 }\n[lints.rust]\nwarnings = \"allow\"\n"
                .parse()
                .expect("toml");
        let tables = FloorTables {
            flags: &[],
            manifest: Some(&manifest),
            workspace: None,
        };
        let groups = manifest_groups(&tables);
        assert!(
            groups.iter().any(|entry| entry.group == "pedantic"
                && entry.tool == "clippy"
                && entry.rank == 0
                && entry.source.starts_with("`[lints.clippy]")),
            "{groups:?}"
        );
        assert!(
            groups
                .iter()
                .any(|entry| entry.group == "warnings" && entry.tool == "rust"),
            "{groups:?}"
        );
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
        let mut floor = floor_jobs();
        floor.sort();
        assert_eq!(floor, ["msrv", "tops-gate"]);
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
    fn a_cap_lints_lowers_a_row_above_its_level() {
        assert_eq!(
            cap_level("--cap-lints", Some("allow")).as_deref(),
            Some("allow")
        );
        assert_eq!(cap_level("--cap-lints=warn", None).as_deref(), Some("warn"));
        assert_eq!(cap_level("--cap-lints", None), None);
        assert_eq!(cap_level("-A", Some("allow")), None);
        // `warn` caps a deny row and not a warn row; `allow` caps both.
        let warn_cap = origins("--cap-lints warn");
        assert!(lint_lowering(&warn_cap, "expect_used", 2).is_some());
        assert_eq!(lint_lowering(&warn_cap, "unwrap_used", 1), None);
        let allow_cap = origins("--cap-lints allow");
        assert!(lint_lowering(&allow_cap, "unwrap_used", 1).is_some());
        assert!(lint_lowering(&allow_cap, "expect_used", 2).is_some());
        // A cap at or above the row is not a lowering.
        let deny_cap = origins("--cap-lints=deny");
        assert_eq!(lint_lowering(&deny_cap, "expect_used", 2), None);
        // A value the floor does not know is below every row, fail closed.
        let odd = origins("--cap-lints=allowish");
        assert!(lint_lowering(&odd, "unwrap_used", 1).is_some());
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
        assert!(lint_lowering(&flags, "unwrap_used", 1).is_some());
        let raising = origins("-W clippy::unwrap_used -D clippy::unwrap_used");
        assert_eq!(lint_lowering(&raising, "unwrap_used", 1), None);
    }
    #[test]
    fn a_group_allow_covers_the_table_lints() {
        let all = origins("-A clippy::all");
        assert!(lint_lowering(&all, "ptr_arg", 1).is_some());
        assert_eq!(lint_lowering(&all, "unwrap_used", 1), None);
        let joined = origins("--allow=warnings");
        // `warnings` holds every row the table sets, so it lowers each one.
        assert!(lint_lowering(&joined, "ptr_arg", 1).is_some());
        assert!(lint_lowering(&joined, "unwrap_used", 1).is_some());
        let short = origins("-Aclippy::unwrap_used");
        assert!(lint_lowering(&short, "unwrap_used", 1).is_some());
        let other = origins("-A clippy::unwrap_used");
        assert!(lint_lowering(&other, "panic", 1).is_none());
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
        // `warnings` holds every row the table sets, whatever its tool, and
        // nothing the table does not set.
        assert!(group_member("warnings", "unwrap_used"));
        assert!(!group_member("warnings", "no_such_lint"));
        let cargo = origins("-A clippy::cargo");
        assert_eq!(lint_lowering(&cargo, "unwrap_used", 1), None);
        let pedantic = origins("-A clippy::pedantic");
        assert_eq!(lint_lowering(&pedantic, "unwrap_used", 1), None);
        assert!(lint_lowering(&pedantic, "needless_pass_by_value", 1).is_some());
    }

    #[test]
    fn the_group_table_matches_the_pinned_listing() {
        assert!(group_member("nursery", "redundant_clone"));
        assert!(group_member("nursery", "needless_collect"));
        assert!(!group_member("perf", "redundant_clone"));
        assert!(!group_member("pedantic", "redundant_clone"));
        assert!(group_member("restriction", "missing_assert_message"));
        assert!(!group_member("pedantic", "missing_assert_message"));
        let nursery = origins("-A clippy::nursery");
        assert!(lint_lowering(&nursery, "redundant_clone", 1).is_some());
        assert!(lint_lowering(&nursery, "needless_collect", 1).is_some());
        assert_eq!(lint_lowering(&nursery, "unwrap_used", 1), None);
        let all = origins("-A clippy::all");
        assert_eq!(lint_lowering(&all, "redundant_clone", 1), None);
        assert_eq!(lint_lowering(&all, "needless_collect", 1), None);
        let warnings = origins("-A warnings");
        // `warnings` holds every row the table sets, so it lowers each one.
        assert!(lint_lowering(&warnings, "redundant_clone", 1).is_some());
        assert!(lint_lowering(&warnings, "ptr_arg", 1).is_some());
    }

    #[test]
    fn an_unknown_group_name_lowers_every_table_lint_and_says_so() {
        let unknown = origins("-A clippy::futuregroup");
        let (source, token) = lint_lowering(&unknown, "unwrap_used", 1).expect("fail-closed");
        assert_eq!(source, "RUSTFLAGS");
        assert!(token.contains("futuregroup"), "{token}");
        assert!(token.contains("does not show as a group"), "{token}");
        assert!(lint_lowering(&unknown, "ptr_arg", 1).is_some());
    }

    #[test]
    fn the_committed_group_table_equals_the_pinned_clippy_listing() {
        let Some(listing) = pinned_clippy_help() else {
            eprintln!("skipped: `cargo clippy -- -W help` is not available");
            return;
        };
        let (groups, levels) = parse_clippy_listing(&listing);
        assert!(!groups.is_empty(), "no group rows parsed");
        let listed: std::collections::BTreeSet<String> = levels
            .keys()
            .map(|name| name.trim_start_matches("clippy::").to_string())
            .collect();
        let committed: std::collections::BTreeSet<String> = CLIPPY_LINTS
            .split_whitespace()
            .map(str::to_string)
            .collect();
        assert_eq!(committed, listed, "the committed lint-name list");
        assert!(known_lint("clippy::unwrap_used"));
        assert!(known_lint("dead_code"));
        assert!(!known_lint("clippy::futuregroup"));
        for library_only in [true, false] {
            for lint in crate::strict_lints::enabled_clippy_lints(
                crate::profiles::TOPS_STRICT,
                match library_only {
                    true => crate::strict_lints::ClassLints::Library,
                    false => crate::strict_lints::ClassLints::Application,
                },
            ) {
                assert_table_entry(&groups, &levels, &lint);
            }
        }
    }

    /// One table lint against the listing: its groups and its default level.
    fn assert_table_entry(
        groups: &[(String, std::collections::BTreeSet<String>)],
        levels: &std::collections::BTreeMap<String, String>,
        lint: &str,
    ) {
        let kebab = format!("clippy::{}", lint.replace('_', "-"));
        let mut want: Vec<String> = groups
            .iter()
            .filter(|(name, members)| name.starts_with("clippy::") && members.contains(&kebab))
            .map(|(name, _)| name.trim_start_matches("clippy::").to_string())
            .collect();
        want.sort();
        let entry = LINT_GROUPS
            .iter()
            .find(|(name, ..)| *name == lint)
            .expect("lint group entry");
        let mut committed: Vec<String> = entry.1.iter().map(|name| name.to_string()).collect();
        committed.sort();
        assert_eq!(committed, want, "group membership of {lint}");
        assert_eq!(
            entry.2,
            levels.get(&kebab).map(String::as_str) == Some("warn"),
            "default level of {lint}"
        );
    }

    /// The rustc group rows of the pinned listing, name to member lints.
    /// default level. A row whose second token is a level is the lint table; a
    /// row whose first token is one of clippy's groups starts a group; any
    /// other `clippy::` row continues the group above it.
    const GROUP_ROWS: [&str; 10] = [
        "clippy::all",
        "clippy::cargo",
        "clippy::complexity",
        "clippy::correctness",
        "clippy::nursery",
        "clippy::pedantic",
        "clippy::perf",
        "clippy::restriction",
        "clippy::style",
        "clippy::suspicious",
    ];

    type GroupRows = Vec<(String, std::collections::BTreeSet<String>)>;
    type Levels = std::collections::BTreeMap<String, String>;

    fn parse_clippy_listing(text: &str) -> (GroupRows, Levels) {
        let mut groups: GroupRows = Vec::new();
        let mut levels = Levels::new();
        for line in text.lines() {
            let tokens: Vec<&str> = line.split([' ', ',']).filter(|t| !t.is_empty()).collect();
            let Some(first) = tokens.first().copied() else {
                continue;
            };
            if let Some(level) = tokens.get(1).copied() {
                if matches!(level, "allow" | "warn" | "deny") {
                    levels.insert(first.to_string(), level.to_string());
                    continue;
                }
            }
            if GROUP_ROWS.contains(&first) {
                groups.push((first.to_string(), std::collections::BTreeSet::new()));
            }
            let Some((_, members)) = groups.last_mut() else {
                continue;
            };
            members.extend(
                tokens
                    .iter()
                    .filter(|t| t.starts_with("clippy::"))
                    .map(|t| t.to_string()),
            );
        }
        for (name, members) in &mut groups {
            members.remove(name);
        }
        (groups, levels)
    }

    /// `cargo clippy -- -W help` in a scratch crate, so no build lock is taken.
    fn pinned_clippy_help() -> Option<String> {
        let dir = crate::scratch::Scratch::temp("tops-clippy-help").expect("scratch");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("src")).ok()?;
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"h\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
        )
        .ok()?;
        std::fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").ok()?;
        let out = std::process::Command::new("cargo")
            .args(["clippy", "--offline", "--", "-W", "help"])
            .current_dir(&dir)
            .env("CARGO_TARGET_DIR", dir.join("target"))
            .output()
            .ok()?;
        std::fs::remove_dir_all(&dir).ok();
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.contains("Lint groups loaded by this crate:")
            .then_some(text)
    }

    #[test]
    fn an_encoded_only_lowering_names_its_variable() {
        let vars = vec![(
            "CARGO_ENCODED_RUSTFLAGS".to_string(),
            "-A\u{1f}clippy::unwrap_used".to_string(),
        )];
        let flags = env_flags_from(vars);
        let (source, token) = lint_lowering(&flags, "unwrap_used", 1).expect("lowered");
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
        let (source, _) = lint_lowering(&flags, "unwrap_used", 1).expect("lowered");
        assert_eq!(source, "CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS");
        let build_only = env_flags_from(vec![(
            "CARGO_BUILD_RUSTFLAGS".to_string(),
            "-A clippy::unwrap_used".to_string(),
        )]);
        assert!(lint_lowering(&build_only, "unwrap_used", 1).is_some());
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
            lint_lowering(&env_flags_from(vars), "unwrap_used", 1).is_none(),
            "a variable cargo does not read lowers nothing"
        );
    }

    #[test]
    fn every_table_lint_has_a_group_entry() {
        for library_only in [true, false] {
            for lint in crate::strict_lints::enabled_clippy_lints(
                crate::profiles::TOPS_STRICT,
                match library_only {
                    true => crate::strict_lints::ClassLints::Library,
                    false => crate::strict_lints::ClassLints::Application,
                },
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
        assert!(lint_lowering(&flags, "unwrap_used", 1).is_some());
        let raising = origins("--cap-lints warn");
        assert_eq!(lint_lowering(&raising, "unwrap_used", 1), None);
        let joined = origins("--cap-lints=allow");
        assert!(lint_lowering(&joined, "unwrap_used", 1).is_some());
    }
    #[test]
    fn config_files_are_read_from_the_home_and_every_ancestor() {
        let base = crate::scratch::Scratch::temp("tops-config-walk").expect("scratch");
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

        let dir = crate::scratch::Scratch::temp("tops-lint-exempt").expect("scratch");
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

        let dir = crate::scratch::Scratch::temp("tops-lint-exempt-global").expect("scratch");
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

    /// A manifest carrying the class-filtered strict table, with extra rows
    /// inserted into the tool table they belong to.
    fn manifest_with(table: &str, rust_extra: &str, clippy_extra: &str) -> String {
        let mut text =
            String::from("[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n");
        let mut rust = false;
        let mut clippy = false;
        for line in table.lines() {
            text.push_str(line);
            text.push('\n');
            match line.trim() {
                "[lints.rust]" => {
                    text.push_str(rust_extra);
                    rust = true;
                }
                "[lints.clippy]" => {
                    text.push_str(clippy_extra);
                    clippy = true;
                }
                _ => {}
            }
        }
        assert!(rust && clippy, "the table has both tool tables");
        text
    }

    /// The strict table with one line rewritten, for a case that changes a
    /// row the table already sets.
    fn table_rewrite(from: &str, to: &str) -> String {
        let table = crate::profiles::TOPS_STRICT.replace(from, to);
        assert_ne!(table, crate::profiles::TOPS_STRICT, "rewrote {from:?}");
        table
    }

    /// A crate with the full table (or a rewritten one) and an extra row in
    /// one table, and the floor problems it raises.
    fn floor_with(tag: &str, rust_extra: &str, clippy_extra: &str) -> Vec<String> {
        floor_with_table(tag, crate::profiles::TOPS_STRICT, rust_extra, clippy_extra)
    }

    /// [`floor_with`] against a table the caller built.
    fn floor_with_table(
        tag: &str,
        table: &str,
        rust_extra: &str,
        clippy_extra: &str,
    ) -> Vec<String> {
        use crate::config::Enforce;
        let dir = crate::scratch::Scratch::temp(&format!("tops-floor-{tag}")).expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            manifest_with(table, rust_extra, clippy_extra),
        )
        .expect("toml");
        let mut cfg = cfg();
        cfg.enforce = Some(Enforce::Ratchet);
        let problems = strict_lint_floor_problems(&dir, &cfg);
        fs::remove_dir_all(&dir).ok();
        problems
    }

    #[test]
    fn the_floor_keeps_a_rustc_group_to_the_rows_it_holds() {
        // A group covers the rows it holds and no others, and a group that
        // holds none lowers nothing; `warnings` still holds every row.
        let clean = floor_with("clean", "", "");
        assert!(
            clean.is_empty(),
            "the table itself clears the floor: {clean:?}"
        );
        let compat = floor_with("compat", "rust_2024_compatibility = \"allow\"\n", "");
        assert!(
            compat.iter().any(|p| p.contains("unsafe_op_in_unsafe_fn")),
            "{compat:?}"
        );
        assert!(
            !compat.iter().any(|p| p.contains("missing_docs")),
            "a group covers only its own rows: {compat:?}"
        );
        let none = floor_with("let-underscore", "let_underscore = \"allow\"\n", "");
        assert!(
            none.is_empty(),
            "a group with no row lowers nothing: {none:?}"
        );
        let warnings = floor_with("warnings", "warnings = \"allow\"\n", "");
        assert!(
            warnings.iter().any(|p| p.contains("missing_docs")),
            "{warnings:?}"
        );
    }

    /// A crate with the full table and a `.cargo/config.toml` carrying one
    /// rustflags line, and the floor problems it raises.
    fn floor_with_flags(tag: &str, rustflags: &str) -> Vec<String> {
        use crate::config::Enforce;
        let dir = crate::scratch::Scratch::temp(&format!("tops-floor-{tag}")).expect("scratch");
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).expect("src");
        fs::create_dir_all(dir.join(".cargo")).expect("cargo");
        fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
        fs::write(
            dir.join("Cargo.toml"),
            manifest_with(crate::profiles::TOPS_STRICT, "", ""),
        )
        .expect("toml");
        fs::write(
            dir.join(".cargo/config.toml"),
            format!("[build]\nrustflags = [{rustflags}]\n"),
        )
        .expect("config");
        let mut cfg = cfg();
        cfg.enforce = Some(Enforce::Ratchet);
        let problems = strict_lint_floor_problems(&dir, &cfg);
        fs::remove_dir_all(&dir).ok();
        problems
    }

    #[test]
    fn a_cap_below_a_rows_level_lowers_it() {
        // A `warn` cap lowers the table's `deny` rows and not its `warn`
        // rows; a `deny` cap lowers neither.
        let warn_cap = floor_with_flags("cap-warn", "\"--cap-lints\", \"warn\"");
        assert!(
            warn_cap.iter().any(|p| p.contains("expect_used")),
            "{warn_cap:?}"
        );
        assert!(
            !warn_cap.iter().any(|p| p.contains("unwrap_used")),
            "a warn cap leaves warn rows alone: {warn_cap:?}"
        );
        let deny_cap = floor_with_flags("cap-deny", "\"--cap-lints\", \"deny\"");
        assert!(deny_cap.is_empty(), "{deny_cap:?}");
    }

    #[test]
    fn an_unknown_group_fails_closed() {
        for (tag, rust_extra, clippy_extra) in [
            ("unknown-rust", "no_such_group = \"allow\"\n", ""),
            ("unknown-clippy", "", "no_such_group = \"allow\"\n"),
        ] {
            let problems = floor_with(tag, rust_extra, clippy_extra);
            assert!(
                problems.iter().any(|p| p.contains("missing_docs")),
                "{tag}: {problems:?}"
            );
        }
    }

    #[test]
    fn an_unnamed_all_member_is_not_a_required_row() {
        // `ptr_arg` and `too_many_arguments` are `clippy::all` members the
        // table does not name. A direct allow on either is not a lowered row,
        // even when the `all` group itself is set to deny.
        let table = table_rewrite(
            "all = { level = \"warn\", priority = -1 }",
            "all = { level = \"deny\", priority = -1 }",
        );
        for row in ["ptr_arg", "too_many_arguments"] {
            let extra = format!("{row} = \"allow\"\n");
            let problems = floor_with_table("all-member", &table, "", &extra);
            assert!(
                !problems.iter().any(|p| p.contains(row)),
                "{row}: {problems:?}"
            );
        }
    }

    #[test]
    fn cap_lints_allow_without_manifest_allow_still_trips() {
        use crate::config::Enforce;

        let dir = crate::scratch::Scratch::temp("tops-cap-only").expect("scratch");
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

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("spawn git");
        assert!(out.success(), "git {args:?}");
    }

    fn lock_fact(dir: &Path) -> Choice {
        let cfg = cfg();
        let ctx = Ctx {
            dir,
            ..ctx_with(&cfg, &[])
        };
        lock_honesty(&ctx)
    }

    fn honest(choice: &Choice) -> bool {
        match choice {
            Choice::Fact { met, .. } => *met,
            Choice::Args { .. } => unreachable!("args choice is not a lock fact"),
            Choice::NotEvaluated { reason, .. } => unreachable!("not evaluated: {reason}"),
        }
    }

    fn index_bytes(dir: &Path) -> Vec<u8> {
        fs::read(dir.join(".git/index")).expect("read .git/index")
    }

    fn committed_lock(label: &str) -> crate::scratch::Scratch {
        let dir = crate::scratch::Scratch::temp(label).expect("scratch");
        git(&dir, &["init", "-q"]);
        fs::write(dir.join("Cargo.lock"), "version = 4\n").expect("write lock");
        git(&dir, &["add", "Cargo.lock"]);
        git(&dir, &["commit", "-q", "-m", "one"]);
        dir
    }

    #[test]
    fn lock_honesty_reads_a_clean_modified_and_staged_lock_without_rewriting_the_index() {
        let dir = committed_lock("lock-reads");
        std::thread::sleep(std::time::Duration::from_millis(2100));
        fs::write(dir.join("Cargo.lock"), "version = 4\n").expect("same bytes, new mtime");
        let before = index_bytes(&dir);
        assert!(
            honest(&lock_fact(&dir)),
            "a lock whose stat cache is stale still equals HEAD"
        );
        assert_eq!(
            index_bytes(&dir),
            before,
            "a clean lock leaves .git/index byte-identical"
        );

        fs::write(dir.join("Cargo.lock"), "version = 5\n").expect("modify lock");
        let before = index_bytes(&dir);
        assert!(!honest(&lock_fact(&dir)), "a modified lock is drift");
        assert_eq!(
            index_bytes(&dir),
            before,
            "a modified lock leaves .git/index byte-identical"
        );

        git(&dir, &["add", "Cargo.lock"]);
        let before = index_bytes(&dir);
        assert!(!honest(&lock_fact(&dir)), "a staged lock is drift");
        assert_eq!(
            index_bytes(&dir),
            before,
            "a staged lock leaves .git/index byte-identical"
        );
    }

    #[test]
    fn lock_honesty_rejects_an_untracked_lock_and_an_unborn_head_is_not_evaluated() {
        let untracked = crate::scratch::Scratch::temp("lock-untracked").expect("scratch");
        git(&untracked, &["init", "-q"]);
        fs::write(untracked.join("Cargo.lock"), "version = 4\n").expect("write lock");
        assert!(
            !honest(&lock_fact(&untracked)),
            "an untracked lock is drift"
        );

        let unborn = crate::scratch::Scratch::temp("lock-unborn").expect("scratch");
        git(&unborn, &["init", "-q"]);
        fs::write(unborn.join("Cargo.lock"), "version = 4\n").expect("write lock");
        git(&unborn, &["add", "Cargo.lock"]);
        let before = index_bytes(&unborn);
        match lock_fact(&unborn) {
            Choice::NotEvaluated { reason, .. } => assert_eq!(
                reason, "git diff HEAD did not answer (no commit yet?)",
                "the unborn-HEAD reason is unchanged"
            ),
            Choice::Fact { met, .. } => unreachable!("unborn HEAD was a verdict ({met})"),
            Choice::Args { .. } => unreachable!("unborn HEAD was an args choice"),
        }
        assert_eq!(
            index_bytes(&unborn),
            before,
            "an unborn HEAD leaves .git/index byte-identical"
        );
    }

    #[cfg(unix)]
    #[test]
    fn lock_honesty_rejects_an_exec_bit_or_file_kind_that_differs_from_head() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let dir = committed_lock("lock-mode");
        let lock = dir.join("Cargo.lock");
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o755)).expect("chmod");
        let before = index_bytes(&dir);
        assert!(!honest(&lock_fact(&dir)), "an exec bit change is drift");
        assert_eq!(
            index_bytes(&dir),
            before,
            "an exec bit change leaves .git/index byte-identical"
        );

        fs::set_permissions(&lock, fs::Permissions::from_mode(0o644)).expect("chmod");
        let same = dir.join("same.txt");
        fs::write(&same, "version = 4\n").expect("write target");
        fs::remove_file(&lock).expect("remove lock");
        symlink(&same, &lock).expect("symlink lock");
        assert!(
            !honest(&lock_fact(&dir)),
            "a symlink is not the regular file HEAD holds"
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_executable_lock_committed_with_its_bit_is_honest() {
        use std::os::unix::fs::PermissionsExt;

        let dir = crate::scratch::Scratch::temp("lock-exec-committed").expect("scratch");
        git(&dir, &["init", "-q"]);
        let lock = dir.join("Cargo.lock");
        fs::write(&lock, "version = 4\n").expect("write lock");
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o755)).expect("chmod");
        git(&dir, &["add", "Cargo.lock"]);
        git(&dir, &["commit", "-q", "-m", "one"]);
        let before = index_bytes(&dir);
        assert!(
            honest(&lock_fact(&dir)),
            "an executable lock committed with its bit is honest"
        );
        assert_eq!(
            index_bytes(&dir),
            before,
            "an executable lock leaves .git/index byte-identical"
        );
    }

    #[test]
    fn a_lock_added_to_the_index_but_not_at_head_is_drift() {
        let dir = crate::scratch::Scratch::temp("lock-new-at-head").expect("scratch");
        git(&dir, &["init", "-q"]);
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "one"]);
        fs::write(dir.join("Cargo.lock"), "version = 4\n").expect("write lock");
        git(&dir, &["add", "Cargo.lock"]);
        let before = index_bytes(&dir);
        assert!(
            !honest(&lock_fact(&dir)),
            "a lock the index has and HEAD does not is drift"
        );
        assert_eq!(
            index_bytes(&dir),
            before,
            "a staged new lock leaves .git/index byte-identical"
        );
    }
}
