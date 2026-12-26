//! `cargo tops init --skills` writes the same skill bytes under every harness
//! path, as ordinary files. Default `init` does not. The drift check fails
//! when any copy differs.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod support {
    pub(crate) mod scratch;
}

const NAMES: &[&str] = &[
    "rust-tops-adopt",
    "rust-tops-gate",
    "rust-tops-review",
    "rust-tops-style",
    "rust-tops-port",
];

/// Data files a skill's script reads beside itself.
fn data_files(name: &str) -> &'static [&'static str] {
    if name == "rust-tops-style" {
        &["rules.toml"]
    } else {
        &[]
    }
}

/// Every harness tree `init --skills` writes. Each file is a regular file.
const COPIES: &[&str] = &[
    ".agents/skills",
    ".claude/skills",
    ".cursor/skills",
    ".grok/skills",
];

const PHRASES: &[&str] = &[
    "add a test for the specified missing branch",
    "reduce real branching or cover the risky arm",
    "assert the behavior the mutant broke",
    "profile, then algorithm",
    "the recorder never ran",
    "honor CARGO_BIN_EXE_*",
    "read that law in rust-tops/report.json and fix the fact it read",
    "the law was not checked. It is not a pass.",
    "does not vendor engines",
];

const HARNESS_NAMES: &[&str] = &["Cursor", "Claude", "Codex", "omp", "Grok", "Halo"];

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn workspace() -> PathBuf {
    manifest().join("../..")
}

fn run_init(label: &str, extra: &[&str]) -> (support::scratch::Scratch, String, String, bool) {
    let dir =
        support::scratch::Scratch::temp(&format!("cargo-tops-skills-{label}")).expect("scratch");
    // A package, so `init` reads it and prints no default-value notes.
    fs::create_dir_all(dir.join("src")).expect("mkdir src");
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"golden-crate\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n\n[lints.rust]\nunsafe_code = \"forbid\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(dir.join("src/lib.rs"), "// fixture\n").expect("write lib.rs");
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([
            "init",
            "--class",
            "library-core",
            "--name",
            "golden-crate",
            "--path",
        ])
        .arg(&*dir)
        .args(extra)
        .output()
        .expect("spawn cargo-tops init");
    let stdout = String::from_utf8(output.stdout).expect("stdout utf-8");
    let stderr = String::from_utf8(output.stderr).expect("stderr utf-8");
    (dir, stdout, stderr, output.status.success())
}

#[test]
fn default_init_does_not_write_skills() {
    let (dir, stdout, stderr, ok) = run_init("default", &[]);
    assert!(ok, "{stderr}");
    assert!(stderr.is_empty());
    assert!(!stdout.contains(".agents/skills"));
    assert!(!dir.join(".agents").exists());
    assert!(!dir.join(".claude").exists());
    assert!(!dir.join(".cursor").exists());
    assert!(!dir.join(".grok").exists());
    assert!(!dir.join("CLAUDE.md").exists());
    assert!(!dir.join("docs/REVIEW.md").exists());
    drop(fs::remove_dir_all(&dir));
}

