//! Lint floor (L3) spellings via `cargo tops check` and `gate-artifacts`.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn scratch(name: &str) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tops-lint-floor-{name}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn write_min_repo_with_yaml(dir: &Path, yaml: &str, manifest_extra: &str) {
    fs::create_dir_all(dir.join("src")).expect("src");
    fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
    fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2021\"\n{manifest_extra}"
        ),
    )
    .expect("manifest");
    fs::write(dir.join("rust-tops.yaml"), yaml).expect("yaml");
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .status()
        .expect("git init");
    Command::new("git")
        .args(["add", "."])
        .current_dir(dir)
        .status()
        .expect("git add");
}

fn write_min_repo(dir: &Path, enforce: &str, manifest_extra: &str) {
    let yaml =
        include_str!("golden/init/library-core/rust-tops.yaml").replace("golden-crate", "demo");
    let yaml = if enforce.is_empty() {
        yaml.replace("enforce: \"ratchet\"", "# enforce omitted")
    } else {
        yaml.replace("enforce: \"ratchet\"", &format!("enforce: \"{enforce}\""))
    };
    write_min_repo_with_yaml(dir, &yaml, manifest_extra);
}

fn tops_with_env(args: &[&str], dir: &Path, env: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.args(args).arg("--path").arg(dir);
    for (name, value) in env {
        cmd.env(name, value);
    }
    cmd.output().expect("cargo-tops")
}

fn tops(args: &[&str], dir: &Path) -> std::process::Output {
    tops_with_env(args, dir, &[])
}

#[test]
fn omitted_enforce_skips_the_lint_floor() {
    let dir = scratch("omitted");
    write_min_repo(&dir, "", "");
    let out = tops(&["check"], &dir);
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn manifest_allow_trips_check_exit_2() {
    let dir = scratch("allow-manifest");
    write_min_repo(&dir, "ratchet", "[lints.clippy]\nunwrap_used = \"allow\"\n");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2));
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(text.contains("unwrap_used"), "{text}");
}

#[test]
fn missing_strict_lint_does_not_trip_check_in_g1() {
    let dir = scratch("missing");
    write_min_repo(&dir, "ratchet", "");
    let out = tops(&["check"], &dir);
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn manifest_warn_satisfies_the_floor_for_that_lint_only() {
    let dir = scratch("warn");
    write_min_repo(&dir, "ratchet", "[lints.clippy]\nunwrap_used = \"warn\"\n");
    let out = tops(&["check"], &dir);
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn cargo_config_rustflags_allow_trips_check() {
    let dir = scratch("cfg-allow");
    write_min_repo(&dir, "ratchet", "");
    fs::create_dir_all(dir.join(".cargo")).expect(".cargo");
    fs::write(
        dir.join(".cargo/config.toml"),
        "[build]\nrustflags = [\"-A\", \"clippy::unwrap_used\"]\n",
    )
    .expect("config");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2));
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(text.contains("unwrap_used"), "{text}");
}

#[test]
fn cargo_encoded_rustflags_allow_trips_check() {
    let dir = scratch("encoded");
    write_min_repo(&dir, "ratchet", "");
    let out = tops_with_env(
        &["check"],
        &dir,
        &[("CARGO_ENCODED_RUSTFLAGS", "-A\x1fclippy::unwrap_used")],
    );
    assert_eq!(out.status.code(), Some(2));
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(text.contains("unwrap_used"), "{text}");
}

#[test]
fn narrow_static_lint_exemption_does_not_excuse_allow() {
    let dir = scratch("exempt-path");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml")
        .replace("golden-crate", "demo")
        .replace(
            "exemptions: []",
            "exemptions:\n  - layer: static-lint\n    path: src/only-other.rs\n    symbol: unwrap_used\n    expires: \"2099-06-01\"",
        );
    write_min_repo_with_yaml(&dir, &yaml, "[lints.clippy]\nunwrap_used = \"allow\"\n");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn static_lint_exemption_needs_matching_symbol() {
    let dir = scratch("exempt-symbol");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml")
        .replace("golden-crate", "demo")
        .replace(
            "exemptions: []",
            "exemptions:\n  - layer: static-lint\n    path: \"**\"\n    symbol: expect_used\n    expires: \"2099-06-01\"",
        );
    write_min_repo_with_yaml(&dir, &yaml, "[lints.clippy]\nunwrap_used = \"allow\"\n");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn rustflags_env_allow_trips_check() {
    let dir = scratch("env-allow");
    write_min_repo(&dir, "ratchet", "");
    let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", "-A clippy::unwrap_used")]);
    assert_eq!(out.status.code(), Some(2));
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(text.contains("unwrap_used"), "{text}");
}

#[test]
fn cap_lints_allow_in_rustflags_trips_check() {
    let dir = scratch("cap");
    write_min_repo(&dir, "ratchet", "");
    let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", "--cap-lints allow")]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn bare_allow_in_rustflags_does_not_trip_check() {
    let dir = scratch("allow-alone");
    write_min_repo(&dir, "ratchet", "");
    let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", "allow")]);
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn cap_lints_allow_as_separate_rustflags_trips_check() {
    let dir = scratch("cap-split");
    write_min_repo(&dir, "ratchet", "");
    fs::create_dir_all(dir.join(".cargo")).expect(".cargo");
    fs::write(
        dir.join(".cargo/config.toml"),
        "[build]\nrustflags = [\"--cap-lints\", \"allow\"]\n",
    )
    .expect("config");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn gate_artifacts_writes_lint_and_suppression_ledgers() {
    let dir = scratch("artifacts");
    write_min_repo(&dir, "ratchet", "");
    let report = dir.join("target/rust-tops");
    fs::create_dir_all(&report).expect("report");
    fs::write(
        report.join("clippy.jsonl"),
        format!(
            r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::unwrap_used"}},"message":"x","spans":[{{"file_name":"{}/src/lib.rs","byte_start":0}}]}}}}
"#,
            dir.display()
        ),
    )
    .expect("stream");
    let out = tops(&["gate-artifacts"], &dir);
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lints = fs::read_to_string(report.join("lints.json")).expect("lints");
    assert!(lints.contains("unwrap_used"), "{lints}");
    assert!(report.join("suppressions.json").is_file());
}
