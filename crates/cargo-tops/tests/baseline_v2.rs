//! Baseline v2 debt ledger (`rust-tops-baseline.json`) and `cargo tops baseline`
//! (`--init`, refresh, `--check`, B2 moved-ledger guard, regressions, and
//! two-branch conflict-free merge) (PROTOCOL.md §16.1, §16.2).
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
  if [ -f "$PWD/crates/demo/Cargo.toml" ]; then
    printf '{"packages":[{"name":"demo","manifest_path":"%s/crates/demo/Cargo.toml"}]}' "$PWD"
  else
    printf '{"packages":[{"name":"demo","manifest_path":"%s/Cargo.toml"}]}' "$PWD"
  fi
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
        printf '%s\n' '<testsuites><testsuite name="s"><testcase name="property_stub" classname="s"/></testsuite></testsuites>' > "$j/junit.xml"
      fi
      ;;
  esac
  prev=$arg
done
exit 0
"#;

#[derive(Clone, Copy)]
enum Layout {
    Single,
    Workspace,
}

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

fn fixture(name: &str, layout: Layout) -> Fixture {
    fixture_with_class(name, "library-core", layout)
}

fn fixture_with_class(name: &str, class: &str, layout: Layout) -> Fixture {
    let scratch =
        support::scratch::Scratch::temp(&format!("cargo-tops-v2-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let f = Fixture {
        repo: root.join("repo"),
        bin: root.join("bin"),
        reports: root.join("reports"),
        root,
        _scratch: scratch,
    };
    init_repo(&f, class, layout);
    edit_yaml(&f, enable_gate_layers);
    f
}

fn init_repo(f: &Fixture, class: &str, layout: Layout) {
    fs::create_dir_all(&f.bin).expect("mkdir bin");
    fs::create_dir_all(&f.reports).expect("mkdir reports");
    let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["init", "--class", class, "--name", "demo", "--path"])
        .arg(&f.repo)
        .output()
        .expect("init");
    assert!(init.status.success(), "init failed");
    setup_cargo(f, layout);
    stub(&f.bin, "cargo", CARGO_STUB);
    support::stub_rustc(&f.bin);
    for p in [
        "cargo-llvm-cov",
        "cargo-crap",
        "cargo-nextest",
        "cargo-deny",
    ] {
        stub(&f.bin, p, "#!/bin/sh\nexit 0\n");
    }
}

fn enable_gate_layers(doc: &mut Value) {
    if let Some(layers) = doc.pointer_mut("/layers").and_then(Value::as_array_mut) {
        for layer in layers {
            let on = layer.get("id").and_then(Value::as_str).is_some_and(|id| {
                matches!(
                    id,
                    "static-lint" | "coverage" | "crap" | "security-advisory" | "property"
                )
            });
            if let Some(map) = layer.as_object_mut() {
                map.insert("enabled".into(), json!(on));
            }
        }
    }
}

