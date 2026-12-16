//! `cargo tops init` writes each class profile's numbers as data, and
//! `cargo tops check` refuses a class with no profile and a schema-invalid
//! instance. Every test drives the built `cargo-tops` binary.
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

mod support {
    pub(crate) mod scratch;
}

use serde_json::{json, Value};

fn scratch(name: &str) -> support::scratch::Scratch {
    support::scratch::Scratch::temp(&format!("cargo-tops-profiles-{name}")).expect("scratch")
}

fn cargo_tops(args: &[&str], path: &Path) -> (Output, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(args)
        .arg("--path")
        .arg(path)
        .output()
        .expect("spawn cargo-tops");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

fn init(class: &str, repo: &Path) -> Value {
    // `init` writes the strict table itself, so the crate exists before it runs.
    fs::create_dir_all(repo.join("src")).expect("mkdir src");
    fs::write(repo.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )
    .expect("write manifest");
    let (out, text) = cargo_tops(&["init", "--class", class, "--name", "fixture"], repo);
    assert!(out.status.success(), "init {class}: {text}");
    read_yaml(repo)
}

fn read_yaml(repo: &Path) -> Value {
    let raw = fs::read_to_string(repo.join("rust-tops.yaml")).expect("read rust-tops.yaml");
    serde_saphyr::from_str(&raw).expect("rust-tops.yaml parses")
}

/// Writes `doc` back as JSON, which is YAML.
fn write_yaml(repo: &Path, doc: &Value) {
    let json = serde_json::to_string_pretty(doc).expect("json");
    fs::write(repo.join("rust-tops.yaml"), format!("{json}\n")).expect("write rust-tops.yaml");
}

fn check(repo: &Path) -> (Output, String) {
    cargo_tops(&["check"], repo)
}

#[test]
fn init_writes_each_profile_s_numbers() {
    let root = scratch("numbers");
    // class, line, region, human CRAP, agent CRAP (PROTOCOL.md §4).
    for (class, line, region, human, agent) in [
        ("binary-cli", 80, 75, 6, 8),
        ("library-util", 90, 85, 4, 6),
        ("ffi-bridge", 90, 85, 6, 8),
        ("library-core", 95, 90, 4, 6),
    ] {
        let repo = root.join(class);
        let doc = init(class, &repo);
        assert_eq!(doc.pointer("/crate/class"), Some(&json!(class)));
        let gates = doc.get("gates").expect("gates");
        assert_eq!(
            gates.pointer("/coverage/line_min_pct"),
            Some(&json!(line)),
            "{class} line"
        );
        assert_eq!(
            gates.pointer("/coverage/region_min_pct"),
            Some(&json!(region)),
            "{class} region"
        );
        assert_eq!(
            gates.pointer("/crap/threshold_human"),
            Some(&json!(human)),
            "{class} human"
        );
        assert_eq!(
            gates.pointer("/crap/threshold_agent"),
            Some(&json!(agent)),
            "{class} agent"
        );
        let (out, text) = check(&repo);
        assert!(out.status.success(), "check {class}: {text}");
    }
    drop(fs::remove_dir_all(&root));
}

#[test]
fn workspace_root_inits_without_library_core_floors() {
    let root = scratch("workspace-root");
    let doc = init("workspace-root", &root);
    let gates = doc.get("gates").expect("gates");
    assert_eq!(doc.pointer("/crate/class"), Some(&json!("workspace-root")));
    for (gate, key) in [
        ("crap", "threshold_agent"),
        ("crap", "threshold_human"),
        ("coverage", "line_min_pct"),
        ("coverage", "region_min_pct"),
        ("mutation", "kill_rate_min_pct"),
    ] {
        let value = gates
            .get(gate)
            .and_then(|table| table.get(key))
            .cloned()
            .unwrap_or(Value::Null);
        assert_eq!(value, Value::Null, "workspace-root kept {gate}.{key}");
    }
    let raw = fs::read_to_string(root.join("rust-tops.yaml")).expect("yaml");
    assert!(!raw.contains("threshold_agent: 6"), "{raw}");
    assert!(!raw.contains("line_min_pct: 95"), "{raw}");
    assert_eq!(doc.get("exemptions"), Some(&json!([])));
    let (out, text) = check(&root);
    assert!(out.status.success(), "check workspace-root: {text}");
    drop(fs::remove_dir_all(&root));
}

#[test]
fn an_unknown_class_fails_init_and_writes_nothing() {
    let root = scratch("unknown-init");
    let repo = root.join("repo");
    let (out, text) = cargo_tops(&["init", "--class", "not-a-class"], &repo);
    assert!(!out.status.success(), "init accepted not-a-class: {text}");
    assert!(
        text.contains("not-a-class"),
        "error does not name the class: {text}"
    );
    assert!(
        !repo.exists(),
        "init wrote {} for an unknown class",
        repo.display()
    );
    // An existing directory is left as it was.
    fs::create_dir_all(&repo).expect("mkdir");
    let (out, text) = cargo_tops(&["init", "--class", "not-a-class"], &repo);
    assert!(!out.status.success(), "{text}");
    assert_eq!(
        fs::read_dir(&repo).expect("ls").count(),
        0,
        "init wrote files"
    );
    drop(fs::remove_dir_all(&root));
}

#[test]
fn check_fails_a_class_with_no_profile() {
    let root = scratch("unknown-check");
    let mut doc = init("library-core", &root);
    // `binary-service` is in the schema's class enum but has no profile.
    for class in ["not-a-class", "binary-service"] {
        *doc.pointer_mut("/crate/class").expect("class") = json!(class);
        write_yaml(&root, &doc);
        let (out, text) = check(&root);
        assert!(!out.status.success(), "check accepted {class}: {text}");
        assert!(
            text.contains(&format!("no profile for class {class}")),
            "{text}"
        );
    }
    drop(fs::remove_dir_all(&root));
}

/// Breaks one schema rule in a valid instance.
type Breaker = fn(&mut Value);

#[test]
fn check_fails_a_schema_invalid_instance() {
    let root = scratch("schema");
    let fresh = init("library-core", &root);
    let (out, text) = check(&root);
    assert!(out.status.success(), "fresh init fails check: {text}");
    let cases: [(&str, Breaker); 4] = [
        ("/crate/edition", |doc| {
            *doc.pointer_mut("/crate/edition").expect("edition") = json!("2015");
        }),
        ("key surprise is not allowed", |doc| {
            doc.as_object_mut()
                .expect("map")
                .insert("surprise".to_string(), json!(1));
        }),
        ("/gates/coverage/line_min_pct", |doc| {
            *doc.pointer_mut("/gates/coverage/line_min_pct")
                .expect("line_min_pct") = json!(101);
        }),
        ("missing required key exemptions", |doc| {
            doc.as_object_mut().expect("map").remove("exemptions");
        }),
    ];
    for (want, break_it) in cases {
        let mut doc = fresh.clone();
        break_it(&mut doc);
        write_yaml(&root, &doc);
        let (out, text) = check(&root);
        assert!(!out.status.success(), "check accepted {want}: {text}");
        assert!(
            text.contains("does not match schema/rust-tops.schema.json"),
            "{text}"
        );
        assert!(text.contains(want), "{want}: {text}");
        // gate runs check first, so it refuses the instance too.
        let (out, text) = cargo_tops(&["gate", "--dry-run"], &root);
        assert_eq!(out.status.code(), Some(2), "gate on {want}: {text}");
    }
    drop(fs::remove_dir_all(&root));
}
