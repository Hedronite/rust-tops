//! Tier B behavioral conformance tests mapped by `conformance/cli-map.toml`
//! against `tops-core/conformance/cli-scenarios.json` (`TC-01`..`TC-30`).
#[path = "support/lints.rs"]
mod lints;
mod support;
pub(crate) use support::scratch;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_cargo-tops");
const SCENARIOS: &str = include_str!("../../../tops-core/conformance/cli-scenarios.json");
const CLI_MAP: &str = include_str!("../../../conformance/cli-map.toml");
const SELF_SRC: &str = include_str!("tops_core_conformance.rs");

const CARGO_STUB: &str = r#"#!/bin/sh
case "$1 $2" in
  "nextest --version") echo "cargo-nextest 0.9.145 (stub)"; exit 0 ;;
  "llvm-cov --version") echo "cargo-llvm-cov 0.9.1"; exit 0 ;;
  "mutants --version") echo "cargo-mutants 27.1.0"; exit 0 ;;
  "crap --version") echo "cargo-crap 0.9.0"; exit 0 ;;
  "deny --version") echo "cargo-deny ${DENY_STUB_VER:-0.18.9}"; exit 0 ;;
  "clippy --version") echo "clippy 0.1.99 (stub)"; exit 0 ;;
  "fmt --version") echo "rustfmt 1.10.0-stable (stub)"; exit 0 ;;
esac
case "$*" in *--version) echo "stub-tool 1.2.3"; exit 0 ;; esac
if [ -n "${CARGO_STUB_FAIL:-}" ]; then
  case "$*" in *"$CARGO_STUB_FAIL"*) exit 1 ;; esac
fi
if [ "$1" = "llvm-cov" ] && [ -n "${TC_JUNIT:-}" ]; then
  mkdir -p target/nextest/ci
  cp "$TC_JUNIT" target/nextest/ci/junit.xml
fi
if [ "$1" = "llvm-cov" ] && [ -n "${TC_COV_JSON:-}" ]; then
  mkdir -p target/rust-tops
  cp "$TC_COV_JSON" target/rust-tops/coverage.json
fi
if [ "$1" = "llvm-cov" ] && [ -n "${TC_LCOV:-}" ]; then
  mkdir -p target/rust-tops
  cp "$TC_LCOV" target/rust-tops/lcov.info
fi
exit 0
"#;

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
    _scratch: support::scratch::Scratch,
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

