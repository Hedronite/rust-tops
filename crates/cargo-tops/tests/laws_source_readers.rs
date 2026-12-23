//! Table-driven met, unmet, guard and parse-error fixtures for the ten
//! source-backed law readers (H-04, H-08, H-11, H-12, H-14, H-15, H-17,
//! H-19, H-20, H-48).
//!
//! Each fixture is a committed `cargo tops init --laws` repo judged through
//! `cargo tops gate --only laws`, with stubbed Cargo and plugin tools. Reader
//! rows use protocol 1.7.0 so a target law is read in isolation.

#[path = "support/lints.rs"]
mod lints;
mod support;
pub(crate) use support::scratch;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use scratch::Scratch;
use serde_json::{json, Value};

const CARGO_STUB: &str = r#"#!/bin/sh
if [ -n "${CARGO_STUB_LOG:-}" ]; then
  printf '%s\n' "$*" >> "$CARGO_STUB_LOG"
fi
case "$1 $2" in
  "nextest --version") echo "cargo-nextest 0.9.145 (stub)"; exit 0 ;;
  "llvm-cov --version") echo "cargo-llvm-cov 0.9.1"; exit 0 ;;
  "mutants --version") echo "cargo-mutants 27.1.0"; exit 0 ;;
  "crap --version") echo "cargo-crap 0.9.0"; exit 0 ;;
  "deny --version") echo "cargo-deny 0.18.9"; exit 0 ;;
  "fuzz --version") echo "cargo-fuzz 0.12.0"; exit 0 ;;
  "kani --version") echo "Kani Rust Verifier 0.68.0 (cargo plugin)"; exit 0 ;;
  "clippy --version") echo "clippy 0.1.99 (stub)"; exit 0 ;;
  "fmt --version") echo "rustfmt 1.10.0-stable (stub)"; exit 0 ;;
esac
prev=
for arg in "$@"; do
  case $prev in
    --output-path | --output)
      mkdir -p "$(dirname "$arg")"
      if [ "$(basename "$arg")" = lcov.info ]; then
        printf 'SF:src/lib.rs\nDA:1,1\nend_of_record\n' > "$arg"
      else
        printf '%s\n' '{"data":[{"files":[{"filename":"src/lib.rs","summary":{"lines":{"count":1,"covered":1},"regions":{"count":1,"covered":1}}}]}],"entries":[]}' > "$arg"
      fi
      ;;
  esac
  prev=$arg
done
exit 0
"#;

const PLUGINS: [&str; 6] = [
    "cargo-deny",
    "cargo-nextest",
    "cargo-llvm-cov",
    "cargo-crap",
    "cargo-mutants",
    "cargo-kani",
];

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
    home: PathBuf,
    _scratch: Scratch,
}

fn stub(bin: &Path, name: &str, body: &str) {
    let path = bin.join(name);
    fs::write(&path, body).expect("write stub");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod stub");
    }
}

impl Fixture {
    fn new(name: &str, class: &str) -> Fixture {
        let scratch = Scratch::temp(&format!("cargo-tops-source-{name}")).expect("scratch");
        let root = scratch.0.clone();
        let repo = root.join("repo");
        let bin = root.join("bin");
        let home = root.join("home");
        fs::create_dir_all(repo.join("src")).expect("mkdir repo");
        fs::create_dir_all(&bin).expect("mkdir bin");
        fs::create_dir_all(&home).expect("mkdir home");
        fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n",
        )
        .expect("write Cargo.toml");
        fs::write(repo.join("src/lib.rs"), "// fixture\n").expect("write lib");
        let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
            .args([
                "init", "--class", class, "--name", "fixture", "--laws", "--path",
            ])
            .arg(&repo)
            .output()
            .expect("spawn init");
        assert!(
            init.status.success(),
            "init: {}",
            String::from_utf8_lossy(&init.stderr)
        );
        stub(&bin, "cargo", CARGO_STUB);
        support::stub_rustc(&bin);
        for plugin in PLUGINS {
            stub(&bin, plugin, "#!/bin/sh\nexit 0\n");
        }
        Fixture {
            root,
            repo,
            bin,
            home,
            _scratch: scratch,
        }
    }
}

fn edit_yaml(fixture: &Fixture, edit: impl FnOnce(&mut Value)) {
    let path = fixture.repo.join("rust-tops.yaml");
    let raw = fs::read_to_string(&path).expect("read rust-tops.yaml");
    let mut doc: Value = serde_saphyr::from_str(&raw).expect("rust-tops.yaml parses");
    edit(&mut doc);
    fs::write(
        &path,
        format!("{}\n", serde_json::to_string_pretty(&doc).expect("json")),
    )
    .expect("write rust-tops.yaml");
}

