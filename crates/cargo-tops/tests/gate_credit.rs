//! A credited `property` or `acceptance` layer passes only when the credited
//! run's nextest JUnit report holds a passed test with a `::` segment of its
//! name starting with the layer's `test_filter` (PROTOCOL.md §6, §9).
//!
//! Cargo and its plugins are stubs. The cargo stub plays the coverage run:
//! it writes the JUnit report the test put in the fixture's `reports/` to
//! `target/nextest/ci/junit.xml` in the repo, the way nextest does, and
//! writes no report when the test left none. Only the layers the protocol
//! requires of a library-core instance, plus the one under test, are on.
#[path = "support/lints.rs"]
mod lints;
mod support;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
pub(crate) use support::scratch;

use serde_json::{json, Value};

/// Answers `crap --version` and `metadata`, copies the stand-in reports the
/// way the floors tests do, and, for `llvm-cov nextest`, plays nextest: the
/// JUnit report in `$REPORTS/junit.xml` goes to the path nextest uses.
const CARGO_STUB: &str = r#"#!/bin/sh
case "$1 $2" in
  "nextest --version") echo "cargo-nextest 0.9.145 (stub)"; exit 0 ;;
  "llvm-cov --version") echo "cargo-llvm-cov 0.9.1"; exit 0 ;;
  "mutants --version") echo "cargo-mutants 27.1.0"; exit 0 ;;
  "crap --version") echo "cargo-crap 0.9.0"; exit 0 ;;
  "deny --version") echo "cargo-deny 0.18.9"; exit 0 ;;
  "fuzz --version") echo "cargo-fuzz 0.13.2"; exit 0 ;;
  "kani --version") echo "Kani Rust Verifier 0.68.0 (cargo plugin)"; exit 0 ;;
  "clippy --version") echo "clippy 0.1.99 (stub)"; exit 0 ;;
  "fmt --version") echo "rustfmt 1.10.0-stable (stub)"; exit 0 ;;
esac
if [ "$1" = metadata ]; then cat "$REPORTS/metadata.json"; exit 0; fi
case "$*" in "nextest run"*--no-tests=fail*) [ -f "$REPORTS/nextest-exit" ] && exit "$(cat "$REPORTS/nextest-exit")" ;; esac
if [ "$1 $2" = "llvm-cov nextest" ] && [ -f "$REPORTS/coverage-fails" ]; then exit 1; fi
if [ "$1 $2" = "llvm-cov nextest" ] && [ -f "$REPORTS/junit.xml" ]; then
  mkdir -p "$REPORTS/../repo/target/nextest/ci"
  cp "$REPORTS/junit.xml" "$REPORTS/../repo/target/nextest/ci/junit.xml"
  [ -f "$REPORTS/stale-report" ] && touch -t 200001010000 "$REPORTS/../repo/target/nextest/ci/junit.xml"
fi
prev=
for arg in "$@"; do
  case $prev in
    --output-path | --output)
      mkdir -p "$(dirname "$arg")"
      name=$(basename "$arg")
      if [ -f "$REPORTS/$name" ]; then cp "$REPORTS/$name" "$arg"; else printf 'lcov\n' > "$arg"; fi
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

