//! `cargo tops doctor`: what a repo's toolchain, tool pins, base ref and
//! agent-file links say, read without writing anything.
//!
//! Each finding has a class and a fix line. The classes are `gate`'s exit
//! classes: `config` is 2, `environment` is 3, `repo` is 1; 2 wins over 3, and
//! 3 over 1.
//!
//! A tool is judged only when an enabled layer at or below `--max-tier` needs
//! it, chosen as `lock --verify --max-tier` chooses, over the instance in the
//! directory and every workspace member's. Each instance is held to the
//! nearest `rust-tops.lock`, from its directory up to the workspace root. When
//! `cargo metadata` fails, that root is the nearest one a manifest in the
//! repository declares, and the failure is a finding.
//! Every other pin is listed as `info`. A pin that is not a version is a
//! `repo` finding whatever the tier. A directory with no instance at all is a
//! `config` finding.
//!
//! Nothing is written, outside the directory either: a toolchain the host
//! lacks is reported, not installed.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use serde_json::{json, Value};

use crate::config::TopsConfig;
use crate::lock::nearest::{declared_root, repository, shown, up_to};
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

/// Which pins of a lock are held to their tools.
enum Selection {
    /// The tools the enabled layers up to the tier need, over every instance
    /// that reads the lock and loaded.
    Needed(Vec<&'static str>),
    /// There are instances and none loads, so every pin is judged.
    Every,
    /// There is no instance, so no gate would run a tool.
    Nothing,
}

/// The workspace of the directory, as far as `cargo metadata` tells.
struct Workspace {
    /// The workspace root that holds the directory, or the directory itself.
    top: PathBuf,
    /// The other member directories with an instance, when the directory is
    /// the root.
    members: Vec<PathBuf>,
    /// The directory is a workspace root and its members could not be listed.
    unread: bool,
}

/// Each instance directory with its config, when that loads: the directory's
/// own first.
type Read = Vec<(PathBuf, Option<TopsConfig>)>;

/// A lock and the instances that read it.
struct Shared<'a> {
    path: PathBuf,
    users: Vec<Option<&'a TopsConfig>>,
}