fn git(fixture: &Fixture, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(&fixture.repo)
        .env("HOME", &fixture.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn adopt(fixture: &Fixture) {
    let repo = &fixture.repo;
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(repo.join("src/lib.rs"), "pub fn one() -> u8 {\n    1\n}\n").expect("write lib.rs");
    fs::write(
        repo.join("Cargo.lock"),
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.lock");
    fs::write(repo.join(".gitignore"), "/target\n").expect("write .gitignore");
    git(fixture, &["init", "-q"]);
    git(fixture, &["add", "-A"]);
    git(fixture, &["commit", "-q", "-m", "adopt rust-tops"]);
}

fn write_file(fixture: &Fixture, rel: &str, text: &str) {
    let path = fixture.repo.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(path, text).expect("write fixture file");
}

fn gate_command(fixture: &Fixture, args: &[String]) -> Command {
    lints::write_strict_table(&fixture.repo);
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::iter::once(fixture.bin.clone())
        .chain(std::env::split_paths(&inherited))
        .collect::<Vec<_>>();
    let path = std::env::join_paths(path).expect("PATH");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.args(["gate", "--path"])
        .arg(&fixture.repo)
        .args(args)
        .env("PATH", path)
        .env("HOME", &fixture.home)
        .env("CARGO_STUB_LOG", fixture.root.join("cargo.log"))
        .env_remove("RUST_TOPS_ROOT")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CI");
    cmd
}

fn run_gate(fixture: &Fixture, args: &[String]) -> (Output, String) {
    let out = gate_command(fixture, args).output().expect("spawn gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

fn cases(fixture: &Fixture) -> Value {
    let raw = fs::read_to_string(fixture.repo.join("target/rust-tops/cases.json"))
        .expect("read cases.json");
    serde_json::from_str(&raw).expect("cases.json is json")
}

fn law<'a>(cases: &'a Value, name: &str) -> &'a Value {
    cases
        .get("laws")
        .and_then(Value::as_array)
        .expect("laws")
        .iter()
        .find(|row| row.get("law") == Some(&json!(name)))
        .expect("named law row")
}

struct Case {
    name: &'static str,
    class: &'static str,
    law: &'static str,
    status: &'static str,
    verdict: Option<&'static str>,
    expected_case: Option<&'static str>,
    files: Vec<(&'static str, &'static str)>,
    remove_lib: bool,
    remove_workflows: bool,
    gitlab: bool,
    read_contains: Option<&'static str>,
    reason_code: Option<&'static str>,
}

fn checked(
    name: &'static str,
    class: &'static str,
    law: &'static str,
    verdict: &'static str,
    expected_case: &'static str,
    files: Vec<(&'static str, &'static str)>,
) -> Case {
    Case {
        name,
        class,
        law,
        status: "checked",
        verdict: Some(verdict),
        expected_case: Some(expected_case),
        files,
        remove_lib: false,
        remove_workflows: false,
        gitlab: false,
        read_contains: None,
        reason_code: None,
    }
}

fn not_evaluated(
    name: &'static str,
    class: &'static str,
    law: &'static str,
    files: Vec<(&'static str, &'static str)>,
) -> Case {
    Case {
        name,
        class,
        law,
        status: "not-evaluated",
        verdict: None,
        expected_case: None,
        files,
        remove_lib: false,
        remove_workflows: false,
        gitlab: false,
        read_contains: None,
        reason_code: Some("run_dependent"),
    }
}

const LIB_PLAIN: &str = "pub fn one() -> u8 {\n    1\n}\n";

const H04_TEMP_READ: &str = r#"use std::path::Path;
#[test]
fn reads_temp_and_fixture() {
    let base = std::env::temp_dir();
    let text = std::fs::read_to_string(base.join("src/lib.rs")).unwrap();
    assert!(text.contains("x"));
    let repo = Path::new(".");
    let fixture = std::fs::read_to_string(repo.join("src/lib.rs")).unwrap();
    assert!(fixture.contains("x"));
}
"#;

const H04_FS_READ: &str = r#"#[test]
fn greps_production_source() {
    let text = std::fs::read_to_string("src/lib.rs").unwrap();
    assert!(text.contains("pub fn one"));
}
"#;

const H04_INCLUDE_STR: &str = r#"#[test]
fn greps_included_source() {
    let text = include_str!("../src/lib.rs");
    assert!(text.contains("pub fn one"));
}
"#;

const H08_OWNED: &str = r#"pub fn one() -> u8 {
    1
}
// TODO(@alice): validate untrusted input
// TODO(owner): harden parser overflow
// FIXME #123: security review
// TODO: refactor cleanup
"#;

const H08_UNOWNED: &str = r#"pub fn one() -> u8 {
    1
}
// TODO: validate untrusted input
// FIXME: security check
"#;

const H14_PARSER_INGRESS: &str = "pub fn parse(input: &[u8]) -> usize {\n    input.len()\n}\n";
const H14_PARSER_STR: &str = "pub fn parse(input: &str) -> usize {\n    input.len()\n}\n";
const H14_PARSER_READ: &str =
    "pub fn parse<R: Read>(reader: R) -> usize {\n    let _ = reader;\n    0\n}\n";
const H14_FUZZ_MANIFEST: &str =
    "[package]\nname = \"fixture-fuzz\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const H14_FUZZ_TARGET: &str = "fuzz_target!(|data: &[u8]| {\n    let _ = data;\n});\n";

const H15_DERIVE: &str = r#"#[derive(Serialize, Deserialize)]
pub struct Frame {
    pub id: u8,
}
"#;
const H15_CODEC_FNS: &str = r#"pub fn encode(input: &str) -> Vec<u8> {
    input.as_bytes().to_vec()
}
pub fn decode(input: &[u8]) -> usize {
    input.len()
}
"#;
const H15_CODEC_METHODS: &str = r#"pub struct Codec;
impl Codec {
    pub fn encode(&self, input: &str) -> Vec<u8> {
        input.as_bytes().to_vec()
    }
    pub fn decode(&self, input: &[u8]) -> usize {
        input.len()
    }
}
"#;
const H15_PROPERTY: &str = r#"use proptest::prelude::*;
proptest! {
    fn roundtrip_bytes(x in 0u8..4) {
        let text = format!("{x}");
        let bytes = encode(&text);
        let _ = decode(&bytes);
    }
}
"#;