#[test]
fn init_skills_matches_the_golden_layout() {
    let (dir, stdout, stderr, ok) = run_init("golden", &["--skills"]);
    assert!(ok, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let rendered = dir.display().to_string();
    let stdout = stdout.replace(&rendered, "{path}");
    let golden = fs::read_to_string(manifest().join("tests/golden/init/skills/stdout.txt"))
        .expect("skills stdout golden");
    assert_eq!(stdout, golden);

    assert_skill_copies(&dir, &manifest().join("templates/skills"));
    assert_eq!(
        fs::read_to_string(dir.join("CLAUDE.md")).expect("fixture"),
        fs::read_to_string(manifest().join("templates/CLAUDE.md")).expect("fixture")
    );
    // The template with its one relative link pointed at the kit: no adopter
    // has `PROTOCOL.md` beside `docs/`.
    let template =
        fs::read_to_string(manifest().join("templates/docs/REVIEW.md")).expect("fixture");
    let pinned = format!(
        "](https://github.com/Hedronite/rust-tops/blob/v{}/PROTOCOL.md)",
        env!("CARGO_PKG_VERSION")
    );
    assert!(template.contains("](../PROTOCOL.md)"), "{template}");
    assert_eq!(
        fs::read_to_string(dir.join("docs/REVIEW.md")).expect("fixture"),
        template.replace("](../PROTOCOL.md)", &pinned)
    );
    drop(fs::remove_dir_all(&dir));
}

#[test]
fn init_skills_skips_existing_copies() {
    let (dir, _, stderr, ok) = run_init("skip", &["--skills"]);
    assert!(ok, "{stderr}");
    let again = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([
            "init",
            "--class",
            "library-core",
            "--name",
            "golden-crate",
            "--path",
        ])
        .arg(&*dir)
        .arg("--skills")
        .output()
        .expect("second init");
    let stdout = String::from_utf8(again.stdout).expect("fixture");
    assert!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert!(stdout.contains("skip existing"));
    assert!(!stdout.contains("linked "));
    for root in COPIES {
        assert!(
            stdout.contains(&format!(
                "skip existing {}/{root}/rust-tops-adopt/SKILL.md",
                dir.display()
            )),
            "{stdout}"
        );
    }
    drop(fs::remove_dir_all(&dir));
}

#[test]
fn repo_skill_trees_match_the_templates() {
    let root = workspace();
    assert_skill_copies(&root, &manifest().join("templates/skills"));
    assert_eq!(
        fs::read(root.join("CLAUDE.md")).expect("CLAUDE.md"),
        fs::read(manifest().join("templates/CLAUDE.md")).expect("fixture")
    );
    assert_eq!(
        fs::read(root.join("docs/REVIEW.md")).expect("docs/REVIEW.md"),
        fs::read(manifest().join("templates/docs/REVIEW.md")).expect("fixture")
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one integration test checks every shipped skill phrase and script envelope"
)]
fn skill_text_is_portable_and_the_gate_remedies_match_agents_md() {
    let templates = manifest().join("templates/skills");
    let agents = fs::read_to_string(manifest().join("templates/AGENTS.md")).expect("fixture");
    let gate =
        fs::read_to_string(templates.join("rust-tops-gate/rust-tops-gate.nu")).expect("fixture");
    for phrase in PHRASES {
        assert!(agents.contains(phrase), "AGENTS.md missing {phrase}");
        assert!(gate.contains(phrase), "gate.nu missing {phrase}");
    }
    assert!(!gate.contains("target/rust-tops"));
    assert!(!gate.contains(".passed"));
    assert!(!gate.contains("get passed"));
    assert!(gate.contains("CARGO_TARGET_DIR"));
    assert!(gate.contains("cargo metadata"));
    assert!(gate.contains("Allow"));
    assert!(gate.contains("Ack"));
    assert!(gate.contains("not-evaluated"));
    assert!(gate.contains("gate_green"));
    assert!(gate.contains("report.json"));
    assert!(
        !gate.contains("cases.json"),
        "the gate skill reads report.json only"
    );
    assert!(gate.contains("no_fact_reader"));
    assert!(
        !gate.contains("^rm"),
        "gate.nu must use Nushell's rm, not coreutils"
    );
    assert!(gate.contains("rm -f "));
    let review = fs::read_to_string(templates.join("rust-tops-review/rust-tops-review.nu"))
        .expect("fixture");
    assert!(review.contains("committed-only"));
    assert!(review.contains("includes_worktree"));
    assert!(review.contains("\"HEAD\""));
    for name in NAMES {
        let skill = fs::read_to_string(templates.join(name).join("SKILL.md")).expect("fixture");
        let script =
            fs::read_to_string(templates.join(name).join(format!("{name}.nu"))).expect("fixture");
        assert!(script.starts_with("#!/usr/bin/env nu\n"), "{name}");
        assert!(skill.contains("Run"), "{name}");
        assert!(skill.contains("nu: command not found"), "{name}");
        assert!(skill.contains("Nushell"), "{name}");
        let keys = frontmatter_keys(&skill);
        assert_eq!(keys, ["description", "name"], "{name}: {keys:?}");
        assert_eq!(frontmatter_value(&skill, "name"), *name);
        assert!(!frontmatter_value(&skill, "description").is_empty());
        for word in HARNESS_NAMES {
            assert!(!has_word(&skill, word), "{name} SKILL.md contains {word}");
            assert!(!has_word(&script, word), "{name}.nu contains {word}");
        }
    }
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| token == word)
}

