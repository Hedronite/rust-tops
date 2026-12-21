//! The `laws` layer (protocol 1.1.0, §3.1).
//!
//! `gate` judges the case [`crate::facts`] chose for each law against the
//! verdict table `spec/Laws.lean` writes, embedded from `templates/laws.json`.
//! The layer passes when no checked law is `Refuse`: `Ack` never fails, and a
//! law with no fact is reported, not judged. No command runs and nothing is
//! fetched.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

pub(crate) mod catalog;
pub(crate) mod meta;

use crate::config::Layer;
use crate::facts::{self, Choice, Ctx};
use crate::profiles;

pub(crate) const OUT_DIR: &str = "target/rust-tops";

/// What judged the laws: `cases.json` `judge` and the report row's version.
pub(crate) const JUDGE: &str = concat!("cargo-tops ", env!("CARGO_PKG_VERSION"));

/// Directory that receives `cases.json`.
///
/// A nonempty `CARGO_TARGET_DIR` wins. Otherwise, when `Cargo.toml` exists
/// and `cargo metadata` returns JSON, that `target_directory` wins. Otherwise
/// the report is `<project>/target/rust-tops`. `cargo metadata` runs at most
/// once per project inside one gate. [`begin_gate`] clears that cache, so the
/// next gate resolves the same project again.
pub(crate) fn report_dir(project: &Path) -> PathBuf {
    artifact_dir(project)
}

/// Drop the metadata cache. `gate` calls this once before any [`report_dir`].
pub(crate) fn begin_gate() {
    META_CACHE.with(|slot| slot.borrow_mut().clear());
}

/// Directory for `lcov.info` and `crap.json`.
///
/// This is the same path as [`report_dir`], so a nonempty `CARGO_TARGET_DIR`
/// moves the laws report and both artifacts together.
pub(crate) fn artifact_dir(project: &Path) -> PathBuf {
    let from_env = std::env::var("CARGO_TARGET_DIR").ok();
    let meta = if nonempty(from_env.as_deref()).is_some() {
        None
    } else {
        metadata_target_once(project)
    };
    resolve_report_dir(project, from_env.as_deref(), meta.as_deref())
}

/// What one `cargo metadata` said: the target directory, whether it could
/// not run, and the workspace root.
type Metadata = (Option<String>, bool, Option<String>);

thread_local! {
    /// The target directory `cargo metadata` named, and whether it could not run.
    static META_CACHE: RefCell<HashMap<PathBuf, Metadata>> = RefCell::new(HashMap::new());
    #[cfg(test)]
    static META_SPAWNS: Cell<u32> = const { Cell::new(0) };
}

fn metadata_target_once(project: &Path) -> Option<String> {
    metadata_cached(project).0
}

fn metadata_cached(project: &Path) -> Metadata {
    let key = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let cached = META_CACHE.with(|slot| slot.borrow().get(&key).cloned());
    if let Some(found) = cached {
        return found;
    }
    let found = metadata_probe(project);
    META_CACHE.with(|slot| {
        slot.borrow_mut().insert(key, found.clone());
    });
    found
}

