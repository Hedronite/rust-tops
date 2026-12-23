//! `cargo tops gate` enforces the coverage floors and the CRAP threshold and
//! ratchet of `rust-tops.yaml` (PROTOCOL.md §2, §7.3, §16, §19), and
//! `cargo tops crap-baseline` records the baseline the ratchet reads.
//!
//! Cargo and its plugins are stubs. The cargo stub writes the coverage
//! summary and the CRAP report the test put in the fixture's `reports/`, so
//! each test states the numbers the gate judges. Only the coverage and crap
//! layers are on.
#[path = "support/lints.rs"]
mod lints;
mod support;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
pub(crate) use support::scratch;

use serde_json::{json, Value};

/// Writes `$REPORTS/coverage.json` or `$REPORTS/crap.json` to the file after
/// `--output-path` / `--output`, and a stand-in LCOV otherwise. Exits 1 for
/// an argv that matches `$CARGO_STUB_FAIL`. Answers `metadata` from
/// `$REPORTS/metadata.json`.
const CARGO_STUB: &str = r#"#!/bin/sh
if [ -n "${CARGO_STUB_FAIL:-}" ]; then
  case "$*" in *"$CARGO_STUB_FAIL"*) exit 1 ;; esac
fi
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
if [ "$1" = metadata ]; then
  cat "$REPORTS/metadata.json"
  exit 0
fi
prev=
for arg in "$@"; do
  case $prev in
    --output-path | --output)
      mkdir -p "$(dirname "$arg")"
      name=$(basename "$arg")
      if [ -f "$REPORTS/$name" ]; then cp "$REPORTS/$name" "$arg"; else printf 'lcov\n' > "$arg"; fi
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

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
    reports: PathBuf,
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

/// The cargo stub and a stub for every plugin a layer probes for. `cargo-deny`
/// is among them, so no test here depends on the host having it.
fn stub_tools(bin: &Path) {
    stub(bin, "cargo", CARGO_STUB);
    support::stub_rustc(bin);
    for plugin in [
        "cargo-llvm-cov",
        "cargo-crap",
        "cargo-nextest",
        "cargo-deny",
    ] {
        stub(bin, plugin, "#!/bin/sh\nexit 0\n");
    }
}

/// A library-core instance named `fixture` with only coverage and crap on.
fn fixture(name: &str) -> Fixture {
    fixture_with(name, &["coverage", "crap"])
}

/// The layers protocol 1.3.0 requires of a library-core instance, which no
/// fixture may turn off.
fn required(id: &str) -> bool {
    matches!(id, "security-advisory" | "property")
}

/// A library-core instance named `fixture` with only the `on` layers enabled.
fn fixture_with(name: &str, on: &[&str]) -> Fixture {
    let scratch =
        support::scratch::Scratch::temp(&format!("cargo-tops-floors-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let fixture = Fixture {
        repo: root.join("repo"),
        bin: root.join("bin"),
        reports: root.join("reports"),
        root,
        _scratch: scratch,
    };
    init_core_fixture(&fixture);
    // `cargo metadata` is asked about a project with a manifest.
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.toml");
    stub_tools(&fixture.bin);
    edit(&fixture, |doc| {
        set(doc, "", "enforce", Some(json!("hard")));
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            let id = layer.get("id").and_then(Value::as_str);
            let enabled = id.is_some_and(|id| on.contains(&id) || required(id));
            set(layer, "", "enabled", Some(Value::Bool(enabled)));
        }
    });
    fixture
}

fn init_core_fixture(fixture: &Fixture) {
    fs::create_dir_all(&fixture.bin).expect("mkdir bin");
    fs::create_dir_all(&fixture.reports).expect("mkdir reports");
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
}

/// Sets (or, for `None`, removes) `key` in the object at `pointer`.
fn set(doc: &mut Value, pointer: &str, key: &str, value: Option<Value>) {
    let map = doc
        .pointer_mut(pointer)
        .and_then(Value::as_object_mut)
        .expect("an object at the pointer");
    match value {
        Some(value) => map.insert(key.to_string(), value),
        None => map.remove(key),
    };
}

fn edit(fixture: &Fixture, change: impl FnOnce(&mut Value)) {
    let path = fixture.repo.join("rust-tops.yaml");
    let mut doc: Value =
        serde_saphyr::from_str(&fs::read_to_string(&path).expect("read")).expect("yaml");
    change(&mut doc);
    fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write yaml");
}

/// The coverage summary: each file is `(path, lines covered, lines, regions
/// covered, regions)`.
fn summary(fixture: &Fixture, files: &[(&str, u64, u64, u64, u64)]) {
    let files: Vec<Value> = files
        .iter()
        .map(|&(name, lc, ln, rc, rn)| {
            json!({"filename": name, "summary": {
                "lines": {"covered": lc, "count": ln},
                "regions": {"covered": rc, "count": rn}}})
        })
        .collect();
    let doc = json!({"type": "llvm.coverage.json.export", "data": [{"files": files}]});
    fs::write(fixture.reports.join("coverage.json"), doc.to_string()).expect("write summary");
}