/// Fail when a harness copy is a symlink or its bytes differ from the template.
fn assert_skill_copies(root: &Path, templates: &Path) {
    for name in NAMES {
        let mut files = vec!["SKILL.md".to_string(), format!("{name}.nu")];
        files.extend(data_files(name).iter().map(|f| (*f).to_string()));
        for file in &files {
            let expected = fs::read(templates.join(name).join(file)).expect("template file");
            for copy in COPIES {
                let path = root.join(copy).join(name).join(file);
                let meta = fs::symlink_metadata(&path).expect("copy metadata");
                assert!(
                    meta.file_type().is_file(),
                    "{} must be a regular file with the template bytes",
                    path.display()
                );
                let actual = fs::read(&path).expect("copy bytes");
                assert_eq!(actual, expected, "{}", path.display());
            }
        }
    }
}

fn frontmatter_keys(md: &str) -> Vec<String> {
    let value = frontmatter(md);
    let mut keys: Vec<String> = value.as_object().expect("map").keys().cloned().collect();
    keys.sort();
    keys
}

fn frontmatter_value(md: &str, key: &str) -> String {
    frontmatter(md)
        .get(key)
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string()
}

fn frontmatter(md: &str) -> serde_json::Value {
    let rest = md.strip_prefix("---\n").expect("opening ---");
    let yaml = rest.split_once("\n---").expect("closing ---").0;
    serde_saphyr::from_str(yaml).expect("frontmatter yaml")
}

fn nu_bin() -> Option<PathBuf> {
    Command::new("sh")
        .args(["-c", "command -v nu"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|text| text.trim().to_string())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// The value at a JSON pointer, or null.
fn at<'a>(doc: &'a serde_json::Value, pointer: &str) -> &'a serde_json::Value {
    doc.pointer(pointer).unwrap_or(&serde_json::Value::Null)
}

fn parse_json(stdout: &[u8]) -> serde_json::Value {
    let text = String::from_utf8_lossy(stdout);
    serde_json::from_str(text.trim()).expect("json output")
}

