//! `cargo tops gate --only <layer>`: fail-closed selection, normalized
//! protocol order, scoped reports, and `laws` judged in-process.
//!
//! Cargo and its plugins are stubs. Every report is validated against
//! `schema/gate-report.schema.json`.
#[path = "support/lints.rs"]
mod lints;
mod support;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
pub(crate) use support::scratch;

use serde_json::{json, Value};

#[path = "../src/schema.rs"]
mod schema;

mod profiles {
    pub(crate) const SCHEMA_JSON: &str = include_str!("../templates/rust-tops.schema.json");
}

const REPORT_SCHEMA: &str = include_str!("../../../schema/gate-report.schema.json");

/// Answers every pinned `--version`; writes one JSON artifact for
/// `--output-path` / `--output`, holding a fully covered `src/lib.rs` and an
/// empty CRAP entries list, and nextest JUnit evidence for `property` and
/// `acceptance`. Logs every argv to `$CARGO_STUB_LOG`.
const CARGO_STUB: &str = r#"#!/bin/sh
if [ -n "${CARGO_STUB_LOG:-}" ]; then
  printf '%s\n' "$*" >> "$CARGO_STUB_LOG"
fi
case "$1 $2" in
  "nextest --version") echo "cargo-nextest 0.9.145 (stub)"; exit 0 ;;
  "llvm-cov --version") echo "cargo-llvm-cov 0.9.1"; exit 0 ;;
  "mutants --version") echo "cargo-mutants 27.1.0"; exit 0 ;;
  "crap --version") echo "cargo-crap 0.9.0"; exit 0 ;;
  "deny --version") echo "cargo-deny 0.18.9"; exit 0 ;;
  "clippy --version") echo "clippy 0.1.99 (stub)"; exit 0 ;;
  "fmt --version") echo "rustfmt 1.10.0-stable (stub)"; exit 0 ;;
esac
prev=
for arg in "$@"; do
  case $prev in
    --output-path | --output)
      mkdir -p "$(dirname "$arg")"
      if [ "$(basename "$arg")" = lcov.info ]; then
        printf 'SF:src/lib.rs\nDA:1,1\nend_of_record\n' > "$arg"
      else
        printf '%s\n' '{"data":[{"files":[{"filename":"src/lib.rs","summary":{"lines":{"count":1,"covered":1},"regions":{"count":1,"covered":1}}}]}],"entries":[]}' > "$arg"
      fi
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

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
    home: PathBuf,
    _scratch: support::scratch::Scratch,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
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

fn init_repo(name: &str, extra: &[&str]) -> Fixture {
    let scratch =
        support::scratch::Scratch::temp(&format!("cargo-tops-only-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let fixture = Fixture {
        repo: root.join("repo"),
        bin: root.join("bin"),
        home: root.join("home"),
        root,
        _scratch: scratch,
    };
    fs::create_dir_all(&fixture.bin).expect("mkdir bin");
    fs::create_dir_all(&fixture.home).expect("mkdir home");
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([
            "init",
            "--class",
            "library-core",
            "--name",
            "fixture",
            "--path",
        ])
        .arg(&fixture.repo)
        .args(extra)
        .output()
        .expect("spawn cargo-tops init");
    assert!(
        out.status.success(),
        "init: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write Cargo.toml");
    install_stubs(&fixture);
    fixture
}

fn install_stubs(fixture: &Fixture) {
    stub(&fixture.bin, "cargo", CARGO_STUB);
    support::stub_rustc(&fixture.bin);
    for plugin in PLUGINS {
        stub(&fixture.bin, plugin, "#!/bin/sh\nexit 0\n");
    }
    fs::write(
        fixture.repo.join("rust-tops-baseline.json"),
        "{\n  \"version\": 2,\n  \"crate\": \"fixture\",\n  \"functions\": {}\n}\n",
    )
    .expect("write empty baseline");
}

fn fixture_with(name: &str, keep: &[&str]) -> Fixture {
    let fixture = init_repo(name, &[]);
    edit_yaml(&fixture, |doc| {
        let layers = doc
            .pointer_mut("/layers")
            .and_then(Value::as_array_mut)
            .expect("layers");
        for layer in layers {
            let id = layer
                .get("id")
                .and_then(Value::as_str)
                .expect("layer id")
                .to_string();
            let required = id == "security-advisory" || id == "property";
            if let Some(map) = layer.as_object_mut() {
                let on = required || keep.contains(&id.as_str());
                map.insert("enabled".into(), Value::Bool(on));
            }
        }
    });
    fixture
}

fn laws_fixture(name: &str) -> Fixture {
    init_repo(name, &["--laws"])
}

fn edit_yaml(fixture: &Fixture, edit: impl FnOnce(&mut Value)) {
    let path = fixture.repo.join("rust-tops.yaml");
    let mut doc: Value =
        serde_saphyr::from_str(&fs::read_to_string(&path).expect("read yaml")).expect("yaml");
    edit(&mut doc);
    fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write yaml");
}

fn path(fixture: &Fixture) -> std::ffi::OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(fixture.bin.clone()).chain(std::env::split_paths(&inherited));
    std::env::join_paths(dirs).expect("PATH")
}