/// Writes production source and `reports/lcov.info` so the native `syn`
/// CRAP engine scores each `(file, function, crap)` at 100% coverage where
/// the CRAP score equals the function's cyclomatic complexity.
fn cc_of(score: f64) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "fixture score is a small positive whole number"
    )]
    let cc = score.round().max(1.0) as usize;
    cc
}

fn crap(fixture: &Fixture, entries: &[(&str, &str, f64)]) {
    let mut files: Vec<(&str, Vec<(&str, usize)>)> = Vec::new();
    for &(file, func, score) in entries {
        let cc = cc_of(score);
        match files.iter_mut().find(|(name, _)| *name == file) {
            Some((_, funcs)) => funcs.push((func, cc)),
            None => files.push((file, vec![(func, cc)])),
        }
    }
    let mut lcov = String::new();
    for (file, funcs) in &files {
        let rel = file.strip_prefix("./").unwrap_or(file);
        let path = fixture.repo.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("mkdir source parent");
        }
        let mut source = String::new();
        for (func, cc) in funcs {
            if *cc <= 1 {
                source.push_str(&format!("pub fn {func}() {{}}\n"));
            } else {
                let trues = vec!["true"; *cc].join(" && ");
                source.push_str(&format!("pub fn {func}() -> bool {{ {trues} }}\n"));
            }
        }
        fs::write(&path, source).expect("write source");
        lcov.push_str(&format!("SF:{file}\n"));
        for (index, _) in funcs.iter().enumerate() {
            lcov.push_str(&format!("DA:{},1\n", index + 1));
        }
        lcov.push_str("end_of_record\n");
    }
    if files.is_empty() {
        lcov.push_str("SF:src/lib.rs\nDA:1,1\nend_of_record\n");
    }
    fs::write(fixture.reports.join("lcov.info"), lcov).expect("lcov");
}

fn tops(fixture: &Fixture, args: &[&str]) -> (Option<i32>, String) {
    if !args.contains(&"init") {
        lints::write_strict_table(&fixture.repo);
    }
    let path = stub_path(fixture);
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(args)
        .arg("--path")
        .arg(&fixture.repo)
        .env("PATH", path)
        .env("REPORTS", &fixture.reports)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("spawn cargo-tops");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code(), text)
}

/// The stubs first, then the inherited `PATH` for `sh`, `cp` and the rest.
fn stub_path(fixture: &Fixture) -> std::ffi::OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(fixture.bin.clone()).chain(std::env::split_paths(&inherited));
    std::env::join_paths(dirs).expect("PATH")
}

fn gate(fixture: &Fixture) -> (Option<i32>, String) {
    lints::write_strict_table(&fixture.repo);
    tops(fixture, &["gate"])
}

fn good_summary(fixture: &Fixture) {
    summary(fixture, &[("src/lib.rs", 95, 100, 90, 100)]);
}

#[test]
fn reports_that_meet_every_floor_pass() {
    let fixture = fixture("pass");
    good_summary(&fixture);
    crap(&fixture, &[("./src/lib.rs", "parse", 6.0)]);
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("==> [coverage] floors for ")
            && text.contains(": line >= 95%, region >= 90%, per-file line >= 90%"),
        "{text}"
    );
    assert!(text.contains("==> [crap] threshold 6 in "), "{text}");
    assert_eq!(text.matches("\n    ok\n").count(), 2, "{text}");
}

#[test]
fn a_crate_total_and_every_file_below_their_floors_fail() {
    let fixture = fixture("coverage-miss");
    summary(
        &fixture,
        &[
            ("src/lib.rs", 100, 100, 100, 100),
            ("src/a.rs", 80, 100, 80, 100),
            ("src/b.rs", 85, 100, 90, 100),
            ("src/tests/t.rs", 0, 100, 0, 100),
        ],
    );
    crap(&fixture, &[]);
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    for line in [
        "  - coverage: line coverage 88.33% (265 of 300 lines) is below gates.coverage.line_min_pct 95",
        "  - coverage: src/a.rs line coverage 80.00% (80 of 100 lines) is below gates.coverage.per_file_line_min_pct 90",
        "  - coverage: src/b.rs line coverage 85.00% (85 of 100 lines) is below gates.coverage.per_file_line_min_pct 90",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    // Regions sit at exactly 90%, the floor; the test file is not production.
    assert!(!text.contains("region coverage"), "{text}");
    assert!(!text.contains("src/tests/t.rs"), "{text}");
    assert!(
        text.contains("    3 problem(s), listed at the end"),
        "{text}"
    );
}

#[test]
fn a_new_function_over_the_threshold_fails_until_it_is_in_the_baseline() {
    let fixture = fixture_with("ratchet", &["static-lint", "coverage", "crap"]);
    edit(&fixture, |doc| {
        set(doc, "", "enforce", Some(json!("ratchet")));
    });
    good_summary(&fixture);
    let legacy = [
        ("./src/lib.rs", "legacy", 12.0),
        ("./src/tests/t.rs", "helper", 42.0),
    ];
    crap(&fixture, &legacy);
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("crap: missing baseline"), "{text}");
    let (code, text) = tops(&fixture, &["baseline", "--init"]);
    assert_eq!(code, Some(0), "{text}");
    let baseline: Value = serde_json::from_str(
        &fs::read_to_string(fixture.repo.join("rust-tops-baseline.json")).expect("baseline"),
    )
    .expect("json");
    assert_eq!(
        baseline.get("functions"),
        Some(&json!({"src/lib.rs::legacy": 12.0}))
    );
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(0), "{text}");
}

