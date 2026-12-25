//! Deep Tier 3–4 gate runners: Miri, fuzz, Callgrind, Kani, and `[notes]
//! nightly`. Cargo and its plugins are stubs that log their argv.
#[path = "support/lints.rs"]
mod lints;
mod support;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
pub(crate) use support::scratch;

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
  "fuzz --version") echo "cargo-fuzz 0.13.2"; exit 0 ;;
  "kani --version") echo "Kani Rust Verifier 0.68.0 (cargo plugin)"; exit 0 ;;
  "clippy --version") echo "clippy 0.1.99 (stub)"; exit 0 ;;
  "fmt --version") echo "rustfmt 1.10.0-stable (stub)"; exit 0 ;;
esac
if [ "$1" = metadata ]; then
  manifest=
  prev=
  for arg in "$@"; do
    if [ "$prev" = "--manifest-path" ]; then manifest=$arg; fi
    prev=$arg
  done
  here=$(dirname "$manifest")
  printf '{"packages":[{"name":"fixture","manifest_path":"%s/Cargo.toml"}],"target_directory":"%s/target","workspace_root":"%s"}' "$here" "$here" "$here"
  exit 0
fi
case "$1" in
  +nightly*)
    if [ "$2 $3" = "miri --version" ]; then
      [ -f "$MARKERS/miri-probe-fail" ] && exit 101
      if [ -f "$MARKERS/miri-probe-mismatch" ]; then echo "stable 1.0"; exit 0; fi
      echo "miri 0.1.0 (stub)"; exit 0
    fi
    if [ "$2 $3" = "fuzz --version" ]; then
      [ -f "$MARKERS/nightly-fail" ] && exit 101
      echo "cargo-fuzz 0.13.2 (stub)"; exit 0
    fi
    if [ "$2 $3" = "miri test" ]; then
      [ -f "$MARKERS/miri-test-fail" ] && exit 1
      exit 0
    fi
    if [ "$2 $3" = "fuzz run" ]; then
      [ -f "$MARKERS/fuzz-run-fail" ] && exit 1
      exit 0
    fi
    ;;
  kani) exit 0 ;;
  bench) exit 0 ;;
esac
exit 0
"#;

const PLUGINS: [&str; 7] = [
    "cargo-deny",
    "cargo-nextest",
    "cargo-llvm-cov",
    "cargo-crap",
    "cargo-mutants",
    "cargo-kani",
    "cargo-fuzz",
];

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
    home: PathBuf,
    markers: PathBuf,
    _scratch: support::scratch::Scratch,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
    }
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

