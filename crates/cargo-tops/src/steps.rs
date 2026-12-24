//! Argv steps for `cargo tops gate`.
//!
//! A layer is a list of [`Step`] values chained with `&&`, not one shell
//! string. [`tool_binary`] names the binary the command runs. `mkdir` and
//! `sh` are not that binary when the command runs `cargo llvm-cov` or
//! `cargo mutants`.
//!
//! A mutation diff that failed is [`Outcome::Failed`]. No config key waives
//! it. A diff that succeeded and is empty is [`Outcome::Vacuous`]: print it,
//! and count it for no law. [`init_exemptions`] is empty; `init` writes none.
//!
//! `main.rs` is the caller.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DIFF_NAME: &str = "rust-tops.diff";

/// The patch coverage diff, under the gate's artifact directory.
pub(crate) const PATCH_DIFF: &str = "patch.diff";
/// The coverage layer's LCOV, under the gate's artifact directory.
pub(crate) const LCOV: &str = "lcov.info";
/// The coverage layer's per-file summary (`llvm.coverage.json.export`),
/// under the gate's artifact directory. The floors are judged on it.
pub(crate) const SUMMARY: &str = "coverage.json";
/// The crap layer's report, under the gate's artifact directory.
pub(crate) const CRAP: &str = "crap.json";

/// What a step is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// [`tool_binary`] must be on `PATH`. A miss does not pass the layer.
    Tool,
    /// Run `argv`. A non-zero status is [`Outcome::Failed`].
    Command,
    /// `test -s`: the artifact exists and is non-empty.
    Artifact,
    /// Run a toolchain preflight: a missing program or non-zero exit is
    /// [`Outcome::ToolMissing`]; exit 0 whose first line lacks `expect` is
    /// [`Outcome::ToolMismatch`].
    Probe,
}

/// One argv invocation in a layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub argv: Vec<String>,
    pub kind: Kind,
    /// For a [`Kind::Probe`]: the prefix its first output line must start with.
    pub expect: Option<String>,
    /// For a [`Kind::Probe`]: the install or setup hint in a failure note.
    pub hint: Option<String>,
}

impl Step {
    #[must_use]
    pub(crate) fn new(kind: Kind, argv: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            kind,
            argv: argv.into_iter().map(Into::into).collect(),
            expect: None,
            hint: None,
        }
    }

    /// A preflight probe: exit 0 and, when `expect` is given, a first line
    /// starting with it. A failed probe stops its layer as an environment
    /// fault (`ToolMissing` or `ToolMismatch`, exit 3).
    #[must_use]
    pub(crate) fn probe(
        argv: impl IntoIterator<Item = impl Into<String>>,
        expect: Option<&str>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            argv: argv.into_iter().map(Into::into).collect(),
            kind: Kind::Probe,
            expect: expect.map(str::to_string),
            hint: Some(hint.into()),
        }
    }

    #[must_use]
    pub(crate) fn tool(argv: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::new(Kind::Tool, argv)
    }

    #[must_use]
    pub(crate) fn command(argv: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::new(Kind::Command, argv)
    }

    /// `test -s <path>`.
    #[must_use]
    pub(crate) fn artifact(path: impl Into<String>) -> Self {
        let path = path.into();
        Self::new(Kind::Artifact, ["test", "-s", path.as_str()])
    }

    /// Program and its arguments. Empty argv is `None`.
    #[must_use]
    pub(crate) fn program(&self) -> Option<(&str, &[String])> {
        let (program, args) = self.argv.split_first()?;
        Some((program.as_str(), args))
    }

    /// Path a [`Kind::Artifact`] step checks.
    #[must_use]
    pub(crate) fn artifact_path(&self) -> Option<&Path> {
        match self.kind {
            Kind::Artifact => self.argv.last().map(Path::new),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn display(&self) -> String {
        self.argv.join(" ")
    }
}

/// How a step or a mutation diff finished.
///
/// [`Failed`](Self::Failed) and [`Vacuous`](Self::Vacuous) are different.
/// Vacuous counts for no law.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Passed,
    Failed,
    ToolMissing,
    /// A pinned tool ran and printed a version other than its pin in
    /// `rust-tops.lock`. Like `ToolMissing`, the verdict rests on the
    /// environment.
    ToolMismatch,
    /// The diff command succeeded and the diff is empty.
    Vacuous,
}

impl Outcome {
    /// The tool the layer needs is absent or not the pinned one: the layer ran
    /// no command and the verdict rests on the environment.
    #[must_use]
    pub(crate) fn lacks_tool(self) -> bool {
        matches!(self, Self::ToolMissing | Self::ToolMismatch)
    }

    /// `Some(true)` pass, `Some(false)` fail, `None` when no law may count it.
    #[must_use]
    pub(crate) fn law_verdict(self) -> Option<bool> {
        match self {
            Self::Passed => Some(true),
            Self::Failed | Self::ToolMissing | Self::ToolMismatch => Some(false),
            Self::Vacuous => None,
        }
    }

    /// Vacuous is not a pass and not a fail, so no law counts it.
    #[must_use]
    pub(crate) fn counts_for_a_law(self) -> bool {
        self.law_verdict().is_some()
    }

    /// Gate failure. Vacuous does not fail the gate.
    #[must_use]
    pub(crate) fn fails_the_gate(self) -> bool {
        matches!(self, Self::Failed | Self::ToolMissing | Self::ToolMismatch)
    }
}

impl Outcome {
    /// The words a run's outcome is named by in a problem line.
    fn label(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "Failed",
            Self::ToolMissing => "not on PATH",
            Self::ToolMismatch => "not the pinned version",
            Self::Vacuous => "Vacuous",
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// The binary a tool step names was not on `PATH`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MissingTool {
    pub binary: String,
}

impl fmt::Display for MissingTool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let binary = &self.binary;
        write!(
            f,
            "`{binary}` not on PATH (install it; cargo-tops does not vendor engines)"
        )
    }
}

impl std::error::Error for MissingTool {}