fn gate(fixture: &Fixture, args: &[&str]) -> (Output, String) {
    lints::write_strict_table(&fixture.repo);
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate", "--path"])
        .arg(&fixture.repo)
        .args(args)
        .env("PATH", path(fixture))
        .env("HOME", &fixture.home)
        .env("CARGO_STUB_LOG", fixture.root.join("cargo.log"))
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CI")
        .output()
        .expect("spawn cargo-tops gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

fn report(fixture: &Fixture) -> Value {
    let raw =
        fs::read_to_string(fixture.repo.join("target/rust-tops/report.json")).expect("report");
    let doc: Value = serde_json::from_str(&raw).expect("json");
    let schema: Value = serde_json::from_str(REPORT_SCHEMA).expect("schema");
    let errors = schema::validate(&schema, &doc);
    assert!(
        errors.is_empty(),
        "report.json breaks the schema: {errors:?}\n{raw}"
    );
    doc
}

fn at<'v>(value: &'v Value, pointer: &str) -> &'v Value {
    static NULL: Value = Value::Null;
    value.pointer(pointer).unwrap_or(&NULL)
}

fn layer<'v>(report: &'v Value, id: &str) -> &'v Value {
    at(report, "/layers")
        .as_array()
        .and_then(|layers| {
            layers
                .iter()
                .find(|row| at(row, "/id").as_str() == Some(id))
        })
        .unwrap_or_else(|| at(report, "/missing-layer"))
}

fn cargo_log(fixture: &Fixture) -> String {
    fs::read_to_string(fixture.root.join("cargo.log")).unwrap_or_default()
}

fn assert_config_only(fixture: &Fixture, text: &str, only: &[&str]) {
    let doc = report(fixture);
    assert_eq!(at(&doc, "/kind"), "config-invalid", "{doc}");
    assert_eq!(at(&doc, "/exit_code"), &json!(2), "{doc}");
    assert_eq!(at(&doc, "/only"), &json!(only), "{doc}");
    for row in at(&doc, "/layers").as_array().expect("layers") {
        assert!(
            matches!(
                at(row, "/verdict").as_str(),
                Some("not-run" | "not-evaluated")
            ),
            "{doc}"
        );
    }
    assert!(!text.contains("==> ["), "nothing ran: {text}");
}

#[test]
fn unknown_only_layer_exits_2_and_report_carries_only() {
    let fixture = fixture_with("unknown", &["unit"]);
    let (out, text) = gate(&fixture, &["--only", "bogus"]);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("unknown layer `bogus` in --only"), "{text}");
    assert!(text.contains("static-lint"), "available ids: {text}");
    assert_config_only(&fixture, &text, &["bogus"]);
}

#[test]
fn disabled_only_layer_exits_2_naming_it_disabled() {
    let fixture = fixture_with("disabled", &[]);
    let (out, text) = gate(&fixture, &["--only", "static-lint"]);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("layer `static-lint` is disabled"), "{text}");
    assert_config_only(&fixture, &text, &["static-lint"]);
}

#[test]
fn above_tier_only_layer_exits_2_naming_tier_and_max_tier() {
    let fixture = fixture_with("above", &["formal-kani"]);
    let (out, text) = gate(&fixture, &["--only", "formal-kani", "--max-tier", "1"]);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(
        text.contains("layer `formal-kani` is at tier 4, above --max-tier 1"),
        "{text}"
    );
    assert_config_only(&fixture, &text, &["formal-kani"]);
}

#[test]
fn crap_only_without_coverage_exits_2() {
    let fixture = fixture_with("crap-alone", &["crap"]);
    let (out, text) = gate(&fixture, &["--only", "crap"]);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(
        text.contains("crap reads lcov.info from coverage; include coverage or run without --only"),
        "{text}"
    );
    assert_config_only(&fixture, &text, &["crap"]);
}