const H20_EXAMPLE: &str = r#"/// Returns one.
///
/// # Example
///
/// ```
/// assert_eq!(one(), 1);
/// ```
pub fn one() -> u8 {
    1
}
"#;
const H20_SKIP: &str = r#"/// No example: covered by the gate for this crate.
pub fn one() -> u8 {
    1
}
"#;

const H11_DOCUMENTED: &str = "/// Docs.\npub struct Frame;\n";
const H11_UNDOCUMENTED: &str = "pub struct Frame;\n";
const H12_READ: &str = r#"pub struct Frame {
    count: u8,
}
impl Frame {
    pub fn new() -> Self {
        Self { count: 0 }
    }
    pub fn get(&self) -> u8 {
        self.count
    }
}
"#;
const H12_WRITE_ONLY: &str = r#"pub struct Frame {
    count: u8,
}
impl Frame {
    pub fn new() -> Self {
        Self { count: 0 }
    }
}
"#;
const H12_DERIVED: &str = r#"#[derive(Debug)]
pub struct Frame {
    count: u8,
}
impl Frame {
    pub fn new() -> Self {
        Self { count: 0 }
    }
}
"#;
const H12_PUBLIC: &str = r#"pub struct Frame {
    pub count: u8,
}
impl Frame {
    pub fn new() -> Self {
        Self { count: 0 }
    }
}
"#;
const H17_PLAIN: &str = "pub fn same(a: u8, b: u8) -> bool {\n    a == b\n}\n";
const H17_CT_EQ: &str = "pub fn ct_eq(tag: u8, expected: u8) -> bool {\n    tag == expected\n}\n";
const H17_TAG_EQ: &str = "pub fn check(tag: u8, expected: u8) -> bool {\n    tag == expected\n}\n";
const H17_FIELD: &str = "pub struct Packet { pub auth_tag: u8, pub other: u8 }\npub fn differs(a: &Packet, other: u8) -> bool {\n    a.auth_tag != other\n}\n";
const H17_TEST_ONLY: &str = "#[test]\nfn tag_test(tag: u8) -> bool {\n    tag == tag\n}\n";
const H19_ZERO_LOCAL: &str =
    "pub fn wipe() {\n    let mut secret = String::new();\n    secret.zeroize();\n}\n";
const H19_ZERO_TYPE: &str =
    "use zeroize::Zeroizing;\npub struct Creds {\n    password: Zeroizing<String>,\n}\n";
const H19_PLAIN: &str = "pub struct Creds {\n    password: String,\n}\npub fn make() {\n    let api_key = String::new();\n    let _ = api_key;\n}\n";
const H19_TOKEN: &str = "pub struct Lexer {\n    token: String,\n}\npub fn make() {\n    let token = String::new();\n    let _ = token;\n}\n";
const H48_UNIX: &str = "#[cfg(unix)]\npub fn unix_only() {}\n";
const H48_WINDOWS: &str = "#[cfg(windows)]\npub fn win_only() {}\n";
const H48_NOT_TEST: &str = "#[cfg(not(unix))]\npub fn not_unix() {}\n#[cfg(test)]\nmod tests {\n    #[cfg(windows)]\n    pub fn test_only() {}\n}\n";
const MACOS_WORKFLOW: &str = "name: macos\non: pull_request\njobs:\n  mac:\n    runs-on: macos-15\n    steps:\n      - run: echo ok\n";
const WINDOWS_WORKFLOW: &str = "name: windows\non: pull_request\njobs:\n  win:\n    runs-on: windows-latest\n    steps:\n      - run: echo ok\n";

