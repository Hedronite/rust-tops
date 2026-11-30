//! Suppression census integration (gate-artifacts end-to-end).
use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
#[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
fn cfg_attr_and_raw_strings_are_counted_once() {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tops-supp-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(dir.join("src")).expect("src");
    fs::write(
        dir.join("src/lib.rs"),
        r##"
#[cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
pub fn in_comment() {
    let _ = r#"#[allow(clippy::todo)]"#;
}
#[expect(clippy::panic)]
pub fn real() {}
"##,
    )
    .expect("lib");
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname=\"d\"\nversion=\"0.0.0\"\n",
    )
    .expect("toml");
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .expect("git init");
    Command::new("git")
        .args(["add", "."])
        .current_dir(&dir)
        .status()
        .expect("git add");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml").replace("golden-crate", "d");
    fs::write(dir.join("rust-tops.yaml"), yaml).expect("yaml");
    let report = dir.join("target/rust-tops");
    fs::create_dir_all(&report).expect("report");
    let line = format!(
        r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::panic"}},"spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}"#,
        dir.display()
    );
    fs::write(report.join("clippy.jsonl"), format!("{line}\n")).expect("stream");
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate-artifacts", "--path"])
        .arg(&dir)
        .output()
        .expect("gate-artifacts");
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = fs::read_to_string(report.join("suppressions.json")).expect("suppressions");
    assert!(
        text.contains("allow(clippy::unwrap_used)") && text.contains("expect(clippy::panic)"),
        "{text}"
    );
    assert!(!text.contains("clippy::todo"));
    fs::remove_dir_all(&dir).ok();
}

#[test]
#[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
fn inner_allow_and_crap_exclude_are_counted() {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tops-supp-inner-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(dir.join("src")).expect("src");
    fs::write(
        dir.join("src/lib.rs"),
        "#![allow(clippy::unwrap_used)]\npub fn ok() {}\n",
    )
    .expect("lib");
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname=\"d\"\nversion=\"0.0.0\"\n",
    )
    .expect("toml");
    fs::write(dir.join(".cargo-crap.toml"), "exclude = [\"x\"]\n").expect("crap");
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .expect("git init");
    Command::new("git")
        .args(["add", "."])
        .current_dir(&dir)
        .status()
        .expect("git add");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml").replace("golden-crate", "d");
    fs::write(dir.join("rust-tops.yaml"), yaml).expect("yaml");
    let report = dir.join("target/rust-tops");
    fs::create_dir_all(&report).expect("report");
    fs::write(report.join("clippy.jsonl"), "").expect("stream");
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate-artifacts", "--path"])
        .arg(&dir)
        .output()
        .expect("gate-artifacts");
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = fs::read_to_string(report.join("suppressions.json")).expect("suppressions");
    assert!(text.contains("allow(clippy::unwrap_used)"), "{text}");
    assert!(text.contains(".cargo-crap.toml::exclude"), "{text}");
    fs::remove_dir_all(&dir).ok();
}

#[test]
#[expect(clippy::too_many_lines, reason = "over the kit line threshold")]
fn a_short_block_comment_keeps_the_attribute_that_follows_it() {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tops-supp-short-comment-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(dir.join("src")).expect("src");
    fs::write(
        dir.join("src/lib.rs"),
        "ab();/*!*/ #[allow(unwrap_used)] fn f() {}\n",
    )
    .expect("lib");
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname=\"d\"\nversion=\"0.0.0\"\n",
    )
    .expect("toml");
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .expect("git init");
    Command::new("git")
        .args(["add", "."])
        .current_dir(&dir)
        .status()
        .expect("git add");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml").replace("golden-crate", "d");
    fs::write(dir.join("rust-tops.yaml"), yaml).expect("yaml");
    let report = dir.join("target/rust-tops");
    fs::create_dir_all(&report).expect("report");
    fs::write(report.join("clippy.jsonl"), "").expect("stream");
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate-artifacts", "--path"])
        .arg(&dir)
        .output()
        .expect("gate-artifacts");
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = fs::read_to_string(report.join("suppressions.json")).expect("suppressions");
    fs::remove_dir_all(&dir).ok();
    assert!(text.contains("allow(unwrap_used)"), "{text}");
}