#[test]
fn against_a_baseline_legacy_may_not_rise_and_new_code_meets_the_threshold() {
    let fixture = fixture("rise");
    edit(&fixture, |doc| {
        set(doc, "", "enforce", Some(json!("ratchet")));
    });
    good_summary(&fixture);
    fs::write(
        fixture.repo.join("rust-tops-baseline.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({
                "version": 2,
                "crate": "fixture",
                "functions": {"src/lib.rs::legacy": 12.0}
            }))
            .expect("json")
        ),
    )
    .expect("write v2");
    crap(
        &fixture,
        &[
            ("./src/lib.rs", "legacy", 14.0),
            ("./src/lib.rs", "fresh", 7.0),
        ],
    );
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("  - crap: src/lib.rs legacy CRAP 14.00 rose above its baseline 12.00"),
        "{text}"
    );
    assert!(
        text.contains(
            "  - crap: src/lib.rs fresh CRAP 7.00 is above the threshold 6 (new function)"
        ),
        "{text}"
    );
}

#[test]
fn an_instance_baseline_path_is_where_the_baseline_is_written_and_read() {
    let fixture = fixture_with("tracked", &["static-lint", "coverage", "crap"]);
    edit(&fixture, |doc| {
        set(doc, "", "enforce", Some(json!("ratchet")));
        set(doc, "", "baseline", Some(json!("debt/custom.json")));
    });
    good_summary(&fixture);
    crap(&fixture, &[("./src/lib.rs", "legacy", 9.0)]);
    assert_eq!(gate(&fixture).0, Some(1));
    let (code, text) = tops(&fixture, &["baseline", "--init"]);
    assert_eq!(code, Some(0), "{text}");
    let tracked = fixture.repo.join("debt/custom.json");
    let doc: Value =
        serde_json::from_str(&fs::read_to_string(&tracked).expect("baseline")).expect("json");
    assert_eq!(
        doc.pointer("/functions/src~1lib.rs::legacy"),
        Some(&json!(9.0))
    );
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains(&format!("ratchet against {}", tracked.display())),
        "{text}"
    );
    fs::write(&tracked, "not json").expect("write");
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains(&format!("  - crap: baseline {}: ", tracked.display())),
        "{text}"
    );
}

#[test]
fn crap_baseline_needs_a_report_from_a_gate() {
    let fixture = fixture("no-report");
    let (code, text) = tops(&fixture, &["crap-baseline"]);
    assert_eq!(code, Some(2), "{text}");
    assert!(
        text.contains("run `cargo tops gate` with the crap layer first"),
        "{text}"
    );
}

/// A live crap exemption on `main`, a live coverage exemption on `src/gen`,
/// and an expired crap exemption on `old`.
fn exemptions() -> Value {
    json!([
        {"path": "src/main.rs", "symbol": "main", "layer": "crap", "owner": "cli",
         "reason": "one arm per subcommand, each a single call", "expires": "2999-01-01"},
        {"path": "src/gen/**", "layer": "coverage", "owner": "codegen",
         "reason": "generated; the decode roundtrip covers it", "expires": "2999-01-01"},
        {"path": "src/lib.rs", "symbol": "old", "layer": "crap", "owner": "core",
         "reason": "was over the threshold before the rewrite", "expires": "2020-01-01"},
    ])
}

#[test]
fn a_live_exemption_exempts_and_an_expired_one_fails() {
    let fixture = fixture("exempt");
    summary(
        &fixture,
        &[
            ("src/lib.rs", 100, 100, 100, 100),
            ("src/gen/x.rs", 10, 100, 100, 100),
        ],
    );
    crap(
        &fixture,
        &[
            ("./src/main.rs", "main", 29.0),
            ("./src/lib.rs", "old", 1.0),
        ],
    );
    edit(&fixture, |doc| {
        set(doc, "/gates/coverage", "line_min_pct", Some(json!(50)));
        // 1.3.0: a floor below the class's needs a live crate-wide exemption.
        let mut records = exemptions();
        records.as_array_mut().expect("records").push(json!({
            "path": "**", "layer": "coverage", "owner": "core",
            "reason": "the floor is lowered for this test", "expires": "2999-01-01"
        }));
        set(doc, "", "exemptions", Some(records));
    });
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("  - crap: the exemption for src/lib.rs (old) expired on 2020-01-01"),
        "{text}"
    );
    assert!(text.contains("fail: 1 problem(s)"), "{text}");
}