/// `Ok` when the binary [`tool_binary`] names is on `PATH`.
///
/// Call this for [`Kind::Tool`]. The name is the binary the command runs,
/// not the first word of a shell string.
pub(crate) fn check_tool(argv: &[String]) -> Result<(), MissingTool> {
    let binary = tool_binary(argv).unwrap_or_else(|| "command".to_string());
    if binary_present(&binary) {
        Ok(())
    } else {
        Err(MissingTool { binary })
    }
}

/// Binary the command actually runs.
///
/// Walks `&&` and `;` segments and unwraps `sh -c`. A leading `mkdir` or
/// `sh` is not the result when a later segment runs `cargo llvm-cov` or
/// `cargo mutants`.
#[must_use]
pub(crate) fn tool_binary(argv: &[String]) -> Option<String> {
    let tokens = tokens_from_argv(argv);
    best_binary(&split_chain(&tokens))
}

/// Coverage is `mkdir`, then `cargo llvm-cov`, then `test -s`, with
/// [`LCOV`] under `dir`, the gate's artifact directory, then the per-file
/// [`SUMMARY`] of the same run (`cargo llvm-cov report`, which reads that
/// run's profiles and runs no test) and its `test -s`.
/// The tool step names `cargo-llvm-cov`, not `mkdir`. It runs the suite with
/// the same `--workspace`, `--all-features` and `--profile ci` as `unit`, so
/// its run can stand for `unit`, `integration` and `property`. The run is
/// workspace-wide even for a crate's instance, so a test in any member
/// counts; the floors judge only that crate's files (`scope`).
#[must_use]
pub(crate) fn coverage_steps(dir: &Path) -> Vec<Step> {
    let dir_shown = dir.display().to_string();
    let lcov = dir.join(LCOV).display().to_string();
    let summary = dir.join(SUMMARY).display().to_string();
    vec![
        Step::command(["mkdir", "-p", dir_shown.as_str()]),
        Step::tool([
            "cargo",
            "llvm-cov",
            "nextest",
            "--workspace",
            "--all-features",
            "--profile",
            "ci",
            "--lcov",
            "--output-path",
            lcov.as_str(),
        ]),
        Step::artifact(lcov),
        Step::tool([
            "cargo",
            "llvm-cov",
            "report",
            "--json",
            "--summary-only",
            "--output-path",
            summary.as_str(),
        ]),
        Step::artifact(summary),
    ]
}

/// Coverage steps plus the patch diff step when a patch floor is configured.
/// A missing or unresolved base writes an empty diff; the judge names the
/// base fault and fails the coverage layer.
#[must_use]
pub(crate) fn coverage_steps_with_patch(dir: &Path, base: &Base) -> Vec<Step> {
    let mut steps = coverage_steps(dir);
    let diff_path = dir.join(PATCH_DIFF);
    let from = match base {
        Base::Found { name, .. } => Some(name.as_str()),
        Base::Unresolved { .. } | Base::Missing { .. } => None,
    };
    let script = patch_diff_script(dir, &diff_path, from);
    steps.push(Step::command(["sh", "-c", script.as_str()]));
    steps
}

/// The committed `HEAD` diff from the merge base, with renames and no
/// context. With no base the file is empty and the judge fails closed.
fn patch_diff_script(report_dir: &Path, diff_path: &Path, base: Option<&str>) -> String {
    let dir = shell_quote(&report_dir.display().to_string());
    let file = shell_quote(&diff_path.display().to_string());
    let Some(name) = base else {
        return format!("mkdir -p {dir} && : > {file}");
    };
    format!(
        "mkdir -p {dir} && git rev-parse --verify --quiet HEAD >/dev/null &&          base=\"$(git merge-base {} HEAD)\" &&          git -c core.quotePath=false diff --find-renames --unified=0 --no-color          --no-ext-diff \"$base\" HEAD > {file} || {{ \
         echo 'coverage: patch diff failed; pass `--base <ref>` and use `fetch-depth: 0` in CI or a shallow clone' >&2; exit 1; }}",
        shell_quote(name)
    )
}

/// The Miri layer: a `cargo +<nightly> miri --version` preflight, then the
/// library Miri test run over the workspace.
#[must_use]
pub(crate) fn miri_steps(nightly: &str) -> Vec<Step> {
    let toolchain = format!("+{nightly}");
    let hint = format!(
        "install the dated nightly and Miri: `rustup toolchain install {nightly} --component miri,rust-src`"
    );
    vec![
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
    ]
}

/// The fuzz layer: a dated-nightly preflight, then one bounded `fuzz run`
/// per target, in the order given.
#[must_use]
pub(crate) fn fuzz_steps(nightly: &str, targets: &[String], seconds: u64) -> Vec<Step> {
    let toolchain = format!("+{nightly}");
    let hint = format!(
        "install the dated nightly and cargo-fuzz 0.13.2: `rustup toolchain install {nightly}` and `cargo install --locked cargo-fuzz --version 0.13.2`"
    );
    let budget = format!("-max_total_time={seconds}");
    let mut steps = vec![Step::probe(
        ["cargo", toolchain.as_str(), "fuzz", "--version"],
        None,
        hint.as_str(),
    )];
    for target in targets {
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
    steps
}

/// The Callgrind layer on Linux: a `valgrind --version` preflight, then the
/// `hot` benchmark target under the runner.
#[must_use]
pub(crate) fn callgrind_steps() -> Vec<Step> {
    vec![
        Step::probe(
            ["valgrind", "--version"],
            None,
            "bench-callgrind needs Linux and valgrind: `sudo apt-get install -y --no-install-recommends valgrind`",
        ),
        Step::tool(["cargo", "bench", "--workspace", "--bench", "hot"]),
    ]
}

/// The Kani layer's command with the configured unwind bound.
#[must_use]
pub(crate) fn kani_steps(unwind: u64) -> Vec<Step> {
    let bound = unwind.to_string();
    vec![Step::tool([
        "cargo",
        "kani",
        "--workspace",
        "--unwind",
        bound.as_str(),
    ])]
}

/// Removes [`PATCH_DIFF`], [`LCOV`], [`SUMMARY`] and [`CRAP`] under `dir`,
/// so that no layer, floor or law reads a coverage file its own run did not
/// write. One that is not there is already removed.
pub(crate) fn clear_coverage(dir: &Path) -> anyhow::Result<()> {
    [PATCH_DIFF, LCOV, SUMMARY, CRAP]
        .iter()
        .try_for_each(|name| {
            let path = dir.join(name);
            match fs::remove_file(&path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    Err(anyhow::Error::new(err).context(format!("remove {}", path.display())))
                }
                _ => Ok(()),
            }
        })
}