/// Same rule as [`report_dir`], with the two lookups passed in. A relative
/// `CARGO_TARGET_DIR` is under `project`, because the gate runs Cargo there
/// and Cargo reads it relative to its working directory.
pub(crate) fn resolve_report_dir(
    project: &Path,
    cargo_target_dir: Option<&str>,
    metadata_target: Option<&str>,
) -> PathBuf {
    if let Some(dir) = nonempty(cargo_target_dir) {
        return project.join(dir).join("rust-tops");
    }
    if let Some(dir) = nonempty(metadata_target) {
        return PathBuf::from(dir).join("rust-tops");
    }
    project.join(OUT_DIR)
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

/// Path printed in gate output. Stays `target/rust-tops` when the report
/// sits under the project.
fn display_under(project: &Path, out: &Path) -> String {
    out.strip_prefix(project)
        .ok()
        .map(|rel| rel.display().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| out.display().to_string())
}

/// A project `cargo metadata` cannot answer for: no `Cargo.toml` at all, or
/// one whose `cargo metadata` could not run or exited with an error. It does
/// not depend on `CARGO_TARGET_DIR`: the same tree gets the same answer.
pub(crate) fn metadata_unavailable(project: &Path) -> bool {
    !project.join("Cargo.toml").is_file() || metadata_cached(project).1
}

/// The workspace root `cargo metadata` named for `project`, from the same
/// single `cargo metadata` the report directory uses. nextest keeps its
/// store under this root.
pub(crate) fn workspace_root(project: &Path) -> Option<PathBuf> {
    metadata_cached(project).2.map(PathBuf::from)
}

#[cfg(test)]
fn metadata_target(project: &Path) -> Option<String> {
    metadata_probe(project).0
}

/// The target directory, and whether `cargo metadata` could not run or
/// failed. Output that names no target directory is not a failure.
fn metadata_probe(project: &Path) -> Metadata {
    let manifest = project.join("Cargo.toml");
    if !manifest.is_file() {
        return (None, false, None);
    }
    #[cfg(test)]
    META_SPAWNS.with(|count| count.set(count.get() + 1));
    let output = Command::new("cargo")
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(&manifest)
        .output();
    let Ok(output) = output else {
        return (None, true, None);
    };
    if !output.status.success() {
        return (None, true, None);
    }
    let doc = String::from_utf8(output.stdout)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let field = |key: &str| {
        doc.as_ref()
            .and_then(|value| value.get(key)?.as_str().map(str::to_string))
    };
    (field("target_directory"), false, field("workspace_root"))
}

/// What one law came to: its verdict, or no verdict because there was no
/// fact to judge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub(crate) enum LawResult {
    Refuse,
    Ack,
    Allow,
    NotEvaluated,
}

impl LawResult {
    /// The word printed in gate output and, for a verdict, written to
    /// `cases.json`.
    pub(crate) fn status(self) -> &'static str {
        match self {
            LawResult::Refuse => "Refuse",
            LawResult::Ack => "Ack",
            LawResult::Allow => "Allow",
            LawResult::NotEvaluated => "not-evaluated",
        }
    }
}

/// The verdict of the laws layer over its results: `fail` when any is
/// `Refuse`, else `pass`. `spec/TopsCore.lean` states this as `laws_layer`,
/// and the tests replay every case it wrote.
pub(crate) fn laws_layer_verdict(results: &[LawResult]) -> &'static str {
    if results.contains(&LawResult::Refuse) {
        "fail"
    } else {
        "pass"
    }
}

/// The verdict table: every law, in `laws/NAMES` order.
#[derive(Deserialize)]
pub(crate) struct Table {
    pub(crate) laws: Vec<TableLaw>,
}

/// One law: its verdict function, and the verdict of every input.
#[derive(Deserialize)]
pub(crate) struct TableLaw {
    pub(crate) law: String,
    pub(crate) fun: String,
    pub(crate) cases: Vec<TableCase>,
}

#[derive(Deserialize)]
pub(crate) struct TableCase {
    pub(crate) args: Vec<String>,
    pub(crate) verdict: LawResult,
}

impl TableLaw {
    /// The verdict of `fun(args)`, when this law is judged by `fun` and the
    /// table has that input.
    fn verdict(&self, fun: &str, args: &[&str]) -> Option<LawResult> {
        let case = self.cases.iter().find(|case| {
            case.args
                .iter()
                .map(String::as_str)
                .eq(args.iter().copied())
        })?;
        (self.fun == fun).then_some(case.verdict)
    }
}

/// The table this build embeds.
pub(crate) fn table() -> Result<Table> {
    serde_json::from_str(profiles::LAWS_JSON).context("laws: parse the embedded law table")
}

/// How many laws the table holds: the denominator of `laws evaluated: N/M`.
pub(crate) fn law_total() -> usize {
    table().map_or(0, |table| table.laws.len())
}

/// The digest of the embedded table, without the file's newline.
fn table_sha256() -> &'static str {
    profiles::LAWS_SHA256.trim_end()
}