#[expect(
    clippy::too_many_lines,
    reason = "one table lists met, attack and guard fixtures for the five source readers"
)]
fn source_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    cases.push(checked(
        "h04_clean_no_tests",
        "library-core",
        "no_source_text_assertions",
        "Allow",
        "StructuralAssert",
        vec![("src/lib.rs", LIB_PLAIN)],
    ));
    cases.push(checked(
        "h04_temp_and_fixture_read",
        "library-core",
        "no_source_text_assertions",
        "Allow",
        "StructuralAssert",
        vec![("src/lib.rs", LIB_PLAIN), ("tests/read.rs", H04_TEMP_READ)],
    ));
    let mut h04_fs = checked(
        "h04_static_fs_read_refuse",
        "library-core",
        "no_source_text_assertions",
        "Refuse",
        "SourceGrep",
        vec![("src/lib.rs", LIB_PLAIN), ("tests/grep.rs", H04_FS_READ)],
    );
    h04_fs.read_contains = Some("tests/grep.rs:");
    cases.push(h04_fs);
    let mut h04_inc = checked(
        "h04_include_str_refuse",
        "library-core",
        "no_source_text_assertions",
        "Refuse",
        "SourceGrep",
        vec![
            ("src/lib.rs", LIB_PLAIN),
            ("tests/include.rs", H04_INCLUDE_STR),
        ],
    );
    h04_inc.read_contains = Some("tests/include.rs:");
    cases.push(h04_inc);
    cases.push(checked(
        "h08_owned_and_plain_comments",
        "library-core",
        "no_unowned_hardening_todo",
        "Allow",
        "HardeningOwned",
        vec![("src/lib.rs", H08_OWNED)],
    ));
    cases.push(checked(
        "h08_plain_comment_only",
        "library-core",
        "no_unowned_hardening_todo",
        "Allow",
        "HardeningOwned",
        vec![(
            "src/lib.rs",
            "pub fn one() -> u8 {\n    1\n}\n// plain comment\n",
        )],
    ));
    let mut h08_bad = checked(
        "h08_unowned_hardening_refuse",
        "library-core",
        "no_unowned_hardening_todo",
        "Refuse",
        "HardeningUnowned",
        vec![("src/lib.rs", H08_UNOWNED)],
    );
    h08_bad.read_contains = Some("src/lib.rs:4");
    cases.push(h08_bad);
    cases.push(checked(
        "h14_other_class_ingress_allow",
        "binary-cli",
        "fuzz_untrusted_ingress",
        "Allow",
        "OtherClass, UntrustedNoFuzz",
        vec![("src/lib.rs", H14_PARSER_INGRESS)],
    ));
    cases.push(checked(
        "h14_parser_no_ingress_trusted",
        "parser-codec",
        "fuzz_untrusted_ingress",
        "Allow",
        "ParserCodec, Trusted",
        vec![("src/lib.rs", LIB_PLAIN)],
    ));
    cases.push(checked(
        "h14_parser_fuzzed_allow",
        "parser-codec",
        "fuzz_untrusted_ingress",
        "Allow",
        "ParserCodec, UntrustedFuzzed",
        vec![
            ("src/lib.rs", H14_PARSER_STR),
            ("fuzz/Cargo.toml", H14_FUZZ_MANIFEST),
            ("fuzz/fuzz_targets/parse.rs", H14_FUZZ_TARGET),
        ],
    ));
    let mut h14_refuse = checked(
        "h14_parser_unfuzzed_refuse",
        "parser-codec",
        "fuzz_untrusted_ingress",
        "Refuse",
        "ParserCodec, UntrustedNoFuzz",
        vec![("src/lib.rs", H14_PARSER_READ)],
    );
    h14_refuse.read_contains = Some("src/lib.rs:1");
    cases.push(h14_refuse);
    cases.push(checked(
        "h14_parser_manifest_without_target_refuse",
        "parser-codec",
        "fuzz_untrusted_ingress",
        "Refuse",
        "ParserCodec, UntrustedNoFuzz",
        vec![
            ("src/lib.rs", H14_PARSER_INGRESS),
            ("fuzz/Cargo.toml", H14_FUZZ_MANIFEST),
        ],
    ));
    cases.push(checked(
        "h14_parser_target_without_manifest_refuse",
        "parser-codec",
        "fuzz_untrusted_ingress",
        "Refuse",
        "ParserCodec, UntrustedNoFuzz",
        vec![
            ("src/lib.rs", H14_PARSER_STR),
            ("fuzz/fuzz_targets/parse.rs", H14_FUZZ_TARGET),
        ],
    ));
    cases.push(checked(
        "h15_no_codec_pair_allow",
        "library-core",
        "roundtrip_property",
        "Allow",
        "RoundtripProperty",
        vec![("src/lib.rs", LIB_PLAIN)],
    ));
    cases.push(checked(
        "h15_derive_alone_allow",
        "library-core",
        "roundtrip_property",
        "Allow",
        "RoundtripProperty",
        vec![("src/lib.rs", H15_DERIVE)],
    ));
    let mut h15_refuse = checked(
        "h15_public_codec_pair_refuse",
        "library-core",
        "roundtrip_property",
        "Refuse",
        "FixturesOnly",
        vec![("src/lib.rs", H15_CODEC_FNS)],
    );
    h15_refuse.read_contains = Some("src/lib.rs:1");
    cases.push(h15_refuse);
    cases.push(checked(
        "h15_method_codec_pair_refuse",
        "library-core",
        "roundtrip_property",
        "Refuse",
        "FixturesOnly",
        vec![("src/lib.rs", H15_CODEC_METHODS)],
    ));
    cases.push(checked(
        "h15_property_roundtrip_allow",
        "library-core",
        "roundtrip_property",
        "Allow",
        "RoundtripProperty",
        vec![
            ("src/lib.rs", H15_CODEC_FNS),
            ("tests/roundtrip.rs", H15_PROPERTY),
        ],
    ));
    cases.push(checked(
        "h20_doc_example_allow",
        "library-core",
        "pub_contract_doc_example",
        "Allow",
        "DocExampleOrSkip",
        vec![("src/lib.rs", H20_EXAMPLE)],
    ));
    cases.push(checked(
        "h20_skip_marker_allow",
        "library-core",
        "pub_contract_doc_example",
        "Allow",
        "DocExampleOrSkip",
        vec![("src/lib.rs", H20_SKIP)],
    ));
    let mut h20_ack = checked(
        "h20_missing_doc_ack",
        "library-core",
        "pub_contract_doc_example",
        "Ack",
        "DocMissing",
        vec![("src/lib.rs", LIB_PLAIN)],
    );
    h20_ack.read_contains = Some("src/lib.rs:1");
    cases.push(h20_ack);
    let mut binary = checked(
        "h20_binary_no_lib_allow",
        "binary-cli",
        "pub_contract_doc_example",
        "Allow",
        "DocExampleOrSkip",
        vec![("src/main.rs", "fn main() {}\n")],
    );
    binary.remove_lib = true;
    cases.push(binary);
    cases.push(checked(
        "h11_documented_type_allow",
        "library-core",
        "contract_lives_near_its_owner",
        "Allow",
        "ContractNear",
        vec![("src/lib.rs", H11_DOCUMENTED)],
    ));
    cases.push(checked(
        "h11_adjacent_schema_allow",
        "library-core",
        "contract_lives_near_its_owner",
        "Allow",
        "ContractNear",
        vec![
            ("src/lib.rs", H11_UNDOCUMENTED),
            ("schema/frame.json", "{}\n"),
        ],
    ));
    cases.push(checked(
        "h11_adjacent_docs_allow",
        "library-core",
        "contract_lives_near_its_owner",
        "Allow",
        "ContractNear",
        vec![("src/lib.rs", H11_UNDOCUMENTED), ("docs/api.md", "# API\n")],
    ));
    let mut h11_bad = checked(
        "h11_undocumented_type_refuse",
        "library-core",
        "contract_lives_near_its_owner",
        "Refuse",
        "ContractFar",
        vec![("src/lib.rs", H11_UNDOCUMENTED)],
    );
    h11_bad.read_contains = Some("src/lib.rs:1");
    cases.push(h11_bad);
    cases.push(checked(
        "h11_public_fn_only_allow",
        "library-core",
        "contract_lives_near_its_owner",
        "Allow",
        "ContractNear",
        vec![("src/lib.rs", LIB_PLAIN)],
    ));
    cases.push(checked(
        "h12_field_read_allow",
        "library-core",
        "no_write_only_state",
        "Allow",
        "FieldRead",
        vec![("src/lib.rs", H12_READ)],
    ));
    cases.push(checked(
        "h12_consumer_derive_allow",
        "library-core",
        "no_write_only_state",
        "Allow",
        "FieldRead",
        vec![("src/lib.rs", H12_DERIVED)],
    ));
    cases.push(checked(
        "h12_public_field_allow",
        "library-core",
        "no_write_only_state",
        "Allow",
        "FieldRead",
        vec![("src/lib.rs", H12_PUBLIC)],
    ));
    let mut h12_ack = checked(
        "h12_write_only_ack",
        "library-core",
        "no_write_only_state",
        "Ack",
        "WriteOnlyField",
        vec![("src/lib.rs", H12_WRITE_ONLY)],
    );
    h12_ack.read_contains = Some("src/lib.rs:2");
    cases.push(h12_ack);
    cases.push(checked(
        "h17_plain_equality_allow",
        "library-core",
        "constant_time_tag_cmp",
        "Allow",
        "TagConstantTime",
        vec![("src/lib.rs", H17_PLAIN)],
    ));
    cases.push(checked(
        "h17_constant_time_helper_allow",
        "library-core",
        "constant_time_tag_cmp",
        "Allow",
        "TagConstantTime",
        vec![("src/lib.rs", H17_CT_EQ)],
    ));
    let mut h17_tag = checked(
        "h17_tag_equality_refuse",
        "library-core",
        "constant_time_tag_cmp",
        "Refuse",
        "TagEqCmp",
        vec![("src/lib.rs", H17_TAG_EQ)],
    );
    h17_tag.read_contains = Some("src/lib.rs:2");
    cases.push(h17_tag);
    let mut h17_field = checked(
        "h17_auth_tag_field_refuse",
        "library-core",
        "constant_time_tag_cmp",
        "Refuse",
        "TagEqCmp",
        vec![("src/lib.rs", H17_FIELD)],
    );
    h17_field.read_contains = Some("src/lib.rs:3");
    cases.push(h17_field);
    cases.push(checked(
        "h17_test_tag_equality_allow",
        "library-core",
        "constant_time_tag_cmp",
        "Allow",
        "TagConstantTime",
        vec![("src/lib.rs", LIB_PLAIN), ("tests/tag.rs", H17_TEST_ONLY)],
    ));
    cases.push(checked(
        "h19_zeroize_local_allow",
        "library-core",
        "zeroize_confidential_buffers",
        "Allow",
        "BufferZeroized",
        vec![("src/lib.rs", H19_ZERO_LOCAL)],
    ));
    cases.push(checked(
        "h19_zeroizing_type_allow",
        "library-core",
        "zeroize_confidential_buffers",
        "Allow",
        "BufferZeroized",
        vec![("src/lib.rs", H19_ZERO_TYPE)],
    ));
    let mut h19_bad = checked(
        "h19_plain_confidential_refuse",
        "library-core",
        "zeroize_confidential_buffers",
        "Refuse",
        "BufferPlain",
        vec![("src/lib.rs", H19_PLAIN)],
    );
    h19_bad.read_contains = Some("src/lib.rs:2");
    cases.push(h19_bad);
    cases.push(checked(
        "h19_generic_token_allow",
        "library-core",
        "zeroize_confidential_buffers",
        "Allow",
        "BufferZeroized",
        vec![("src/lib.rs", H19_TOKEN)],
    ));
    cases.push(checked(
        "h48_no_cfg_targets_allow",
        "library-core",
        "every_cfg_target_has_a_lane",
        "Allow",
        "EveryTargetLane",
        vec![("src/lib.rs", LIB_PLAIN)],
    ));
    cases.push(checked(
        "h48_unix_with_both_lanes_allow",
        "library-core",
        "every_cfg_target_has_a_lane",
        "Allow",
        "EveryTargetLane",
        vec![
            ("src/lib.rs", H48_UNIX),
            (".github/workflows/macos.yml", MACOS_WORKFLOW),
        ],
    ));
    let mut h48_unix_bad = checked(
        "h48_unix_missing_macos_refuse",
        "library-core",
        "every_cfg_target_has_a_lane",
        "Refuse",
        "LinuxOnlyCfg",
        vec![("src/lib.rs", H48_UNIX)],
    );
    h48_unix_bad.read_contains = Some("rust-tops.yml");
    cases.push(h48_unix_bad);
    cases.push(checked(
        "h48_windows_lane_allow",
        "library-core",
        "every_cfg_target_has_a_lane",
        "Allow",
        "EveryTargetLane",
        vec![
            ("src/lib.rs", H48_WINDOWS),
            (".github/workflows/windows.yml", WINDOWS_WORKFLOW),
        ],
    ));
    let mut h48_windows_bad = checked(
        "h48_windows_missing_lane_refuse",
        "library-core",
        "every_cfg_target_has_a_lane",
        "Refuse",
        "LinuxOnlyCfg",
        vec![("src/lib.rs", H48_WINDOWS)],
    );
    h48_windows_bad.read_contains = Some("rust-tops.yml");
    cases.push(h48_windows_bad);
    cases.push(checked(
        "h48_not_and_test_cfg_allow",
        "library-core",
        "every_cfg_target_has_a_lane",
        "Allow",
        "EveryTargetLane",
        vec![("src/lib.rs", H48_NOT_TEST)],
    ));
    let mut q10_absent = not_evaluated(
        "h48_q10_absent_workflow_not_evaluated",
        "library-core",
        "every_cfg_target_has_a_lane",
        vec![("src/lib.rs", H48_UNIX)],
    );
    q10_absent.remove_workflows = true;
    cases.push(q10_absent);
    let mut q10_gitlab = not_evaluated(
        "h48_q10_non_gha_not_evaluated",
        "library-core",
        "every_cfg_target_has_a_lane",
        vec![("src/lib.rs", H48_UNIX)],
    );
    q10_gitlab.remove_workflows = true;
    q10_gitlab.gitlab = true;
    cases.push(q10_gitlab);
    cases
}