#[test]
fn a_workspace_root_instance_judges_only_its_named_member() {
    let fixture = fixture("workspace");
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )
    .expect("write");
    for crate_dir in ["crates/fixture/src", "crates/other/src"] {
        fs::create_dir_all(fixture.repo.join(crate_dir)).expect("mkdir");
        fs::write(fixture.repo.join(crate_dir).join("lib.rs"), "").expect("write");
    }
    let member = fixture
        .repo
        .join("crates/fixture")
        .canonicalize()
        .expect("member");
    let metadata = json!({"packages": [
        {"name": "other", "manifest_path": fixture.repo.join("crates/other/Cargo.toml")},
        {"name": "fixture", "manifest_path": member.join("Cargo.toml")}]});
    fs::write(fixture.reports.join("metadata.json"), metadata.to_string()).expect("write");
    let own = member.join("src/lib.rs").display().to_string();
    let other = fixture
        .repo
        .join("crates/other/src/lib.rs")
        .display()
        .to_string();
    summary(
        &fixture,
        &[(&own, 100, 100, 100, 100), (&other, 0, 100, 0, 100)],
    );
    crap(
        &fixture,
        &[
            ("./crates/fixture/src/lib.rs", "f", 2.0),
            ("./crates/other/src/lib.rs", "g", 90.0),
        ],
    );
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains(&format!("floors for {}:", member.display())),
        "{text}"
    );
}

#[test]
fn an_unset_floor_is_a_config_error_not_a_gate_with_nothing_to_judge() {
    let fixture = fixture("unset");
    summary(&fixture, &[]);
    crap(&fixture, &[("./src/lib.rs", "big", 99.0)]);
    edit(&fixture, |doc| {
        for key in ["line_min_pct", "region_min_pct", "per_file_line_min_pct"] {
            set(doc, "/gates/coverage", key, None);
        }
        set(doc, "/gates/crap", "threshold", None);
    });
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(2), "{text}");
    for key in ["line_min_pct", "region_min_pct", "threshold"] {
        assert!(text.contains(&format!("{key} is not set")), "{key}: {text}");
    }
}

#[test]
fn a_single_crap_threshold_is_judged_and_announced() {
    let fixture = fixture("threshold-8");
    good_summary(&fixture);
    crap(&fixture, &[("./src/lib.rs", "f", 7.0)]);
    edit(&fixture, |doc| {
        set(doc, "/gates/crap", "threshold", Some(json!(8)));
        // 1.3.0: a threshold above the class's needs a live crate-wide exemption.
        set(
            doc,
            "",
            "exemptions",
            Some(json!([{
                "path": "**", "layer": "crap", "owner": "core",
                "reason": "the threshold is raised for this test", "expires": "2999-01-01"
            }])),
        );
    });
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("==> [crap] threshold 8 in "), "{text}");
}

#[test]
fn a_report_that_is_missing_or_not_json_fails_and_a_failed_run_is_not_judged() {
    let fixture = fixture("broken");
    summary(&fixture, &[]);
    fs::write(fixture.reports.join("coverage.json"), "{}").expect("write");
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("coverage.json: the summary has no data[0].files"),
        "{text}"
    );
    assert!(text.contains("crap: lcov "), "{text}");
    // A coverage run that failed wrote no summary to judge; the native crap
    // engine fails closed on the missing LCOV too.
    let (code, text) = tops_failing(&fixture, "llvm-cov nextest");
    assert_eq!(code, Some(1), "{text}");
    assert!(!text.contains("floors for "), "{text}");
    assert!(text.contains("crap: lcov "), "{text}");
}

fn tops_failing(fixture: &Fixture, pattern: &str) -> (Option<i32>, String) {
    lints::write_strict_table(&fixture.repo);
    let path = stub_path(fixture);
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate", "--path"])
        .arg(&fixture.repo)
        .env("PATH", path)
        .env("REPORTS", &fixture.reports)
        .env("CARGO_STUB_FAIL", pattern)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("spawn cargo-tops");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn coverage_floors_are_judged_with_the_crap_layer_off() {
    let fixture = fixture("coverage-only");
    summary(&fixture, &[("src/lib.rs", 50, 100, 50, 100)]);
    edit(&fixture, |doc| {
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            let crap = layer.get("id").and_then(Value::as_str) == Some("crap");
            if crap {
                set(layer, "", "enabled", Some(Value::Bool(false)));
            }
        }
    });
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("  - coverage: line coverage 50.00% (50 of 100 lines)"),
        "{text}"
    );
    assert!(!text.contains("==> [crap] threshold"), "{text}");
}

#[test]
fn a_corrupt_ratchet_ledger_fails_closed() {
    let fixture = fixture("unreadable");
    edit(&fixture, |doc| {
        set(doc, "", "enforce", Some(json!("ratchet")));
    });
    good_summary(&fixture);
    crap(&fixture, &[("./src/lib.rs", "f", 2.0)]);
    fs::write(fixture.repo.join("rust-tops-baseline.json"), "{not json\n")
        .expect("write corrupt ledger");
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    let shown = fixture
        .repo
        .join("rust-tops-baseline.json")
        .display()
        .to_string();
    assert!(
        text.contains(&format!("  - crap: baseline {shown}: ")),
        "{text}"
    );
    assert!(!text.contains("no baseline"), "{text}");
}

/// The argv of every `cargo deny` the stub saw, one per line.
fn deny_runs(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with("deny ") && !line.ends_with("--version"))
        .map(str::to_string)
        .collect()
}

