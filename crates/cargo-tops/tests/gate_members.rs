//! A workspace member with no lock, toolchain file or workflows of its own is
//! gated, and its laws read, by the workspace's: its own file wins, and nothing
//! above the workspace root is read. Cargo and its plugins are stubs.
#[path = "support/lints.rs"]
mod lints;
mod support;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
pub(crate) use support::scratch;

use serde_json::{json, Value};

const CARGO_STUB: &str = r#"#!/bin/sh
case "$1 $2" in
  "deny --version") echo "cargo-deny 0.18.9"; exit 0 ;;
esac
if [ "$1" = metadata ]; then cat "$STUB_METADATA"; exit 0; fi
exit 0
"#;

const WORKFLOW: &str = "on: push
jobs:
  msrv:
    runs-on: ubuntu-latest
    steps:
      - run: cargo fmt --check
";

struct Workspace {
    root: PathBuf,
    _scratch: support::scratch::Scratch,
}

impl Drop for Workspace {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
    }
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
    fs::write(path, text).expect("write");
}

fn lock(deny: &str) -> String {
    format!("[tools]\ncargo-deny = \"{deny}\"\n")
}

impl Workspace {
    /// `repo/m` is a member with an instance and nothing else. `repo` holds a
    /// lock whose pin is not the installed version, a toolchain file and a
    /// workflow.
    fn new(name: &str) -> Self {
        let scratch = support::scratch::Scratch::temp(&format!("cargo-tops-members-{name}"))
            .expect("scratch");
        let root = scratch.0.clone();
        fs::create_dir_all(&root).expect("mkdir");
        let workspace = Self {
            root,
            _scratch: scratch,
        };
        workspace.instance();
        let repo = workspace.repo();
        put(&repo.join("Cargo.toml"), "[workspace]\nmembers = [\"m\"]\n");
        put(&repo.join("Cargo.lock"), "version = 4\n");
        put(&repo.join("rust-tops.lock"), &lock("0.0.1"));
        put(
            &repo.join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"1.99.1\"\n",
        );
        put(&repo.join(".github/workflows/ci.yml"), WORKFLOW);
        put(&repo.join(".gitignore"), "target\n");
        workspace.bin("cargo", CARGO_STUB);
        workspace.bin("cargo-deny", "#!/bin/sh\nexit 0\n");
        support::stub_rustc(&workspace.root.join("bin"));
        let member = workspace.member();
        let metadata = json!({
            "workspace_root": repo,
            "target_directory": member.join("target"),
        });
        put(&workspace.root.join("metadata.json"), &metadata.to_string());
        for args in [
            &["init", "-q"][..],
            &["add", "-A"],
            &["commit", "-q", "-m", "one"],
        ] {
            workspace.git(args);
        }
        workspace
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn member(&self) -> PathBuf {
        self.repo().join("m")
    }

    /// The `rust-tops.yaml` `init` writes, alone in the member, with the laws
    /// layer on.
    fn instance(&self) {
        let made = self.root.join("init");
        let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
            .args(["init", "--class", "library-core", "--name", "m", "--path"])
            .arg(&made)
            .env("HOME", &self.root)
            .output()
            .expect("spawn init");
        assert!(init.status.success(), "{init:?}");
        let member = self.member();
        let yaml = fs::read_to_string(made.join("rust-tops.yaml")).expect("read");
        let mut doc: Value = serde_saphyr::from_str(&yaml).expect("yaml");
        doc.pointer_mut("/layers")
            .and_then(Value::as_array_mut)
            .expect("layers")
            .iter_mut()
            .filter_map(Value::as_object_mut)
            .filter(|layer| layer.get("id").and_then(Value::as_str) == Some("laws"))
            .for_each(|layer| {
                layer.insert("enabled".into(), Value::Bool(true));
            });
        put(&member.join("rust-tops.yaml"), &doc.to_string());
        put(
            &member.join("Cargo.toml"),
            "[package]\nname = \"m\"\nversion = \"0.1.0\"\n",
        );
        put(&member.join("src/lib.rs"), "pub fn a() {}\n");
    }

    fn bin(&self, name: &str, body: &str) {
        let path = self.root.join("bin").join(name);
        put(&path, body);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(self.repo())
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .output()
            .expect("spawn git");
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    /// The gate on the member: what it printed, and `cases.json`.
    fn gate(&self) -> (String, Value) {
        lints::write_strict_table(&self.member());
        let search = std::env::join_paths([
            self.root.join("bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("PATH");
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
            .args(["gate", "--max-tier", "0", "--path"])
            .arg(self.member())
            .env("PATH", search)
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("STUB_METADATA", self.root.join("metadata.json"))
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CI")
            .output()
            .expect("spawn gate");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let cases = fs::read_to_string(self.member().join("target/rust-tops/cases.json"))
            .map(|raw| serde_json::from_str(&raw).expect("cases are JSON"))
            .unwrap_or_default();
        (text, cases)
    }
}

/// The files `cases.json` says `law` read.
fn read_by(cases: &Value, law: &str) -> Vec<String> {
    let row = cases
        .get("laws")
        .and_then(Value::as_array)
        .and_then(|laws| {
            laws.iter()
                .find(|row| row.get("law").and_then(Value::as_str) == Some(law))
        })
        .expect("a row for the law");
    row.get("read")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|path| path.as_str().map(str::to_string))
        .collect()
}

/// The mismatch the root lock's pin gives.
const STALE: &str = "mismatch cargo-deny: pin 0.0.1, found 0.18.9";

#[test]
fn a_member_with_no_files_of_its_own_reads_the_workspaces() {
    let workspace = Workspace::new("inherit");
    let (text, cases) = workspace.gate();
    assert!(text.contains("tool-mismatch [security-advisory]"), "{text}");
    assert!(text.contains(STALE), "{text}");
    assert_eq!(
        read_by(&cases, "clippy_toolchain_pinned"),
        ["../rust-toolchain.toml"],
        "{text}"
    );
    assert_eq!(
        read_by(&cases, "msrv_enforced"),
        ["../.github/workflows/ci.yml"],
        "{text}"
    );
    assert_eq!(
        read_by(&cases, "lock_honesty"),
        ["Cargo.lock", "rust-tops.lock"],
        "{text}"
    );
}

#[test]
fn a_members_own_files_win() {
    let workspace = Workspace::new("own");
    let member = workspace.member();
    put(&member.join("rust-tops.lock"), &lock("0.18.9"));
    put(&member.join("rust-toolchain"), "stable\n");
    put(
        &member.join(".github/workflows/own.yaml"),
        "on: push\njobs:\n  a:\n    steps: []\n",
    );
    workspace.git(&["add", "-A"]);
    workspace.git(&["commit", "-q", "-m", "two"]);
    let (text, cases) = workspace.gate();
    assert!(!text.contains(STALE), "{text}");
    assert_eq!(
        read_by(&cases, "clippy_toolchain_pinned"),
        ["rust-toolchain"],
        "{text}"
    );
    assert_eq!(
        read_by(&cases, "msrv_enforced"),
        [".github/workflows/own.yaml"],
        "{text}"
    );
    assert_eq!(
        read_by(&cases, "lock_honesty"),
        ["Cargo.lock", "m/rust-tops.lock"],
        "{text}"
    );
}

#[test]
fn nothing_above_the_workspace_root_is_read() {
    let workspace = Workspace::new("above");
    let repo = workspace.repo();
    fs::remove_file(repo.join("rust-tops.lock")).expect("remove");
    fs::remove_file(repo.join("rust-toolchain.toml")).expect("remove");
    fs::remove_dir_all(repo.join(".github")).expect("remove");
    put(&workspace.root.join("rust-tops.lock"), &lock("0.0.1"));
    put(&workspace.root.join("rust-toolchain"), "1.99.1\n");
    put(&workspace.root.join(".github/workflows/up.yml"), WORKFLOW);
    let (text, cases) = workspace.gate();
    assert!(!text.contains("tool-mismatch"), "{text}");
    assert_eq!(
        read_by(&cases, "clippy_toolchain_pinned"),
        ["rust-toolchain.toml (absent)", ".github/workflows (absent)"],
        "{text}"
    );
}