/// A library-core instance named `fixture` with coverage, the layers the
/// protocol requires of the class, and `extra` on, and coverage's JUnit
/// report `junit` (or none).
fn fixture(name: &str, extra: &[&str], junit: Option<&str>) -> Fixture {
    let scratch =
        support::scratch::Scratch::temp(&format!("cargo-tops-credit-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let fixture = Fixture {
        repo: root.join("repo"),
        bin: root.join("bin"),
        reports: root.join("reports"),
        root,
        _scratch: scratch,
    };
    for dir in [&fixture.bin, &fixture.reports] {
        fs::create_dir_all(dir).expect("mkdir");
    }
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
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.toml");
    stage_tools_and_reports(&fixture, junit);
    enable_only(&fixture, extra);
    fs::write(
        fixture.repo.join("rust-tops-baseline.json"),
        "{\n  \"version\": 2,\n  \"crate\": \"fixture\",\n  \"functions\": {}\n}\n",
    )
    .expect("write empty v2 baseline");
    fixture
}

/// The tool stubs, the coverage summary, and coverage's JUnit report.
fn stage_tools_and_reports(fixture: &Fixture, junit: Option<&str>) {
    stub(&fixture.bin, "cargo", CARGO_STUB);
    support::stub_rustc(&fixture.bin);
    for plugin in [
        "cargo-llvm-cov",
        "cargo-crap",
        "cargo-nextest",
        "cargo-deny",
    ] {
        stub(&fixture.bin, plugin, "#!/bin/sh\nexit 0\n");
    }
    fs::write(
        fixture.reports.join("coverage.json"),
        json!({"type": "llvm.coverage.json.export", "data": [{"files": [
            {"filename": "src/lib.rs", "summary": {
                "lines": {"covered": 100, "count": 100},
                "regions": {"covered": 100, "count": 100}}}]}]})
        .to_string(),
    )
    .expect("write summary");
    if let Some(xml) = junit {
        fs::write(fixture.reports.join("junit.xml"), xml).expect("write junit");
    }
}

/// Coverage, the required layers and `extra` on; every other layer off.
fn enable_only(fixture: &Fixture, extra: &[&str]) {
    edit(fixture, |doc| {
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            let id = layer.get("id").and_then(Value::as_str).unwrap_or_default();
            let on =
                matches!(id, "coverage" | "security-advisory" | "property") || extra.contains(&id);
            layer
                .as_object_mut()
                .expect("a layer is an object")
                .insert("enabled".to_string(), Value::Bool(on));
        }
    });
}