fn setup_cargo(f: &Fixture, layout: Layout) {
    match layout {
        Layout::Workspace => {
            fs::write(
                f.repo.join("Cargo.toml"),
                "[workspace]\nmembers = [\"crates/demo\"]\n",
            )
            .expect("ws");
            fs::create_dir_all(f.repo.join("crates/demo/src")).expect("mkdir src");
            fs::write(
                f.repo.join("crates/demo/Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
            )
            .expect("pkg");
            fs::write(f.repo.join("crates/demo/src/a.rs"), "").expect("a.rs");
            fs::write(f.repo.join("crates/demo/src/main.rs"), "").expect("main.rs");
        }
        Layout::Single => {
            fs::create_dir_all(f.repo.join("src")).expect("mkdir src");
            fs::write(
                f.repo.join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
            )
            .expect("pkg");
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

fn write_json(path: &Path, val: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(
        path,
        format!("{}\n", serde_json::to_string_pretty(val).expect("pretty")),
    )
    .expect("write json");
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

#[expect(
    clippy::too_many_lines,
    reason = "fixture writer builds source and lcov for the native engine"
)]
fn write_reports(f: &Fixture, line_cov: u64, crap_entries: &[(&str, &str, f64)]) {
    let cov_file = if f.repo.join("crates/demo/Cargo.toml").exists() {
        "./crates/demo/src/a.rs"
    } else {
        "src/a.rs"
    };
    let cov = json!({"type": "llvm.coverage.json.export", "data": [{"files": [
        {"filename": cov_file, "summary": {"lines": {"covered": line_cov, "count": 100}, "regions": {"covered": line_cov, "count": 100}}}
    ]}]});
    fs::write(f.reports.join("coverage.json"), cov.to_string()).expect("coverage");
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
        lcov = format!("SF:{cov_file}\nDA:1,1\nend_of_record\n");
    }
    fs::write(f.reports.join("lcov.info"), lcov).expect("lcov");
}

fn tops(f: &Fixture, args: &[&str]) -> (Output, String) {
    lints::write_strict_table(&f.repo);
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(f.bin.clone()).chain(std::env::split_paths(&inherited)),
    )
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

fn git(repo: &Path, args: &[&str]) -> String {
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
        .current_dir(repo)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn disable_static_lint(f: &Fixture) {
    edit_yaml(f, |doc| {
        if let Some(layers) = doc.pointer_mut("/layers").and_then(Value::as_array_mut) {
            for layer in layers {
                if layer.get("id").and_then(Value::as_str) == Some("static-lint") {
                    if let Some(map) = layer.as_object_mut() {
                        map.insert("enabled".into(), json!(false));
                    }
                }
            }
        }
    });
}
fn ledger_path(f: &Fixture) -> PathBuf {
    f.repo.join("rust-tops-baseline.json")
}
fn ledger_doc(f: &Fixture) -> Value {
    serde_json::from_str(&fs::read_to_string(ledger_path(f)).expect("read ledger")).expect("json")
}
/// The field order and layout the tool's own writer emits.
const LEDGER_ORDER: [&str; 8] = [
    "version",
    "crate",
    "functions",
    "coverage",
    "lints",
    "suppressions",
    "exemptions",
    "regressions",
];

const RECORD_ORDER: [&str; 7] = ["kind", "key", "from", "to", "reason", "owner", "date"];

/// A number prints as the tool writes it: `10` for a whole value, `1.5` else.
fn number_text(inner: &Value) -> String {
    match inner.as_f64() {
        Some(number) => number.to_string(),
        None => serde_json::to_string(inner).expect("json"),
    }
}

fn records_block(value: &Value) -> String {
    let mut out = String::from("[");
    for (index, record) in value.as_array().expect("records").iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("\n  {");
        let obj = record.as_object().expect("record");
        let mut first = true;
        for name in RECORD_ORDER {
            let Some(inner) = obj.get(name) else {
                continue;
            };
            out.push_str(if first { "\n" } else { ",\n" });
            first = false;
            out.push_str(&format!("    \"{name}\": {}", number_text(inner)));
        }
        out.push_str("\n  }");
    }
    out.push_str("\n]");
    out
}

fn canonical_text(value: &Value) -> String {
    let obj = value.as_object().expect("ledger object");
    let mut fields: Vec<String> = Vec::new();
    for name in LEDGER_ORDER {
        let Some(inner) = obj.get(name) else {
            continue;
        };
        let block = match name {
            "regressions" => records_block(inner),
            _ => serde_json::to_string_pretty(inner).expect("json"),
        };
        fields.push(format!("  \"{name}\": {}", block.replace('\n', "\n  ")));
    }
    format!("{{\n{}\n}}\n", fields.join(",\n"))
}

fn write_ledger_at(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("ledger dir");
    }
    fs::write(path, canonical_text(value)).expect("ledger");
}

fn write_ledger(f: &Fixture, value: &Value) {
    fs::write(ledger_path(f), canonical_text(value)).expect("ledger");
}
fn section_get<'a>(doc: &'a Value, name: &str, key: &str) -> Option<&'a Value> {
    doc.get(name)
        .and_then(Value::as_object)
        .and_then(|map| map.get(key))
}
fn section_mut<'a>(doc: &'a mut Value, name: &str) -> &'a mut serde_json::Map<String, Value> {
    doc.get_mut(name)
        .and_then(Value::as_object_mut)
        .expect("section object")
}
fn put(doc: &mut Value, name: &str, value: Value) {
    doc.as_object_mut()
        .expect("object")
        .insert(name.to_string(), value);
}
fn base_ledger() -> Value {
    json!({"version": 2, "crate": "demo", "functions": {}})
}
fn commit(f: &Fixture, msg: &str) {
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", msg]);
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

fn seed_crap_exemption(f: &Fixture) {
    edit_yaml(f, |doc| {
        set_key(
            doc,
            "",
            "exemptions",
            Some(json!([{
                "path": "src/main.rs", "symbol": "main", "layer": "crap",
                "reason": "cli match dispatch table", "owner": "cli", "expires": "2999-01-01"
            }])),
        );
    });
}

#[test]
fn init_normalizes_paths_keeps_max_score_and_refuses_second_init() {
    let f = fixture("init", Layout::Workspace);
    write_reports(
        &f,
        100,
        &[
            ("./crates/demo/src/a.rs", "dup", 9.0),
            ("./crates/demo/src/a.rs", "dup", 14.0),
            ("./crates/demo/src/a.rs", "clean", 6.0),
            ("./crates/demo/src/main.rs", "main", 29.0),
        ],
    );
    seed_crap_exemption(&f);
    assert_eq!(
        tops(&f, &["baseline", "--init"]).0.status.code(),
        Some(2),
        "no gate yet"
    );
    assert_eq!(
        tops(&f, &["gate"]).0.status.code(),
        Some(1),
        "missing baseline fails"
    );
    let (out, text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let raw = fs::read_to_string(f.repo.join("rust-tops-baseline.json")).expect("read v2");
    assert!(!raw.contains("42") && !raw.contains("crates/demo"), "{raw}");
    let doc: Value = serde_json::from_str(&raw).expect("json");
    assert_eq!(doc.get("version"), Some(&json!(2)));
    assert_eq!(doc.get("functions"), Some(&json!({"src/a.rs::dup": 14.0})));
    assert!(doc.get("coverage").is_none(), "{raw}");
    let (gate, gate_text) = tops(&f, &["gate"]);
    assert_eq!(gate.status.code(), Some(0), "{gate_text}");
    assert_eq!(
        tops(&f, &["baseline", "--init"]).0.status.code(),
        Some(1),
        "second init refused"
    );
}

#[test]
fn refresh_lowers_and_removes_after_pass() {
    let f = fixture("refresh-ok", Layout::Single);
    write_reports(
        &f,
        100,
        &[("./src/a.rs", "alpha", 12.0), ("./src/a.rs", "beta", 9.0)],
    );
    let _ = tops(&f, &["gate"]);
    assert_eq!(
        tops(&f, &["baseline", "--init"]).0.status.code(),
        Some(0),
        "init"
    );
    let v2_path = f.repo.join("rust-tops-baseline.json");
    let seeded: Value =
        serde_json::from_str(&fs::read_to_string(&v2_path).expect("v2")).expect("json");
    write_ledger_at(&v2_path, &seeded);

    write_reports(
        &f,
        100,
        &[("./src/a.rs", "alpha", 8.0), ("./src/a.rs", "beta", 5.0)],
    );
    assert_eq!(tops(&f, &["gate"]).0.status.code(), Some(0), "pass gate");
    assert_eq!(tops(&f, &["baseline"]).0.status.code(), Some(0), "refresh");
    let refreshed: Value =
        serde_json::from_str(&fs::read_to_string(&v2_path).expect("v2")).expect("json");
    assert_eq!(
        refreshed.get("functions"),
        Some(&json!({"src/a.rs::alpha": 8.0}))
    );
    assert!(refreshed.get("coverage").is_none());
}

#[test]
fn refresh_refuses_after_failing_gate_or_score_rise() {
    let f = fixture("refresh-no", Layout::Single);
    write_reports(&f, 100, &[("./src/a.rs", "alpha", 12.0)]);
    let _ = tops(&f, &["gate"]);
    assert_eq!(
        tops(&f, &["baseline", "--init"]).0.status.code(),
        Some(0),
        "init"
    );

    write_reports(&f, 40, &[("./src/a.rs", "alpha", 8.0)]);
    assert_eq!(tops(&f, &["gate"]).0.status.code(), Some(1), "fail gate");
    assert_eq!(
        tops(&f, &["baseline"]).0.status.code(),
        Some(1),
        "refuse after fail"
    );

    write_reports(&f, 100, &[("./src/a.rs", "alpha", 8.0)]);
    assert_eq!(tops(&f, &["gate"]).0.status.code(), Some(0), "pass gate");
    let tampered = json!({"version": "0.9.0", "entries": [{"file": "./src/a.rs", "function": "alpha", "line": 42, "cyclomatic": 1.0, "coverage": 100.0, "crap": 15.0}]});
    fs::write(
        f.repo.join("target/rust-tops/crap.json"),
        tampered.to_string(),
    )
    .expect("tamper");
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("src/a.rs::alpha"), "{text}");
}

#[test]
fn partial_only_reports_are_refused_by_refresh_but_not_check() {
    let f = fixture("only-partial", Layout::Single);
    write_reports(&f, 100, &[("./src/a.rs", "alpha", 4.0)]);
    let _ = tops(&f, &["gate"]);
    let (out, text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    git(&f.repo, &["init", "-q", "-b", "main"]);
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "baseline"]);

    let (out, text) = tops(&f, &["gate", "--only", "coverage,crap"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let report: Value = serde_json::from_str(
        &fs::read_to_string(f.repo.join("target/rust-tops/report.json")).expect("report"),
    )
    .expect("json");
    assert_eq!(
        report.get("only"),
        Some(&json!(["coverage", "crap"])),
        "{report}"
    );
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(0),
        "check ignores the partial report"
    );
    let before = fs::read_to_string(f.repo.join("rust-tops-baseline.json")).expect("ledger");
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("--only coverage, crap"), "{text}");
    assert!(text.contains("without --only"), "{text}");
    assert_eq!(
        fs::read_to_string(f.repo.join("rust-tops-baseline.json")).expect("ledger"),
        before
    );
}

#[test]
fn partial_only_gate_report_is_refused_by_baseline_init() {
    let f = fixture("only-init-refuse", Layout::Single);
    write_reports(&f, 100, &[("./src/a.rs", "alpha", 4.0)]);
    let ledger = f.repo.join("rust-tops-baseline.json");
    write_ledger_at(
        &ledger,
        &json!({"version": 2, "crate": "demo", "functions": {}}),
    );
    let (out, text) = tops(&f, &["gate", "--only", "coverage,crap"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    fs::remove_file(&ledger).expect("remove ledger");
    let (out, text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("--only coverage, crap"), "{text}");
    assert!(text.contains("without --only"), "{text}");
    assert!(!ledger.exists());
}

#[test]
fn check_rejects_under_cap_and_line_numbers() {
    let f = fixture("check-form", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let v2_path = f.repo.join("rust-tops-baseline.json");
    write_ledger_at(
        &v2_path,
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::alpha": 10.0}}),
    );
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "base"]);
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(0),
        "clean"
    );

    write_ledger_at(
        &v2_path,
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::at": 6.0}}),
    );
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "at cap"
    );

    write_ledger_at(
        &v2_path,
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs:9::alpha": 10.0}}),
    );
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "line number"
    );
}