#[test]
fn nu_scripts_honor_the_envelope_when_nu_is_installed() {
    let Some(nu) = nu_bin() else {
        assert!(
            std::env::var_os("RUST_TOPS_REQUIRE_NU").is_none(),
            "nu is not installed; RUST_TOPS_REQUIRE_NU is set"
        );
        eprintln!("nu is not installed; skill smoke skipped");
        return;
    };
    for name in NAMES {
        let script = manifest()
            .join("templates/skills")
            .join(name)
            .join(format!("{name}.nu"));
        let check = Command::new(&nu)
            .args(["--ide-check", "20"])
            .arg(&script)
            .output()
            .expect("nu --ide-check");
        assert!(
            check.status.success(),
            "{name} parse: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    smoke_gate(&nu);
    smoke_real_report(&nu);
    smoke_adopt(&nu);
    smoke_review(&nu);
}

#[expect(
    clippy::too_many_lines,
    reason = "one Nushell smoke checks every gate envelope mode against the script stub"
)]
fn smoke_gate(nu: &Path) {
    let root = support::scratch::Scratch::temp("cargo-tops-nu-gate").expect("scratch");
    let bin = root.join("bin");
    let target = root.join("target");
    fs::create_dir_all(&bin).expect("fixture");
    fs::write(bin.join("cargo"), include_str!("skills_cargo_stub.sh")).expect("fixture");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(bin.join("cargo"), fs::Permissions::from_mode(0o755)).expect("fixture");
    }
    let script = manifest().join("templates/skills/rust-tops-gate/rust-tops-gate.nu");
    let mut path = std::ffi::OsString::from(&bin);
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let run = |mode: &str| {
        let out = Command::new(nu)
            .arg(&script)
            .args(["--path", "."])
            .current_dir(&root.0)
            .env("PATH", &path)
            .env("CARGO_TARGET_DIR", &target)
            .env("CARGO_STUB_MODE", mode)
            .output()
            .expect("nu gate");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        parse_json(&out.stdout)
    };

    let odd = run("odd-numbers");
    assert_eq!(at(&odd, "/data/layers/0/seconds"), 0, "{odd}");
    assert_eq!(at(&odd, "/data/gate_green"), true, "{odd}");

    let ran_empty = run("laws-ran-empty");
    assert_eq!(at(&ran_empty, "/ok"), false, "{ran_empty}");
    assert!(
        at(&ran_empty, "/error")
            .as_str()
            .unwrap_or_default()
            .contains("laws layer ran"),
        "{ran_empty}"
    );

    let pass = run("pass");
    assert_eq!(at(&pass, "/ok"), true, "{pass}");
    assert_eq!(at(&pass, "/data/gate_green"), true, "{pass}");
    assert!(
        at(&pass, "/command")
            .as_str()
            .expect("command")
            .contains("cargo tops gate"),
        "{pass}"
    );
    assert_eq!(
        at(&pass, "/data/fixes").as_array().expect("fixes").len(),
        0,
        "{pass}"
    );

    let missed = run("not-evaluated");
    assert_eq!(at(&missed, "/ok"), false, "{missed}");
    assert_eq!(at(&missed, "/data/gate_green"), true, "{missed}");
    assert!(
        at(&missed, "/data/fixes")
            .as_array()
            .expect("fixes")
            .is_empty(),
        "{missed}"
    );
    assert_eq!(
        at(&missed, "/data/gaps/0/law"),
        "evidence_not_self_served",
        "{missed}"
    );
    assert_eq!(
        at(&missed, "/data/gaps/0/reason_code"),
        "no_fact_reader",
        "{missed}"
    );

    let dependent = run("run-dependent");
    assert_eq!(at(&dependent, "/ok"), false, "{dependent}");
    assert_eq!(at(&dependent, "/data/gate_green"), true, "{dependent}");
    assert!(
        at(&dependent, "/data/gaps")
            .as_array()
            .expect("gaps")
            .is_empty(),
        "{dependent}"
    );
    assert_eq!(
        at(&dependent, "/data/fixes/0/reason_code"),
        "run_dependent",
        "{dependent}"
    );

    let refused = run("refuse");
    assert_eq!(at(&refused, "/ok"), false, "{refused}");
    assert!(
        at(&refused, "/data/fixes/0/remedy")
            .as_str()
            .expect("remedy")
            .contains("fix the fact it read"),
        "{refused}"
    );

    fs::create_dir_all(target.join("rust-tops")).expect("fixture");
    fs::write(
        target.join("rust-tops/report.json"),
        r#"{"exit_code":0,"ok":true,"layers":[],"laws":[{"law":"old","status":"checked","verdict":"Allow"}]}"#,
    )
    .expect("fixture");
    let stale = run("missing");
    assert_eq!(at(&stale, "/ok"), false, "{stale}");
    assert_eq!(at(&stale, "/exit"), 1, "{stale}");
    let stale_error = at(&stale, "/error").as_str().expect("error");
    assert!(stale_error.contains("exited"), "{stale}");
    assert!(
        !stale_error.contains("report.json is missing"),
        "a failed command was reported as a missing report: {stale}"
    );

    let no_tops = run("no-tops");
    assert_eq!(at(&no_tops, "/ok"), false, "{no_tops}");
    assert_eq!(at(&no_tops, "/exit"), 1, "{no_tops}");
    let no_tops_error = at(&no_tops, "/error").as_str().expect("error");
    assert!(no_tops_error.contains("no such command"), "{no_tops}");
    assert!(
        !no_tops_error.contains("report.json is missing"),
        "{no_tops}"
    );

    let bad = run("bad-json");
    assert_eq!(at(&bad, "/ok"), false, "{bad}");
    assert!(
        at(&bad, "/error")
            .as_str()
            .expect("error")
            .contains("missing or not JSON"),
        "{bad}"
    );

    let coverage = run("coverage");
    assert_eq!(at(&coverage, "/ok"), false, "{coverage}");
    let layers = at(&coverage, "/data/layers").as_array().expect("layers");
    let static_lint = layers
        .iter()
        .find(|row| row.get("id").and_then(serde_json::Value::as_str) == Some("static-lint"))
        .expect("static-lint row");
    let cov = layers
        .iter()
        .find(|row| row.get("id").and_then(serde_json::Value::as_str) == Some("coverage"))
        .expect("coverage row");
    assert_eq!(at(static_lint, "/ok"), true, "{coverage}");
    assert_eq!(at(cov, "/ok"), false, "{coverage}");
    assert!(
        at(cov, "/remedy")
            .as_str()
            .expect("remedy")
            .contains("specified missing branch"),
        "{coverage}"
    );
    assert_eq!(at(cov, "/seconds"), 2.25, "{coverage}");
    assert_eq!(at(cov, "/tier"), 1, "{coverage}");

    let config = run("config-invalid");
    assert_eq!(at(&config, "/ok"), false, "{config}");
    assert_eq!(at(&config, "/exit"), 2, "{config}");
    assert!(
        at(&config, "/error")
            .as_str()
            .expect("fixture")
            .contains("the config is invalid"),
        "{config}"
    );
    let env = run("tool-missing");
    assert_eq!(at(&env, "/ok"), false, "{env}");
    assert_eq!(at(&env, "/exit"), 3, "{env}");
    assert!(
        at(&env, "/error")
            .as_str()
            .expect("fixture")
            .contains("environment lacks a required tool"),
        "{env}"
    );
    assert_eq!(at(&env, "/data/layers/0/verdict"), "tool-missing", "{env}");
    assert!(
        at(&env, "/data/layers/0/remedy")
            .as_str()
            .expect("remedy")
            .contains("install it"),
        "{env}"
    );

    let empty = root.join("no-bins");
    fs::create_dir_all(&empty).expect("fixture");
    let mut bare_path = std::ffi::OsString::from(&empty);
    bare_path.push(":");
    bare_path.push(nu.parent().expect("nu lives in a directory"));
    let bare = Command::new(nu)
        .arg(&script)
        .args(["--path", "."])
        .current_dir(&root)
        .env("PATH", bare_path)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("nu gate without cargo");
    assert!(
        bare.status.success(),
        "{}",
        String::from_utf8_lossy(&bare.stderr)
    );
    let missing_cargo = parse_json(&bare.stdout);
    assert_eq!(at(&missing_cargo, "/ok"), false, "{missing_cargo}");
    assert_ne!(
        at(&missing_cargo, "/exit").as_i64().unwrap_or(0),
        0,
        "{missing_cargo}"
    );
    let missing_error = at(&missing_cargo, "/error").as_str().unwrap_or("");
    assert!(
        missing_error.contains("command not found"),
        "expected the missing-command kind, got {missing_cargo}"
    );

    // PATH has the stub cargo and nu, and no coreutils. Built-in `rm`
    // must still delete the previous report and print JSON.
    fs::create_dir_all(target.join("rust-tops")).expect("fixture");
    fs::write(
        target.join("rust-tops/report.json"),
        r#"{"exit_code":0,"layers":[],"laws":[{"law":"stale-sentinel"}]}"#,
    )
    .expect("fixture");
    let mut narrow = std::ffi::OsString::from(&bin);
    narrow.push(":");
    narrow.push(nu.parent().expect("nu lives in a directory"));
    let no_rm = Command::new(nu)
        .arg(&script)
        .args(["--path", "."])
        .current_dir(&root)
        .env("PATH", &narrow)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_STUB_MODE", "pass")
        .output()
        .expect("nu gate without coreutils");
    assert!(
        no_rm.status.success(),
        "stderr: {}\nstdout: {}",
        String::from_utf8_lossy(&no_rm.stderr),
        String::from_utf8_lossy(&no_rm.stdout)
    );
    let no_rm_json = parse_json(&no_rm.stdout);
    assert_eq!(at(&no_rm_json, "/ok"), true, "{no_rm_json}");
    let leftover = fs::read_to_string(target.join("rust-tops/report.json")).unwrap_or_default();
    assert!(
        !leftover.contains("stale-sentinel"),
        "previous report.json survived: {leftover}"
    );

    drop(fs::remove_dir_all(&root));
}

