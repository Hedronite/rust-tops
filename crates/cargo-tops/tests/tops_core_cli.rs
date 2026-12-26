//! Integration tests for opt-in `--core-exit-codes` and baseline exit-4 refusal.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_cargo-tops");

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rt-tc-cli-{name}-{}", std::process::id()));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(dir.join("src")).expect("mkdir src");
    dir
}

fn init_crate(dir: &Path) {
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"tc-demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .expect("Cargo.toml");
    fs::write(dir.join("src/lib.rs"), "pub fn one() -> u32 { 1 }\n").expect("lib.rs");
    let out = Command::new(BIN)
        .env_remove("CARGO_TARGET_DIR")
        .args(["init", "--class", "library-core", "--path"])
        .arg(dir)
        .output()
        .expect("init");
    assert!(
        out.status.success(),
        "init failed ({}): {}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn run_gate(dir: &Path, ci: &str, args: &[&str]) -> Output {
    Command::new(BIN)
        .env_remove("CARGO_TARGET_DIR")
        .env("CI", ci)
        .arg("gate")
        .args(args)
        .arg("--path")
        .arg(dir)
        .output()
        .expect("gate")
}

#[test]
fn core_exit_codes_ci_dry_run_and_baseline_guard() {
    let dir = scratch("ci");
    init_crate(&dir);
    assert_ne!(
        run_gate(&dir, "true", &["--dry-run"]).status.code(),
        Some(4)
    );
    assert_eq!(
        run_gate(&dir, "true", &["--core-exit-codes", "--dry-run"])
            .status
            .code(),
        Some(4)
    );
    let report_path = dir.join("target/rust-tops/report.json");
    let mut report: Value =
        serde_json::from_slice(&fs::read(&report_path).expect("read")).expect("json");
    assert_eq!(
        report.get("kind").and_then(Value::as_str),
        Some("ci-policy-refusal")
    );
    assert_eq!(report.get("exit_code").and_then(Value::as_i64), Some(4));
    if let Some(m) = report.as_object_mut() {
        m.insert("dry_run".into(), serde_json::json!(false));
    }
    fs::write(&report_path, serde_json::to_string(&report).expect("ser")).expect("write");
    let base = Command::new(BIN)
        .args(["baseline", "--init", "--path"])
        .arg(&dir)
        .output()
        .expect("baseline init");
    assert_eq!(base.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&base.stderr).contains("did not complete execution"));
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn core_exit_codes_partial_scope_and_config_precedence() {
    let dir = scratch("prec");
    init_crate(&dir);
    assert_eq!(
        run_gate(
            &dir,
            "true",
            &["--core-exit-codes", "--only", "static-lint"]
        )
        .status
        .code(),
        Some(4)
    );
    assert_eq!(
        run_gate(&dir, "false", &["--core-exit-codes", "--dry-run"])
            .status
            .code(),
        Some(1)
    );
    fs::write(dir.join("rust-tops.yaml"), "not: [valid\n").expect("corrupt yaml");
    assert_eq!(
        run_gate(&dir, "true", &["--core-exit-codes", "--dry-run"])
            .status
            .code(),
        Some(2)
    );
    fs::remove_dir_all(&dir).ok();
}
