//! `cargo tops init` file bytes and stdout, recorded from main `968c390`.
//! Re-recorded for protocol 1.1.0 / package 0.2.0: the `laws` layer and
//! version in `rust-tops.yaml`, `rust-toolchain.toml`, and the per-class
//! workflow (drop-in floor plus the jobs §4 requires).
//! Re-recorded for the drop-in pack: `laws` off (D3) and the drop-in
//! `tops-gate` job.
//! Re-recorded for protocol 1.2.0 / package 0.4.0: `RUST-TOPS.md`, the
//! adoption record filled per class, the `protocol.version` and the
//! cargo-tops install pin.
//! Re-recorded for protocol 1.4.0 / package 0.5.0: `RUST-TOPS.md` spec tag
//! and `cargo-tops` install pin updated to `v0.5.0` / `0.5.0`.
//! Re-recorded for protocol 1.6.0: `protocol.version`, the adoption record, the
//! agent file's title and the lock's `notes.schema` moved to `1.6.0`.
//! Re-recorded for protocol 1.7.0: `protocol.version`, the adoption record,
//! the agent file's title, `.cargo/mutants.toml` (`test_tool`) and the lock's
//! `notes.schema` moved to `1.7.0`.
//! Re-recorded for protocol 1.8.0: `protocol.version`, the adoption record,
//! the agent file's title and the lock's `notes.schema` moved to `1.8.0`.
//! Re-recorded for protocol 1.9.0: `protocol.version`, the adoption record,
//! the agent file's title and the lock's `notes.schema` moved to `1.9.0`.
//!
//! Re-recorded for protocol 1.10.0: `protocol.version`, the adoption record,
//! the agent file's title and the lock's `notes.schema` moved to `1.10.0`.
//!
//! Re-recorded for protocol 1.5.0 (G3): `rust-tops.yaml` sets `enforce: ratchet`
//! and `protocol.version: "1.5.0"`, `rust-tops.lock` `notes.schema = "1.5.0"`,
//! and `AGENTS.md` documents `enforce` and `cargo tops baseline`.
//!
//! Re-recorded for P0 G2: `init` reads the crate it runs in (name, edition,
//! `rust-version`, the lint table), writes `rust-tops.lock`, and writes no
//! toolchain file over a pin. The golden crate is a 2021-edition package with
//! `rust-version = "1.95"` that forbids unsafe code.
//!
//! Re-recorded for the native laws judge: the `laws` layer names
//! `runner: cargo-tops`, and `init --laws` writes no file of its own.
//!
//! Re-recorded for package 0.7.0: `RUST-TOPS.md` spec tag
//! and `cargo-tops` install pin updated to `v0.7.0` / `0.7.0`.
//!
//! Re-recorded for package 0.8.0: `RUST-TOPS.md` spec tag, the agent
//! file's kit links, `cargo-tops` install pin and the workflow
//! `CARGO_TOPS_VERSION` updated to `v0.8.0` / `0.8.0`.
//!
//! Re-recorded for package 0.8.1: `RUST-TOPS.md` spec tag, the agent
//! file's kit links, `cargo-tops` install pin and the workflow
//! `CARGO_TOPS_VERSION` updated to `v0.8.1` / `0.8.1`.
//!
//! Re-recorded for package 0.8.2: `RUST-TOPS.md` spec tag, the agent
//! file's kit links, `cargo-tops` install pin and the workflow
//! `CARGO_TOPS_VERSION` updated to `v0.8.2` / `0.8.2`.
//!
//! Re-recorded for package 0.9.0 (protocol 1.8.0): `RUST-TOPS.md` spec tag,
//! the agent file's kit links, `cargo-tops` install pin and the workflow
//! `CARGO_TOPS_VERSION` updated to `v0.9.0` / `0.9.0`, and `spec_uri`
//! updated to the v0.9.0 tag.
//!
//! Re-recorded for package 0.10.0 (protocol 1.9.0): `RUST-TOPS.md` spec tag,
//! the agent file's kit links, `cargo-tops` install pin and the workflow
//! `CARGO_TOPS_VERSION` updated to `v0.10.0` / `0.10.0`, and `spec_uri`
//! updated to the v0.10.0 tag.
//!
//! Re-recorded for package 0.11.0 (protocol 1.10.0): `RUST-TOPS.md` spec tag,
//! the agent file's kit links, `cargo-tops` install pin and the workflow
//! `CARGO_TOPS_VERSION` updated to `v0.11.0` / `0.11.0`, and `spec_uri`
//! updated to the v0.11.0 tag.
//!
//! Re-recorded for package 0.12.0 (protocol 2.0.0): `RUST-TOPS.md` spec tag,
//! the agent file's kit links, `cargo-tops` install pin and the workflow
//! `CARGO_TOPS_VERSION` updated to `v0.12.0` / `0.12.0`, and `spec_uri`
//! updated to the v0.12.0 tag.
//!
//! Re-recorded for protocol 2.1.0 (package 0.12.0): `protocol.version` and the
//! adoption record move to `2.1.0`, the templates add `gates.snapshot` and
//! `gates.compile_fail` test filters, and `AGENTS.md` names the new protocol
//! and presence layers.
//!
//! Re-recorded for deep-layers G2a: the shared `rust-tops.lock` pins
//! `cargo-fuzz = "0.13.2"`.
//!
//! `RUST_TOPS_BLESS` rewrites these files for a local re-record.
//! CI does not set it.
//!
//! Re-recorded for package 0.13.0 (protocol 2.1.0): `RUST-TOPS.md` spec tag,
//! `cargo-tops` install line, drop-in `CARGO_TOPS_VERSION`, `spec_uri`, and
//! shared `AGENTS.md` links updated to `v0.13.0` / `0.13.0`.
//!
//! Re-recorded for package 0.14.0 (protocol 2.1.0): release bump across all
//! 11 class goldens and shared `AGENTS.md` links (`v0.14.0` / `0.14.0`).
//!
//! Re-recorded for Protocol 2.3.0 (package stays 0.15.0): additive `tops_core`
//! report envelope and `--core-exit-codes` across all 11 class goldens.
//!
//! Re-recorded for package 0.15.0 (protocol 2.2.0): release bump across all
//! 11 class goldens and shared `AGENTS.md` links (`v0.15.0` / `0.15.0`).
//!
//! Re-recorded for package 0.16.0 (protocol 2.3.0): release bump across all
//! 11 class goldens and shared `AGENTS.md` links (`v0.16.0` / `0.16.0`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod support {
    pub(crate) mod scratch;
}

