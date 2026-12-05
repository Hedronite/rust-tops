//! `cargo tops adopt` on a fixture workspace: five members, one for each rule
//! the class guess applies. `cargo metadata` reads it and nothing is built.
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = r#"[workspace]
resolver = "2"
members = ["crates/*"]

[workspace.package]
edition = "2021"
rust-version = "1.89"

[workspace.lints.rust]
unsafe_code = "forbid"
"#;

const DENY: &str = "# ours\n[advisories]\nignore = []\n";

struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
    }
}

fn manifest(name: &str, rest: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition.workspace = true\nrust-version.workspace = true\n{rest}"
    )
}

impl Fixture {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "cargo-tops-adopt-{name}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(&root).expect("mkdir");
        let fixture = Fixture { root };
        fixture.write("Cargo.toml", ROOT);
        fixture.write("deny.toml", DENY);
        fixture.members();
        fixture
    }

    fn members(&self) {
        let inherits = "\n[lints]\nworkspace = true\n";
        self.write("crates/core/Cargo.toml", &manifest("core-x", inherits));
        self.write(
            "crates/core/src/lib.rs",
            "mod tests {\n    proptest! {\n        #[test]\n        fn rp_one(x in 0..9u8) {}\n        #[test]\n        fn rp_two(x in 0..9u8) {}\n    }\n    #[test]\n    fn plain() {}\n}\n",
        );
        self.write("crates/cli/Cargo.toml", &manifest("cli-x", inherits));
        self.write("crates/cli/src/main.rs", "fn main() {}\n");
        self.write(
            "crates/cli/tests/journey.rs",
            "#[test]\nfn acceptance_runs() {\n    let _ = env!(\"CARGO_BIN_EXE_cli-x\");\n}\n#[test]\nfn property_x() {}\n",
        );
        let own = "\n[lints.rust]\nunsafe_code = \"allow\"\n";
        self.write("crates/os/Cargo.toml", &manifest("os-x", own));
        self.write(
            "crates/os/src/lib.rs",
            "pub fn f() {\n    unsafe { g() }\n}\n",
        );
        self.write("crates/bare/Cargo.toml", &manifest("bare-x", inherits));
        self.write("crates/bare/src/lib.rs", "#![no_std]\n");
        let shared = "\n[lib]\ncrate-type = [\"cdylib\"]\n";
        self.write("crates/ffi/Cargo.toml", &manifest("ffi-x", shared));
        self.write("crates/ffi/src/lib.rs", "\n");
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.root.join(rel)).expect("read")
    }

    fn tops(&self, at: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
            .arg("tops")
            .args(args)
            .arg("--path")
            .arg(self.root.join(at))
            .stdin(Stdio::null())
            .output()
            .expect("spawn cargo-tops")
    }

    fn adopt(&self, args: &[&str]) -> (i32, String, String) {
        let mut all = vec!["adopt"];
        all.extend(args);
        let out = self.tops("", &all);
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (
            out.status.code().expect("a code"),
            text(&out.stdout),
            text(&out.stderr),
        )
    }

    fn tree(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut open = vec![self.root.clone()];
        while let Some(dir) = open.pop() {
            for entry in fs::read_dir(dir).expect("read dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    open.push(path);
                } else {
                    let bytes = fs::read(&path).expect("read");
                    found.insert(path, bytes);
                }
            }
        }
        found
    }
}

const GUESSES: [&str; 5] = [
    "bare-x: no-std-embedded (crates/bare/src/lib.rs is no_std)",
    "cli-x: binary-cli (its only targets are binaries)",
    "core-x: library-core (it is a library and no other rule holds)",
    "ffi-x: ffi-bridge (it builds a cdylib)",
    "os-x: unsafe-kernel (crates/os/src/lib.rs has an unsafe block and unsafe_code is not forbidden)",
];

fn guessed(stdout: &str) -> Vec<&str> {
    stdout.lines().take(GUESSES.len()).collect()
}

