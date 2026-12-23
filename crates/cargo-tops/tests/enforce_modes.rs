//! Enforcement modes (`hard`, `ratchet`, `advisory`, omitted 1.4.0 compat),
//! advisory expiry/validation, and unmasked `report.json` (PROTOCOL.md §2.3).
#[path = "support/lints.rs"]
mod lints;
mod support;
pub(crate) use support::scratch;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

const CARGO_STUB: &str = r#"#!/bin/sh
case "$1 $2" in
  "nextest --version") echo "cargo-nextest 0.9.145 (stub)"; exit 0 ;;
  "llvm-cov --version") echo "cargo-llvm-cov 0.9.1"; exit 0 ;;
  "mutants --version") echo "cargo-mutants 27.1.0"; exit 0 ;;
  "crap --version") echo "cargo-crap 0.9.0"; exit 0 ;;
  "deny --version") echo "cargo-deny 0.18.9"; exit 0 ;;
  "clippy --version") echo "clippy 0.1.99 (stub)"; exit 0 ;;
  "fmt --version") echo "rustfmt 1.10.0-stable (stub)"; exit 0 ;;
esac
if [ "$1" = metadata ]; then
  printf '{"packages":[{"name":"fixture","manifest_path":"%s/Cargo.toml"}]}' "$PWD"
  exit 0
fi
prev=
for arg in "$@"; do
  case $prev in
    --output-path | --output)
      mkdir -p "$(dirname "$arg")"
      name=$(basename "$arg")
      if [ -f "$REPORTS/$name" ]; then cp "$REPORTS/$name" "$arg"
      elif [ "$name" = lcov.info ]; then printf 'SF:src/lib.rs\nDA:1,1\nend_of_record\n' > "$arg"
      else printf 'lcov\n' > "$arg"; fi
      if [ "$1 $2" = "llvm-cov nextest" ]; then
        j="$PWD/target/nextest/ci"
        mkdir -p "$j"
        printf '%s\n' '<testsuites><testsuite name="s"><testcase name="property_stub" classname="s"/></testsuite></testsuites>' > "$j/junit.xml"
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

fn fixture(name: &str) -> Fixture {
    let scratch =
        support::scratch::Scratch::temp(&format!("cargo-tops-enforce-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let f = Fixture {
        repo: root.join("repo"),
        bin: root.join("bin"),
        reports: root.join("reports"),
        root,
        _scratch: scratch,
    };
    init_fixture(&f);
    edit_yaml(&f, |doc| {
        keep_layers(doc, &["coverage", "crap", "security-advisory", "property"])
    });
    write_reports(&f, 100, &[("./src/lib.rs", "legacy", 12.0)]);
    f
}

fn init_fixture(f: &Fixture) {
    fs::create_dir_all(&f.bin).expect("mkdir bin");
    fs::create_dir_all(&f.reports).expect("mkdir reports");
    let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([
            "init",
            "--class",
            "library-core",
            "--name",
            "fixture",
            "--path",
        ])
        .arg(&f.repo)
        .output()
        .expect("init");
    assert!(init.status.success(), "init failed");
    fs::write(
        f.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("manifest");
    stub(&f.bin, "cargo", CARGO_STUB);
    support::stub_rustc(&f.bin);
    for plugin in [
        "cargo-llvm-cov",
        "cargo-crap",
        "cargo-nextest",
        "cargo-deny",
    ] {
        stub(&f.bin, plugin, "#!/bin/sh\nexit 0\n");
    }
}

fn keep_layers(doc: &mut Value, on: &[&str]) {
    if let Some(layers) = doc.pointer_mut("/layers").and_then(Value::as_array_mut) {
        for layer in layers {
            let enabled = layer
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| on.contains(&id));
            if let Some(map) = layer.as_object_mut() {
                map.insert("enabled".into(), json!(enabled));
            }
        }
    }
}

fn edit_yaml(f: &Fixture, change: impl FnOnce(&mut Value)) {
    let path = f.repo.join("rust-tops.yaml");
    let mut doc: Value =
        serde_saphyr::from_str(&fs::read_to_string(&path).expect("read")).expect("yaml");
    change(&mut doc);
    fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write");
}

fn set_key(doc: &mut Value, pointer: &str, key: &str, val: Option<Value>) {
    let map = doc
        .pointer_mut(pointer)
        .and_then(Value::as_object_mut)
        .expect("object");
    match val {
        Some(v) => map.insert(key.into(), v),
        None => map.remove(key),
    };
}

fn cc_of(score: f64) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "fixture score is a small positive whole number"
    )]
    let cc = score.round().max(1.0) as usize;
    cc
}