const CLASSES: &[&str] = &[
    "library-core",
    "parser-codec",
    "no-std-embedded",
    "unsafe-kernel",
    "binary-cli",
    "binary-service",
    "concurrency-runtime",
    "library-util",
    "ffi-bridge",
    "proc-macro",
    "workspace-root",
];

/// Files whose bytes depend on the class.
const PER_CLASS: &[&str] = &[
    "Cargo.toml",
    "rust-tops.yaml",
    "rust-toolchain.toml",
    "clippy.toml",
    ".github/workflows/rust-tops.yml",
    "RUST-TOPS.md",
];

const SHARED: &[&str] = &[
    "AGENTS.md",
    ".config/nextest.toml",
    ".cargo/mutants.toml",
    "deny.toml",
    "rust-tops.lock",
];

const CRATE_2021: &str =
    "[package]\nname = \"k\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n";
const GOLDEN_MANIFEST: &str = "[package]\nname = \"golden-crate\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n\n[lints.rust]\nunsafe_code = \"forbid\"\n";

fn golden_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/init")
}

fn recording() -> bool {
    std::env::var_os("RUST_TOPS_BLESS").is_some()
}

/// A package at `dir` with `manifest` as its `Cargo.toml`.
fn write_crate(dir: &Path, manifest: &str) {
    fs::create_dir_all(dir.join("src")).expect("mkdir src");
    fs::write(dir.join("Cargo.toml"), manifest).expect("write Cargo.toml");
    fs::write(dir.join("src/lib.rs"), "// fixture\n").expect("write lib.rs");
}

fn scratch(tag: &str) -> support::scratch::Scratch {
    support::scratch::Scratch::temp(&format!("cargo-tops-init-{tag}")).expect("scratch")
}