#[test]
fn plan_prints_each_guess_and_every_write_and_writes_nothing() {
    let fixture = Fixture::new("plan");
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--plan"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(guessed(&out), GUESSES, "{out}");
    for line in [
        "would write crates/core/rust-tops.yaml",
        "would write rust-tops.lock",
        "would write Cargo.toml",
        "would write crates/os/Cargo.toml",
        "would keep existing deny.toml",
        "would run cargo tops baseline --init --path crates/cli",
    ] {
        assert!(out.lines().any(|found| found == line), "{line}: {out}");
    }
    assert!(!out.contains("would write deny.toml"), "{out}");
    assert_eq!(fixture.tree(), before);
}

#[test]
fn without_a_terminal_or_yes_it_exits_2_with_the_guesses_and_writes_nothing() {
    let fixture = Fixture::new("unconfirmed");
    let before = fixture.tree();
    for args in [&[][..], &["--class", "os-x=library-core"]] {
        let (code, out, err) = fixture.adopt(args);
        assert_eq!(code, 2, "{args:?}: {out}{err}");
        assert!(out.contains("core-x: library-core"), "{out}");
        assert!(err.contains("the classes are not confirmed"), "{err}");
        assert_eq!(fixture.tree(), before, "{args:?}");
    }
}

#[test]
fn missing_evidence_is_warned_with_the_filter_the_structure_supports() {
    let fixture = Fixture::new("evidence");
    let (_, out, _) = fixture.adopt(&["--plan"]);
    let warned: Vec<&str> = out
        .lines()
        .filter_map(|line| line.strip_prefix("warning: "))
        .filter(|line| line.starts_with("core-x") || line.starts_with("cli-x"))
        .collect();
    assert_eq!(
        warned,
        [
            "core-x has no test whose name starts with `property`, so that layer cannot pass; its tests would support gates.property.test_filter: rp_",
            "core-x has no test whose name starts with `acceptance`, so that layer cannot pass",
        ],
        "{out}"
    );
}

#[test]
fn yes_writes_the_shared_files_once_and_one_instance_per_member() {
    let fixture = Fixture::new("write");
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 0, "{out}{err}");
    for rel in [
        "rust-tops.lock",
        "RUST-TOPS.md",
        "AGENTS.md",
        "clippy.toml",
        ".config/nextest.toml",
        ".cargo/mutants.toml",
        ".cargo-crap.toml",
        "rust-toolchain.toml",
        ".github/workflows/rust-tops.yml",
    ] {
        assert!(fixture.root.join(rel).is_file(), "{rel}");
    }
    assert_eq!(fixture.read("deny.toml"), DENY);
    assert!(out.contains("kept existing deny.toml"), "{out}");
    for member in ["bare", "cli", "core", "ffi", "os"] {
        let dir = fixture.root.join("crates").join(member);
        assert!(dir.join("rust-tops.yaml").is_file(), "{member}");
        for shared in ["rust-tops.lock", "deny.toml", "clippy.toml", "AGENTS.md"] {
            assert!(!dir.join(shared).exists(), "{member}/{shared}");
        }
    }
    assert!(!fixture.root.join("rust-tops.yaml").exists());
    assert!(fixture
        .read("rust-toolchain.toml")
        .contains("channel = \"1.89\""));
}

#[test]
fn every_instance_loads_with_the_tier_0_and_1_layers_on() {
    let fixture = Fixture::new("layers");
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 0, "{out}{err}");
    let held = "  layers: static-lint, unit, doc, integration, acceptance, coverage, crap, mutation, property, security-advisory, laws";
    assert_eq!(out.lines().filter(|line| *line == held).count(), 5, "{out}");
    assert_eq!(
        out.matches("  ledger: none yet\n  exemptions: 0").count(),
        5,
        "{out}"
    );
    for member in ["bare", "cli", "core", "ffi", "os"] {
        let checked = fixture.tops(&format!("crates/{member}"), &["check"]);
        assert!(checked.status.success(), "{member}: {checked:?}");
        let yaml = fixture.read(&format!("crates/{member}/rust-tops.yaml"));
        assert!(yaml.contains("enforce: \"ratchet\""), "{member}: {yaml}");
    }
}

