//! `cargo tops doctor`: what a repo's toolchain, tool pins, base ref and
//! agent-file links say, read without writing anything.
//!
//! Each finding has a class and a fix line. The classes are `gate`'s exit
//! classes: `config` is 2, `environment` is 3, `repo` is 1; 2 wins over 3, and
//! 3 over 1.
//!
//! A tool is judged only when an enabled layer at or below `--max-tier` needs
//! it, chosen as `lock --verify --max-tier` chooses, over the instance in the
//! directory and every workspace member's. Every other pin is listed as
//! `info`. A pin that is not a version is a `repo` finding whatever the tier.
//! A directory with no instance at all is a `config` finding.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{json, Value};

use crate::config::TopsConfig;
use crate::lock::{self, Line, Probe, Row, Verdict};
use crate::steps::{self, Base};
use crate::{facts, init_meta, TOOL_LOCK};

/// The files whose relative links must resolve.
const AGENT_FILES: [&str; 4] = ["AGENTS.md", "CLAUDE.md", "RUST-TOPS.md", "docs/REVIEW.md"];

/// `cargo` has no row in the lock's tool table; `doctor` still reads it.
const CARGO: Row = Row {
    key: "cargo",
    argv: &["cargo", "--version"],
    prefix: "cargo ",
    present: &[],
};

/// How the report is printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Text,
    Json,
}

/// What a finding is about. A later class wins the exit code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Repo,
    Environment,
    Config,
}

impl Class {
    fn word(self) -> &'static str {
        match self {
            Self::Repo => "repo",
            Self::Environment => "environment",
            Self::Config => "config",
        }
    }

    fn exit(self) -> u8 {
        match self {
            Self::Repo => 1,
            Self::Environment => 3,
            Self::Config => 2,
        }
    }
}

struct Finding {
    check: &'static str,
    class: Class,
    detail: String,
    fix: String,
}

/// A line that is not a finding: its check and what was read.
type Note = (&'static str, String);

#[derive(Default)]
struct Report {
    passed: Vec<Note>,
    /// Read and listed, but not judged.
    info: Vec<Note>,
    findings: Vec<Finding>,
}

/// What `doctor` was asked about.
#[derive(Clone, Copy)]
pub(crate) struct Request<'a> {
    pub(crate) dir: &'a Path,
    /// The `--base` flag.
    pub(crate) base: Option<&'a str>,
    pub(crate) max_tier: u8,
}

/// Which pins are held to their tools.
enum Selection {
    /// The tools the enabled layers up to the tier need, over every instance
    /// that loaded.
    Needed(Vec<&'static str>),
    /// There are instances and none loads, so every pin is judged.
    Every,
    /// There is no instance, so no gate would run a tool.
    Nothing,
}

/// What the instances `doctor` read say.
struct Instances {
    /// `gates.base_ref` of the instance in the directory itself.
    base_ref: Option<String>,
    tools: Selection,
}

impl Report {
    fn pass(&mut self, check: &'static str, detail: impl Into<String>) {
        self.passed.push((check, detail.into()));
    }

    fn note(&mut self, check: &'static str, detail: impl Into<String>) {
        self.info.push((check, detail.into()));
    }

    fn find(
        &mut self,
        check: &'static str,
        class: Class,
        detail: impl Into<String>,
        fix: impl Into<String>,
    ) {
        self.findings.push(Finding {
            check,
            class,
            detail: detail.into(),
            fix: fix.into(),
        });
    }

    fn exit_code(&self) -> u8 {
        let worst = self.findings.iter().map(|finding| finding.class).max();
        worst.map_or(0, Class::exit)
    }

    fn text(&self) -> String {
        let passed = self.passed.iter().map(|note| line_of("ok", note));
        let info = self.info.iter().map(|note| line_of("info", note));
        let mut lines: Vec<String> = passed.chain(info).collect();
        for finding in &self.findings {
            let class = finding.class.word();
            lines.push(format!(
                "finding  {}: [{class}] {}\n         fix: {}",
                finding.check, finding.detail, finding.fix
            ));
        }
        lines.push(format!(
            "doctor: {} finding(s), exit {}",
            self.findings.len(),
            self.exit_code()
        ));
        lines.join("\n")
    }