/// `cargo-tops <args>`: status, stdout, stderr.
fn tops(args: &[&str], dir: &Path) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(args)
        .arg("--path")
        .arg(dir)
        .output()
        .expect("spawn cargo-tops");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn run_init(class: &str) -> (support::scratch::Scratch, String) {
    let dir = scratch(class);
    write_crate(&dir, GOLDEN_MANIFEST);
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(["init", "--class", class, "--name", "golden-crate", "--path"])
        .arg(&*dir)
        .output()
        .expect("spawn cargo-tops init");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "init {class} exited {}: {stderr}",
        output.status
    );
    if matches!(
        class,
        "binary-service" | "concurrency-runtime" | "proc-macro"
    ) {
        let want =
            format!("note: profile '{class}' is proposed (no exemplar crate in this kit yet)\n");
        assert_eq!(stderr, want, "init {class} stderr: {stderr}");
    } else {
        assert!(stderr.is_empty(), "init {class} stderr: {stderr}");
    }
    let stdout = String::from_utf8(output.stdout).expect("init stdout is utf-8");
    let rendered = dir.display().to_string();
    let stdout = stdout.replace(&rendered, "{path}");
    assert!(
        stdout.contains("{path}/rust-tops.yaml"),
        "stdout did not contain the init path for {class}:\n{stdout}"
    );
    assert!(
        !stdout.contains(&rendered),
        "stdout still contains the absolute init path for {class}"
    );
    (dir, stdout)
}

fn expect_bytes(golden: &Path, actual: &[u8]) {
    if recording() {
        if let Some(parent) = golden.parent() {
            fs::create_dir_all(parent).expect("mkdir golden parent");
        }
        fs::write(golden, actual).expect("write golden");
        return;
    }
    let expected = fs::read(golden).expect("read golden");
    if actual == expected.as_slice() {
        return;
    }
    let at = actual
        .iter()
        .zip(expected.iter())
        .position(|(left, right)| left != right)
        .unwrap_or_else(|| actual.len().min(expected.len()));
    assert!(
        actual == expected.as_slice(),
        "{} differs from init output (golden {} bytes, actual {} bytes, first byte {at})",
        golden.display(),
        expected.len(),
        actual.len()
    );
}

fn expect_text(golden: &Path, actual: &str) {
    expect_bytes(golden, actual.as_bytes());
}

