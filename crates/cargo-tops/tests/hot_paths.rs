//! `crate.hot_paths` symbol resolution through `cargo tops check` and `gate`.
#[path = "support/lints.rs"]
mod lints;
#[path = "support/scratch.rs"]
mod scratch;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    _scratch: scratch::Scratch,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
    }
}

fn fixture(name: &str) -> Fixture {
    let scratch = scratch::Scratch::temp(&format!("cargo-tops-hot-paths-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let repo = root.join("repo");
    let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([
            "init",
            "--class",
            "library-core",
            "--name",
            "fixture",
            "--path",
        ])
        .arg(&repo)
        .output()
        .expect("spawn init");
    assert!(init.status.success(), "init failed");
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write manifest");
    Fixture {
        root,
        repo,
        _scratch: scratch,
    }
}

fn write_file(fixture: &Fixture, rel: &str, text: &str) {
    let path = fixture.repo.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(path, text).expect("write source");
}

fn set_hot_paths(fixture: &Fixture, entries: &[&str]) {
    let path = fixture.repo.join("rust-tops.yaml");
    let mut doc: Value =
        serde_saphyr::from_str(&fs::read_to_string(&path).expect("read config")).expect("yaml");
    let crate_ = doc
        .get_mut("crate")
        .and_then(Value::as_object_mut)
        .expect("crate block");
    crate_.insert("hot_paths".to_string(), json!(entries));
    fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write config");
}

fn run(fixture: &Fixture, command: &str) -> Output {
    lints::write_strict_table(&fixture.repo);
    let mut process = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    process.arg(command).arg("--path").arg(&fixture.repo);
    if command == "gate" {
        process.args(["--dry-run", "--max-tier", "1"]);
    }
    process.output().expect("spawn cargo-tops")
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

const LIB_SOURCE: &str = r#"/// Root function.
pub fn root_fn() {}
/// Inline module.
pub mod inner {
    /// Nested function.
    pub fn nested() {}
}
/// A codec type.
#[derive(Debug)]
pub struct Codec;
impl Codec {
    /// Inherent method.
    pub fn decode(&self) {}
}
/// A trait with a default method.
pub trait Defaulted {
    /// Default method.
    fn default_method(&self) {}
}
/// A required trait.
pub trait Required {
    /// Required method.
    fn required(&self);
}
impl Required for Codec {
    fn required(&self) {}
}
/// An enum, not a function.
#[derive(Debug)]
pub enum FrameError {
    /// Empty input.
    Empty,
}
/// A constant, not a function.
pub const LIMIT: usize = 1;
/// A type alias, not a function.
pub type Alias = usize;
/// A static, not a function.
pub static STATE: u8 = 0;
/// A union, not a function.
#[derive(Clone, Copy)]
pub union Raw {
    /// A byte.
    a: u8,
}
/// A trait itself, not a function.
pub trait Named {}
#[example(test)]
pub fn custom_attr() {}
#[cfg(test)]
mod tests {
    fn hidden() {}
}
#[test]
fn direct() {}
#[cfg(kani)]
mod proofs {
    fn kani_hidden() {}
    #[kani::proof]
    fn nested_proof() {}
}
#[kani::proof]
fn proof() {}
"#;

fn base_files(fixture: &Fixture) {
    write_file(fixture, "src/lib.rs", LIB_SOURCE);
    write_file(
        fixture,
        "src/varint.rs",
        "pub fn decode_varint() {}\npub fn encode_varint() {}\n",
    );
    write_file(fixture, "src/gate/mod.rs", "pub(crate) fn run() {}\n");
    write_file(fixture, "src/gate/plan.rs", "pub fn plan_fn() {}\n");
}

#[test]
fn accepted_forms_resolve_to_production_functions() {
    let fixture = fixture("accepted");
    base_files(&fixture);
    let entries = [
        "src/lib.rs::root_fn",
        "./src//lib.rs::inner::nested",
        "src/lib.rs::crate::root_fn",
        "src/lib.rs::Codec::decode",
        "src/lib.rs::Defaulted::default_method",
        "src/varint.rs::decode_varint",
        "src/gate/mod.rs::run",
        "src/gate/plan.rs::plan_fn",
        "gate::plan::plan_fn",
        "crate::root_fn",
        "crate::inner::nested",
        "inner::nested",
        "crate::varint::decode_varint",
        "varint::decode_varint",
        "Codec::decode",
        "crate::Codec::decode",
        "Defaulted::default_method",
        "root_fn",
        "Codec::required",
        "gate::run",
        "src/lib.rs::custom_attr",
    ];
    for entry in entries {
        set_hot_paths(&fixture, &[entry]);
        let out = run(&fixture, "check");
        assert_eq!(out.status.code(), Some(0), "{entry}: {}", text(&out));
    }
    set_hot_paths(
        &fixture,
        &["src/lib.rs::root_fn", "src/varint.rs::decode_varint"],
    );
    let out = run(&fixture, "check");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
}

#[test]
fn empty_hot_paths_passes_check_and_gate_preflight() {
    let fixture = fixture("empty");
    base_files(&fixture);
    set_hot_paths(&fixture, &[]);
    let out = run(&fixture, "check");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let out = run(&fixture, "gate");
    let said = text(&out);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(!said.contains("crate.hot_paths"), "{said}");
}

const REJECTION_CASES: &[(&str, &str)] = &[
    ("", "empty entry"),
    ("src/lib.rs:: root_fn", "whitespace"),
    ("/src/lib.rs::root_fn", "absolute path"),
    ("src/lib.rs::root_*", "wildcard"),
    ("src/lib.rs::root::<u8>", "generics"),
    ("self::root_fn", "self"),
    ("super::root_fn", "super"),
    ("src/lib.rs::", "empty segment"),
    ("src/../src/lib.rs::root_fn", "path escape"),
    ("src/missing.rs::root_fn", "not found"),
    ("src/lib.rs", "file-qualified entry needs a symbol"),
    ("crate", "empty symbol"),
    ("src/lib", "file paths must end in `.rs`"),
    ("src/lib.rs::missing_fn", "unknown function"),
    ("src/lib.rs::a/b", "unknown function"),
    ("src/varint.rs::root_fn", "unknown function"),
    ("Wrong::decode", "unknown function"),
    ("src/lib.rs::Wrong::decode", "unknown function"),
    ("tests/helper.rs::helper", "not a production file"),
    ("src/generated/x.rs::gen", "not a production file"),
];

#[test]
fn syntax_and_lookup_rejections_name_the_index_and_reason() {
    let fixture = fixture("rejections");
    base_files(&fixture);
    write_file(&fixture, "src/bad.rs", "pub fn bad() {}\n");
    for &(entry, want) in REJECTION_CASES {
        if entry.starts_with("tests/") {
            write_file(&fixture, "tests/helper.rs", "pub fn helper() {}\n");
        }
        if entry.starts_with("src/generated/") {
            write_file(&fixture, "src/generated/x.rs", "pub fn gen() {}\n");
        }
        set_hot_paths(&fixture, &[entry]);
        let out = run(&fixture, "check");
        let said = text(&out);
        assert_eq!(out.status.code(), Some(2), "{entry}: {said}");
        assert!(
            said.contains("rust-tops.yaml: crate.hot_paths[0]"),
            "{entry}: {said}"
        );
        assert!(said.contains(want), "{entry}: {said}");
    }
}

#[test]
fn gate_preflight_exits_two_before_commands() {
    let fixture = fixture("gate-reject");
    base_files(&fixture);
    set_hot_paths(&fixture, &["src/lib.rs::missing"]);
    let out = run(&fixture, "gate");
    let said = text(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(
        said.contains("rust-tops.yaml: crate.hot_paths[0]"),
        "{said}"
    );
    assert!(said.contains("missing"), "{said}");
}

#[test]
fn duplicates_and_symlinks_and_directories_are_rejected() {
    let fixture = fixture("duplicates");
    base_files(&fixture);
    for entries in [
        vec!["src/lib.rs::root_fn", "src/lib.rs::root_fn"],
        vec!["./src/lib.rs::root_fn", "src/lib.rs::root_fn"],
        vec!["src/lib.rs::root_fn", "root_fn"],
    ] {
        set_hot_paths(&fixture, &entries);
        let out = run(&fixture, "check");
        let said = text(&out);
        assert_eq!(out.status.code(), Some(2), "{entries:?}: {said}");
        assert!(said.contains("duplicate"), "{entries:?}: {said}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            fixture.repo.join("src/lib.rs"),
            fixture.repo.join("src/link.rs"),
        )
        .expect("symlink");
        set_hot_paths(&fixture, &["src/link.rs::root_fn"]);
        let out = run(&fixture, "check");
        assert_eq!(out.status.code(), Some(2), "{}", text(&out));
        assert!(text(&out).contains("symlink"), "{}", text(&out));
    }
    fs::create_dir_all(fixture.repo.join("src/dir.rs")).expect("dir");
    set_hot_paths(&fixture, &["src/dir.rs::root_fn"]);
    let out = run(&fixture, "check");
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("not a regular file"), "{}", text(&out));
}

#[test]
fn ambiguities_name_sorted_candidates() {
    let fixture = fixture("ambiguity");
    write_file(&fixture, "src/a.rs", "pub fn dup() {}\n");
    write_file(&fixture, "src/b.rs", "pub fn dup() {}\n");
    set_hot_paths(&fixture, &["dup"]);
    let out = run(&fixture, "check");
    let said = text(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(said.contains("ambiguous"), "{said}");
    let a = said.find("src/a.rs").expect("a candidate");
    let b = said.find("src/b.rs").expect("b candidate");
    assert!(a < b, "{said}");
    write_file(
        &fixture,
        "src/c.rs",
        "pub struct Codec;\nimpl Codec { pub fn go(&self) {} }\n",
    );
    write_file(
        &fixture,
        "src/d.rs",
        "pub struct Codec;\nimpl Codec { pub fn go(&self) {} }\n",
    );
    set_hot_paths(&fixture, &["Codec::go"]);
    let out = run(&fixture, "check");
    let said = text(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(
        said.contains("ambiguous") && said.contains("src/c.rs") && said.contains("src/d.rs"),
        "{said}"
    );
}

#[test]
fn module_qualified_forms_are_exact() {
    let fixture = fixture("module-exact");
    write_file(&fixture, "src/lib.rs", "pub fn root_dup() {}\n");
    write_file(&fixture, "src/a.rs", "pub fn dup() {}\n");
    write_file(
        &fixture,
        "src/b.rs",
        "pub fn dup() {}\npub fn root_dup() {}\n",
    );
    for entry in ["a::dup", "crate::a::dup", "crate::root_dup"] {
        set_hot_paths(&fixture, &[entry]);
        let out = run(&fixture, "check");
        assert_eq!(out.status.code(), Some(0), "{entry}: {}", text(&out));
    }
    for entry in ["dup", "root_dup"] {
        set_hot_paths(&fixture, &[entry]);
        let out = run(&fixture, "check");
        let said = text(&out);
        assert_eq!(out.status.code(), Some(2), "{entry}: {said}");
        assert!(said.contains("ambiguous"), "{entry}: {said}");
    }
}

#[test]
fn non_functions_test_only_and_kani_symbols_are_rejected() {
    let fixture = fixture("kinds");
    base_files(&fixture);
    let cases: &[(&str, &str)] = &[
        ("src/lib.rs::Codec", "not a function"),
        ("src/lib.rs::FrameError", "not a function"),
        ("src/lib.rs::LIMIT", "not a function"),
        ("src/lib.rs::Alias", "not a function"),
        ("src/lib.rs::STATE", "not a function"),
        ("src/lib.rs::Raw", "not a function"),
        ("src/lib.rs::Named", "not a function"),
        ("src/lib.rs::hidden", "test-only"),
        ("src/lib.rs::direct", "test-only"),
        ("src/lib.rs::kani_hidden", "kani-only"),
        ("src/lib.rs::proof", "kani-only"),
        ("src/lib.rs::proofs::kani_hidden", "kani-only"),
        ("crate::proof", "kani"),
        ("crate::proofs::kani_hidden", "kani-only"),
        ("proofs::kani_hidden", "kani-only"),
        ("crate::proofs::nested_proof", "kani-only"),
        ("src/lib.rs::proofs::nested_proof", "kani-only"),
    ];
    for &(entry, want) in cases {
        set_hot_paths(&fixture, &[entry]);
        let out = run(&fixture, "check");
        let said = text(&out);
        assert_eq!(out.status.code(), Some(2), "{entry}: {said}");
        assert!(said.contains(want), "{entry}: {said}");
    }
}

#[test]
fn unparseable_and_non_utf8_production_files_fail_closed() {
    let fixture = fixture("parse");
    base_files(&fixture);
    write_file(&fixture, "src/bad.rs", "\nfn broken( {\n");
    set_hot_paths(&fixture, &["src/lib.rs::root_fn"]);
    let out = run(&fixture, "check");
    let said = text(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(said.contains("rust-tops.yaml: crate.hot_paths:"), "{said}");
    assert!(said.contains("src/bad.rs:2: error"), "{said}");
    fs::write(fixture.repo.join("src/bad.rs"), [0xff_u8, 0xfe]).expect("non utf8");
    let out = run(&fixture, "check");
    let said = text(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(said.contains("src/bad.rs:1: error"), "{said}");
    fs::remove_file(fixture.repo.join("src/bad.rs")).expect("remove bad");
    write_file(&fixture, "tests/bad.rs", "not rust (");
    let out = run(&fixture, "check");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir copy");
    for entry in fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy file");
        }
    }
}

#[test]
fn the_example_hot_paths_resolve_in_examples_parser_codec() {
    let scratch = scratch::Scratch::temp("cargo-tops-hot-paths-example").expect("scratch");
    let repo = scratch.0.join("repo");
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    copy_tree(
        &workspace.join("examples/parser-codec/src"),
        &repo.join("src"),
    );
    fs::copy(
        workspace.join("config/rust-tops.example.yaml"),
        repo.join("rust-tops.yaml"),
    )
    .expect("copy example config");
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"example-codec\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write manifest");
    lints::write_strict_table(&repo);
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["check", "--path"])
        .arg(&repo)
        .output()
        .expect("spawn check");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
}

#[test]
fn the_kit_root_hot_path_resolves_to_cargo_tops_run() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["check", "--path"])
        .arg(&workspace)
        .output()
        .expect("spawn check");
    let said = text(&out);
    assert_eq!(out.status.code(), Some(0), "{said}");
    assert!(said.contains("ok: cargo-tops"), "{said}");
}