#[expect(
    clippy::too_many_lines,
    reason = "one fixture runner applies setup, gate and row assertions"
)]
fn check_case(case: &Case) {
    let fixture = Fixture::new(case.name, case.class);
    edit_yaml(&fixture, |doc| {
        if let Some(version) = doc.pointer_mut("/protocol/version") {
            *version = json!("2.0.0");
        }
    });
    adopt(&fixture);
    if case.remove_lib {
        fs::remove_file(fixture.repo.join("src/lib.rs")).expect("remove lib");
    }
    if case.remove_workflows {
        fs::remove_dir_all(fixture.repo.join(".github")).expect("remove workflows");
    }
    if case.gitlab {
        write_file(&fixture, ".gitlab-ci.yml", "stages: [test]\n");
    }
    for (rel, text) in &case.files {
        write_file(&fixture, rel, text);
    }
    let (_, text) = run_gate(&fixture, &["--only".into(), "laws".into()]);
    let parsed = cases(&fixture);
    let row = law(&parsed, case.law);
    assert_eq!(
        row.get("status").and_then(Value::as_str),
        Some(case.status),
        "{}: {row}\n{text}",
        case.name
    );
    assert_eq!(
        row.get("verdict").and_then(Value::as_str),
        case.verdict,
        "{}: {row}\n{text}",
        case.name
    );
    assert_eq!(
        row.get("case").and_then(Value::as_str),
        case.expected_case,
        "{}: {row}\n{text}",
        case.name
    );
    if let Some(needle) = case.read_contains {
        let read = row.get("read").map(Value::to_string).unwrap_or_default();
        assert!(read.contains(needle), "{}: {row}\n{text}", case.name);
    }
    if let Some(code) = case.reason_code {
        assert_eq!(
            row.get("reason_code").and_then(Value::as_str),
            Some(code),
            "{}: {row}\n{text}",
            case.name
        );
    }
}

