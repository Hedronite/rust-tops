//! `cargo tops gate` with the `laws` layer, against a `cargo tops init` repo.
//! `init` writes `laws` off (D3); the fixtures that judge laws turn it on.
//!
//! The laws are judged inside `cargo tops gate`, so no judge is stubbed. Cargo
//! and its plugins are stubs that pass and leave the artifacts a real run
//! records. Fresh-init fixtures are git repos with one commit and no remote;
//! the mutation tests add a local `origin` where a case needs one.

#[path = "support/lints.rs"]
mod lints;
mod support;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
pub(crate) use support::scratch;

use sha2::Digest as _;

/// Every class `cargo tops init --class` offers: one per file in `profiles/`.
const INIT_CLASSES: [&str; 8] = [
    "library-core",
    "parser-codec",
    "no-std-embedded",
    "unsafe-kernel",
    "binary-cli",
    "library-util",
    "ffi-bridge",
    "workspace-root",
];

/// Passes, and writes the file after `--output-path` / `--output` the way
/// `cargo llvm-cov` and `cargo crap` do. Logs its argv to `$CARGO_STUB_LOG`.
/// The file is one JSON document that reads as a coverage summary (one
/// fully covered `src/lib.rs`) and as a CRAP report with no function, so
/// the coverage floors and the CRAP ratchet pass. A `llvm-cov nextest` run
/// also writes the JUnit report nextest writes, holding one passed `property`
/// and one passed `acceptance` test, so a layer that takes the coverage run
/// has the evidence it needs (PROTOCOL.md §6, §9).
const CARGO_STUB: &str = r#"#!/bin/sh
if [ -n "${CARGO_STUB_LOG:-}" ]; then
  printf '%s\n' "$*" >> "$CARGO_STUB_LOG"
fi
# `init` writes rust-tops.lock, which pins cargo-crap 0.9.0.
case "$1 $2" in
  "nextest --version") echo "cargo-nextest 0.9.145 (stub)"; exit 0 ;;
  "llvm-cov --version") echo "cargo-llvm-cov 0.9.1"; exit 0 ;;
  "mutants --version") echo "cargo-mutants 27.1.0"; exit 0 ;;
  "crap --version") echo "cargo-crap 0.9.0"; exit 0 ;;
  "deny --version") echo "cargo-deny 0.18.9"; exit 0 ;;
  "fuzz --version") echo "cargo-fuzz 0.12.0"; exit 0 ;;
  "kani --version") echo "Kani Rust Verifier 0.68.0 (cargo plugin)"; exit 0 ;;
  "clippy --version") echo "clippy 0.1.99 (stub)"; exit 0 ;;
  "fmt --version") echo "rustfmt 1.10.0-stable (stub)"; exit 0 ;;
esac
# 27.1.0 finds nothing to mutate in a diff of comments, tests, docs or CI:
# it says so on stderr, exits 0 and writes no `mutants.out`.
if [ "$1" = "mutants" ]; then
  echo ' INFO No mutants to filter' >&2
fi
prev=
for arg in "$@"; do
  case $prev in
    --output-path | --output)
      mkdir -p "$(dirname "$arg")"
      printf '%s\n' '{"data":[{"files":[{"filename":"src/lib.rs","summary":{"lines":{"count":1,"covered":1},"regions":{"count":1,"covered":1}}}]}],"entries":[]}' > "$arg"
      if [ "$1 $2" = "llvm-cov nextest" ]; then
        j="$PWD/target/nextest/ci"
        mkdir -p "$j"
        printf '%s\n' '<testsuites><testsuite name="s"><testcase name="property_stub" classname="s"/><testcase name="acceptance_stub" classname="s"/></testsuite></testsuites>' > "$j/junit.xml"
      fi
      ;;
  esac
  prev=$arg
done
exit 0
"#;

const PLUGINS: [&str; 6] = [
    "cargo-deny",
    "cargo-nextest",
    "cargo-llvm-cov",
    "cargo-crap",
    "cargo-mutants",
    "cargo-kani",
];

/// Enabled layers `init` leaves above the default `--max-tier 1`.
const ABOVE_TIER_1: &str = "above --max-tier 1, not judged: fuzz, miri, sanitizer, formal-kani, bench-criterion, bench-callgrind, density-audit";

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
    home: PathBuf,
    _scratch: support::scratch::Scratch,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.root));
    }
}

fn stub(bin: &Path, name: &str, body: &str) {
    let path = bin.join(name);
    fs::write(&path, body).expect("write stub");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod stub");
    }
}

/// A fresh `cargo tops init --class <class>` repo, with Cargo and plugin
/// stubs on the fixture's `bin`.
fn init_fixture(name: &str, class: &str) -> Fixture {
    init_with(name, class, &[])
}

/// `init --laws`: the laws layer is on.
fn init_fixture_laws(name: &str, class: &str) -> Fixture {
    init_with(name, class, &["--laws"])
}

fn init_with(name: &str, class: &str, extra: &[&str]) -> Fixture {
    let scratch =
        support::scratch::Scratch::temp(&format!("cargo-tops-laws-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let fixture = Fixture {
        repo: root.join("repo"),
        bin: root.join("bin"),
        home: root.join("home"),
        root,
        _scratch: scratch,
    };
    for dir in [&fixture.bin, &fixture.home] {
        fs::create_dir_all(dir).expect("mkdir fixture dir");
    }
    let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["init", "--class", class, "--name", "fixture", "--path"])
        .arg(&fixture.repo)
        .args(extra)
        .output()
        .expect("spawn cargo-tops init");
    assert!(
        init.status.success(),
        "init: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    // `cargo metadata` is asked about a project with a manifest.
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.toml");
    stub(&fixture.bin, "cargo", CARGO_STUB);
    support::stub_rustc(&fixture.bin);
    for plugin in PLUGINS {
        stub(&fixture.bin, plugin, "#!/bin/sh\nexit 0\n");
    }
    fixture
}

/// A library-core repo with every layer but `static-lint` and `laws` off.
fn fixture(name: &str) -> Fixture {
    fixture_with(name, &["static-lint", "laws"])
}

/// A library-core repo with only the `keep` layers on, whatever `init`
/// wrote for them.
fn fixture_with(name: &str, keep: &[&str]) -> Fixture {
    let fixture = init_fixture_laws(name, "library-core");
    edit_yaml(&fixture, |doc| {
        for layer in doc["layers"].as_array_mut().expect("layers") {
            let id = layer["id"].as_str().expect("layer id").to_string();
            // Protocol 1.3.0: check refuses an instance with a class-required layer off.
            let required = id == "security-advisory" || id == "property";
            layer["enabled"] = serde_json::Value::Bool(required || keep.contains(&id.as_str()));
        }
    });
    if keep.contains(&"crap") || keep.contains(&"coverage") {
        seed_empty_baseline(&fixture);
    }
    fixture
}

fn seed_empty_baseline(fixture: &Fixture) {
    fs::write(
        fixture.repo.join("rust-tops-baseline.json"),
        "{\n  \"version\": 2,\n  \"crate\": \"fixture\",\n  \"functions\": {}\n}\n",
    )
    .expect("write empty v2 baseline");
}

/// Rewrites the fixture's `rust-tops.yaml` through `edit`, as data. It is
/// written back as JSON, which is YAML.
fn edit_yaml(fixture: &Fixture, edit: impl FnOnce(&mut serde_json::Value)) {
    let path = fixture.repo.join("rust-tops.yaml");
    let raw = fs::read_to_string(&path).expect("read rust-tops.yaml");
    let mut doc: serde_json::Value = serde_saphyr::from_str(&raw).expect("rust-tops.yaml parses");
    edit(&mut doc);
    let json = serde_json::to_string_pretty(&doc).expect("json");
    fs::write(&path, format!("{json}\n")).expect("write rust-tops.yaml");
}

fn yaml_doc(fixture: &Fixture) -> serde_json::Value {
    let raw = fs::read_to_string(fixture.repo.join("rust-tops.yaml")).expect("yaml");
    serde_saphyr::from_str(&raw).expect("yaml parses")
}

/// The line the gate prints for the layers the yaml turns off, in yaml order.
fn disabled_line(fixture: &Fixture) -> String {
    let doc = yaml_doc(fixture);
    let layers = doc
        .get("layers")
        .and_then(serde_json::Value::as_array)
        .expect("layers");
    let off: Vec<String> = layers
        .iter()
        .filter(|layer| layer.get("enabled") == Some(&serde_json::Value::Bool(false)))
        .map(|layer| {
            layer
                .get("id")
                .and_then(serde_json::Value::as_str)
                .expect("layer id")
                .to_string()
        })
        .collect();
    format!("\nnot run (enabled: false): {}\n", off.join(", "))
}

fn layer<'a>(doc: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    doc.get("layers")
        .and_then(serde_json::Value::as_array)
        .and_then(|layers| {
            layers
                .iter()
                .find(|layer| layer.get("id").and_then(serde_json::Value::as_str) == Some(id))
        })
        .expect("named layer")
}