/// A lock's pins and how they are judged.
struct Pinned {
    /// The lock, named from the directory.
    name: String,
    /// Where its tools are asked.
    at: PathBuf,
    good: BTreeMap<String, String>,
    /// The keys whose pin is not a version.
    bad: Vec<String>,
    tools: Selection,
    /// Whether a selected instance enables Miri or fuzz at this tier.
    nightly_needed: bool,
    /// `[notes] nightly` read from the lock, or why it could not be read.
    nightly: Result<Option<String>, String>,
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
    let report = match request.dir.canonicalize() {
        Ok(dir) if dir.is_dir() => examine(Request {
            dir: &dir,
            ..request
        }),
        _ => not_a_directory(request.dir),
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

/// Every check, on a directory named by its canonical path.
fn examine(request: Request<'_>) -> Report {
    let Request {
        dir,
        base,
        max_tier,
    } = request;
    let mut report = Report::default();
    let mut probe = lock::probe_in(dir);
    let workspace = workspace(dir, &mut probe, &mut report);
    let read = instances(dir, &workspace, &mut report);
    let pinned = locks(dir, &workspace.top, &read, &mut report)
        .iter()
        .map(|shared| pinned(dir, shared, (read.is_empty(), max_tier), &mut report))
        .collect::<Vec<_>>();
    toolchain(dir, &mut probe, &mut report);
    for lock in &pinned {
        agreement(lock, &mut report);
    }
    for lock in &pinned {
        tool_pins(lock, max_tier, &mut report);
    }
    for lock in &pinned {
        if lock.nightly_needed {
            nightly_status(lock, &mut report);
        }
    }
    base_ref(dir, (base, own_base_ref(dir, &read)), &mut report);
    shallow(&mut probe, &mut report);
    for rel in AGENT_FILES {
        file_links(dir, rel, &mut report);
    }
    skills(dir, &mut report);
    report
}

/// The workspace root and member manifests `cargo metadata` names, or why it
/// named none. With `--no-deps` it resolves nothing and writes no lock file.
fn metadata(probe: &mut Probe<'_>) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let out = probe(&["cargo", "metadata", "--format-version", "1", "--no-deps"])?;
    read_metadata(&out).ok_or_else(|| "printed no workspace".to_string())
}

fn read_metadata(out: &str) -> Option<(PathBuf, Vec<PathBuf>)> {
    let doc: Value = serde_json::from_str(out).ok()?;
    let root = PathBuf::from(doc.get("workspace_root")?.as_str()?);
    let manifests = doc
        .get("packages")?
        .as_array()?
        .iter()
        .filter_map(|package| package.get("manifest_path")?.as_str().map(PathBuf::from))
        .collect();
    Some((root.canonicalize().unwrap_or(root), manifests))
}

fn workspace(dir: &Path, probe: &mut Probe<'_>, report: &mut Report) -> Workspace {
    match metadata(probe) {
        Ok((root, manifests)) => Workspace {
            members: if root == dir {
                members(dir, &manifests)
            } else {
                Vec::new()
            },
            top: if dir.starts_with(&root) {
                root
            } else {
                dir.to_path_buf()
            },
            unread: false,
        },
        Err(why) => unlisted(dir, &why, report),
    }
}

/// The workspace when `cargo metadata` named none: the root the manifests
/// declare, which is then a finding, or else the directory itself.
fn unlisted(dir: &Path, why: &str, report: &mut Report) -> Workspace {
    let root = declared_root(dir);
    if root.is_some() {
        report.find(
            "workspace",
            Class::Environment,
            format!("members were not read: `cargo metadata` {why}"),
            "make `cargo metadata --no-deps` pass here, then run doctor again",
        );
    }
    Workspace {
        unread: root.as_deref() == Some(dir),
        top: root.unwrap_or_else(|| dir.to_path_buf()),
        members: Vec::new(),
    }
}

/// The member directories other than `dir` that hold an instance.
fn members(dir: &Path, manifests: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = manifests
        .iter()
        .filter_map(|manifest| manifest.parent())
        .map(|member| member.canonicalize().unwrap_or(member.to_path_buf()))
        .filter(|member| member != dir && crate::config_path(member).exists())
        .collect();
    found.sort();
    found
}

/// The instance of `dir` and of every workspace member.
fn instances(dir: &Path, workspace: &Workspace, report: &mut Report) -> Read {
    let own = crate::config_path(dir).exists().then(|| dir.to_path_buf());
    let read: Read = own
        .into_iter()
        .chain(workspace.members.iter().cloned())
        .map(|at| {
            let cfg = load(dir, &at, report);
            (at, cfg)
        })
        .collect();
    if read.is_empty() && !workspace.unread {
        no_instance(report);
    }
    read
}

fn no_instance(report: &mut Report) {
    report.find(
        "instance",
        Class::Config,
        "no rust-tops.yaml here or in a member of a workspace rooted here",
        "run `cargo tops adopt` at the workspace root, or `cargo tops init` in the crate",
    );
}

/// `gates.base_ref` of the instance in the directory itself.
fn own_base_ref<'a>(dir: &Path, read: &'a Read) -> Option<&'a str> {
    let (_, cfg) = read.first().filter(|(at, _)| at == dir)?;
    cfg.as_ref()?.gates.base_ref.as_deref()
}

/// The instance of `member`, named from `dir`.
fn load(dir: &Path, member: &Path, report: &mut Report) -> Option<TopsConfig> {
    let file = crate::config_path(member.strip_prefix(dir).unwrap_or(member));
    let loaded = crate::load_config(member).and_then(|cfg| crate::check(&cfg).map(|()| cfg));
    match loaded {
        Ok(cfg) => {
            report.pass("instance", format!("{} loads", file.display()));
            Some(cfg)
        }
        Err(err) => {
            // The same words in every clone of the repo.
            let here = format!("{}/", dir.display());
            report.find(
                "instance",
                Class::Config,
                format!("{err:#}").replace(&here, ""),
                format!("correct {} until `cargo tops check` passes", file.display()),
            );
            None
        }
    }
}

/// The lock `from` reads: its own, or else the first `rust-tops.lock` above it
/// that is not above `top`.
fn nearest_lock(from: &Path, top: &Path) -> Option<PathBuf> {
    up_to(from, top)
        .map(|at| at.join(TOOL_LOCK))
        .find(|lock| fs::symlink_metadata(lock).is_ok())
}

/// The locks to read: the directory's own, then each other one an instance
/// reads. An instance no lock covers is a finding.
fn locks<'a>(dir: &Path, top: &Path, read: &'a Read, report: &mut Report) -> Vec<Shared<'a>> {
    let mut found: Vec<Shared<'a>> = nearest_lock(dir, top)
        .map(|path| Shared {
            path,
            users: Vec::new(),
        })
        .into_iter()
        .collect();
    for (at, cfg) in read {
        match nearest_lock(at, top) {
            Some(path) => use_lock(&mut found, path, cfg.as_ref()),
            None => no_lock(dir, at, report),
        }
    }
    if read.is_empty() && found.is_empty() {
        no_lock(dir, dir, report);
    }
    found
}

