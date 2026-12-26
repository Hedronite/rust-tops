//! End-to-end `cargo tops gate --only complexity` integration tests.

use std::fs;
use std::process::Command;

use serde_json::{json, Value};

mod support {
    pub(crate) mod scratch;
}

use support::scratch::Scratch;

fn stage_crate(
    label: &str,
    lib_rs: &str,
    hot_paths: &[&str],
    complexity_cfg: Value,
    exemptions: Value,
) -> Scratch {
    let tmp = Scratch::temp(label).expect("scratch");
    fs::create_dir_all(tmp.join("src")).expect("src");
    fs::write(
        tmp.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("toml");
    fs::write(tmp.join("src/lib.rs"), lib_rs).expect("lib");
    let raw = include_str!("../templates/rust-tops.example.yaml");
    let mut doc: Value = serde_saphyr::from_str(raw).expect("parse yaml");
    if let Some(layers) = doc.get_mut("layers").and_then(Value::as_array_mut) {
        for layer in layers {
            if let Some(obj) = layer.as_object_mut() {
                let id = obj.get("id").and_then(Value::as_str).unwrap_or_default();
                obj.insert(
                    "enabled".into(),
                    Value::Bool(matches!(
                        id,
                        "complexity" | "security-advisory" | "property" | "fuzz"
                    )),
                );
            }
        }
    }
    if let Some(slot) = doc.pointer_mut("/crate/hot_paths") {
        *slot = json!(hot_paths);
    }
    if let Some(gates) = doc.get_mut("gates").and_then(Value::as_object_mut) {
        gates.insert("complexity".into(), complexity_cfg);
    }
    if let Some(root) = doc.as_object_mut() {
        root.insert("exemptions".into(), exemptions);
    }
    fs::write(
        tmp.join("rust-tops.yaml"),
        serde_json::to_string_pretty(&doc).expect("json"),
    )
    .expect("yaml");
    tmp
}

fn run_gate(dir: &Scratch) -> (Option<i32>, String, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate", "--path"])
        .arg(&dir.0)
        .args(["--only", "complexity"])
        .current_dir(&dir.0)
        .output()
        .expect("run gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let raw = fs::read_to_string(dir.join("target/rust-tops/report.json")).expect("report.json");
    let report: Value = serde_json::from_str(&raw).expect("parse report.json");
    (out.status.code(), text, report)
}

fn complexity_row(report: &Value) -> &Value {
    report
        .get("layers")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|r| r.get("id") == Some(&json!("complexity")))
        })
        .expect("complexity row")
}

#[test]
fn gate_advisory_passes_over_floor_and_writes_judged_complexity() {
    let dir = stage_crate(
        "cv1-gate-advisory",
        "pub fn hot(xs: &[u8]) { for _ in xs { for _ in xs {} } }\n",
        &["src/lib.rs::hot"],
        json!({ "mode": "advisory", "hot_path_max": "O(n log n)" }),
        json!([]),
    );
    let (code, text, report) = run_gate(&dir);
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("complexity judged in-process, no command"),
        "{text}"
    );
    let row = complexity_row(&report);
    assert_eq!(row.get("verdict"), Some(&json!("pass")));
    let judged = row
        .pointer("/judged/complexity")
        .expect("judged.complexity");
    assert_eq!(judged.get("over_floor"), Some(&json!(1)));
    assert_eq!(judged.get("functions"), Some(&json!(1)));
    assert_eq!(
        judged
            .get("findings")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
}

#[test]
fn gate_enforce_honors_live_exemption_and_fails_expired() {
    let lib = "pub fn hot(xs: &[u8]) { for _ in xs { for _ in xs {} } }\n";
    let live = stage_crate(
        "cv1-gate-live-ex",
        lib,
        &["src/lib.rs::hot"],
        json!({ "mode": "enforce", "hot_path_max": "O(n)" }),
        json!([{
            "path": "src/lib.rs", "symbol": "hot", "layer": "complexity",
            "reason": "legacy complexity debt pending refactor", "owner": "dev", "expires": "2099-12-31"
        }]),
    );
    let (code, text, report) = run_gate(&live);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(
        complexity_row(&report).pointer("/judged/complexity/exempted"),
        Some(&json!(1))
    );

    let expired = stage_crate(
        "cv1-gate-exp-ex",
        lib,
        &["src/lib.rs::hot"],
        json!({ "mode": "enforce", "hot_path_max": "O(n)" }),
        json!([{
            "path": "src/lib.rs", "symbol": "hot", "layer": "complexity",
            "reason": "stale complexity exemption past expiry", "owner": "dev", "expires": "2020-01-01"
        }]),
    );
    let (code2, text2, report2) = run_gate(&expired);
    assert_eq!(code2, Some(1), "{text2}");
    assert_eq!(
        complexity_row(&report2).get("verdict"),
        Some(&json!("fail"))
    );
    assert!(text2.contains("expired"), "{text2}");
}

fn init_git(dir: &Scratch) {
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "t@example.invalid"][..],
        &["config", "user.name", "T"][..],
        &["add", "."][..],
        &["commit", "-q", "-m", "base"][..],
    ] {
        let st = Command::new("git")
            .arg("-C")
            .arg(&dir.0)
            .args(args)
            .output()
            .expect("git");
        assert!(
            st.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&st.stderr)
        );
    }
}

#[test]
fn gate_enforce_checks_diff_max_against_base_ref() {
    let dir = stage_crate(
        "cv1-gate-diff-base",
        "pub fn touched(xs: &[u8]) { for _ in xs {} }
",
        &[],
        json!({ "mode": "enforce", "diff_max": "O(n)" }),
        json!([]),
    );
    init_git(&dir);
    fs::write(
        dir.join("src/lib.rs"),
        "pub fn touched(xs: &[u8]) { for _ in xs { for _ in xs {} } }
",
    )
    .expect("edit");
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate", "--path"])
        .arg(&dir.0)
        .args(["--only", "complexity", "--base", "HEAD"])
        .current_dir(&dir.0)
        .output()
        .expect("run gate --base");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("diff bound O(n^2) exceeds diff_max O(n)"),
        "{text}"
    );
}