#[test]
fn source_reader_fixtures_cover_all_ten_laws() {
    let cases = source_cases();
    assert!(cases.len() >= 30, "{} fixtures", cases.len());
    let min = |law_name: &str| cases.iter().filter(|case| case.law == law_name).count();
    for law_name in [
        "no_source_text_assertions",
        "no_unowned_hardening_todo",
        "contract_lives_near_its_owner",
        "no_write_only_state",
        "fuzz_untrusted_ingress",
        "roundtrip_property",
        "constant_time_tag_cmp",
        "zeroize_confidential_buffers",
        "pub_contract_doc_example",
        "every_cfg_target_has_a_lane",
    ] {
        assert!(min(law_name) >= 3, "{law_name}");
    }
}

#[test]
fn joint_reader_tables_cover_all_25_implemented_laws() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let names = fs::read_to_string(root.join("laws/NAMES")).expect("NAMES");
    let mut implemented = Vec::new();
    for (index, name) in names.lines().enumerate() {
        let toml = root.join(format!("laws/H-{:02}.toml", index + 1));
        let text = fs::read_to_string(&toml).expect("law toml");
        if !text.contains("reader = \"none\"") {
            implemented.push(name.to_string());
        }
    }
    assert_eq!(implemented.len(), 25);
    let source: Vec<&str> = source_cases().iter().map(|case| case.law).collect();
    let legacy_src = include_str!("laws_readers.rs");
    for name in implemented {
        let covered =
            source.contains(&name.as_str()) || legacy_src.contains(&format!("\"{name}\""));
        assert!(covered, "reader law without fixture: {name}");
    }
}