fn use_lock<'a>(found: &mut Vec<Shared<'a>>, path: PathBuf, cfg: Option<&'a TopsConfig>) {
    match found.iter_mut().find(|shared| shared.path == path) {
        Some(shared) => shared.users.push(cfg),
        None => found.push(Shared {
            path,
            users: vec![cfg],
        }),
    }
}

/// No lock covers the instance of `at`.
fn no_lock(dir: &Path, at: &Path, report: &mut Report) {
    let detail = if at == dir {
        format!("no {TOOL_LOCK}")
    } else {
        let instance = crate::config_path(at);
        format!("no {TOOL_LOCK} applies to {}", shown(&instance, dir))
    };
    report.find(
        "lock",
        Class::Repo,
        detail,
        "write one with `cargo tops init`",
    );
}

/// The union of what the instances that loaded need up to `tier`.
fn selection(users: &[Option<&TopsConfig>], tier: u8) -> Selection {
    if !users.is_empty() && users.iter().all(Option::is_none) {
        return Selection::Every;
    }
    let layers = users
        .iter()
        .flatten()
        .flat_map(|cfg| lock::layers_in_range(cfg, tier));
    Selection::Needed(lock::tools_for(layers))
}

/// `shared`, read. Its tools are asked where it is, or in the directory when
/// it is above that.
fn pinned(
    dir: &Path,
    shared: &Shared<'_>,
    (no_instance, tier): (bool, u8),
    report: &mut Report,
) -> Pinned {
    let name = shown(&shared.path, dir);
    let at = shared
        .path
        .parent()
        .filter(|at| !dir.starts_with(at))
        .unwrap_or(dir)
        .to_path_buf();
    let pins = lock_file(&shared.path, &name, report);
    let prefix = prefix_of(&name);
    let mut probe = lock::probe_in(&at);
    for (key, why) in &pins.bad {
        bad_pin(key, format!("{prefix}{why}"), &mut probe, report);
    }
    drop(probe);
    let nightly_needed =
        !no_instance
            && tier >= 3
            && shared.users.iter().flatten().any(|cfg| {
                lock::layers_in_range(cfg, tier).any(|id| matches!(id, "miri" | "fuzz"))
            });
    let nightly = fs::read_to_string(&shared.path)
        .map_err(|_| format!("read {}", shared.path.display()))
        .and_then(|text| lock::nightly_pin(&text).map_err(|err| format!("{err:#}")));
    Pinned {
        bad: pins.bad.into_iter().map(|(key, _)| key).collect(),
        good: pins.good,
        tools: if no_instance {
            Selection::Nothing
        } else {
            selection(&shared.users, tier)
        },
        name,
        at,
        nightly_needed,
        nightly,
    }
}

/// What starts a line about a lock that is not the directory's `rust-tops.lock`.
fn prefix_of(name: &str) -> String {
    if name == TOOL_LOCK {
        String::new()
    } else {
        format!("{name}: ")
    }
}

/// The pins of the lock at `path`, each one that cannot be checked set apart,
/// so one bad pin hides no other.
fn lock_file(path: &Path, name: &str, report: &mut Report) -> lock::EachPin {
    let (why, fix) = match fs::read_to_string(path).map(|text| lock::read_each(&text)) {
        Ok(Ok(Some(pins))) => return pins,
        Ok(Ok(None)) => (
            format!("{name} has no [tools] table"),
            "add a [tools] table with one version per tool".to_string(),
        ),
        Ok(Err(err)) => (
            format!("{name}: {err:#}"),
            format!("make {name} valid TOML with a [tools] table"),
        ),
        Err(err) => (
            format!("read {name}: {err}"),
            format!("make {name} a readable file"),
        ),
    };
    report.find("lock", Class::Config, why, fix);
    lock::EachPin {
        good: BTreeMap::new(),
        bad: Vec::new(),
    }
}

/// A pin that is not a version, with the installed one in the fix when the
/// tool answers.
fn bad_pin(key: &str, why: String, probe: &mut Probe<'_>, report: &mut Report) {
    let asked = BTreeMap::from([(key.to_string(), String::new())]);
    let fix = match lock::found_versions(&asked, probe).remove(key) {
        Some(found) => format!("write {key} = \"{found}\", the version installed here"),
        None => format!("write {key} as a version such as \"0.9.0\""),
    };
    report.find("tool-pin", Class::Repo, why, fix);
}