#[test]
fn each_deny_check_kind_runs_once_per_gate() {
    let fixture = fixture_with("deny-once", &["static-lint", "security-advisory"]);
    let log = fixture.root.join("cargo.log");
    let (code, text) = tops_with_log(&fixture, &log, None);
    assert_eq!(code, Some(0), "{text}");
    let runs = deny_runs(&log);
    for kind in ["advisories", "bans", "licenses", "sources"] {
        let hits = runs
            .iter()
            .flat_map(|run| run.split_whitespace().skip(2))
            .filter(|word| *word == kind)
            .count();
        assert_eq!(hits, 1, "{kind} ran {hits} times: {runs:?}");
    }
    assert!(
        runs.iter()
            .all(|run| run.split_whitespace().nth(1) == Some("check")),
        "{runs:?}"
    );
}

#[test]
fn a_failing_advisory_check_fails_security_advisory() {
    let fixture = fixture_with("deny-advisory", &["static-lint", "security-advisory"]);
    let log = fixture.root.join("cargo.log");
    let (code, text) = tops_with_log(&fixture, &log, Some("deny check advisories"));
    assert_eq!(code, Some(1), "{text}");
    // The failure is the advisories command exiting 1, not a tool that is
    // missing: all four commands ran, and no other layer failed.
    assert!(
        text.contains("  - security-advisory: `cargo deny check advisories` failed"),
        "{text}"
    );
    assert!(text.contains("count: 5 command(s) ran"), "{text}");
    assert!(text.contains("1 problem(s)"), "{text}");
    assert!(!text.contains("not on PATH"), "{text}");
    assert!(!text.contains("\nok: "), "{text}");
    // The same failure on a kind the other layer owns fails that layer, not
    // `security-advisory`.
    let (code, text) = tops_with_log(&fixture, &log, Some("deny check bans"));
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("  - static-lint: `cargo deny check bans licenses sources` failed"),
        "{text}"
    );
    assert!(!text.contains("  - security-advisory:"), "{text}");
}

/// `gate`, with the cargo stub logging every argv to `log` and failing the
/// argv that contains `fail`.
fn tops_with_log(fixture: &Fixture, log: &Path, fail: Option<&str>) -> (Option<i32>, String) {
    lints::write_strict_table(&fixture.repo);
    fs::remove_file(log).ok();
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .arg("gate")
        .arg("--path")
        .arg(&fixture.repo)
        .env("PATH", stub_path(fixture))
        .env("REPORTS", &fixture.reports)
        .env("CARGO_STUB_LOG", log)
        .env("CARGO_STUB_FAIL", fail.unwrap_or(""))
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("spawn cargo-tops");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code(), text)
}

/// The report the last gate wrote.
fn written(fixture: &Fixture) -> Value {
    let raw = fs::read_to_string(fixture.repo.join("target/rust-tops/report.json"))
        .expect("report.json was written");
    serde_json::from_str(&raw).expect("report.json is JSON")
}

/// A member of `value` by JSON pointer; `Null` when it is not there.
fn at<'v>(value: &'v Value, pointer: &str) -> &'v Value {
    static NULL: Value = Value::Null;
    value.pointer(pointer).unwrap_or(&NULL)
}

fn row<'v>(report: &'v Value, id: &str) -> &'v Value {
    at(report, "/layers")
        .as_array()
        .and_then(|rows| rows.iter().find(|row| at(row, "/id") == id))
        .unwrap_or_else(|| at(report, "/missing"))
}

#[test]
fn the_report_carries_the_numbers_a_passing_floor_was_judged_on() {
    let fixture = fixture("numbers-pass");
    good_summary(&fixture);
    crap(&fixture, &[("./src/lib.rs", "parse", 6.0)]);
    let (code, text) = tops(&fixture, &["gate", "--max-tier", "0"]);
    assert_eq!(code, Some(0), "{text}");
    let report = written(&fixture);
    let coverage = row(&report, "coverage");
    assert_eq!(at(coverage, "/verdict"), "pass", "{coverage}");
    assert_eq!(
        at(coverage, "/judged"),
        &json!({
            "line_pct": 95.0, "region_pct": 90.0,
            "line_floor": 95.0, "region_floor": 90.0, "per_file_line_floor": 90.0,
            "files": 1,
        })
    );
    let crap = row(&report, "crap");
    assert_eq!(at(crap, "/verdict"), "pass", "{crap}");
    assert_eq!(
        at(crap, "/judged"),
        &json!({"threshold": 6.0, "max": 6.0, "functions": 1, "over": 0, "baseline": false})
    );
}