fn run_range(start: usize) {
    let cases = source_cases();
    if let Some(case) = cases.get(start) {
        check_case(case);
    }
}

macro_rules! source_chunks {
    ($($name:ident = $start:expr),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                run_range($start);
            }
        )*
    };
}

source_chunks! {
    source_reader_fixtures_1 = 0,
    source_reader_fixtures_2 = 1,
    source_reader_fixtures_3 = 2,
    source_reader_fixtures_4 = 3,
    source_reader_fixtures_5 = 4,
    source_reader_fixtures_6 = 5,
    source_reader_fixtures_7 = 6,
    source_reader_fixtures_8 = 7,
    source_reader_fixtures_9 = 8,
    source_reader_fixtures_10 = 9,
    source_reader_fixtures_11 = 10,
    source_reader_fixtures_12 = 11,
    source_reader_fixtures_13 = 12,
    source_reader_fixtures_14 = 13,
    source_reader_fixtures_15 = 14,
    source_reader_fixtures_16 = 15,
    source_reader_fixtures_17 = 16,
    source_reader_fixtures_18 = 17,
    source_reader_fixtures_19 = 18,
    source_reader_fixtures_20 = 19,
    source_reader_fixtures_21 = 20,
    source_reader_fixtures_22 = 21,
    source_reader_fixtures_23 = 22,
    source_reader_fixtures_24 = 23,
    source_reader_fixtures_25 = 24,
    source_reader_fixtures_26 = 25,
    source_reader_fixtures_27 = 26,
    source_reader_fixtures_28 = 27,
    source_reader_fixtures_29 = 28,
    source_reader_fixtures_30 = 29,
    source_reader_fixtures_31 = 30,
    source_reader_fixtures_32 = 31,
    source_reader_fixtures_33 = 32,
    source_reader_fixtures_34 = 33,
    source_reader_fixtures_35 = 34,
    source_reader_fixtures_36 = 35,
    source_reader_fixtures_37 = 36,
    source_reader_fixtures_38 = 37,
    source_reader_fixtures_39 = 38,
    source_reader_fixtures_40 = 39,
    source_reader_fixtures_41 = 40,
    source_reader_fixtures_42 = 41,
    source_reader_fixtures_43 = 42,
    source_reader_fixtures_44 = 43,
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one parse-error fixture asserts all ten source readers"
)]
fn parse_error_is_not_evaluated_for_every_source_law() {
    let fixture = Fixture::new("parse-error", "library-core");
    edit_yaml(&fixture, |doc| {
        if let Some(version) = doc.pointer_mut("/protocol/version") {
            *version = json!("2.0.0");
        }
    });
    adopt(&fixture);
    write_file(&fixture, "src/lib.rs", "pub fn broken( {\n");
    let (_, text) = run_gate(&fixture, &["--only".into(), "laws".into()]);
    let parsed = cases(&fixture);
    for law_name in [
        "no_source_text_assertions",
        "no_unowned_hardening_todo",
        "contract_lives_near_its_owner",
        "no_write_only_state",
        "fuzz_untrusted_ingress",
        "roundtrip_property",
        "constant_time_tag_cmp",
        "zeroize_confidential_buffers",
        "pub_contract_doc_example",
        "every_cfg_target_has_a_lane",
    ] {
        let row = law(&parsed, law_name);
        assert_eq!(
            row.get("status").and_then(Value::as_str),
            Some("not-evaluated"),
            "{law_name}: {row}\n{text}"
        );
        assert_eq!(row.get("verdict"), Some(&Value::Null), "{law_name}");
        assert_eq!(row.get("case"), Some(&Value::Null), "{law_name}");
        assert_eq!(
            row.get("reason_code").and_then(Value::as_str),
            Some("source_unparseable"),
            "{law_name}"
        );
        let reason = row.get("reason").and_then(Value::as_str).unwrap_or("");
        assert!(
            reason.contains("source_unparseable: src/lib.rs:"),
            "{law_name}: {reason}"
        );
    }
}