/// Sets `gates.<layer>.test_filter`.
fn set_filter(fixture: &Fixture, layer: &str, filter: &str) {
    edit(fixture, |doc| {
        let gates = doc
            .get_mut("gates")
            .and_then(Value::as_object_mut)
            .expect("gates");
        gates
            .entry(layer.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("a gate is an object")
            .insert("test_filter".to_string(), json!(filter));
    });
}

fn edit(fixture: &Fixture, change: impl FnOnce(&mut Value)) {
    let path = fixture.repo.join("rust-tops.yaml");
    let mut doc: Value =
        serde_saphyr::from_str(&fs::read_to_string(&path).expect("read")).expect("yaml");
    change(&mut doc);
    fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write yaml");
}

/// A JUnit report holding these tests, each `(name, passed)`.
fn junit(tests: &[(&str, bool)]) -> String {
    let cases: String = tests
        .iter()
        .map(|&(name, passed)| {
            if passed {
                format!("<testcase name=\"{name}\" classname=\"fixture\" time=\"0.01\"/>")
            } else {
                format!(
                    "<testcase name=\"{name}\" classname=\"fixture\" time=\"0.01\">\
                     <failure message=\"boom\"/></testcase>"
                )
            }
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"nextest-run\">\
         <testsuite name=\"fixture\">{cases}</testsuite></testsuites>"
    )
}

/// The `problems` of the `report.json` the last gate run wrote.
fn problems(fixture: &Fixture) -> Vec<String> {
    let report =
        fs::read_to_string(fixture.repo.join("target/rust-tops/report.json")).expect("report.json");
    let report: Value = serde_json::from_str(&report).expect("report json");
    report
        .get("problems")
        .and_then(Value::as_array)
        .map(|all| {
            all.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The gate, and the verdict and detail `report.json` gives `layer`.
fn gate(fixture: &Fixture, layer: &str) -> (Option<i32>, String, String, String) {
    lints::write_strict_table(&fixture.repo);
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(fixture.bin.clone()).chain(std::env::split_paths(&inherited));
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate", "--max-tier", "2", "--path"])
        .arg(&fixture.repo)
        .env("PATH", std::env::join_paths(dirs).expect("PATH"))
        .env("REPORTS", &fixture.reports)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("spawn cargo-tops");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report = fs::read_to_string(fixture.repo.join("target/rust-tops/report.json"))
        .expect("the gate wrote report.json");
    let report: Value = serde_json::from_str(&report).expect("report json");
    let row = report
        .get("layers")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("id").and_then(Value::as_str) == Some(layer))
        })
        .expect("the layer has a row");
    let field = |key: &str| {
        row.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    (out.status.code(), text, field("verdict"), field("detail"))
}

/// Whether the coverage layer stays on for a credited-run fixture.
#[derive(Clone, Copy)]
enum Coverage {
    On,
    Off,
}

/// Keeps `security-advisory`, `property` and optionally `coverage` on,
/// `layer` on, and every other layer off.
fn enable_test_layer(fixture: &Fixture, layer: &str, coverage: Coverage) {
    edit(fixture, |doc| {
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for entry in layers.expect("layers") {
            let id = entry.get("id").and_then(Value::as_str).unwrap_or_default();
            let on = match id {
                "security-advisory" | "property" => true,
                "coverage" => matches!(coverage, Coverage::On),
                _ => id == layer,
            };
            entry
                .as_object_mut()
                .expect("a layer is an object")
                .insert("enabled".to_string(), Value::Bool(on));
        }
    });
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "table over snapshot and compile-fail filters, credit, custom filters and NO_MATCH"
)]
fn snapshot_and_compile_fail_credit_the_coverage_run_with_their_own_filters() {
    for (layer, key, default_test, custom_test, custom_filter) in [
        (
            "snapshot",
            "snapshot",
            "snapshot_frame_golden",
            "snap_frame_golden",
            "snap_",
        ),
        (
            "compile-fail",
            "compile_fail",
            "compile_fail_ui",
            "cf_ui",
            "cf_",
        ),
    ] {
        let passing = junit(&[("property_ok", true), (default_test, true)]);
        let credited = fixture(&format!("credit-{layer}"), &[], Some(&passing));
        enable_test_layer(&credited, layer, Coverage::On);
        let (code, text, verdict, _) = gate(&credited, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(0), "pass"),
            "{layer}: {text}"
        );
        assert!(
            text.contains(&format!(
                "[{layer}] took the coverage run's outcome: passed"
            )),
            "{text}"
        );

        let custom = fixture(
            &format!("filter-{layer}"),
            &[],
            Some(&junit(&[("property_ok", true), (custom_test, true)])),
        );
        enable_test_layer(&custom, layer, Coverage::On);
        set_filter(&custom, key, custom_filter);
        let (code, text, verdict, _) = gate(&custom, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(0), "pass"),
            "{layer}: {text}"
        );

        set_filter(&credited, key, "no_such_prefix");
        let (code, text, verdict, detail) = gate(&credited, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(1), "fail"),
            "{layer}: {text}"
        );
        assert!(detail.contains("no test matches"), "{detail}");
        assert!(
            detail.contains(&format!("gates.{key}.test_filter")),
            "{detail}"
        );
        assert!(
            text.contains(&format!(
                "[{layer}] took the coverage run, but it is no credit: {detail}"
            )),
            "{text}"
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "table over snapshot and compile-fail failed, missing and stale evidence"
)]
fn snapshot_and_compile_fail_fail_closed_on_failed_missing_or_stale_evidence() {
    for (layer, default_test) in [
        ("snapshot", "snapshot_frame_golden"),
        ("compile-fail", "compile_fail_ui"),
    ] {
        let failed = fixture(
            &format!("failed-{layer}"),
            &[],
            Some(&junit(&[("property_ok", true), (default_test, false)])),
        );
        enable_test_layer(&failed, layer, Coverage::On);
        excuse(&failed, layer, "**", "2099-01-01");
        let (code, text, verdict, detail) = gate(&failed, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(1), "fail"),
            "{layer}: {text}"
        );
        assert!(!text.contains("exempt"), "{layer}: {text}");
        assert!(
            detail.contains("failed or was skipped"),
            "{layer}: {detail}"
        );

        let missing = fixture(&format!("missing-{layer}"), &[], None);
        enable_test_layer(&missing, layer, Coverage::On);
        excuse(&missing, layer, "**", "2099-01-01");
        let (code, text, verdict, detail) = gate(&missing, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(1), "fail"),
            "{layer}: {text}"
        );
        assert!(!text.contains("exempt"), "{layer}: {text}");
        assert!(detail.contains("[profile.ci.junit]"), "{layer}: {detail}");

        let stale = fixture(
            &format!("stale-{layer}"),
            &[],
            Some(&junit(&[("property_ok", true), (default_test, true)])),
        );
        enable_test_layer(&stale, layer, Coverage::On);
        excuse(&stale, layer, "**", "2099-01-01");
        fs::write(stale.reports.join("stale-report"), "").expect("mark stale");
        let (code, text, verdict, detail) = gate(&stale, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(1), "fail"),
            "{layer}: {text}"
        );
        assert!(!text.contains("exempt"), "{layer}: {text}");
        assert!(
            detail.contains("not written during the credited run"),
            "{layer}: {detail}"
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "table over snapshot and compile-fail own runs and presence exemptions"
)]
fn snapshot_and_compile_fail_run_themselves_out_of_coverage_and_honor_presence_records() {
    for (layer, filter) in [("snapshot", "snapshot"), ("compile-fail", "compile_fail")] {
        let fixture = fixture(&format!("own-{layer}"), &[], None);
        enable_test_layer(&fixture, layer, Coverage::Off);
        let exits = |code: &str| {
            fs::write(fixture.reports.join("nextest-exit"), code).expect("write");
        };
        let (code, text, verdict, _) = gate(&fixture, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(0), "pass"),
            "{layer}: {text}"
        );
        assert!(
            text.contains(&format!("==> [{layer}] cargo nextest run")),
            "{layer}: {text}"
        );
        assert!(
            text.contains(&format!("test(/(^|::){filter}/)")),
            "{layer}: {text}"
        );

        exits("4");
        let (code, text, verdict, _) = gate(&fixture, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(1), "fail"),
            "{layer}: {text}"
        );
        excuse(&fixture, "property", "**", "2099-01-01");
        excuse(&fixture, layer, "**", "2099-01-01");
        let (code, text, verdict, detail) = gate(&fixture, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(0), "exempt"),
            "{layer}: {text}"
        );
        assert!(
            detail.contains(&format!(
                "no test matches `{filter}`; excused by the {layer} exemption \
                 (path **, owner fixture, expires 2099-01-01): no test is written yet"
            )),
            "{layer}: {detail}"
        );
        assert!(
            text.contains(&format!("[{layer}] exempt: ")),
            "{layer}: {text}"
        );

        exits("100");
        let (code, text, verdict, _) = gate(&fixture, layer);
        assert_eq!(
            (code, verdict.as_str()),
            (Some(1), "fail"),
            "{layer}: {text}"
        );
        assert!(!text.contains("exempt"), "{layer}: {text}");
    }
}