fn fixture(name: &str) -> Fixture {
    let scratch = support::scratch::Scratch::temp(&format!("tc-conf-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let repo = root.join("repo");
    let bin = root.join("bin");
    fs::create_dir_all(repo.join("src")).expect("mkdir src");
    fs::create_dir_all(&bin).expect("mkdir bin");
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .expect("Cargo.toml");
    fs::write(repo.join("src/lib.rs"), "pub fn one() -> u32 { 1 }\n").expect("lib.rs");
    let init = Command::new(BIN)
        .env_remove("CARGO_TARGET_DIR")
        .args([
            "init",
            "--class",
            "binary-cli",
            "--name",
            "fixture",
            "--path",
        ])
        .arg(&repo)
        .output()
        .expect("init");
    assert!(init.status.success(), "init failed: {:?}", init.status);
    stub(&bin, "cargo", CARGO_STUB);
    support::stub_rustc(&bin);
    stub(&bin, "cargo-deny", "#!/bin/sh\nexit 0\n");
    stub(&bin, "cargo-nextest", "#!/bin/sh\nexit 0\n");
    stub(&bin, "cargo-llvm-cov", "#!/bin/sh\nexit 0\n");
    let f = Fixture {
        root,
        repo,
        bin,
        _scratch: scratch,
    };
    keep_layers(&f, &["static-lint", "security-advisory"]);
    f
}

fn edit_yaml(f: &Fixture, change: impl FnOnce(&mut Value)) {
    let path = f.repo.join("rust-tops.yaml");
    let mut doc: Value =
        serde_saphyr::from_str(&fs::read_to_string(&path).expect("read yaml")).expect("parse yaml");
    change(&mut doc);
    fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write yaml");
}

fn keep_layers(f: &Fixture, on: &[&str]) {
    edit_yaml(f, |doc| {
        let layers = doc
            .pointer_mut("/layers")
            .and_then(Value::as_array_mut)
            .expect("layers");
        for layer in layers {
            let id = layer.get("id").and_then(Value::as_str).unwrap_or("");
            let enabled = on.contains(&id);
            layer
                .as_object_mut()
                .expect("layer obj")
                .insert("enabled".into(), Value::Bool(enabled));
        }
    });
}

fn stub_path(f: &Fixture) -> std::ffi::OsString {
    std::env::join_paths([f.bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).expect("PATH")
}

fn gate_with(
    f: &Fixture,
    args: &[&str],
    ci: Option<&str>,
    envs: &[(&str, &str)],
) -> (Output, String) {
    lints::write_strict_table(&f.repo);
    let mut cmd = Command::new(BIN);
    cmd.arg("gate")
        .args(args)
        .arg("--path")
        .arg(&f.repo)
        .env("PATH", stub_path(f))
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CI");
    if let Some(val) = ci {
        cmd.env("CI", val);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("spawn gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

fn report(f: &Fixture) -> Value {
    let path = f.repo.join("target/rust-tops/report.json");
    serde_json::from_slice(&fs::read(&path).expect("read report.json")).expect("parse report.json")
}

#[derive(Clone, Copy)]
enum Scope {
    Complete,
    Partial,
}

fn assert_env(rep: &Value, exit: i64, cause: &str, outcome: &str, scope: Scope) {
    let env = rep.get("tops_core").expect("tops_core envelope");
    assert_eq!(env.get("core_version"), Some(&json!("1.0.0")), "{env}");
    assert_eq!(env.get("protocol_id"), Some(&json!("rust-tops")), "{env}");
    assert_eq!(env.get("protocol_version"), Some(&json!("2.3.0")), "{env}");
    assert_eq!(env.get("exit_code"), Some(&json!(exit)), "{env}");
    assert_eq!(env.get("exit_cause"), Some(&json!(cause)), "{env}");
    assert_eq!(env.get("run_outcome"), Some(&json!(outcome)), "{env}");
    assert_eq!(
        env.get("scope_complete"),
        Some(&json!(matches!(scope, Scope::Complete))),
        "{env}"
    );
    assert_eq!(env.pointer("/laws/ratchet_held"), Some(&json!(0)), "{env}");
    let today = env
        .get("today_utc")
        .and_then(Value::as_str)
        .expect("today_utc");
    assert_eq!(today.len(), 10, "today_utc={today}");
}

fn today_utc() -> String {
    let out = Command::new("date")
        .args(["-u", "+%Y-%m-%d"])
        .output()
        .expect("date -u");
    assert!(out.status.success(), "date failed");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write_cov(f: &Fixture, covered: u64, count: u64, fn_cc: usize) {
    let src = if fn_cc <= 1 {
        "pub fn one() {}\n".to_string()
    } else {
        let trues = vec!["true"; fn_cc].join(" && ");
        format!("pub fn one() -> bool {{ {trues} }}\n")
    };
    fs::write(f.repo.join("src/lib.rs"), src).expect("lib.rs");
    let cov = json!({"type": "llvm.coverage.json.export", "data": [{"files": [
        {"filename": "src/lib.rs", "summary": {"lines": {"covered": covered, "count": count}, "regions": {"covered": covered, "count": count}}}
    ]}]});
    let cov_path = f.root.join("cov.json");
    fs::write(&cov_path, cov.to_string()).expect("cov.json");
    let lcov_path = f.root.join("lcov.info");
    let mut lcov = String::from("SF:src/lib.rs\n");
    for i in 1..=count {
        let hit = u8::from(i <= covered);
        lcov.push_str(&format!("DA:{i},{hit}\n"));
    }
    lcov.push_str("end_of_record\n");
    fs::write(&lcov_path, lcov).expect("lcov.info");
}

fn write_baseline_v2(f: &Fixture, fns: &Value, coverage: Option<Value>) {
    let mut doc = json!({"version": 2, "crate": "fixture", "functions": fns});
    if let Some(c) = coverage {
        doc.as_object_mut()
            .expect("obj")
            .insert("coverage".into(), c);
    }
    fs::write(
        f.repo.join("rust-tops-baseline.json"),
        format!("{}\n", serde_json::to_string_pretty(&doc).expect("json")),
    )
    .expect("baseline");
}

fn cov_envs(f: &Fixture) -> Vec<(&'static str, String)> {
    vec![
        ("TC_COV_JSON", f.root.join("cov.json").display().to_string()),
        ("TC_LCOV", f.root.join("lcov.info").display().to_string()),
    ]
}

fn gate_with_owned(
    f: &Fixture,
    args: &[&str],
    ci: Option<&str>,
    envs: &[(&str, String)],
) -> (Output, String) {
    let borrowed: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    gate_with(f, args, ci, &borrowed)
}

fn has_test_fn(name: &str) -> bool {
    let needle = format!("#[test]\nfn {name}()");
    SELF_SRC.contains(&needle)
}

#[test]
fn cli_map_covers_all_thirty_scenarios_with_zero_gaps() {
    let doc: Value = serde_json::from_str(SCENARIOS).expect("parse cli-scenarios.json");
    let expected: BTreeSet<String> = doc
        .get("scenarios")
        .and_then(Value::as_array)
        .expect("scenarios")
        .iter()
        .map(|s| s.get("id").and_then(Value::as_str).expect("id").to_string())
        .collect();
    assert_eq!(expected.len(), 30);
    let map: toml::Table = CLI_MAP.parse().expect("parse cli-map.toml");
    let rows = map
        .get("scenario")
        .and_then(toml::Value::as_array)
        .expect("scenario array");
    let mut seen = BTreeSet::new();
    for row in rows {
        let id = row.get("id").and_then(toml::Value::as_str).expect("id");
        assert!(seen.insert(id.to_string()), "duplicate {id}");
        match row.get("status").and_then(toml::Value::as_str) {
            Some("tested") => {
                let name = row.get("test").and_then(toml::Value::as_str).expect("test");
                assert!(has_test_fn(name), "{id}: missing #[test] fn {name}()");
            }
            Some("not_applicable") => {
                let reason = row
                    .get("reason")
                    .and_then(toml::Value::as_str)
                    .unwrap_or("");
                assert!(!reason.trim().is_empty(), "{id}: empty reason");
            }
            other => assert_eq!(other, Some("tested"), "{id}: invalid status {other:?}"),
        }
    }
    assert_eq!(seen, expected);
}

#[test]
fn tc_01_missing_required_tool_exits_3() {
    let f = fixture("tc01");
    fs::remove_file(f.bin.join("cargo-deny")).expect("rm cargo-deny");
    let (out, text) = gate_with(&f, &["--core-exit-codes"], None, &[]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_env(&report(&f), 3, "env_error", "not-run", Scope::Complete);
}

#[test]
fn tc_02_lock_version_mismatch_exits_2_under_core() {
    let f = fixture("tc02");
    let (out, text) = gate_with(
        &f,
        &["--core-exit-codes"],
        None,
        &[("DENY_STUB_VER", "0.1.0")],
    );
    assert_eq!(out.status.code(), Some(2), "{text}");
    let rep = report(&f);
    assert_eq!(
        rep.pointer("/tops_core/exit_code_compat"),
        Some(&json!("v1-core"))
    );
    assert_env(&rep, 2, "config_error", "not-run", Scope::Complete);
}

#[test]
fn tc_03_unmapped_required_layer_fails_as_not_run() {
    let f = fixture("tc03");
    keep_layers(&f, &["static-lint", "security-advisory", "sanitizer"]);
    let (out, text) = gate_with(&f, &["--core-exit-codes", "--max-tier", "3"], None, &[]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_env(&report(&f), 1, "gate_failure", "fail", Scope::Complete);
}

fn gate_empty_property(f: &Fixture, expires: &str) -> (Output, String) {
    keep_layers(
        f,
        &["static-lint", "security-advisory", "coverage", "property"],
    );
    write_cov(f, 100, 100, 1);
    let junit = f.root.join("junit.xml");
    fs::write(
        &junit,
        "<testsuites name=\"nextest-run\" tests=\"0\" failures=\"0\" errors=\"0\"></testsuites>\n",
    )
    .expect("junit");
    edit_yaml(f, |doc| {
        let obj = doc.as_object_mut().expect("obj");
        obj.insert("enforce".into(), json!("hard"));
        obj.insert("exemptions".into(), json!([{"path": ".", "layer": "property", "reason": "temporary conformance fixture exemption", "owner": "o", "expires": expires}]));
    });
    let mut envs = cov_envs(f);
    envs.push(("TC_JUNIT", junit.display().to_string()));
    gate_with_owned(f, &["--core-exit-codes", "--max-tier", "1"], None, &envs)
}

#[test]
fn tc_05_exemption_expiring_today_is_expired() {
    let f = fixture("tc05");
    let (out, text) = gate_empty_property(&f, &today_utc());
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_env(&report(&f), 1, "gate_failure", "fail", Scope::Complete);
}

#[test]
fn tc_06_exemption_after_today_is_live() {
    let f = fixture("tc06");
    let (out, text) = gate_empty_property(&f, "2999-12-31");
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_env(&report(&f), 0, "pass", "pass", Scope::Complete);
}

#[test]
fn tc_10_dry_run_under_ci_true_exits_4() {
    let f = fixture("tc10");
    let (legacy, _) = gate_with(&f, &["--dry-run"], Some("true"), &[]);
    assert_ne!(legacy.status.code(), Some(4));
    let (out, text) = gate_with(&f, &["--core-exit-codes", "--dry-run"], Some("true"), &[]);
    assert_eq!(out.status.code(), Some(4), "{text}");
    let rep = report(&f);
    assert_eq!(
        rep.pointer("/tops_core/exit_code_compat"),
        Some(&json!("v1-core"))
    );
    assert_env(&rep, 4, "ci_policy_refusal", "not-run", Scope::Complete);
}

#[test]
fn tc_11_only_excluding_required_layer_under_ci_exits_4() {
    let f = fixture("tc11");
    let (out, text) = gate_with(
        &f,
        &["--core-exit-codes", "--only", "static-lint"],
        Some("true"),
        &[],
    );
    assert_eq!(out.status.code(), Some(4), "{text}");
    let rep = report(&f);
    assert_env(&rep, 4, "ci_policy_refusal", "not-run", Scope::Partial);
    assert_eq!(
        rep.pointer("/tops_core/excluded_required_count"),
        Some(&json!(1))
    );
}

#[test]
fn tc_13_ci_passing_tier_keeps_scope_complete_true() {
    let f = fixture("tc13");
    let (out, text) = gate_with(
        &f,
        &["--core-exit-codes", "--max-tier", "1"],
        Some("true"),
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_env(&report(&f), 0, "pass", "pass", Scope::Complete);
}

#[test]
fn tc_14_ci_env_truthiness_variants() {
    let f = fixture("tc14");
    for falsy in [None, Some(""), Some("0"), Some("false"), Some("FALSE")] {
        let (out, text) = gate_with(&f, &["--core-exit-codes", "--dry-run"], falsy, &[]);
        assert_ne!(out.status.code(), Some(4), "falsy={falsy:?}: {text}");
    }
    for truthy in ["true", "1", "yes", "github"] {
        let (out, text) = gate_with(&f, &["--core-exit-codes", "--dry-run"], Some(truthy), &[]);
        assert_eq!(out.status.code(), Some(4), "truthy={truthy}: {text}");
        assert_env(
            &report(&f),
            4,
            "ci_policy_refusal",
            "not-run",
            Scope::Complete,
        );
    }
}

#[test]
fn tc_15_required_law_not_evaluated_fails_with_1() {
    let f = fixture("tc15");
    keep_layers(&f, &["static-lint", "security-advisory", "laws"]);
    fs::create_dir_all(f.repo.join(".github/workflows")).expect("mkdir wf");
    fs::write(
        f.repo.join(".github/workflows/rust-tops.yml"),
        "jobs: [unclosed\n",
    )
    .expect("wf");
    let (out, text) = gate_with(&f, &["--core-exit-codes", "--max-tier", "0"], None, &[]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let rep = report(&f);
    assert_env(&rep, 1, "gate_failure", "fail", Scope::Complete);
    let rne = rep
        .pointer("/tops_core/laws/required_not_evaluated")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    assert!(rne >= 1, "{rep}");
}

#[test]
fn tc_16_optional_law_not_evaluated_passes() {
    let f = fixture("tc16");
    keep_layers(&f, &["static-lint", "security-advisory"]);
    let (out, text) = gate_with(&f, &["--core-exit-codes", "--max-tier", "0"], None, &[]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let rep = report(&f);
    assert_env(&rep, 0, "pass", "pass", Scope::Complete);
    assert_eq!(
        rep.pointer("/tops_core/laws/required_not_evaluated"),
        Some(&json!(0))
    );
}

#[test]
fn tc_18_live_advisory_masks_failure_with_enforced_false() {
    let f = fixture("tc18");
    edit_yaml(&f, |doc| {
        let obj = doc.as_object_mut().expect("obj");
        obj.insert("enforce".into(), json!("advisory"));
        obj.insert(
            "advisory".into(),
            json!({"expires": "2999-01-01", "reason": "temporary advisory conformance run"}),
        );
    });
    let (out, text) = gate_with(
        &f,
        &["--core-exit-codes"],
        None,
        &[("CARGO_STUB_FAIL", "fmt")],
    );
    assert_eq!(out.status.code(), Some(0), "{text}");
    let rep = report(&f);
    assert_eq!(rep.pointer("/tops_core/enforced"), Some(&json!(false)));
    assert_env(&rep, 0, "gate_failure", "fail", Scope::Complete);
}

#[test]
fn tc_19_expired_advisory_on_clean_repo_exits_1() {
    let f = fixture("tc19");
    edit_yaml(&f, |doc| {
        let obj = doc.as_object_mut().expect("obj");
        obj.insert("enforce".into(), json!("advisory"));
        obj.insert(
            "advisory".into(),
            json!({"expires": "2020-01-01", "reason": "temporary advisory conformance run"}),
        );
    });
    let (out, text) = gate_with(&f, &["--core-exit-codes"], None, &[]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_env(&report(&f), 1, "gate_failure", "fail", Scope::Complete);
}

#[test]
fn tc_20_advisory_never_masks_config_error() {
    let f = fixture("tc20");
    fs::write(
        f.repo.join("rust-tops.yaml"),
        "enforce: advisory\nadvisory: { expires: \"2999-01-01\", reason: \"ok\" }\nbad: [\n",
    )
    .expect("yaml");
    let (out, text) = gate_with(&f, &["--core-exit-codes"], None, &[]);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert_env(&report(&f), 2, "config_error", "not-run", Scope::Complete);
}

#[test]
fn tc_21_advisory_never_masks_env_error() {
    let f = fixture("tc21");
    edit_yaml(&f, |doc| {
        let obj = doc.as_object_mut().expect("obj");
        obj.insert("enforce".into(), json!("advisory"));
        obj.insert(
            "advisory".into(),
            json!({"expires": "2999-01-01", "reason": "temporary advisory conformance run"}),
        );
    });
    fs::remove_file(f.bin.join("cargo-deny")).expect("rm cargo-deny");
    let (out, text) = gate_with(&f, &["--core-exit-codes"], None, &[]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_env(&report(&f), 3, "env_error", "not-run", Scope::Complete);
}

#[test]
fn tc_22_advisory_never_masks_ci_policy_refusal() {
    let f = fixture("tc22");
    edit_yaml(&f, |doc| {
        let obj = doc.as_object_mut().expect("obj");
        obj.insert("enforce".into(), json!("advisory"));
        obj.insert(
            "advisory".into(),
            json!({"expires": "2999-01-01", "reason": "temporary advisory conformance run"}),
        );
    });
    let (out, text) = gate_with(&f, &["--core-exit-codes", "--dry-run"], Some("true"), &[]);
    assert_eq!(out.status.code(), Some(4), "{text}");
    assert_env(
        &report(&f),
        4,
        "ci_policy_refusal",
        "not-run",
        Scope::Complete,
    );
}

#[test]
fn tc_23_precedence_config_beats_ci_refusal() {
    let f = fixture("tc23");
    fs::write(f.repo.join("rust-tops.yaml"), "broken: [\n").expect("corrupt yaml");
    let (out, text) = gate_with(&f, &["--core-exit-codes", "--dry-run"], Some("true"), &[]);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert_env(&report(&f), 2, "config_error", "not-run", Scope::Complete);
}

#[test]
fn tc_24_precedence_ci_refusal_beats_missing_tool() {
    let f = fixture("tc24");
    fs::remove_file(f.bin.join("cargo-deny")).expect("rm cargo-deny");
    let (out, text) = gate_with(&f, &["--core-exit-codes", "--dry-run"], Some("true"), &[]);
    assert_eq!(out.status.code(), Some(4), "{text}");
    assert_env(
        &report(&f),
        4,
        "ci_policy_refusal",
        "not-run",
        Scope::Complete,
    );
}

fn gate_cov(f: &Fixture, covered: u64) -> (Output, String) {
    write_cov(f, covered, 100, 1);
    gate_with_owned(
        f,
        &["--core-exit-codes", "--max-tier", "0"],
        None,
        &cov_envs(f),
    )
}

#[test]
fn tc_25_ratchet_mode_ledger_states() {
    let f = fixture("tc25");
    keep_layers(&f, &["static-lint", "security-advisory", "coverage"]);
    edit_yaml(&f, |doc| {
        doc.as_object_mut()
            .expect("obj")
            .insert("enforce".into(), json!("ratchet"));
    });
    let (miss, mt) = gate_cov(&f, 80);
    assert_eq!(miss.status.code(), Some(1), "missing ledger: {mt}");
    let cov = json!({"crate_line": 80.0, "crate_region": 80.0, "files": {"src/lib.rs": 80.0}});
    write_baseline_v2(&f, &json!({}), Some(cov));
    let (ok, ot) = gate_cov(&f, 80);
    assert_eq!(ok.status.code(), Some(0), "flat ledger: {ot}");
    assert_env(&report(&f), 0, "pass", "pass", Scope::Complete);
    let (worse, wt) = gate_cov(&f, 70);
    assert_eq!(worse.status.code(), Some(1), "worsened: {wt}");
    let (imp, it) = gate_cov(&f, 85);
    assert_eq!(imp.status.code(), Some(0), "improved: {it}");
}

#[test]
fn tc_26_hard_mode_ignores_debt_ledger() {
    let f = fixture("tc26");
    edit_yaml(&f, |doc| {
        doc.as_object_mut()
            .expect("obj")
            .insert("enforce".into(), json!("hard"));
    });
    keep_layers(&f, &["static-lint", "security-advisory", "coverage"]);
    write_cov(&f, 80, 100, 1);
    write_baseline_v2(
        &f,
        &json!({}),
        Some(json!({"crate_line": 80.0, "crate_region": 80.0, "files": {"src/lib.rs": 80.0}})),
    );
    let (out, text) = gate_with_owned(
        &f,
        &["--core-exit-codes", "--max-tier", "0"],
        None,
        &cov_envs(&f),
    );
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_env(&report(&f), 1, "gate_failure", "fail", Scope::Complete);
}

#[test]
fn tc_28_zero_matching_tests_fails_with_1() {
    let f = fixture("tc28");
    keep_layers(
        &f,
        &["static-lint", "security-advisory", "coverage", "property"],
    );
    write_cov(&f, 100, 100, 1);
    let junit = f.root.join("junit.xml");
    fs::write(
        &junit,
        "<testsuites name=\"nextest-run\" tests=\"0\" failures=\"0\" errors=\"0\"></testsuites>\n",
    )
    .expect("junit");
    let mut envs = cov_envs(&f);
    envs.push(("TC_JUNIT", junit.display().to_string()));
    let (out, text) = gate_with_owned(&f, &["--core-exit-codes", "--max-tier", "1"], None, &envs);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let rep = report(&f);
    assert_env(&rep, 1, "gate_failure", "fail", Scope::Complete);
    assert!(text.contains("no test matches"), "{text}");
}

#[test]
fn tc_29_report_written_on_fail_and_unwritable_exits_3() {
    let f = fixture("tc29");
    let (fail_out, fail_txt) = gate_with(
        &f,
        &["--core-exit-codes"],
        None,
        &[("CARGO_STUB_FAIL", "fmt")],
    );
    assert_eq!(fail_out.status.code(), Some(1), "{fail_txt}");
    assert_env(&report(&f), 1, "gate_failure", "fail", Scope::Complete);
    let rt_dir = f.repo.join("target/rust-tops");
    fs::remove_dir_all(&rt_dir).expect("rm report dir");
    fs::write(&rt_dir, "not a directory").expect("blocker");
    let (unw, unw_txt) = gate_with(&f, &["--core-exit-codes"], None, &[]);
    assert_eq!(unw.status.code(), Some(3), "{unw_txt}");
}