/// The `rust-toolchain` pin against `rustc` and `cargo` on `PATH`.
fn toolchain(dir: &Path, probe: &mut Probe<'_>, report: &mut Report) {
    let Some(channel) = channel(dir, report) else {
        return;
    };
    for row in lock::row("rustc").into_iter().chain([&CARGO]) {
        let line = lock::check_row(row, &channel, probe);
        weigh(report, "toolchain", "rust-toolchain", line);
    }
}

/// The toolchain file `rustup` reads for `dir`. Beside `rust-toolchain.toml`,
/// a `rust-toolchain` file is the one it takes.
fn toolchain_pin(dir: &Path) -> Option<PathBuf> {
    let found = init_meta::toolchain_file(dir, None)?;
    let legacy = found.with_file_name("rust-toolchain");
    Some(if fs::symlink_metadata(&legacy).is_ok() {
        legacy
    } else {
        found
    })
}

/// The channel the toolchain file at `file` names.
fn named(file: &Path) -> Option<String> {
    fs::read_to_string(file)
        .ok()
        .and_then(|raw| facts::toolchain_channel(&raw))
}

/// The version the toolchain pin that applies to `dir` names.
fn channel(dir: &Path, report: &mut Report) -> Option<String> {
    let Some(file) = toolchain_pin(dir) else {
        report.find(
            "toolchain",
            Class::Repo,
            "no rust-toolchain.toml or rust-toolchain applies",
            "write rust-toolchain.toml with [toolchain] channel set to a version",
        );
        return None;
    };
    two_files(dir, &file, report);
    let shown = shown(&file, dir);
    match named(&file) {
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

/// A `rust-toolchain.toml` that `rustup` passes over for the file beside it,
/// and that names another toolchain.
fn two_files(dir: &Path, read: &Path, report: &mut Report) {
    let other = read.with_file_name("rust-toolchain.toml");
    let passed_over = read.ends_with("rust-toolchain") && other.exists();
    if passed_over && named(&other) != named(read) {
        let (read, other) = (shown(read, dir), shown(&other, dir));
        report.find(
            "toolchain",
            Class::Repo,
            format!("{read} and {other} disagree, and rustup reads {read}"),
            format!("keep one of {read} and {other}"),
        );
    }
}

/// The lock and the toolchain pin name the same toolchain; either may be the
/// shorter form of the other.
fn agreement(lock: &Pinned, report: &mut Report) {
    let pin = toolchain_pin(&lock.at).and_then(|file| named(&file));
    let Some(channel) = pin.filter(|channel| lock::is_dotted_digits(channel)) else {
        return;
    };
    for key in ["rustc", "cargo", "clippy", "rustfmt"] {
        if let Some(pin) = lock.good.get(key) {
            agree((&lock.name, key, pin), &channel, report);
        }
    }
}

fn agree((name, key, pin): (&str, &str, &str), channel: &str, report: &mut Report) {
    if lock::pin_matches(pin, channel) || lock::pin_matches(channel, pin) {
        return;
    }
    report.find(
        "toolchain",
        Class::Repo,
        format!("{name} pins {key} {pin}, and rust-toolchain says {channel}"),
        "name one toolchain in both files",
    );
}

/// A verified line `doctor` weighs itself: not `cargo` and not a bad pin.
fn pin_is_reported(line: &Line, lock: &Pinned) -> bool {
    line.key != CARGO.key && !lock.bad.contains(&line.key)
}

/// The selected pins against their tools, as `lock --verify --max-tier` reads
/// them; every other pin listed.
fn tool_pins(lock: &Pinned, tier: u8, report: &mut Report) {
    let needed = match &lock.tools {
        Selection::Needed(needed) => Some(needed.as_slice()),
        Selection::Every => None,
        Selection::Nothing => return unjudged(lock, report),
    };
    let mut probe = lock::probe_in(&lock.at);
    // The lock's table has no `cargo` row, so `verify` would call it unknown;
    // a pin that is not a version is already a finding, not a missing one.
    let known = lock::verify(&lock.good, needed, &mut probe)
        .into_iter()
        .filter(|line| pin_is_reported(line, lock));
    for line in known {
        weigh(report, "tool-pin", &lock.name, line);
    }
    cargo_pin(lock, (needed, tier), &mut probe, report);
    if let Some(needed) = needed {
        not_needed(lock, needed, tier, report);
    }
}

/// `[notes] nightly` when Miri or fuzz is selected: a dated nightly is a pass;
/// missing, undated or unreadable is a config finding naming the fix.
fn nightly_status(lock: &Pinned, report: &mut Report) {
    let name = format!("{}[notes] nightly", prefix_of(&lock.name));
    match &lock.nightly {
        Ok(Some(value)) if lock::valid_nightly(value) => {
            report.pass("nightly", format!("{value} ({name})"));
        }
        Ok(value) => report.find(
            "nightly",
            Class::Config,
            lock::nightly_problem(&name, value.as_deref()),
            "set nightly = \"nightly-YYYY-MM-DD\" under [notes] in rust-tops.lock",
        ),
        Err(why) => report.find(
            "nightly",
            Class::Config,
            format!("{name}: {why}"),
            "set nightly = \"nightly-YYYY-MM-DD\" under [notes] in rust-tops.lock",
        ),
    }
}

/// `cargo` comes with the toolchain, so its pin is judged whenever `rustc` is.
fn cargo_pin(
    lock: &Pinned,
    (needed, tier): (Option<&[&str]>, u8),
    probe: &mut Probe<'_>,
    report: &mut Report,
) {
    let Some(pin) = lock.good.get(CARGO.key) else {
        return;
    };
    if needed.is_none_or(|needed| needed.contains(&"rustc")) {
        let line = lock::check_row(&CARGO, pin, probe);
        weigh(report, "tool-pin", &lock.name, line);
    } else {
        let prefix = prefix_of(&lock.name);
        report.note(
            "tool-pin",
            format!("{prefix}cargo {pin}: not needed at tier {tier}"),
        );
    }
}

fn unjudged(lock: &Pinned, report: &mut Report) {
    let prefix = prefix_of(&lock.name);
    for (key, pin) in &lock.good {
        report.note(
            "tool-pin",
            format!("{prefix}{key} {pin}: no instance to judge it by"),
        );
    }
}

/// The tools the lock pins that no selected layer needs.
fn not_needed(lock: &Pinned, needed: &[&str], tier: u8, report: &mut Report) {
    let prefix = prefix_of(&lock.name);
    let others = lock
        .good
        .iter()
        .filter(|(key, _)| lock::row(key).is_some() && !needed.contains(&key.as_str()));
    for (key, pin) in others {
        report.note(
            "tool-pin",
            format!("{prefix}{key} {pin}: not needed at tier {tier}"),
        );
    }
}

/// One asked tool: a pass, or an environment finding. `source` is the file
/// that names the version.
fn weigh(report: &mut Report, check: &'static str, source: &str, line: Line) {
    let Line {
        key, pin, verdict, ..
    } = line;
    // Lines that do not name the lock otherwise; only a pin is skipped or
    // unknown.
    let prefix = prefix_of(source);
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
        Verdict::Skipped { why } => report.note(check, format!("{prefix}{key}: {why}")),
        Verdict::Unknown => {
            report.note(
                check,
                format!("{prefix}{key}: not a tool rust-tops knows, not checked"),
            );
        }
    }
}

/// The command that installs `key` at `version`.
fn install(key: &str, version: &str) -> String {
    match key {
        "rustc" | "cargo" | "clippy" | "rustfmt" => {
            format!(
                "run `rustup toolchain install {version} --component \
                 clippy,rustfmt,llvm-tools-preview`"
            )
        }
        "nushell" => format!("run `cargo install --locked nu --version {version}`"),
        _ => format!("run `cargo install --locked {key} --version {version}`"),
    }
}

/// The repository `dir` is in: the nearest directory up from it with `.git`.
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
        Base::Missing { .. } if repository(dir).is_none() => report.find(
            "base-ref",
            Class::Repo,
            "not in a git repository, so there is no base ref",
            "run doctor in a clone of the repo",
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

/// The text of the agent file `rel`, when it is there and can be read.
fn agent_text(dir: &Path, rel: &str, report: &mut Report) -> Option<String> {
    match fs::read_to_string(dir.join(rel)) {
        Ok(text) => return Some(text),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => report.find(
            "link",
            Class::Config,
            format!("read {rel}: {err}"),
            format!("make {rel} a readable text file"),
        ),
    }
    None
}

/// Every relative link of the agent file `rel`, when it is there, resolves.
fn file_links(dir: &Path, rel: &str, report: &mut Report) {
    let Some(text) = agent_text(dir, rel, report) else {
        return;
    };
    let path = dir.join(rel);
    let local: Vec<(usize, String)> = targets(&text)
        .into_iter()
        .filter_map(|(line, target)| Some((line, local_path(&target)?)))
        .collect();
    let from = path.parent().unwrap_or(dir);
    let repo = repository(dir).unwrap_or(dir);
    let broken: Vec<(usize, &str, &str)> = local
        .iter()
        .filter_map(|(line, target)| {
            let why = broken(repo, dir, from, target)?;
            Some((*line, target.as_str(), why))
        })
        .collect();
    if broken.is_empty() {
        report.pass(
            "link",
            format!("{rel}: {} relative link(s) resolve", local.len()),
        );
    }
    for (line, target, why) in broken {
        report.find(
            "link",
            Class::Repo,
            format!("{rel}:{line}: {target} {why}"),
            "link to a file in the repo, or to a pinned URL",
        );
    }
}

const SKILLS_FIX: &str = "run `cargo tops adopt` (with `--force` on an already adopted workspace) or `cargo tops init --skills --force` to remount the managed skills";

/// Check the 11 managed `.agents/skills/rust-tops-*` files when any managed
/// skill path exists. Legacy and `--no-skills` repositories have none and get
/// an info line, never a finding.
fn skills(dir: &Path, report: &mut Report) {
    let plan = crate::skills::mount_plan();
    if !skill_present(dir, &plan) {
        report.note("skills", "no rust-tops-* skills mounted");
        return;
    }
    let faults = skill_faults(dir, &plan);
    if faults.is_empty() {
        report.pass(
            "skills",
            format!("{} .agents/skills/rust-tops-* file(s) match", plan.len()),
        );
        return;
    }
    for fault in faults {
        report.find("skills", Class::Repo, fault, SKILLS_FIX);
    }
}

fn skill_present(dir: &Path, plan: &[(String, String)]) -> bool {
    plan.iter().any(|(rel, _)| {
        let path = dir.join(rel);
        if fs::symlink_metadata(&path).is_ok() {
            return true;
        }
        Path::new(rel)
            .parent()
            .is_some_and(|parent| fs::symlink_metadata(dir.join(parent)).is_ok())
    })
}

fn skill_faults(dir: &Path, plan: &[(String, String)]) -> Vec<String> {
    let mut faults = Vec::new();
    for (rel, expected) in plan {
        if let Some(fault) = skill_fault(dir, rel, expected) {
            if !faults.contains(&fault) {
                faults.push(fault);
            }
        }
    }
    faults
}

fn skill_fault(dir: &Path, rel: &str, expected: &str) -> Option<String> {
    if let Some(fault) = skill_parent_fault(dir, rel) {
        return Some(fault);
    }
    let path = dir.join(rel);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(err) => return Some(skill_missing(rel, &err)),
    };
    skill_file_fault(&path, rel, expected, &meta)
}

fn skill_missing(rel: &str, err: &std::io::Error) -> String {
    if err.kind() == ErrorKind::NotFound {
        format!("{rel} is missing")
    } else {
        format!("{rel} cannot be inspected: {err}")
    }
}

fn skill_file_fault(path: &Path, rel: &str, expected: &str, meta: &fs::Metadata) -> Option<String> {
    if let Some(fault) = skill_type_fault(rel, meta) {
        return Some(fault);
    }
    read_fault(path, rel, expected)
}

fn skill_type_fault(rel: &str, meta: &fs::Metadata) -> Option<String> {
    if meta.file_type().is_symlink() {
        return Some(format!("{rel} is a symlink"));
    }
    if !meta.is_file() {
        return Some(format!("{rel} is not a regular file"));
    }
    if meta.permissions().readonly() {
        return Some(format!("{rel} is read-only"));
    }
    None
}

fn read_fault(path: &Path, rel: &str, expected: &str) -> Option<String> {
    match fs::read(path) {
        Ok(bytes) if bytes == expected.as_bytes() => None,
        Ok(_) => Some(format!("{rel} differs from the embedded skill")),
        Err(err) => Some(format!("{rel} cannot be read: {err}")),
    }
}

fn skill_parent_fault(dir: &Path, rel: &str) -> Option<String> {
    let mut at = dir.to_path_buf();
    let parent = Path::new(rel).parent().unwrap_or_else(|| Path::new(""));
    for part in parent.components() {
        at.push(part);
        let meta = fs::symlink_metadata(&at).ok()?;
        if let Some(fault) = parent_fault(dir, &at, &meta) {
            return Some(fault);
        }
    }
    None
}

fn parent_fault(dir: &Path, at: &Path, meta: &fs::Metadata) -> Option<String> {
    let named = || at.strip_prefix(dir).unwrap_or(at).display();
    if meta.file_type().is_symlink() {
        return Some(format!("{} is a symlink", named()));
    }
    if !meta.is_dir() {
        return Some(format!("{} is not a directory", named()));
    }
    None
}

/// Why `target` would not resolve in another clone, on any file system. A
/// target that starts with `/` is read from the project directory, any other
/// from the directory of the file that links it.
fn broken(repo: &Path, dir: &Path, from: &Path, target: &str) -> Option<&'static str> {
    let full = match target.strip_prefix('/') {
        Some(rooted) => dir.join(rooted),
        None => from.join(target),
    };
    let plain = without_parents(&full);
    let Ok(inside) = plain.strip_prefix(repo) else {
        return Some("leaves the repository");
    };
    misnamed(repo, inside).or_else(|| (!full.exists()).then_some("is not there"))
}