#[test]
fn snapshot_and_compile_fail_presence_records_are_validated_and_expire() {
    for (layer, default_test) in [
        ("snapshot", "snapshot_frame_golden"),
        ("compile-fail", "compile_fail_ui"),
    ] {
        let malformed = fixture(&format!("part-{layer}"), &[], None);
        excuse(&malformed, layer, "src/**", "2099-01-01");
        for command in ["check", "gate"] {
            let (code, text) = run_tops(&malformed, command);
            assert_eq!(code, Some(2), "{layer} {command}: {text}");
            assert!(
                text.contains(&format!(
                    "exemptions: the {layer} record for path \"src/**\""
                )),
                "{layer} {command}: {text}"
            );
        }
        let expired = fixture(
            &format!("expired-{layer}"),
            &[],
            Some(&junit(&[("property_ok", true), (default_test, true)])),
        );
        enable_test_layer(&expired, layer, Coverage::On);
        excuse(&expired, layer, "**", "2020-01-01");
        let (code, text, _, _) = gate(&expired, layer);
        assert_eq!(code, Some(1), "{layer}: {text}");
        let problems = problems(&expired);
        assert!(
            problems.iter().any(|p| p.contains("expired on 2020-01-01")),
            "{layer}: {problems:?}"
        );
    }
}