#[test]
fn empty_source_is_not_evaluated_for_every_source_law() {
    let fixture = Fixture::new("empty-source", "library-core");
    edit_yaml(&fixture, |doc| {
        if let Some(version) = doc.pointer_mut("/protocol/version") {
            *version = json!("2.0.0");
        }
    });
    adopt(&fixture);
    fs::remove_dir_all(fixture.repo.join("src")).expect("remove src");
    let (_, text) = run_gate(&fixture, &["--only".into(), "laws".into()]);
    let parsed = cases(&fixture);
    for law_name in [
        "no_source_text_assertions",
        "no_unowned_hardening_todo",
        "contract_lives_near_its_owner",
        "no_write_only_state",
        "fuzz_untrusted_ingress",
        "roundtrip_property",
        "constant_time_tag_cmp",
        "zeroize_confidential_buffers",
        "pub_contract_doc_example",
        "every_cfg_target_has_a_lane",
    ] {
        let row = law(&parsed, law_name);
        assert_eq!(
            row.get("status").and_then(Value::as_str),
            Some("not-evaluated"),
            "{law_name}: {row}\n{text}"
        );
        assert_eq!(
            row.get("reason"),
            Some(&json!("no Rust source in crate scope"))
        );
        assert_eq!(row.get("reason_code"), Some(&json!("run_dependent")));
    }
}