/// `path` with each `..` taking away the name before it.
fn without_parents(path: &Path) -> PathBuf {
    let mut kept = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            kept.pop();
        } else {
            kept.push(part);
        }
    }
    kept
}

/// The first name of `inside` that its directory under `repo` does not hold
/// as written, whether or not the file system tells letter cases apart.
fn misnamed(repo: &Path, inside: &Path) -> Option<&'static str> {
    let mut at = repo.to_path_buf();
    for name in inside.iter() {
        let held = names(&at);
        if !held.iter().any(|held| held.as_os_str() == name) {
            let other_case = held.iter().any(|held| held.eq_ignore_ascii_case(name));
            return Some(if other_case {
                "differs in letter case from the name on disk"
            } else {
                "is not there"
            });
        }
        at.push(name);
    }
    None
}

fn names(dir: &Path) -> Vec<OsString> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.file_name()))
        .collect()
}

/// Where a reader of an agent file is among its blocks.
struct Blocks {
    /// The run that opened the fenced block the reader is in.
    fence: Option<String>,
    indented: bool,
    list: bool,
    after_blank: bool,
}

impl Blocks {
    fn start() -> Self {
        Self {
            fence: None,
            indented: false,
            list: false,
            after_blank: true,
        }
    }

    /// Whether `line` is text a link can be in: not a fence, and not code.
    fn prose(&mut self, line: &str) -> bool {
        if self.fence.is_some() {
            self.close(line);
            return false;
        }
        if self.indented_code(line) {
            return false;
        }
        self.fence = opening_fence(line);
        self.fence.is_none()
    }