#[test]
fn check_rejects_capless_workspace_root_with_nonempty_functions() {
    let ws = fixture_with_class("check-ws", "workspace-root", Layout::Single);
    git(&ws.repo, &["init", "-q", "-b", "main"]);
    write_ledger_at(
        &ws.repo.join("rust-tops-baseline.json"),
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::any": 10.0}}),
    );
    assert_eq!(
        tops(&ws, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "capless non-empty"
    );
}

#[test]
fn check_catches_moved_ledger_bypass() {
    let f = fixture("check-moved", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let v2_path = f.repo.join("rust-tops-baseline.json");
    write_ledger_at(
        &v2_path,
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::alpha": 10.0}}),
    );
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "base"]);

    fs::remove_file(&v2_path).expect("rm old");
    write_json(
        &f.repo.join("debt/ledger.json"),
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::alpha": 12.0}}),
    );
    edit_yaml(&f, |doc| {
        set_key(doc, "", "baseline", Some(json!("debt/ledger.json")))
    });
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "moved bypass refused"
    );
}

#[test]
fn check_requires_exact_regression_records() {
    let f = fixture("check-reg", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let v2_path = f.repo.join("rust-tops-baseline.json");
    write_ledger_at(
        &v2_path,
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::alpha": 10.0}}),
    );
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "base"]);

    write_ledger_at(
        &v2_path,
        &json!({
            "version": 2, "crate": "demo", "functions": {"src/a.rs::alpha": 12.0},
            "regressions": [{"kind": "functions", "key": "src/a.rs::alpha", "from": 9.0, "to": 12.0, "reason": "r", "owner": "o", "date": "2026-11-25"}]
        }),
    );
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "stale from rejected"
    );

    write_ledger_at(
        &v2_path,
        &json!({
            "version": 2, "crate": "demo",
            "functions": {"src/a.rs::alpha": 12.0, "src/b.rs::newfn": 9.0},
            "regressions": [
                {"kind": "functions", "key": "src/a.rs::alpha", "from": 10.0, "to": 12.0, "reason": "r", "owner": "o", "date": "2026-11-25"},
                {"kind": "functions", "key": "src/b.rs::newfn", "from": null, "to": 9.0, "reason": "r", "owner": "o", "date": "2026-11-25"}
            ]
        }),
    );
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
}

#[test]
fn check_fails_closed_on_unparseable_base_config() {
    let f = fixture("check-bad-base", Layout::Single);
    let good_yaml = fs::read_to_string(f.repo.join("rust-tops.yaml")).expect("read good yaml");
    git(&f.repo, &["init", "-q", "-b", "main"]);
    fs::write(f.repo.join("rust-tops.yaml"), "[not valid yaml").expect("bad yaml");
    write_ledger_at(
        &f.repo.join("rust-tops-baseline.json"),
        &json!({"version": 2, "crate": "demo", "functions": {}}),
    );
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "bad-base"]);
    fs::write(f.repo.join("rust-tops.yaml"), good_yaml).expect("restore good yaml");
    assert_ne!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(0),
        "fail closed"
    );
}

#[test]
fn two_branches_touching_different_functions_merge_without_conflict() {
    let f = fixture("merge", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let base = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {\n    \"src/a.rs::alpha\": 12.0,\n    \"src/m.rs::mid\": 11.0,\n    \"src/z.rs::zeta\": 14.0\n  }\n}\n";
    let v2_path = f.repo.join("rust-tops-baseline.json");
    fs::write(&v2_path, base).expect("base v2");
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "base"]);

    git(&f.repo, &["checkout", "-q", "-b", "branch-a"]);
    fs::write(&v2_path, base.replace("12.0", "9.5")).expect("a v2");
    git(&f.repo, &["commit", "-am", "lower alpha"]);

    git(&f.repo, &["checkout", "-q", "main"]);
    git(&f.repo, &["checkout", "-q", "-b", "branch-b"]);
    fs::write(&v2_path, base.replace("14.0", "10.0")).expect("b v2");
    git(&f.repo, &["commit", "-am", "lower zeta"]);

    git(&f.repo, &["merge", "-q", "--no-edit", "branch-a"]);
    let (out, text) = tops(&f, &["baseline", "--check", "--base", "main"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let merged: Value =
        serde_json::from_str(&fs::read_to_string(&v2_path).expect("merged")).expect("json");
    assert_eq!(
        merged.get("functions"),
        Some(&json!({"src/a.rs::alpha": 9.5, "src/m.rs::mid": 11.0, "src/z.rs::zeta": 10.0}))
    );
}

#[test]
fn crap_baseline_alias_works_with_deprecation_warning() {
    let f = fixture("alias", Layout::Single);
    write_reports(&f, 100, &[("./src/a.rs", "legacy", 12.0)]);
    assert_eq!(
        tops(&f, &["gate"]).0.status.code(),
        Some(1),
        "over cap before baseline"
    );
    let (out, text) = tops(&f, &["crap-baseline"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("deprecated") && text.contains("cargo tops baseline"),
        "{text}"
    );
}

#[test]
fn check_accepts_first_ledger_when_base_has_no_ledger_or_yaml() {
    let f = fixture("first-ledger", Layout::Single);
    let good_yaml = fs::read_to_string(f.repo.join("rust-tops.yaml")).expect("read yaml");
    fs::remove_file(f.repo.join("rust-tops.yaml")).expect("rm yaml");
    git(&f.repo, &["init", "-q", "-b", "main"]);
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "initial"]);

    fs::write(f.repo.join("rust-tops.yaml"), good_yaml).expect("restore yaml");
    write_ledger_at(
        &f.repo.join("rust-tops-baseline.json"),
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::alpha": 10.0}}),
    );
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("first ledger"), "{text}");
}