#[test]
fn a_2_0_0_instance_without_the_new_gates_is_valid_with_default_filters() {
    let fixture = fixture(
        "compat200",
        &[],
        Some(&junit(&[("property_ok", true), ("snapshot_golden", true)])),
    );
    edit(&fixture, |doc| {
        if let Some(gates) = doc.get_mut("gates").and_then(Value::as_object_mut) {
            gates.remove("snapshot");
            gates.remove("compile_fail");
        }
        let version = doc.pointer_mut("/protocol/version").expect("a version");
        *version = json!("2.0.0");
    });
    enable_test_layer(&fixture, "snapshot", Coverage::On);
    let (code, text) = run_tops(&fixture, "check");
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("matches rust-tops 2.0.0"), "{text}");
    let (code, text, verdict, _) = gate(&fixture, "snapshot");
    assert_eq!((code, verdict.as_str()), (Some(0), "pass"), "{text}");
}

#[test]
fn a_coverage_run_with_no_property_test_fails_property() {
    let fixture = fixture("none", &[], Some(&junit(&[("plain", true)])));
    let (code, text, verdict, detail) = gate(&fixture, "property");
    assert_eq!(code, Some(1), "{text}");
    assert_eq!(verdict, "fail", "{text}");
    assert!(detail.contains("`property`"), "{detail}");
    assert!(detail.contains("target/nextest/ci/junit.xml"), "{detail}");
    // The failure line and `problems` say the same, and never blame coverage.
    let problems = problems(&fixture);
    assert!(
        problems.iter().any(|p| p == &format!("property: {detail}")),
        "{problems:?}"
    );
    assert!(
        !problems.iter().any(|p| p.contains("run it took is")),
        "{problems:?}"
    );
    assert!(
        text.contains(&format!(
            "[property] took the coverage run, but it is no credit: {detail}"
        )),
        "{text}"
    );
    assert!(!text.contains("run it took is"), "{text}");
}

#[test]
fn a_property_test_in_the_coverage_run_passes_property() {
    let fixture = fixture("some", &[], Some(&junit(&[("property_roundtrip", true)])));
    let (code, text, verdict, _) = gate(&fixture, "property");
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(verdict, "pass", "{text}");
}

#[test]
fn a_failed_property_test_is_not_evidence() {
    let fixture = fixture(
        "failed",
        &[],
        Some(&junit(&[("property_roundtrip", false)])),
    );
    let (code, _, verdict, detail) = gate(&fixture, "property");
    assert_ne!(code, Some(0));
    assert_eq!(verdict, "fail");
    assert!(detail.contains("failed or was skipped"), "{detail}");
}

#[test]
fn a_missing_junit_report_fails_and_names_the_setting() {
    let fixture = fixture("nojunit", &[], None);
    let (code, text, verdict, detail) = gate(&fixture, "property");
    assert_eq!(code, Some(1), "{text}");
    assert_eq!(verdict, "fail", "{text}");
    assert!(detail.contains("[profile.ci.junit]"), "{detail}");
    let problems = problems(&fixture);
    assert!(
        problems.iter().any(|p| p == &format!("property: {detail}")),
        "{problems:?}"
    );
    assert!(
        text.contains("but it is no credit: no JUnit report at"),
        "{text}"
    );
}

#[test]
fn a_failed_coverage_run_fails_property_without_reading_evidence() {
    let fixture = fixture("covfail", &[], Some(&junit(&[("property_ok", true)])));
    fs::write(fixture.reports.join("coverage-fails"), "").expect("mark");
    let (code, text, verdict, detail) = gate(&fixture, "property");
    assert_eq!(code, Some(1), "{text}");
    assert_eq!(verdict, "fail");
    // Coverage really failed, so the problem blames it, and no evidence
    // text is given for a run that never produced any.
    assert!(!detail.contains("JUnit"), "{detail}");
    assert!(problems(&fixture)
        .iter()
        .any(|p| p.contains("run it took is Failed")));
}

#[test]
fn unit_and_integration_need_no_matching_test() {
    let fixture = fixture(
        "unit",
        &["unit", "integration"],
        Some(&junit(&[("property_ok", true)])),
    );
    for layer in ["unit", "integration"] {
        let (_, text, verdict, _) = gate(&fixture, layer);
        assert_eq!(verdict, "pass", "{layer}: {text}");
    }
}

