//! `cargo tops gate` writes `<target>/rust-tops/report.json` on every run and
//! exits 0 (pass), 1 (the gate ran and failed, a dry run included), 2 (the
//! config is invalid) or 3 (the environment). Where more than one applies, 2
//! wins over 3 and 3 over 1.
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

/// The validator `cargo tops check` uses, and the schema it reads.
#[path = "../src/schema.rs"]
mod schema;

mod profiles {
    pub(crate) const SCHEMA_JSON: &str = include_str!("../templates/rust-tops.schema.json");
}

/// A member of `value` by JSON pointer; `Null` when it is not there, so the
/// assertion that reads it fails with the report in its message.
fn at<'v>(value: &'v Value, pointer: &str) -> &'v Value {
    static NULL: Value = Value::Null;
    value.pointer(pointer).unwrap_or(&NULL)
}

const REPORT_SCHEMA: &str = include_str!("../../../schema/gate-report.schema.json");

/// Fails for an argv that matches `$CARGO_STUB_FAIL`; answers every
/// `--version` ask; passes everything else.
const CARGO_STUB: &str = r#"#!/bin/sh
if [ -n "${CARGO_STUB_LOG:-}" ]; then echo "$*" >> "$CARGO_STUB_LOG"; fi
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
case "$*" in *--version) echo "stub-tool 1.2.3"; exit 0 ;; esac
if [ "$1" = "mutants" ]; then
  echo ' INFO No mutants to filter' >&2
fi
if [ -n "${CARGO_STUB_FAIL:-}" ]; then
  case "$*" in *"$CARGO_STUB_FAIL"*) exit 1 ;; esac
fi
exit 0
"#;

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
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

/// A library-core instance named `fixture` with only `static-lint` on: three
/// commands, `fmt`, `clippy` and `deny`.
fn unique_root(name: &str) -> support::scratch::Scratch {
    support::scratch::Scratch::temp(&format!("cargo-tops-report-{name}")).expect("scratch")
}

fn fixture(name: &str) -> Fixture {
    let scratch = unique_root(name);
    let root = scratch.0.clone();
    let fixture = Fixture {
        repo: root.join("repo"),
        bin: root.join("bin"),
        root,
        _scratch: scratch,
    };
    fs::create_dir_all(&fixture.bin).expect("mkdir");
    let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([
            "init",
            "--class",
            "library-core",
            "--name",
            "fixture",
            "--path",
        ])
        .arg(&fixture.repo)
        .output()
        .expect("spawn init");
    assert!(init.status.success(), "init failed");
    // `cargo metadata` is asked about a project with a manifest.
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.toml");
    stub(&fixture.bin, "cargo", CARGO_STUB);
    support::stub_rustc(&fixture.bin);
    stub(&fixture.bin, "cargo-deny", "#!/bin/sh\nexit 0\n");
    stub(&fixture.bin, "cargo-nextest", "#!/bin/sh\nexit 0\n");
    edit(&fixture, |doc| {
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            let on = stays_on(layer);
            set(layer, "enabled", Value::Bool(on));
        }
    });
    fixture
}

/// Whether the fixture leaves a layer on: `static-lint`, plus the layers
/// protocol 1.3.0 requires of a library-core instance.
fn stays_on(layer: &Value) -> bool {
    matches!(
        layer.get("id").and_then(Value::as_str),
        Some("static-lint" | "security-advisory" | "property")
    )
}

/// Sets `key` in an object.
fn set(doc: &mut Value, key: &str, value: Value) {
    doc.as_object_mut()
        .expect("an object")
        .insert(key.to_string(), value);
}

fn edit(fixture: &Fixture, change: impl FnOnce(&mut Value)) {
    let path = fixture.repo.join("rust-tops.yaml");
    let mut doc: Value =
        serde_saphyr::from_str(&fs::read_to_string(&path).expect("read")).expect("yaml");
    change(&mut doc);
    fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write yaml");
}

/// The stubs, then the system directories for `sh` and the rest. No
/// `cargo-deny` is there unless a stub put it first.
fn path(fixture: &Fixture) -> std::ffi::OsString {
    std::env::join_paths([
        fixture.bin.as_path(),
        Path::new("/usr/bin"),
        Path::new("/bin"),
    ])
    .expect("PATH")
}

fn gate(fixture: &Fixture, args: &[&str], fail: Option<&str>) -> (Output, String) {
    if !args.contains(&"init") {
        lints::write_strict_table(&fixture.repo);
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.arg("gate")
        .args(args)
        .arg("--path")
        .arg(&fixture.repo)
        .env("PATH", path(fixture))
        .env("CARGO_STUB_LOG", fixture.root.join("cargo.log"))
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_STUB_FAIL");
    if let Some(pattern) = fail {
        cmd.env("CARGO_STUB_FAIL", pattern);
    }
    let out = cmd.output().expect("spawn cargo-tops gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

/// `cargo-tops-*` entries directly under `dir`.
fn cargo_tops_entries(dir: &Path) -> usize {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("cargo-tops")
                })
                .count()
        })
        .unwrap_or(0)
}

fn gate_under_tmpdir(fixture: &Fixture, tmpdir: &Path, fail: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.arg("gate")
        .arg("--path")
        .arg(&fixture.repo)
        .env("PATH", path(fixture))
        .env("CARGO_STUB_LOG", fixture.root.join("cargo.log"))
        .env("TMPDIR", tmpdir)
        .env_remove("CARGO_TOPS_TEST_TMPDIR")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CI");
    if let Some(pattern) = fail {
        cmd.env("CARGO_STUB_FAIL", pattern);
    } else {
        cmd.env_remove("CARGO_STUB_FAIL");
    }
    cmd.output().expect("spawn cargo-tops gate")
}

fn assert_test_tmpdir_removed(seen: &Path, outer: &Path, repo: &Path) {
    let recorded = fs::read_to_string(seen).expect("a step recorded the test tmpdir");
    let parent = Path::new(&recorded);
    assert!(
        parent.starts_with(outer),
        "{recorded} is not under {}",
        outer.display()
    );
    assert!(
        !parent.join("killed-child/leftover/file").exists(),
        "the killed child's fixture is gone: {recorded}"
    );
    assert!(!parent.exists(), "the test tmpdir is removed: {recorded}");
    assert_eq!(
        cargo_tops_entries(outer),
        0,
        "no fixture in the gate's TMPDIR"
    );
    let art = repo.join("target/rust-tops");
    let residue = fs::read_dir(&art)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("tmp-"))
                .count()
        })
        .unwrap_or(0);
    assert_eq!(residue, 0, "no per-run gate tmp dir remains");
}