#[expect(
    clippy::too_many_lines,
    reason = "one test fixture writes the init repo, baseline and cargo/plugin stubs"
)]
fn fixture(name: &str) -> Fixture {
    let scratch =
        support::scratch::Scratch::temp(&format!("cargo-tops-deep-{name}")).expect("scratch");
    let root = scratch.0.clone();
    let fixture = Fixture {
        repo: root.join("repo"),
        bin: root.join("bin"),
        home: root.join("home"),
        markers: root.join("markers"),
        root,
        _scratch: scratch,
    };
    for dir in [&fixture.bin, &fixture.home, &fixture.markers] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args([
            "init",
            "--class",
            "library-core",
            "--name",
            "fixture",
            "--path",
        ])
        .arg(&fixture.repo)
        .output()
        .expect("spawn init");
    assert!(init.status.success(), "init failed");
    fs::write(
        fixture.repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(
        fixture.repo.join("rust-tops-baseline.json"),
        "{\n  \"version\": 2,\n  \"crate\": \"fixture\",\n  \"functions\": {}\n}\n",
    )
    .expect("baseline");
    stub(&fixture.bin, "cargo", CARGO_STUB);
    support::stub_rustc(&fixture.bin);
    for plugin in PLUGINS {
        stub(&fixture.bin, plugin, "#!/bin/sh\nexit 0\n");
    }
    fixture
}

fn edit(fixture: &Fixture, change: impl FnOnce(&mut Value)) {
    let path = fixture.repo.join("rust-tops.yaml");
    let mut doc: Value =
        serde_saphyr::from_str(&fs::read_to_string(&path).expect("read")).expect("yaml");
    change(&mut doc);
    fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write yaml");
}

fn enable_only(fixture: &Fixture, keep: &[&str]) {
    edit(fixture, |doc| {
        let layers = doc
            .pointer_mut("/layers")
            .and_then(Value::as_array_mut)
            .expect("layers");
        for layer in layers {
            let id = layer
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let required = matches!(id.as_str(), "property" | "security-advisory");
            layer.as_object_mut().expect("layer").insert(
                "enabled".into(),
                Value::Bool(required || keep.contains(&id.as_str())),
            );
        }
    });
}

fn set_gate(fixture: &Fixture, gate: &str, key: &str, value: Value) {
    edit(fixture, |doc| {
        let gates = doc
            .pointer_mut("/gates")
            .and_then(Value::as_object_mut)
            .expect("gates");
        let entry = gates
            .entry(gate.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("gate");
        entry.insert(key.to_string(), value);
    });
}

fn marker(fixture: &Fixture, name: &str) {
    fs::write(fixture.markers.join(name), "").expect("marker");
}

fn edit_lock(fixture: &Fixture, change: impl FnOnce(String) -> String) {
    let path = fixture.repo.join("rust-tops.lock");
    let text = fs::read_to_string(&path).expect("read lock");
    fs::write(&path, change(text)).expect("write lock");
}

fn path(fixture: &Fixture) -> std::ffi::OsString {
    std::env::join_paths([
        fixture.bin.clone(),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ])
    .expect("PATH")
}

fn gate(fixture: &Fixture, args: &[&str]) -> (Output, String) {
    gate_with_path(fixture, args, &path(fixture))
}

fn gate_with_path(
    fixture: &Fixture,
    args: &[&str],
    path_env: &std::ffi::OsStr,
) -> (Output, String) {
    lints::write_strict_table(&fixture.repo);
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["gate", "--path"])
        .arg(&fixture.repo)
        .args(args)
        .env("PATH", path_env)
        .env("HOME", &fixture.home)
        .env("CARGO_STUB_LOG", fixture.root.join("cargo.log"))
        .env("MARKERS", &fixture.markers)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CI")
        .output()
        .expect("spawn cargo-tops gate");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out, text)
}

fn report(fixture: &Fixture) -> Value {
    let raw =
        fs::read_to_string(fixture.repo.join("target/rust-tops/report.json")).expect("report.json");
    serde_json::from_str(&raw).expect("json")
}

fn row(fixture: &Fixture, layer: &str) -> Value {
    report(fixture)
        .pointer("/layers")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("id").and_then(Value::as_str) == Some(layer))
                .cloned()
        })
        .expect("layer row")
}

