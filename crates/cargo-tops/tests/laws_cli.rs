//! `cargo tops laws list` / `explain` and the 53 embedded law metadata files.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod support {
    pub(crate) mod scratch;
}

use support::scratch::Scratch;

const CLASSES: [&str; 8] = [
    "binary-cli",
    "ffi-bridge",
    "library-core",
    "library-util",
    "no-std-embedded",
    "parser-codec",
    "unsafe-kernel",
    "workspace-root",
];

const REQUIRED: [&str; 10] = [
    "ci_matrix_matches_class",
    "fmt_is_tier0",
    "lock_honesty",
    "msrv_enforced",
    "clippy_toolchain_pinned",
    "no_pedantic_group",
    "coverage_features_match_workspace",
    "artifact_check_is_its_own_step",
    "drop_in_is_a_floor_not_a_ceiling",
    "single_deny_site",
];

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn offline_dir() -> Scratch {
    let scratch = Scratch::temp("laws-cli").expect("scratch");
    fs::create_dir_all(scratch.join("bin")).expect("bin");
    scratch
}

fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["tops", "laws"])
        .args(args)
        .current_dir(dir)
        .env("HOME", dir)
        .env("PATH", dir.join("bin"))
        .output()
        .expect("spawn cargo-tops laws");
    (
        out.status.code().expect("exit code"),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn meta_table(index: usize) -> toml::Table {
    let path = workspace().join(format!("laws/H-{index:02}.toml"));
    fs::read_to_string(&path)
        .expect("read law metadata")
        .parse()
        .expect("parse law metadata")
}

fn field<'a>(table: &'a toml::Table, key: &str) -> &'a str {
    table.get(key).and_then(toml::Value::as_str).unwrap_or("")
}

fn check_law_file(index: usize, name: &str, severity: &str) -> String {
    let table = meta_table(index);
    let mut keys: Vec<&str> = table.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["fix", "id", "name", "rationale", "reader", "severity"],
        "H-{index:02}"
    );
    assert_eq!(field(&table, "id"), format!("H-{index:02}"), "H-{index:02}");
    assert_eq!(field(&table, "name"), name, "H-{index:02}");
    assert_eq!(field(&table, "severity"), severity, "H-{index:02}");
    let reader = field(&table, "reader");
    assert!(
        ["none", "file", "git", "workflow", "run", "source"].contains(&reader),
        "{name}: {reader}"
    );
    assert!(!field(&table, "rationale").trim().is_empty(), "{name}");
    assert!(!field(&table, "fix").trim().is_empty(), "{name}");
    reader.to_string()
}

#[test]
fn the_53_law_files_match_names_severity_and_reader_presence() {
    let root = workspace();
    let names = fs::read_to_string(root.join("laws/NAMES")).expect("NAMES");
    let names: Vec<&str> = names.lines().filter(|line| !line.is_empty()).collect();
    let table: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root.join("conformance/laws.json")).expect("laws.json"),
    )
    .expect("json");
    let rows = table
        .get("laws")
        .and_then(serde_json::Value::as_array)
        .expect("laws");
    assert_eq!(names.len(), 53);
    assert_eq!(rows.len(), 53);
    let mut with_reader = 0;
    for (position, (name, row)) in names.iter().zip(rows).enumerate() {
        let index = position + 1;
        let severity = row
            .get("severity")
            .and_then(serde_json::Value::as_str)
            .expect("severity");
        assert_eq!(
            row.get("law").and_then(serde_json::Value::as_str),
            Some(*name)
        );
        let reader = check_law_file(index, name, severity);
        with_reader += usize::from(reader != "none");
        let copy = root.join(format!(
            "crates/cargo-tops/templates/laws/H-{index:02}.toml"
        ));
        assert_eq!(
            fs::read(&copy).expect("template law metadata"),
            fs::read(root.join(format!("laws/H-{index:02}.toml"))).expect("law metadata"),
            "template copy H-{index:02}"
        );
    }
    assert_eq!(with_reader, 25);
    assert_eq!(names.len() - with_reader, 28);
}

fn required_names(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line.trim() == "required_laws:" {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        match line.trim().strip_prefix("- ") {
            Some(name) => found.push(name.trim().to_string()),
            None => break,
        }
    }
    found
}