fn git(fixture: &Fixture, dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("HOME", &fixture.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Whether the adopter's one commit is pushed to a local `origin`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Pushed,
    None,
}

/// Turn the init repo into an adopter's: a crate with a `Cargo.lock`, `git
/// init`, and one commit of everything. With [`Origin::Pushed`] that commit
/// is `origin/main`. Either way the mutation diff is empty.
fn adopt(fixture: &Fixture, origin: Origin) {
    let repo = &fixture.repo;
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write Cargo.toml");
    fs::create_dir_all(repo.join("src")).expect("mkdir src");
    fs::write(repo.join("src/lib.rs"), "pub fn one() -> u8 {\n    1\n}\n").expect("write lib.rs");
    fs::write(
        repo.join("Cargo.lock"),
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.lock");
    fs::write(repo.join(".gitignore"), "/target\n").expect("write .gitignore");
    git(fixture, repo, &["init", "-q"]);
    git(fixture, repo, &["add", "-A"]);
    git(fixture, repo, &["commit", "-q", "-m", "adopt rust-tops"]);
    if origin == Origin::Pushed {
        let bare = fixture.root.join("origin.git");
        git(
            fixture,
            &fixture.root,
            &["init", "-q", "--bare", "origin.git"],
        );
        let url = bare.to_string_lossy().into_owned();
        git(fixture, repo, &["remote", "add", "origin", &url]);
        git(fixture, repo, &["push", "-q", "origin", "main"]);
        // A clone leaves `origin/HEAD` at the default branch.
        git(fixture, repo, &["remote", "set-head", "origin", "main"]);
    }
}

/// `origin/main` names a commit with no history in common with `HEAD`, so
/// `git merge-base origin/main HEAD` fails.
fn unrelated_origin(fixture: &Fixture) {
    let out = Command::new("git")
        .args([
            "commit-tree",
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
            "-m",
            "unrelated",
        ])
        .current_dir(&fixture.repo)
        .env("HOME", &fixture.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .output()
        .expect("spawn git commit-tree");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let orphan = String::from_utf8_lossy(&out.stdout).trim().to_string();
    git(
        fixture,
        &fixture.repo,
        &["update-ref", "refs/remotes/origin/main", &orphan],
    );
    git(
        fixture,
        &fixture.repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
}

/// Plant a non-empty diff where a failed run must not read it.
fn stale_diff(fixture: &Fixture) {
    let report = fixture.repo.join("target/rust-tops");
    fs::create_dir_all(&report).expect("mkdir report");
    fs::write(report.join("rust-tops.diff"), "+stale\n").expect("write stale diff");
}

/// A second commit, not pushed: the diff from `origin/main` is not empty.
fn change_lib(fixture: &Fixture) {
    fs::write(
        fixture.repo.join("src/lib.rs"),
        "pub fn one() -> u8 {\n    2 - 1\n}\n",
    )
    .expect("write lib.rs");
    git(
        fixture,
        &fixture.repo,
        &["commit", "-q", "-am", "change one"],
    );
}

fn cargo_log(fixture: &Fixture) -> String {
    fs::read_to_string(fixture.root.join("cargo.log")).unwrap_or_default()
}

/// Whether the cargo stub ran subcommand `sub`. A `--version` ask is the
/// gate checking a pin or naming a version, not the subcommand running.
fn cargo_ran(fixture: &Fixture, sub: &str) -> bool {
    cargo_log(fixture)
        .lines()
        .filter(|line| !line.ends_with("--version"))
        .any(|line| line.split_whitespace().next() == Some(sub))
}

/// The test runs the cargo stub logged, in order: `nextest run ...` and
/// `llvm-cov nextest ...`.
fn nextest_runs(fixture: &Fixture) -> Vec<String> {
    cargo_log(fixture)
        .lines()
        // `--version` asks are the report's tool versions, not test runs.
        .filter(|line| !line.ends_with("--version"))
        .filter(|line| {
            let mut words = line.split_whitespace();
            match words.next() {
                Some("nextest") => true,
                Some("llvm-cov") => words.next() == Some("nextest"),
                _ => false,
            }
        })
        .map(str::to_string)
        .collect()
}

/// The cargo stub, except that it exits `code` (after logging) when its
/// argv matches the shell `case` pattern `pattern`.
/// The gate's `report.json`, parsed.
fn report_json(fixture: &Fixture) -> serde_json::Value {
    let raw =
        fs::read_to_string(fixture.repo.join("target/rust-tops/report.json")).expect("report.json");
    serde_json::from_str(&raw).expect("report.json is json")
}

/// The report row of layer `id`.
fn layer_of(report: &serde_json::Value, id: &str) -> serde_json::Value {
    at(report, "/layers")
        .as_array()
        .and_then(|rows| rows.iter().find(|row| at(row, "/id") == id))
        .cloned()
        .unwrap_or_default()
}

fn stub_cargo_failing(fixture: &Fixture, pattern: &str, code: u8) {
    let body = CARGO_STUB.replacen(
        "#!/bin/sh\n",
        &format!(
            "#!/bin/sh\ncase \"$*\" in {pattern})\n  printf '%s\\n' \"$*\" >> \"$CARGO_STUB_LOG\"\n  exit {code}\n  ;;\nesac\n"
        ),
        1,
    );
    stub(&fixture.bin, "cargo", &body);
}

/// The layers that run the test suite.
const TEST_LAYERS: [&str; 4] = ["unit", "integration", "coverage", "property"];
/// What the cargo stub logs for each test command the gate runs.
const UNIT_RUN: &str = "nextest run --workspace --all-features --profile ci";
/// The coverage run, with its LCOV under the default artifact directory.
fn coverage_run(fixture: &Fixture) -> String {
    format!(
        "llvm-cov nextest --workspace --all-features --profile ci --lcov --output-path {}",
        fixture.repo.join("target/rust-tops/lcov.info").display()
    )
}
const PROPERTY_RUN: &str =
    "nextest run --workspace --all-features --profile ci --no-tests=fail -E test(/(^|::)property/)";

/// `laws evaluated: N/53` from gate output.
fn laws_evaluated(text: &str) -> (usize, usize) {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("laws evaluated: "))
        .expect("laws evaluated line");
    let ratio = line.split_whitespace().next().expect("N/M");
    let (n, m) = ratio.split_once('/').expect("N/M");
    (n.parse().expect("N"), m.parse().expect("M"))
}

/// `(layers that ran a command, enabled layers in range)` from the gate's
/// `count: N command(s) ran; K of M enabled layer(s) ...` line.
fn count(text: &str) -> (usize, usize) {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("count: "))
        .expect("count line");
    let (_, layers) = line
        .split_once("; ")
        .expect("count: N command(s) ran; K of M");
    let mut words = layers.split_whitespace();
    let ran = words.next().expect("K").parse().expect("K");
    assert_eq!(words.next(), Some("of"), "{line}");
    let of = words.next().expect("M").parse().expect("M");
    (ran, of)
}

fn unpin_toolchain(fixture: &Fixture) {
    fs::remove_file(fixture.repo.join("rust-toolchain.toml")).expect("remove rust-toolchain.toml");
}

/// The stub dir, then the inherited `PATH`.
fn stub_path(bin: &Path) -> OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&inherited));
    std::env::join_paths(dirs).expect("join PATH")
}

/// The stub dir, then the inherited `PATH` minus any directory holding a
/// real `cargo` or plugin, so a stub removed from `bin` is absent.
fn path_with_only_stubs(bin: &Path) -> OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let real = |dir: &PathBuf| {
        ["cargo", "kani"]
            .iter()
            .chain(PLUGINS.iter())
            .any(|name| dir.join(name).exists())
    };
    let dirs = std::iter::once(bin.to_path_buf())
        .chain(std::env::split_paths(&inherited).filter(|dir| !real(dir)));
    std::env::join_paths(dirs).expect("join PATH")
}

fn gate(fixture: &Fixture, path: OsString) -> (Output, String) {
    gate_at(fixture, path, None)
}

fn gate_at(fixture: &Fixture, path: OsString, cargo_target: Option<&Path>) -> (Output, String) {
    gate_with(fixture, path, cargo_target, &[])
}

/// `gate --path <repo>` plus `args`, such as `--max-tier 4`.
fn gate_with(
    fixture: &Fixture,
    path: OsString,
    cargo_target: Option<&Path>,
    args: &[&str],
) -> (Output, String) {
    let mut cmd = gate_command(fixture, path, cargo_target);
    cmd.args(args);
    run_gate(cmd)
}

/// The gate command every test runs.
fn gate_command(fixture: &Fixture, path: OsString, cargo_target: Option<&Path>) -> Command {
    lints::write_strict_table(&fixture.repo);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.args(["gate", "--path"])
        .arg(&fixture.repo)
        .env("PATH", path)
        .env("HOME", &fixture.home)
        .env("CARGO_STUB_LOG", fixture.root.join("cargo.log"))
        .env_remove("RUST_TOPS_ROOT")
        // A gate with no mutation base fails under CI; these runs are not CI.
        .env_remove("CI");
    match cargo_target {
        Some(dir) => {
            cmd.env("CARGO_TARGET_DIR", dir);
        }
        None => {
            cmd.env_remove("CARGO_TARGET_DIR");
        }
    }
    cmd
}

fn run_gate(mut cmd: Command) -> (Output, String) {
    let out = cmd.output().expect("spawn cargo-tops gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

/// How many times the gate ran `cargo metadata`.
fn metadata_runs(fixture: &Fixture) -> usize {
    cargo_log(fixture)
        .lines()
        .filter(|line| line.starts_with("metadata "))
        .count()
}

fn cases_json(fixture: &Fixture) -> serde_json::Value {
    let raw =
        fs::read_to_string(fixture.repo.join("target/rust-tops/cases.json")).expect("cases.json");
    serde_json::from_str(&raw).expect("cases.json is json")
}

fn law<'v>(cases: &'v serde_json::Value, name: &str) -> &'v serde_json::Value {
    cases
        .get("laws")
        .and_then(serde_json::Value::as_array)
        .and_then(|laws| {
            laws.iter()
                .find(|entry| entry.get("law").and_then(serde_json::Value::as_str) == Some(name))
        })
        .expect("named law case")
}

/// What every fresh-init gate run says, laws on or off: nothing NotRun,
/// `acceptance` listed as off and never run, nothing above tier 1 run, the
/// mutation layer `Vacuous` with no mutation base, and a count that is not
/// short.
fn expect_fresh_init_outcomes(class: &str, fixture: &Fixture, text: &str) {
    assert!(!text.contains("NotRun"), "{class}: {text}");
    assert!(!text.contains("[acceptance]"), "{class}: {text}");
    let off = disabled_line(fixture);
    assert!(off.contains(": acceptance, "), "{class}: {off}");
    assert!(text.contains(&off), "{class}: {text}");
    assert!(text.contains(ABOVE_TIER_1), "{class}: {text}");
    assert!(
        !cargo_ran(fixture, "kani"),
        "{class}: cargo kani ran at --max-tier 1"
    );
    assert!(
        text.contains("Vacuous: no mutation base (--base: not given; gates.base_ref: not set; origin/HEAD: not set); the mutation diff is empty"),
        "{class}: {text}"
    );
    assert!(!text.contains("Vacuous: the diff from"), "{class}: {text}");
    assert!(
        text.contains("1 vacuous (counted for no law)"),
        "{class}: {text}"
    );
    assert!(
        !cargo_ran(fixture, "mutants"),
        "{class}: cargo mutants ran on an empty diff"
    );
    let (ran, of) = count(text);
    assert_eq!(ran, of, "{class}: {text}");
    assert!(!text.contains("none ran for"), "{class}: {text}");
    // Coverage is in range, so its run is the one test run.
    assert_eq!(nextest_runs(fixture), [coverage_run(fixture)], "{class}");
    assert!(
        text.contains("; unit, integration, property took the coverage run"),
        "{class}: {text}"
    );
}

/// `cargo tops baseline --init` on the fixture.
fn baseline_init(fixture: &Fixture, path: &std::ffi::OsStr) {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["baseline", "--init", "--path"])
        .arg(&fixture.repo)
        .env("PATH", path)
        .env("HOME", &fixture.home)
        .output()
        .expect("spawn cargo-tops baseline --init");
    assert!(
        out.status.success(),
        "baseline --init failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn expect_fresh_init_passes(class: &str) {
    let fixture = init_fixture(&format!("fresh-{class}"), class);
    assert_eq!(
        layer(&yaml_doc(&fixture), "laws")["enabled"],
        false,
        "{class}"
    );
    adopt(&fixture, Origin::None);
    let p = stub_path(&fixture.bin);
    let _ = gate(&fixture, p.clone());
    baseline_init(&fixture, &p);
    fs::remove_file(fixture.root.join("cargo.log")).ok();
    let (out, text) = gate(&fixture, p);
    assert_eq!(out.status.code(), Some(0), "{class}: {text}");
    expect_fresh_init_outcomes(class, &fixture, &text);
    assert!(text.contains("took the coverage run\n"), "{class}: {text}");
    assert!(
        text.contains("laws evaluated: 0/53 (laws layer off)"),
        "{class}: {text}"
    );
    assert!(!text.contains("==> [laws]"), "{class}: {text}");
    assert!(
        !fixture.repo.join("target/rust-tops/cases.json").exists(),
        "{class}: laws judged with the layer off"
    );
}