#[test]
fn a_run_that_passed_but_missed_a_floor_is_a_failed_layer_with_its_numbers() {
    let fixture = fixture("numbers-miss");
    summary(&fixture, &[("src/a.rs", 80, 100, 80, 100)]);
    crap(
        &fixture,
        &[("./src/lib.rs", "big", 12.0), ("./src/lib.rs", "ok", 2.0)],
    );
    let (code, text) = tops(&fixture, &["gate", "--max-tier", "0"]);
    assert_eq!(code, Some(1), "{text}");
    let report = written(&fixture);
    let coverage = row(&report, "coverage");
    assert_eq!(at(coverage, "/verdict"), "fail", "{coverage}");
    assert_eq!(at(coverage, "/judged/line_pct"), &json!(80.0));
    let crap = row(&report, "crap");
    assert_eq!(at(crap, "/verdict"), "fail", "{crap}");
    assert_eq!(at(crap, "/judged/max"), &json!(12.0));
    assert_eq!(at(crap, "/judged/functions"), &json!(2));
    assert_eq!(at(crap, "/judged/over"), &json!(1));
}

#[test]
fn a_layer_that_takes_another_layers_run_says_which_and_shows_its_commands() {
    let fixture = fixture_with("took", &["coverage", "unit"]);
    good_summary(&fixture);
    let (code, text) = tops(&fixture, &["gate", "--max-tier", "0"]);
    assert_eq!(code, Some(0), "{text}");
    let report = written(&fixture);
    let unit = row(&report, "unit");
    assert_eq!(at(unit, "/took_from"), "coverage", "{unit}");
    assert_eq!(at(unit, "/argv"), at(row(&report, "coverage"), "/argv"));
    assert!(row(&report, "coverage").get("took_from").is_none());
}

#[test]
fn the_crap_layer_runs_in_process_with_no_argv_and_no_pin() {
    let fixture = fixture("pin");
    good_summary(&fixture);
    crap(&fixture, &[("./src/lib.rs", "parse", 2.0)]);
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(0), "{text}");
    let report = written(&fixture);
    let crap = row(&report, "crap");
    assert_eq!(at(crap, "/argv"), &json!([]));
    assert!(
        at(crap, "/tool_version")
            .as_str()
            .is_some_and(|version| version.starts_with("cargo-tops ")),
        "{crap}"
    );
}

#[test]
fn ratchet_coverage_listed_file_passes_and_unlisted_fails_the_floor() {
    let fixture = fixture("cov-ratchet");
    edit(&fixture, |doc| {
        set(doc, "", "enforce", Some(json!("ratchet")));
    });
    summary(
        &fixture,
        &[
            ("src/lib.rs", 70, 100, 100, 100),
            ("src/a.rs", 70, 100, 100, 100),
        ],
    );
    crap(&fixture, &[("./src/lib.rs", "ok", 1.0)]);
    let ledger = json!({
        "version": 2,
        "crate": "fixture",
        "functions": {},
        "coverage": {
            "crate_line": 70.0,
            "files": { "src/lib.rs": 70.0 }
        }
    });
    fs::write(
        fixture.repo.join("rust-tops-baseline.json"),
        format!("{}\n", serde_json::to_string_pretty(&ledger).expect("json")),
    )
    .expect("write v2");
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("src/a.rs") && text.contains("per_file_line_min_pct"),
        "{text}"
    );
    assert!(!text.contains("src/lib.rs line coverage"), "{text}");
}

#[test]
fn a_corrupt_ledger_is_a_coverage_problem_when_crap_did_not_run() {
    let fixture = fixture("cov-corrupt");
    edit(&fixture, |doc| {
        set(doc, "", "enforce", Some(json!("ratchet")));
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            if layer.get("id").and_then(Value::as_str) == Some("crap") {
                set(layer, "", "enabled", Some(Value::Bool(false)));
            }
        }
    });
    good_summary(&fixture);
    fs::write(fixture.repo.join("rust-tops-baseline.json"), "{not json\n").expect("write");
    let (code, text) = gate(&fixture);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("coverage: baseline"), "{text}");
    assert!(!text.contains("crap: baseline"), "{text}");
}

fn patch_git(fixture: &Fixture, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(&fixture.repo)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn patch_lcov(fixture: &Fixture, body: &str) {
    fs::write(fixture.reports.join("lcov.info"), body).expect("write lcov");
}

fn patch_git_base(fixture: &Fixture, head: Option<&str>) -> String {
    fs::create_dir_all(fixture.repo.join("src")).expect("src");
    fs::write(
        fixture.repo.join("src/lib.rs"),
        head.unwrap_or("pub fn one() -> u8 {\n    1\n}\n"),
    )
    .expect("lib");
    fs::write(fixture.repo.join(".gitignore"), "/target\n").expect("ignore");
    patch_git(fixture, &["init", "-q", "-b", "main"]);
    patch_git(fixture, &["add", "-A"]);
    patch_git(fixture, &["commit", "-q", "-m", "base"]);
    patch_git(fixture, &["rev-parse", "HEAD"])
}

fn patch_tops(fixture: &Fixture, args: &[&str], env: &[(&str, &str)]) -> (Option<i32>, String) {
    lints::write_strict_table(&fixture.repo);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.args(args).arg("--path").arg(&fixture.repo);
    cmd.env("PATH", stub_path(fixture))
        .env("REPORTS", &fixture.reports);
    cmd.env_remove("CARGO_TARGET_DIR");
    cmd.env_remove("CI");
    for (key, value) in env {
        cmd.env(key, value);
    }
    let out = cmd.output().expect("spawn cargo-tops");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code(), text)
}