/// What an instance that still says `runner: bend` is told.
const RETIRED_RUNNER: &str = "warning: layer laws names `runner: bend`, which is retired: cargo-tops judges the laws itself; set `runner: cargo-tops`";

/// An enabled `laws` layer that still names the retired runner is judged here
/// like any other, and warned.
pub(crate) fn retired_runner<'a>(
    layers: impl IntoIterator<Item = &'a Layer>,
) -> Option<&'static str> {
    layers
        .into_iter()
        .filter(|layer| layer.enabled && layer.id == "laws")
        .any(|layer| layer.runner.as_deref() == Some("bend"))
        .then_some(RETIRED_RUNNER)
}

/// One law of the table, with the case chosen for it or the reason there is
/// none.
struct Row {
    law: String,
    case: Option<(&'static str, String)>,
    result: LawResult,
    read: Vec<String>,
    reason: Option<String>,
    reason_code: Option<&'static str>,
    /// `Some` when protocol 1.8.0 or later marks this row against the
    /// class's required set.
    required: Option<bool>,
}

impl Row {
    fn unchecked(law: &str, reason: String, code: &'static str) -> Row {
        Row {
            law: law.to_string(),
            case: None,
            result: LawResult::NotEvaluated,
            read: Vec::new(),
            reason: Some(reason),
            reason_code: Some(code),
            required: None,
        }
    }

    /// The verdict the table gives `fun(ctor)`. A table without it is a
    /// broken build, never a pass.
    fn checked(
        law: &TableLaw,
        fun: &'static str,
        ctor: &'static str,
        read: Vec<String>,
    ) -> Result<Row> {
        Row::checked_args(law, fun, &[ctor], read)
    }