/// A fresh init repo for `class` with `laws` turned on before the one
/// commit passes `gate`, and the self-fail laws chose their passing facts.
#[expect(
    clippy::too_many_lines,
    reason = "one fresh-init fixture checks every self-fail law fact and gate line"
)]
fn expect_fresh_init_with_laws_passes(class: &str) {
    let fixture = init_fixture_laws(&format!("fresh-laws-{class}"), class);
    assert_eq!(
        layer(&yaml_doc(&fixture), "laws")["enabled"],
        true,
        "{class}"
    );
    adopt(&fixture, Origin::None);
    let p = stub_path(&fixture.bin);
    let _ = gate(&fixture, p.clone());
    baseline_init(&fixture, &p);
    fs::remove_file(fixture.root.join("cargo.log")).ok();
    let (out, text) = gate(&fixture, p);
    assert_eq!(out.status.code(), Some(0), "{class}: {text}");
    expect_fresh_init_outcomes(class, &fixture, &text);
    assert!(
        text.contains("took the coverage run; laws judged in-process, no command\n"),
        "{class}: {text}"
    );
    let cases = cases_json(&fixture);
    assert_eq!(
        cases.get("passed"),
        Some(&serde_json::json!(true)),
        "{class}"
    );
    let checked = cases
        .get("laws")
        .and_then(serde_json::Value::as_array)
        .expect("laws")
        .iter()
        .filter(|law| law.get("status").and_then(serde_json::Value::as_str) == Some("checked"))
        .count();
    assert_eq!(laws_evaluated(&text), (checked, 53), "{class}: {text}");
    assert!(checked > 0, "{class}");
    assert_eq!(
        law(&cases, "baseline_green_before_mutants")["status"],
        "not-evaluated",
        "{class}: a vacuous mutation run counts for no law"
    );
    for (name, case) in [
        ("clippy_toolchain_pinned", "ClippyPinned"),
        ("ci_matrix_matches_class", "ClassJobPresent"),
        ("drop_in_is_a_floor_not_a_ceiling", "DropInFloor"),
        ("record_only_artifacts_are_nonempty", "RecordNonempty"),
        ("crap_wires_coverage", "CrapWired"),
        ("lock_honesty", "LockHonest"),
        ("missing_tool_not_green", "ToolPresent"),
    ] {
        let entry = law(&cases, name);
        assert_eq!(entry["case"], case, "{class} {name}: {entry}");
        assert!(
            matches!(entry["verdict"].as_str(), Some("Allow" | "Ack")),
            "{class} {name}: {entry}"
        );
    }
    assert_eq!(
        law(&cases, "evidence_not_self_served")["status"],
        "not-evaluated",
        "{class}"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one init fixture checks laws and acceptance defaults plus the toolchain pin"
)]
fn init_writes_the_laws_layer_off_with_the_native_runner_and_the_toolchain_pin() {
    let fresh = init_fixture("init-fresh", "library-core");
    let with_laws = init_fixture_laws("init-laws", "library-core");
    let doc = yaml_doc(&fresh);
    assert!(fresh.repo.join("rust-tops.lock").is_file());
    let on = yaml_doc(&with_laws);
    assert_eq!(
        (
            &layer(&on, "laws")["enabled"],
            &layer(&on, "laws")["runner"]
        ),
        (&serde_json::json!(true), &serde_json::json!("cargo-tops"))
    );
    drop(fs::remove_dir_all(&fresh.root));
    assert_eq!(
        doc.pointer("/protocol/version"),
        Some(&serde_json::json!("1.10.0"))
    );
    assert_eq!(
        doc.pointer("/crate/msrv"),
        Some(&serde_json::json!("1.99.1")),
        "a bare directory takes the lock rustc"
    );
    let laws = layer(&doc, "laws");
    assert_eq!(
        (&laws["enabled"], &laws["tier"], &laws["runner"]),
        (
            &serde_json::json!(false),
            &serde_json::json!(0),
            &serde_json::json!("cargo-tops")
        ),
        "init must write laws off (D3)"
    );
    let acceptance = layer(&doc, "acceptance");
    assert_eq!(
        (&acceptance["enabled"], &acceptance["tier"]),
        (&serde_json::json!(false), &serde_json::json!(1))
    );
    let kani = layer(&doc, "formal-kani");
    assert_eq!(
        (&kani["tier"], &kani["runner"]),
        (&serde_json::json!(4), &serde_json::json!("cargo-kani")),
        "formal-kani left tier 4"
    );
    assert_eq!(
        doc.get("exemptions"),
        Some(&serde_json::json!([])),
        "init wrote an exemption"
    );
    let toolchain: toml::Table = fs::read_to_string(with_laws.repo.join("rust-toolchain.toml"))
        .expect("rust-toolchain.toml")
        .parse()
        .expect("toml");
    let channel = toolchain
        .get("toolchain")
        .and_then(toml::Value::as_table)
        .and_then(|table| table.get("channel"))
        .and_then(toml::Value::as_str);
    assert_eq!(channel, Some("1.99.1"));
}

#[test]
fn fresh_init_then_gate_passes_for_every_class() {
    for class in INIT_CLASSES {
        expect_fresh_init_passes(class);
    }
}

#[test]
fn fresh_init_with_laws_on_then_gate_passes_for_every_class() {
    for class in INIT_CLASSES {
        expect_fresh_init_with_laws_passes(class);
    }
}

#[test]
fn a_dry_run_runs_nothing_and_never_passes() {
    for class in INIT_CLASSES {
        let fixture = init_fixture(&format!("dry-{class}"), class);
        adopt(&fixture, Origin::None);
        let (out, text) = gate_with(
            &fixture,
            path_with_only_stubs(&fixture.bin),
            None,
            &["--dry-run"],
        );
        assert_eq!(out.status.code(), Some(1), "{class}: {text}");
        let (ran, of) = count(&text);
        assert_eq!(ran, 0, "{class}: {text}");
        assert!(of > 0, "{class}: {text}");
        assert!(
            text.contains("count: 0 command(s) ran; 0 of"),
            "{class}: {text}"
        );
        assert!(
            text.contains("none ran for: static-lint"),
            "{class}: {text}"
        );
        assert!(text.contains("a dry run is not a pass"), "{class}: {text}");
        assert!(!text.contains("\nok: "), "{class}: {text}");
        // `cargo metadata` finds the report dir; no layer's command ran.
        assert!(
            cargo_log(&fixture)
                .lines()
                .all(|line| line.starts_with("metadata ")),
            "{class}: a dry run ran a layer: {}",
            cargo_log(&fixture)
        );

        seed_empty_baseline(&fixture);
        // The same repo, run for real: every enabled layer ran a command.
        let (out, text) = gate(&fixture, path_with_only_stubs(&fixture.bin));
        assert_eq!(out.status.code(), Some(0), "{class}: {text}");
        assert_eq!(count(&text), (of, of), "{class}: {text}");
    }
}

#[test]
fn a_layer_that_runs_no_command_makes_the_count_short() {
    // The cargo-llvm-cov stub is gone, so `coverage` runs no command.
    let fixture = fixture_with("short", &["static-lint", "coverage"]);
    adopt(&fixture, Origin::Pushed);
    fs::remove_file(fixture.bin.join("cargo-llvm-cov")).expect("remove stub");
    let (out, text) = gate(&fixture, path_with_only_stubs(&fixture.bin));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(
        text.contains("  - count: 4 command(s) ran; 2 of 4 enabled layer(s) at tier <= 1 ran one; property took the coverage run; none ran for: coverage, property"),
        "{text}"
    );
    assert!(!text.contains("\nok: "), "{text}");
}

#[test]
fn the_laws_layer_runs_no_command_and_the_count_says_so() {
    // Only `laws` is on, with the two layers the class requires. The count is
    // whole; the gate fails on the law that wants static-lint, not on it.
    let fixture = fixture_with("laws-only", &["laws"]);
    adopt(&fixture, Origin::None);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("count: 2 command(s) ran; 3 of 3 enabled layer(s) at tier <= 1 ran one; laws judged in-process, no command\n"),
        "{text}"
    );
    assert!(!text.contains("none ran for"), "{text}");
    assert!(text.contains("  - laws: refused fmt_is_tier0"), "{text}");
    assert!(
        text.contains("fail: 1 problem(s), 2 command(s) run"),
        "{text}"
    );
    let row = layer_of(&report_json(&fixture), "laws");
    assert_eq!(at(&row, "/argv"), serde_json::json!([]), "{row}");
}

/// `doc` at a JSON pointer; `Null` when it is not there.
fn at(doc: &serde_json::Value, pointer: &str) -> serde_json::Value {
    doc.pointer(pointer)
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

/// Every law of `report.json` says what the same law of `cases.json` says.
fn expect_laws_match_cases(cases: &serde_json::Value, report: &serde_json::Value) {
    let (from_cases, in_report) = (at(cases, "/laws"), at(report, "/laws"));
    let (from_cases, in_report) = (
        from_cases.as_array().expect("cases laws"),
        in_report.as_array().expect("report laws"),
    );
    assert_eq!(in_report.len(), from_cases.len(), "{report}");
    for (mine, theirs) in in_report.iter().zip(from_cases) {
        for key in ["law", "status", "verdict", "reason_code", "reason"] {
            let pointer = format!("/{key}");
            assert_eq!(at(mine, &pointer), at(theirs, &pointer), "{key}: {theirs}");
        }
    }
    assert_eq!(
        at(report, "/laws_total"),
        serde_json::json!(from_cases.len()),
        "{report}"
    );
    let checked = from_cases
        .iter()
        .filter(|law| at(law, "/status") == "checked")
        .count();
    assert_eq!(
        at(report, "/laws_checked"),
        serde_json::json!(checked),
        "{report}"
    );
    assert!(
        checked > 0 && checked < from_cases.len(),
        "the fixture should hold both checked and unchecked laws: {cases}"
    );
}

#[test]
fn the_report_carries_the_laws_cases_json_holds_and_cases_json_is_unchanged() {
    let fixture = fixture_with("laws-report", &["laws"]);
    adopt(&fixture, Origin::None);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    let cases = cases_json(&fixture);
    let report = report_json(&fixture);
    expect_laws_match_cases(&cases, &report);
    let row = layer_of(&report, "laws");
    let judge = concat!("cargo-tops ", env!("CARGO_PKG_VERSION"));
    assert_eq!(at(&row, "/verdict"), "fail", "{row}");
    assert_eq!(at(&row, "/tool_version"), judge, "{row}");
    assert_eq!(at(&report, "/exit_code"), 1);
    // Who judged, against which table, and the same `passed` and `laws`.
    let mut keys: Vec<&str> = cases
        .as_object()
        .expect("cases object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["judge", "laws", "passed", "protocol_layer", "table_sha256"]
    );
    assert_eq!(at(&cases, "/judge"), judge);
    let table = include_bytes!("../templates/laws.json");
    assert_eq!(
        at(&cases, "/table_sha256"),
        format!("{:x}", sha2::Sha256::digest(table))
    );
}

#[test]
fn a_refusing_case_fails_the_gate() {
    let fixture = fixture("refuse");
    unpin_toolchain(&fixture);
    adopt(&fixture, Origin::None);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains(
            "laws: refused msrv_enforced, clippy_toolchain_pinned, drop_in_is_a_floor_not_a_ceiling (target/rust-tops/cases.json)"
        ),
        "{text}"
    );
    let cases = cases_json(&fixture);
    assert_eq!(at(&cases, "/passed"), false);
    assert_eq!(law(&cases, "clippy_toolchain_pinned")["verdict"], "Refuse");
    assert_eq!(law(&cases, "single_deny_site")["verdict"], "Allow");
}