    /// A fence as long as the one that opened, with nothing after it.
    fn close(&mut self, line: &str) {
        let closes = fence_run(line).is_some_and(|(run, rest)| {
            let open = self.fence.as_deref();
            rest.trim().is_empty() && open.is_some_and(|open| run.starts_with(open))
        });
        if closes {
            self.fence = None;
            self.after_blank = false;
        }
    }

    /// Whether `line` is in an indented code block: four columns in, after a
    /// blank line, and not under a list item.
    fn indented_code(&mut self, line: &str) -> bool {
        let deep = line.starts_with("    ") || line.starts_with('\t');
        self.indented = deep && !self.list && (self.indented || self.after_blank);
        self.after_blank = line.trim().is_empty();
        if !self.indented {
            self.track_list(line);
        }
        self.indented
    }

    /// A list lasts from its item to the next line that starts a column in.
    fn track_list(&mut self, line: &str) {
        if list_item(line) {
            self.list = true;
        } else if !line.starts_with(char::is_whitespace) && !line.is_empty() {
            self.list = false;
        }
    }
}

/// Whether `line` starts a bullet or a numbered item.
fn list_item(line: &str) -> bool {
    let line = line.trim_start();
    let numbered = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let marker = if numbered.len() < line.len() {
        numbered.strip_prefix(['.', ')'])
    } else {
        line.strip_prefix(['-', '*', '+'])
    };
    marker.is_some_and(|rest| rest.starts_with(' '))
}