/// The gate script against the real `cargo-tops`, not the test double: a broken
/// config makes the real binary write a real `report.json` (exit 2), and the
/// script must read that file and name the code's meaning.
fn smoke_real_report(nu: &Path) {
    let (dir, _out, _err, ok) = run_init("real-report", &[]);
    assert!(ok, "init for the real-report smoke");
    fs::write(dir.join("rust-tops.yaml"), "crate: [broken\n").expect("break the config");
    let mut path = std::ffi::OsString::from(
        Path::new(env!("CARGO_BIN_EXE_cargo-tops"))
            .parent()
            .expect("binary dir"),
    );
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let out = Command::new(nu)
        .arg(manifest().join("templates/skills/rust-tops-gate/rust-tops-gate.nu"))
        .args(["--path", ".", "--max-tier", "0"])
        .current_dir(&dir)
        .env("PATH", &path)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("nu gate against the real binary");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let body = parse_json(&out.stdout);
    let report: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("target/rust-tops/report.json")).expect("real report.json"),
    )
    .expect("report.json is JSON");
    assert_eq!(at(&report, "/kind"), "config-invalid", "{report}");
    assert_eq!(at(&report, "/exit_code"), 2, "{report}");
    assert_eq!(at(&body, "/ok"), false, "{body}");
    assert_eq!(at(&body, "/exit"), 2, "{body}");
    assert_eq!(at(&body, "/data/gate_green"), false, "{body}");
    let error = at(&body, "/error").as_str().unwrap_or_default();
    assert!(error.contains("the config is invalid"), "{body}");
    fs::remove_dir_all(&dir).expect("remove the real-report fixture");
}