#[test]
fn coverage_only_init_writes_empty_functions_without_crap_json() {
    let f = fixture("cov-only-init", Layout::Single);
    disable_crap(&f);
    write_reports(&f, 100, &[("./src/a.rs", "clean", 1.0)]);
    let (out, text) = tops(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("cargo tops baseline --init"), "{text}");
    assert!(
        !f.repo.join("target/rust-tops/crap.json").exists(),
        "crap-off gate writes no crap.json"
    );
    let (init, init_text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(init.status.code(), Some(0), "{init_text}");
    let doc = read_v2_doc(&f);
    assert_eq!(doc.get("functions"), Some(&json!({})), "{doc}");
    assert!(doc.get("coverage").is_none(), "{doc}");
    assert_eq!(
        tops(&f, &["gate"]).0.status.code(),
        Some(0),
        "passes after init"
    );
}

#[test]
fn coverage_only_init_ignores_a_stale_crap_json() {
    let f = fixture("cov-only-stale", Layout::Single);
    disable_crap(&f);
    write_reports(&f, 100, &[("./src/a.rs", "clean", 1.0)]);
    assert_eq!(
        tops(&f, &["gate"]).0.status.code(),
        Some(1),
        "missing ledger"
    );
    let stale = json!({"version": "0.9.0", "entries": [
        {"file": "./src/a.rs", "function": "big", "line": 1, "cyclomatic": 1.0, "coverage": 100.0, "crap": 12.0},
        {"file": "./src/a.rs", "function": "mid", "line": 1, "cyclomatic": 1.0, "coverage": 100.0, "crap": 8.0}
    ]});
    fs::write(f.repo.join("target/rust-tops/crap.json"), stale.to_string())
        .expect("stale crap.json");
    let (init, text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(init.status.code(), Some(0), "{text}");
    let doc = read_v2_doc(&f);
    assert_eq!(doc.get("functions"), Some(&json!({})), "{doc}");
    assert!(
        doc.pointer("/functions/src/a.rs::big").is_none(),
        "stale functions must not be ingested: {doc}"
    );
}

fn layer_verdict(f: &Fixture, id: &str) -> Option<String> {
    let raw = fs::read_to_string(f.repo.join("target/rust-tops/report.json")).expect("report");
    let doc: Value = serde_json::from_str(&raw).expect("json");
    doc.get("layers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
        .and_then(|row| {
            row.get("verdict")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
}

#[test]
fn a_corrupt_ledger_does_not_fail_when_nothing_is_judged() {
    let f = fixture_with_class("corrupt-none", "workspace-root", Layout::Single);
    disable_crap(&f);
    disable_static_lint(&f);
    write_reports(&f, 100, &[("./src/a.rs", "ok", 1.0)]);
    fs::write(f.repo.join("rust-tops-baseline.json"), "{").expect("write");
    let (out, text) = tops(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(!text.contains("coverage: baseline"), "{text}");
    assert!(!text.contains("crap: baseline"), "{text}");
}

#[test]
fn a_corrupt_ledger_fails_only_crap_when_coverage_floors_are_unset() {
    let f = fixture_with_class("corrupt-crap", "workspace-root", Layout::Single);
    edit_yaml(&f, |doc| {
        set_key(doc, "/gates/crap", "threshold", Some(json!(6.0)));
    });
    write_reports(&f, 100, &[("./src/a.rs", "ok", 1.0)]);
    fs::write(f.repo.join("rust-tops-baseline.json"), "{").expect("write");
    let (out, text) = tops(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("crap: baseline"), "{text}");
    assert!(!text.contains("coverage: baseline"), "{text}");
    assert_eq!(
        layer_verdict(&f, "coverage").as_deref(),
        Some("pass"),
        "{text}"
    );
    assert_eq!(layer_verdict(&f, "crap").as_deref(), Some("fail"), "{text}");
}

fn plant_stale_crap(f: &Fixture, function: &str, score: f64) {
    fs::write(
        f.repo.join("target/rust-tops/crap.json"),
        json!({"version": "0.9.0", "entries": [{"file": "./src/a.rs", "function": function, "line": 1, "cyclomatic": 1.0, "coverage": 100.0, "crap": score}]}).to_string(),
    )
    .expect("stale crap.json");
}

#[test]
fn coverage_only_refresh_raises_coverage_and_keeps_functions() {
    let f = fixture("cov-only-refresh", Layout::Single);
    disable_crap(&f);
    write_reports(&f, 80, &[("./src/a.rs", "stale", 20.0)]);
    assert_eq!(
        tops(&f, &["gate"]).0.status.code(),
        Some(1),
        "missing ledger"
    );
    assert_eq!(tops(&f, &["baseline", "--init"]).0.status.code(), Some(0));
    let mut doc = read_v2_doc(&f);
    set_key(
        &mut doc,
        "",
        "functions",
        Some(json!({"src/a.rs::kept": 9.0})),
    );
    write_ledger_at(&f.repo.join("rust-tops-baseline.json"), &doc);
    write_reports(&f, 90, &[("./src/a.rs", "stale", 20.0)]);
    assert_eq!(tops(&f, &["gate"]).0.status.code(), Some(0), "listed");
    plant_stale_crap(&f, "stale", 20.0);
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let refreshed = read_v2_doc(&f);
    assert_eq!(
        refreshed.get("functions"),
        Some(&json!({"src/a.rs::kept": 9.0})),
        "{refreshed}"
    );
    assert_eq!(
        refreshed.pointer("/coverage/crate_line"),
        Some(&json!(90.0)),
        "{refreshed}"
    );
}

fn read_v2_doc(f: &Fixture) -> Value {
    serde_json::from_str(&fs::read_to_string(f.repo.join("rust-tops-baseline.json")).expect("v2"))
        .expect("json")
}

fn init_below_floor(f: &Fixture) {
    write_reports(f, 80, &[("./src/a.rs", "clean", 5.0)]);
    assert_eq!(
        tops(f, &["gate"]).0.status.code(),
        Some(1),
        "missing baseline"
    );
    let (out, text) = tops(f, &["baseline", "--init"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
}

#[test]
fn rt_l12_init_records_below_floor_coverage_then_gate_passes() {
    let f = fixture("rt-l12", Layout::Single);
    init_below_floor(&f);
    let doc = read_v2_doc(&f);
    assert_eq!(
        doc.pointer("/coverage/crate_line"),
        Some(&json!(80.0)),
        "crate_line"
    );
    assert_eq!(
        doc.pointer("/coverage/crate_region"),
        Some(&json!(80.0)),
        "crate_region"
    );
    assert_eq!(
        doc.get("coverage")
            .and_then(|c| c.get("files"))
            .and_then(|files| files.get("src/a.rs")),
        Some(&json!(80.0)),
        "file"
    );
    assert_eq!(
        tops(&f, &["gate"]).0.status.code(),
        Some(0),
        "passes after init"
    );
}

#[test]
fn rt_l12_drop_fails_and_refresh_raises_toward_the_floor() {
    let f = fixture("rt-l12-refresh", Layout::Single);
    init_below_floor(&f);
    write_reports(&f, 70, &[("./src/a.rs", "clean", 5.0)]);
    let (out, text) = tops(&f, &["gate"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("dropped below baseline 80.00"), "{text}");
    write_reports(&f, 90, &[("./src/a.rs", "clean", 5.0)]);
    assert_eq!(tops(&f, &["gate"]).0.status.code(), Some(0), "improved");
    assert_eq!(tops(&f, &["baseline"]).0.status.code(), Some(0), "refresh");
    let refreshed = read_v2_doc(&f);
    assert_eq!(
        refreshed.pointer("/coverage/crate_line"),
        Some(&json!(90.0)),
        "raised"
    );
    assert!(refreshed.pointer("/coverage/crate_region").is_none());
    assert!(refreshed.pointer("/coverage/files").is_none());
}

fn git_seeded(name: &str, ledger: &Value) -> Fixture {
    let f = fixture(name, Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    write_ledger_at(&f.repo.join("rust-tops-baseline.json"), ledger);
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "base"]);
    f
}

fn cov_ledger(coverage: &Value, regressions: Option<Value>) -> Value {
    let mut doc = json!({"version": 2, "crate": "demo", "functions": {}, "coverage": coverage});
    if let Some(regressions) = regressions {
        doc.as_object_mut()
            .expect("object")
            .insert("regressions".into(), regressions);
    }
    doc
}

fn below_floor_cov() -> Value {
    json!({"crate_line": 80.0, "crate_region": 80.0, "files": {"src/a.rs": 70.0}})
}

#[test]
fn check_rejects_coverage_at_or_above_the_floor() {
    let f = git_seeded("check-cov-floor", &cov_ledger(&below_floor_cov(), None));
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(0),
        "clean"
    );
    write_ledger_at(
        &f.repo.join("rust-tops-baseline.json"),
        &cov_ledger(&json!({"crate_line": 95.0}), None),
    );
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "at floor"
    );
}

#[test]
fn check_rejects_coverage_drops_without_a_record() {
    let f = git_seeded("check-cov-drop", &cov_ledger(&below_floor_cov(), None));
    let dropped = json!({"crate_line": 70.0, "crate_region": 80.0, "files": {"src/a.rs": 60.0, "src/b.rs": 50.0}});
    write_ledger_at(
        &f.repo.join("rust-tops-baseline.json"),
        &cov_ledger(&dropped, None),
    );
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("crate_line") && text.contains("src/b.rs"),
        "{text}"
    );
}

#[test]
fn check_accepts_exact_coverage_regressions_and_rejects_wrong_kind() {
    let f = git_seeded("check-cov-reg", &cov_ledger(&below_floor_cov(), None));
    let dropped = json!({"crate_line": 70.0, "crate_region": 80.0, "files": {"src/a.rs": 60.0, "src/b.rs": 50.0}});
    let recs = json!([
        {"kind": "coverage", "key": "crate_line", "from": 80.0, "to": 70.0, "reason": "r", "owner": "o", "date": "2026-11-27"},
        {"kind": "coverage.files", "key": "src/a.rs", "from": 70.0, "to": 60.0, "reason": "r", "owner": "o", "date": "2026-11-27"},
        {"kind": "coverage.files", "key": "src/b.rs", "from": null, "to": 50.0, "reason": "r", "owner": "o", "date": "2026-11-27"}
    ]);
    write_ledger_at(
        &f.repo.join("rust-tops-baseline.json"),
        &cov_ledger(&dropped, Some(recs)),
    );
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(0),
        "matched"
    );
    let wrong = json!([{"kind": "functions", "key": "crate_line", "from": 80.0, "to": 70.0, "reason": "r", "owner": "o", "date": "2026-11-27"}]);
    write_ledger_at(
        &f.repo.join("rust-tops-baseline.json"),
        &cov_ledger(&dropped, Some(wrong)),
    );
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "wrong kind"
    );
}

#[test]
fn check_rejects_coverage_when_floor_unset() {
    let ws = fixture_with_class("check-cov-unset", "workspace-root", Layout::Single);
    git(&ws.repo, &["init", "-q", "-b", "main"]);
    write_ledger_at(
        &ws.repo.join("rust-tops-baseline.json"),
        &cov_ledger(&json!({"crate_line": 80.0}), None),
    );
    assert_eq!(
        tops(&ws, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "unset floor"
    );
}

#[test]
fn check_rejects_moved_coverage_ledger_drop() {
    let moved = git_seeded(
        "check-cov-moved",
        &cov_ledger(
            &json!({"crate_line": 80.0, "files": {"src/a.rs": 70.0}}),
            None,
        ),
    );
    fs::remove_file(moved.repo.join("rust-tops-baseline.json")).expect("rm");
    write_json(
        &moved.repo.join("debt/ledger.json"),
        &cov_ledger(
            &json!({"crate_line": 70.0, "files": {"src/a.rs": 70.0}}),
            None,
        ),
    );
    edit_yaml(&moved, |doc| {
        set_key(doc, "", "baseline", Some(json!("debt/ledger.json")))
    });
    assert_eq!(
        tops(&moved, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "moved ledger"
    );
}

#[test]
fn two_branches_touching_non_adjacent_coverage_files_merge_without_conflict() {
    let f = fixture("merge-cov", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let base = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {},\n  \"coverage\": {\n    \"files\": {\n      \"src/a.rs\": 70.0,\n      \"src/m.rs\": 65.0,\n      \"src/z.rs\": 60.0\n    }\n  }\n}\n";
    let v2_path = f.repo.join("rust-tops-baseline.json");
    fs::write(&v2_path, base).expect("base v2");
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "base"]);

    git(&f.repo, &["checkout", "-q", "-b", "branch-a"]);
    fs::write(&v2_path, base.replace("70.0", "72.0")).expect("a v2");
    git(&f.repo, &["commit", "-am", "raise a"]);

    git(&f.repo, &["checkout", "-q", "main"]);
    git(&f.repo, &["checkout", "-q", "-b", "branch-b"]);
    fs::write(&v2_path, base.replace("60.0", "62.0")).expect("b v2");
    git(&f.repo, &["commit", "-am", "raise z"]);

    git(&f.repo, &["merge", "-q", "--no-edit", "branch-a"]);
    let (out, text) = tops(&f, &["baseline", "--check", "--base", "main"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let merged: Value =
        serde_json::from_str(&fs::read_to_string(&v2_path).expect("merged")).expect("json");
    assert_eq!(
        merged.pointer("/coverage/files"),
        Some(&json!({"src/a.rs": 72.0, "src/m.rs": 65.0, "src/z.rs": 62.0}))
    );
}

#[test]
fn refresh_refuses_a_coverage_drop_or_new_below_floor_file() {
    let f = fixture("refresh-cov", Layout::Single);
    write_reports(&f, 80, &[("./src/a.rs", "clean", 5.0)]);
    let _ = tops(&f, &["gate"]);
    assert_eq!(tops(&f, &["baseline", "--init"]).0.status.code(), Some(0));
    let before = fs::read_to_string(f.repo.join("rust-tops-baseline.json")).expect("v2");

    write_reports(&f, 70, &[("./src/a.rs", "clean", 5.0)]);
    assert_eq!(
        tops(&f, &["gate"]).0.status.code(),
        Some(1),
        "drop fails gate"
    );
    assert_eq!(
        tops(&f, &["baseline"]).0.status.code(),
        Some(1),
        "refresh after fail"
    );

    write_reports(&f, 80, &[("./src/a.rs", "clean", 5.0)]);
    assert_eq!(tops(&f, &["gate"]).0.status.code(), Some(0));
    let extra = json!({"type": "llvm.coverage.json.export", "data": [{"files": [
        {"filename": "src/a.rs", "summary": {"lines": {"covered": 80, "count": 100}, "regions": {"covered": 80, "count": 100}}},
        {"filename": "src/new.rs", "summary": {"lines": {"covered": 50, "count": 100}, "regions": {"covered": 50, "count": 100}}}
    ]}]});
    fs::write(
        f.repo.join("target/rust-tops/coverage.json"),
        extra.to_string(),
    )
    .expect("tamper coverage");
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("src/new.rs"), "{text}");
    let after = fs::read_to_string(f.repo.join("rust-tops-baseline.json")).expect("v2");
    assert_eq!(before, after, "file untouched");
}

#[test]
fn init_writes_both_ratchet_sections_even_when_empty() {
    let f = fixture("g2-init-sections", Layout::Single);
    write_reports(&f, 100, &[]);
    assert_eq!(
        tops(&f, &["gate"]).0.status.code(),
        Some(1),
        "no baseline yet"
    );
    let (out, text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let doc = ledger_doc(&f);
    assert_eq!(doc.get("lints"), Some(&json!({})), "{doc}");
    let suppressions = doc
        .get("suppressions")
        .and_then(Value::as_object)
        .expect("an adopted suppressions section");
    assert!(
        suppressions
            .keys()
            .all(|key| key == ".cargo-crap.toml::exclude"),
        "only the kit's own excludes are recorded: {doc}"
    );
}

#[test]
fn init_refuses_when_static_lint_did_not_run() {
    let f = fixture("g2-init-nolint", Layout::Single);
    write_reports(&f, 100, &[]);
    disable_static_lint(&f);
    tops(&f, &["gate"]);
    let (out, text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("static-lint"), "{text}");
    assert!(!ledger_path(&f).exists(), "no ledger is written");
}

#[test]
fn init_refuses_when_the_artifacts_are_missing() {
    let f = fixture("g2-init-noart", Layout::Single);
    write_reports(&f, 100, &[]);
    tops(&f, &["gate"]);
    fs::remove_file(f.repo.join("target/rust-tops/lints.json")).expect("remove lints");
    let (out, text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("lints.json"), "{text}");
    assert!(!ledger_path(&f).exists(), "no ledger is written");
}

#[test]
fn refresh_adopts_absent_sections_lowers_counts_and_removes_stale_keys() {
    let f = fixture("g2-refresh", Layout::Single);
    write_reports(&f, 100, &[]);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    fs::write(f.repo.join("src/a.rs"), "#![allow(clippy::todo)]\n").expect("a");
    commit(&f, "one suppression");
    write_ledger(&f, &base_ledger());
    let (gate, gate_text) = tops(&f, &["gate"]);
    assert_eq!(gate.status.code(), Some(0), "{gate_text}");
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let doc = ledger_doc(&f);
    assert_eq!(
        section_get(&doc, "suppressions", "src/a.rs::allow(clippy::todo)"),
        Some(&json!(1)),
        "{doc}"
    );
    assert_eq!(doc.get("lints"), Some(&json!({})), "{doc}");

    let mut doc = ledger_doc(&f);
    section_mut(&mut doc, "suppressions").insert("src/a.rs::allow(clippy::todo)".into(), json!(3));
    section_mut(&mut doc, "suppressions")
        .insert("src/gone.rs::allow(clippy::panic)".into(), json!(2));
    write_ledger(&f, &doc);
    let (gate, gate_text) = tops(&f, &["gate"]);
    assert_eq!(gate.status.code(), Some(0), "{gate_text}");
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let doc = ledger_doc(&f);
    assert_eq!(
        section_get(&doc, "suppressions", "src/a.rs::allow(clippy::todo)"),
        Some(&json!(1)),
        "lowered to the census: {doc}"
    );
    assert!(
        section_get(&doc, "suppressions", "src/gone.rs::allow(clippy::panic)").is_none(),
        "the stale key is removed: {doc}"
    );
}

#[test]
fn refresh_refuses_a_rise_and_keeps_the_file_byte_identical() {
    let f = fixture("g2-refresh-rise", Layout::Single);
    write_reports(&f, 100, &[]);
    write_ledger(&f, &base_ledger());
    assert_eq!(tops(&f, &["gate"]).0.status.code(), Some(0));
    assert_eq!(tops(&f, &["baseline"]).0.status.code(), Some(0));
    let before = fs::read_to_string(ledger_path(&f)).expect("ledger");
    fs::write(f.repo.join("src/new.rs"), "").expect("new source");
    write_json(
        &f.repo.join("target/rust-tops/suppressions.json"),
        &json!({"src/new.rs::allow(clippy::panic)": 2}),
    );
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("not in baseline"), "{text}");
    let after = fs::read_to_string(ledger_path(&f)).expect("ledger");
    assert_eq!(before, after, "the ledger stays byte-identical");
}

#[test]
fn check_rejects_a_deleted_adopted_section() {
    let f = fixture("g2-check-del", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let mut doc = base_ledger();
    put(
        &mut doc,
        "suppressions",
        json!({"src/a.rs::allow(clippy::todo)": 1}),
    );
    write_ledger(&f, &doc);
    commit(&f, "adopt suppressions");
    write_ledger(&f, &base_ledger());
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("deleted"), "{text}");
}

#[test]
fn check_accepts_the_first_adoption_and_says_so() {
    let f = fixture("g2-check-adopt", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    write_ledger(&f, &base_ledger());
    commit(&f, "pre-2.4 ledger");
    let mut doc = base_ledger();
    put(&mut doc, "lints", json!({}));
    put(
        &mut doc,
        "suppressions",
        json!({"src/a.rs::allow(clippy::todo)": 1}),
    );
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("adopted for the first time"), "{text}");
}

fn ledger_with_section(section: &str, entry: &str) -> String {
    format!(
        "{{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {{}},\n  \"{section}\": {{\n{entry}\n  }}\n}}\n"
    )
}

fn check_raw(f: &Fixture, raw: &str) -> (Option<i32>, String) {
    fs::write(ledger_path(f), raw).expect("ledger");
    let (out, text) = tops(f, &["baseline", "--check"]);
    (out.status.code(), text)
}

fn rise_records() -> Value {
    json!([
        {
            "kind": "suppressions",
            "key": "src/a.rs::allow(clippy::todo)",
            "from": 1,
            "to": 2,
            "reason": "one more suppression while the helper lands",
            "owner": "demo",
            "date": "2026-01-01"
        },
        {
            "kind": "suppressions",
            "key": "src/b.rs::allow(clippy::panic)",
            "from": null,
            "to": 1,
            "reason": "new module's single suppression",
            "owner": "demo",
            "date": "2026-01-01"
        }
    ])
}

#[test]
fn check_rejects_a_rise_or_a_new_key_unless_a_record_covers_it() {
    let f = fixture("g2-check-rise", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let mut doc = base_ledger();
    put(
        &mut doc,
        "suppressions",
        json!({"src/a.rs::allow(clippy::todo)": 1}),
    );
    write_ledger(&f, &doc);
    commit(&f, "adopt one suppression");
    let mut doc = ledger_doc(&f);
    section_mut(&mut doc, "suppressions").insert("src/a.rs::allow(clippy::todo)".into(), json!(2));
    section_mut(&mut doc, "suppressions").insert("src/b.rs::allow(clippy::panic)".into(), json!(1));
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("src/a.rs::allow(clippy::todo) (1 -> 2)"),
        "{text}"
    );
    assert!(
        text.contains("src/b.rs::allow(clippy::panic) (absent -> 1)"),
        "{text}"
    );

    put(&mut doc, "regressions", rise_records());
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
}

#[test]
fn check_rejects_non_canonical_layout_zero_counts_and_unknown_keys() {
    let f = fixture("g2-check-form", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    write_ledger(&f, &base_ledger());
    commit(&f, "empty ledger");

    let mut doc = base_ledger();
    put(&mut doc, "lints", json!({"not-a-key": 1}));
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("<rel-file>::<lint>"), "{text}");

    let mut doc = base_ledger();
    put(
        &mut doc,
        "suppressions",
        json!({"src/a.rs::deny(clippy::todo)": 1}),
    );
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("allow(<lint>)"), "{text}");

    let mut doc = base_ledger();
    put(
        &mut doc,
        "suppressions",
        json!({"src/a.rs::allow(clippy::todo)": 0}),
    );
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("suppressions") || text.contains("0"),
        "{text}"
    );

    let raw = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {},\n  \"lints\": {\"src/a.rs::clippy::todo\": 1}\n}\n";
    fs::write(ledger_path(&f), raw).expect("ledger");
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("one entry per line"), "{text}");
}

#[test]
fn kit_ledger_has_no_crap_entries_and_keeps_both_sections() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(
        !root.join("rust-tops-baseline.json").exists(),
        "the kit runs under enforce: hard with no debt ledger"
    );
    let yaml = fs::read_to_string(root.join("rust-tops.yaml")).expect("kit config");
    assert!(yaml.contains("enforce: hard"), "{yaml}");
}

fn suppressed(section: &str, entry: &str) -> String {
    ledger_with_section(section, entry)
}

fn non_canonical_ledgers() -> Vec<(&'static str, String)> {
    vec![
        (
            "line number",
            suppressed("lints", "    \"src/lib.rs#L1::clippy::wrap_used\": 1,"),
        ),
        (
            "trailing space",
            suppressed("lints", "    \"src/lib.rs ::clippy::unwrap_used\": 1,"),
        ),
        (
            "dot slash",
            suppressed("lints", "    \"./src/lib.rs::clippy::unwrap_used\": 1,"),
        ),
        (
            "backslash",
            suppressed("lints", "    \"src\\\\lib.rs::clippy::unwrap_used\": 1,"),
        ),
        (
            "crap file mutants",
            suppressed(
                "suppressions",
                "    \".cargo-crap.toml::mutants::skip\": 1,",
            ),
        ),
        (
            "compact value",
            suppressed("lints", "    \"src/lib.rs::clippy::unwrap_used\":1,"),
        ),
        (
            "double space",
            suppressed("lints", "    \"src/lib.rs::clippy::unwrap_used\":  1,"),
        ),
        (
            "crlf",
            suppressed("lints", "    \"src/lib.rs::clippy::unwrap_used\": 1,")
                .replace('\n', "\r\n"),
        ),
    ]
}

fn non_canonical_scalars() -> Vec<(&'static str, String)> {
    let entry = "    \"src/lib.rs::clippy::unwrap_used\": 1,";
    vec![
        (
            "compact crate",
            ledger_with_section("lints", entry)
                .replace("\"crate\": \"demo\"", "\"crate\":\"demo\""),
        ),
        (
            "compact version",
            ledger_with_section("lints", entry).replace("\"version\": 2", "\"version\":2"),
        ),
    ]
}

#[test]
fn check_rejects_every_non_canonical_key_and_line_form() {
    let f = fixture("g2-check-forms", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    write_ledger(&f, &base_ledger());
    commit(&f, "empty ledger");
    for (name, raw) in non_canonical_ledgers()
        .into_iter()
        .chain(non_canonical_scalars())
    {
        let (code, text) = check_raw(&f, &raw);
        assert_eq!(code, Some(1), "{name} passed: {text}");
    }
}

#[test]
fn check_rejects_a_duplicate_regressions_record() {
    let f = fixture("g2-check-dupe", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let mut doc = base_ledger();
    put(
        &mut doc,
        "suppressions",
        json!({"src/a.rs::allow(clippy::todo)": 1}),
    );
    write_ledger(&f, &doc);
    commit(&f, "adopt one suppression");
    let mut doc = ledger_doc(&f);
    section_mut(&mut doc, "suppressions").insert("src/a.rs::allow(clippy::todo)".into(), json!(2));
    let rec = json!({
        "kind": "suppressions",
        "key": "src/a.rs::allow(clippy::todo)",
        "from": 1,
        "to": 2,
        "reason": "one more suppression",
        "owner": "demo",
        "date": "2026-01-01"
    });
    put(&mut doc, "regressions", json!([rec.clone(), rec]));
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("more than one identical regressions record"),
        "{text}"
    );
}

#[test]
fn init_refuses_artifacts_from_another_crate() {
    let f = fixture("g2-init-foreign", Layout::Single);
    write_reports(&f, 100, &[]);
    tops(&f, &["gate"]);
    write_json(
        &f.repo.join("target/rust-tops/suppressions.json"),
        &json!({"src/absent.rs::allow(clippy::todo)": 1}),
    );
    let (out, text) = tops(&f, &["baseline", "--init"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("not in the instance"), "{text}");
    assert!(!ledger_path(&f).exists(), "no ledger is written");
}

#[test]
fn a_refresh_refusal_exits_one_and_names_a_dry_run() {
    let f = fixture("g2-refresh-dry", Layout::Single);
    write_reports(&f, 100, &[]);
    write_ledger(&f, &base_ledger());
    tops(&f, &["gate", "--dry-run"]);
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("dry-run"), "{text}");

    tops(&f, &["gate"]);
    fs::remove_file(f.repo.join("target/rust-tops/lints.json")).expect("remove lints");
    let (out, text) = tops(&f, &["baseline"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("lints.json"), "{text}");
}

/// The canonical ledger every layout case starts from.
fn layout_ledger(f: &Fixture) -> String {
    let mut doc = base_ledger();
    put(
        &mut doc,
        "suppressions",
        json!({
            "src/a.rs::allow(clippy::todo)": 1,
            "src/b.rs::expect(dead_code)": 2
        }),
    );
    write_ledger(f, &doc);
    commit(f, "canonical ledger");
    let good = fs::read_to_string(ledger_path(f)).expect("ledger");
    let (code, text) = check_raw(f, &good);
    assert_eq!(code, Some(0), "the control passes: {text}");
    good
}

/// `--check` fails, and the message names the first differing line with its
/// texts and the canonical form's sha.
fn assert_layout_rejected(f: &Fixture, raw: &str) {
    let (code, text) = check_raw(f, raw);
    assert_eq!(code, Some(1), "the case passed: {text}");
    let sha = text.split("blob sha ").nth(1).unwrap_or("");
    assert!(
        sha.len() >= 40 && sha.chars().take(40).all(|c| c.is_ascii_hexdigit()),
        "no canonical sha in: {text}"
    );
    assert!(
        text.contains("line ") || text.contains("final newline"),
        "no differing line in: {text}"
    );
}

fn layout_fixture(tag: &str) -> (Fixture, String) {
    let f = fixture(tag, Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let good = layout_ledger(&f);
    (f, good)
}

#[test]
fn check_rejects_tab_indentation_with_the_line_and_the_sha() {
    let (f, good) = layout_fixture("g3-tabs");
    assert_layout_rejected(&f, &good.replace("  \"crate\"", "\t\"crate\""));
}

#[test]
fn check_rejects_a_blank_line_with_the_line_and_the_sha() {
    let (f, good) = layout_fixture("g3-blank");
    let raw = good.replacen("{\n", "{\n\n", 1);
    let (_, text) = check_raw(&f, &raw);
    assert!(text.contains("line 2:"), "{text}");
    assert_layout_rejected(&f, &raw);
}

#[test]
fn check_rejects_a_missing_final_newline_with_the_line_and_the_sha() {
    let (f, good) = layout_fixture("g3-no-final");
    assert_layout_rejected(&f, good.trim_end_matches('\n'));
}

#[test]
fn check_rejects_an_extra_final_newline_with_the_line_and_the_sha() {
    let (f, good) = layout_fixture("g3-extra-final");
    assert_layout_rejected(&f, &format!("{good}\n"));
}

#[test]
fn check_rejects_crlf_with_the_line_and_the_sha() {
    let (f, good) = layout_fixture("g3-crlf");
    let raw = good.replace('\n', "\r\n");
    let (_, text) = check_raw(&f, &raw);
    assert!(text.contains("LF"), "{text}");
    assert_layout_rejected(&f, &raw);
}

#[test]
fn check_rejects_a_byte_order_mark_with_the_line_and_the_sha() {
    let (f, good) = layout_fixture("g3-bom");
    assert_layout_rejected(&f, &format!("\u{feff}{good}"));
}

#[test]
fn check_rejects_reordered_top_level_keys_with_the_line_and_the_sha() {
    let (f, _) = layout_fixture("g3-order");
    let reordered = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"suppressions\": {\n    \"src/a.rs::allow(clippy::todo)\": 1,\n    \"src/b.rs::expect(dead_code)\": 2\n  },\n  \"functions\": {}\n}\n";
    assert_layout_rejected(&f, reordered);
}

#[test]
fn check_rejects_moved_section_keys_with_the_line_and_the_sha() {
    let (f, _) = layout_fixture("g3-moved");
    let moved = "{\n  \"version\": 2,\n  \"crate\": \"demo\",\n  \"functions\": {},\n  \"suppressions\": {\n    \"src/b.rs::expect(dead_code)\": 2,\n    \"src/a.rs::allow(clippy::todo)\": 1\n  }\n}\n";
    let (_, text) = check_raw(&f, moved);
    assert!(text.contains("sorted lexicographically"), "{text}");
    assert_layout_rejected(&f, moved);
}

#[test]
fn check_rejects_compact_separators_with_the_line_and_the_sha() {
    let (f, good) = layout_fixture("g3-compact");
    let raw = good.replace(",\n", ",");
    let (_, text) = check_raw(&f, &raw);
    assert!(text.contains("one value per line"), "{text}");
    assert_layout_rejected(&f, &raw);
}

/// A fixture whose crate has a non-ASCII source file and a committed ledger.
fn unicode_fixture(name: &str) -> Fixture {
    let f = fixture(name, Layout::Single);
    fs::create_dir_all(f.repo.join("src")).expect("src");
    fs::write(f.repo.join("src/é.rs"), "pub fn ok() {}\n").expect("unicode source");
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let mut doc = base_ledger();
    put(
        &mut doc,
        "lints",
        json!({"src/e.rs::clippy::unwrap_used": 1}),
    );
    write_ledger(&f, &doc);
    commit(&f, "ascii key only");
    f
}

#[test]
fn a_unicode_path_is_a_key_like_any_other() {
    let f = unicode_fixture("g2-check-unicode");
    let mut doc = ledger_doc(&f);
    section_mut(&mut doc, "lints").insert("src/é.rs::clippy::unwrap_used".into(), json!(1));
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "a new key, judged: {text}");
    assert!(
        text.contains("src/é.rs::clippy::unwrap_used (absent -> 1)"),
        "{text}"
    );
}

#[test]
fn a_unicode_key_round_trips_through_a_record() {
    let f = unicode_fixture("g2-check-unicode-record");
    let mut doc = ledger_doc(&f);
    section_mut(&mut doc, "lints").insert("src/é.rs::clippy::unwrap_used".into(), json!(1));
    put(
        &mut doc,
        "regressions",
        json!([{
            "kind": "lints",
            "key": "src/é.rs::clippy::unwrap_used",
            "from": null,
            "to": 1,
            "reason": "the non-ASCII module's one suppression",
            "owner": "demo",
            "date": "2026-01-01"
        }]),
    );
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(0), "covered by a record: {text}");
}

#[test]
fn a_case_different_path_is_a_different_key() {
    let f = unicode_fixture("g2-check-case");
    let mut doc = ledger_doc(&f);
    section_mut(&mut doc, "lints").insert("src/E.rs::clippy::unwrap_used".into(), json!(1));
    write_ledger(&f, &doc);
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "a case-different path is a different key: {text}"
    );
    assert!(text.contains("src/E.rs::clippy::unwrap_used"), "{text}");
}

#[test]
fn check_no_ledger_is_a_no_op_for_hard_enforce() {
    let f = fixture("check-no-ledger-hard", Layout::Single);
    edit_yaml(&f, |doc| set_key(doc, "", "enforce", Some(json!("hard"))));
    assert!(!ledger_path(&f).exists());
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("no baseline ledger") && text.contains("nothing to check"),
        "{text}"
    );
}