#[test]
fn every_profile_and_template_requires_the_static_ten_laws() {
    for class in CLASSES {
        let profile = fs::read_to_string(workspace().join(format!("profiles/{class}.yaml")))
            .expect("profile");
        let template = fs::read_to_string(
            workspace().join(format!("crates/cargo-tops/templates/profiles/{class}.yaml")),
        )
        .expect("template profile");
        assert_eq!(profile, template, "{class}");
        assert_eq!(
            required_names(&profile),
            REQUIRED
                .iter()
                .map(|name| (*name).to_string())
                .collect::<Vec<_>>(),
            "{class}"
        );
    }
    let profile_count = fs::read_dir(workspace().join("profiles"))
        .expect("read profiles")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "yaml"))
        .count();
    assert_eq!(profile_count, 11);
}

#[test]
fn list_prints_all_53_laws_in_order_offline() {
    let dir = offline_dir();
    let (code, out, err) = run(&dir, &["list"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(err.is_empty(), "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 53, "{out}");
    for (position, line) in lines.iter().enumerate() {
        assert!(
            line.starts_with(&format!("H-{:02}  ", position + 1)),
            "{position}: {line}"
        );
    }
    let line = |n: usize| lines.get(n).copied().unwrap_or("");
    assert!(line(0).contains("evidence_not_self_served"), "{}", line(0));
    assert!(line(0).contains("hard"), "{}", line(0));
    assert!(line(0).contains("none"), "{}", line(0));
    assert!(line(22).contains("lock_honesty"), "{}", line(22));
    assert!(line(22).contains("git"), "{}", line(22));
    assert!(line(23).contains("msrv_enforced"), "{}", line(23));
    assert!(line(23).contains("workflow"), "{}", line(23));
    assert!(line(24).contains("clippy_toolchain_pinned"), "{}", line(24));
    assert!(line(24).contains("file"), "{}", line(24));
    assert!(
        line(29).contains("baseline_green_before_mutants"),
        "{}",
        line(29)
    );
    assert!(line(29).contains("run"), "{}", line(29));
    assert!(line(5).contains("ci_matrix_matches_class"), "{}", line(5));
    for class in CLASSES {
        assert!(line(5).contains(class), "{}: {class}", line(5));
    }
    assert!(line(0).ends_with(" -"), "{}", line(0));
}

#[test]
fn list_class_filters_and_rejects_an_unknown_class() {
    let dir = offline_dir();
    for class in CLASSES {
        let (code, out, err) = run(&dir, &["list", "--class", class]);
        assert_eq!(code, 0, "{class}: {out}{err}");
        assert_eq!(out.lines().count(), 10, "{class}: {out}");
        for name in REQUIRED {
            assert!(out.contains(name), "{class} missing {name}: {out}");
        }
        assert!(!out.contains("evidence_not_self_served"), "{class}: {out}");
    }
    let (code, out, err) = run(&dir, &["list", "--class", "bogus"]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("bogus"), "{err}");
}

fn explain_output(dir: &Path, query: &str) -> String {
    let (code, out, err) = run(dir, &["explain", query]);
    assert_eq!(code, 0, "{query}: {out}{err}");
    assert!(err.is_empty(), "{query}: {err}");
    out
}

#[test]
fn explain_accepts_id_case_and_exact_name_and_rejects_unknown_laws() {
    let dir = offline_dir();
    let canonical = explain_output(&dir, "H-24");
    for want in [
        "id: H-24",
        "name: msrv_enforced",
        "severity: hard",
        "reader: workflow",
        "verdict_function: msrv_job_verdict",
        "case: MsrvJobMissing -> Refuse",
        "case: MsrvJobPresent -> Allow",
        "rationale: ",
        "fix: ",
    ] {
        assert!(canonical.contains(want), "{want}: {canonical}");
    }
    for class in CLASSES {
        assert!(canonical.contains(class), "{class}: {canonical}");
    }
    for query in ["h-24", "msrv_enforced"] {
        assert_eq!(explain_output(&dir, query), canonical, "{query}");
    }
    let first = explain_output(&dir, "H-01");
    for want in [
        "id: H-01",
        "name: evidence_not_self_served",
        "severity: hard",
        "reader: none",
        "required_by: -",
        "verdict_function: evidence_verdict",
        "case: FromContract -> Allow",
        "case: FromImpl -> Refuse",
    ] {
        assert!(first.contains(want), "{want}: {first}");
    }
    for query in ["bogus", "H-54", "NO_SUCH_LAW"] {
        let (code, out, err) = run(&dir, &["explain", query]);
        assert_eq!(code, 2, "{query}: {out}{err}");
        assert!(out.is_empty(), "{query}: {out}");
        assert!(err.contains(query), "{query}: {err}");
    }
}