/// The checked laws that refused, after asserting every checked law has a
/// verdict.
fn refused_laws(cases: &serde_json::Value) -> Vec<String> {
    let laws = at(cases, "/laws");
    let checked: Vec<&serde_json::Value> = laws
        .as_array()
        .expect("laws")
        .iter()
        .filter(|law| at(law, "/status") == "checked")
        .collect();
    assert!(
        checked.iter().all(|law| matches!(
            at(law, "/verdict").as_str(),
            Some("Allow" | "Ack" | "Refuse")
        )),
        "{cases}"
    );
    checked
        .iter()
        .filter(|law| at(law, "/verdict") == "Refuse")
        .map(|law| at(law, "/law").as_str().expect("law name").to_string())
        .collect()
}

#[test]
fn every_refusal_is_listed() {
    // Two facts refuse: the toolchain is unpinned (clippy_toolchain_pinned)
    // and static-lint is off (fmt_is_tier0).
    let fixture = fixture_with("refuse-all", &["laws"]);
    unpin_toolchain(&fixture);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    let cases = cases_json(&fixture);
    assert_eq!(at(&cases, "/passed"), false);
    let refused = refused_laws(&cases);
    assert!(refused.len() >= 2, "{refused:?}");
    assert!(
        refused.iter().any(|law| law == "clippy_toolchain_pinned"),
        "{refused:?}"
    );
    assert!(
        refused.iter().any(|law| law == "fmt_is_tier0"),
        "{refused:?}"
    );
    let failure = format!("  - laws: refused {} (", refused.join(", "));
    assert!(text.contains(&failure), "{failure}: {text}");
    for law in &refused {
        assert!(
            text.lines()
                .any(|line| line.trim_start().starts_with("Refuse") && line.contains(law)),
            "{law}: {text}"
        );
    }

    // A second run writes `cases.json` again and says the same.
    let (out, again) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(1), "{again}");
    assert!(again.contains(&failure), "{failure}: {again}");
    assert_eq!(cases_json(&fixture), cases);
}