#[test]
fn a_killed_test_child_leaves_no_fixture_in_the_test_tmpdir() {
    let fixture = fixture("killed");
    let outer = support::scratch::Scratch::temp("gate-outer").expect("scratch");
    let seen = fixture.root.join("test-tmpdir-seen");
    let body = CARGO_STUB.replace(
        "if [ -n \"${CARGO_STUB_LOG:-}\" ]; then echo \"$*\" >> \"$CARGO_STUB_LOG\"; fi\n",
        &format!(
            "if [ -n \"${{CARGO_STUB_LOG:-}}\" ]; then echo \"$*\" >> \"$CARGO_STUB_LOG\"; fi\nif [ -n \"${{CARGO_TOPS_TEST_TMPDIR:-}}\" ]; then\n  printf '%s' \"$CARGO_TOPS_TEST_TMPDIR\" > {}\n  mkdir -p \"$CARGO_TOPS_TEST_TMPDIR/killed-child/leftover\"\n  : > \"$CARGO_TOPS_TEST_TMPDIR/killed-child/leftover/file\"\nfi\n",
            seen.display()
        ),
    );
    stub(&fixture.bin, "cargo", &body);
    lints::write_strict_table(&fixture.repo);

    for (fail, want) in [(None, 0), (Some("deny check"), 1)] {
        let out = gate_under_tmpdir(&fixture, &outer, fail);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.code(), Some(want), "{text}");
        assert_test_tmpdir_removed(&seen, &outer, &fixture.repo);
    }
}

#[test]
fn every_gate_step_sees_a_per_run_tmpdir_that_is_removed() {
    let fixture = fixture("tmpdir");
    let seen = fixture.root.join("tmpdir-seen");
    let body = CARGO_STUB.replace(
        "if [ -n \"${CARGO_STUB_LOG:-}\" ]; then echo \"$*\" >> \"$CARGO_STUB_LOG\"; fi\n",
        &format!(
            "if [ -n \"${{CARGO_STUB_LOG:-}}\" ]; then echo \"$*\" >> \"$CARGO_STUB_LOG\"; fi\nprintf '%s' \"${{TMPDIR:-}}\" > {}\n",
            seen.display()
        ),
    );
    stub(&fixture.bin, "cargo", &body);

    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let recorded = fs::read_to_string(&seen).expect("a step recorded TMPDIR");
    let prefix = fixture.repo.join("target/rust-tops/tmp-");
    assert!(
        recorded.starts_with(&prefix.display().to_string()),
        "{recorded} is not under {}",
        prefix.display()
    );
    assert!(
        !Path::new(&recorded).exists(),
        "the per-run TMPDIR is removed on return: {recorded}"
    );

    let (out, text) = gate(&fixture, &[], Some("deny check"));
    assert_eq!(out.status.code(), Some(1), "{text}");
    let recorded = fs::read_to_string(&seen).expect("a step recorded TMPDIR");
    assert!(
        !Path::new(&recorded).exists(),
        "the per-run TMPDIR is removed after a failure too: {recorded}"
    );
}

fn report_path(fixture: &Fixture) -> PathBuf {
    fixture.repo.join("target/rust-tops/report.json")
}

/// The report the last gate wrote, checked against the schema.
fn report(fixture: &Fixture) -> Value {
    let raw = fs::read_to_string(report_path(fixture)).expect("report.json was written");
    let doc: Value = serde_json::from_str(&raw).expect("report.json is JSON");
    let schema: Value = serde_json::from_str(REPORT_SCHEMA).expect("schema is JSON");
    let errors = schema::validate(&schema, &doc);
    assert!(
        errors.is_empty(),
        "report.json breaks the schema: {errors:?}\n{raw}"
    );
    doc
}

fn layer<'v>(report: &'v Value, id: &str) -> &'v Value {
    at(report, "/layers")
        .as_array()
        .and_then(|layers| layers.iter().find(|row| at(row, "/id") == id))
        .unwrap_or_else(|| at(report, "/missing"))
}

/// What every report holds, whatever the run.
fn expect_consistent(report: &Value, code: i64) {
    assert_eq!(at(report, "/exit_code"), &json!(code), "{report}");
    assert_eq!(at(report, "/ok"), &json!(code == 0), "{report}");
    assert_eq!(
        at(report, "/problems")
            .as_array()
            .is_some_and(Vec::is_empty),
        code == 0,
        "{report}"
    );
    for row in at(report, "/layers").as_array().expect("layers") {
        let seconds = at(row, "/seconds").as_f64().expect("seconds is a number");
        assert!(seconds >= 0.0, "{row}");
    }
}

#[test]
fn a_pass_exits_0_and_the_report_says_so() {
    let fixture = fixture("pass");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 0);
    assert_eq!(at(&report, "/kind"), "pass");
    assert_eq!(at(&report, "/crate"), "fixture");
    assert_eq!(at(&report, "/max_tier"), 1);
    assert_eq!(at(&report, "/dry_run"), false);
    assert_eq!(at(&report, "/laws"), &json!([]), "laws are off");
    let lint = layer(&report, "static-lint");
    assert_eq!(at(lint, "/verdict"), "pass");
    assert_eq!(
        at(lint, "/argv").as_array().map(Vec::len),
        Some(6),
        "{lint}"
    );
    // The pinned tools are asked first: the toolchain, then cargo-deny.
    assert_eq!(at(lint, "/argv/0"), &json!(["rustc", "--version"]));
    assert_eq!(at(lint, "/argv/1"), &json!(["cargo", "deny", "--version"]));
    assert_eq!(
        at(lint, "/argv/2"),
        &json!(["cargo", "fmt", "--all", "--", "--check"])
    );
    assert_eq!(
        at(lint, "/argv/3"),
        &json!(["cargo", "clippy", "--version"])
    );
    assert_eq!(
        at(lint, "/tool_version"),
        "rustfmt 1.10.0-stable (stub); clippy 0.1.99 (stub); cargo-deny 0.18.9"
    );
    assert!(at(&report, "/disabled")
        .as_array()
        .is_some_and(|d| !d.is_empty()));
}

#[test]
fn only_is_recorded_on_partial_reports_and_absent_on_full_ones() {
    let fixture = fixture("only-field");
    let (out, text) = gate(&fixture, &["--only", "static-lint", "--dry-run"], None);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(
        at(&report(&fixture), "/only"),
        &json!(["static-lint"]),
        "{text}"
    );
    let (out, text) = gate(&fixture, &["--dry-run"], None);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(report(&fixture).get("only").is_none(), "{text}");
}