fn smoke_adopt(nu: &Path) {
    let root = support::scratch::Scratch::temp("cargo-tops-nu-adopt").expect("scratch");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).expect("fixture");
    fs::write(
        bin.join("cargo"),
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$CARGO_LOG\"\nexit 0\n",
    )
    .expect("fixture");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(bin.join("cargo"), fs::Permissions::from_mode(0o755)).expect("fixture");
    }
    let log = root.join("cargo.log");
    let script = manifest().join("templates/skills/rust-tops-adopt/rust-tops-adopt.nu");
    let out = Command::new(nu)
        .arg(&script)
        .args(["adopt", "--class", "library-core", "--path", "."])
        .current_dir(&root)
        .env("PATH", {
            let mut path = std::ffi::OsString::from(&bin);
            path.push(":");
            path.push(std::env::var_os("PATH").unwrap_or_default());
            path
        })
        .env("CARGO_LOG", &log)
        .output()
        .expect("nu adopt");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let body = parse_json(&out.stdout);
    assert_eq!(at(&body, "/ok"), true, "{body}");
    let command = at(&body, "/command").as_str().expect("command");
    assert!(command.contains("cargo tops init"), "{command}");
    assert!(command.contains("--skills"), "{command}");
    assert!(command.contains("cargo tops check"), "{command}");

    drop(fs::remove_dir_all(&root));
}