#[test]
fn a_non_refusing_case_passes_and_lists_not_evaluated_laws() {
    let fixture = fixture("allow");
    adopt(&fixture, Origin::None);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    let cases = cases_json(&fixture);
    assert_eq!(
        cases.get("passed"),
        Some(&serde_json::json!(true)),
        "{cases}"
    );
    assert_eq!(
        law(&cases, "clippy_toolchain_pinned")["case"],
        "ClippyPinned"
    );
    assert_eq!(law(&cases, "clippy_toolchain_pinned")["verdict"], "Allow");
    let evidence = law(&cases, "evidence_not_self_served");
    assert_eq!(evidence["status"], "not-evaluated");
    assert_eq!(evidence["verdict"], serde_json::Value::Null);
    assert_eq!(evidence["reason_code"], "no_fact_reader");
    assert_eq!(
        law(&cases, "perf_without_runner_is_not_gate")["reason_code"],
        "run_dependent"
    );
    assert_eq!(
        law(&cases, "clippy_toolchain_pinned")["reason_code"],
        serde_json::Value::Null
    );
    assert_eq!(evidence.get("verdict_fn"), None, "{evidence}");
    assert!(
        text.contains("not-evaluated (not checked, not passed)"),
        "{text}"
    );
    assert!(
        text.lines()
            .any(|line| line.trim_start().starts_with("not-evaluated")
                && line.contains("evidence_not_self_served")),
        "{text}"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one gate fixture checks unit, integration and property share coverage"
)]
fn coverage_in_range_is_the_one_test_run_of_unit_integration_and_property() {
    let fixture = fixture_with("one-run", &TEST_LAYERS);
    let (out, text) = gate(&fixture, path_with_only_stubs(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(nextest_runs(&fixture), [coverage_run(&fixture)], "{text}");
    for layer in ["unit", "integration", "property"] {
        assert!(
            text.contains(&format!(
                "\n==> [{layer}] no command of its own: it takes the coverage run's outcome\n"
            )),
            "{layer}: {text}"
        );
        assert!(
            text.contains(&format!(
                "\n[{layer}] took the coverage run's outcome: passed\n"
            )),
            "{layer}: {text}"
        );
        assert!(!text.contains(&format!("==> [{layer}] cargo")), "{text}");
    }
    assert!(
        text.contains("\ncount: 2 command(s) ran; 5 of 5 enabled layer(s) at tier <= 1 ran one; unit, integration, property took the coverage run\n"),
        "{text}"
    );
    assert!(text.contains("\nok: 2 command(s) passed\n"), "{text}");

    // A dry run lists the one command and still is not a pass.
    fs::remove_file(fixture.root.join("cargo.log")).expect("clear the cargo log");
    let (out, text) = gate_with(
        &fixture,
        path_with_only_stubs(&fixture.bin),
        None,
        &["--dry-run"],
    );
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("\n==> [unit] no command of its own: it takes the coverage run's outcome\n"),
        "{text}"
    );
    assert!(
        text.contains("dry-run: 2 command(s) listed, 0 run"),
        "{text}"
    );
    assert!(nextest_runs(&fixture).is_empty(), "{}", cargo_log(&fixture));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture checks both missing and failed shared coverage verdicts"
)]
fn a_missing_or_failed_coverage_run_is_no_pass_for_the_layers_that_took_it() {
    // Missing: no cargo-llvm-cov, so nothing runs the suite.
    let missing = fixture_with("one-run-missing", &TEST_LAYERS);
    fs::remove_file(missing.bin.join("cargo-llvm-cov")).expect("remove stub");
    let (out, text) = gate(&missing, path_with_only_stubs(&missing.bin));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(nextest_runs(&missing).is_empty(), "{}", cargo_log(&missing));
    for layer in ["unit", "integration", "property"] {
        assert!(
            text.contains(&format!(
                "\n  - {layer}: no command of its own; the coverage run it took is not on PATH\n"
            )),
            "{layer}: {text}"
        );
    }
    assert!(
        text.contains("count: 1 command(s) ran; 1 of 5 enabled layer(s) at tier <= 1 ran one; unit, integration, property took the coverage run; none ran for: unit, integration, coverage, property"),
        "{text}"
    );
    assert!(!text.contains("\nok: "), "{text}");

    // Failed: the coverage run exits 1, and that is what the three take.
    let failed = fixture_with("one-run-failed", &TEST_LAYERS);
    // The run fails; asking the tool its version (the pin check) still works.
    stub_cargo_failing(&failed, "\"llvm-cov nextest\"*", 1);
    let (out, text) = gate(&failed, path_with_only_stubs(&failed.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(nextest_runs(&failed), [coverage_run(&failed)], "{text}");
    assert!(
        text.contains("\n  - coverage: `cargo llvm-cov nextest"),
        "{text}"
    );
    for layer in ["unit", "integration", "property"] {
        assert!(
            text.contains(&format!(
                "\n  - {layer}: no command of its own; the coverage run it took is Failed\n"
            )),
            "{layer}: {text}"
        );
        assert!(
            text.contains(&format!(
                "\n[{layer}] took the coverage run's outcome: Failed\n"
            )),
            "{layer}: {text}"
        );
    }
    assert!(
        text.contains("fail: 4 problem(s), 2 command(s) run"),
        "{text}"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture checks coverage off and above-range downstream test behavior"
)]
fn below_coverage_unit_runs_once_integration_takes_it_and_property_runs_itself() {
    // Coverage off: no coverage run. (Tiers are fixed since 1.3.0, so an
    // instance can no longer lift coverage above --max-tier.)
    let fixture = fixture_with("one-run-off", &TEST_LAYERS);
    edit_yaml(&fixture, |doc| {
        for layer in doc["layers"].as_array_mut().expect("layers") {
            if layer["id"] == "coverage" {
                layer["enabled"] = serde_json::Value::Bool(false);
            }
        }
    });
    let (out, text) = gate(&fixture, path_with_only_stubs(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(nextest_runs(&fixture), [UNIT_RUN, PROPERTY_RUN], "{text}");
    assert!(
        text.contains("\n==> [unit] cargo nextest run --workspace --all-features --profile ci\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "\n==> [integration] no command of its own: it takes the unit run's outcome\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("\n[integration] took the unit run's outcome: passed\n"),
        "{text}"
    );
    assert!(
        text.contains("\n==> [property] cargo nextest run --workspace --all-features --profile ci --no-tests=fail -E test(/(^|::)property/)\n"),
        "{text}"
    );
    assert!(!text.contains("==> [coverage]"), "{text}");
    assert!(
        text.contains("\ncount: 3 command(s) ran; 4 of 4 enabled layer(s) at tier <= 1 ran one; integration took the unit run\n"),
        "{text}"
    );
    assert!(text.contains("not run (enabled: false): "), "{text}");

    // --max-tier below coverage's tier: only unit is in range, and it runs.
    let fixture = fixture_with("one-run-tier-0", &TEST_LAYERS);
    let (out, text) = gate_with(
        &fixture,
        path_with_only_stubs(&fixture.bin),
        None,
        &["--max-tier", "0"],
    );
    assert_eq!(out.status.code(), Some(0), "{text}");
    let runs = nextest_runs(&fixture);
    assert!(
        runs.len() == 1 && runs.iter().all(|run| run.starts_with("llvm-cov nextest ")),
        "{runs:?}: {text}"
    );
    assert!(
        text.contains("above --max-tier 0, not judged: integration, property"),
        "{text}"
    );
    assert!(
        text.contains("\ncount: 2 command(s) ran; 3 of 3 enabled layer(s) at tier <= 0 ran one; unit took the coverage run\n"),
        "{text}"
    );
}

#[test]
fn a_property_filter_that_matches_nothing_fails() {
    // nextest exits 4 when `--no-tests=fail` finds no test; the stub does too.
    let fixture = fixture_with("one-run-empty-filter", &["property"]);
    stub_cargo_failing(&fixture, "*' --no-tests=fail -E test(/(^|::)property/)'", 4);
    let (out, text) = gate(&fixture, path_with_only_stubs(&fixture.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(nextest_runs(&fixture), [PROPERTY_RUN], "{text}");
    assert!(
        text.contains("\n  - property: `cargo nextest run --workspace --all-features --profile ci --no-tests=fail -E test(/(^|::)property/)` failed\n"),
        "{text}"
    );
    assert!(!text.contains("\nok: "), "{text}");
}

/// An instance that still says `runner: bend` is judged like any
/// other. Nothing named for the old judge is run, and the report says the
/// runner is retired.
#[test]
fn a_retired_runner_warns_and_is_judged_natively() {
    let fixture = fixture("retired");
    let called = fixture.root.join("called.log");
    let log = format!("#!/bin/sh\necho \"$0\" >> '{}'\nexit 1\n", called.display());
    stub(&fixture.bin, "bend", &log);
    stub(&fixture.bin, "curl", &log);
    fs::create_dir_all(fixture.repo.join("scripts")).expect("mkdir scripts");
    stub(&fixture.repo.join("scripts"), "fetch-bend.sh", &log);
    let runner = |value: &str| {
        edit_yaml(&fixture, |doc| {
            for layer in doc["layers"].as_array_mut().expect("layers") {
                if layer["id"] == "laws" {
                    layer["runner"] = serde_json::Value::from(value);
                }
            }
        });
    };
    let warning = "warning: layer laws names `runner: bend`, which is retired: cargo-tops judges the laws itself; set `runner: cargo-tops`";
    // A git work tree: the census then warns of nothing else.
    adopt(&fixture, Origin::None);

    runner("bend");
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains(&format!("{warning}\n")), "{text}");
    let report = report_json(&fixture);
    assert_eq!(at(&report, "/warnings"), serde_json::json!([warning]));
    assert_eq!(at(&layer_of(&report, "laws"), "/verdict"), "pass");
    assert_eq!(at(&cases_json(&fixture), "/passed"), true);
    assert!(!called.exists(), "{:?}", fs::read_to_string(&called));

    runner("cargo-tops");
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(!text.contains("which is retired"), "{text}");
    assert_eq!(
        at(&report_json(&fixture), "/warnings"),
        serde_json::Value::Null
    );
}

#[test]
fn a_workflow_that_does_not_parse_leaves_its_laws_not_evaluated() {
    let fixture = fixture("broken-workflow");
    adopt(&fixture, Origin::None);
    fs::write(
        fixture.repo.join(".github/workflows/rust-tops.yml"),
        "jobs: [unclosed\n",
    )
    .expect("write workflow");
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains(
            "laws: required law msrv_enforced is not-evaluated (workflow did not parse: "
        ),
        "{text}"
    );
    let cases = cases_json(&fixture);
    let msrv = law(&cases, "msrv_enforced");
    assert_eq!(msrv["status"], "not-evaluated", "{msrv}");
    assert_eq!(msrv["verdict"], serde_json::Value::Null, "{msrv}");
    assert_eq!(msrv["reason_code"], "run_dependent", "{msrv}");
    assert_eq!(msrv["required"], true, "{msrv}");
    assert!(
        msrv["reason"]
            .as_str()
            .is_some_and(|why| why.starts_with("workflow did not parse: ")),
        "{msrv}"
    );
    assert_eq!(at(&cases, "/passed"), false);
}

#[test]
fn a_disabled_laws_layer_judges_nothing() {
    let fixture = fixture("off");
    assert_eq!(layer(&yaml_doc(&fixture), "laws")["enabled"], true);
    edit_yaml(&fixture, |doc| {
        for layer in doc["layers"].as_array_mut().expect("layers") {
            if layer["id"] == "laws" {
                layer["enabled"] = serde_json::Value::Bool(false);
            }
        }
    });
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("laws evaluated: 0/53 (laws layer off)"),
        "{text}"
    );
    assert!(!text.contains("==> [laws]"), "{text}");
    assert!(!text.contains("judged in-process"), "{text}");
    // The gate still writes its report; nothing of the laws layer is there.
    let report = fixture.repo.join("target/rust-tops");
    assert!(report.join("report.json").is_file());
    assert!(!report.join("cases.json").exists());
}

#[test]
fn a_disabled_layer_is_printed_as_not_run() {
    // Only static-lint is on. Every other layer, in range or above it, is
    // named once as not run, and none of them is counted short.
    let fixture = fixture_with("disabled", &["static-lint"]);
    adopt(&fixture, Origin::None);
    let off = disabled_line(&fixture);
    for id in ["unit", "coverage", "mutation", "acceptance", "fuzz", "laws"] {
        assert!(
            off.contains(&format!(" {id},")) || off.ends_with(&format!(" {id}\n")),
            "{id}: {off}"
        );
    }
    for args in [&["--dry-run"][..], &[]] {
        let (out, text) = gate_with(&fixture, path_with_only_stubs(&fixture.bin), None, args);
        assert!(text.contains(&off), "{args:?}: {text}");
        assert_eq!(
            text.matches("not run (enabled: false)").count(),
            1,
            "{text}"
        );
        assert!(!text.contains("==> [unit]"), "{text}");
        assert!(!text.contains("above --max-tier"), "{text}");
        let code = if args.is_empty() { 0 } else { 1 };
        assert_eq!(out.status.code(), Some(code), "{args:?}: {text}");
    }
    let (_, text) = gate(&fixture, path_with_only_stubs(&fixture.bin));
    assert!(
        text.contains("count: 5 command(s) ran; 3 of 3 enabled layer(s) at tier <= 1 ran one\n"),
        "{text}"
    );

    // With every layer on, there is no such line.
    edit_yaml(&fixture, |doc| {
        for layer in doc["layers"].as_array_mut().expect("layers") {
            layer["enabled"] = serde_json::Value::Bool(true);
        }
    });
    let (_, text) = gate_with(
        &fixture,
        path_with_only_stubs(&fixture.bin),
        None,
        &["--dry-run"],
    );
    assert!(!text.contains("not run (enabled: false)"), "{text}");
}

#[test]
fn laws_report_follows_cargo_target_dir() {
    let fixture = fixture("target-dir");
    adopt(&fixture, Origin::None);
    let custom = fixture.root.join("custom-target");
    let (out, text) = gate_at(&fixture, stub_path(&fixture.bin), Some(&custom));
    assert_eq!(out.status.code(), Some(0), "{text}");
    let cases = custom.join("rust-tops/cases.json");
    assert!(
        cases.is_file(),
        "cases.json was not written under CARGO_TARGET_DIR: {text}"
    );
    assert!(!fixture.repo.join("target/rust-tops").exists());
    let parsed: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(cases).expect("read")).expect("json");
    assert_eq!(
        parsed.get("passed"),
        Some(&serde_json::json!(true)),
        "{parsed}"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture checks every gate artifact lands under CARGO_TARGET_DIR"
)]
fn a_custom_cargo_target_dir_holds_lcov_crap_and_the_laws_report() {
    let fixture = fixture_with("artifact-dir", &["static-lint", "coverage", "crap", "laws"]);
    adopt(&fixture, Origin::None);
    let custom = fixture.root.join("custom-target");
    let (out, text) = gate_at(&fixture, stub_path(&fixture.bin), Some(&custom));
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report = custom.join("rust-tops");
    for name in ["lcov.info", "crap.json", "cases.json"] {
        assert!(
            report.join(name).is_file(),
            "{name} is not under CARGO_TARGET_DIR: {text}"
        );
    }
    // The gate's artifacts stay out of the project `target/`. nextest does
    // not follow `CARGO_TARGET_DIR` for its own store, so the stub's JUnit
    // report is under the project `target/nextest`, as real nextest's is.
    assert!(
        !fixture.repo.join("target/rust-tops").exists(),
        "the project target/ got an artifact while CARGO_TARGET_DIR was set: {text}"
    );
    assert!(fixture.repo.join("target/nextest/ci/junit.xml").is_file());
    let lcov = report.join("lcov.info");
    let log = cargo_log(&fixture);
    for run in [
        format!(
            "llvm-cov nextest --workspace --all-features --profile ci --lcov --output-path {}",
            lcov.display()
        ),
        format!(
            "crap --lcov {} --format json --output {}",
            lcov.display(),
            report.join("crap.json").display()
        ),
    ] {
        assert!(log.lines().any(|line| line == run), "{run}: {log}");
    }
    // The variable names where the report goes; it does not stand in for
    // the manifest check, so `cargo metadata` runs once either way.
    assert_eq!(metadata_runs(&fixture), 1, "CARGO_TARGET_DIR is set: {log}");
    // H-35 and H-43 read the artifacts where this gate wrote them.
    let cases: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(report.join("cases.json")).expect("read"))
            .expect("json");
    for name in ["record_only_artifacts_are_nonempty", "crap_wires_coverage"] {
        let entry = law(&cases, name);
        assert_eq!(entry["status"], "checked", "{name}: {entry}");
        assert!(
            matches!(entry["verdict"].as_str(), Some("Allow" | "Ack")),
            "{name}: {entry}"
        );
    }
}

/// The files a green gate leaves in its report directory for its coverage
/// and CRAP layers.
const COVERAGE_FILES: [&str; 3] = ["lcov.info", "coverage.json", "crap.json"];

fn coverage_files_left(fixture: &Fixture) -> Vec<&'static str> {
    COVERAGE_FILES
        .into_iter()
        .filter(|name| fixture.repo.join("target/rust-tops").join(name).exists())
        .collect()
}

/// A gate that wrote all three files, then one whose coverage run fails
/// before it writes: nothing of the first is read by the second.
#[test]
fn a_failed_coverage_run_reads_no_file_an_earlier_gate_wrote() {
    let fixture = fixture_with(
        "stale-coverage",
        &["static-lint", "coverage", "crap", "laws"],
    );
    adopt(&fixture, Origin::None);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(coverage_files_left(&fixture), COVERAGE_FILES, "{text}");
    // `cargo crap` exits 2 with no LCOV to open.
    stub_cargo_failing(&fixture, "\"llvm-cov nextest\"*|\"crap --lcov\"*", 2);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(coverage_files_left(&fixture), [""; 0], "{text}");
    let cases = cases_json(&fixture);
    for (name, case) in [
        ("record_only_artifacts_are_nonempty", "RecordEmpty"),
        ("crap_wires_coverage", "CrapUnwired"),
    ] {
        let entry = law(&cases, name);
        assert_eq!(entry["status"], "checked", "{name}: {entry}");
        assert_eq!(entry["verdict"], "Refuse", "{name}: {entry}");
        assert_eq!(entry["case"], case, "{name}: {entry}");
    }
}

/// With the coverage layer off, CRAP has no LCOV of this run to read.
#[test]
fn a_crap_layer_without_a_coverage_layer_reads_no_earlier_lcov() {
    let fixture = fixture_with("stale-lcov-crap", &["coverage", "crap"]);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    edit_yaml(&fixture, |doc| {
        for layer in doc["layers"].as_array_mut().expect("layers") {
            if layer["id"] == "coverage" {
                layer["enabled"] = false.into();
            }
        }
    });
    let (_, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(coverage_files_left(&fixture), ["crap.json"], "{text}");
}

/// The coverage layer stops on its pin before any command of its own, and
/// the earlier LCOV and summary are gone all the same.
#[test]
fn a_coverage_layer_stopped_by_its_pin_still_removes_the_files() {
    let fixture = fixture_with("stale-pin", &["coverage", "crap"]);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(coverage_files_left(&fixture), COVERAGE_FILES, "{text}");
    let lock = fixture.repo.join("rust-tops.lock");
    let pins = fs::read_to_string(&lock).expect("read lock");
    let moved = pins.replacen(
        "cargo-llvm-cov = \"0.9.1\"",
        "cargo-llvm-cov = \"9.9.9\"",
        1,
    );
    assert_ne!(moved, pins, "init pins cargo-llvm-cov 0.9.1");
    fs::write(&lock, moved).expect("write lock");
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(text.contains("tool-mismatch [coverage]"), "{text}");
    // `cargo crap` still ran, and its stub writes a report without an LCOV.
    assert_eq!(coverage_files_left(&fixture), ["crap.json"], "{text}");
}

/// A dry run, or a gate with neither layer, removes none.
#[test]
fn only_a_live_gate_with_a_coverage_or_crap_layer_removes_the_files() {
    let fixture = fixture_with("stale-kept", &["static-lint", "coverage", "crap"]);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    let (_, dry) = gate_with(&fixture, stub_path(&fixture.bin), None, &["--dry-run"]);
    assert_eq!(coverage_files_left(&fixture), COVERAGE_FILES, "{dry}");
    edit_yaml(&fixture, |doc| {
        for layer in doc["layers"].as_array_mut().expect("layers") {
            if layer["id"] == "coverage" || layer["id"] == "crap" {
                layer["enabled"] = false.into();
            }
        }
    });
    let (_, off) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(coverage_files_left(&fixture), COVERAGE_FILES, "{off}");
}

#[test]
fn a_coverage_file_that_cannot_be_removed_stops_the_gate() {
    let fixture = fixture_with("stale-stuck", &["coverage"]);
    let stuck = fixture.repo.join("target/rust-tops/coverage.json");
    fs::create_dir_all(&stuck).expect("a directory where the file goes");
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(
        text.contains(&format!("remove {}", stuck.display())),
        "{text}"
    );
    assert!(!cargo_ran(&fixture, "llvm-cov"), "{text}");
}

#[test]
fn one_gate_runs_cargo_metadata_once() {
    let fixture = fixture_with(
        "metadata-once",
        &["static-lint", "coverage", "crap", "laws"],
    );
    // `cargo metadata` runs only for a project with a manifest. The stub
    // answers nothing, so the report falls back to `<project>/target`.
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )
    .expect("write Cargo.toml");
    for args in [&[][..], &["--dry-run"]] {
        fs::remove_file(fixture.root.join("cargo.log")).ok();
        let (_, text) = gate_with(&fixture, stub_path(&fixture.bin), None, args);
        assert!(
            text.contains("\n==> [laws] cargo-tops "),
            "{args:?}: {text}"
        );
        assert_eq!(
            metadata_runs(&fixture),
            1,
            "{args:?}: {}",
            cargo_log(&fixture)
        );
    }
    assert!(fixture.repo.join("target/rust-tops/lcov.info").is_file());
    assert!(fixture.repo.join("target/rust-tops/crap.json").is_file());
}

#[test]
fn a_missing_coverage_tool_is_not_on_path_and_does_not_pass() {
    let fixture = fixture_with("no-llvm-cov", &["static-lint", "coverage", "laws"]);
    adopt(&fixture, Origin::Pushed);
    fs::remove_file(fixture.bin.join("cargo-llvm-cov")).expect("remove stub");
    let (out, text) = gate(&fixture, path_with_only_stubs(&fixture.bin));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(
        text.contains("coverage: `cargo-llvm-cov` not on PATH"),
        "{text}"
    );
    assert!(
        !text.contains("`mkdir`"),
        "mkdir was taken for the tool: {text}"
    );
    assert!(
        !cargo_ran(&fixture, "llvm-cov"),
        "cargo llvm-cov ran without cargo-llvm-cov: {}",
        cargo_log(&fixture)
    );
}

#[test]
fn a_missing_mutants_tool_is_not_on_path_even_when_the_diff_is_empty() {
    let fixture = fixture_with("no-mutants", &["static-lint", "mutation", "laws"]);
    adopt(&fixture, Origin::Pushed);
    fs::remove_file(fixture.bin.join("cargo-mutants")).expect("remove stub");
    let (out, text) = gate(&fixture, path_with_only_stubs(&fixture.bin));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(
        text.contains("mutation: `cargo-mutants` not on PATH"),
        "{text}"
    );
    assert!(!text.contains("`sh`"), "sh was taken for the tool: {text}");
    assert!(!text.contains("Vacuous"), "{text}");
}

#[test]
fn a_failed_diff_is_failed_with_no_escape() {
    // Not a git work tree. A stale, non-empty diff from an earlier run must
    // not rescue it.
    let plain = fixture_with("diff-no-git", &["static-lint", "mutation", "laws"]);
    stale_diff(&plain);
    let (out, text) = gate(&plain, stub_path(&plain.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("a failed diff is never waived"), "{text}");
    assert!(text.contains("mutation: `sh -c mkdir -p"), "{text}");
    assert!(!text.contains("Vacuous"), "{text}");
    assert!(
        !cargo_ran(&plain, "mutants"),
        "cargo mutants ran after a failed diff"
    );

    // `origin/main` exists, but `git merge-base origin/main HEAD` fails.
    let unrelated = fixture_with("diff-unrelated", &["static-lint", "mutation", "laws"]);
    adopt(&unrelated, Origin::None);
    unrelated_origin(&unrelated);
    stale_diff(&unrelated);
    let (out, text) = gate(&unrelated, stub_path(&unrelated.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("a failed diff is never waived"), "{text}");
    assert!(!text.contains("Vacuous"), "{text}");
    assert!(
        !cargo_ran(&unrelated, "mutants"),
        "cargo mutants ran after a failed merge-base"
    );
}

#[test]
fn no_base_is_an_empty_diff_and_vacuous() {
    // `git init` plus one commit and no remote. A stale diff is replaced by
    // the empty one, not read.
    let fixture = fixture_with("diff-no-origin", &["static-lint", "mutation", "laws"]);
    adopt(&fixture, Origin::None);
    stale_diff(&fixture);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("Vacuous: no mutation base (--base: not given; gates.base_ref: not set; origin/HEAD: not set); the mutation diff is empty"),
        "{text}"
    );
    assert!(!text.contains("Vacuous: the diff from"), "{text}");
    assert!(!text.contains("a failed diff is never waived"), "{text}");
    assert!(
        !cargo_ran(&fixture, "mutants"),
        "cargo mutants ran with no origin/main"
    );
    let diff = fixture.repo.join("target/rust-tops/rust-tops.diff");
    assert_eq!(fs::metadata(&diff).map(|m| m.len()).ok(), Some(0));
    let cases = cases_json(&fixture);
    assert_eq!(
        law(&cases, "baseline_green_before_mutants")["status"],
        "not-evaluated"
    );
}

#[test]
fn an_empty_diff_is_vacuous_and_counts_for_no_law() {
    let fixture = fixture_with("diff-empty", &["static-lint", "mutation", "laws"]);
    adopt(&fixture, Origin::Pushed);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("Vacuous: the diff from `git merge-base origin/main HEAD` is empty"),
        "{text}"
    );
    assert!(!text.contains("Vacuous: no origin/main"), "{text}");
    assert!(
        text.contains("ok: 5 command(s) passed, 1 vacuous (counted for no law)"),
        "{text}"
    );
    assert!(
        !cargo_ran(&fixture, "mutants"),
        "cargo mutants ran on an empty diff"
    );
    let cases = cases_json(&fixture);
    let baseline = law(&cases, "baseline_green_before_mutants");
    assert_eq!(baseline["status"], "not-evaluated", "{baseline}");
    assert_eq!(baseline["reason_code"], "run_dependent", "{baseline}");
    let diff = fixture.repo.join("target/rust-tops/rust-tops.diff");
    assert_eq!(fs::metadata(&diff).map(|m| m.len()).ok(), Some(0));
}

#[test]
fn a_real_diff_runs_mutants_on_the_report_dir_diff() {
    let fixture = fixture_with("diff-real", &["static-lint", "mutation", "laws"]);
    adopt(&fixture, Origin::Pushed);
    change_lib(&fixture);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    let diff = fixture.repo.join("target/rust-tops/rust-tops.diff");
    let body = fs::read_to_string(&diff).expect("diff under the report dir");
    assert!(body.contains("src/lib.rs"), "{body}");
    let log = cargo_log(&fixture);
    let report_dir = diff.parent().expect("the diff is in the report dir");
    let want = format!(
        "mutants --test-tool nextest --in-diff {} -j 2 --output {} --cargo-arg=--config --cargo-arg=build.target-dir=\"mutants-target\" --cargo-arg=--config --cargo-arg=build.build-dir=\"mutants-build\"",
        diff.display(),
        report_dir.display()
    );
    assert!(log.lines().any(|line| line == want), "{log}");
    assert!(!log.contains("/tmp/rust-tops.diff"), "{log}");
    assert!(!text.contains("/tmp/rust-tops.diff"), "{text}");
    let cases = cases_json(&fixture);
    assert_eq!(
        law(&cases, "baseline_green_before_mutants")["case"],
        "BaselineGreen"
    );
    assert_eq!(law(&cases, "missing_tool_not_green")["case"], "ToolPresent");
}

#[test]
fn an_enabled_unmapped_layer_in_range_is_not_run_and_fails() {
    // `miri` has no command in the gate. Turned on and in range at tier 3 it
    // is NotRun, and the gate exits 1. No exemption. (This was `acceptance`
    // at tier 1 until protocol 1.4.0 gave that layer `property`'s command.)
    let fixture = fixture_with("not-run", &["static-lint", "miri", "laws"]);
    adopt(&fixture, Origin::None);
    let (out, text) = gate_with(
        &fixture,
        stub_path(&fixture.bin),
        None,
        &["--max-tier", "3"],
    );
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("NotRun [miri]: enabled at tier 3 (<= --max-tier 3)"),
        "{text}"
    );
    assert!(
        text.contains("  - miri: NotRun (enabled at tier 3, no command mapped"),
        "{text}"
    );
    assert!(!text.contains("skip miri"), "{text}");
    assert!(text.contains("none ran for: miri"), "{text}");
    let yaml = fs::read_to_string(fixture.repo.join("rust-tops.yaml")).expect("yaml");
    let doc: serde_json::Value = serde_saphyr::from_str(&yaml).expect("yaml parses");
    assert_eq!(doc.get("exemptions"), Some(&serde_json::json!([])), "{doc}");

    // A dry run lists it and exits 1 too.
    let (out, text) = gate_with(
        &fixture,
        stub_path(&fixture.bin),
        None,
        &["--max-tier", "3", "--dry-run"],
    );
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("1 layer(s) NotRun, so the gate would fail"),
        "{text}"
    );
}