#[test]
fn a_failed_command_exits_1_and_names_the_layer() {
    let fixture = fixture("fail");
    let (out, text) = gate(&fixture, &[], Some("clippy"));
    assert_eq!(out.status.code(), Some(1), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 1);
    assert_eq!(at(&report, "/kind"), "fail");
    assert_eq!(at(layer(&report, "static-lint"), "/verdict"), "fail");
    let problems = at(&report, "/problems").to_string();
    assert!(problems.contains("static-lint"), "{problems}");
}

#[test]
fn a_missing_tool_exits_3_and_the_layer_is_tool_missing() {
    let fixture = fixture("missing");
    fs::remove_file(fixture.bin.join("cargo-deny")).expect("remove stub");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(3), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 3);
    assert_eq!(at(&report, "/kind"), "environment");
    assert_eq!(
        at(layer(&report, "static-lint"), "/verdict"),
        "tool-missing"
    );
    assert!(
        at(&report, "/problems").to_string().contains("cargo-deny"),
        "{report}"
    );
}

#[test]
fn the_environment_outranks_a_failure_and_every_problem_is_listed() {
    let fixture = fixture("mixed");
    fs::remove_file(fixture.bin.join("cargo-deny")).expect("remove stub");
    let (out, text) = gate(&fixture, &[], Some("clippy"));
    assert_eq!(out.status.code(), Some(3), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 3);
    let problems = at(&report, "/problems").to_string();
    assert!(
        problems.contains("clippy"),
        "the failure is listed: {problems}"
    );
    assert!(
        problems.contains("cargo-deny"),
        "the missing tool is listed: {problems}"
    );
}

#[test]
fn a_dry_run_exits_1_and_writes_a_report_with_nothing_run() {
    let fixture = fixture("dry");
    let (out, text) = gate(&fixture, &["--dry-run"], None);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 1);
    assert_eq!(at(&report, "/dry_run"), true);
    let lint = layer(&report, "static-lint");
    assert_eq!(at(lint, "/verdict"), "not-run");
    assert_eq!(
        at(lint, "/argv").as_array().map(Vec::len),
        Some(6),
        "{lint}"
    );
    assert_eq!(at(lint, "/seconds").as_f64(), Some(0.0));
    assert!(
        at(lint, "/tool_version").is_null(),
        "nothing was asked: {lint}"
    );
}

#[test]
fn an_invalid_config_exits_2_and_still_writes_a_report() {
    let fixture = fixture("config");
    fs::write(fixture.repo.join("rust-tops.yaml"), "crate: [unclosed\n").expect("write");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(2), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 2);
    assert_eq!(at(&report, "/kind"), "config-invalid");
    assert!(
        at(&report, "/error")
            .as_str()
            .is_some_and(|e| e.contains("rust-tops.yaml")),
        "{report}"
    );
    assert_eq!(at(&report, "/layers"), &json!([]));
}

#[test]
fn a_config_that_fails_check_exits_2() {
    let fixture = fixture("check");
    edit(&fixture, |doc| {
        set(
            doc.get_mut("protocol").expect("protocol"),
            "id",
            json!("other"),
        );
    });
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(2), "{text}");
    expect_consistent(&report(&fixture), 2);
}

#[test]
fn no_enabled_layer_in_range_exits_2() {
    let fixture = fixture("no-layers");
    edit(&fixture, |doc| {
        for layer in doc
            .pointer_mut("/layers")
            .and_then(Value::as_array_mut)
            .expect("layers")
        {
            set(layer, "enabled", Value::Bool(false));
        }
    });
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(2), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 2);
    assert!(
        at(&report, "/error")
            .as_str()
            .is_some_and(|e| e.contains("every class requires the security-advisory layer")),
        "{report}"
    );
}

#[test]
fn a_stale_report_is_replaced_by_the_next_run() {
    let fixture = fixture("stale");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(at(&report(&fixture), "/ok"), &json!(true));
    let (out, text) = gate(&fixture, &[], Some("clippy"));
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(
        at(&report(&fixture), "/ok"),
        &json!(false),
        "the earlier pass is gone"
    );
    // A report that is not a report at all is replaced too.
    fs::write(report_path(&fixture), "{\"stale\": true}\n").expect("write");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(report(&fixture).get("stale").is_none());
}

#[test]
fn a_layer_above_the_max_tier_is_not_evaluated() {
    let fixture = fixture("above");
    edit(&fixture, |doc| {
        for layer in doc
            .pointer_mut("/layers")
            .and_then(Value::as_array_mut)
            .expect("layers")
        {
            if at(layer, "/id") == "formal-kani" {
                set(layer, "enabled", Value::Bool(true));
            }
        }
    });
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report = report(&fixture);
    let kani = layer(&report, "formal-kani");
    assert_eq!(at(kani, "/verdict"), "not-evaluated", "{kani}");
    assert_eq!(at(kani, "/argv"), &json!([]));
}

#[test]
fn help_names_the_four_exit_codes_and_the_report() {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate", "--help"])
        .output()
        .expect("spawn");
    let text = String::from_utf8_lossy(&out.stdout);
    for want in [
        "report.json",
        "0  pass",
        "1  the gate ran and failed",
        "2  the config is invalid",
        "3  the environment",
    ] {
        assert!(text.contains(want), "help lacks {want:?}: {text}");
    }
}

/// Turns `ids` on, in addition to what the fixture has on.
fn enable(fixture: &Fixture, ids: &[&str]) {
    edit(fixture, |doc| {
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            if ids.iter().any(|id| at(layer, "/id") == *id) {
                set(layer, "enabled", Value::Bool(true));
            }
        }
    });
}

#[test]
fn the_report_names_the_head_commit_of_a_repo_and_nothing_otherwise() {
    let fixture = fixture("sha");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        report(&fixture).get("git_sha").is_none(),
        "the fixture is no repo"
    );

    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&fixture.repo)
            .output()
            .expect("spawn git");
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "t"]);
    let head = git(&["rev-parse", "HEAD"]);
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(at(&report(&fixture), "/git_sha"), &json!(head));

    // A git that fails `rev-parse` names no commit. The census still asks
    // `ls-files`, so everything else goes to the real git.
    stub(
        &fixture.bin,
        "git",
        "#!/bin/sh\nfor a in \"$@\"; do\n  [ \"$a\" = rev-parse ] && { echo abc123; exit 1; }\ndone\nexec /usr/bin/git \"$@\"\n",
    );
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(report(&fixture).get("git_sha").is_none());
}