#[test]
fn check_ratchet_with_no_ledger_anywhere_reports_first_ledger() {
    let f = fixture("check-no-ledger-ratchet", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    commit(&f, "base without ledger");
    assert!(!ledger_path(&f).exists());
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("first ledger"), "{text}");
}

#[test]
fn check_ratchet_deleted_ledger_refuses_instead_of_io_error() {
    let f = fixture("check-deleted-ratchet", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    write_ledger(&f, &base_ledger());
    commit(&f, "base ledger");
    git(&f.repo, &["checkout", "-q", "-b", "pr"]);
    fs::remove_file(ledger_path(&f)).expect("remove ledger");
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(1), "uncommitted deletion: {text}");
    assert!(text.contains("baseline ledger deleted"), "{text}");
    commit(&f, "delete ledger");
    let (out, text) = tops(&f, &["baseline", "--check", "--base", "main"]);
    assert_eq!(out.status.code(), Some(1), "committed deletion: {text}");
    assert!(
        text.contains("baseline ledger deleted") && text.contains("not a reset"),
        "{text}"
    );
}

#[test]
fn check_compares_moved_custom_baseline_path_with_base_resolution() {
    let f = fixture("check-moved-custom", Layout::Single);
    git(&f.repo, &["init", "-q", "-b", "main"]);
    write_ledger_at(
        &f.repo.join("debt/base.json"),
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::alpha": 10.0}}),
    );
    edit_yaml(&f, |doc| {
        set_key(doc, "", "baseline", Some(json!("debt/base.json")))
    });
    commit(&f, "base custom ledger");
    fs::remove_file(f.repo.join("debt/base.json")).expect("remove old path");
    write_ledger_at(
        &f.repo.join("debt/next.json"),
        &json!({"version": 2, "crate": "demo", "functions": {"src/a.rs::alpha": 12.0}}),
    );
    edit_yaml(&f, |doc| {
        set_key(doc, "", "baseline", Some(json!("debt/next.json")))
    });
    assert_eq!(
        tops(&f, &["baseline", "--check"]).0.status.code(),
        Some(1),
        "new path compared with the base commit's custom path"
    );
    write_ledger_at(
        &f.repo.join("debt/next.json"),
        &json!({
            "version": 2,
            "crate": "demo",
            "functions": {"src/a.rs::alpha": 12.0},
            "regressions": [{
                "kind": "functions", "key": "src/a.rs::alpha",
                "from": 10.0, "to": 12.0,
                "reason": "documented rise", "owner": "demo", "date": "2026-12-17"
            }]
        }),
    );
    let (out, text) = tops(&f, &["baseline", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
}

#[test]
fn issue_99_lint_rise_refused_unrecorded_and_passes_with_record() {
    let f = fixture("issue-99-lints", Layout::Single);
    fs::write(f.repo.join("src/a.rs"), "/// Documented.\npub fn a() {}\n").expect("source");
    git(&f.repo, &["init", "-q", "-b", "main"]);
    let base = json!({
        "version": 2, "crate": "demo", "functions": {},
        "lints": {"src/a.rs::missing_docs": 1}, "suppressions": {}
    });
    write_ledger(&f, &base);
    commit(&f, "main ledger");
    git(&f.repo, &["checkout", "-q", "-b", "feature"]);
    let (_, text) = tops(&f, &["baseline", "--check", "--base", "main"]);
    assert!(text.contains("ok:"), "clean branch passes: {text}");
    fs::write(f.repo.join("src/a.rs"), "pub fn a() {}\n").expect("undocumented");
    let mut bumped = base;
    section_mut(&mut bumped, "lints").insert("src/a.rs::missing_docs".into(), json!(2));
    write_ledger(&f, &bumped);
    commit(&f, "remove doc comment and raise lint allowance");
    let (out, text) = tops(&f, &["baseline", "--check", "--base", "main"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("lints src/a.rs::missing_docs (1 -> 2)"),
        "{text}"
    );
    put(
        &mut bumped,
        "regressions",
        json!([{
            "kind": "lints", "key": "src/a.rs::missing_docs",
            "from": 1, "to": 2,
            "reason": "temporary allowance while docs land",
            "owner": "demo", "date": "2026-12-17"
        }]),
    );
    write_ledger(&f, &bumped);
    commit(&f, "record the lint rise");
    let (out, text) = tops(&f, &["baseline", "--check", "--base", "main"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
}