fn write_crap(f: &Fixture, crap_entries: &[(&str, &str, f64)]) {
    let mut files: Vec<(&str, Vec<(&str, usize)>)> = Vec::new();
    for &(file, func, score) in crap_entries {
        let cc = cc_of(score);
        match files.iter_mut().find(|(name, _)| *name == file) {
            Some((_, funcs)) => funcs.push((func, cc)),
            None => files.push((file, vec![(func, cc)])),
        }
    }
    let mut lcov = String::new();
    for (file, funcs) in &files {
        let rel = file.strip_prefix("./").unwrap_or(file);
        let path = f.repo.join(rel);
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
    fs::write(f.reports.join("lcov.info"), lcov).expect("lcov");
}

fn write_reports(f: &Fixture, line_cov: u64, crap_entries: &[(&str, &str, f64)]) {
    let cov = json!({"type": "llvm.coverage.json.export", "data": [{"files": [
        {"filename": "src/lib.rs", "summary": {"lines": {"covered": line_cov, "count": 100}, "regions": {"covered": line_cov, "count": 100}}}
    ]}]});
    fs::write(f.reports.join("coverage.json"), cov.to_string()).expect("write coverage");
    write_crap(f, crap_entries);
}

fn write_v2(f: &Fixture, entries: &[(&str, f64)]) {
    write_v2_full(f, entries, None);
}

fn write_v2_full(f: &Fixture, entries: &[(&str, f64)], coverage: Option<Value>) {
    let mut map = serde_json::Map::new();
    for &(k, v) in entries {
        map.insert(k.to_string(), json!(v));
    }
    let mut doc = json!({"version": 2, "crate": "fixture", "functions": map});
    if let Some(coverage) = coverage {
        doc.as_object_mut()
            .expect("object")
            .insert("coverage".into(), coverage);
    }
    fs::write(
        f.repo.join("rust-tops-baseline.json"),
        format!("{}\n", serde_json::to_string_pretty(&doc).expect("json")),
    )
    .expect("write v2");
}

fn run(f: &Fixture, args: &[&str]) -> (Output, String) {
    if !args.contains(&"init") {
        lints::write_strict_table(&f.repo);
    }
    let path = std::env::join_paths([f.bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")])
        .expect("PATH");
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(args)
        .arg("--path")
        .arg(&f.repo)
        .env("PATH", path)
        .env("REPORTS", &f.reports)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("spawn cargo-tops");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

fn read_report(f: &Fixture) -> Value {
    let raw = fs::read_to_string(f.repo.join("target/rust-tops/report.json")).expect("report.json");
    serde_json::from_str(&raw).expect("report json")
}

#[test]
fn ratchet_requires_baseline_and_allows_listed_within_epsilon_only() {
    let f = fixture("ratchet");
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("cargo tops baseline --init"), "{text}");

    write_v2(&f, &[("src/lib.rs::legacy", 12.0)]);
    write_reports(&f, 100, &[("./src/lib.rs", "legacy", 12.0)]);
    assert_eq!(
        run(&f, &["gate"]).0.status.code(),
        Some(0),
        "within epsilon"
    );

    write_reports(&f, 100, &[("./src/lib.rs", "legacy", 14.0)]);
    assert_eq!(
        run(&f, &["gate"]).0.status.code(),
        Some(1),
        "above baseline"
    );

    write_reports(
        &f,
        100,
        &[
            ("./src/lib.rs", "legacy", 12.0),
            ("./src/lib.rs", "fresh", 7.0),
        ],
    );
    assert_eq!(
        run(&f, &["gate"]).0.status.code(),
        Some(1),
        "unlisted over cap"
    );
}

#[test]
fn hard_ignores_baseline_and_only_allows_live_exemption() {
    let f = fixture("hard");
    write_v2(&f, &[("src/lib.rs::legacy", 12.0)]);
    edit_yaml(&f, |doc| set_key(doc, "", "enforce", Some(json!("hard"))));
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    let rep = read_report(&f);
    assert_eq!(rep.get("enforce"), Some(&json!("hard")));
    assert_eq!(rep.get("enforced"), Some(&json!(true)));

    edit_yaml(&f, |doc| {
        set_key(
            doc,
            "",
            "exemptions",
            Some(json!([{
                "path": "src/lib.rs", "symbol": "legacy", "layer": "crap",
                "reason": "covered by integration oracle", "owner": "cli", "expires": "2999-01-01"
            }])),
        );
    });
    assert_eq!(
        run(&f, &["gate"]).0.status.code(),
        Some(0),
        "live exemption passes"
    );
}

fn set_advisory(f: &Fixture, expires: &str, reason: &str) {
    edit_yaml(f, |doc| {
        set_key(doc, "", "enforce", Some(json!("advisory")));
        set_key(
            doc,
            "",
            "advisory",
            Some(json!({"expires": expires, "reason": reason})),
        );
    });
}

#[test]
fn advisory_missing_and_malformed_exit_two() {
    let f = fixture("adv-bad");
    edit_yaml(&f, |doc| {
        set_key(doc, "", "enforce", Some(json!("advisory")))
    });
    assert_eq!(
        run(&f, &["check"]).0.status.code(),
        Some(2),
        "missing check"
    );
    assert_eq!(run(&f, &["gate"]).0.status.code(), Some(2), "missing gate");

    set_advisory(&f, "2026-02-30", "valid four word reason");
    assert_eq!(
        run(&f, &["check"]).0.status.code(),
        Some(2),
        "bad date check"
    );
    assert_eq!(run(&f, &["gate"]).0.status.code(), Some(2), "bad date gate");

    set_advisory(&f, "2099-01-01", "two words");
    assert_eq!(
        run(&f, &["check"]).0.status.code(),
        Some(2),
        "short reason check"
    );
    assert_eq!(
        run(&f, &["gate"]).0.status.code(),
        Some(2),
        "short reason gate"
    );
}

#[test]
fn advisory_expired_warns_check_and_fails_gate_one() {
    let f = fixture("adv-exp");
    set_advisory(&f, "2020-01-01", "three whole words");
    let (chk, chk_txt) = run(&f, &["check"]);
    assert_eq!(chk.status.code(), Some(0), "{chk_txt}");
    assert!(chk_txt.contains("warning: advisory:"), "{chk_txt}");
    let (g, g_txt) = run(&f, &["gate"]);
    assert_eq!(g.status.code(), Some(1), "{g_txt}");
    let rep = read_report(&f);
    assert_eq!(rep.get("enforced"), Some(&json!(true)));
    assert_eq!(rep.get("ok"), Some(&json!(false)));
}

#[test]
fn live_advisory_exits_zero_with_unmasked_report() {
    let f = fixture("adv-live-rep");
    write_reports(&f, 40, &[("./src/lib.rs", "legacy", 12.0)]);
    set_advisory(&f, "2999-01-01", "adopting on legacy crate");
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("NOT ENFORCED (advisory, expires 2999-01-01)"),
        "{text}"
    );
    let rep = read_report(&f);
    assert_eq!(rep.get("exit_code"), Some(&json!(0)));
    assert_eq!(rep.get("ok"), Some(&json!(false)));
    assert_eq!(rep.get("kind"), Some(&json!("fail")));
    assert_eq!(rep.get("enforce"), Some(&json!("advisory")));
    assert_eq!(rep.get("enforced"), Some(&json!(false)));
    assert_eq!(rep.get("advisory_expires"), Some(&json!("2999-01-01")));
    assert!(
        rep.get("problems")
            .and_then(Value::as_array)
            .is_some_and(|p| !p.is_empty()),
        "{rep}"
    );
}

#[test]
fn live_advisory_keeps_dry_run_pre_fault_and_refuses_baseline() {
    let f = fixture("adv-live-ctl");
    write_reports(&f, 40, &[("./src/lib.rs", "legacy", 12.0)]);
    set_advisory(&f, "2999-01-01", "adopting on legacy crate");
    assert_eq!(
        run(&f, &["gate", "--dry-run"]).0.status.code(),
        Some(1),
        "dry run"
    );
    assert_eq!(
        run(&f, &["baseline", "--init"]).0.status.code(),
        Some(1),
        "refuse init"
    );
    let (bout, btext) = run(&f, &["baseline"]);
    assert_eq!(bout.status.code(), Some(1), "refuse refresh");
    assert!(btext.contains("advisory"), "{btext}");
    fs::write(
        f.repo.join("rust-tops.lock"),
        "[tools
",
    )
    .expect("bad lock");
    assert_eq!(
        run(&f, &["gate"]).0.status.code(),
        Some(2),
        "pre-run exit 2"
    );
}

#[test]
fn legacy_v1_baseline_key_is_rejected_by_the_schema() {
    let f = fixture("legacy");
    edit_yaml(&f, |doc| {
        set_key(
            doc,
            "/gates/crap",
            "baseline",
            Some(json!("legacy-v1.json")),
        );
    });
    for command in ["check", "gate"] {
        let (out, text) = run(&f, &[command]);
        assert_eq!(out.status.code(), Some(2), "{command}: {text}");
        assert!(
            text.contains("key baseline is not allowed"),
            "{command}: {text}"
        );
    }
}

#[test]
fn live_advisory_never_masks_environment_exit_three() {
    let mismatch = fixture("adv-pin");
    write_reports(&mismatch, 100, &[("./src/lib.rs", "ok", 1.0)]);
    set_advisory(&mismatch, "2999-01-01", "adopting on legacy crate");
    let lock = fs::read_to_string(mismatch.repo.join("rust-tops.lock")).expect("read lock");
    fs::write(
        mismatch.repo.join("rust-tops.lock"),
        lock.replacen(
            "cargo-llvm-cov = \"0.9.1\"",
            "cargo-llvm-cov = \"0.0.1\"",
            1,
        ),
    )
    .expect("write lock");
    let (out, text) = run(&mismatch, &["gate"]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert!(!text.contains("NOT ENFORCED"), "{text}");
    let rep = read_report(&mismatch);
    assert_eq!(rep.get("kind"), Some(&json!("environment")));
    assert_eq!(rep.get("exit_code"), Some(&json!(3)));
    assert_eq!(rep.get("enforced"), Some(&json!(true)));

    let missing = fixture("adv-missing");
    write_reports(&missing, 100, &[("./src/lib.rs", "ok", 1.0)]);
    set_advisory(&missing, "2999-01-01", "adopting on legacy crate");
    fs::remove_file(missing.bin.join("cargo-deny")).expect("rm cargo-deny");
    let (mout, mtext) = run(&missing, &["gate"]);
    assert_eq!(mout.status.code(), Some(3), "{mtext}");
    let mrep = read_report(&missing);
    assert_eq!(mrep.get("kind"), Some(&json!("environment")));
    assert_eq!(mrep.get("exit_code"), Some(&json!(3)));
    assert_eq!(mrep.get("enforced"), Some(&json!(true)));
}

#[test]
fn clean_live_advisory_passes_with_unenforced_banner() {
    let f = fixture("adv-live-pass");
    write_reports(&f, 100, &[("./src/lib.rs", "ok", 1.0)]);
    set_advisory(&f, "2999-01-01", "adopting on legacy crate");
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("NOT ENFORCED (advisory, expires 2999-01-01)"),
        "{text}"
    );
    let rep = read_report(&f);
    assert_eq!(rep.get("exit_code"), Some(&json!(0)));
    assert_eq!(rep.get("ok"), Some(&json!(true)));
    assert_eq!(rep.get("kind"), Some(&json!("pass")));
    assert_eq!(rep.get("enforce"), Some(&json!("advisory")));
    assert_eq!(rep.get("enforced"), Some(&json!(false)));
    assert_eq!(rep.get("advisory_expires"), Some(&json!("2999-01-01")));
    assert_eq!(rep.get("problems"), Some(&json!([])));
}

fn seed_cov80(f: &Fixture, file_key: &str) {
    let mut files = serde_json::Map::new();
    files.insert(file_key.to_string(), json!(80.0));
    write_v2_full(
        f,
        &[],
        Some(json!({
            "crate_line": 80.0,
            "crate_region": 80.0,
            "files": files
        })),
    );
}

fn disable_crap(f: &Fixture) {
    edit_yaml(f, |doc| {
        if let Some(layers) = doc.pointer_mut("/layers").and_then(Value::as_array_mut) {
            for layer in layers {
                if layer.get("id").and_then(Value::as_str) == Some("crap") {
                    if let Some(map) = layer.as_object_mut() {
                        map.insert("enabled".into(), json!(false));
                    }
                }
            }
        }
    });
}

fn coverage_layer(rep: &Value) -> Option<&Value> {
    rep.get("layers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| row.get("id").and_then(Value::as_str) == Some("coverage"))
}

#[test]
fn coverage_ratchet_requires_ledger_when_crap_is_off() {
    let f = fixture("cov-only-missing");
    write_reports(&f, 80, &[("./src/lib.rs", "ok", 1.0)]);
    disable_crap(&f);
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("coverage: missing baseline"), "{text}");
    assert!(!text.contains("crap: missing baseline"), "{text}");
    assert!(!text.contains("line_min_pct"), "{text}");
    let rep = read_report(&f);
    assert_eq!(
        rep.get("problems").and_then(Value::as_array).map(Vec::len),
        Some(1),
        "{rep}"
    );
    assert_eq!(
        coverage_layer(&rep)
            .and_then(|row| row.get("verdict"))
            .and_then(Value::as_str),
        Some("fail"),
        "{rep}"
    );
}

#[test]
fn coverage_ratchet_requires_ledger_and_allows_listed_within_epsilon() {
    let f = fixture("cov-ratchet");
    write_reports(&f, 80, &[("./src/lib.rs", "ok", 1.0)]);
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("cargo tops baseline --init"), "{text}");
    seed_cov80(&f, "src/lib.rs");
    assert_eq!(run(&f, &["gate"]).0.status.code(), Some(0), "listed at 80");
    write_reports_counts(&f, 7999, 10000, &[("./src/lib.rs", "ok", 1.0)]);
    assert_eq!(
        run(&f, &["gate"]).0.status.code(),
        Some(0),
        "within epsilon"
    );
}

#[test]
fn coverage_ratchet_drop_is_a_gate_problem() {
    let f = fixture("cov-drop");
    write_reports(&f, 80, &[("./src/lib.rs", "ok", 1.0)]);
    seed_cov80(&f, "src/lib.rs");
    write_reports(&f, 79, &[("./src/lib.rs", "ok", 1.0)]);
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("dropped below baseline 80.00"), "{text}");
    let problems = read_report(&f)
        .get("problems")
        .cloned()
        .unwrap_or(json!([]));
    assert!(
        problems.as_array().into_iter().flatten().any(|n| n
            .as_str()
            .is_some_and(|s| s.contains("dropped below baseline 80.00"))),
        "{problems}"
    );
}