/// `test -s` is true when the path exists and its size is greater than zero.
/// An empty artifact is [`Outcome::Failed`], not [`Outcome::Vacuous`].
#[must_use]
pub(crate) fn artifact_outcome(path: &Path) -> Outcome {
    let present = fs::metadata(path).is_ok_and(|meta| meta.len() > 0);
    if present {
        Outcome::Passed
    } else {
        Outcome::Failed
    }
}

/// A failed or vacuous outcome stops the `&&` chain. Only a pass continues.
#[must_use]
pub(crate) fn chain_continues(outcome: Outcome) -> bool {
    outcome == Outcome::Passed
}

/// One layer id and the date the exemption stops.
///
/// Not a list of layers. [`init_exemptions`] is what `init` writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Exemption {
    pub layer: String,
    pub expires: String,
}

/// Why [`Exemption::new`] refused a value.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExemptionError {
    /// Missing layer id, or more than one.
    Layer,
    /// Expiry is not a real `YYYY-MM-DD` date.
    Expiry,
}

#[cfg(test)]
impl fmt::Display for ExemptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Layer => "an exemption names one layer id",
            Self::Expiry => "an exemption needs an expiry date (YYYY-MM-DD)",
        })
    }
}

#[cfg(test)]
impl std::error::Error for ExemptionError {}

#[cfg(test)]
impl Exemption {
    /// `layer` is one id such as `mutation`. `expires` is `YYYY-MM-DD`.
    pub(crate) fn new(
        layer: impl AsRef<str>,
        expires: impl AsRef<str>,
    ) -> Result<Self, ExemptionError> {
        let layer = layer.as_ref();
        if !one_layer(layer) {
            return Err(ExemptionError::Layer);
        }
        let expires = expires.as_ref();
        if !crate::expiry::valid_expiry(expires) {
            return Err(ExemptionError::Expiry);
        }
        Ok(Self {
            layer: layer.to_string(),
            expires: expires.to_string(),
        })
    }
}

/// Exemptions `init` writes. Always none.
#[must_use]
pub(crate) fn init_exemptions() -> &'static [Exemption] {
    &[]
}

/// Classify a mutation diff. A failed command is [`Outcome::Failed`] even
/// when the diff is empty. There is no waiver parameter and no config key
/// is read. A successful empty diff is [`Outcome::Vacuous`].
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "diff_outcome names the two boolean mutation diff inputs in its signature"
)]
pub(crate) fn diff_outcome(command_ok: bool, empty: bool) -> Outcome {
    if !command_ok {
        return Outcome::Failed;
    }
    if empty {
        Outcome::Vacuous
    } else {
        Outcome::Passed
    }
}

/// Read the diff file only after the command succeeded.
///
/// A failed command is [`Outcome::Failed`] even if a stale diff is sitting
/// at `diff_path`. A successful empty file is [`Outcome::Vacuous`].
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "judge_diff takes the command success flag and reads the diff path"
)]
pub(crate) fn judge_diff(command_ok: bool, diff_path: &Path) -> Outcome {
    if !command_ok {
        return diff_outcome(false, false);
    }
    match fs::metadata(diff_path) {
        Ok(meta) if meta.len() == 0 => diff_outcome(true, true),
        Ok(_) => diff_outcome(true, false),
        Err(_) => diff_outcome(false, false),
    }
}

/// Where the mutation base came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BaseSource {
    /// `--base <ref>`.
    Flag,
    /// `gates.base_ref` in `rust-tops.yaml`.
    Key,
    /// The remote's default branch, `refs/remotes/origin/HEAD`.
    OriginHead,
}

impl BaseSource {
    /// How a message names the source.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Flag => "--base",
            Self::Key => "gates.base_ref",
            Self::OriginHead => "origin/HEAD",
        }
    }

    /// How `report.json` names the source.
    pub(crate) fn report_name(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Key => "key",
            Self::OriginHead => "origin/HEAD",
        }
    }
}

/// The ref the mutation diff starts from, and what became of looking for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Base {
    /// A ref that names a commit.
    Found { source: BaseSource, name: String },
    /// A ref a flag or the config named that is not a commit: the layer
    /// fails, naming it.
    Unresolved { source: BaseSource, name: String },
    /// Nothing named a base and the remote has no default branch. `tried`
    /// has one line per source; `ci` is whether `CI` was set when the plan
    /// was made, which decides whether the layer fails or is vacuous.
    Missing { tried: Vec<String>, ci: bool },
}

impl Base {
    /// A base nothing was asked for: the layer that would use it is off.
    pub(crate) fn unused() -> Self {
        Self::Missing {
            tried: Vec::new(),
            ci: false,
        }
    }
}

/// The base for the mutation diff: `flag`, else `key`, else the remote's
/// default branch (`origin/HEAD`). A named base is never replaced by a later
/// source, so one that does not resolve is [`Base::Unresolved`].
pub(crate) fn resolve_base(dir: &Path, flag: Option<&str>, key: Option<&str>) -> Base {
    let named = flag
        .map(|name| (BaseSource::Flag, name))
        .or_else(|| key.map(|name| (BaseSource::Key, name)));
    match named {
        Some((source, name)) => {
            let name = name.to_string();
            if names_a_commit(dir, &name) {
                Base::Found { source, name }
            } else {
                Base::Unresolved { source, name }
            }
        }
        None => match origin_head(dir) {
            Ok(name) => Base::Found {
                source: BaseSource::OriginHead,
                name,
            },
            Err(note) => Base::Missing {
                tried: vec![
                    "--base: not given".to_string(),
                    "gates.base_ref: not set".to_string(),
                    note,
                ],
                ci: ci_active(std::env::var("CI").ok().as_deref()),
            },
        },
    }
}