#[test]
fn a_custom_test_filter_is_honoured() {
    let tests = junit(&[("prop_roundtrip", true)]);
    let fixture = fixture("filter", &[], Some(&tests));
    set_filter(&fixture, "property", "prop_");
    let (code, text, verdict, _) = gate(&fixture, "property");
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(verdict, "pass", "{text}");
    // The default filter finds nothing in a report that names only `prop_`.
    set_filter(&fixture, "property", "property");
    let (_, _, verdict, detail) = gate(&fixture, "property");
    assert_eq!(verdict, "fail");
    assert!(detail.contains("`property`"), "{detail}");
}

#[test]
fn acceptance_follows_the_same_rule_with_its_own_filter() {
    let with = fixture(
        "accept-pass",
        &["acceptance"],
        Some(&junit(&[
            ("property_a", true),
            ("acceptance_journey", true),
        ])),
    );
    let (code, text, verdict, _) = gate(&with, "acceptance");
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(verdict, "pass", "{text}");

    let without = fixture(
        "accept-fail",
        &["acceptance"],
        Some(&junit(&[("property_a", true)])),
    );
    let (code, text, verdict, detail) = gate(&without, "acceptance");
    assert_eq!(code, Some(1), "{text}");
    assert_eq!(verdict, "fail", "{text}");
    assert!(detail.contains("`acceptance`"), "{detail}");

    set_filter(&without, "acceptance", "property");
    let (_, _, verdict, _) = gate(&without, "acceptance");
    assert_eq!(verdict, "pass", "its own filter, not property's");
}

/// A whole-crate record for `layer`, over `path`, that expires on `expires`.
fn excuse(fixture: &Fixture, layer: &str, path: &str, expires: &str) {
    edit(fixture, |doc| {
        let record = json!({
            "path": path,
            "layer": layer,
            "owner": "fixture",
            "reason": "no test is written yet",
            "expires": expires,
        });
        doc.as_object_mut()
            .expect("an object")
            .entry("exemptions")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("a list")
            .push(record);
    });
}

const NAMED: &str =
    "the property exemption (path **, owner fixture, expires 2099-01-01): no test is written yet";

#[test]
fn a_live_record_excuses_a_missing_property_test_and_says_so() {
    let fixture = fixture("excused", &[], Some(&junit(&[("plain", true)])));
    excuse(&fixture, "property", "**", "2099-01-01");
    let (code, text, verdict, detail) = gate(&fixture, "property");
    assert_eq!((code, verdict.as_str()), (Some(0), "exempt"), "{text}");
    let said = format!("no test matches `property`; excused by {NAMED}");
    assert_eq!(detail, said);
    for line in ["[property] exempt: ", "exempt: [property] "] {
        assert!(text.contains(&format!("{line}{said}")), "{text}");
    }
    assert!(!text.contains("[property] took the coverage run"), "{text}");
    // A layer that took another's run ran no command to leave out of the count.
    assert!(!text.contains("exempt (counted"), "{text}");
    assert_eq!(problems(&fixture), Vec::<String>::new());
}

/// Each law's name, status and verdict in the last gate's report.
fn law_verdicts(fixture: &Fixture) -> Vec<(Option<Value>, Option<Value>, Option<Value>)> {
    let raw =
        fs::read_to_string(fixture.repo.join("target/rust-tops/report.json")).expect("report.json");
    let report: Value = serde_json::from_str(&raw).expect("report json");
    report
        .get("laws")
        .and_then(Value::as_array)
        .expect("laws")
        .iter()
        .map(|law| {
            (
                law.get("law").cloned(),
                law.get("status").cloned(),
                law.get("verdict").cloned(),
            )
        })
        .collect()
}

#[test]
fn no_law_reads_more_into_an_excused_layer_than_into_a_passed_one() {
    let excused = fixture("excused-laws", &["laws"], Some(&junit(&[("plain", true)])));
    excuse(&excused, "property", "**", "2099-01-01");
    let passing = junit(&[("property_roundtrip", true)]);
    let passed = fixture("excused-laws-pass", &["laws"], Some(&passing));
    let (code, text, verdict, _) = gate(&excused, "property");
    assert_eq!(verdict, "exempt", "{text}");
    let (passed_code, passed_text, verdict, _) = gate(&passed, "property");
    assert_eq!(verdict, "pass", "{passed_text}");
    assert_eq!(code, passed_code, "{text}");
    assert_eq!(problems(&excused), problems(&passed));
    assert_eq!(law_verdicts(&excused), law_verdicts(&passed));
}