#[test]
fn a_layer_above_max_tier_is_not_judged_and_in_range_it_is() {
    let fixture = fixture_with("above-tier", &["static-lint", "fuzz", "laws"]);
    adopt(&fixture, Origin::None);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("above --max-tier 1, not judged: fuzz"),
        "{text}"
    );
    assert!(!text.contains("NotRun"), "{text}");

    let (out, text) = gate_with(
        &fixture,
        stub_path(&fixture.bin),
        None,
        &["--max-tier", "3"],
    );
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("NotRun [fuzz]: enabled at tier 3 (<= --max-tier 3)"),
        "{text}"
    );
}

#[test]
fn formal_kani_in_range_runs_cargo_kani() {
    let fixture = fixture_with("kani", &["static-lint", "formal-kani", "laws"]);
    adopt(&fixture, Origin::None);
    let (out, text) = gate_with(
        &fixture,
        stub_path(&fixture.bin),
        None,
        &["--max-tier", "4"],
    );
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("==> [formal-kani] cargo kani --workspace"),
        "{text}"
    );
    assert!(
        cargo_log(&fixture)
            .lines()
            .any(|line| line == "kani --workspace"),
        "{}",
        cargo_log(&fixture)
    );
    assert!(!text.contains("NotRun"), "{text}");
}