#[test]
fn a_cargo_that_cannot_say_where_the_target_is_exits_3() {
    let fixture = fixture("metadata");
    let (out, text) = gate(&fixture, &[], Some("metadata"));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(text.contains("cargo metadata is unavailable"), "{text}");
}

#[test]
fn a_layer_at_the_max_tier_is_judged_and_the_one_above_is_not() {
    let fixture = fixture("at-max");
    enable(&fixture, &["integration"]);
    let (out, text) = gate(&fixture, &["--max-tier", "0"], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report = report(&fixture);
    assert_eq!(at(layer(&report, "static-lint"), "/verdict"), "pass");
    assert_eq!(
        at(layer(&report, "integration"), "/verdict"),
        "not-evaluated"
    );
}

#[test]
fn only_the_layer_with_no_command_carries_the_detail() {
    let fixture = fixture("unmapped");
    enable(&fixture, &["fuzz"]);
    let (out, text) = gate(&fixture, &["--max-tier", "3"], None);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let report = report(&fixture);
    let coverage = layer(&report, "fuzz");
    assert_eq!(at(coverage, "/verdict"), "not-run", "{coverage}");
    assert_eq!(
        at(coverage, "/detail"),
        "enabled and no command is mapped",
        "{coverage}"
    );
    assert!(layer(&report, "static-lint").get("detail").is_none());
}

#[test]
fn a_dry_run_counts_the_mutation_commands_it_lists() {
    let fixture = fixture("dry-mutation");
    enable(&fixture, &["mutation"]);
    let (out, text) = gate(&fixture, &["--dry-run"], None);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("dry-run: 6 command(s) listed, 0 run"),
        "{text}"
    );
}

/// `gate`, with `CARGO_TARGET_DIR` set to a directory under the fixture.
fn gate_with_target_dir(fixture: &Fixture, fail: Option<&str>) -> (Output, String) {
    lints::write_strict_table(&fixture.repo);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.arg("gate")
        .arg("--path")
        .arg(&fixture.repo)
        .env("PATH", path(fixture))
        .env("CARGO_TARGET_DIR", fixture.root.join("elsewhere"))
        .env_remove("CARGO_STUB_FAIL");
    if let Some(pattern) = fail {
        cmd.env("CARGO_STUB_FAIL", pattern);
    }
    let out = cmd.output().expect("spawn cargo-tops gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

#[test]
fn a_broken_manifest_exits_3_whether_or_not_the_target_dir_is_set() {
    let fixture = fixture("manifest-env");
    let (out, text) = gate_with_target_dir(&fixture, Some("metadata"));
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(text.contains("cargo metadata is unavailable"), "{text}");
    // The same tree with the variable set and a cargo that answers passes.
    let (out, text) = gate_with_target_dir(&fixture, None);
    assert_eq!(out.status.code(), Some(0), "{text}");
}

#[test]
fn a_directory_with_no_manifest_is_an_unavailable_cargo_metadata() {
    let fixture = fixture("no-manifest");
    fs::remove_file(fixture.repo.join("Cargo.toml")).expect("remove the manifest");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(text.contains("cargo metadata is unavailable"), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 3);
    assert_eq!(at(&report, "/kind"), "environment");
}

#[test]
fn a_tool_version_is_asked_from_the_crate_directory() {
    let fixture = fixture("version-dir");
    // No pins: the check asks nothing, so only the report's own ask is here.
    fs::remove_file(fixture.repo.join("rust-tops.lock")).expect("init wrote a lock");
    stub(
        &fixture.bin,
        "cargo",
        "#!/bin/sh\ncase \"$*\" in *--version) echo \"asked in $(basename \"$PWD\")\"; exit 0 ;; esac\nexit 0\n",
    );
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report = report(&fixture);
    assert_eq!(
        at(layer(&report, "static-lint"), "/tool_version"),
        "asked in repo"
    );
}

#[test]
fn a_missing_mutation_tool_has_no_version_and_a_layer_that_never_ran_took_zero_seconds() {
    let fixture = fixture("mutation-missing");
    enable(&fixture, &["mutation"]);
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(3), "{text}");
    let report = report(&fixture);
    let mutation = layer(&report, "mutation");
    assert_eq!(at(mutation, "/verdict"), "tool-missing", "{mutation}");
    assert!(at(mutation, "/tool_version").is_null(), "{mutation}");

    let (_, _) = gate(&fixture, &["--dry-run"], None);
    let raw = fs::read_to_string(report_path(&fixture)).expect("report");
    assert!(!raw.contains("-0.0"), "{raw}");
}

#[test]
fn the_law_total_is_left_out_when_no_judgement_counted_it() {
    let fixture = fixture("laws-total");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    // The pack is counted even with the laws off.
    assert!(at(&report(&fixture), "/laws_total").is_u64());
    fs::write(fixture.repo.join("rust-tops.yaml"), "crate: [unclosed\n").expect("write");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(report(&fixture).get("laws_total").is_none());
}

/// The cargo stub, except that `cargo <sub> --version` answers `answer`
/// (`exit 101` with no output when `answer` is `None`), as the tool would.
fn answer_version(fixture: &Fixture, sub: &str, answer: Option<&str>) {
    let reply = answer.map_or_else(
        || "exit 101".to_string(),
        |line| format!("echo '{line}'; exit 0"),
    );
    let log = "if [ -n \"${CARGO_STUB_LOG:-}\" ]; then echo \"$*\" >> \"$CARGO_STUB_LOG\"; fi\n";
    let body = CARGO_STUB.replacen(
        log,
        &format!("{log}if [ \"$1 $2\" = \"{sub} --version\" ]; then {reply}; fi\n"),
        1,
    );
    stub(&fixture.bin, "cargo", &body);
}

fn problems(report: &Value) -> Vec<String> {
    at(report, "/problems")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

#[test]
fn a_pinned_tool_at_another_version_is_a_tool_mismatch_worded_once() {
    let fixture = fixture("mismatch");
    answer_version(&fixture, "deny", Some("cargo-deny 0.18.8"));
    let (out, text) = gate(&fixture, &[], None);
    let said = "mismatch cargo-deny: pin 0.18.9, found 0.18.8";
    assert_eq!(out.status.code(), Some(3), "{text}");
    let report = report(&fixture);
    expect_consistent(&report, 3);
    // The same words on stdout, in the layer's detail and in the problems.
    assert!(
        text.contains(&format!("tool-mismatch [static-lint]: {said}")),
        "{text}"
    );
    assert_eq!(
        at(layer(&report, "static-lint"), "/verdict"),
        "tool-mismatch"
    );
    assert_eq!(at(layer(&report, "static-lint"), "/detail"), said);
    assert!(
        problems(&report).contains(&format!("static-lint: {said}")),
        "{report}"
    );
    assert_eq!(
        at(layer(&report, "security-advisory"), "/verdict"),
        "tool-mismatch"
    );
    // Nothing of the layer ran: no fmt, no clippy, no deny check.
    let log = cargo_log(&fixture);
    assert!(
        !log.lines()
            .filter(|line| !line.ends_with("--version"))
            .any(|line| line.starts_with("fmt ") || line.starts_with("clippy ")),
        "{log}"
    );
}

#[test]
fn the_toolchain_pin_judges_the_layers_that_need_rustc() {
    let fixture = fixture("rustc-mismatch");
    stub(
        &fixture.bin,
        "rustc",
        "#!/bin/sh\necho 'rustc 1.98.0 (stub 2025-01-01)'\n",
    );
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(3), "{text}");
    let report = report(&fixture);
    assert_eq!(
        at(layer(&report, "static-lint"), "/verdict"),
        "tool-mismatch"
    );
    assert_eq!(
        at(layer(&report, "static-lint"), "/detail"),
        "mismatch rustc: pin 1.99.1, found 1.98.0; mismatch clippy: pin 1.99.1, found 1.98.0; mismatch rustfmt: pin 1.99.1, found 1.98.0"
    );
}

#[test]
fn clippy_that_will_not_run_is_a_missing_tool_not_a_version_miss() {
    let fixture = fixture("no-clippy");
    answer_version(&fixture, "clippy", None);
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(3), "{text}");
    // The correction: a probe that failed names the tool and the command it ran
    // (it used to say `cargo` was not on PATH), once, on stdout, in the
    // layer's detail and in the problems.
    let said = "missing  clippy: pin 1.99.1, `cargo clippy --version` exited 101";
    assert!(
        text.contains(&format!("tool-missing [static-lint]: {said}")),
        "{text}"
    );
    assert!(text.contains(&format!("static-lint: {said}")), "{text}");
    let report = report(&fixture);
    assert_eq!(at(layer(&report, "static-lint"), "/detail"), said);
    assert!(
        problems(&report).contains(&format!("static-lint: {said}")),
        "{report}"
    );
    assert_eq!(
        at(layer(&report, "static-lint"), "/verdict"),
        "tool-missing"
    );
}