#[test]
fn a_record_excuses_only_the_absence_of_a_test() {
    // A matching test that fails still fails, and one that passes still passes.
    for (name, passed, code, verdict) in [
        ("excused-failing", false, 1, "fail"),
        ("excused-passing", true, 0, "pass"),
    ] {
        let fixture = fixture(name, &[], Some(&junit(&[("property_x", passed)])));
        excuse(&fixture, "property", "**", "2099-01-01");
        let (got, text, row, _) = gate(&fixture, "property");
        assert_eq!((got, row.as_str()), (Some(code), verdict), "{name}: {text}");
        assert!(!text.contains("exempt"), "{name}: {text}");
    }
    // A report that is not there is not a missing test.
    let unread = fixture("excused-unread", &[], None);
    excuse(&unread, "property", ".", "2099-01-01");
    let (code, text, verdict, _) = gate(&unread, "property");
    assert_eq!((code, verdict.as_str()), (Some(1), "fail"), "{text}");
    // A record for the other layer excuses nothing here.
    let other = fixture("excused-other", &[], Some(&junit(&[("plain", true)])));
    excuse(&other, "acceptance", "**", "2099-01-01");
    let (code, text, verdict, _) = gate(&other, "property");
    assert_eq!((code, verdict.as_str()), (Some(1), "fail"), "{text}");
}

#[test]
fn an_expired_record_excuses_nothing_and_fails_the_gate() {
    let fixture = fixture("excused-expired", &[], Some(&junit(&[("plain", true)])));
    excuse(&fixture, "property", "**", "2020-01-01");
    let (code, text, verdict, _) = gate(&fixture, "property");
    assert_eq!((code, verdict.as_str()), (Some(1), "fail"), "{text}");
    let problems = problems(&fixture);
    assert!(
        problems.iter().any(|p| p.contains("expired on 2020-01-01")),
        "{problems:?}"
    );
}

#[test]
fn a_property_layer_that_runs_itself_is_excused_only_when_no_test_is_selected() {
    let fixture = fixture("excused-own", &["unit"], None);
    edit(&fixture, |doc| {
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.expect("layers") {
            if layer.get("id").and_then(Value::as_str) == Some("coverage") {
                layer
                    .as_object_mut()
                    .expect("a layer")
                    .insert("enabled".into(), Value::Bool(false));
            }
        }
    });
    // Only the selecting run takes this code; `unit` passes.
    let exits = |code: &str| {
        fs::write(fixture.reports.join("nextest-exit"), code).expect("write");
    };
    exits("4");
    let (_, text, verdict, _) = gate(&fixture, "property");
    assert_eq!(verdict, "fail", "{text}");
    excuse(&fixture, "property", "**", "2099-01-01");
    let (code, text, verdict, detail) = gate(&fixture, "property");
    assert_eq!((code, verdict.as_str()), (Some(0), "exempt"), "{text}");
    assert!(detail.contains(NAMED), "{detail}");
    assert!(text.contains("1 exempt (counted for no law)"), "{text}");
    // A matching test that fails.
    exits("100");
    let (code, text, verdict, _) = gate(&fixture, "property");
    assert_eq!((code, verdict.as_str()), (Some(1), "fail"), "{text}");
}

#[test]
fn a_presence_record_for_part_of_the_crate_is_a_config_error() {
    let fixture = fixture("excused-part", &[], None);
    excuse(&fixture, "property", "src/**", "2099-01-01");
    for command in ["check", "gate"] {
        let (code, text) = run_tops(&fixture, command);
        assert_eq!(code, Some(2), "{command}: {text}");
        assert!(
            text.contains("exemptions: the property record for path \"src/**\""),
            "{command}: {text}"
        );
    }
}

/// Sets the protocol version the instance declares.
fn declare(fixture: &Fixture, version: &str) {
    edit(fixture, |doc| {
        let slot = doc.pointer_mut("/protocol/version").expect("a version");
        *slot = json!(version);
    });
}