    fn json(&self) -> Value {
        let findings: Vec<Value> = self
            .findings
            .iter()
            .map(|finding| {
                json!({
                    "check": finding.check,
                    "status": finding.class.word(),
                    "detail": finding.detail,
                    "fix": finding.fix,
                })
            })
            .collect();
        json!({
            "schema": 1,
            "exit_code": self.exit_code(),
            "findings": findings,
            "info": notes(&self.info),
            "ok": notes(&self.passed),
        })
    }
}

fn line_of(word: &str, (check, detail): &Note) -> String {
    format!("{word:<9}{check}: {detail}")
}

fn notes(all: &[Note]) -> Vec<Value> {
    all.iter()
        .map(|(check, detail)| json!({ "check": check, "detail": detail }))
        .collect()
}

/// `cargo tops doctor`.
pub(crate) fn command(request: Request<'_>, format: Format) -> ExitCode {
    let dir = request.dir;
    let report = if dir.is_dir() {
        examine(request, &mut lock::probe_in(dir))
    } else {
        not_a_directory(dir)
    };
    match format {
        Format::Text => println!("{}", report.text()),
        Format::Json => println!("{:#}", report.json()),
    }
    ExitCode::from(report.exit_code())
}

fn not_a_directory(dir: &Path) -> Report {
    let mut report = Report::default();
    report.find(
        "path",
        Class::Config,
        format!("{} is not a directory", dir.display()),
        "pass --path the directory of a crate or workspace",
    );
    report
}

fn examine(request: Request<'_>, probe: &mut Probe<'_>) -> Report {
    let Request {
        dir,
        base,
        max_tier,
    } = request;
    let mut report = Report::default();
    let read = instances(dir, max_tier, probe, &mut report);
    let pins = lock_file(dir, probe, &mut report);
    toolchain(dir, &pins, probe, &mut report);
    tool_pins(&pins, (&read.tools, max_tier), probe, &mut report);
    base_ref(dir, (base, read.base_ref.as_deref()), &mut report);
    shallow(probe, &mut report);
    for rel in AGENT_FILES {
        file_links(dir, rel, &mut report);
    }
    report
}

/// The instance of `dir` and of every workspace member, judged together.
fn instances(dir: &Path, tier: u8, probe: &mut Probe<'_>, report: &mut Report) -> Instances {
    let own = crate::config_path(dir).exists();
    let at = instance_dirs(dir, probe);
    if at.is_empty() {
        return no_instance(report);
    }
    let read: Vec<Option<TopsConfig>> = at.iter().map(|member| load(dir, member, report)).collect();
    Instances {
        base_ref: read
            .first()
            .filter(|_| own)
            .and_then(Option::as_ref)
            .and_then(|cfg| cfg.gates.base_ref.clone()),
        tools: selection(&read, tier),
    }
}

/// `dir` when it holds an instance, then each other member that does.
fn instance_dirs(dir: &Path, probe: &mut Probe<'_>) -> Vec<PathBuf> {
    let own = crate::config_path(dir).exists().then(|| dir.to_path_buf());
    let here = dir.canonicalize().ok();
    let others = members(dir, probe)
        .into_iter()
        .filter(|member| member.canonicalize().ok() != here);
    own.into_iter().chain(others).collect()
}

fn no_instance(report: &mut Report) -> Instances {
    report.find(
        "instance",
        Class::Config,
        "no rust-tops.yaml here or in a member of a workspace rooted here",
        "run `cargo tops adopt` at the workspace root, or `cargo tops init` in the crate",
    );
    Instances {
        base_ref: None,
        tools: Selection::Nothing,
    }
}

/// The union of what the instances that loaded need up to `tier`.
fn selection(read: &[Option<TopsConfig>], tier: u8) -> Selection {
    if read.iter().all(Option::is_none) {
        return Selection::Every;
    }
    let layers = read
        .iter()
        .flatten()
        .flat_map(|cfg| lock::layers_in_range(cfg, tier));
    Selection::Needed(lock::tools_for(layers))
}

/// The instance of `member`, named from `dir`.
fn load(dir: &Path, member: &Path, report: &mut Report) -> Option<TopsConfig> {
    let root = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let file = crate::config_path(member.strip_prefix(&root).unwrap_or(Path::new("")));
    let loaded = crate::load_config(member).and_then(|cfg| crate::check(&cfg).map(|()| cfg));
    match loaded {
        Ok(cfg) => {
            report.pass("instance", format!("{} loads", file.display()));
            Some(cfg)
        }
        Err(err) => {
            report.find(
                "instance",
                Class::Config,
                format!("{err:#}"),
                format!("correct {} until `cargo tops check` passes", file.display()),
            );
            None
        }
    }
}

/// The member directories holding an instance, when `dir` is the root of a
/// Cargo workspace.
fn members(dir: &Path, probe: &mut Probe<'_>) -> Vec<PathBuf> {
    let Some((root, manifests)) = workspace(probe) else {
        return Vec::new();
    };
    if dir.canonicalize().ok() != root.canonicalize().ok() {
        return Vec::new();
    }
    let mut found: Vec<PathBuf> = manifests
        .iter()
        .filter_map(|manifest| manifest.parent())
        .filter(|member| crate::config_path(member).exists())
        .map(Path::to_path_buf)
        .collect();
    found.sort();
    found
}

/// The workspace root and member manifests `cargo metadata` names. With
/// `--no-deps` it resolves nothing and writes no lock file.
fn workspace(probe: &mut Probe<'_>) -> Option<(PathBuf, Vec<PathBuf>)> {
    let out = probe(&["cargo", "metadata", "--format-version", "1", "--no-deps"]).ok()?;
    let doc: Value = serde_json::from_str(&out).ok()?;
    let root = PathBuf::from(doc.get("workspace_root")?.as_str()?);
    let manifests = doc
        .get("packages")?
        .as_array()?
        .iter()
        .filter_map(|package| package.get("manifest_path")?.as_str().map(PathBuf::from))
        .collect();
    Some((root, manifests))
}

/// The pins of the lock that can be checked. Each one that cannot is a finding
/// of its own, so one bad pin hides no other.
fn lock_file(dir: &Path, probe: &mut Probe<'_>, report: &mut Report) -> BTreeMap<String, String> {
    match fs::read_to_string(dir.join(TOOL_LOCK)) {
        Ok(text) => lock_text(&text, probe, report),
        Err(err) => {
            unreadable_lock(&err, report);
            BTreeMap::new()
        }
    }
}

/// [`lock_file`] on the text of the lock.
fn lock_text(text: &str, probe: &mut Probe<'_>, report: &mut Report) -> BTreeMap<String, String> {
    let (why, fix) = match lock::read_each(text) {
        Ok(Some(pins)) => {
            for (key, why) in &pins.bad {
                bad_pin(key, why, probe, report);
            }
            return pins.good;
        }
        Ok(None) => (
            "rust-tops.lock has no [tools] table".to_string(),
            "add a [tools] table with one version per tool",
        ),
        Err(err) => (
            format!("rust-tops.lock: {err:#}"),
            "make rust-tops.lock valid TOML with a [tools] table",
        ),
    };
    report.find("lock", Class::Config, why, fix);
    BTreeMap::new()
}

fn unreadable_lock(err: &std::io::Error, report: &mut Report) {
    if err.kind() == ErrorKind::NotFound {
        report.find(
            "lock",
            Class::Repo,
            "no rust-tops.lock",
            "write one with `cargo tops init`",
        );
    } else {
        report.find(
            "lock",
            Class::Config,
            format!("read rust-tops.lock: {err}"),
            "make rust-tops.lock a readable file",
        );
    }
}

/// A pin that is not a version, with the installed one in the fix when the
/// tool answers.
fn bad_pin(key: &str, why: &str, probe: &mut Probe<'_>, report: &mut Report) {
    let asked = BTreeMap::from([(key.to_string(), String::new())]);
    let fix = match lock::found_versions(&asked, probe).remove(key) {
        Some(found) => format!("write {key} = \"{found}\", the version installed here"),
        None => format!("write {key} as a version such as \"0.9.0\""),
    };
    report.find("tool-pin", Class::Repo, why, fix);
}

/// The `rust-toolchain` pin against `rustc` and `cargo` on `PATH` and against
/// the lock.
fn toolchain(
    dir: &Path,
    pins: &BTreeMap<String, String>,
    probe: &mut Probe<'_>,
    report: &mut Report,
) {
    let Some(channel) = channel(dir, report) else {
        return;
    };
    for row in lock::row("rustc").into_iter().chain([&CARGO]) {
        let line = lock::check_row(row, &channel, probe);
        weigh(report, "toolchain", "rust-toolchain", line);
    }
    for key in ["rustc", "cargo", "clippy", "rustfmt"] {
        if let Some(pin) = pins.get(key) {
            agree(key, pin, &channel, report);
        }
    }
}

/// The version the toolchain pin that applies to `dir` names.
fn channel(dir: &Path, report: &mut Report) -> Option<String> {
    let Some(file) = init_meta::toolchain_file(dir, None) else {
        report.find(
            "toolchain",
            Class::Repo,
            "no rust-toolchain.toml or rust-toolchain applies",
            "write rust-toolchain.toml with [toolchain] channel set to a version",
        );
        return None;
    };
    let shown = file.display();
    let named = fs::read_to_string(&file)
        .ok()
        .and_then(|raw| facts::toolchain_channel(&raw));
    match named {
        Some(channel) if lock::is_dotted_digits(&channel) => return Some(channel),
        Some(channel) => report.find(
            "toolchain",
            Class::Repo,
            format!("{shown}: channel {channel} is not a version"),
            "pin a version such as 1.99.1",
        ),
        None => report.find(
            "toolchain",
            Class::Config,
            format!("{shown} names no channel"),
            "add [toolchain] channel set to a version",
        ),
    }
    None
}

/// The lock and the toolchain pin name the same toolchain; either may be the
/// shorter form of the other.
fn agree(key: &str, pin: &str, channel: &str, report: &mut Report) {
    if lock::pin_matches(pin, channel) || lock::pin_matches(channel, pin) {
        return;
    }
    report.find(
        "toolchain",
        Class::Repo,
        format!("rust-tops.lock pins {key} {pin}, and rust-toolchain says {channel}"),
        "name one toolchain in both files",
    );
}

/// The selected pins against their tools, as `lock --verify --max-tier` reads
/// them; every other pin listed.
fn tool_pins(
    pins: &BTreeMap<String, String>,
    (tools, tier): (&Selection, u8),
    probe: &mut Probe<'_>,
    report: &mut Report,
) {
    let needed = match tools {
        Selection::Needed(needed) => Some(needed.as_slice()),
        Selection::Every => None,
        Selection::Nothing => return unjudged(pins, report),
    };
    // The lock's table has no `cargo` row, so `verify` would call it unknown.
    let known = lock::verify(pins, needed, probe)
        .into_iter()
        .filter(|line| line.key != CARGO.key);
    for line in known {
        weigh(report, "tool-pin", TOOL_LOCK, line);
    }
    cargo_pin(pins, (needed, tier), probe, report);
    if let Some(needed) = needed {
        not_needed(pins, needed, tier, report);
    }
}

/// `cargo` comes with the toolchain, so its pin is judged whenever `rustc` is.
fn cargo_pin(
    pins: &BTreeMap<String, String>,
    (needed, tier): (Option<&[&str]>, u8),
    probe: &mut Probe<'_>,
    report: &mut Report,
) {
    let Some(pin) = pins.get(CARGO.key) else {
        return;
    };
    if needed.is_none_or(|needed| needed.contains(&"rustc")) {
        let line = lock::check_row(&CARGO, pin, probe);
        weigh(report, "tool-pin", TOOL_LOCK, line);
    } else {
        report.note(
            "tool-pin",
            format!("cargo {pin}: not needed at tier {tier}"),
        );
    }
}

fn unjudged(pins: &BTreeMap<String, String>, report: &mut Report) {
    for (key, pin) in pins {
        report.note(
            "tool-pin",
            format!("{key} {pin}: no instance to judge it by"),
        );
    }
}

/// The tools the lock pins that no selected layer needs.
fn not_needed(pins: &BTreeMap<String, String>, needed: &[&str], tier: u8, report: &mut Report) {
    let others = pins
        .iter()
        .filter(|(key, _)| lock::row(key).is_some() && !needed.contains(&key.as_str()));
    for (key, pin) in others {
        report.note(
            "tool-pin",
            format!("{key} {pin}: not needed at tier {tier}"),
        );
    }
}

/// One asked tool: a pass, or an environment finding. `source` is the file
/// that names the version.
fn weigh(report: &mut Report, check: &'static str, source: &str, line: Line) {
    let Line {
        key, pin, verdict, ..
    } = line;
    match verdict {
        Verdict::Ok { found } => {
            report.pass(check, format!("{key} {found} matches {source} {pin}"));
        }
        Verdict::Mismatch { found } => report.find(
            check,
            Class::Environment,
            format!("{key}: {source} says {pin}, found {found}"),
            format!("{}, or change the pin", install(&key, &pin)),
        ),
        Verdict::Missing { asked, why } => report.find(
            check,
            Class::Environment,
            format!("{key}: {source} says {pin}, `{asked}` {why}"),
            install(&key, &pin),
        ),
        Verdict::Skipped { why } => report.note(check, format!("{key}: {why}")),
        Verdict::Unknown => {
            report.note(
                check,
                format!("{key}: not a tool rust-tops knows, not checked"),
            );
        }
    }
}

/// The command that installs `key` at `version`.
fn install(key: &str, version: &str) -> String {
    match key {
        "rustc" | "cargo" | "clippy" | "rustfmt" => {
            format!("run `rustup toolchain install {version} --component clippy,rustfmt`")
        }
        "nushell" => format!("run `cargo install --locked nu --version {version}`"),
        _ => format!("run `cargo install --locked {key} --version {version}`"),
    }
}

/// The ref the mutation diff would start from, found as `gate` finds it.
/// `named` is the `--base` flag and `gates.base_ref`.
fn base_ref(dir: &Path, named: (Option<&str>, Option<&str>), report: &mut Report) {
    match steps::resolve_base(dir, named.0, named.1) {
        Base::Found { source, name } => {
            report.pass("base-ref", format!("{name} (from {})", source.label()));
        }
        Base::Unresolved { source, name } => report.find(
            "base-ref",
            Class::Repo,
            format!("{} names {name}, which is not a commit", source.label()),
            "fetch it, or name a ref that exists",
        ),
        Base::Missing { tried, .. } => report.find(
            "base-ref",
            Class::Repo,
            format!("no base ref: {}", tried.join("; ")),
            "run `git remote set-head origin --auto`, set gates.base_ref, or pass --base",
        ),
    }
}

fn shallow(probe: &mut Probe<'_>, report: &mut Report) {
    let answer = probe(&["git", "rev-parse", "--is-shallow-repository"]);
    if answer.is_ok_and(|out| out.trim() == "true") {
        report.find(
            "base-ref",
            Class::Repo,
            "the clone is shallow, so a merge base may not be found",
            "run `git fetch --unshallow`; in CI check out with fetch-depth: 0",
        );
    }
}

/// Every relative link of the agent file `rel`, when it is there, resolves.
fn file_links(dir: &Path, rel: &str, report: &mut Report) {
    let path = dir.join(rel);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return,
        Err(err) => {
            report.find(
                "link",
                Class::Config,
                format!("read {rel}: {err}"),
                format!("make {rel} a readable text file"),
            );
            return;
        }
    };
    let local: Vec<(usize, String)> = targets(&text)
        .into_iter()
        .filter_map(|(line, target)| Some((line, local_path(&target)?)))
        .collect();
    let base = path.parent().unwrap_or(dir);
    let dangling: Vec<&(usize, String)> = local
        .iter()
        .filter(|(_, target)| !resolves(dir, base, target))
        .collect();
    if dangling.is_empty() {
        report.pass(
            "link",
            format!("{rel}: {} relative link(s) resolve", local.len()),
        );
    }
    for (line, target) in dangling {
        report.find(
            "link",
            Class::Repo,
            format!("{rel}:{line}: {target} is not there"),
            "link to a file in the repo, or to a pinned URL",
        );
    }
}