#[test]
fn patch_floor_empty_diff_passes_with_empty_report() {
    let fixture = fixture_with("patch-empty", &["coverage"]);
    edit(&fixture, |doc| {
        set(
            doc,
            "/gates/coverage",
            "patch_line_min_pct",
            Some(json!(90)),
        )
    });
    good_summary(&fixture);
    let base = patch_git_base(&fixture, None);
    patch_lcov(&fixture, "SF:src/lib.rs\nDA:1,1\nend_of_record\n");
    let (code, text) = patch_tops(
        &fixture,
        &["gate", "--only", "coverage", "--base", &base],
        &[],
    );
    assert_eq!(code, Some(0), "{text}");
    let report = written(&fixture);
    let coverage = row(&report, "coverage");
    assert_eq!(at(coverage, "/verdict"), "pass", "{coverage}");
    assert_eq!(at(coverage, "/judged/patch/status"), "empty");
    assert_eq!(at(coverage, "/judged/patch/changed_lines"), 0);
    assert_eq!(at(coverage, "/judged/patch/pct"), &Value::Null);
    assert_eq!(at(coverage, "/judged/patch/floor"), 90.0);
    assert_eq!(at(coverage, "/judged/patch/base"), base.as_str());
    assert_eq!(at(coverage, "/judged/patch/base_source"), "flag");
}

#[test]
fn patch_floor_miss_names_lines_and_records_structured_patch() {
    let fixture = fixture_with("patch-miss", &["coverage"]);
    edit(&fixture, |doc| {
        set(
            doc,
            "/gates/coverage",
            "patch_line_min_pct",
            Some(json!(90)),
        )
    });
    good_summary(&fixture);
    patch_git_base(&fixture, Some("pub fn one() -> u8 {\n    1\n}\n"));
    fs::write(
        fixture.repo.join("src/lib.rs"),
        "pub fn one() -> u8 {\n    1\n}\n\npub fn two() -> u8 {\n    2\n}\n",
    )
    .expect("head");
    patch_git(&fixture, &["add", "-A"]);
    patch_git(&fixture, &["commit", "-q", "-m", "head"]);
    patch_lcov(
        &fixture,
        "SF:src/lib.rs\nDA:5,1\nDA:6,0\nDA:7,0\nend_of_record\n",
    );
    let (code, text) = patch_tops(
        &fixture,
        &["gate", "--only", "coverage", "--base", "HEAD~1"],
        &[],
    );
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("coverage: src/lib.rs patch coverage 33.33% (1 of 3 changed lines) is below gates.coverage.patch_line_min_pct 90; missed src/lib.rs:6, src/lib.rs:7"), "{text}");
    let report = written(&fixture);
    let coverage = row(&report, "coverage");
    assert_eq!(at(coverage, "/verdict"), "fail", "{coverage}");
    assert_eq!(at(coverage, "/judged/patch/status"), "judged");
    assert_eq!(at(coverage, "/judged/patch/changed_lines"), 3);
    assert_eq!(at(coverage, "/judged/patch/covered_lines"), 1);
    assert_eq!(
        at(coverage, "/judged/patch/missed"),
        &json!(["src/lib.rs:6", "src/lib.rs:7"])
    );
    assert_eq!(at(&report, "/problems/0"), &json!("coverage: src/lib.rs patch coverage 33.33% (1 of 3 changed lines) is below gates.coverage.patch_line_min_pct 90; missed src/lib.rs:6, src/lib.rs:7"));
}