#[test]
fn a_1_5_0_instance_is_rejected_by_the_protocol_2_0_0_loader() {
    let fixture = fixture("excused-1-5-0", &[], Some(&junit(&[("plain", true)])));
    declare(&fixture, "1.5.0");
    for command in ["check", "gate"] {
        let (code, text) = run_tops(&fixture, command);
        assert_eq!(code, Some(2), "{command}: {text}");
        assert!(
            text.contains("rust-tops.yaml is protocol 1.5.0; cargo-tops 0.12.0 implements 2.1.0. Run cargo tops migrate --path "),
            "{command}: {text}"
        );
        assert!(!text.contains("does not match schema"), "{command}: {text}");
    }
}

/// `check` or `gate` on the fixture: the exit code and what it printed.
fn run_tops(fixture: &Fixture, command: &str) -> (Option<i32>, String) {
    lints::write_strict_table(&fixture.repo);
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([command, "--path"])
        .arg(&fixture.repo)
        .output()
        .expect("spawn cargo-tops");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    (out.status.code(), text)
}

#[test]
fn a_test_filter_outside_the_name_characters_is_refused_with_exit_2() {
    let fixture = fixture("badfilter", &[], None);
    for (layer, filter) in [
        ("property", "p::prop"),
        ("property", "a.b"),
        ("property", "a b"),
        ("property", "a/b"),
        ("property", "\\"),
        ("property", ""),
        ("acceptance", "x::"),
        ("snapshot", "snap::x"),
        ("snapshot", "a-b"),
        ("snapshot", ""),
        ("compile_fail", "cf::x"),
        ("compile_fail", "a b"),
        ("compile_fail", ""),
    ] {
        set_filter(&fixture, layer, filter);
        for command in ["check", "gate"] {
            let (code, text) = run_tops(&fixture, command);
            assert_eq!(code, Some(2), "{command} {layer} {filter:?}: {text}");
            assert!(
                text.contains("test_filter"),
                "{command} {layer} {filter:?}: {text}"
            );
        }
        set_filter(&fixture, layer, "prop_09");
    }
    let (code, text) = run_tops(&fixture, "check");
    assert_eq!(code, Some(0), "{text}");
}

/// The kit holds the property tests its own `property` layer credits. A
/// test cannot run the plant (remove `tests/property.rs` and the example
/// crate's `property_*` tests, then gate: `property` fails; restore only
/// `tests/property.rs`: it passes). It guards what the plant relies on: the
/// file has at least three proptest properties, each starting with
/// `property`, and no other test in this crate starts a name segment with
/// `property`, so the file is what the layer's evidence rests on here.
#[test]
fn the_kit_has_at_least_three_property_tests() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source =
        fs::read_to_string(root.join("tests/property.rs")).expect("the kit's tests/property.rs");
    let named = source.matches("fn property_").count();
    assert!(named >= 3, "{named} property tests");
    assert!(source.contains("proptest!"), "they use proptest");
    assert!(manifest_has_proptest(root), "proptest is a dev-dependency");
    let strays = tests_named_property_elsewhere(root);
    assert!(
        strays.is_empty(),
        "other kit tests start with property: {strays:?}"
    );
}

fn manifest_has_proptest(root: &Path) -> bool {
    fs::read_to_string(root.join("Cargo.toml")).is_ok_and(|text| text.contains("proptest"))
}

/// `#[test]` functions in this crate, outside `tests/property.rs`, whose
/// name starts with `property`.
fn tests_named_property_elsewhere(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for dir in ["src", "tests"] {
        let mut stack = vec![root.join(dir)];
        while let Some(path) = stack.pop() {
            if path.is_dir() {
                stack.extend(
                    fs::read_dir(&path)
                        .expect("read dir")
                        .flatten()
                        .map(|e| e.path()),
                );
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && path.file_name().is_some_and(|name| name != "property.rs")
            {
                let text = fs::read_to_string(&path).unwrap_or_default();
                let mut is_test = false;
                for line in text.lines().map(str::trim_start) {
                    if line.starts_with("fn property") && is_test {
                        found.push(format!("{}: {}", path.display(), line));
                    }
                    if line.starts_with("#[test]") {
                        is_test = true;
                    } else if !line.starts_with("#[") {
                        is_test = false;
                    }
                }
            }
        }
    }
    found
}