/// A target that starts with `/` is read from the project directory, any other
/// from the directory of the file that links it.
fn resolves(dir: &Path, base: &Path, target: &str) -> bool {
    match target.strip_prefix('/') {
        Some(rooted) => dir.join(rooted).exists(),
        None => base.join(target).exists(),
    }
}

/// Each inline link and reference definition of `text` with its line number,
/// outside fenced blocks and code spans.
fn targets(text: &str) -> Vec<(usize, String)> {
    let mut open: Option<String> = None;
    let mut found = Vec::new();
    for (number, line) in (1..).zip(text.lines()) {
        let fence = fence_run(line);
        if let Some(run) = &open {
            if fence.is_some_and(|closing| closing.starts_with(run.as_str())) {
                open = None;
            }
            continue;
        }
        if fence.is_some() {
            open = fence;
            continue;
        }
        let bare = without_code(line);
        let all = inline_targets(&bare)
            .into_iter()
            .chain(definition_target(&bare));
        found.extend(all.map(|target| (number, target)));
    }
    found
}

/// The run of three or more backticks or tildes that starts `line`.
fn fence_run(line: &str) -> Option<String> {
    let line = line.trim_start();
    let first = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run: String = line.chars().take_while(|c| *c == first).collect();
    (run.len() >= 3).then_some(run)
}