#[test]
fn a_tool_only_a_layer_above_the_range_needs_is_not_asked() {
    let fixture = fixture("above-range");
    // `property` is tier 1 and needs nextest; at --max-tier 0 it is not in range.
    answer_version(&fixture, "nextest", Some("cargo-nextest 0.0.1"));
    let (out, text) = gate(&fixture, &["--max-tier", "0"], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let log = cargo_log(&fixture);
    assert!(
        !log.lines().any(|line| line.starts_with("nextest ")),
        "{log}"
    );
    let (out, text) = gate(&fixture, &["--max-tier", "1"], None);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(
        text.contains("mismatch cargo-nextest: pin 0.9.145, found 0.0.1"),
        "{text}"
    );
}

#[test]
fn a_dry_run_names_the_pins_and_asks_nothing() {
    let fixture = fixture("dry-pins");
    answer_version(&fixture, "deny", Some("cargo-deny 0.0.1"));
    let (out, text) = gate(&fixture, &["--dry-run"], None);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("[static-lint] rust-tops.lock pins, asked first: rustc 1.99.1, clippy 1.99.1, rustfmt 1.99.1, cargo-deny 0.18.9"),
        "{text}"
    );
    assert!(!text.contains("tool-mismatch"), "{text}");
}

#[test]
fn a_layer_that_takes_another_layers_run_keeps_that_runs_mismatch() {
    let fixture = fixture("takes-mismatch");
    // `property` runs itself here, so turn coverage on: it takes coverage's run.
    edit(&fixture, |doc| {
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            let on = stays_on(layer) || layer.get("id").and_then(Value::as_str) == Some("coverage");
            set(layer, "enabled", Value::Bool(on));
        }
    });
    answer_version(&fixture, "llvm-cov", Some("cargo-llvm-cov 0.8.0"));
    let (out, text) = gate(&fixture, &[], None);
    let said = "mismatch cargo-llvm-cov: pin 0.9.1, found 0.8.0";
    assert_eq!(out.status.code(), Some(3), "{text}");
    let report = report(&fixture);
    assert_eq!(at(layer(&report, "coverage"), "/verdict"), "tool-mismatch");
    assert_eq!(at(layer(&report, "property"), "/verdict"), "tool-mismatch");
    assert_eq!(at(layer(&report, "property"), "/detail"), said);
}

#[test]
fn a_pre_release_of_a_pinned_tool_is_a_tool_mismatch_not_a_pass() {
    let fixture = fixture("pre-release");
    answer_version(&fixture, "deny", Some("cargo-deny 0.18.9-rc.1"));
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(
        text.contains("mismatch cargo-deny: pin 0.18.9, found 0.18.9-rc.1"),
        "{text}"
    );
}

#[test]
fn a_pin_that_is_not_a_string_stops_the_gate_with_exit_2_naming_the_key() {
    let fixture = fixture("lock-not-a-string");
    fs::write(
        fixture.repo.join("rust-tops.lock"),
        "[tools]\ncargo-deny = 0.18\n",
    )
    .expect("write lock");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("cargo-deny"), "{text}");
    assert!(text.contains("found float"), "{text}");
    let log = cargo_log(&fixture);
    assert!(!log.lines().any(|line| line.starts_with("deny ")), "{log}");
}

#[test]
fn a_lock_with_no_tools_table_stops_the_gate_with_exit_2() {
    for header in ["[tool]", "[Tools]"] {
        let fixture = fixture("lock-no-tools");
        fs::write(
            fixture.repo.join("rust-tops.lock"),
            format!("{header}\ncargo-deny = \"0.18.9\"\n"),
        )
        .expect("write lock");
        let (out, text) = gate(&fixture, &[], None);
        assert_eq!(out.status.code(), Some(2), "{header}: {text}");
        assert!(text.contains("has no [tools] table"), "{header}: {text}");
        let log = cargo_log(&fixture);
        assert!(!log.lines().any(|line| line.starts_with("deny ")), "{log}");
    }
}

