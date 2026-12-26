//! Integration tests for opt-in `--core-exit-codes` and baseline exit-4 refusal.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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
        "[package]\nname = \"tc-demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("Cargo.toml");
    fs::write(dir.join("src/lib.rs"), "pub fn one() -> u32 { 1 }\n").expect("lib.rs");
    let status = Command::new(BIN)
        .args(["init", "--class", "library-core", "--path"])
        .arg(dir)
        .status()
        .expect("init");
    assert!(status.success(), "init failed");
}

#[test]
fn core_exit_codes_ci_dry_run_and_baseline_guard() {
    let dir = scratch("ci");
    init_crate(&dir);
    let legacy = Command::new(BIN)
        .env("CI", "true")
        .args(["gate", "--dry-run", "--path"])
        .arg(&dir)
        .output()
        .expect("legacy dry-run");
    assert_ne!(legacy.status.code(), Some(4));

    let dry = Command::new(BIN)
        .env("CI", "true")
        .args(["gate", "--core-exit-codes", "--dry-run", "--path"])
        .arg(&dir)
        .output()
        .expect("core dry-run");
    assert_eq!(dry.status.code(), Some(4));
    let report: Value =
        serde_json::from_slice(&fs::read(dir.join("target/rust-tops/report.json")).expect("read"))
            .expect("json");
    assert_eq!(
        report.get("kind").and_then(Value::as_str),
        Some("ci-policy-refusal")
    );
    assert_eq!(report.get("exit_code").and_then(Value::as_i64), Some(4));

    // Overwrite with non-dry-run exit-4 report so baseline.rs:720 itself refuses it.
    let mut non_dry = report.clone();
    non_dry["dry_run"] = serde_json::json!(false);
    fs::write(
        dir.join("target/rust-tops/report.json"),
        serde_json::to_string(&non_dry).expect("ser"),
    )
    .expect("write");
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
    let partial = Command::new(BIN)
        .env("CI", "true")
        .args([
            "gate",
            "--core-exit-codes",
            "--only",
            "static-lint",
            "--path",
        ])
        .arg(&dir)
        .output()
        .expect("core partial");
    assert_eq!(partial.status.code(), Some(4));

    fs::write(dir.join("rust-tops.yaml"), "not: [valid\n").expect("corrupt yaml");
    let cfg_err = Command::new(BIN)
        .env("CI", "true")
        .args(["gate", "--core-exit-codes", "--dry-run", "--path"])
        .arg(&dir)
        .output()
        .expect("core cfg err");
    assert_eq!(cfg_err.status.code(), Some(2));
    fs::remove_dir_all(&dir).ok();
}