#[test]
fn coverage_ratchet_unlisted_file_fails_the_floor() {
    let f = fixture("cov-unlisted");
    write_reports(&f, 80, &[("./src/lib.rs", "ok", 1.0)]);
    seed_cov80(&f, "src/other.rs");
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("src/lib.rs") && text.contains("per_file_line_min_pct"),
        "{text}"
    );
}

fn write_reports_counts(f: &Fixture, covered: u64, count: u64, crap_entries: &[(&str, &str, f64)]) {
    let cov = json!({"type": "llvm.coverage.json.export", "data": [{"files": [
        {"filename": "src/lib.rs", "summary": {"lines": {"covered": covered, "count": count}, "regions": {"covered": covered, "count": count}}}
    ]}]});
    fs::write(f.reports.join("coverage.json"), cov.to_string()).expect("write coverage");
    write_crap(f, crap_entries);
}

#[test]
fn coverage_hard_ignores_the_ledger() {
    let f = fixture("cov-hard");
    write_reports(&f, 80, &[("./src/lib.rs", "ok", 1.0)]);
    write_v2_full(
        &f,
        &[],
        Some(json!({
            "crate_line": 80.0,
            "crate_region": 80.0,
            "files": { "src/lib.rs": 80.0 }
        })),
    );
    edit_yaml(&f, |doc| set_key(doc, "", "enforce", Some(json!("hard"))));
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("line_min_pct"), "{text}");
}