#[test]
fn an_unknown_key_is_a_warning_and_the_tool_it_was_meant_for_is_named() {
    let fixture = fixture("unknown-key");
    let pins = "[tools]\nrustc = \"1.99.1\"\nclippy = \"1.99.1\"\nrustfmt = \"1.99.1\"\ncargo-deny = \"0.18.9\"\ncargo-nextest = \"0.9.145\"\n";
    let lock = fixture.repo.join("rust-tops.lock");
    fs::write(&lock, format!("{pins}cargo-nexttest = \"0.9.145\"\n")).expect("write lock");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains(
            "warning: rust-tops.lock key cargo-nexttest is not a tool rust-tops knows, not checked"
        ),
        "{text}"
    );
    // The misspelt key stands where the right one is missing: both are named.
    let without = pins.replace("cargo-nextest = \"0.9.145\"\n", "");
    fs::write(&lock, format!("{without}cargo-nexttest = \"0.9.145\"\n")).expect("write lock");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains(
            "warning: rust-tops.lock has no pin for cargo-nextest, and holds cargo-nexttest"
        ),
        "{text}"
    );
}

fn cargo_log(fixture: &Fixture) -> String {
    fs::read_to_string(fixture.root.join("cargo.log")).unwrap_or_default()
}

fn number_after(line: &str, needle: &str) -> Option<usize> {
    let tail = line.split(needle).nth(1)?;
    tail.split_whitespace().next()?.parse().ok()
}

fn assert_ok_matches_count(fixture: &Fixture, want_vacuous: usize) {
    let (out, text) = gate(fixture, &["--base", "HEAD"], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let count_line = text
        .lines()
        .find(|line| line.starts_with("count: "))
        .expect("count line");
    let ok_line = text
        .lines()
        .find(|line| line.starts_with("ok: "))
        .expect("ok line");
    let ran_commands = number_after(count_line, "count: ").expect("ran_commands");
    let ok_passed = number_after(ok_line, "ok: ").expect("ok_passed");
    let vacuous = number_after(ok_line, "passed, ").unwrap_or(0);
    assert_eq!(vacuous, want_vacuous, "{ok_line}");
    assert!(
        count_line.ends_with("; laws judged in-process, no command"),
        "{count_line}"
    );
    assert_eq!(
        ok_passed + vacuous,
        ran_commands,
        "{count_line} vs {ok_line}"
    );
}

#[test]
fn ok_count_matches_ran_commands_when_laws_and_vacuous_mutation_run() {
    let fixture = fixture("ok-count-laws");
    enable(&fixture, &["laws"]);
    fs::write(fixture.repo.join("Cargo.lock"), "# lock\n").expect("write Cargo.lock");
    for args in [
        &["init", "-q"][..],
        &["add", "-A"][..],
        &["commit", "-q", "-m", "t"][..],
    ] {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(&fixture.repo)
            .output()
            .expect("spawn git");
        assert!(out.status.success(), "git {args:?}");
    }
    stub(&fixture.bin, "cargo-mutants", "#!/bin/sh\nexit 0\n");
    assert_ok_matches_count(&fixture, 0);
    enable(&fixture, &["mutation"]);
    assert_ok_matches_count(&fixture, 1);
}

#[test]
fn report_carries_enforce_and_unknown_lock_warnings() {
    let fixture = fixture("n13-warn");
    // A git work tree: the census then says nothing, so the only report
    // warnings are the lock ones this test names.
    for args in [["init", "-q"], ["add", "."]] {
        let mut cmd = Command::new("git");
        cmd.args(args).current_dir(&fixture.repo);
        assert!(cmd.status().expect("spawn git").success(), "git {args:?}");
    }
    fs::write(
        fixture.repo.join("rust-tops.lock"),
        "[tools]\nrustc = \"1.99.1\"\ncargo-nexttest = \"0.9.145\"\n",
    )
    .expect("write lock");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let doc = report(&fixture);
    assert_eq!(at(&doc, "/enforce"), &json!("ratchet"));
    assert_eq!(at(&doc, "/enforced"), &json!(true));
    let warnings = at(&doc, "/warnings").as_array().expect("warnings array");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings
            .first()
            .and_then(Value::as_str)
            .is_some_and(|w| w.contains("cargo-nexttest")),
        "{warnings:?}"
    );
}

