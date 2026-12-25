//! End-to-end CLI tests for `cargo tops complexity`.

use std::fs;
use std::process::Command;

mod support {
    pub(crate) mod scratch;
}

use support::scratch::Scratch;

fn demo_crate(label: &str, lib_rs: &str) -> Scratch {
    let tmp = Scratch::temp(label).expect("scratch");
    fs::create_dir_all(tmp.join("src")).expect("src");
    fs::write(
        tmp.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("toml");
    fs::write(
        tmp.join("rust-tops.yaml"),
        include_str!("../templates/rust-tops.example.yaml"),
    )
    .expect("yaml");
    fs::write(tmp.join("src/lib.rs"), lib_rs).expect("lib");
    tmp
}

#[test]
fn complexity_cli_reports_annotations_and_refuses_malformed() {
    let bin = env!("CARGO_BIN_EXE_cargo-tops");
    let ok = demo_crate(
        "complexity-cli-ok",
        "// tops:complexity time=O(n) space=O(1)\npub fn scan() {}\n",
    );
    let out = Command::new(bin)
        .args(["complexity", "--path"])
        .arg(&ok.0)
        .arg("--json")
        .output()
        .expect("run cargo-tops complexity");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json stdout");
    assert_eq!(parsed.get("annotations"), Some(&serde_json::json!(1)));

    let bad = demo_crate(
        "complexity-cli-bad",
        "// tops:complexity bogus=O(1)\npub fn bad() {}\n",
    );
    let fail = Command::new(bin)
        .args(["complexity", "--path"])
        .arg(&bad.0)
        .output()
        .expect("run malformed complexity");
    assert_eq!(fail.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&fail.stderr).contains("unknown key"));
}