#[test]
fn coverage_advisory_missing_ledger_uses_full_floors() {
    let f = fixture("cov-adv");
    write_reports(&f, 80, &[("./src/lib.rs", "ok", 1.0)]);
    set_advisory(&f, "2999-01-01", "adopting on legacy crate");
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let rep = read_report(&f);
    assert_eq!(rep.get("ok"), Some(&json!(false)));
    assert!(
        rep.get("problems")
            .and_then(Value::as_array)
            .is_some_and(|p| p
                .iter()
                .any(|n| n.as_str().is_some_and(|s| s.contains("line_min_pct")))),
        "{rep}"
    );
}

#[test]
fn coverage_exemption_still_excuses_per_file_under_ratchet() {
    let f = fixture("cov-ex");
    let cov = json!({"type": "llvm.coverage.json.export", "data": [{"files": [
        {"filename": "src/lib.rs", "summary": {"lines": {"covered": 1000, "count": 1000}, "regions": {"covered": 1000, "count": 1000}}},
        {"filename": "src/gen.rs", "summary": {"lines": {"covered": 1, "count": 20}, "regions": {"covered": 1, "count": 20}}}
    ]}]});
    fs::write(f.reports.join("coverage.json"), cov.to_string()).expect("write coverage");
    write_crap(&f, &[("./src/lib.rs", "ok", 1.0)]);
    write_v2(&f, &[]);
    edit_yaml(&f, |doc| {
        set_key(
            doc,
            "",
            "exemptions",
            Some(json!([{
                "path": "src/gen.rs", "layer": "coverage",
                "reason": "generated decode tables live here", "owner": "cli", "expires": "2999-01-01"
            }])),
        );
    });
    let (out, text) = run(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
}