#[test]
fn patch_floor_missing_and_unresolved_bases_fail_closed() {
    let fixture = fixture_with("patch-base", &["coverage"]);
    edit(&fixture, |doc| {
        set(
            doc,
            "/gates/coverage",
            "patch_line_min_pct",
            Some(json!(90)),
        )
    });
    good_summary(&fixture);
    patch_git_base(&fixture, None);
    patch_lcov(&fixture, "SF:src/lib.rs\nDA:1,1\nend_of_record\n");
    let (code, text) = patch_tops(&fixture, &["gate", "--only", "coverage"], &[("CI", "1")]);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("coverage: no patch base")
            && text.contains("--base")
            && text.contains("fetch-depth: 0"),
        "{text}"
    );
    let report = written(&fixture);
    assert_eq!(
        at(row(&report, "coverage"), "/judged/patch/status"),
        "not-evaluated"
    );
    assert_eq!(
        at(row(&report, "coverage"), "/judged/patch/base"),
        &Value::Null
    );
    let (code, text) = patch_tops(
        &fixture,
        &["gate", "--only", "coverage", "--base", "nope"],
        &[],
    );
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("nope") && text.contains("--base"), "{text}");
    assert_eq!(
        at(row(&written(&fixture), "coverage"), "/judged/patch/status"),
        "not-evaluated"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture covers absent lcov, exemption and advisory masking"
)]
fn patch_floor_missing_lcov_file_and_live_exemption_and_advisory() {
    let fixture = fixture_with("patch-missing", &["coverage"]);
    edit(&fixture, |doc| {
        set(
            doc,
            "/gates/coverage",
            "patch_line_min_pct",
            Some(json!(90)),
        )
    });
    good_summary(&fixture);
    let base = patch_git_base(&fixture, None);
    fs::write(
        fixture.repo.join("src/lib.rs"),
        "pub fn one() -> u8 {\n    1\n}\n// new\n",
    )
    .expect("head");
    patch_git(&fixture, &["add", "-A"]);
    patch_git(&fixture, &["commit", "-q", "-m", "head"]);
    patch_lcov(&fixture, "SF:src/other.rs\nDA:1,1\nend_of_record\n");
    let (code, text) = patch_tops(
        &fixture,
        &["gate", "--only", "coverage", "--base", &base],
        &[],
    );
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("src/lib.rs changed lines are not in lcov.info"),
        "{text}"
    );
    edit(&fixture, |doc| {
        set(
            doc,
            "/gates/coverage",
            "patch_line_min_pct",
            Some(json!(90)),
        );
        set(doc, "", "enforce", Some(json!("advisory")));
        set(
            doc,
            "",
            "advisory",
            Some(json!({"expires": "2999-01-01", "reason": "testing patch advisory"})),
        );
        set(
            doc,
            "",
            "exemptions",
            Some(
                json!([{"layer": "coverage", "path": "src/lib.rs", "owner": "core", "reason": "generated file covered elsewhere", "expires": "2999-01-01"}]),
            ),
        );
    });
    // A live coverage exemption skips the file's patch lines even when lcov is absent.
    patch_lcov(
        &fixture,
        "SF:src/lib.rs\nDA:1,0\nDA:2,0\nDA:3,0\nDA:4,0\nend_of_record\n",
    );
    let (code, text) = patch_tops(
        &fixture,
        &["gate", "--only", "coverage", "--base", &base],
        &[],
    );
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(
        at(row(&written(&fixture), "coverage"), "/judged/patch/status"),
        "empty"
    );
    // Remove exemption: live advisory records the problem but masks exit 0.
    edit(&fixture, |doc| set(doc, "", "exemptions", Some(json!([]))));
    let (code, text) = patch_tops(
        &fixture,
        &["gate", "--only", "coverage", "--base", &base],
        &[],
    );
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("NOT ENFORCED") && text.contains("patch coverage"),
        "{text}"
    );
    let report = written(&fixture);
    assert_eq!(at(&report, "/ok"), &json!(false));
    assert_eq!(at(&report, "/enforced"), &json!(false));
    assert_eq!(at(row(&report, "coverage"), "/verdict"), "fail");
    assert_eq!(
        at(row(&report, "coverage"), "/judged/patch/status"),
        "judged"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture covers ratchet binding and config boundary values"
)]
fn patch_floor_binds_under_ratchet_and_schema_boundaries_validate() {
    let fixture = fixture_with("patch-ratchet", &["coverage"]);
    edit(&fixture, |doc| {
        set(
            doc,
            "/gates/coverage",
            "patch_line_min_pct",
            Some(json!(90)),
        );
        set(doc, "", "enforce", Some(json!("ratchet")));
    });
    good_summary(&fixture);
    let base = patch_git_base(&fixture, None);
    fs::write(
        fixture.repo.join("rust-tops-baseline.json"),
        "{\n  \"version\": 2,\n  \"crate\": \"fixture\",\n  \"functions\": {}\n}\n",
    )
    .expect("baseline");
    fs::write(
        fixture.repo.join("src/lib.rs"),
        "pub fn one() -> u8 {\n    1\n}\n// new\n",
    )
    .expect("head");
    patch_git(&fixture, &["add", "-A"]);
    patch_git(&fixture, &["commit", "-q", "-m", "head"]);
    patch_lcov(&fixture, "SF:src/lib.rs\nDA:1,1\nend_of_record\n");
    let (code, text) = patch_tops(
        &fixture,
        &["gate", "--only", "coverage", "--base", &base],
        &[],
    );
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(
        at(row(&written(&fixture), "coverage"), "/judged/patch/status"),
        "empty"
    );
    // The changed comment line is executable only in LCOV; make line 4 executable and uncovered.
    patch_lcov(&fixture, "SF:src/lib.rs\nDA:1,1\nDA:4,0\nend_of_record\n");
    let (code, text) = patch_tops(
        &fixture,
        &["gate", "--only", "coverage", "--base", &base],
        &[],
    );
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("src/lib.rs:4"), "{text}");
    for (value, ok) in [(0, true), (100, true), (101, false), (-1, false)] {
        edit(&fixture, |doc| {
            set(
                doc,
                "/gates/coverage",
                "patch_line_min_pct",
                Some(json!(value)),
            );
            set(doc, "", "exemptions", Some(json!([])));
            set(doc, "", "enforce", Some(json!("hard")));
            set(doc, "", "advisory", None);
            set(doc, "", "baseline", None);
        });
        let (code, text) = patch_tops(&fixture, &["check"], &[]);
        assert_eq!(code, if ok { Some(0) } else { Some(2) }, "{value}: {text}");
        if !ok {
            assert!(text.contains("patch_line_min_pct"), "{value}: {text}");
        }
    }
}