/// `line` without its code spans: a run of backticks and the next run of the
/// same length, with what is between them.
fn without_code(line: &str) -> String {
    let parts: Vec<&[u8]> = line
        .as_bytes()
        .chunk_by(|a, b| (*a == b'`') == (*b == b'`'))
        .collect();
    let mut kept = Vec::new();
    let mut rest = parts.as_slice();
    while let Some((part, after)) = rest.split_first() {
        let close = after
            .iter()
            .position(|other| other == part)
            .filter(|_| part.starts_with(b"`"));
        match close {
            Some(at) => rest = after.get(at + 1..).unwrap_or_default(),
            None => {
                kept.extend_from_slice(part);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

fn inline_targets(line: &str) -> Vec<String> {
    line.split("](").skip(1).map(destination).collect()
}

/// `[label]: target`, but not a footnote.
fn definition_target(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix('[')?;
    if rest.starts_with('^') {
        return None;
    }
    let (_, after) = rest.split_once("]:")?;
    Some(destination(after))
}

/// The link destination at the start of `text`: `<…>`, or everything up to a
/// space or the `)` that closes the link.
fn destination(text: &str) -> String {
    let text = text.trim_start();
    if let Some(angled) = text.strip_prefix('<') {
        return angled.split('>').next().unwrap_or_default().to_string();
    }
    let mut depth = 0_i32;
    text.chars()
        .take_while(|c| {
            depth += i32::from(*c == '(') - i32::from(*c == ')');
            depth >= 0 && !c.is_whitespace()
        })
        .collect()
}

/// The path a target names on disk: `None` for a URL or an anchor alone.
fn local_path(target: &str) -> Option<String> {
    let path = target.split(['#', '?']).next().unwrap_or_default();
    if path.is_empty() || path.starts_with("//") || has_scheme(path) {
        return None;
    }
    Some(path.replace("%20", " "))
}

fn has_scheme(path: &str) -> bool {
    path.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    })
}

#[cfg(test)]
mod tests {
    use super::{
        destination, has_scheme, install, local_path, targets, without_code, Class, Report,
    };

    fn found(text: &str) -> Vec<(usize, String)> {
        targets(text)
    }

    fn at(line: usize, target: &str) -> (usize, String) {
        (line, target.to_string())
    }

    #[test]
    fn inline_links_images_and_definitions_are_read_with_their_lines() {
        let text = "[a](one.md) and ![b](two.png \"title\")\n\n  [c]: three.md\n[^n]: a footnote\n";
        assert_eq!(
            found(text),
            [at(1, "one.md"), at(1, "two.png"), at(3, "three.md")]
        );
        assert_eq!(found("no link here [x] (y) ]: z"), []);
    }

    #[test]
    fn fenced_blocks_hold_no_link_until_a_fence_as_long_closes_them() {
        let text = "````md\n[a](a.md)\n```\n[b](b.md)\n~~~~\n````\n[c](c.md)\n~~~\n[d](d.md)\n~~~~~\n[e](e.md)\n";
        assert_eq!(found(text), [at(7, "c.md"), at(11, "e.md")]);
        // Two marks are no fence: both lines are read.
        let short = "``[a](a.md)\n~~[b](b.md)";
        assert_eq!(found(short), [at(1, "a.md"), at(2, "b.md")]);
    }

    #[test]
    fn a_code_span_needs_a_closing_run_of_its_length() {
        assert_eq!(without_code("a `[x](y)` b"), "a  b");
        assert_eq!(without_code("a ``one ` two`` b"), "a  b");
        assert_eq!(without_code("a ` b `` c"), "a ` b `` c");
        assert_eq!(without_code("`é` ✓ `z` end"), " ✓  end");
        assert_eq!(without_code("plain plain"), "plain plain");
    }

    #[test]
    fn a_destination_ends_at_its_closing_paren_a_space_or_the_angle() {
        assert_eq!(destination("a.md) tail"), "a.md");
        assert_eq!(destination("a_(b).md)) tail"), "a_(b).md");
        assert_eq!(destination("  a.md \"t\")"), "a.md");
        assert_eq!(destination("<a b.md>) tail"), "a b.md");
        assert_eq!(destination(") tail"), "");
    }

    #[test]
    fn urls_and_anchors_are_not_paths() {
        for url in [
            "https://x.test/a.md",
            "mailto:a@x.test",
            "git+ssh://x",
            "//x.test/a",
            "#part",
            "?q",
            "",
        ] {
            assert_eq!(local_path(url), None, "{url}");
        }
        assert_eq!(local_path("a.md#part").as_deref(), Some("a.md"));
        assert_eq!(local_path("a%20b.md?raw=1").as_deref(), Some("a b.md"));
        assert!(!has_scheme("docs/a:b.md"));
        assert!(!has_scheme("1:2"));
        assert!(!has_scheme("a.md"));
    }

    #[test]
    fn config_wins_over_environment_and_environment_over_repo() {
        let mut report = Report::default();
        assert_eq!(report.exit_code(), 0);
        for (class, code) in [
            (Class::Repo, 1),
            (Class::Environment, 3),
            (Class::Repo, 3),
            (Class::Config, 2),
            (Class::Environment, 2),
        ] {
            report.find("link", class, "d", "f");
            assert_eq!(report.exit_code(), code, "{class:?}");
        }
    }

    #[test]
    fn the_install_command_names_what_the_key_installs() {
        for key in ["rustc", "cargo", "clippy", "rustfmt"] {
            assert_eq!(
                install(key, "1.2.3"),
                "run `rustup toolchain install 1.2.3 --component clippy,rustfmt`"
            );
        }
        assert_eq!(
            install("nushell", "0.108.0"),
            "run `cargo install --locked nu --version 0.108.0`"
        );
        assert_eq!(
            install("cargo-fuzz", "0.13.2"),
            "run `cargo install --locked cargo-fuzz --version 0.13.2`"
        );
    }
}