/// Runs `git <args>` in the fixture repository.
fn git(fixture: &Fixture, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(&fixture.repo)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Enables `mutation`, stubs `cargo-mutants`, and makes a two-commit git
/// repository whose last commit adds `src/b.rs` so the diff is non-empty.
fn mutation_repo(fixture: &Fixture, cargo_stub: &str) {
    stub(&fixture.bin, "cargo-mutants", "#!/bin/sh\nexit 0\n");
    stub(&fixture.bin, "cargo", cargo_stub);
    enable(fixture, &["mutation"]);
    for args in [
        &["init", "-q"][..],
        &["add", "-A"][..],
        &["commit", "-q", "-m", "adopt"][..],
    ] {
        git(fixture, args);
    }
    fs::create_dir_all(fixture.repo.join("src")).expect("mkdir src");
    fs::write(fixture.repo.join("src/b.rs"), "// b\n").expect("write b.rs");
    git(fixture, &["add", "-A"]);
    git(fixture, &["commit", "-q", "-m", "b"]);
}

fn mutation_budget(report: &Value) -> &Value {
    at(report, "/mutation_budget")
}

#[test]
fn mutation_budget_is_absent_for_a_live_run_without_mutation() {
    let fixture = fixture("budget-no-mutation");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report = report(&fixture);
    assert!(report.get("mutation_budget").is_none(), "{report}");
}

#[test]
fn mutation_budget_is_absent_when_mutation_is_above_max_tier() {
    let fixture = fixture("budget-tier0");
    enable(&fixture, &["mutation"]);
    let (out, text) = gate(&fixture, &["--max-tier", "0"], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report = report(&fixture);
    assert!(report.get("mutation_budget").is_none(), "{report}");
}

#[test]
fn mutation_budget_is_absent_on_a_dry_run_with_mutation_enabled() {
    let fixture = fixture("budget-dry");
    enable(&fixture, &["mutation"]);
    let (out, text) = gate(&fixture, &["--dry-run"], None);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let report = report(&fixture);
    assert!(report.get("mutation_budget").is_none(), "{report}");
}

#[test]
fn mutation_budget_defaults_to_600_when_omitted() {
    let fixture = fixture("budget-default");
    mutation_repo(&fixture, CARGO_STUB);
    let (out, text) = gate(&fixture, &["--base", "HEAD~1"], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("mutation budget: ") && text.contains("/ 600s (within budget)"),
        "{text}"
    );
    let log = fs::read_to_string(fixture.root.join("cargo.log")).unwrap_or_default();
    assert!(
        log.lines()
            .any(|line| line.starts_with("mutants --test-tool nextest --in-diff ")),
        "{log}"
    );
    let report = report(&fixture);
    assert_eq!(at(mutation_budget(&report), "/budget_seconds"), &json!(600));
    assert_eq!(at(mutation_budget(&report), "/within_budget"), &json!(true));
    assert!(at(mutation_budget(&report), "/elapsed_seconds")
        .as_f64()
        .is_some());
}

#[test]
fn mutation_budget_honors_pr_budget_seconds_from_yaml() {
    let fixture = fixture("budget-custom");
    edit(&fixture, |doc| {
        let mutation = doc.pointer_mut("/gates/mutation").expect("gates.mutation");
        set(mutation, "pr_budget_seconds", json!(1200));
    });
    mutation_repo(&fixture, CARGO_STUB);
    let (out, text) = gate(&fixture, &["--base", "HEAD~1"], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("mutation budget: ") && text.contains("/ 1200s (within budget)"),
        "{text}"
    );
    let report = report(&fixture);
    assert_eq!(
        at(mutation_budget(&report), "/budget_seconds"),
        &json!(1200)
    );
    assert_eq!(at(mutation_budget(&report), "/within_budget"), &json!(true));
}

#[test]
fn an_overrun_mutation_budget_is_advisory_and_never_fails_the_gate() {
    let fixture = fixture("budget-over");
    edit(&fixture, |doc| {
        let mutation = doc.pointer_mut("/gates/mutation").expect("gates.mutation");
        set(mutation, "pr_budget_seconds", json!(1));
    });
    let slow = CARGO_STUB.replace(
        "if [ \"$1\" = \"mutants\" ]; then",
        "if [ \"$1\" = \"mutants\" ]; then sleep 2;",
    );
    mutation_repo(&fixture, &slow);
    let (out, text) = gate(&fixture, &["--base", "HEAD~1"], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("over budget — advisory; missed mutants still fail"),
        "{text}"
    );
    assert!(text.contains("mutation budget: "), "{text}");
    let report = report(&fixture);
    assert_eq!(at(mutation_budget(&report), "/budget_seconds"), &json!(1));
    assert_eq!(
        at(mutation_budget(&report), "/within_budget"),
        &json!(false)
    );
    assert!(
        at(mutation_budget(&report), "/elapsed_seconds")
            .as_f64()
            .is_some_and(|seconds| seconds > 1.0),
        "{report}"
    );
}

#[test]
fn a_protocol_1_6_0_config_omitting_pr_budget_still_checks_and_gates() {
    let fixture = fixture("compat-1-6");
    edit(&fixture, |doc| {
        let protocol = doc.get_mut("protocol").expect("protocol");
        set(protocol, "version", json!("1.6.0"));
    });
    mutation_repo(&fixture, CARGO_STUB);
    let yaml = fs::read_to_string(fixture.repo.join("rust-tops.yaml")).expect("yaml");
    assert!(!yaml.contains("pr_budget_seconds"), "{yaml}");
    lints::write_strict_table(&fixture.repo);
    let check = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["check", "--path"])
        .arg(&fixture.repo)
        .env("PATH", path(&fixture))
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("spawn cargo-tops check");
    let check_text = format!(
        "{}{}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    assert_eq!(check.status.code(), Some(0), "{check_text}");
    assert!(
        check_text.contains("matches rust-tops 1.6.0"),
        "{check_text}"
    );
    let (out, text) = gate(&fixture, &["--base", "HEAD~1"], None);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report = report(&fixture);
    assert_eq!(at(&report, "/protocol_version"), &json!("1.10.0"));
    assert_eq!(at(&report, "/mutation_budget/budget_seconds"), &json!(600));
    assert_eq!(at(&report, "/mutation_budget/within_budget"), &json!(true));
}

/// A `cargo` stub that writes each report from the returned directory. The
/// gate removes an earlier run's reports, so a test cannot plant them.
fn seeded_reports(fixture: &Fixture) -> PathBuf {
    let seed = fixture.root.join("seed");
    fs::create_dir_all(&seed).expect("mkdir");
    stub(
        &fixture.bin,
        "cargo",
        &CARGO_STUB.replacen(
            "\nexit 0\n",
            &format!(
                "\nprev=\nfor arg in \"$@\"; do\n  case $prev in --output-path | --output)\n    \
                 mkdir -p \"$(dirname \"$arg\")\"\n    \
                 cp \"{}/$(basename \"$arg\")\" \"$arg\" ;;\n  esac\n  prev=$arg\ndone\nexit 0\n",
                seed.display()
            ),
            1,
        ),
    );
    fs::write(seed.join("lcov.info"), "lcov\n").expect("write lcov");
    seed
}

#[test]
fn report_records_coverage_ratchet_problems() {
    let fixture = fixture("cov-ratchet-report");
    enable(&fixture, &["coverage", "crap"]);
    stub(&fixture.bin, "cargo-llvm-cov", "#!/bin/sh\nexit 0\n");
    stub(&fixture.bin, "cargo-crap", "#!/bin/sh\nexit 0\n");
    let seed = seeded_reports(&fixture);
    let cov = json!({"type": "llvm.coverage.json.export", "data": [{"files": [
        {"filename": "src/lib.rs", "summary": {"lines": {"covered": 80, "count": 100}, "regions": {"covered": 80, "count": 100}}}
    ]}]});
    fs::write(seed.join("coverage.json"), cov.to_string()).expect("write coverage");
    fs::write(
        seed.join("crap.json"),
        json!({"version": "0.9.0", "entries": [
            {"file": "./src/lib.rs", "function": "ok", "line": 1, "crap": 1.0}
        ]})
        .to_string(),
    )
    .expect("write crap");
    let (out, text) = gate(&fixture, &[], None);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let doc = report(&fixture);
    assert!(
        at(&doc, "/problems")
            .as_array()
            .is_some_and(|p| p.iter().any(|n| n
                .as_str()
                .is_some_and(|s| s.contains("cargo tops baseline --init")))),
        "{doc}"
    );
}

fn gate_with_env(fixture: &Fixture, args: &[&str], extra: &[(&str, &str)]) -> (Output, String) {
    lints::write_strict_table(&fixture.repo);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.arg("gate")
        .args(args)
        .arg("--path")
        .arg(&fixture.repo)
        .env("PATH", path(fixture))
        .env("CARGO_STUB_LOG", fixture.root.join("cargo.log"))
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_LLVM_COV_TARGET_DIR")
        .env_remove("CARGO_LLVM_COV_BUILD_DIR")
        .env_remove("CARGO_STUB_FAIL")
        .env_remove("SYNC_LANES");
    for (key, value) in extra {
        cmd.env(key, value);
    }
    let out = cmd.output().expect("spawn cargo-tops gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

#[expect(
    clippy::too_many_lines,
    reason = "one deterministic cargo stub records order and optionally synchronizes lanes"
)]
fn marker_cargo_stub(marker: &Path) -> String {
    let m = marker.display();
    let special = format!(
        r#"
if [ "$1 $2" = "llvm-cov nextest" ]; then
  echo coverage >> "{m}/order.log"
  if [ -n "${{SYNC_LANES:-}}" ]; then
    : > "{m}/coverage-started"
    echo MARK-coverage
    i=0; while [ ! -f "{m}/fmt-started" ] && [ "$i" -lt 1000000 ]; do i=$((i+1)); done
    [ -f "{m}/fmt-started" ] || exit 1
  else
    echo MARK-coverage
  fi
  prev=
  for arg in "$@"; do
    case $prev in --output-path) mkdir -p "$(dirname "$arg")"; printf 'lcov\n' > "$arg" ;; esac
    prev=$arg
  done
  mkdir -p "$PWD/target/nextest/ci"
  printf '%s\n' '<testsuites><testsuite name="s"><testcase name="property_pass" classname="s"/></testsuite></testsuites>' > "$PWD/target/nextest/ci/junit.xml"
  exit 0
fi
if [ "$1 $2" = "llvm-cov report" ]; then
  prev=
  for arg in "$@"; do
    case $prev in --output-path) mkdir -p "$(dirname "$arg")"; printf '%s\n' '{{"data":[{{"files":[{{"filename":"./src/lib.rs","summary":{{"lines":{{"count":10,"covered":10}},"regions":{{"count":10,"covered":10}}}}}}]}}]}}' > "$arg" ;; esac
    prev=$arg
  done
  exit 0
fi
if [ "$1" = fmt ]; then
  echo fmt >> "{m}/order.log"
  if [ -n "${{SYNC_LANES:-}}" ]; then
    i=0; while [ ! -f "{m}/coverage-started" ] && [ "$i" -lt 1000000 ]; do i=$((i+1)); done
    [ -f "{m}/coverage-started" ] || exit 1
  fi
  echo MARK-static-lint
  [ -z "${{SYNC_LANES:-}}" ] || : > "{m}/fmt-started"
  exit 0
fi
if [ "$1" = clippy ]; then echo clippy >> "{m}/order.log"; exit 0; fi
if [ "$1" = test ] && [ "$2" = --doc ]; then echo doc >> "{m}/order.log"; echo MARK-doc; exit 0; fi
if [ "$1 $2 $3" = "deny check bans" ]; then echo deny-bans >> "{m}/order.log"; exit 0; fi
if [ "$1 $2 $3" = "deny check advisories" ]; then echo security >> "{m}/order.log"; echo MARK-security-advisory; exit 0; fi
"#
    );
    CARGO_STUB.replacen("\nexit 0\n", &format!("{special}\nexit 0\n"), 1)
}

