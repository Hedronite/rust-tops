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

fn init_git(dir: &Scratch) {
    for args in [
        &["init"][..],
        &["config", "user.email", "test@example.invalid"][..],
        &["config", "user.name", "Test"][..],
        &["add", "."][..],
        &["commit", "-m", "init"][..],
    ] {
        let out = Command::new("git")
            .arg("-C")
            .arg(&dir.0)
            .args(args)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {args:?} failed");
    }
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
        "{}",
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

#[test]
fn complexity_cli_filters_by_base_diff() {
    let base_src = "pub fn untouched() {\n    let _ = 1;\n}\n\n\
        pub fn even(n: usize) -> bool {\n    if n == 0 { true } else { odd(n - 1) }\n}\n\n\
        pub fn odd(n: usize) -> bool {\n    if n == 0 { false } else { even(n - 1) }\n}\n";
    let repo = demo_crate("complexity-cli-base", base_src);
    init_git(&repo);
    let edited = base_src.replace("pub fn even", "// tops:complexity time=O(1)\npub fn even");
    fs::write(repo.join("src/lib.rs"), edited).expect("edit lib");

    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["complexity", "--path"])
        .arg(&repo.0)
        .args(["--base", "HEAD", "--json"])
        .output()
        .expect("run complexity --base");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    let fns = parsed
        .get("functions")
        .and_then(serde_json::Value::as_array)
        .expect("functions");
    assert_eq!(fns.len(), 1);
    let first = fns.first().expect("even");
    assert_eq!(first.get("name"), Some(&serde_json::json!("even")));
    let kinds: Vec<&str> = first
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .expect("findings")
        .iter()
        .filter_map(|f| f.get("kind").and_then(serde_json::Value::as_str))
        .collect();
    assert!(kinds.contains(&"mutual-recursion"), "{kinds:?}");
    assert!(kinds.contains(&"complexity-underclaim"), "{kinds:?}");
}

#[test]
fn complexity_cli_rejects_unknown_base_ref() {
    let repo = demo_crate("complexity-cli-bad-base", "pub fn a() {}\n");
    init_git(&repo);
    let bad_ref = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["complexity", "--path"])
        .arg(&repo.0)
        .args(["--base", "no-such-ref-xyz"])
        .output()
        .expect("bad base ref");
    assert!(!bad_ref.status.success());
    assert!(String::from_utf8_lossy(&bad_ref.stderr).contains("git diff"));
}