/// The remote's default branch as a ref, or why there is none.
fn origin_head(dir: &Path) -> Result<String, String> {
    let named = git_line(
        dir,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    );
    match named {
        Some(name) if names_a_commit(dir, &name) => Ok(name),
        Some(name) => Err(format!(
            "origin/HEAD: points at {name}, which is not a commit"
        )),
        // Not a symbolic ref: a direct one, or none.
        None => direct_head(dir),
    }
}

/// `origin/HEAD` as a direct ref: a base when it names a commit.
fn direct_head(dir: &Path) -> Result<String, String> {
    if names_a_commit(dir, "origin/HEAD") {
        return Ok("origin/HEAD".to_string());
    }
    let exists = git_line(dir, &["rev-parse", "--verify", "--quiet", "origin/HEAD"]).is_some();
    Err(if exists {
        "origin/HEAD: not a commit"
    } else {
        "origin/HEAD: not set"
    }
    .to_string())
}

/// Why the mutation layer stopped before `cargo mutants`, and its outcome.
/// This is the one place the words live: stdout, the report's `detail` and
/// its `problems` all print what this returns. `diff` is the outcome of the
/// diff command, or `Failed` for a base that was never tried. `None` means
/// the diff passed and mutants runs.
pub(crate) fn stop_note(base: &Base, diff: Outcome) -> Option<(Outcome, String)> {
    match base {
        Base::Unresolved { source, name } => Some((
            Outcome::Failed,
            format!(
                "{} names `{name}`, which is not a commit; the mutation diff cannot start there",
                source.label()
            ),
        )),
        Base::Missing { tried, ci: true } => missing_stop(diff, no_base_in_ci(tried)),
        Base::Missing { tried, ci: false } => missing_stop(diff, no_base_outside_ci(tried)),
        Base::Found { name, .. } => found_stop(name, diff),
    }
}

/// A stop with no base: the empty diff gives `empty`, a failed one is never
/// waived.
fn missing_stop(diff: Outcome, empty: (Outcome, String)) -> Option<(Outcome, String)> {
    match diff {
        Outcome::Vacuous => Some(empty),
        Outcome::Failed => Some((
            Outcome::Failed,
            "the mutation diff did not succeed; a failed diff is never waived".to_string(),
        )),
        _ => None,
    }
}

/// A stop with a base that is a commit: an empty diff, or no merge-base.
fn found_stop(name: &str, diff: Outcome) -> Option<(Outcome, String)> {
    match diff {
        Outcome::Vacuous => Some((
            Outcome::Vacuous,
            format!(
                "the diff from `git merge-base {name} HEAD` is empty; \
                 cargo mutants did not run and no law counts this layer"
            ),
        )),
        Outcome::Failed => Some((
            Outcome::Failed,
            format!(
                "the mutation diff did not succeed: `{name}` and HEAD share no history, \
                 as in a shallow checkout (use `fetch-depth: 0`); a failed diff is never waived"
            ),
        )),
        _ => None,
    }
}

/// No source gave a base under CI: a base that was never fetched must not
/// read as a clean diff.
fn no_base_in_ci(tried: &[String]) -> (Outcome, String) {
    (
        Outcome::Failed,
        format!(
            "no mutation base ({}); under CI that is never a clean diff. \
             Check out with `fetch-depth: 0` and pass `--base <ref>`, or set `gates.base_ref`",
            tried.join("; ")
        ),
    )
}

/// No source gave a base outside CI: the diff is empty and the layer vacuous.
fn no_base_outside_ci(tried: &[String]) -> (Outcome, String) {
    (
        Outcome::Vacuous,
        format!(
            "{}; the mutation diff is empty; \
             cargo mutants did not run and no law counts this layer",
            no_base(tried)
        ),
    )
}

/// What was looked for and not found, with no outcome after it.
fn no_base(tried: &[String]) -> String {
    format!("no mutation base ({})", tried.join("; "))
}

/// What is wrong with the base, worded with no outcome: a row that never
/// reached the diff (a missing tool, a dry run) says only this. `None` for
/// a base that is a commit.
pub(crate) fn base_finding(base: &Base) -> Option<String> {
    match base {
        Base::Found { .. } => None,
        Base::Missing { tried, ci: false } => Some(no_base(tried)),
        Base::Missing { tried, ci: true } => Some(no_base_in_ci(tried).1),
        Base::Unresolved { .. } => stop_note(base, Outcome::Failed).map(|(_, note)| note),
    }
}

/// The first line git prints for `args`, when it succeeds with one.
fn git_line(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or_default().trim();
    (out.status.success() && !line.is_empty()).then(|| line.to_string())
}

/// Whether `name` is a ref that names a commit. A name that starts with `-`
/// is never one: it would be read as an option.
fn names_a_commit(dir: &Path, name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && git_line(
            dir,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{name}^{{commit}}"),
            ],
        )
        .is_some()
}

/// Whether `CI` says this is a CI run: set, not empty, and not `false` or
/// `0` in any case.
pub(crate) fn ci_active(value: Option<&str>) -> bool {
    value
        .map(str::trim)
        .is_some_and(|text| !text.is_empty() && text != "0" && !text.eq_ignore_ascii_case("false"))
}

/// Mutation diff command, then the `cargo mutants` tool step.
///
/// The diff command writes `<report_dir>/rust-tops.diff`: the changes from
/// `git merge-base <base> HEAD` to `HEAD`. Run it with the project as the
/// working directory. [`MutationPlan::after_diff`] runs mutants only after a
/// non-empty diff; a failed diff is not waived, and an empty diff is not
/// handed to `cargo mutants`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MutationPlan {
    pub diff: Step,
    pub diff_path: PathBuf,
    pub mutants: Step,
    pub base: Base,
    /// Where `cargo mutants` writes `mutants.out`: the report directory, so
    /// the gate reads the files this run wrote and no setting of the
    /// adopter's moves them.
    pub output: PathBuf,
}