fn enable_lanes(fixture: &Fixture) {
    edit(fixture, |doc| {
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            let id = layer.get("id").and_then(Value::as_str).unwrap_or_default();
            let on = stays_on(layer) || matches!(id, "coverage" | "doc");
            set(layer, "enabled", Value::Bool(on));
        }
    });
    fs::write(
        fixture.repo.join("rust-tops-baseline.json"),
        "{\n  \"version\": 2,\n  \"crate\": \"fixture\",\n  \"functions\": {}\n}\n",
    )
    .expect("write empty baseline");
}

fn assert_lane_report(fixture: &Fixture, stdout: &str, text: &str) {
    for header in [
        "==> [static-lint] cargo fmt",
        "==> [doc] cargo test --doc",
        "==> [coverage]",
        "==> [security-advisory] cargo deny check advisories",
    ] {
        assert!(stdout.contains(header), "missing {header}: {text}");
    }
    let report = report(fixture);
    assert!(
        at(&report, "/wall_seconds")
            .as_f64()
            .is_some_and(|seconds| seconds >= 0.0),
        "{report}"
    );
    assert!(text.contains("wall: "), "{text}");
    for id in ["static-lint", "doc", "coverage", "security-advisory"] {
        assert!(
            at(layer(&report, id), "/tool_version")
                .as_str()
                .is_some_and(|version| !version.is_empty()),
            "{id}: {report}"
        );
    }
}

#[test]
fn coverage_and_static_lint_lanes_overlap_and_replay_in_protocol_order() {
    let fixture = fixture("lanes");
    enable_lanes(&fixture);
    let marker = fixture.root.join("markers");
    fs::create_dir_all(&marker).expect("mkdir markers");
    stub(&fixture.bin, "cargo", &marker_cargo_stub(&marker));
    stub(&fixture.bin, "cargo-llvm-cov", "#!/bin/sh\nexit 0\n");
    let (out, text) = gate_with_env(&fixture, &[], &[("SYNC_LANES", "1")]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(marker.join("coverage-started").is_file());
    assert!(marker.join("fmt-started").is_file());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_lane_report(&fixture, &stdout, &text);
    let static_pos = stdout.find("MARK-static-lint").expect("static-lint marker");
    let doc_pos = stdout.find("MARK-doc").expect("doc marker");
    let coverage_pos = stdout.find("MARK-coverage").expect("coverage marker");
    let security_pos = stdout
        .find("MARK-security-advisory")
        .expect("security marker");
    assert!(
        static_pos < doc_pos && doc_pos < coverage_pos && coverage_pos < security_pos,
        "{stdout}"
    );
}

#[test]
fn equal_coverage_and_cargo_target_dirs_fall_back_to_sequential() {
    let fixture = fixture("fallback");
    enable_lanes(&fixture);
    let marker = fixture.root.join("markers");
    fs::create_dir_all(&marker).expect("mkdir markers");
    stub(&fixture.bin, "cargo", &marker_cargo_stub(&marker));
    stub(&fixture.bin, "cargo-llvm-cov", "#!/bin/sh\nexit 0\n");
    let target = fixture.root.join("elsewhere");
    let target = target.to_str().expect("utf8 target");
    let (out, text) = gate_with_env(
        &fixture,
        &[],
        &[
            ("CARGO_TARGET_DIR", target),
            ("CARGO_LLVM_COV_TARGET_DIR", target),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{text}");
    let order = fs::read_to_string(marker.join("order.log")).expect("order log");
    assert_eq!(
        order.lines().collect::<Vec<_>>(),
        ["fmt", "clippy", "deny-bans", "doc", "coverage", "security"]
    );
}