#[expect(
    clippy::too_many_lines,
    reason = "one Nushell smoke checks review files, diff, worktree and committed modes"
)]
fn smoke_review(nu: &Path) {
    let root = support::scratch::Scratch::temp("cargo-tops-nu-review").expect("scratch");
    fs::create_dir_all(&root).expect("fixture");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&root)
            .env("GIT_AUTHOR_NAME", "Review Fixture")
            .env("GIT_AUTHOR_EMAIL", "review@example.com")
            .env("GIT_COMMITTER_NAME", "Review Fixture")
            .env("GIT_COMMITTER_EMAIL", "review@example.com")
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-b", "main"]);
    git(&["commit", "--allow-empty", "-m", "base"]);
    fs::write(root.join("note.txt"), "hello from the diff\n").expect("fixture");
    git(&["add", "note.txt"]);
    git(&["commit", "-m", "add note"]);
    let script = manifest().join("templates/skills/rust-tops-review/rust-tops-review.nu");
    let files = Command::new(nu)
        .arg(&script)
        .args(["files", "--base", "HEAD~1", "--path", "."])
        .current_dir(&root)
        .output()
        .expect("nu files");
    assert!(
        files.status.success(),
        "{}",
        String::from_utf8_lossy(&files.stderr)
    );
    let files_json = parse_json(&files.stdout);
    assert_eq!(at(&files_json, "/ok"), true, "{files_json}");
    assert_eq!(at(&files_json, "/data/read_diff"), false, "{files_json}");
    assert_eq!(at(&files_json, "/data/files/0"), "note.txt", "{files_json}");
    assert!(
        !files
            .stdout
            .windows(b"hello from the diff".len())
            .any(|w| w == b"hello from the diff"),
        "files command leaked diff text"
    );
    let diff = Command::new(nu)
        .arg(&script)
        .args(["diff", "--base", "HEAD~1", "--path", "."])
        .current_dir(&root)
        .output()
        .expect("nu diff");
    let diff_json = parse_json(&diff.stdout);
    assert_eq!(at(&diff_json, "/ok"), true, "{diff_json}");
    assert_eq!(at(&diff_json, "/data/read_diff"), true, "{diff_json}");
    assert!(
        at(&diff_json, "/data/diff")
            .as_str()
            .expect("diff")
            .contains("hello from the diff"),
        "{diff_json}"
    );
    assert_eq!(
        at(&diff_json, "/data/includes_worktree"),
        true,
        "{diff_json}"
    );
    fs::write(
        root.join("note.txt"),
        "hello from the diff\nuncommitted line\n",
    )
    .expect("fixture");
    fs::write(root.join("brand-new.txt"), "untracked body\n").expect("fixture");
    let dirty = Command::new(nu)
        .arg(&script)
        .args(["files", "--base", "HEAD~1", "--path", "."])
        .current_dir(&root)
        .output()
        .expect("nu files with worktree");
    let dirty_json = parse_json(&dirty.stdout);
    assert_eq!(at(&dirty_json, "/ok"), true, "{dirty_json}");
    let names: Vec<&str> = at(&dirty_json, "/data/files")
        .as_array()
        .expect("files")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(names.contains(&"note.txt"), "{dirty_json}");
    assert!(names.contains(&"brand-new.txt"), "{dirty_json}");
    let dirty_diff = Command::new(nu)
        .arg(&script)
        .args(["diff", "--base", "HEAD~1", "--path", "."])
        .current_dir(&root)
        .output()
        .expect("nu diff with worktree");
    let dirty_diff_json = parse_json(&dirty_diff.stdout);
    let patch = at(&dirty_diff_json, "/data/diff").as_str().expect("diff");
    assert!(patch.contains("uncommitted line"), "{dirty_diff_json}");
    assert!(!patch.contains("untracked body"), "{dirty_diff_json}");
    let diff_untracked = at(&dirty_diff_json, "/data/untracked")
        .as_array()
        .expect("untracked");
    assert!(
        diff_untracked
            .iter()
            .any(|v| v.as_str() == Some("brand-new.txt")),
        "{dirty_diff_json}"
    );
    let committed = Command::new(nu)
        .arg(&script)
        .args([
            "files",
            "--base",
            "HEAD~1",
            "--path",
            ".",
            "--committed-only",
        ])
        .current_dir(&root)
        .output()
        .expect("nu files committed only");
    let committed_json = parse_json(&committed.stdout);
    assert_eq!(
        at(&committed_json, "/data/includes_worktree"),
        false,
        "{committed_json}"
    );
    let committed_names = at(&committed_json, "/data/files")
        .as_array()
        .expect("files");
    assert!(
        committed_names
            .iter()
            .any(|v| v.as_str() == Some("note.txt")),
        "{committed_json}"
    );
    assert!(
        !committed_names
            .iter()
            .any(|v| v.as_str() == Some("brand-new.txt")),
        "{committed_json}"
    );
    let committed_diff = Command::new(nu)
        .arg(&script)
        .args([
            "diff",
            "--base",
            "HEAD~1",
            "--path",
            ".",
            "--committed-only",
        ])
        .current_dir(&root)
        .output()
        .expect("nu diff committed only");
    let committed_diff_json = parse_json(&committed_diff.stdout);
    assert_eq!(
        at(&committed_diff_json, "/data/includes_worktree"),
        false,
        "{committed_diff_json}"
    );
    assert!(
        at(&committed_diff_json, "/data/untracked")
            .as_array()
            .expect("untracked")
            .is_empty(),
        "{committed_diff_json}"
    );

    drop(fs::remove_dir_all(&root));
}