    /// The verdict the table gives `fun(args)`.
    fn checked_args(
        law: &TableLaw,
        fun: &'static str,
        args: &[&'static str],
        read: Vec<String>,
    ) -> Result<Row> {
        let result = law.verdict(fun, args).with_context(|| {
            format!(
                "laws: the embedded table has no verdict for {}: {fun}({})",
                law.law,
                args.join(", ")
            )
        })?;
        Ok(Row {
            law: law.law.clone(),
            case: Some((fun, args.join(", "))),
            result,
            read,
            reason: None,
            reason_code: None,
            required: None,
        })
    }

    /// The row's line of gate output.
    fn line(&self) -> String {
        let status = self.result.status();
        match &self.case {
            Some((_, ctor)) => format!(
                "  {status:<13} {:<40} {ctor:<22} {}",
                self.law,
                self.read.join(", ")
            ),
            None => format!(
                "  {status:<13} {:<40} {}",
                self.law,
                self.reason.as_deref().unwrap_or("")
            ),
        }
    }

    /// The row's entry in `cases.json`.
    fn entry(&self) -> Value {
        let mut entry = match &self.case {
            Some((fun, ctor)) => json!({
                "law": self.law, "status": "checked", "verdict_fn": fun, "case": ctor,
                "read": self.read, "verdict": self.result.status(), "reason_code": null,
            }),
            None => json!({
                "law": self.law, "status": "not-evaluated", "case": null,
                "read": [], "verdict": null, "reason": self.reason,
                "reason_code": self.reason_code,
            }),
        };
        if let Some(required) = self.required {
            if let Some(object) = entry.as_object_mut() {
                object.insert("required".into(), json!(required));
            }
        }
        entry
    }
}

/// Read the fact `law` asks for and judge it.
fn judge_law(law: &TableLaw, ctx: &Ctx<'_>) -> Result<Row> {
    let name = law.law.as_str();
    let Some(fact) = facts::find(name) else {
        let reason = facts::not_evaluated(name).to_string();
        return Ok(Row::unchecked(name, reason, facts::NO_FACT_READER));
    };
    match (fact.choose)(ctx) {
        Choice::Fact { met, read } => Row::checked(law, fact.fun, fact.ctor(met), read),
        Choice::Args { args, read } => Row::checked_args(law, fact.fun, &args, read),
        Choice::NotEvaluated { reason, code } => Ok(Row::unchecked(name, reason, code)),
    }
}

/// The failure line: every law that refused.
fn refusal(rows: &[Row], shown: &str) -> String {
    let names: Vec<&str> = rows
        .iter()
        .filter(|row| row.result == LawResult::Refuse)
        .map(|row| row.law.as_str())
        .collect();
    format!("laws: refused {} ({shown}/cases.json)", names.join(", "))
}

fn print(rows: &[Row]) {
    for row in rows {
        println!("{}", row.line());
    }
    let checked = rows.iter().filter(|row| row.case.is_some()).count();
    println!(
        "laws: {checked} checked, {} not-evaluated (not checked, not passed)",
        rows.len().saturating_sub(checked)
    );
}

/// Numeric version comparison: `version` is `1.8.0` or later.
pub(crate) fn protocol_at_least_1_8(version: &str) -> bool {
    let mut parts = version.trim().split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Ok(major), Ok(minor), Ok(patch)) = (
        major.parse::<u32>(),
        minor.parse::<u32>(),
        patch.parse::<u32>(),
    ) else {
        return false;
    };
    (major, minor, patch) >= (1, 8, 0)
}

/// Mark every row against the class's required set (X3, protocol 1.8.0).
fn mark_required(rows: &mut [Row], class: &str) -> Result<()> {
    let names = crate::profile_data::required_laws(class).map_err(|err| anyhow!("laws: {err}"))?;
    for row in rows.iter_mut() {
        row.required = Some(names.iter().any(|name| name == &row.law));
    }
    Ok(())
}

/// One problem line for every required law that has no verdict.
fn missing_required(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .filter(|row| row.required == Some(true) && row.result == LawResult::NotEvaluated)
        .map(|row| {
            format!(
                "laws: required law {} is not-evaluated ({})",
                row.law,
                row.reason.as_deref().unwrap_or("")
            )
        })
        .collect()
}

fn refusal_lines(rows: &[Row], verdict: &str, shown: &str, missing: Vec<String>) -> Vec<String> {
    let mut problems = Vec::new();
    if verdict == "fail" {
        problems.push(refusal(rows, shown));
    }
    problems.extend(missing);
    problems
}

/// Write `<out>/cases.json`: who judged, against which table, and every law.
fn record(rows: &[Row], out: &Path) -> Result<()> {
    let no_refusal = !rows.iter().any(|row| row.result == LawResult::Refuse);
    let passed = no_refusal && missing_required(rows).is_empty();
    let document = json!({
        "protocol_layer": "laws",
        "judge": JUDGE,
        "table_sha256": table_sha256(),
        "passed": passed,
        "laws": rows.iter().map(Row::entry).collect::<Vec<_>>(),
    });
    let text = format!("{}\n", serde_json::to_string_pretty(&document)?);
    let path = out.join("cases.json");
    fs::write(&path, text).with_context(|| format!("write {}", path.display()))
}

/// Judge every law, print the rows and record them. Returns the gate failure
/// naming every refusal and every required law with no verdict.
pub(crate) fn run(ctx: &Ctx<'_>) -> Result<Vec<String>> {
    let out = report_dir(ctx.dir);
    fs::create_dir_all(&out).with_context(|| format!("create {}", out.display()))?;
    println!("\n==> [laws] {JUDGE} judges the cases; no command runs");
    let mut rows = table()?
        .laws
        .iter()
        .map(|law| judge_law(law, ctx))
        .collect::<Result<Vec<_>>>()?;
    if protocol_at_least_1_8(&ctx.cfg.protocol.version) {
        mark_required(&mut rows, &ctx.cfg.crate_.class)?;
    }
    print(&rows);
    let results: Vec<LawResult> = rows.iter().map(|row| row.result).collect();
    let verdict = laws_layer_verdict(&results);
    record(&rows, &out)?;
    let missing = missing_required(&rows);
    let shown = display_under(ctx.dir, &out);
    Ok(refusal_lines(&rows, verdict, &shown, missing))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[derive(Deserialize)]
    struct LayerCorpus {
        laws_layer: Vec<LayerCase>,
    }

    #[derive(Deserialize)]
    struct LayerCase {
        #[serde(rename = "fn")]
        func: String,
        input: LayerInput,
        expect: String,
    }

    #[derive(Deserialize)]
    struct LayerInput {
        results: Vec<LawResult>,
    }

    #[test]
    fn corpus_matches_laws_layer_verdict() {
        let corpus: LayerCorpus =
            serde_json::from_str(include_str!("../../../conformance/tops_core.json"))
                .expect("corpus");
        // Every list of length 0 to 4 over the four results.
        assert_eq!(corpus.laws_layer.len(), 1 + 4 + 16 + 64 + 256);
        let distinct: std::collections::HashSet<String> = corpus
            .laws_layer
            .iter()
            .map(|case| format!("{:?}", case.input.results))
            .collect();
        assert_eq!(distinct.len(), corpus.laws_layer.len());
        for case in &corpus.laws_layer {
            assert_eq!(case.func, "laws_layer");
            assert_eq!(
                laws_layer_verdict(&case.input.results),
                case.expect,
                "{:?}",
                case.input.results
            );
        }
    }

    fn law_of(name: &str) -> TableLaw {
        table()
            .expect("table")
            .laws
            .into_iter()
            .find(|law| law.law == name)
            .expect("law in the table")
    }

    fn checked(name: &str, fun: &'static str, ctor: &'static str) -> Row {
        Row::checked(&law_of(name), fun, ctor, vec!["rust-tops.yaml".into()]).expect("verdict")
    }

    #[test]
    fn a_checked_law_takes_its_verdict_from_the_table() {
        let refused = checked("fmt_is_tier0", "fmt_verdict", "FmtUngated");
        assert_eq!(refused.result, LawResult::Refuse);
        let allowed = checked("fmt_is_tier0", "fmt_verdict", "FmtTier0");
        assert_eq!(allowed.result, LawResult::Allow);
        let soft = checked(
            "no_write_only_state",
            "write_only_verdict",
            "WriteOnlyField",
        );
        assert_eq!(soft.result, LawResult::Ack);
        assert_eq!(soft.entry().get("verdict"), Some(&json!("Ack")));
        assert!(
            soft.line().trim_start().starts_with("Ack"),
            "{}",
            soft.line()
        );
    }

    #[test]
    fn a_multi_argument_case_displays_joined_constructors_and_allows_refusal() {
        let law = law_of("fuzz_untrusted_ingress");
        let refused = Row::checked_args(
            &law,
            "fuzz_verdict",
            &["ParserCodec", "UntrustedNoFuzz"],
            vec!["src/lib.rs:1".into()],
        )
        .expect("verdict");
        assert_eq!(refused.result, LawResult::Refuse);
        assert_eq!(
            refused.entry().get("case"),
            Some(&json!("ParserCodec, UntrustedNoFuzz"))
        );
        assert!(refused.line().contains("ParserCodec, UntrustedNoFuzz"));
        let allowed =
            Row::checked_args(&law, "fuzz_verdict", &["OtherClass", "Trusted"], Vec::new())
                .expect("verdict");
        assert_eq!(allowed.result, LawResult::Allow);
        let Err(err) = Row::checked_args(
            &law,
            "fuzz_verdict",
            &["ParserCodec", "UntrustedNoFuzz", "extra"],
            Vec::new(),
        ) else {
            unreachable!("wrong arity was judged");
        };
        assert!(
            format!("{err}").contains(
                "fuzz_untrusted_ingress: fuzz_verdict(ParserCodec, UntrustedNoFuzz, extra)"
            ),
            "{err}"
        );
    }

    #[test]
    fn a_case_the_table_does_not_hold_is_an_error_never_a_pass() {
        let law = law_of("fmt_is_tier0");
        for (fun, ctor) in [("lock_verdict", "FmtTier0"), ("fmt_verdict", "LockHonest")] {
            let Err(err) = Row::checked(&law, fun, ctor, Vec::new()) else {
                unreachable!("{fun}({ctor}) was judged");
            };
            assert!(
                format!("{err}").contains(&format!("fmt_is_tier0: {fun}({ctor})")),
                "{err}"
            );
        }
    }

    #[test]
    fn the_failure_names_every_refusal_and_no_other_law() {
        let rows = [
            checked("fmt_is_tier0", "fmt_verdict", "FmtUngated"),
            checked(
                "clippy_toolchain_pinned",
                "clippy_pin_verdict",
                "ClippyPinned",
            ),
            checked("lock_honesty", "lock_verdict", "LockDrift"),
            Row::unchecked(
                "evidence_not_self_served",
                "why".into(),
                facts::NO_FACT_READER,
            ),
        ];
        assert_eq!(
            refusal(&rows, "target/rust-tops"),
            "laws: refused fmt_is_tier0, lock_honesty (target/rust-tops/cases.json)"
        );
    }

    #[test]
    fn a_law_without_a_fact_is_recorded_with_its_reason_and_no_verdict() {
        let row = Row::unchecked(
            "evidence_not_self_served",
            "why".into(),
            facts::RUN_DEPENDENT,
        );
        assert_eq!(row.result, LawResult::NotEvaluated);
        assert_eq!(
            row.entry(),
            json!({
                "law": "evidence_not_self_served", "status": "not-evaluated", "case": null,
                "read": [], "verdict": null, "reason": "why", "reason_code": "run_dependent",
            })
        );
        let line = row.line();
        assert!(line.trim_start().starts_with("not-evaluated"), "{line}");
        assert!(line.ends_with(" why"), "{line}");
    }

    #[test]
    fn protocol_at_least_1_8_compares_numbers_not_strings() {
        for version in ["1.8.0", "1.8.1", "1.9.0", "1.10.0", "2.0.0"] {
            assert!(protocol_at_least_1_8(version), "{version}");
        }
        for version in ["1.7.9", "1.7.0", "0.9.9", "1.8", "1.8.0.1", "next"] {
            assert!(!protocol_at_least_1_8(version), "{version}");
        }
    }

    #[test]
    fn required_not_evaluated_rows_are_named_and_entries_carry_required() {
        let mut required = Row::unchecked(
            "lock_honesty",
            "not a git work tree".into(),
            facts::RUN_DEPENDENT,
        );
        required.required = Some(true);
        let mut optional = Row::unchecked(
            "evidence_not_self_served",
            "why".into(),
            facts::NO_FACT_READER,
        );
        optional.required = Some(false);
        let checked = Row::checked(
            &law_of("fmt_is_tier0"),
            "fmt_verdict",
            "FmtTier0",
            Vec::new(),
        )
        .expect("verdict");
        let rows = [required, optional, checked];
        assert_eq!(
            missing_required(&rows),
            ["laws: required law lock_honesty is not-evaluated (not a git work tree)"]
        );
        assert_eq!(rows[0].entry().get("required"), Some(&json!(true)));
        assert_eq!(rows[1].entry().get("required"), Some(&json!(false)));
        assert_eq!(rows[2].entry().get("required"), None);
    }

    #[test]
    fn the_table_digest_is_that_of_the_embedded_table() {
        use sha2::{Digest, Sha256};
        let digest = format!("{:x}", Sha256::digest(profiles::LAWS_JSON.as_bytes()));
        assert_eq!(table_sha256(), digest);
        assert_eq!(profiles::LAWS_SHA256, format!("{digest}\n"));
    }

    #[test]
    fn the_table_lists_all_53_laws() {
        assert_eq!(law_total(), 53);
        assert_eq!(
            table()
                .expect("table")
                .laws
                .first()
                .map(|law| law.law.clone()),
            Some("evidence_not_self_served".to_string())
        );
    }

    #[test]
    fn only_an_enabled_laws_layer_naming_the_retired_runner_is_warned() {
        let layer = |id: &str, enabled: bool, runner: &str| Layer {
            id: id.into(),
            enabled,
            tier: Some(0),
            runner: Some(runner.into()),
        };
        let warned = |layers: &[Layer]| retired_runner(layers).is_some();
        assert!(warned(&[layer("laws", true, "bend")]));
        assert!(!warned(&[layer("laws", false, "bend")]));
        assert!(!warned(&[layer("laws", true, "cargo-tops")]));
        assert!(!warned(&[layer("unit", true, "bend")]));
        assert!(!warned(&[]));
    }

    #[test]
    fn report_dir_prefers_a_nonempty_cargo_target_dir() {
        let project = Path::new("/proj");
        let got = resolve_report_dir(project, Some("/env-target"), Some("/meta-target"));
        assert_eq!(got, PathBuf::from("/env-target/rust-tops"));
        // Cargo runs in the project, so a relative target dir is under it.
        let got = resolve_report_dir(project, Some("out/"), Some("/meta-target"));
        assert_eq!(got, PathBuf::from("/proj/out/rust-tops"));
    }

    #[test]
    fn report_dir_uses_metadata_when_the_env_is_empty() {
        let project = Path::new("/proj");
        assert_eq!(
            resolve_report_dir(project, Some("  "), Some("/meta-target")),
            PathBuf::from("/meta-target/rust-tops")
        );
        assert_eq!(
            resolve_report_dir(project, None, Some("/meta-target")),
            PathBuf::from("/meta-target/rust-tops")
        );
    }

    #[test]
    fn the_workspace_root_is_read_from_the_same_metadata() {
        let dir = crate::scratch::Scratch::temp("cargo-tops-root").expect("scratch");

        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"root-fixture\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), "// fixture\n").unwrap();
        let root = workspace_root(&dir).expect("cargo metadata");
        assert_eq!(root, dir.to_path_buf());
        assert_eq!(workspace_root(&dir.join("absent")), None);

        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn metadata_target_reads_target_directory() {
        let dir = crate::scratch::Scratch::temp("cargo-tops-meta").expect("scratch");

        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"meta-fixture\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), "// fixture\n").unwrap();
        let got = metadata_target(&dir).expect("cargo metadata");
        assert!(Path::new(&got).is_absolute(), "{got}");
        assert!(got.contains("target"), "{got}");
        let report = resolve_report_dir(&dir, None, Some(&got));
        assert_eq!(report, PathBuf::from(got).join("rust-tops"));

        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn report_dir_reuses_one_cargo_metadata_and_shares_the_artifact_dir() {
        let _lock = lock_target_env();
        let dir = crate::scratch::Scratch::temp("cargo-tops-meta-once").expect("scratch");

        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"meta-once\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), "// fixture\n").unwrap();
        let _env = EnvGuard::remove("CARGO_TARGET_DIR");
        begin_gate();
        let before = META_SPAWNS.with(|count| count.get());
        let first = report_dir(&dir);
        let second = report_dir(&dir);
        let after = META_SPAWNS.with(|count| count.get());
        assert_eq!(first, second);
        assert_eq!(artifact_dir(&dir), first);
        assert_eq!(after - before, 1, "cargo metadata ran more than once");

        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "two-project metadata fixture asserts each project spawns once in one gate"
    )]
    fn a_second_project_on_the_same_thread_spawns_its_own_metadata() {
        let _lock = lock_target_env();
        let root = crate::scratch::Scratch::temp("cargo-tops-two-projects").expect("scratch");

        drop(fs::remove_dir_all(&root));
        let alpha = root.join("alpha");
        let beta = root.join("beta");
        for (dir, name) in [(&alpha, "alpha"), (&beta, "beta")] {
            fs::create_dir_all(dir.join("src")).unwrap();
            fs::write(
                dir.join("Cargo.toml"),
                format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n"),
            )
            .unwrap();
            fs::write(dir.join("src/lib.rs"), "// fixture\n").unwrap();
        }
        let _env = EnvGuard::remove("CARGO_TARGET_DIR");
        begin_gate();
        let before = META_SPAWNS.with(|count| count.get());
        let first = report_dir(&alpha);
        let after_first = META_SPAWNS.with(|count| count.get());
        let second = report_dir(&beta);
        let after_second = META_SPAWNS.with(|count| count.get());
        assert_eq!(
            after_first - before,
            1,
            "the first project did not spawn metadata"
        );
        assert_eq!(
            after_second - after_first,
            1,
            "the second project reused the first project's metadata"
        );
        assert_ne!(first, second);
        assert!(first.ends_with("alpha/target/rust-tops"), "{first:?}");
        assert!(second.ends_with("beta/target/rust-tops"), "{second:?}");
        let again = report_dir(&alpha);
        let after_again = META_SPAWNS.with(|count| count.get());
        assert_eq!(again, first);
        assert_eq!(
            after_again, after_second,
            "the first project spawned again inside the same gate"
        );

        drop(fs::remove_dir_all(&root));
    }

    #[test]
    fn a_second_gate_on_the_same_project_resolves_metadata_again() {
        let _lock = lock_target_env();
        let dir = crate::scratch::Scratch::temp("cargo-tops-second-gate").expect("scratch");

        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"second-gate\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), "// fixture\n").unwrap();
        let _env = EnvGuard::remove("CARGO_TARGET_DIR");
        begin_gate();
        let before = META_SPAWNS.with(|count| count.get());
        let first = report_dir(&dir);
        let second = report_dir(&dir);
        let after_gate = META_SPAWNS.with(|count| count.get());
        assert_eq!(first, second);
        assert_eq!(after_gate - before, 1, "one gate spawned metadata twice");
        begin_gate();
        let third = report_dir(&dir);
        let after_next = META_SPAWNS.with(|count| count.get());
        assert_eq!(third, first);
        assert_eq!(
            after_next - after_gate,
            1,
            "the next gate reused the previous metadata"
        );

        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn a_nonempty_cargo_target_dir_skips_metadata_and_moves_artifacts() {
        let _lock = lock_target_env();
        let project = crate::scratch::Scratch::temp("cargo-tops-env-target").expect("scratch");

        drop(fs::remove_dir_all(&project));
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"env-target\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(project.join("src/lib.rs"), "// fixture\n").unwrap();
        let outside = crate::scratch::Scratch::temp("cargo-tops-outside-target").expect("scratch");
        let _env = EnvGuard::set("CARGO_TARGET_DIR", &outside.to_string_lossy());
        let before = META_SPAWNS.with(|count| count.get());
        let got = report_dir(&project);
        let again = artifact_dir(&project);
        let after = META_SPAWNS.with(|count| count.get());
        assert_eq!(got, outside.join("rust-tops"));
        assert_eq!(again, got);
        assert_eq!(
            after, before,
            "a set CARGO_TARGET_DIR still spawned cargo metadata"
        );

        drop(fs::remove_dir_all(&project));
    }

    #[test]
    fn report_dir_falls_back_to_the_project_target() {
        let project = Path::new("/proj");
        assert_eq!(
            resolve_report_dir(project, None, None),
            PathBuf::from("/proj/target/rust-tops")
        );
        assert_eq!(
            resolve_report_dir(project, Some(""), Some("")),
            PathBuf::from("/proj/target/rust-tops")
        );
    }

    fn lock_target_env() -> std::sync::MutexGuard<'static, ()> {
        TARGET_ENV.lock().unwrap_or_else(|err| err.into_inner())
    }

    static TARGET_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct EnvGuard {
        key: &'static str,
        prev: Option<String>,
    }

    impl EnvGuard {
        fn remove(key: &'static str) -> Self {
            let prev = std::env::var(key).ok();
            std::env::remove_var(key);
            Self { key, prev }
        }

        fn set(key: &'static str, value: &str) -> Self {
            let prev = std::env::var(key).ok();
            std::env::set_var(key, value);
            Self { key, prev }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(value) => std::env::set_var(self.key, value),
                None => std::env::remove_var(self.key),
            }
        }
    }
}