impl MutationPlan {
    #[must_use]
    pub(crate) fn new(report_dir: &Path, base: Base) -> Self {
        let diff_path = report_dir.join(DIFF_NAME);
        let diff_arg = diff_path.display().to_string();
        let from = match &base {
            Base::Found { name, .. } | Base::Unresolved { name, .. } => Some(name.as_str()),
            Base::Missing { .. } => None,
        };
        let script = mutation_diff_script(report_dir, &diff_path, from);
        let diff = Step::command(["sh", "-c", script.as_str()]);
        let output_arg = report_dir.display().to_string();
        let mutants = Step::tool([
            "cargo",
            "mutants",
            "--test-tool",
            "nextest",
            "--in-diff",
            diff_arg.as_str(),
            "-j",
            "2",
            "--output",
            output_arg.as_str(),
        ]);
        Self {
            diff,
            diff_path,
            mutants,
            base,
            output: report_dir.to_path_buf(),
        }
    }

    /// Mutants runs only when the diff passed. Failed and Vacuous stop.
    #[must_use]
    pub(crate) fn after_diff(&self, outcome: Outcome) -> Option<&Step> {
        chain_continues(outcome).then_some(&self.mutants)
    }
}

/// Not a git work tree, or no commit: the command fails. With a base: the
/// diff from `git merge-base <base> HEAD` to `HEAD`, and no merge-base is a
/// failure. With none: an empty diff, so the layer is Vacuous.
fn mutation_diff_script(report_dir: &Path, diff_path: &Path, base: Option<&str>) -> String {
    let dir = shell_quote(&report_dir.display().to_string());
    let file = shell_quote(&diff_path.display().to_string());
    let head = format!("mkdir -p {dir} && git rev-parse --verify --quiet HEAD >/dev/null");
    match base {
        Some(name) => format!(
            "{head} && base=\"$(git merge-base {} HEAD)\" \
             && git diff \"$base\" HEAD --unified=0 > {file}",
            shell_quote(name)
        ),
        None => format!("{head} && : > {file}"),
    }
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
fn one_layer(layer: &str) -> bool {
    !layer.is_empty()
        && !layer.starts_with('-')
        && !layer.ends_with('-')
        && !layer.contains("--")
        && layer
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn binary_present(binary: &str) -> bool {
    on_path(binary) || aliases(binary).iter().any(|name| on_path(name))
}

fn aliases(binary: &str) -> &'static [&'static str] {
    match binary {
        "cargo-kani" => &["kani"],
        _ => &[],
    }
}

fn on_path(bin: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| is_executable(&dir.join(bin)))
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn tokens_from_argv(argv: &[String]) -> Vec<String> {
    if let Some(tokens) = sh_c_argv(argv) {
        return unwrap_all(tokens);
    }
    let mut tokens = Vec::new();
    for arg in argv {
        if contains_shell_syntax(arg) {
            tokens.extend(tokenize(arg));
        } else {
            tokens.push(arg.clone());
        }
    }
    unwrap_all(tokens)
}

/// The tokens of a `sh -c <script> [args...]` argv, when it is one.
fn sh_c_argv(argv: &[String]) -> Option<Vec<String>> {
    let [shell, flag, script, rest @ ..] = argv else {
        return None;
    };
    if shell != "sh" || flag != "-c" {
        return None;
    }
    let mut tokens = tokenize(script);
    tokens.extend(rest.iter().cloned());
    Some(tokens)
}

fn contains_shell_syntax(arg: &str) -> bool {
    arg.contains([' ', '\t', '\n', '&', ';', '|', '\'', '"', '$', '>', '<'])
}

fn unwrap_all(mut tokens: Vec<String>) -> Vec<String> {
    for _ in 0..8 {
        let (next, changed) = unwrap_once(&tokens);
        if !changed {
            return next;
        }
        tokens = next;
    }
    tokens
}

fn unwrap_once(tokens: &[String]) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut changed = false;
    let mut rest = tokens;
    while let [head, tail @ ..] = rest {
        if let [flag, command, after @ ..] = tail {
            if head == "sh" && flag == "-c" {
                out.extend(tokenize(command));
                rest = after;
                changed = true;
                continue;
            }
        }
        out.push(head.clone());
        rest = tail;
    }
    (out, changed)
}

fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut buf = String::new();
    let mut chars = input.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => quoted_char(c, q, &mut quote, &mut buf),
            None => unquoted_char(c, &mut chars, &mut tokens, &mut buf, &mut quote),
        }
    }
    flush(&mut tokens, &mut buf);
    tokens
}

fn quoted_char(c: char, q: char, quote: &mut Option<char>, buf: &mut String) {
    if c == q {
        *quote = None;
    } else {
        buf.push(c);
    }
}

fn unquoted_char(
    c: char,
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    tokens: &mut Vec<String>,
    buf: &mut String,
    quote: &mut Option<char>,
) {
    match c {
        '\'' | '"' => *quote = Some(c),
        ' ' | '\t' | '\n' | '\r' => flush(tokens, buf),
        _ if operator(c, chars, tokens, buf) => {}
        _ => buf.push(c),
    }
}

/// A shell control operator starting at `c`: `&&`, `||`, `;` or `|`.
fn operator(
    c: char,
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    tokens: &mut Vec<String>,
    buf: &mut String,
) -> bool {
    match c {
        '&' if chars.peek() == Some(&'&') => {
            chars.next();
            flush(tokens, buf);
            tokens.push("&&".to_string());
        }
        '|' if chars.peek() == Some(&'|') => {
            chars.next();
            flush(tokens, buf);
            tokens.push("||".to_string());
        }
        ';' | '|' => {
            flush(tokens, buf);
            tokens.push(c.to_string());
        }
        _ => return false,
    }
    true
}