#[test]
fn a_missing_cargo_kani_fails_in_range_and_not_at_tier_1() {
    let fixture = fixture_with("no-kani", &["static-lint", "formal-kani", "laws"]);
    adopt(&fixture, Origin::None);
    fs::remove_file(fixture.bin.join("cargo-kani")).expect("remove stub");
    let (out, text) = gate_with(
        &fixture,
        path_with_only_stubs(&fixture.bin),
        None,
        &["--max-tier", "4"],
    );
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(
        text.contains("formal-kani: `cargo-kani` not on PATH"),
        "{text}"
    );
    assert!(
        !cargo_ran(&fixture, "kani"),
        "cargo kani ran without cargo-kani"
    );

    // A fresh init, every layer as `init` wrote it, at the default
    // `--max-tier 1`: Kani is missing and the gate still passes.
    let fresh = init_fixture("no-kani-fresh", "library-core");
    adopt(&fresh, Origin::None);
    fs::remove_file(fresh.bin.join("cargo-kani")).expect("remove stub");
    let p = path_with_only_stubs(&fresh.bin);
    let _ = gate(&fresh, p.clone());
    baseline_init(&fresh, &p);
    let (out, text) = gate(&fresh, p);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains(ABOVE_TIER_1), "{text}");
    assert!(!text.contains("not on PATH"), "{text}");
}

/// The cargo stub, except that `cargo crap --version` prints `printed`
/// (after logging), the way the binary `cargo crap` runs reports itself.
fn stub_crap_version(fixture: &Fixture, printed: &str) {
    let body = CARGO_STUB.replacen(
        "#!/bin/sh\n",
        &format!(
            "#!/bin/sh\nif [ \"$*\" = \"crap --version\" ]; then\n  printf '%s\\n' \"$*\" >> \"$CARGO_STUB_LOG\"\n  echo '{printed}'\n  exit 0\nfi\n"
        ),
        1,
    );
    stub(&fixture.bin, "cargo", &body);
}

/// A `rust-tops.lock` beside `rust-tops.yaml` that pins cargo-crap.
fn pin_crap(fixture: &Fixture, version: &str) {
    fs::write(
        fixture.repo.join("rust-tops.lock"),
        format!("[tools]\nrustc = \"1.99.1\"\ncargo-crap = \"{version}\"\n"),
    )
    .expect("write rust-tops.lock");
}

#[test]
fn a_cargo_crap_that_is_not_the_lock_pin_is_a_tool_mismatch_for_the_crap_layer() {
    // The second pin is not 0.9.0: the gate reads the pin, it has none built in.
    for (pin, printed, found) in [
        ("0.9.0", "cargo-crap 0.5.0", "0.5.0"),
        ("1.2.3", "cargo-crap 0.9.0", "0.9.0"),
    ] {
        let fixture = fixture_with(&format!("crap-pin-miss-{pin}"), &["coverage", "crap"]);
        pin_crap(&fixture, pin);
        stub_crap_version(&fixture, printed);
        let (out, text) = gate(&fixture, stub_path(&fixture.bin));
        assert_eq!(out.status.code(), Some(3), "{text}");
        let said = format!("mismatch cargo-crap: pin {pin}, found {found}");
        // One wording: the stdout line, the problem and the layer's detail.
        assert!(
            text.contains(&format!("tool-mismatch [crap]: {said}")),
            "{text}"
        );
        assert!(text.contains(&format!("crap: {said}")), "{text}");
        let report = report_json(&fixture);
        let crap = layer_of(&report, "crap");
        assert_eq!(at(&crap, "/verdict"), "tool-mismatch");
        assert_eq!(at(&crap, "/detail"), said);
        assert_eq!(at(&report, "/exit_code"), 3);
        assert!(
            at(&report, "/problems")
                .as_array()
                .is_some_and(|all| all.iter().any(|p| p == &format!("crap: {said}"))),
            "{report}"
        );
        let log = cargo_log(&fixture);
        assert!(log.lines().any(|line| line == "crap --version"), "{log}");
        assert!(
            !log.lines().any(|line| line.starts_with("crap --lcov")),
            "cargo crap ran past a version that is not the pin: {log}"
        );
        assert!(
            !fixture.repo.join("target/rust-tops/crap.json").exists(),
            "a report was written by the wrong cargo-crap: {text}"
        );
    }
}

#[test]
fn the_crap_layer_runs_when_cargo_crap_reports_the_lock_pin() {
    for pin in ["0.9.0", "1.2.3"] {
        let fixture = fixture_with(&format!("crap-pin-hit-{pin}"), &["coverage", "crap"]);
        pin_crap(&fixture, pin);
        stub_crap_version(&fixture, &format!("cargo-crap {pin}"));
        let asked = format!("[crap] rust-tops.lock pins, asked first: cargo-crap {pin}");
        let (_, dry) = gate_with(&fixture, stub_path(&fixture.bin), None, &["--dry-run"]);
        assert!(dry.contains(&asked), "{dry}");
        assert!(dry.contains("\n==> [crap] cargo crap --lcov "), "{dry}");
        assert!(
            cargo_log(&fixture)
                .lines()
                .all(|line| line.starts_with("metadata ")),
            "a dry run ran a layer"
        );
        let (out, text) = gate(&fixture, stub_path(&fixture.bin));
        assert_eq!(out.status.code(), Some(0), "{text}");
        assert!(text.contains(&asked), "{text}");
        let log = cargo_log(&fixture);
        let crap: Vec<&str> = log
            .lines()
            .filter(|line| line.starts_with("crap "))
            .collect();
        // Asked once: the check and the report's tool version share the answer.
        assert_eq!(crap.len(), 2, "{log}");
        assert_eq!(crap.first().copied(), Some("crap --version"), "{log}");
        assert!(
            crap.get(1)
                .is_some_and(|line| line.starts_with("crap --lcov ")),
            "{log}"
        );
        assert!(
            fixture.repo.join("target/rust-tops/crap.json").is_file(),
            "{text}"
        );
        let report = report_json(&fixture);
        assert_eq!(
            at(&layer_of(&report, "crap"), "/tool_version"),
            format!("cargo-crap {pin}")
        );
    }
}

#[test]
fn without_a_rust_tops_lock_the_crap_layer_asks_no_version() {
    let fixture = fixture_with("crap-no-lock", &["coverage", "crap"]);
    fs::remove_file(fixture.repo.join("rust-tops.lock")).expect("init wrote a lock");
    stub_crap_version(&fixture, "cargo-crap 0.5.0");
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(!text.contains("asked first"), "{text}");
    let log = cargo_log(&fixture);
    assert!(!log.lines().any(|line| line == "crap --version"), "{log}");
    assert!(
        fixture.repo.join("target/rust-tops/crap.json").is_file(),
        "{text}"
    );
}

#[test]
fn a_pinned_cargo_crap_that_is_not_installed_is_missing_not_a_version_miss() {
    let fixture = fixture_with("crap-pin-missing", &["coverage", "crap"]);
    pin_crap(&fixture, "0.9.0");
    // `cargo crap` with no cargo-crap on PATH: cargo itself says no such command.
    stub_cargo_failing(&fixture, "\"crap --version\"", 101);
    let (out, text) = gate(&fixture, stub_path(&fixture.bin));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(
        text.contains("crap: missing  cargo-crap: pin 0.9.0, `cargo crap --version` exited 101"),
        "{text}"
    );
    assert!(!text.contains("tool-mismatch"), "{text}");
    let report = report_json(&fixture);
    assert_eq!(at(&layer_of(&report, "crap"), "/verdict"), "tool-missing");
    let log = cargo_log(&fixture);
    assert!(
        !log.lines().any(|line| line.starts_with("crap --lcov")),
        "{log}"
    );
}

#[test]
fn a_rust_tops_lock_that_cannot_be_read_or_parsed_stops_the_gate() {
    for (how, verb) in [("toml", "parse "), ("dir", "read ")] {
        let fixture = fixture_with(&format!("crap-pin-bad-lock-{how}"), &["coverage", "crap"]);
        let lock = fixture.repo.join("rust-tops.lock");
        if how == "dir" {
            fs::remove_file(&lock).expect("init wrote a lock");
            fs::create_dir(&lock).expect("mkdir lock");
        } else {
            fs::write(&lock, "[tools\n").expect("write lock");
        }
        let (out, text) = gate(&fixture, stub_path(&fixture.bin));
        assert_eq!(out.status.code(), Some(2), "{text}");
        assert!(
            text.contains(&format!("{verb}{}", lock.display())),
            "{text}"
        );
        assert!(!cargo_ran(&fixture, "crap"), "{}", cargo_log(&fixture));
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture checks missing, untracked, committed and edited lock honesty"
)]
fn lock_honesty_holds_a_rust_tops_lock_to_head_and_a_missing_one_is_honest() {
    let fixture = fixture_with("tool-lock-honesty", &["static-lint", "laws"]);
    // No rust-tops.lock before the commit, so a lock written later is untracked.
    fs::remove_file(fixture.repo.join("rust-tops.lock")).expect("init wrote a lock");
    adopt(&fixture, Origin::None);
    let honesty = |fixture: &Fixture| {
        let (out, text) = gate(fixture, stub_path(&fixture.bin));
        let entry = law(&cases_json(fixture), "lock_honesty").clone();
        (out.status.code(), entry, text)
    };
    // No rust-tops.lock: that is no drift.
    let (code, entry, text) = honesty(&fixture);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(
        entry.get("case"),
        Some(&serde_json::json!("LockHonest")),
        "{entry}"
    );
    assert_eq!(
        entry.get("read"),
        Some(&serde_json::json!(["Cargo.lock"])),
        "{entry}"
    );

    pin_crap(&fixture, "0.9.0");
    let (code, entry, text) = honesty(&fixture);
    assert_eq!(code, Some(1), "an untracked rust-tops.lock passed: {text}");
    assert_eq!(
        entry.get("case"),
        Some(&serde_json::json!("LockDrift")),
        "{entry}"
    );
    assert_eq!(
        entry.get("read"),
        Some(&serde_json::json!(["Cargo.lock", "rust-tops.lock"])),
        "{entry}"
    );
    assert!(text.contains("laws: refused lock_honesty"), "{text}");

    git(&fixture, &fixture.repo, &["add", "rust-tops.lock"]);
    git(
        &fixture,
        &fixture.repo,
        &["commit", "-q", "-m", "pin tools"],
    );
    let (code, entry, text) = honesty(&fixture);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(
        entry.get("case"),
        Some(&serde_json::json!("LockHonest")),
        "{entry}"
    );

    pin_crap(&fixture, "0.9.1");
    let (code, entry, text) = honesty(&fixture);
    assert_eq!(code, Some(1), "an edited rust-tops.lock passed: {text}");
    assert_eq!(
        entry.get("case"),
        Some(&serde_json::json!("LockDrift")),
        "{entry}"
    );
}

fn write_workflow(fixture: &Fixture, workflow: &str) {
    fs::write(
        fixture.repo.join(".github/workflows/rust-tops.yml"),
        workflow,
    )
    .expect("write workflow");
}