#[test]
fn the_strict_rows_go_to_the_workspace_table_and_to_a_members_own() {
    let fixture = Fixture::new("lints");
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 0, "{out}{err}");
    let root = fixture.read("Cargo.toml");
    assert!(root.contains("[workspace.lints.clippy]"), "{root}");
    assert!(root.contains("unwrap_used = \"warn\""), "{root}");
    let own = fixture.read("crates/os/Cargo.toml");
    assert!(own.contains("unwrap_used = \"warn\""), "{own}");
    assert!(own.contains("unsafe_code = \"allow\""), "{own}");
    let inheriting = fixture.read("crates/core/Cargo.toml");
    assert!(!inheriting.contains("unwrap_used"), "{inheriting}");
    let deferred = fixture.read("crates/ffi/Cargo.toml");
    assert!(deferred.contains("workspace = true\n"), "{deferred}");
}

#[test]
fn the_record_lists_each_member_with_its_reason_and_links_resolve() {
    let fixture = Fixture::new("record");
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 0, "{out}{err}");
    let record = fixture.read("RUST-TOPS.md");
    assert!(
        record.contains("| `os-x` | `unsafe-kernel` | `crates/os/rust-tops.yaml` |"),
        "{record}"
    );
    assert!(
        record.contains("- `ffi-x`: it builds a cdylib.\n"),
        "{record}"
    );
    let doctor = fixture.tops("", &["doctor"]);
    let said = String::from_utf8_lossy(&doctor.stdout);
    assert!(!said.contains("is not there"), "{said}");
    assert!(said.contains("link: RUST-TOPS.md"), "{said}");
}

#[test]
fn an_existing_instance_stops_the_run_unless_forced() {
    let fixture = Fixture::new("existing");
    fixture.write("crates/os/rust-tops.yaml", "old\n");
    let before = fixture.tree();
    for args in [&["--yes"][..], &["--plan"]] {
        let (code, _, err) = fixture.adopt(args);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(
            err.contains("nothing was written. Instances: crates/os/rust-tops.yaml."),
            "{err}"
        );
        assert_eq!(fixture.tree(), before, "{args:?}");
    }
    let (code, out, err) = fixture.adopt(&["--yes", "--force"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(fixture
        .read("crates/os/rust-tops.yaml")
        .contains("unsafe-kernel"));
    assert_eq!(fixture.read("deny.toml"), DENY, "--force keeps root files");
}

#[test]
fn a_class_for_every_member_is_consent_and_replaces_the_guess() {
    let fixture = Fixture::new("classes");
    let flags: Vec<String> = ["bare-x", "cli-x", "core-x", "ffi-x", "os-x"]
        .iter()
        .flat_map(|name| ["--class".to_string(), format!("{name}=library-util")])
        .collect();
    let args: Vec<&str> = flags.iter().map(String::as_str).collect();
    let (code, out, err) = fixture.adopt(&args);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("os-x: library-util (given with --class)"),
        "{out}"
    );
}

#[test]
fn a_class_flag_or_a_path_that_names_nothing_real_is_exit_2() {
    let fixture = Fixture::new("bad");
    let before = fixture.tree();
    for (flag, said) in [
        ("os-x", "write <package>=<class>"),
        ("nope=library-core", "no workspace member is named nope"),
        ("os-x=kernel", "--class os-x=kernel:"),
    ] {
        let (code, _, err) = fixture.adopt(&["--yes", "--class", flag]);
        assert_eq!(code, 2, "{flag}: {err}");
        assert!(err.contains(said), "{flag}: {err}");
    }
    let member = fixture.tops("crates/core", &["adopt", "--yes"]);
    let err = String::from_utf8_lossy(&member.stderr);
    assert_eq!(member.status.code(), Some(2), "{err}");
    assert!(err.contains("is inside the workspace at"), "{err}");
    let none = fixture.tops("crates", &["adopt", "--yes"]);
    assert_eq!(none.status.code(), Some(2));
    assert_eq!(fixture.tree(), before);
}