fn verdict(fixture: &Fixture, layer: &str) -> String {
    row(fixture, layer)
        .get("verdict")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn detail(fixture: &Fixture, layer: &str) -> String {
    row(fixture, layer)
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn cargo_log(fixture: &Fixture) -> String {
    fs::read_to_string(fixture.root.join("cargo.log")).unwrap_or_default()
}

fn write_fuzz(fixture: &Fixture, targets: &[&str]) {
    fs::create_dir_all(fixture.repo.join("fuzz/fuzz_targets")).expect("fuzz dir");
    fs::write(
        fixture.repo.join("fuzz/Cargo.toml"),
        "[package]\nname = \"fixture-fuzz\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )
    .expect("manifest");
    for target in targets {
        fs::write(
            fixture.repo.join(format!("fuzz/fuzz_targets/{target}.rs")),
            "fuzz_target!(|data: &[u8]| { let _ = data; });\n",
        )
        .expect("target");
    }
}

fn write_kani(fixture: &Fixture, body: &str) {
    fs::create_dir_all(fixture.repo.join("src")).expect("src");
    fs::write(fixture.repo.join("src/kani_proofs.rs"), body).expect("proof");
}

#[test]
fn miri_runs_preflight_then_the_lib_test_command() {
    let fixture = fixture("miri-pass");
    enable_only(&fixture, &["miri"]);
    let (out, text) = gate(&fixture, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(verdict(&fixture, "miri"), "pass");
    let log = cargo_log(&fixture);
    assert!(
        log.lines()
            .any(|line| line == "+nightly-2026-11-16 miri --version"),
        "{log}"
    );
    assert!(
        log.lines()
            .any(|line| line == "+nightly-2026-11-16 miri test --lib --workspace --all-features"),
        "{log}"
    );
}

#[test]
fn miri_missing_and_mismatched_probes_are_environment_failures() {
    let missing = fixture("miri-missing");
    enable_only(&missing, &["miri"]);
    marker(&missing, "miri-probe-fail");
    let (out, text) = gate(&missing, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_eq!(verdict(&missing, "miri"), "tool-missing");
    assert!(text.contains("miri --version"), "{text}");

    let mismatch = fixture("miri-mismatch");
    enable_only(&mismatch, &["miri"]);
    marker(&mismatch, "miri-probe-mismatch");
    let (out, text) = gate(&mismatch, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_eq!(verdict(&mismatch, "miri"), "tool-mismatch");
    assert!(text.contains("expected a line starting with"), "{text}");
}

#[test]
fn miri_test_failure_fails_the_layer() {
    let fixture = fixture("miri-fail");
    enable_only(&fixture, &["miri"]);
    marker(&fixture, "miri-test-fail");
    let (out, text) = gate(&fixture, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(verdict(&fixture, "miri"), "fail");
}

#[test]
fn fuzz_refuses_missing_symlinked_manifest_and_empty_targets() {
    let missing = fixture("fuzz-missing");
    enable_only(&missing, &["fuzz"]);
    let (out, text) = gate(&missing, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(verdict(&missing, "fuzz"), "fail");
    let said = detail(&missing, "fuzz");
    assert!(said.contains("fuzz/Cargo.toml"), "{said}");

    let link = fixture("fuzz-symlink");
    enable_only(&link, &["fuzz"]);
    fs::create_dir_all(link.repo.join("fuzz/fuzz_targets")).expect("fuzz dir");
    let outside = link.root.join("outside-Cargo.toml");
    fs::write(&outside, "[package]\nname = \"x\"\nversion = \"0.0.0\"\n").expect("outside");
    std::os::unix::fs::symlink(&outside, link.repo.join("fuzz/Cargo.toml")).expect("symlink");
    fs::write(link.repo.join("fuzz/fuzz_targets/a.rs"), "fn main() {}\n").expect("target");
    let (out, text) = gate(&link, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(verdict(&link, "fuzz"), "fail");
    let said = detail(&link, "fuzz");
    assert!(
        said.contains("symlink") || said.contains("fuzz/Cargo.toml"),
        "{said}"
    );

    let empty = fixture("fuzz-empty");
    enable_only(&empty, &["fuzz"]);
    write_fuzz(&empty, &[]);
    let (out, text) = gate(&empty, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(verdict(&empty, "fuzz"), "fail");
    let said = detail(&empty, "fuzz");
    assert!(said.contains("no fuzz targets"), "{said}");
}

#[test]
fn fuzz_rejects_unsupported_engines_with_exit_two() {
    for engine in ["afl", "honggfuzz"] {
        let fixture = fixture(&format!("fuzz-engine-{engine}"));
        enable_only(&fixture, &["fuzz"]);
        write_fuzz(&fixture, &["a"]);
        set_gate(&fixture, "fuzz", "engine", json!(engine));
        let (out, text) = gate(&fixture, &["--max-tier", "3"]);
        assert_eq!(out.status.code(), Some(2), "{text}");
        assert!(
            text.contains("gates.fuzz.engine") && text.contains(engine),
            "{text}"
        );
        assert!(!text.contains("fuzz run"), "{text}");
    }
}

#[test]
fn fuzz_engine_is_not_checked_when_fuzz_is_not_selected() {
    let fixture = fixture("fuzz-engine-off");
    enable_only(&fixture, &["miri"]);
    set_gate(&fixture, "fuzz", "engine", json!("afl"));
    let (out, text) = gate(&fixture, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(verdict(&fixture, "miri"), "pass");
}

#[test]
fn fuzz_runs_sorted_deduped_targets_with_the_smoke_seconds() {
    let fixture = fixture("fuzz-targets");
    enable_only(&fixture, &["fuzz"]);
    write_fuzz(&fixture, &["zeta", "alpha", "beta"]);
    fs::write(
        fixture.repo.join("fuzz/fuzz_targets/notes.txt"),
        "not a target\n",
    )
    .expect("non-rs target");
    set_gate(&fixture, "fuzz", "pr_smoke_seconds", json!(7));
    let (out, text) = gate(&fixture, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(verdict(&fixture, "fuzz"), "pass");
    let log = cargo_log(&fixture);
    let runs: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("fuzz run "))
        .collect();
    assert_eq!(
        runs,
        [
            "+nightly-2026-11-16 fuzz run alpha -- -max_total_time=7",
            "+nightly-2026-11-16 fuzz run beta -- -max_total_time=7",
            "+nightly-2026-11-16 fuzz run zeta -- -max_total_time=7",
        ],
        "{log}"
    );
}

#[test]
fn fuzz_missing_tool_or_nightly_toolchain_exits_three() {
    let missing_tool = fixture("fuzz-no-tool");
    enable_only(&missing_tool, &["fuzz"]);
    write_fuzz(&missing_tool, &["a"]);
    fs::remove_file(missing_tool.bin.join("cargo-fuzz")).expect("remove stub");
    let (out, text) = gate(&missing_tool, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_eq!(verdict(&missing_tool, "fuzz"), "tool-missing");
    assert!(text.contains("cargo-fuzz"), "{text}");

    let missing_nightly = fixture("fuzz-no-nightly");
    enable_only(&missing_nightly, &["fuzz"]);
    write_fuzz(&missing_nightly, &["a"]);
    marker(&missing_nightly, "nightly-fail");
    let (out, text) = gate(&missing_nightly, &["--max-tier", "3"]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_eq!(verdict(&missing_nightly, "fuzz"), "tool-missing");
    assert!(text.contains("fuzz --version"), "{text}");
}

#[test]
fn formal_kani_requires_a_proof_harness_and_passes_the_unwind_bound() {
    let empty = fixture("kani-empty");
    enable_only(&empty, &["formal-kani"]);
    let (out, text) = gate(&empty, &["--max-tier", "4"]);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert_eq!(verdict(&empty, "formal-kani"), "fail");
    let said = detail(&empty, "formal-kani");
    assert!(said.contains("#[kani::proof]"), "{said}");
    assert!(
        !cargo_log(&empty).contains("kani "),
        "{}",
        cargo_log(&empty)
    );

    let custom = fixture("kani-unwind");
    enable_only(&custom, &["formal-kani"]);
    write_kani(&custom, "#[kani::proof]\nfn proof() {}\n");
    set_gate(&custom, "formal", "unwind_bound_default", json!(12));
    let (out, text) = gate(&custom, &["--max-tier", "4"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(verdict(&custom, "formal-kani"), "pass");
    assert!(
        cargo_log(&custom)
            .lines()
            .any(|line| line == "kani -p fixture --default-unwind 12"),
        "{}",
        cargo_log(&custom)
    );
}

#[test]
fn exemplar_formal_kani_plans_parser_codec_with_unwind_12() {
    let fixture = fixture("exemplar-kani");
    fs::write(
        fixture.repo.join("rust-tops.yaml"),
        include_str!("../../../examples/parser-codec/rust-tops.yaml"),
    )
    .expect("exemplar config");
    fs::create_dir_all(fixture.repo.join("src")).expect("src");
    for (name, body) in [
        (
            "src/lib.rs",
            include_str!("../../../examples/parser-codec/src/lib.rs"),
        ),
        (
            "src/varint.rs",
            include_str!("../../../examples/parser-codec/src/varint.rs"),
        ),
        (
            "src/kani_proofs.rs",
            include_str!("../../../examples/parser-codec/src/kani_proofs.rs"),
        ),
    ] {
        fs::write(fixture.repo.join(name), body).expect("exemplar source");
    }
    let (out, text) = gate(
        &fixture,
        &["--max-tier", "4", "--only", "formal-kani", "--dry-run"],
    );
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains("cargo kani -p parser-codec --default-unwind 12"),
        "{text}"
    );
    assert!(!text.contains("kani --workspace"), "{text}");
}

#[test]
fn formal_kani_fails_without_cargo_kani_in_range() {
    let fixture = fixture("kani-missing");
    enable_only(&fixture, &["formal-kani"]);
    write_kani(&fixture, "#[kani::proof]\nfn proof() {}\n");
    fs::remove_file(fixture.bin.join("cargo-kani")).expect("remove stub");
    let (out, text) = gate(&fixture, &["--max-tier", "4"]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_eq!(verdict(&fixture, "formal-kani"), "tool-missing");
    assert!(text.contains("cargo-kani"), "{text}");
}

#[cfg(not(target_os = "linux"))]
#[test]
fn bench_callgrind_is_a_missing_tool_on_non_linux() {
    let fixture = fixture("callgrind-macos");
    enable_only(&fixture, &["bench-callgrind"]);
    let (out, text) = gate(&fixture, &["--max-tier", "4"]);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_eq!(verdict(&fixture, "bench-callgrind"), "tool-missing");
    let said = detail(&fixture, "bench-callgrind");
    assert!(
        said.contains("Linux") && said.contains("valgrind"),
        "{said}"
    );
    assert!(
        said.contains("apt-get") || said.contains("install"),
        "{said}"
    );
}

#[cfg(target_os = "linux")]
fn path_without_valgrind(fixture: &Fixture) -> std::ffi::OsString {
    for tool in ["sh", "git", "dirname", "env"] {
        if let Some(real) = ["/usr/bin", "/bin"]
            .into_iter()
            .map(|dir| Path::new(dir).join(tool))
            .find(|p| p.is_file())
        {
            let link = fixture.bin.join(tool);
            if !link.exists() {
                std::os::unix::fs::symlink(real, link).expect("symlink system tool");
            }
        }
    }
    fixture.bin.clone().into_os_string()
}

#[cfg(target_os = "linux")]
#[test]
fn bench_callgrind_needs_valgrind_on_linux_and_runs_the_hot_bench() {
    let missing = fixture("callgrind-missing");
    enable_only(&missing, &["bench-callgrind"]);
    let isolated = path_without_valgrind(&missing);
    let (out, text) = gate_with_path(&missing, &["--max-tier", "4"], &isolated);
    assert_eq!(out.status.code(), Some(3), "{text}");
    assert_eq!(verdict(&missing, "bench-callgrind"), "tool-missing");
    assert!(text.contains("valgrind"), "{text}");

    let pass = fixture("callgrind-pass");
    enable_only(&pass, &["bench-callgrind"]);
    stub(&pass.bin, "valgrind", "#!/bin/sh\necho 'valgrind-3.22.0'\n");
    let (out, text) = gate(&pass, &["--max-tier", "4"]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(verdict(&pass, "bench-callgrind"), "pass");
    assert!(
        cargo_log(&pass)
            .lines()
            .any(|line| line == "bench --workspace --bench hot"),
        "{}",
        cargo_log(&pass)
    );
}

#[test]
fn nightly_missing_or_bare_is_a_config_error_only_in_range() {
    for (layer, tier) in [("miri", "3"), ("fuzz", "3")] {
        let missing_fix = fixture(&format!("nightly-missing-{layer}"));
        enable_only(&missing_fix, &[layer]);
        edit_lock(&missing_fix, |text| {
            let mut kept = text
                .lines()
                .filter(|line| !line.trim_start().starts_with("nightly ="))
                .collect::<Vec<_>>()
                .join("\n");
            kept.push('\n');
            kept
        });
        let (out, text) = gate(&missing_fix, &["--max-tier", tier]);
        assert_eq!(out.status.code(), Some(2), "{layer}: {text}");
        assert!(text.contains("[notes] nightly"), "{layer}: {text}");
        assert!(text.contains("nightly-YYYY-MM-DD"), "{layer}: {text}");

        let bare = fixture(&format!("nightly-bare-{layer}"));
        enable_only(&bare, &[layer]);
        edit_lock(&bare, |text| {
            text.replace("nightly = \"nightly-2026-11-16\"", "nightly = \"nightly\"")
        });
        let (out, text) = gate(&bare, &["--max-tier", tier]);
        assert_eq!(out.status.code(), Some(2), "{layer}: {text}");
        assert!(
            text.contains("[notes] nightly = \"nightly\""),
            "{layer}: {text}"
        );
        assert!(text.contains("dated nightly"), "{layer}: {text}");
    }
}

#[test]
fn missing_nightly_is_ignored_at_tier_one() {
    for layer in ["miri", "fuzz"] {
        let tier_one = fixture(&format!("nightly-tier1-{layer}"));
        enable_only(&tier_one, &[layer]);
        edit_lock(&tier_one, |text| {
            let mut kept = text
                .lines()
                .filter(|line| !line.trim_start().starts_with("nightly ="))
                .collect::<Vec<_>>()
                .join("\n");
            kept.push('\n');
            kept
        });
        let (out, text) = gate(&tier_one, &[]);
        assert_eq!(out.status.code(), Some(0), "{layer}: {text}");
    }
}