/// The cases every checked gate-aware law must have when a workflow is sound.
#[expect(
    clippy::too_many_lines,
    reason = "one assertion helper checks all 53 law rows and the gate-aware verdicts together"
)]
fn assert_all_53_laws_pass(cases: &serde_json::Value, text: &str) {
    let laws = cases
        .get("laws")
        .and_then(serde_json::Value::as_array)
        .expect("laws");
    assert_eq!(laws.len(), 53, "the law table must hold all 53 rows");
    assert_eq!(
        cases.get("passed"),
        Some(&serde_json::json!(true)),
        "{cases}"
    );
    let checked = laws
        .iter()
        .filter(|law| law.get("status").and_then(serde_json::Value::as_str) == Some("checked"))
        .count();
    assert_eq!(laws_evaluated(text), (checked, 53), "{text}");
    assert!(checked > 0, "no law was checked: {cases}");
    for law in laws {
        if law.get("status").and_then(serde_json::Value::as_str) == Some("checked") {
            assert!(
                matches!(
                    law.get("verdict").and_then(serde_json::Value::as_str),
                    Some("Allow" | "Ack")
                ),
                "{law}"
            );
        }
    }
    for (name, case) in [
        ("ci_matrix_matches_class", "ClassJobPresent"),
        ("fmt_is_tier0", "FmtTier0"),
        ("msrv_enforced", "MsrvJobPresent"),
        ("clippy_toolchain_pinned", "ClippyPinned"),
        ("coverage_features_match_workspace", "CoverageMatch"),
        ("artifact_check_is_its_own_step", "ArtifactOwnStep"),
        ("drop_in_is_a_floor_not_a_ceiling", "DropInFloor"),
    ] {
        let entry = law(cases, name);
        assert_eq!(
            entry.get("case"),
            Some(&serde_json::json!(case)),
            "{name}: {entry}"
        );
        assert_eq!(
            entry.get("verdict"),
            Some(&serde_json::json!("Allow")),
            "{name}: {entry}"
        );
    }
}

const LEGACY_SIX_JOB_WORKFLOW: &str = r#"name: rust-tops
on:
  pull_request:
jobs:
  fmt-clippy-deny:
    runs-on: ubuntu-latest
    steps:
      - id: toolchain
        run: echo "channel=1.99.1" >> "$GITHUB_OUTPUT"
      - uses: dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8
        with:
          toolchain: 1.99.1
      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets --all-features -- -D warnings
      - run: cargo deny check
  nextest:
    runs-on: ubuntu-latest
    steps:
      - run: cargo nextest run --workspace --all-features --profile ci
      - run: cargo test --doc --workspace --all-features
  msrv:
    runs-on: ubuntu-latest
    steps:
      - uses: dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8
        with:
          toolchain: 1.99.1
      - run: cargo check --workspace --all-features --locked
  feature-matrix:
    runs-on: ubuntu-latest
    steps:
      - run: cargo check -p fixture --no-default-features --locked
  coverage-crap:
    runs-on: ubuntu-latest
    steps:
      - run: |
          mkdir -p target/coverage
          cargo llvm-cov nextest --workspace --all-features \
            --lcov --output-path target/coverage/lcov.info
          test -s target/coverage/lcov.info
      - run: |
          cargo crap --lcov target/coverage/lcov.info --format json --output target/crap.json
          test -s target/crap.json
  tops-gate:
    runs-on: ubuntu-latest
    steps:
      - run: cargo tops gate --max-tier 1 --base "origin/${{ github.base_ref || github.event.repository.default_branch }}"
"#;

const MULTI_MEMBER_WORKFLOW: &str = r#"name: rust-tops
on:
  pull_request:
jobs:
  msrv:
    runs-on: ubuntu-latest
    steps:
      - uses: dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8
        with:
          toolchain: 1.99.1
      - run: cargo check --workspace --all-features --locked
  tops-gate-member:
    strategy:
      fail-fast: false
      matrix:
        member: ["crates/a", "crates/b"]
    runs-on: ubuntu-latest
    steps:
      - run: cargo tops lock --verify --max-tier 1 --path "${{ matrix.member }}"
      - run: cargo tops gate --max-tier 1 --path "${{ matrix.member }}" --base "origin/${{ github.base_ref || github.event.repository.default_branch }}"
      - run: cargo tops baseline --check --path "${{ matrix.member }}" --base "origin/${{ github.base_ref || github.event.repository.default_branch }}"
  tops-gate:
    needs: [tops-gate-member]
    if: always()
    runs-on: ubuntu-latest
    steps:
      - env:
          MEMBER_RESULT: ${{ needs.tops-gate-member.result }}
        run: |
          if [ "${MEMBER_RESULT}" != "success" ]; then
            echo "tops-gate-member result: ${MEMBER_RESULT}" >&2
            exit 1
          fi
"#;

#[test]
fn two_job_multi_member_and_legacy_workflows_pass_all_53_laws() {
    let new_two_job = include_str!("../templates/drop-in/rust-tops.yml");
    for (name, workflow) in [
        ("laws-53-two-job", new_two_job),
        ("laws-53-multi", MULTI_MEMBER_WORKFLOW),
        ("laws-53-legacy", LEGACY_SIX_JOB_WORKFLOW),
    ] {
        let fixture = fixture_with(name, &["static-lint", "laws"]);
        write_workflow(&fixture, workflow);
        adopt(&fixture, Origin::None);
        let (out, text) = gate(&fixture, stub_path(&fixture.bin));
        assert_eq!(out.status.code(), Some(0), "{name}: {text}");
        assert_all_53_laws_pass(&cases_json(&fixture), &text);
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one test carries the coverage, artifact, msrv, and floor cheat workflows and their refusals"
)]
fn cheating_workflows_still_refuse_the_gate_aware_laws() {
    let coverage_disagree = r#"name: cheat
on: pull_request
jobs:
  msrv:
    runs-on: ubuntu-latest
    steps:
      - run: cargo check
  tops-gate:
    runs-on: ubuntu-latest
    steps:
      - run: cargo tops gate --max-tier 1
  coverage:
    runs-on: ubuntu-latest
    steps:
      - run: cargo llvm-cov nextest --lcov
  tests:
    runs-on: ubuntu-latest
    steps:
      - run: cargo nextest run --workspace --all-features
"#;
    let chained = r#"name: cheat
on: pull_request
jobs:
  msrv:
    runs-on: ubuntu-latest
    steps:
      - run: cargo check
  tops-gate:
    runs-on: ubuntu-latest
    steps:
      - run: cargo tops gate --max-tier 1
      - run: cargo llvm-cov nextest --workspace --all-features --lcov --output-path target/coverage/lcov.info && test -s target/coverage/lcov.info
"#;
    let no_msrv = r#"name: cheat
on: pull_request
jobs:
  tops-gate:
    runs-on: ubuntu-latest
    steps:
      - run: cargo tops gate --max-tier 1
"#;
    for (name, workflow, wanted, case) in [
        (
            "cheat-coverage",
            coverage_disagree,
            "coverage_features_match_workspace",
            "CoverageNarrow",
        ),
        (
            "cheat-artifact",
            chained,
            "artifact_check_is_its_own_step",
            "ArtifactFolded",
        ),
        ("cheat-msrv", no_msrv, "msrv_enforced", "MsrvJobMissing"),
        (
            "cheat-floor",
            no_msrv,
            "drop_in_is_a_floor_not_a_ceiling",
            "DropInCeiling",
        ),
    ] {
        let fixture = fixture_with(name, &["static-lint", "laws"]);
        write_workflow(&fixture, workflow);
        adopt(&fixture, Origin::None);
        let (out, text) = gate(&fixture, stub_path(&fixture.bin));
        assert_eq!(out.status.code(), Some(1), "{name}: {text}");
        let cases = cases_json(&fixture);
        assert_eq!(
            cases
                .get("laws")
                .and_then(serde_json::Value::as_array)
                .map(Vec::len),
            Some(53),
            "{name}: {cases}"
        );
        let entry = law(&cases, wanted);
        assert_eq!(entry["verdict"], "Refuse", "{name}: {entry}");
        assert_eq!(entry["case"], case, "{name}: {entry}");
        assert!(
            refused_laws(&cases).iter().any(|law| law == wanted),
            "{name}: {cases}"
        );
    }
}

/// An adopter's committed repo, judged with nothing but cargo-tops: the
/// refusing law fails the gate, and every checked law has a verdict.
#[test]
fn a_committed_adopter_is_refused_with_no_judge_to_install() {
    let refused = fixture("real-refuse");
    unpin_toolchain(&refused);
    adopt(&refused, Origin::None);
    let (out, text) = gate(&refused, stub_path(&refused.bin));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains(
            "laws: refused msrv_enforced, clippy_toolchain_pinned, drop_in_is_a_floor_not_a_ceiling"
        ),
        "{text}"
    );
    let cases = cases_json(&refused);
    assert_eq!(
        refused_laws(&cases),
        [
            "msrv_enforced",
            "clippy_toolchain_pinned",
            "drop_in_is_a_floor_not_a_ceiling",
        ]
    );
    assert_eq!(law(&cases, "clippy_toolchain_pinned")["verdict"], "Refuse");
}

#[test]
fn workflow_baseline_verdict_follows_shell_arguments() {
    let fixture = fixture("baseline-arguments");
    adopt(&fixture, Origin::None);
    for (args, case, verdict, code) in [
        ("", "BaselineGreen", "Allow", 0),
        ("--baseline skip", "BaselineSkip", "Refuse", 1),
        ("--baseline=skip", "BaselineSkip", "Refuse", 1),
        (r#"--baseline "skip""#, "BaselineSkip", "Refuse", 1),
        ("--baseline='skip'", "BaselineSkip", "Refuse", 1),
        ("--baseline \"sk\"\"ip\"", "BaselineSkip", "Refuse", 1),
        ("# never use --baseline skip", "BaselineGreen", "Allow", 0),
        (r"--in-diff d \# not a comment", "BaselineGreen", "Allow", 0),
    ] {
        let workflow = format!(
            "on: push\njobs:\n  mutation:\n    runs-on: ubuntu-latest\n    steps:\n      - run: |\n          cargo mutants {args}\n"
        );
        fs::write(fixture.repo.join(".github/workflows/mutate.yml"), workflow)
            .expect("write mutation workflow");
        let (out, text) = gate(&fixture, stub_path(&fixture.bin));
        let cases = cases_json(&fixture);
        let report = report_json(&fixture);
        expect_laws_match_cases(&cases, &report);
        let row = law(&cases, "baseline_green_before_mutants");
        assert_eq!(row["case"], case, "{args}: {row}");
        assert_eq!(row["verdict"], verdict, "{args}: {row}");
        assert_eq!(
            report.pointer("/exit_code"),
            Some(&serde_json::json!(code)),
            "{args}: {report}"
        );
        assert_eq!(out.status.code(), Some(code), "{args}: {text}");
    }
}

#[test]
fn workflow_baseline_opaque_expansion_is_not_evaluated() {
    let fixture = fixture("baseline-opaque");
    adopt(&fixture, Origin::None);
    for args in [
        r#"$ARGS"#,
        r#"--baseline "$MODE""#,
        "--baseline=$(echo skip)",
    ] {
        let workflow = format!(
            "on: push\njobs:\n  mutation:\n    runs-on: ubuntu-latest\n    steps:\n      - run: |\n          cargo mutants {args}\n"
        );
        fs::write(fixture.repo.join(".github/workflows/mutate.yml"), workflow)
            .expect("write mutation workflow");
        let (out, text) = gate(&fixture, stub_path(&fixture.bin));
        let cases = cases_json(&fixture);
        let report = report_json(&fixture);
        expect_laws_match_cases(&cases, &report);
        let row = law(&cases, "baseline_green_before_mutants");
        assert_eq!(row["status"], "not-evaluated", "{args}: {row}");
        assert_eq!(row["reason_code"], "run_dependent", "{args}: {row}");
        assert_eq!(
            report.pointer("/exit_code"),
            Some(&serde_json::json!(0)),
            "{args}: {report}"
        );
        assert_eq!(out.status.code(), Some(0), "{args}: {text}");
    }
}