fn flush(tokens: &mut Vec<String>, buf: &mut String) {
    if !buf.is_empty() {
        tokens.push(std::mem::take(buf));
    }
}

fn split_chain(tokens: &[String]) -> Vec<Vec<String>> {
    let mut segments = Vec::new();
    let mut current = Vec::new();
    for token in tokens {
        if matches!(token.as_str(), "&&" | "||" | ";" | "|") {
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
        } else {
            current.push(token.clone());
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

fn best_binary(segments: &[Vec<String>]) -> Option<String> {
    let mut builtin = None;
    let mut other = None;
    for segment in segments {
        let Some(argv0) = command_word(segment) else {
            continue;
        };
        if argv0 == "cargo" {
            let name = cargo_binary(cargo_subcommand(segment).as_deref());
            if name == "cargo" {
                builtin.get_or_insert(name);
            } else {
                return Some(name);
            }
        } else if !is_prep(&argv0) {
            other.get_or_insert(argv0);
        }
    }
    builtin
        .or(other)
        .or_else(|| segments.iter().find_map(|segment| command_word(segment)))
}

fn is_cargo_operand(token: &str) -> bool {
    !token.is_empty() && !is_redirect(token) && !is_env_assign(token)
}

fn command_word(segment: &[String]) -> Option<String> {
    segment
        .iter()
        .find(|token| is_cargo_operand(token))
        .cloned()
}

/// The token after `cargo` that names the subcommand, skipping toolchain and
/// cargo flags.
fn subcommand_token(segment: &[String]) -> Option<&str> {
    let mut tokens = segment.iter().filter(|token| is_cargo_operand(token));
    tokens.position(|token| token == "cargo")?;
    tokens
        .find(|token| !token.starts_with(['+', '-']))
        .map(String::as_str)
}

fn cargo_subcommand(segment: &[String]) -> Option<String> {
    subcommand_token(segment).map(str::to_string)
}

/// External Cargo subcommands and the binary each one names.
const CARGO_BINARIES: &[(&str, &str)] = &[
    ("nextest", "cargo-nextest"),
    ("llvm-cov", "cargo-llvm-cov"),
    ("mutants", "cargo-mutants"),
    ("deny", "cargo-deny"),
    ("fuzz", "cargo-fuzz"),
    ("kani", "cargo-kani"),
];

/// Built-ins (`fmt`, `clippy`, `test`, `build`, `check`, `bench`) and unknown
/// subcommands are `cargo`. External subcommands are `cargo-<sub>`.
fn cargo_binary(sub: Option<&str>) -> String {
    let sub = sub.unwrap_or("");
    CARGO_BINARIES
        .iter()
        .find(|(name, _)| *name == sub)
        .map_or("cargo", |(_, binary)| *binary)
        .to_string()
}

fn is_prep(argv0: &str) -> bool {
    matches!(argv0, "mkdir" | "sh" | "test")
}

fn is_redirect(token: &str) -> bool {
    if token.starts_with('>') || token.starts_with('<') {
        return true;
    }
    match token.find('>') {
        Some(at) if at > 0 => token[..at].chars().all(|c| c.is_ascii_digit()),
        _ => false,
    }
}

fn is_env_assign(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod outcome_words {
    use super::Outcome;

    #[test]
    fn each_outcome_is_named_in_its_own_words() {
        for (outcome, words) in [
            (Outcome::Passed, "passed"),
            (Outcome::Failed, "Failed"),
            (Outcome::ToolMissing, "not on PATH"),
            (Outcome::ToolMismatch, "not the pinned version"),
            (Outcome::Vacuous, "Vacuous"),
        ] {
            assert_eq!(outcome.to_string(), words);
        }
    }

    #[test]
    fn a_missing_or_mismatched_tool_fails_the_gate_and_is_a_lacking_tool() {
        for outcome in [Outcome::ToolMissing, Outcome::ToolMismatch] {
            assert!(outcome.lacks_tool(), "{outcome}");
            assert!(outcome.fails_the_gate(), "{outcome}");
            assert_eq!(outcome.law_verdict(), Some(false), "{outcome}");
        }
        for outcome in [Outcome::Passed, Outcome::Failed, Outcome::Vacuous] {
            assert!(!outcome.lacks_tool(), "{outcome}");
        }
    }
}

#[cfg(test)]
mod expiry {
    use super::{Exemption, ExemptionError, Outcome};

    #[test]
    fn a_bad_layer_is_refused_and_each_refusal_says_why() {
        assert_eq!(
            Exemption::new("crap mutation", "2030-01-01"),
            Err(ExemptionError::Layer)
        );
        assert_eq!(Exemption::new("", "2030-01-01"), Err(ExemptionError::Layer));
        assert_eq!(
            ExemptionError::Layer.to_string(),
            "an exemption names one layer id"
        );
        assert_eq!(
            ExemptionError::Expiry.to_string(),
            "an exemption needs an expiry date (YYYY-MM-DD)"
        );
        assert_eq!(Outcome::Vacuous.to_string(), "Vacuous");
    }

    #[test]
    fn a_real_date_is_accepted_and_a_fake_one_is_not() {
        assert!(Exemption::new("mutation", "2024-02-29").is_ok());
        assert!(Exemption::new("mutation", "2023-02-29").is_err());
        assert!(Exemption::new("mutation", "2024-13-01").is_err());
        assert!(Exemption::new("mutation", "not-a-date").is_err());
    }
}

#[cfg(test)]
mod base {
    use super::{
        base_finding, ci_active, git_line, mutation_diff_script, shell_quote, stop_note, Base,
        BaseSource, MutationPlan, Outcome,
    };
    use std::path::Path;

    #[test]
    fn ci_is_a_value_that_is_neither_empty_false_nor_zero() {
        for on in ["true", "1", "yes", "TRUE", " true "] {
            assert!(ci_active(Some(on)), "{on}");
        }
        for off in ["", " ", "false", "False", "FALSE", "0", " 0 "] {
            assert!(!ci_active(Some(off)), "{off:?}");
        }
        assert!(!ci_active(None));
    }

    #[test]
    fn each_source_has_a_label_and_a_report_name() {
        assert_eq!(BaseSource::Flag.label(), "--base");
        assert_eq!(BaseSource::Key.label(), "gates.base_ref");
        assert_eq!(BaseSource::OriginHead.label(), "origin/HEAD");
        assert_eq!(BaseSource::Flag.report_name(), "flag");
        assert_eq!(BaseSource::Key.report_name(), "key");
        assert_eq!(BaseSource::OriginHead.report_name(), "origin/HEAD");
    }

    #[test]
    fn a_name_is_quoted_for_the_shell() {
        assert_eq!(shell_quote("origin/main"), "'origin/main'");
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        assert_eq!(shell_quote("$(x)"), "'$(x)'");
    }

    #[test]
    fn the_script_diffs_from_the_merge_base_or_writes_an_empty_file() {
        let report = Path::new("/r");
        let file = Path::new("/r/rust-tops.diff");
        let with = mutation_diff_script(report, file, Some("origin/dev"));
        assert_eq!(
            with,
            "mkdir -p '/r' && git rev-parse --verify --quiet HEAD >/dev/null \
             && base=\"$(git merge-base 'origin/dev' HEAD)\" \
             && git diff \"$base\" HEAD --unified=0 > '/r/rust-tops.diff'"
        );
        let without = mutation_diff_script(report, file, None);
        assert_eq!(
            without,
            "mkdir -p '/r' && git rev-parse --verify --quiet HEAD >/dev/null \
             && : > '/r/rust-tops.diff'"
        );
    }

    #[test]
    fn the_plan_keeps_its_base_and_an_unused_base_names_no_source() {
        let found = Base::Found {
            source: BaseSource::Key,
            name: "origin/dev".to_string(),
        };
        let plan = MutationPlan::new(Path::new("/r"), found.clone());
        assert_eq!(plan.base, found);
        assert!(plan.diff.argv.join(" ").contains("merge-base 'origin/dev'"));
        let none = MutationPlan::new(Path::new("/r"), Base::unused());
        assert_eq!(none.base, Base::unused());
        assert!(!none.diff.argv.join(" ").contains("merge-base"));
    }

    #[test]
    fn a_line_is_what_a_successful_git_prints_and_nothing_else() {
        let dir = crate::scratch::Scratch::temp("cargo-tops-git-line").expect("scratch");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("mkdir");
        let git = |args: &[&str]| {
            git_line(&dir, args);
        };
        git(&["init", "-q"]);
        assert_eq!(
            git_line(&dir, &["rev-parse", "--git-dir"]).as_deref(),
            Some(".git")
        );
        // Success with no output is no line.
        assert_eq!(git_line(&dir, &["status", "--porcelain"]), None);
        // Failure with output is no line either: `diff --exit-code` prints
        // the change and exits 1.
        std::fs::write(dir.join("f"), "one\n").expect("write");
        let add = std::process::Command::new("git")
            .args(["add", "-N", "f"])
            .current_dir(&dir)
            .status()
            .expect("spawn git");
        assert!(add.success());
        assert_eq!(git_line(&dir, &["diff", "--exit-code"]), None);
        assert_eq!(
            git_line(&dir, &["status", "--porcelain"]).as_deref(),
            Some("A f")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    fn tried() -> Vec<String> {
        vec!["a".to_string(), "b".to_string()]
    }

    fn missing_in_ci() -> Base {
        Base::Missing {
            tried: tried(),
            ci: true,
        }
    }

    fn missing_outside_ci() -> Base {
        Base::Missing {
            tried: tried(),
            ci: false,
        }
    }

    fn found() -> Base {
        Base::Found {
            source: BaseSource::Flag,
            name: "origin/dev".to_string(),
        }
    }

    #[test]
    fn no_base_fails_under_ci_naming_the_remedy_and_is_vacuous_otherwise() {
        let (outcome, note) = stop_note(&missing_in_ci(), Outcome::Vacuous).expect("a stop");
        assert_eq!(outcome, Outcome::Failed);
        assert!(note.contains("(a; b)"), "{note}");
        assert!(
            note.contains("`fetch-depth: 0`") && note.contains("`--base <ref>`"),
            "{note}"
        );
        let (outcome, note) = stop_note(&missing_outside_ci(), Outcome::Vacuous).expect("a stop");
        assert_eq!(outcome, Outcome::Vacuous);
        assert!(
            note.contains("(a; b)") && !note.contains("fetch-depth"),
            "{note}"
        );
    }

    #[test]
    fn each_other_stop_has_its_outcome_and_words() {
        let unresolved = Base::Unresolved {
            source: BaseSource::Key,
            name: "nope".to_string(),
        };
        // A base that was never tried fails whatever the diff says.
        for diff in [Outcome::Passed, Outcome::Failed, Outcome::Vacuous] {
            let (outcome, note) = stop_note(&unresolved, diff).expect("a stop");
            assert_eq!(outcome, Outcome::Failed);
            assert!(note.starts_with("gates.base_ref names `nope`"), "{note}");
        }
        let (outcome, note) = stop_note(&found(), Outcome::Vacuous).expect("a stop");
        assert_eq!(outcome, Outcome::Vacuous);
        assert!(
            note.starts_with("the diff from `git merge-base origin/dev HEAD` is empty"),
            "{note}"
        );
        let (outcome, note) = stop_note(&found(), Outcome::Failed).expect("a stop");
        assert_eq!(outcome, Outcome::Failed);
        assert!(
            note.contains("`origin/dev`") && note.contains("fetch-depth: 0"),
            "{note}"
        );
        let (outcome, note) = stop_note(&missing_in_ci(), Outcome::Failed).expect("a stop");
        assert_eq!(outcome, Outcome::Failed);
        assert!(
            note.contains("never waived") && !note.contains("fetch-depth"),
            "{note}"
        );
    }

    #[test]
    fn a_passed_diff_does_not_stop_the_layer() {
        for base in [found(), missing_in_ci(), missing_outside_ci()] {
            assert_eq!(stop_note(&base, Outcome::Passed), None);
        }
    }

    #[test]
    fn a_base_finding_names_the_fault_and_no_outcome() {
        assert_eq!(base_finding(&found()), None);
        let tried = vec![
            "--base: not given".to_string(),
            "origin/HEAD: not set".to_string(),
        ];
        let outside = Base::Missing {
            tried: tried.clone(),
            ci: false,
        };
        assert_eq!(
            base_finding(&outside).as_deref(),
            Some("no mutation base (--base: not given; origin/HEAD: not set)")
        );
        let inside = Base::Missing { tried, ci: true };
        let finding = base_finding(&inside).expect("a finding");
        assert!(finding.starts_with("no mutation base ("), "{finding}");
        assert!(finding.contains("fetch-depth: 0"), "{finding}");
        let unresolved = Base::Unresolved {
            source: BaseSource::Flag,
            name: "nope".to_string(),
        };
        let finding = base_finding(&unresolved).expect("a finding");
        assert!(
            finding.contains("`nope`") && finding.contains("not a commit"),
            "{finding}"
        );
        for base in [&outside, &inside, &unresolved] {
            let finding = base_finding(base).expect("a finding");
            assert!(!finding.contains("is empty") && !finding.contains("did not run"));
        }
    }
}

#[cfg(test)]
mod shell {
    use super::{
        cargo_binary, cargo_subcommand, command_word, is_cargo_operand, sh_c_argv,
        subcommand_token, tokenize, tokens_from_argv,
    };
    use crate::expiry::{parse_ymd, valid_expiry};

    fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_string()).collect()
    }

    #[test]
    fn dates_must_be_ten_dashed_digits_in_calendar_range() {
        assert_eq!(parse_ymd("2026-12-01"), Some((2026, 12, 1)));
        for bad in [
            "2026-12-01x",
            "2026x12-01",
            "2024/02/29",
            "2026-12-1",
            "2026-1-01",
            "2026-12-00",
            "2026-13-01",
            "2026-04-31",
        ] {
            assert!(!valid_expiry(bad), "{bad}");
        }
        assert!(valid_expiry("2024-02-29"));
        assert!(valid_expiry("2000-02-29"));
        assert!(!valid_expiry("2023-02-29"));
        assert!(!valid_expiry("2100-02-29"));
        assert!(valid_expiry("2024-01-31"));
    }

    #[test]
    fn sh_c_takes_only_the_sh_c_form_and_keeps_trailing_args() {
        assert_eq!(
            sh_c_argv(&args(&["sh", "-c", "cargo test", "tail"])),
            Some(args(&["cargo", "test", "tail"]))
        );
        assert_eq!(sh_c_argv(&args(&["bash", "-c", "cargo test"])), None);
        assert_eq!(sh_c_argv(&args(&["sh", "-q", "cargo test"])), None);
        assert_eq!(sh_c_argv(&args(&["sh", "-c"])), None);
    }

    #[test]
    fn argv_tokens_unwrap_sh_c_and_split_shell_syntax() {
        assert_eq!(
            tokens_from_argv(&args(&["sh", "-c", "cargo nextest run"])),
            args(&["cargo", "nextest", "run"])
        );
        assert_eq!(
            tokens_from_argv(&args(&["echo", "hello world", "&&", "true"])),
            args(&["echo", "hello", "world", "&&", "true"])
        );
        assert_eq!(
            tokens_from_argv(&args(&["sh", "-c", "sh -c 'cargo test'"])),
            args(&["cargo", "test"])
        );
        assert_eq!(
            tokens_from_argv(&args(&["sh", "script.sh", "arg"])),
            args(&["sh", "script.sh", "arg"])
        );
    }

    #[test]
    fn tokenize_reads_quotes_operators_and_plain_words() {
        let input = "cargo test && cargo clippy || echo 'a b' | cat; echo \"x y\"";
        assert_eq!(
            tokenize(input),
            args(&[
                "cargo", "test", "&&", "cargo", "clippy", "||", "echo", "a b", "|", "cat", ";",
                "echo", "x y",
            ])
        );
        assert_eq!(tokenize("echo a&b"), args(&["echo", "a&b"]));
        assert_eq!(tokenize("echo a|b"), args(&["echo", "a", "|", "b"]));
        assert_eq!(tokenize("a&&b"), args(&["a", "&&", "b"]));
        assert_eq!(tokenize("a||b"), args(&["a", "||", "b"]));
    }

    #[test]
    fn cargo_operands_skip_empty_redirects_and_env_assignments() {
        assert!(is_cargo_operand("cargo"));
        assert!(!is_cargo_operand(""));
        assert!(!is_cargo_operand(">log"));
        assert!(!is_cargo_operand("2>log"));
        assert!(!is_cargo_operand("CC=1"));
        assert_eq!(
            command_word(&args(&["CC=1", ">log", "cargo", "test"])).as_deref(),
            Some("cargo")
        );
        assert_eq!(command_word(&args(&["CC=1", ">log"])), None);
    }

    #[test]
    fn cargo_subcommand_skips_toolchain_and_cargo_flags() {
        let segment = args(&["CC=1", "cargo", "+nightly", "--locked", "nextest", "run"]);
        assert_eq!(subcommand_token(&segment), Some("nextest"));
        assert_eq!(
            cargo_subcommand(&args(&["cargo", "test"])),
            Some("test".to_string())
        );
        assert_eq!(cargo_subcommand(&args(&["cargo"])), None);
        assert_eq!(cargo_binary(Some("nextest")), "cargo-nextest");
        assert_eq!(cargo_binary(Some("kani")), "cargo-kani");
        assert_eq!(cargo_binary(Some("fmt")), "cargo");
        assert_eq!(cargo_binary(Some("unknown")), "cargo");
        assert_eq!(cargo_binary(None), "cargo");
    }
}