const COMPLEXITY_GATE_STUB: &str = r#"#!/bin/sh
if [ "$1" = "metadata" ]; then
  printf '{"target_directory":"%s/target"}\n' "$PWD"
  exit 0
fi
/bin/mkdir -p "$PWD/target/rust-tops"
/bin/cat <<'JSON' > "$PWD/target/rust-tops/report.json"
{"exit_code":1,"problems":["complexity: src/lib.rs:2 f hot_path bound O(n^2) exceeds hot_path_max O(n)"],"laws":[],"layers":[{"id":"complexity","tier":0,"verdict":"fail","seconds":0.01,"argv":[],"judged":{"complexity":{"findings":[{"file":"src/lib.rs","line":2,"kind":"nested-loop","hint":"index into a HashMap/HashSet"}]}}}]}
JSON
exit 1
"#;

#[test]
fn gate_skill_surfaces_complexity_remedy_and_finding_hints() {
    let Some(nu) = nu_bin() else { return };
    let root = support::scratch::Scratch::temp("cargo-tops-gate-cx-remedy").expect("scratch");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let cargo = bin.join("cargo");
    fs::write(&cargo, COMPLEXITY_GATE_STUB).expect("cargo stub");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let script = manifest().join("templates/skills/rust-tops-gate/rust-tops-gate.nu");
    let mut path_env = std::ffi::OsString::from(&bin);
    path_env.push(":");
    path_env.push(nu.parent().expect("nu dir"));
    let out = Command::new(&nu)
        .arg(&script)
        .args(["--path", "."])
        .current_dir(&root.0)
        .env("PATH", path_env)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("run gate skill");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    let remedy = doc
        .pointer("/data/layers/0/remedy")
        .and_then(serde_json::Value::as_str)
        .expect("remedy");
    assert!(remedy.contains("cargo tops complexity"), "{remedy}");
    assert!(remedy.contains("nested-loop"), "{remedy}");
    assert!(remedy.contains("HashMap/HashSet"), "{remedy}");
}