/// Each inline link and reference definition of `text` with its line number,
/// outside code blocks and code spans.
fn targets(text: &str) -> Vec<(usize, String)> {
    let mut blocks = Blocks::start();
    let mut found = Vec::new();
    for (number, line) in (1..).zip(text.trim_start_matches('\u{feff}').lines()) {
        if !blocks.prose(line) {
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

/// The run of three or more backticks or tildes that starts `line`, and what
/// follows it.
fn fence_run(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let first = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let rest = line.trim_start_matches(first);
    let run = line.strip_suffix(rest).unwrap_or(line);
    (run.len() >= 3).then_some((run, rest))
}

/// The run that opens a fenced block. A line with a later backtick after a
/// run of backticks is a code span, not a fence.
fn opening_fence(line: &str) -> Option<String> {
    let (run, rest) = fence_run(line)?;
    let span = run.starts_with('`') && rest.contains('`');
    (!span).then(|| run.to_string())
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
    line.match_indices("](")
        .filter(|(at, _)| !escaped(line, *at))
        .filter_map(|(at, mark)| line.get(at + mark.len()..))
        .map(destination)
        .collect()
}

/// Whether an odd number of backslashes stands before byte `at`.
fn escaped(line: &str, at: usize) -> bool {
    let before = line.get(..at).unwrap_or_default();
    before.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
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
    Some(percent_decoded(path))
}

/// `path` with each `%` and its two hex digits read as the byte they name.
fn percent_decoded(path: &str) -> String {
    let mut parts = path.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let named = part
            .get(..2)
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        let (byte, rest) = match named {
            Some(byte) => (byte, part.get(2..).unwrap_or_default()),
            None => (b'%', part),
        };
        bytes.push(byte);
        bytes.extend_from_slice(rest.as_bytes());
    }
    String::from_utf8_lossy(&bytes).into_owned()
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
    use std::path::{Path, PathBuf};

    use super::{
        destination, has_scheme, install, list_item, local_path, pin_is_reported, shown, targets,
        without_code, without_parents, Class, Pinned, Report, Selection,
    };
    use crate::lock::{Line, Verdict};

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
    fn a_fence_closes_only_bare_and_a_byte_order_mark_hides_no_fence() {
        let info = "```md\n[a](a.md)\n```rust\n[b](b.md)\n```  \n[c](c.md)\n";
        assert_eq!(found(info), [at(6, "c.md")]);
        let marked = "\u{feff}```\n[a](a.md)\n```\n[b](b.md)\n";
        assert_eq!(found(marked), [at(4, "b.md")]);
        // A run with another backtick after it is a code span.
        assert_eq!(found("``` `x` ```\n[c](c.md)\n"), [at(2, "c.md")]);
        assert_eq!(found("~~~ a`b\n[a](a.md)\n"), []);
    }

    #[test]
    fn indented_code_holds_no_link_but_a_list_continuation_does() {
        let text = "    [top](a.md)\n\n    [more](b.md)\n\t[tab](c.md)\nplain\n    [lazy](d.md)\n\n- item\n\n    [under](e.md)\n\n  - nested\n\nout\n\n    [code](f.md)\n";
        assert_eq!(found(text), [at(6, "d.md"), at(10, "e.md")]);
    }

    #[test]
    fn a_bullet_shown_as_code_starts_no_list() {
        let text = "\n    - item\n\n    [code](a.md)\n";
        assert_eq!(found(text), []);
    }

    #[test]
    fn a_bullet_or_a_number_with_a_space_starts_a_list_item() {
        for item in ["- a", "  * a", "+ a", "1. a", "12) a"] {
            assert!(list_item(item), "{item}");
        }
        for other in ["-a", "a - b", "1.a", "1 a", ". a", "**bold**", ""] {
            assert!(!list_item(other), "{other}");
        }
    }

    #[test]
    fn an_escaped_bracket_is_not_a_link() {
        assert_eq!(found("\\[a\\](a.md) [b\\\\](b.md)"), [at(1, "b.md")]);
    }

    #[test]
    fn a_path_is_named_from_the_directory_and_parents_take_a_name_away() {
        let from = Path::new("/r/crates/a");
        assert_eq!(shown(Path::new("/r/crates/a/x"), from), "x");
        assert_eq!(shown(Path::new("/r/x"), from), "../../x");
        assert_eq!(shown(Path::new("rel/x"), from), "rel/x");
        assert_eq!(
            without_parents(Path::new("/r/docs/../a/./b")),
            PathBuf::from("/r/a/b")
        );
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
        assert_eq!(local_path("a%2Db%c3%a9.md").as_deref(), Some("a-bé.md"));
        for kept in ["100%.md", "a%zz", "a%+1", "a%2"] {
            assert_eq!(local_path(kept).as_deref(), Some(kept));
        }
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
    fn pin_is_reported_skips_cargo_and_bad_pins() {
        let lock = Pinned {
            name: "rust-tops.lock".into(),
            at: PathBuf::from("."),
            good: std::collections::BTreeMap::new(),
            bad: vec!["bad".into()],
            tools: Selection::Nothing,
            nightly_needed: false,
            nightly: Ok(None),
        };
        let line = |key: &str| Line {
            key: key.into(),
            pin: "1.0.0".into(),
            asked: String::new(),
            verdict: Verdict::Ok {
                found: "1.0.0".into(),
            },
        };
        assert!(!pin_is_reported(&line("cargo"), &lock));
        assert!(!pin_is_reported(&line("bad"), &lock));
        assert!(pin_is_reported(&line("rustc"), &lock));
    }

    #[test]
    fn the_install_command_names_what_the_key_installs() {
        for key in ["rustc", "cargo", "clippy", "rustfmt"] {
            assert_eq!(
                install(key, "1.2.3"),
                "run `rustup toolchain install 1.2.3 --component \
                 clippy,rustfmt,llvm-tools-preview`"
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