/// Every file under `dir` with its bytes, paths relative and sorted: the
/// snapshot that a refused `init` must leave unchanged.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let entries = match fs::read_dir(at) {
            Ok(entries) => entries,
            Err(_) => return,
        };
        for entry in entries {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .expect("under root")
                .display()
                .to_string();
            if path.is_dir() {
                out.push((format!("{rel}/"), Vec::new()));
                walk(root, &path, out);
            } else {
                out.push((rel, fs::read(&path).expect("read")));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// `cargo metadata --no-deps` in `dir`: whether cargo accepts the manifest.
fn cargo_accepts(dir: &Path) -> bool {
    Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(dir)
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn a_second_init_on_a_deferring_member_changes_nothing() {
    let ws = scratch("reinit-ws");
    fs::create_dir_all(ws.join("m/src")).expect("mkdir");
    fs::write(ws.join("Cargo.toml"), "[workspace]\nmembers = [\"m\"]\n").expect("root");
    fs::write(
        ws.join("m/Cargo.toml"),
        "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )
    .expect("member");
    fs::write(ws.join("m/src/lib.rs"), "// fixture\n").expect("lib");
    let (ok, stdout, stderr) = tops(&["init", "--class", "workspace-root"], &ws);
    assert!(ok, "init at the root: {stdout}{stderr}");
    let (ok, stdout, stderr) = tops(&["init", "--class", "binary-cli"], &ws.join("m"));
    assert!(ok, "init at the member: {stdout}{stderr}");
    let member = ws.join("m/Cargo.toml");
    let first = fs::read(&member).expect("read member");
    assert!(
        String::from_utf8_lossy(&first).contains("workspace = true"),
        "the member defers: {}",
        String::from_utf8_lossy(&first)
    );
    assert!(cargo_accepts(&ws.join("m")), "cargo accepts the member");
    let (ok, stdout, stderr) = tops(&["init", "--class", "binary-cli", "--force"], &ws.join("m"));
    assert!(ok, "second init at the member: {stdout}{stderr}");
    assert!(
        !stdout.contains("gained"),
        "a member that defers gains nothing: {stdout}"
    );
    assert_eq!(
        fs::read(&member).expect("read member"),
        first,
        "byte-identical"
    );
    assert!(
        cargo_accepts(&ws.join("m")),
        "cargo still accepts the member"
    );
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

#[test]
#[cfg(unix)]
fn a_read_only_directory_leaves_nothing_written() {
    let dir = scratch("readonly-github");
    write_crate(&dir, CRATE_2021);
    fs::create_dir_all(dir.join(".github")).expect("mkdir");
    set_mode(&dir.join(".github"), 0o555);
    let before = snapshot(&dir);
    let (ok, stdout, stderr) = tops(&["init", "--class", "binary-cli"], &dir);
    set_mode(&dir.join(".github"), 0o755);
    assert!(!ok, "a read-only .github fails the run: {stdout}{stderr}");
    assert!(
        stderr.contains("ermission denied"),
        "the refusal names the path: {stdout}{stderr}"
    );
    assert_eq!(snapshot(&dir), before, "nothing is written");
}

#[test]
#[cfg(unix)]
fn a_read_only_manifest_leaves_nothing_written() {
    let dir = scratch("readonly-manifest");
    write_crate(&dir, CRATE_2021);
    set_mode(&dir.join("Cargo.toml"), 0o444);
    let before = snapshot(&dir);
    let (ok, stdout, stderr) = tops(&["init", "--class", "library-core"], &dir);
    set_mode(&dir.join("Cargo.toml"), 0o644);
    assert!(!ok, "a read-only manifest fails the run: {stdout}{stderr}");
    assert!(
        stderr.contains("read-only"),
        "the refusal says why: {stdout}{stderr}"
    );
    assert_eq!(snapshot(&dir), before, "nothing is written");
}

#[test]
#[cfg(unix)]
fn a_read_only_crate_root_leaves_nothing_written() {
    let dir = scratch("readonly-root");
    write_crate(&dir, CRATE_2021);
    set_mode(&dir, 0o555);
    let before = snapshot(&dir);
    let (ok, stdout, stderr) = tops(&["init", "--class", "library-core"], &dir);
    set_mode(&dir, 0o755);
    assert!(!ok, "a read-only root fails the run: {stdout}{stderr}");
    assert_eq!(snapshot(&dir), before, "nothing is written");
}

#[test]
fn a_refused_merge_leaves_the_directory_as_it_was() {
    let dir = scratch("refused");
    write_crate(
        &dir,
        "lints = { rust = { unsafe_code = \"forbid\" } }\n[package]\nname = \"k\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    let before = snapshot(&dir);
    let (ok, stdout, stderr) = tops(&["init", "--class", "library-core"], &dir);
    assert!(
        !ok,
        "a merge into an inline `lints` is refused: {stdout}{stderr}"
    );
    assert!(!stderr.is_empty(), "the refusal says why");
    assert_eq!(snapshot(&dir), before, "nothing is written");
    assert!(!dir.join("rust-tops.yaml").exists(), "no protocol files");
}

#[test]
fn a_manifest_that_starts_with_a_bom_keeps_it() {
    let dir = scratch("bom");
    write_crate(
        &dir,
        "\u{feff}[package]\nname = \"k\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    let (ok, stdout, stderr) = tops(&["init", "--class", "library-core"], &dir);
    assert!(ok, "init over a BOM: {stdout}{stderr}");
    let text = fs::read_to_string(dir.join("Cargo.toml")).expect("manifest");
    assert!(text.starts_with('\u{feff}'), "the BOM is kept");
    assert!(text.contains("unwrap_used"), "the table landed");
    assert!(cargo_accepts(&dir), "cargo accepts the merged manifest");
}

#[test]
fn a_manifest_with_no_line_endings_gains_lf_not_crlf() {
    // One line and no newline at all: the file is not a CRLF file, so the
    // rows it gains arrive with LF.
    let dir = scratch("one-line");
    write_crate(&dir, "[workspace]");
    let (ok, stdout, stderr) = tops(&["init", "--class", "library-core"], &dir);
    assert!(ok, "init over a one-line workspace: {stdout}{stderr}");
    let text = fs::read_to_string(dir.join("Cargo.toml")).expect("manifest");
    assert!(
        text.contains("[workspace.lints.clippy]"),
        "the table landed: {text}"
    );
    assert!(!text.contains('\r'), "no CRLF is introduced: {text}");
}

#[test]
fn a_manifest_with_both_line_endings_is_not_rewritten_to_crlf() {
    let dir = scratch("mixed-endings");
    write_crate(
        &dir,
        "[package]\r\nname = \"k\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    let (ok, stdout, stderr) = tops(&["init", "--class", "library-core"], &dir);
    assert!(ok, "init over mixed endings: {stdout}{stderr}");
    let text = fs::read_to_string(dir.join("Cargo.toml")).expect("manifest");
    assert!(
        !text.contains("\r\n"),
        "a mixed file is written with LF, not rewritten to CRLF"
    );
    assert!(text.contains("name = \"k\""), "{text}");
}

#[test]
fn init_output_matches_main_bytes() {
    for class in CLASSES {
        let (dir, stdout) = run_init(class);
        expect_text(&golden_root().join(class).join("stdout.txt"), &stdout);
        for rel in PER_CLASS {
            let bytes = fs::read(dir.join(rel)).expect("read class golden");
            expect_bytes(&golden_root().join(class).join(rel), &bytes);
        }
        for rel in SHARED {
            let bytes = fs::read(dir.join(rel)).expect("read class golden");
            expect_bytes(&golden_root().join("shared").join(rel), &bytes);
        }

        drop(fs::remove_dir_all(&dir));
    }
}

/// The value at JSON pointer `pointer`, or null.
fn at(doc: &serde_json::Value, pointer: &str) -> serde_json::Value {
    doc.pointer(pointer)
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

/// Whether the `laws` layer is on.
fn laws_enabled(doc: &serde_json::Value) -> bool {
    let layers = doc.pointer("/layers").and_then(serde_json::Value::as_array);
    layers.into_iter().flatten().any(|layer| {
        layer.get("id") == Some(&"laws".into()) && layer.get("enabled") == Some(&true.into())
    })
}

fn yaml_of(dir: &Path) -> serde_json::Value {
    let raw = fs::read_to_string(dir.join("rust-tops.yaml")).expect("rust-tops.yaml");
    serde_saphyr::from_str(&raw).expect("rust-tops.yaml parses")
}

#[test]
fn init_takes_name_edition_and_msrv_from_the_crate_and_then_check_passes_for_every_class() {
    for class in CLASSES {
        let dir = scratch(&format!("reads-{class}"));
        write_crate(
            &dir,
            "[package]\nname = \"reader\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n",
        );
        let (ok, out, err) = tops(&["init", "--class", class], &dir);
        assert!(ok, "init {class}: {out}{err}");
        let doc = yaml_of(&dir);
        assert_eq!(at(&doc, "/crate/name"), "reader", "{class}");
        assert_eq!(at(&doc, "/crate/edition"), "2021", "{class}");
        assert_eq!(at(&doc, "/crate/msrv"), "1.95", "{class}");
        assert_eq!(
            at(&doc, "/crate/hot_paths"),
            serde_json::json!([]),
            "{class}"
        );
        assert!(!out.contains("crate.msrv"), "{class}: {out}");
        assert!(!out.contains("crate.edition"), "{class}: {out}");
        let toolchain = fs::read_to_string(dir.join("rust-toolchain.toml")).expect("toolchain");
        assert!(
            toolchain.contains("channel = \"1.95\""),
            "{class}: {toolchain}"
        );
        assert!(!laws_enabled(&doc), "{class}");
        assert!(dir.join("rust-tops.lock").is_file(), "{class}");
        let (ok, out, err) = tops(&["check"], &dir);
        assert!(ok, "check {class}: {out}{err}");
        fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn the_lint_table_sets_unsafe_policy_and_a_class_policy_or_forbid_stands_in_with_a_note() {
    let plain = "[package]\nname = \"p\"\nversion = \"0.0.0\"\nedition = \"2024\"\nrust-version = \"1.95\"\n";
    let cases = [
        (
            "unsafe-kernel",
            format!("{plain}[lints.rust]\nunsafe_code = \"forbid\"\n"),
            "forbid",
            false,
        ),
        ("unsafe-kernel", plain.to_string(), "required-kernel", true),
        ("library-core", plain.to_string(), "forbid", true),
        (
            "library-core",
            format!("{plain}[lints.rust]\nunsafe_code = \"deny\"\n"),
            "forbid",
            true,
        ),
    ];
    for (class, manifest, policy, noted) in cases {
        let dir = scratch("unsafe");
        write_crate(&dir, &manifest);
        let (ok, out, err) = tops(&["init", "--class", class], &dir);
        assert!(ok, "{out}{err}");
        assert_eq!(
            at(&yaml_of(&dir), "/crate/unsafe_policy"),
            policy,
            "{class}"
        );
        assert_eq!(out.contains("note: unsafe_policy"), noted, "{class}: {out}");
        fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn an_existing_toolchain_pin_in_the_crate_or_above_it_stays_byte_identical() {
    let manifest = "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n";
    let pin = b"[toolchain]\nchannel = \"1.96.0\"\n# mine\n";
    let dir = scratch("pin-own");
    write_crate(&dir, manifest);
    fs::write(dir.join("rust-toolchain.toml"), pin).expect("pin");
    let (ok, out, err) = tops(&["init"], &dir);
    assert!(ok, "{out}{err}");
    assert_eq!(
        fs::read(dir.join("rust-toolchain.toml")).expect("read"),
        pin
    );
    assert!(
        out.contains("note: rust-toolchain.toml not written"),
        "{out}"
    );
    fs::remove_dir_all(&dir).ok();

    for legacy in ["rust-toolchain.toml", "rust-toolchain"] {
        let root = scratch(&format!("pin-root-{legacy}"));
        fs::create_dir_all(&root).expect("mkdir");
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/m\"]\nresolver = \"2\"\n",
        )
        .expect("ws");
        fs::write(root.join(legacy), pin).expect("pin");
        let member = root.join("crates/m");
        write_crate(&member, manifest);
        let (ok, out, err) = tops(&["init"], &member);
        assert!(ok, "{out}{err}");
        assert!(
            !member.join("rust-toolchain.toml").exists(),
            "{legacy}: written below a pin"
        );
        assert_eq!(fs::read(root.join(legacy)).expect("read"), pin, "{legacy}");
        fs::remove_dir_all(&root).ok();
    }
}

#[test]
fn a_toolchain_pin_above_the_workspace_root_is_not_a_pin_for_this_crate() {
    let outer = scratch("pin-above");
    fs::create_dir_all(&outer).expect("mkdir");
    fs::write(
        outer.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.96.0\"\n",
    )
    .expect("pin");
    let root = outer.join("ws");
    fs::create_dir_all(&root).expect("mkdir");
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"k\"]\nresolver = \"2\"\n",
    )
    .expect("ws");
    let krate = root.join("k");
    write_crate(&krate, CRATE_2021);
    let (ok, out, err) = tops(&["init"], &krate);
    assert!(ok, "{out}{err}");
    assert!(krate.join("rust-toolchain.toml").is_file());
    fs::remove_dir_all(&outer).ok();
}

#[test]
fn a_toolchain_pin_two_levels_above_a_crate_with_no_workspace_is_honoured() {
    let outer = scratch("pin-two-up");
    fs::create_dir_all(&outer).expect("mkdir");
    let pin = b"[toolchain]\nchannel = \"1.96.0\"\n";
    fs::write(outer.join("rust-toolchain.toml"), pin).expect("pin");
    // The git root fences the walk, so a pin outside the scratch tree
    // cannot reach this fixture.
    fs::create_dir_all(outer.join(".git")).expect("git");
    let krate = outer.join("a/k");
    write_crate(&krate, CRATE_2021);
    let (ok, out, err) = tops(&["init"], &krate);
    assert!(ok, "{out}{err}");
    assert!(!krate.join("rust-toolchain.toml").exists());
    assert!(!outer.join("a/rust-toolchain.toml").exists());
    assert_eq!(
        fs::read(outer.join("rust-toolchain.toml")).expect("read"),
        pin
    );
    assert!(
        out.contains("note: rust-toolchain.toml not written"),
        "{out}"
    );
    fs::remove_dir_all(&outer).ok();
}

#[test]
fn a_bare_directory_takes_defaults_and_names_each_one() {
    let dir = scratch("bare");
    fs::create_dir_all(&dir).expect("mkdir");
    let (ok, out, err) = tops(&["init", "--class", "binary-cli"], &dir);
    assert!(ok, "{out}{err}");
    let base = dir
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    let notes: Vec<&str> = out.lines().filter(|l| l.starts_with("note:")).collect();
    let [name, edition, msrv, policy, table] = notes.as_slice() else {
        unreachable!("want five notes: {out}");
    };
    assert!(table.contains("no Cargo.toml here"), "{out}");
    assert!(name.contains(&format!("crate.name {base}")), "{out}");
    assert!(edition.contains("crate.edition 2024"), "{out}");
    assert!(msrv.contains("crate.msrv 1.99.1"), "{out}");
    assert!(policy.contains("unsafe_policy forbid"), "{out}");
    let doc = yaml_of(&dir);
    assert_eq!(at(&doc, "/crate/name"), base.as_str());
    assert_eq!(at(&doc, "/crate/msrv"), "1.99.1");
    assert_eq!(at(&doc, "/crate/hot_paths"), serde_json::json!([]));
    for stale in ["varint", "1.88"] {
        assert!(
            !fs::read_to_string(dir.join("rust-tops.yaml"))
                .expect("yaml")
                .contains(stale),
            "{stale}"
        );
    }
    fs::remove_dir_all(&dir).ok();
}

/// Every file under `dir`, relative to it, sorted.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(&next).expect("read_dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                open.push(path);
            } else {
                found.push(path.strip_prefix(dir).expect("under dir").to_path_buf());
            }
        }
    }
    found.sort();
    found
}

#[test]
fn laws_turns_the_layer_on_and_writes_no_file_of_its_own() {
    let init = |tag: &str, args: &[&str]| {
        let dir = scratch(tag);
        write_crate(&dir, GOLDEN_MANIFEST);
        let (ok, out, err) = tops(args, &dir);
        assert!(ok, "{out}{err}");
        let out = out.replace(&dir.display().to_string(), "{path}");
        (dir, out)
    };
    let (plain, plain_out) = init("laws-off", &["init"]);
    let (laws, laws_out) = init("laws-on", &["init", "--laws"]);
    assert_eq!(files_under(&laws), files_under(&plain));
    assert_eq!(laws_out, plain_out);
    assert!(laws_enabled(&yaml_of(&laws)));
    assert!(!laws_enabled(&yaml_of(&plain)));
    for dir in [&laws, &plain] {
        let layers = yaml_of(dir);
        let runner = at(&layers, "/layers")
            .as_array()
            .and_then(|layers| layers.iter().find(|layer| at(layer, "/id") == "laws"))
            .map(|layer| at(layer, "/runner"));
        assert_eq!(runner, Some(serde_json::Value::Null));
        let (ok, out, err) = tops(&["check"], dir);
        assert!(ok, "{out}{err}");
        fs::remove_dir_all(dir).ok();
    }
}

#[test]
fn a_manifest_cargo_cannot_read_is_an_error_and_writes_nothing() {
    let dir = scratch("broken");
    fs::create_dir_all(&dir).expect("mkdir");
    fs::write(dir.join("Cargo.toml"), "not toml [").expect("write");
    let (ok, out, err) = tops(&["init"], &dir);
    assert!(!ok, "{out}");
    assert!(err.contains("cargo metadata failed"), "{err}");
    assert!(!dir.join("rust-tops.yaml").exists());
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn force_never_rewrites_an_existing_toolchain_pin() {
    let manifest = "[package]\nname = \"f\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n";
    let pin = b"[toolchain]\nchannel = \"1.96.0\"\n# mine\n";
    for file in ["rust-toolchain.toml", "rust-toolchain"] {
        let dir = scratch(&format!("force-{file}"));
        write_crate(&dir, manifest);
        fs::write(dir.join(file), pin).expect("pin");
        for flags in [&["init"][..], &["init", "--force"]] {
            let (ok, out, err) = tops(flags, &dir);
            assert!(ok, "{file} {flags:?}: {out}{err}");
            assert_eq!(
                fs::read(dir.join(file)).expect("read"),
                pin,
                "{file} {flags:?}"
            );
            let other = if file == "rust-toolchain" {
                "rust-toolchain.toml"
            } else {
                "rust-toolchain"
            };
            assert!(!dir.join(other).exists(), "{file} {flags:?}: wrote {other}");
        }
        // `--force` still rewrites a file init owns.
        fs::write(dir.join("clippy.toml"), "stale\n").expect("write");
        let (ok, out, err) = tops(&["init", "--force"], &dir);
        assert!(ok, "{out}{err}");
        assert_ne!(
            fs::read_to_string(dir.join("clippy.toml")).expect("read"),
            "stale\n"
        );
        fs::remove_dir_all(&dir).ok();
    }
}