#[test]
fn coverage_and_crap_only_passes_normalized_and_marks_unselected() {
    let fixture = fixture_with("cov-crap", &["coverage", "crap"]);
    let (out, text) = gate(&fixture, &["--only", "crap,coverage", "--only", "coverage"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("only (--only): coverage, crap"), "{text}");
    let doc = report(&fixture);
    assert_eq!(at(&doc, "/only"), &json!(["coverage", "crap"]), "{doc}");
    for id in ["coverage", "crap"] {
        assert_eq!(at(layer(&doc, id), "/verdict"), "pass", "{id}: {doc}");
    }
    for id in ["property", "security-advisory"] {
        let row = layer(&doc, id);
        assert_eq!(at(row, "/verdict"), "not-run", "{id}: {doc}");
        assert_eq!(at(row, "/detail"), "not selected by --only", "{id}: {doc}");
    }
    let log = cargo_log(&fixture);
    assert!(log.contains("llvm-cov nextest"), "{log}");
    assert!(!log.contains("crap --lcov"), "{log}");
    assert!(!log.contains("deny check"), "{log}");
}

#[test]
fn full_gate_report_omits_only() {
    let fixture = fixture_with("full", &["coverage", "crap"]);
    let (out, text) = gate(&fixture, &[]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let doc = report(&fixture);
    assert!(doc.get("only").is_none(), "{doc}");
    assert!(!text.contains("only (--only):"), "{text}");
}

#[test]
fn only_unit_runs_nextest_directly_without_coverage() {
    let fixture = fixture_with("unit-only", &["unit"]);
    let (out, text) = gate(&fixture, &["--only", "unit"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let doc = report(&fixture);
    assert_eq!(at(&doc, "/only"), &json!(["unit"]), "{doc}");
    assert_eq!(at(layer(&doc, "unit"), "/verdict"), "pass", "{doc}");
    let log = cargo_log(&fixture);
    assert!(log.contains("nextest run --workspace"), "{log}");
    assert!(!log.contains("llvm-cov"), "{log}");
    assert!(text.contains("1 of 1 enabled layer(s)"), "{text}");
}

#[test]
fn only_dry_run_lists_commands_and_keeps_only() {
    let fixture = fixture_with("dry-only", &["unit", "coverage"]);
    let (out, text) = gate(&fixture, &["--only", "coverage", "--dry-run"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let doc = report(&fixture);
    assert_eq!(at(&doc, "/dry_run"), &json!(true), "{doc}");
    assert_eq!(at(&doc, "/only"), &json!(["coverage"]), "{doc}");
    assert_eq!(at(layer(&doc, "coverage"), "/verdict"), "not-run", "{doc}");
    assert_eq!(
        at(layer(&doc, "unit"), "/detail"),
        "not selected by --only",
        "{doc}"
    );
    assert!(
        !cargo_log(&fixture).contains("llvm-cov nextest"),
        "{}",
        cargo_log(&fixture)
    );
}

#[test]
fn only_laws_judges_in_process_and_scopes_the_count() {
    let fixture = laws_fixture("laws-only");
    // `lock_honesty` reads the committed tree; commit the generated repo.
    adopt(&fixture);
    let (out, text) = gate(&fixture, &["--only", "laws"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let doc = report(&fixture);
    assert_eq!(at(&doc, "/only"), &json!(["laws"]), "{doc}");
    assert_eq!(at(layer(&doc, "laws"), "/verdict"), "pass", "{doc}");
    assert_eq!(at(layer(&doc, "laws"), "/argv"), &json!([]), "{doc}");
    assert_eq!(at(&doc, "/laws_total"), &json!(53), "{doc}");
    assert!(
        text.contains("count: 0 command(s) ran; 1 of 1 enabled layer(s) at tier <= 1 ran one; laws judged in-process, no command"),
        "{text}"
    );
    assert!(!text.contains("none ran for"), "{text}");
    assert!(doc.get("only").is_some(), "{doc}");
}

fn adopt(fixture: &Fixture) {
    fs::write(
        fixture.repo.join("Cargo.lock"),
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.lock");
    fs::create_dir_all(fixture.repo.join("src")).expect("mkdir src");
    fs::write(
        fixture.repo.join("src/lib.rs"),
        "pub fn one() -> u8 {\n    1\n}\n",
    )
    .expect("write lib.rs");
    fs::write(fixture.repo.join(".gitignore"), "/target\n").expect("write .gitignore");
    git(fixture, &["init", "-q", "-b", "main"]);
    git(fixture, &["add", "-A"]);
    git(fixture, &["commit", "-q", "-m", "adopt rust-tops"]);
}

fn git(fixture: &Fixture, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(&fixture.repo)
        .env("HOME", &fixture.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
