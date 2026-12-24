//! `cargo tops doctor`, against shims on `PATH` and a real git repository.
//!
//! Each test makes its own scratch directory under the system temp dir and
//! removes only that. The shim directory is first on `PATH`; the system
//! directories after it supply `sh` and `git`.
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

mod support {
    pub(crate) mod scratch;
}

use serde_json::{json, Value};

const NO_SKILLS_NOTE: &str = "skills no rust-tops-* skills mounted";

struct Scratch {
    root: PathBuf,
    _scratch: support::scratch::Scratch,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
    }
}

const CARGO_SHIM: &str = "#!/bin/sh
if [ \"$1\" = --version ]; then echo 'cargo 1.99.1 (shim)'; exit 0; fi
sub=\"$1\"; shift
[ -x \"${0%/*}/cargo-$sub\" ] || exit 101
exec \"${0%/*}/cargo-$sub\" \"$@\"
";

impl Scratch {
    /// A repo `doctor` has nothing to say against.
    fn clean(name: &str) -> Self {
        let guard =
            support::scratch::Scratch::temp(&format!("cargo-tops-doctor-{name}")).expect("scratch");
        let root = guard.0.clone();
        fs::create_dir_all(root.join("bin")).expect("mkdir bin");
        fs::create_dir_all(root.join("repo")).expect("mkdir repo");
        let scratch = Scratch {
            root,
            _scratch: guard,
        };
        scratch.script("cargo", CARGO_SHIM);
        scratch.tool("rustc", "rustc 1.99.1 (shim)");
        scratch.tool("cargo-nextest", "cargo-nextest 0.9.145");
        scratch.tool("cargo-llvm-cov", "cargo-llvm-cov 0.9.1");
        scratch.tool("cargo-crap", "cargo-crap 0.9.0");
        scratch.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.99.1\"\n");
        scratch.lock("rustc = \"1.99.1\"\ncargo-nextest = \"0.9.145\"\nproptest = \"1\"\n");
        scratch.write("AGENTS.md", "See [the notes](docs/notes.md).\n");
        scratch.write("docs/notes.md", "notes\n");
        scratch.instance("");
        scratch.git(&["init", "-q", "-b", "main"]);
        scratch.git(&["add", "-A"]);
        scratch.git(&["commit", "-q", "-m", "one"]);
        scratch.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        scratch.git(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ]);
        scratch
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn script(&self, name: &str, body: &str) {
        let path = self.root.join("bin").join(name);
        fs::write(&path, body).expect("write shim");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod shim");
    }

    fn tool(&self, name: &str, line: &str) {
        self.script(name, &format!("#!/bin/sh\nprintf '%s\\n' '{line}'\n"));
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.repo().join(rel);
        fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }

    /// `rust-tops.yaml` for a `library-core` crate in `rel`, as `init` writes it.
    fn instance(&self, rel: &str) -> String {
        let made = self.root.join("init");
        fs::remove_dir_all(&made).ok();
        fs::create_dir_all(&made).expect("mkdir");
        let init = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
            .args([
                "tops",
                "init",
                "--class",
                "library-core",
                "--name",
                "x",
                "--path",
            ])
            .arg(&made)
            .env("HOME", &self.root)
            .output()
            .expect("spawn init");
        assert!(init.status.success(), "{init:?}");
        let yaml = fs::read_to_string(made.join("rust-tops.yaml")).expect("yaml");
        self.write(&format!("{rel}rust-tops.yaml"), &yaml);
        yaml
    }

    /// Shims for the tools a `library-core` gate runs up to tier 1.
    fn gate_tools(&self) {
        self.tool("cargo-clippy", "clippy 0.1.99");
        self.tool("cargo-fmt", "rustfmt 1.10.0-stable");
        self.tool("cargo-deny", "cargo-deny 0.18.9");
        self.tool("cargo-mutants", "cargo-mutants 27.1.0");
    }

    /// A `cargo metadata` that names `root` and the manifests under it.
    fn metadata(&self, root: &Path, members: &[&str]) {
        let root = root.canonicalize().expect("canonical");
        let packages: Vec<Value> = members
            .iter()
            .map(|member| json!({ "manifest_path": root.join(member).join("Cargo.toml") }))
            .collect();
        let doc = json!({ "workspace_root": root, "packages": packages });
        self.tool("cargo-metadata", &doc.to_string());
    }

    fn lock(&self, pins: &str) {
        self.write("rust-tops.lock", &format!("[tools]\n{pins}"));
    }

    fn remove(&self, rel: &str) {
        fs::remove_file(self.repo().join(rel)).expect("remove");
    }

    fn git(&self, args: &[&str]) {
        git_in(&self.repo(), &self.root, args);
    }

    /// `cargo tops`, with the shims first on `PATH` and every home in the
    /// scratch directory.
    fn tops(&self) -> Command {
        let search = std::env::join_paths([
            self.root.join("bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("PATH");
        let mut tops = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
        tops.arg("tops")
            .env("PATH", search)
            .env("HOME", &self.root)
            .env("RUSTUP_HOME", self.root.join("rustup"))
            .env("RUSTUP_AUTO_INSTALL", "1")
            .env_remove("RUSTUP_TOOLCHAIN")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CEILING_DIRECTORIES", &self.root);
        tops
    }

    fn run_at(&self, path: &Path, args: &[&str]) -> Output {
        self.tops()
            .args(["doctor", "--path"])
            .arg(path)
            .args(args)
            .output()
            .expect("spawn cargo-tops doctor")
    }

    /// The exit code and the `--json` object.
    fn json(&self, args: &[&str]) -> (i32, Value) {
        self.json_at("", args)
    }

    /// [`Scratch::json`] with `--path` at `rel` under the repo.
    fn json_at(&self, rel: &str, args: &[&str]) -> (i32, Value) {
        let mut all = args.to_vec();
        all.push("--json");
        let out = self.run_at(&self.repo().join(rel), &all);
        let doc: Value = serde_json::from_slice(&out.stdout).expect("one JSON object");
        let code = out.status.code().expect("an exit code");
        assert_eq!(at(&doc, "/exit_code"), code, "{doc}");
        assert_eq!(at(&doc, "/schema"), 1, "{doc}");
        (code, doc)
    }

    /// Every file under the repo, `.git` included, with its bytes.
    fn tree(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut open = vec![self.repo()];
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

fn git_in(dir: &Path, home: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .output()
        .expect("spawn git");
    assert!(out.status.success(), "{args:?}: {out:?}");
}

/// The value at `pointer`, or null.
fn at(doc: &Value, pointer: &str) -> Value {
    doc.pointer(pointer).cloned().unwrap_or_default()
}

/// The string at `pointer`.
fn text_at(doc: &Value, pointer: &str) -> String {
    at(doc, pointer).as_str().expect("a string").to_string()
}

fn rows(doc: &Value, pointer: &str) -> Vec<Value> {
    at(doc, pointer).as_array().expect("an array").clone()
}

fn first(doc: &Value) -> String {
    findings(doc).into_iter().next().expect("a finding")
}

/// Each `info` line as `check detail`.
fn info(doc: &Value) -> Vec<String> {
    rows(doc, "/info")
        .iter()
        .map(|row| format!("{} {}", text_at(row, "/check"), text_at(row, "/detail")))
        .collect()
}

/// Each finding as `check status detail`.
fn findings(doc: &Value) -> Vec<String> {
    rows(doc, "/findings")
        .iter()
        .map(|finding| {
            let field = |name: &str| text_at(finding, name);
            assert!(!field("/fix").is_empty(), "{finding}");
            let (check, status) = (field("/check"), field("/status"));
            format!("{check} {status} {}", field("/detail"))
        })
        .collect()
}

/// The fix of the finding whose detail holds `part`.
fn fix_of(doc: &Value, part: &str) -> String {
    let all = rows(doc, "/findings");
    let found = all
        .iter()
        .find(|finding| text_at(finding, "/detail").contains(part))
        .expect("a finding with that detail");
    text_at(found, "/fix")
}

#[test]
fn a_clean_repo_exits_0_lists_each_check_and_writes_nothing() {
    let repo = Scratch::clean("clean");
    let before = repo.tree();
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 0, "{doc}");
    assert_eq!(at(&doc, "/findings"), json!([]));
    let passed: Vec<String> = rows(&doc, "/ok")
        .iter()
        .map(|row| format!("{} {}", text_at(row, "/check"), text_at(row, "/detail")))
        .collect();
    assert_eq!(
        passed,
        [
            "instance rust-tops.yaml loads",
            "toolchain rustc 1.99.1 matches rust-toolchain 1.99.1",
            "toolchain cargo 1.99.1 matches rust-toolchain 1.99.1",
            "tool-pin rustc 1.99.1 matches rust-tops.lock 1.99.1",
            "tool-pin cargo-nextest 0.9.145 matches rust-tops.lock 0.9.145",
            "base-ref origin/main (from origin/HEAD)",
            "link AGENTS.md: 1 relative link(s) resolve",
        ]
    );
    assert_eq!(
        info(&doc),
        [
            "tool-pin clippy: no pin in rust-tops.lock",
            "tool-pin rustfmt: no pin in rust-tops.lock",
            "tool-pin cargo-llvm-cov: no pin in rust-tops.lock",
            "tool-pin cargo-mutants: no pin in rust-tops.lock",
            "tool-pin cargo-deny: no pin in rust-tops.lock",
            "tool-pin proptest: a library or name, not a tool on PATH",
            "skills no rust-tops-* skills mounted",
        ]
    );
    assert_eq!(repo.tree(), before);
}

#[test]
fn the_json_object_has_the_same_keys_with_and_without_findings() {
    let repo = Scratch::clean("keys");
    let keys = |value: &Value| {
        let object = value.as_object().expect("object");
        object.keys().cloned().collect::<Vec<_>>()
    };
    let (_, clean) = repo.json(&[]);
    assert_eq!(
        keys(&clean),
        ["exit_code", "findings", "info", "ok", "schema"]
    );
    assert_eq!(keys(&at(&clean, "/info/0")), ["check", "detail"]);
    repo.remove("docs/notes.md");
    let (_, dirty) = repo.json(&[]);
    assert_eq!(keys(&dirty), keys(&clean));
    assert_eq!(
        keys(&at(&dirty, "/findings/0")),
        ["check", "detail", "fix", "status"]
    );
    assert_eq!(keys(&at(&dirty, "/ok/0")), ["check", "detail"]);
}

#[test]
fn the_text_report_lists_passes_then_findings_with_their_fixes() {
    let repo = Scratch::clean("text");
    repo.remove("docs/notes.md");
    let out = repo.run_at(&repo.repo(), &[]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.starts_with(
            "ok       instance: rust-tops.yaml loads\nok       toolchain: rustc 1.99.1"
        ),
        "{text}"
    );
    assert!(
        text.contains("\ninfo     tool-pin: proptest: a library or name, not a tool on PATH\n"),
        "{text}"
    );
    assert!(
        text.ends_with(
            "finding  link: [repo] AGENTS.md:1: docs/notes.md is not there\n         \
             fix: link to a file in the repo, or to a pinned URL\n\
             doctor: 1 finding(s), exit 1\n"
        ),
        "{text}"
    );
}

/// No toolchain file, an instance that no longer loads, and a lock with a pin
/// that is not a version beside pins the tools do not match.
fn leave_as_an_older_kit_did(repo: &Scratch) {
    repo.remove("rust-toolchain.toml");
    repo.write("rust-tops.yaml", "protocol: 3\n");
    repo.lock(
        "rustc = \"1.98.0\"\ncargo = \"1.98.0\"\ncargo-llvm-cov = \"cargo-llvm-cov\"\n\
         cargo-crap = \"0.5.0\"\ncargo-fuzz = \"0.13.2\"\nmsrv = \"1.89.0\"\n",
    );
}

/// The shape of a repo adopted by an older kit: a pin that is not a version,
/// pins behind and ahead of the tools, a tool that is not installed, and no
/// toolchain file. Its instance no longer loads, so every pin is judged.
#[test]
fn one_bad_pin_hides_no_other() {
    let repo = Scratch::clean("old-lock");
    leave_as_an_older_kit_did(&repo);
    let (before, (code, doc)) = (repo.tree(), repo.json(&[]));
    assert_eq!(code, 2, "{doc}");
    assert!(first(&doc).starts_with("instance config "), "{doc}");
    assert_eq!(
        findings(&doc).split_off(1),
        [
            "tool-pin repo [tools] cargo-llvm-cov = \"cargo-llvm-cov\": a pin is dot-separated digits such as \"0.9.0\" or \"0.9\"",
            "toolchain repo no rust-toolchain.toml or rust-toolchain applies",
            "tool-pin environment rustc: rust-tops.lock says 1.98.0, found 1.99.1",
            "tool-pin environment cargo-crap: rust-tops.lock says 0.5.0, found 0.9.0",
            "tool-pin environment cargo-fuzz: rust-tops.lock says 0.13.2, `cargo fuzz --version` exited 101",
            "tool-pin environment cargo: rust-tops.lock says 1.98.0, found 1.99.1",
        ]
    );
    assert_eq!(
        info(&doc),
        [
            "tool-pin msrv: not a tool rust-tops knows, not checked",
            NO_SKILLS_NOTE
        ]
    );
    for (part, fix) in [
        (
            "cargo-llvm-cov",
            "write cargo-llvm-cov = \"0.9.1\", the version installed here",
        ),
        (
            "cargo-crap",
            "run `cargo install --locked cargo-crap --version 0.5.0`, or change the pin",
        ),
        (
            "cargo-fuzz",
            "run `cargo install --locked cargo-fuzz --version 0.13.2`",
        ),
    ] {
        assert_eq!(fix_of(&doc, part), fix);
    }
    assert_eq!(repo.tree(), before);
}

#[test]
fn a_pin_that_is_not_a_version_is_a_repo_finding_with_a_fix() {
    let repo = Scratch::clean("bad-absent");
    repo.lock("cargo-fuzz = \"latest\"\ncargo-deny = 3\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        fix_of(&doc, "cargo-fuzz"),
        "write cargo-fuzz as a version such as \"0.9.0\""
    );
    assert!(findings(&doc)
        .iter()
        .any(|line| line.starts_with("tool-pin repo ") && line.contains("a pin is a string")));
}

#[test]
fn only_the_tools_the_layers_up_to_max_tier_need_are_judged() {
    let repo = Scratch::clean("tiers");
    repo.gate_tools();
    repo.instance("");
    repo.lock(
        "rustc = \"1.99.1\"\nclippy = \"1.99.1\"\ncargo-nextest = \"0.9.145\"\n\
         cargo-mutants = \"1.0.0\"\ncargo-fuzz = \"0.12\"\nkani-verifier = \"0.68.0\"\n",
    );
    let (code, doc) = repo.json(&["--max-tier", "0"]);
    assert_eq!(code, 0, "{doc}");
    assert_eq!(
        info(&doc),
        [
            "tool-pin rustfmt: no pin in rust-tops.lock",
            "tool-pin cargo-llvm-cov: no pin in rust-tops.lock",
            "tool-pin cargo-deny: no pin in rust-tops.lock",
            "tool-pin cargo-fuzz 0.12: not needed at tier 0",
            "tool-pin cargo-mutants 1.0.0: not needed at tier 0",
            "tool-pin kani-verifier 0.68.0: not needed at tier 0",
            "skills no rust-tops-* skills mounted",
        ]
    );
    // The default is tier 1, which runs mutation.
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    assert_eq!(
        findings(&doc),
        ["tool-pin environment cargo-mutants: rust-tops.lock says 1.0.0, found 27.1.0"]
    );
    let (_, doc) = repo.json(&["--max-tier", "4"]);
    let all = findings(&doc);
    for key in ["cargo-fuzz", "kani-verifier"] {
        assert!(
            all.iter().any(|line| line.contains(key)),
            "{key} at tier 4: {doc}"
        );
    }
}

#[test]
fn the_cargo_pin_is_judged_whenever_rustc_is() {
    let repo = Scratch::clean("cargo");
    repo.gate_tools();
    let yaml = repo.instance("");
    repo.lock("cargo = \"1.0.0\"\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    // The disagreement with the toolchain file stands whatever the tier needs.
    let named = "toolchain repo rust-tops.lock pins cargo 1.0.0, and rust-toolchain says 1.99.1";
    assert_eq!(
        findings(&doc),
        [
            named,
            "tool-pin environment cargo: rust-tops.lock says 1.0.0, found 1.99.1"
        ]
    );
    assert!(
        !info(&doc)
            .iter()
            .any(|line| line.starts_with("tool-pin cargo:")),
        "{doc}"
    );
    // Neither layer that needs `rustc` is on.
    let off = ["static-lint", "doc"].iter().fold(yaml, |text, id| {
        text.replacen(
            &format!("enabled: true\n    id: \"{id}\""),
            &format!("enabled: false\n    id: \"{id}\""),
            1,
        )
    });
    repo.write("rust-tops.yaml", &off);
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(findings(&doc), [named]);
    assert!(
        info(&doc).contains(&"tool-pin cargo 1.0.0: not needed at tier 1".into()),
        "{doc}"
    );
}

#[test]
fn a_workspace_root_with_no_instance_is_read_through_its_members() {
    let repo = Scratch::clean("members");
    repo.gate_tools();
    repo.remove("rust-tops.yaml");
    repo.instance("crates/a/");
    repo.write("crates/b/Cargo.toml", "");
    repo.lock("rustc = \"1.99.1\"\ncargo-fuzz = \"0.12\"\n");
    repo.metadata(&repo.repo(), &["crates/b", "crates/a"]);
    let before = repo.tree();
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 0, "{doc}");
    assert!(
        at(&doc, "/ok")
            .to_string()
            .contains("crates/a/rust-tops.yaml loads"),
        "{doc}"
    );
    assert!(info(&doc).contains(&"tool-pin cargo-fuzz 0.12: not needed at tier 1".into()));
    assert_eq!(repo.tree(), before);
    // A member whose instance does not load, and no other: every pin is judged.
    repo.write("crates/a/rust-tops.yaml", "protocol: 3\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 2, "{doc}");
    assert!(first(&doc).starts_with("instance config "), "{doc}");
    assert_eq!(
        fix_of(&doc, "rust-tops.yaml"),
        "correct crates/a/rust-tops.yaml until `cargo tops check` passes"
    );
    assert!(
        findings(&doc)
            .iter()
            .any(|line| line.contains("cargo-fuzz")),
        "{doc}"
    );
}

#[test]
fn the_instance_here_and_every_members_are_judged_together() {
    let repo = Scratch::clean("union");
    repo.gate_tools();
    let yaml = repo.instance("crates/a/");
    let on = "    enabled: true\n    id: \"mutation\"";
    assert!(yaml.contains(on), "{yaml}");
    // The root runs no mutation; the member does.
    repo.write(
        "rust-tops.yaml",
        &yaml.replacen(on, "    enabled: false\n    id: \"mutation\"", 1),
    );
    repo.lock("cargo-mutants = \"1.0.0\"\n");
    repo.metadata(&repo.repo(), &[""]);
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 0, "{doc}");
    assert!(info(&doc).contains(&"tool-pin cargo-mutants 1.0.0: not needed at tier 1".into()));
    repo.metadata(&repo.repo(), &["", "crates/a"]);
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    let loads: Vec<String> = rows(&doc, "/ok")
        .iter()
        .filter(|row| text_at(row, "/check") == "instance")
        .map(|row| text_at(row, "/detail"))
        .collect();
    assert_eq!(
        loads,
        ["rust-tops.yaml loads", "crates/a/rust-tops.yaml loads"]
    );
}

#[test]
fn no_instance_anywhere_is_config_with_a_hint_and_judges_no_tool() {
    let repo = Scratch::clean("none");
    repo.remove("rust-tops.yaml");
    repo.write("crates/a/Cargo.toml", "");
    // Neither pin would match its tool.
    repo.lock("cargo-crap = \"0.0.1\"\ncargo-fuzz = \"0.12\"\n");
    let said = "instance config no rust-tops.yaml here or in a member of a workspace rooted here";
    // No workspace, one with no instance, and another directory's workspace.
    for metadata in [None, Some(("repo", "crates/a")), Some(("", "repo"))] {
        if let Some((root, member)) = metadata {
            repo.metadata(&repo.root.join(root), &[member]);
        }
        let (code, doc) = repo.json(&[]);
        assert_eq!(code, 2, "{doc}");
        assert_eq!(findings(&doc), [said], "{metadata:?}");
        assert_eq!(
            fix_of(&doc, "rust-tops.yaml"),
            "run `cargo tops adopt` at the workspace root, or `cargo tops init` in the crate"
        );
        assert_eq!(
            info(&doc),
            [
                "tool-pin cargo-crap 0.0.1: no instance to judge it by",
                "tool-pin cargo-fuzz 0.12: no instance to judge it by",
                "skills no rust-tops-* skills mounted",
            ]
        );
    }
}

#[test]
fn no_instance_and_no_lock_are_both_said_whatever_workspace_is_named() {
    let repo = Scratch::clean("neither");
    repo.remove("rust-tops.yaml");
    repo.remove("rust-tops.lock");
    let both = [
        "instance config no rust-tops.yaml here or in a member of a workspace rooted here",
        "lock repo no rust-tops.lock",
    ];
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 2, "{doc}");
    assert_eq!(findings(&doc), both);
    // A workspace that does not hold the directory lends it no lock.
    let other = repo.root.join("other");
    fs::create_dir(&other).expect("mkdir");
    fs::write(repo.root.join("rust-tops.lock"), "[tools]\n").expect("write");
    repo.metadata(&other, &[""]);
    let (_, doc) = repo.json(&[]);
    assert_eq!(findings(&doc), both);
}

#[test]
fn the_toolchain_pin_is_held_to_the_tools_and_to_the_lock() {
    let repo = Scratch::clean("toolchain");
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.98\"\n");
    repo.lock("rustc = \"1.99.1\"\nclippy = \"1.98.0\"\nrustfmt = \"1\"\n");
    // `clippy` and `rustfmt` are longer and shorter forms of the channel.
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    let all = findings(&doc);
    assert_eq!(
        all.iter()
            .filter(|line| line.starts_with("toolchain"))
            .collect::<Vec<_>>(),
        [
            "toolchain environment rustc: rust-toolchain says 1.98, found 1.99.1",
            "toolchain environment cargo: rust-toolchain says 1.98, found 1.99.1",
            "toolchain repo rust-tops.lock pins rustc 1.99.1, and rust-toolchain says 1.98",
        ]
    );
}

#[test]
fn a_channel_that_is_not_a_version_or_not_there_is_named() {
    let repo = Scratch::clean("channel");
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert!(first(&doc).ends_with("channel stable is not a version"));
    repo.write("rust-toolchain.toml", "[toolchain]\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 2, "{doc}");
    assert!(first(&doc).ends_with("rust-toolchain.toml names no channel"));
}

#[test]
fn a_lock_that_is_absent_unreadable_or_unusable_is_named() {
    let repo = Scratch::clean("lock");
    repo.remove("rust-tops.lock");
    let (code, doc) = repo.json(&[]);
    assert_eq!(
        (code, findings(&doc)),
        (1, vec!["lock repo no rust-tops.lock".into()])
    );
    for (text, said) in [
        ("[tool]\nrustc = \"1\"\n", "has no [tools] table"),
        ("[tools\n", "rust-tops.lock: parse"),
        ("tools = 3\n", "[tools] must be a table"),
    ] {
        repo.write("rust-tops.lock", text);
        let (code, doc) = repo.json(&[]);
        assert_eq!(code, 2, "{doc}");
        assert!(first(&doc).contains(said), "{said}: {doc}");
    }
    repo.remove("rust-tops.lock");
    fs::create_dir(repo.repo().join("rust-tops.lock")).expect("mkdir");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 2, "{doc}");
    assert!(first(&doc).starts_with("lock config read rust-tops.lock: "));
}

#[test]
fn the_base_ref_comes_from_the_flag_then_the_instance_then_origin_head() {
    let repo = Scratch::clean("base");
    let (code, doc) = repo.json(&["--base", "no-such-ref"]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["base-ref repo --base names no-such-ref, which is not a commit"]
    );
    repo.git(&["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"]);
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert!(first(&doc).starts_with("base-ref repo no base ref: --base: not given; "));
    let (code, doc) = repo.json(&["--base", "main"]);
    assert_eq!(code, 0, "{doc}");
    assert!(at(&doc, "/ok").to_string().contains("main (from --base)"));
}

#[test]
fn a_loading_instance_supplies_gates_base_ref_and_a_broken_one_is_config() {
    let repo = Scratch::clean("instance");
    repo.gate_tools();
    let yaml = repo.instance("");
    assert!(yaml.contains("\ngates:\n"), "{yaml}");
    repo.write(
        "rust-tops.yaml",
        &yaml.replacen("\ngates:\n", "\ngates:\n  base_ref: gone\n", 1),
    );
    repo.lock("rustc = \"1.99.1\"\n");
    let (_, doc) = repo.json(&[]);
    assert!(
        at(&doc, "/ok").to_string().contains("rust-tops.yaml loads"),
        "{doc}"
    );
    assert!(findings(&doc)
        .contains(&"base-ref repo gates.base_ref names gone, which is not a commit".into()));
    repo.write("rust-tops.yaml", "protocol: 3\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 2, "{doc}");
    assert!(first(&doc).starts_with("instance config "), "{doc}");
    assert_eq!(
        fix_of(&doc, "rust-tops.yaml"),
        "correct rust-tops.yaml until `cargo tops check` passes"
    );
    // Said the same in every clone of the repo.
    let here = repo.root.canonicalize().expect("canonical");
    assert!(
        !doc.to_string().contains(&here.display().to_string()),
        "{doc}"
    );
}

#[test]
fn a_shallow_clone_is_named() {
    let repo = Scratch::clean("shallow");
    repo.write("more.md", "two\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "two"]);
    let full = repo.root.join("full");
    fs::rename(repo.repo(), &full).expect("move");
    let url = format!("file://{}", full.display());
    git_in(
        &repo.root,
        &repo.root,
        &["clone", "-q", "--depth", "1", &url, "repo"],
    );
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["base-ref repo the clone is shallow, so a merge base may not be found"]
    );
}

#[test]
fn every_agent_file_is_read_and_only_dangling_relative_links_are_findings() {
    let repo = Scratch::clean("links");
    repo.write(
        "AGENTS.md",
        "[u](https://x.test/PROTOCOL.md) [a](#top) `[c](code.md)`\n[p](PROTOCOL.md)\n[root](/docs/notes.md) [gone](/nope.md)\n",
    );
    repo.write("CLAUDE.md", "[n](docs/notes.md#x)\n[p](./POLICIES.md)\n");
    repo.write("RUST-TOPS.md", "[r]: docs/REVIEW.md\n[s]: spec.md\n");
    repo.write("docs/REVIEW.md", "[n](notes.md)\n\n[p](../PROTOCOL.md)\n");
    let before = repo.tree();
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        [
            "link repo AGENTS.md:2: PROTOCOL.md is not there",
            "link repo AGENTS.md:3: /nope.md is not there",
            "link repo CLAUDE.md:2: ./POLICIES.md is not there",
            "link repo RUST-TOPS.md:2: spec.md is not there",
            "link repo docs/REVIEW.md:3: ../PROTOCOL.md is not there",
        ]
    );
    assert_eq!(repo.tree(), before);
}

#[test]
fn an_agent_file_that_cannot_be_read_is_config() {
    let repo = Scratch::clean("unreadable");
    fs::create_dir(repo.repo().join("CLAUDE.md")).expect("mkdir");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 2, "{doc}");
    assert!(
        first(&doc).starts_with("link config read CLAUDE.md: "),
        "{doc}"
    );
}

#[test]
fn a_path_that_is_not_a_directory_exits_2_with_the_same_object() {
    let repo = Scratch::clean("nodir");
    let gone = repo.root.join("gone");
    let out = repo.run_at(&gone, &["--json"]);
    assert_eq!(out.status.code(), Some(2));
    let doc: Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(
        findings(&doc),
        [format!("path config {} is not a directory", gone.display())]
    );
    let file = repo.repo().join("AGENTS.md");
    let out = repo.run_at(&file, &["--json"]);
    assert_eq!(out.status.code(), Some(2));
    let doc: Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(
        findings(&doc),
        [format!("path config {} is not a directory", file.display())]
    );
}

/// Stands for a `rustup` proxy of a toolchain the host lacks: unless installs
/// are off it writes into `RUSTUP_HOME`, as an install would.
const ABSENT_PROXY: &str = "#!/bin/sh
if [ \"$RUSTUP_AUTO_INSTALL\" != 0 ]; then : > \"$RUSTUP_HOME/partial\"; echo 'rustc 1.97.0'; exit 0; fi
echo \"error: toolchain '1.97.0' is not installed\" >&2
exit 1
";

/// `rustup` before 1.28.1, ignoring `RUSTUP_AUTO_INSTALL=0`.
const OLD_RUSTUP: &str = "#!/bin/sh
if [ \"$1\" = --version ]; then echo 'rustup 1.26.0 (stub)'; exit 0; fi
if [ \"$1 $2\" = 'toolchain list' ]; then echo '1.99.1-aarch64-apple-darwin (default)'; exit 0; fi
exit 1
";

/// `rustup` from 1.28.1 on: the preflight needs only `--version`.
const MODERN_RUSTUP: &str = "#!/bin/sh
if [ \"$1\" = --version ]; then echo 'rustup 1.28.1 (stub)'; exit 0; fi
echo \"$*\" >> \"$HOME/rustup-other\"
exit 1
";

#[test]
fn a_modern_rustup_is_allowed_and_the_proxy_never_installs() {
    let repo = Scratch::clean("modern-rustup");
    repo.script("rustup", MODERN_RUSTUP);
    repo.script("rustc", ABSENT_PROXY);
    repo.script("cargo", ABSENT_PROXY);
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.97.0\"\n");
    repo.lock("rustc = \"1.97.0\"\n");
    fs::create_dir(repo.root.join("rustup")).expect("mkdir");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    let said = findings(&doc).join("\n");
    assert!(said.contains("`rustc --version` exited 1"), "{said}");
    assert!(!said.contains("rustup 1.28.1"), "{said}");
    assert!(!repo.root.join("rustup-other").exists());
    assert!(!repo.root.join("rustup/partial").exists());
}

fn old_rustup_repo(name: &str) -> Scratch {
    let repo = Scratch::clean(name);
    repo.script("rustup", OLD_RUSTUP);
    repo.script(
        "rustc",
        "#!/bin/sh\n: > \"$HOME/download-sentinel\"\necho 'rustc 1.97.0'\n",
    );
    repo.script(
        "cargo",
        "#!/bin/sh\n: > \"$HOME/download-sentinel\"\nexit 1\n",
    );
    repo
}

#[test]
fn an_old_rustup_reports_the_missing_toolchain_without_running_a_proxy() {
    let repo = old_rustup_repo("old-rustup");
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.97.0\"\n");
    repo.lock("rustc = \"1.97.0\"\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    let said = findings(&doc).join("\n");
    for want in [
        "1.97.0",
        "rustup 1.26.0",
        "rustup 1.28.1+",
        "rustup toolchain install 1.97.0",
    ] {
        assert!(said.contains(want), "{want}: {doc}");
    }
    assert!(!repo.root.join("download-sentinel").exists());
}

#[test]
fn an_ambient_rustup_toolchain_is_guarded_too() {
    let repo = old_rustup_repo("ambient-rustup");
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.99.1\"\n");
    repo.lock("rustc = \"1.99.1\"\n");
    let out = repo
        .tops()
        .env("RUSTUP_TOOLCHAIN", "1.80.0")
        .args(["doctor", "--path"])
        .arg(repo.repo())
        .arg("--json")
        .output()
        .expect("spawn cargo-tops doctor");
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).expect("JSON");
    let said = findings(&doc).join("\n");
    for want in ["1.80.0", "rustup 1.26.0", "rustup 1.28.1+"] {
        assert!(said.contains(want), "{want}: {doc}");
    }
    assert!(!repo.root.join("download-sentinel").exists());
}

#[test]
fn a_toolchain_the_host_lacks_is_reported_and_nothing_is_installed() {
    let repo = Scratch::clean("absent");
    repo.script("rustc", ABSENT_PROXY);
    repo.script("cargo", ABSENT_PROXY);
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.97.0\"\n");
    repo.lock("rustc = \"1.97.0\"\n");
    let home = repo.root.join("rustup");
    fs::create_dir(&home).expect("mkdir");
    let written = || fs::read_dir(&home).expect("read dir").count();
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    assert_eq!(
        first(&doc),
        "toolchain environment rustc: rust-toolchain says 1.97.0, `rustc --version` exited 1"
    );
    assert_eq!(
        fix_of(&doc, "rust-toolchain says 1.97.0"),
        "run `rustup toolchain install 1.97.0 --component \
         clippy,rustfmt,llvm-tools-preview`"
    );
    assert_eq!(written(), 0);
    // `lock --verify` and `lock --write` ask the same way.
    for (flag, code) in [("--verify", 3), ("--write", 0)] {
        let out = repo
            .tops()
            .args(["lock", flag, "--path"])
            .arg(repo.repo())
            .output()
            .expect("spawn cargo-tops lock");
        assert_eq!(out.status.code(), Some(code), "{flag}: {out:?}");
        assert_eq!(written(), 0, "{flag}");
    }
}

/// A virtual root whose member `a` has a lock of its own and `b` has none.
fn two_members(name: &str) -> Scratch {
    let repo = Scratch::clean(name);
    repo.gate_tools();
    repo.remove("rust-tops.yaml");
    repo.instance("crates/a/");
    repo.instance("crates/b/");
    repo.metadata(&repo.repo(), &["crates/a", "crates/b"]);
    // Says what the file in the directory it is asked in says.
    repo.script(
        "cargo-nextest",
        "#!/bin/sh\nif [ -f nextest.txt ]; then cat nextest.txt; else echo 'cargo-nextest 0.9.145'; fi\n",
    );
    repo.lock("rustc = \"1.99.1\"\ncargo-nextest = \"0.9.145\"\n");
    repo.write(
        "crates/a/rust-tops.lock",
        "[tools]\nrustc = \"1.98.0\"\ncargo-nextest = \"0.0.1\"\ncargo-crap = \"crap\"\n",
    );
    repo
}

#[test]
fn each_member_is_held_to_the_nearest_lock_and_the_finding_names_it() {
    let repo = two_members("nearest");
    let before = repo.tree();
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    assert_eq!(
        findings(&doc),
        [
            "tool-pin repo crates/a/rust-tops.lock: [tools] cargo-crap = \"crap\": a pin is dot-separated digits such as \"0.9.0\" or \"0.9\"",
            "toolchain repo crates/a/rust-tops.lock pins rustc 1.98.0, and rust-toolchain says 1.99.1",
            "tool-pin environment rustc: crates/a/rust-tops.lock says 1.98.0, found 1.99.1",
            "tool-pin environment cargo-nextest: crates/a/rust-tops.lock says 0.0.1, found 0.9.145",
        ]
    );
    // The root lock is `b`'s.
    assert!(at(&doc, "/ok")
        .to_string()
        .contains("cargo-nextest 0.9.145 matches rust-tops.lock 0.9.145"));
    let noted = info(&doc);
    assert!(
        noted
            .contains(&"tool-pin crates/a/rust-tops.lock: clippy: no pin in rust-tops.lock".into()),
        "{doc}"
    );
    // A pin that is there and is not a version is not also called absent.
    assert!(
        !noted
            .iter()
            .any(|line| line.contains("a/rust-tops.lock: cargo-crap")),
        "{doc}"
    );
    assert_eq!(repo.tree(), before);
}

#[test]
fn a_members_tools_are_asked_where_its_own_lock_is_and_its_toolchain_applies() {
    let repo = two_members("where");
    repo.write(
        "crates/a/rust-tops.lock",
        "[tools]\nrustc = \"1.98\"\ncargo-nextest = \"0.0.1\"\n",
    );
    repo.write("crates/a/nextest.txt", "cargo-nextest 0.0.1\n");
    repo.write(
        "crates/a/rust-toolchain.toml",
        "[toolchain]\nchannel = \"1.98\"\n",
    );
    let (_, doc) = repo.json(&[]);
    assert!(
        at(&doc, "/ok")
            .to_string()
            .contains("cargo-nextest 0.0.1 matches crates/a/rust-tops.lock 0.0.1"),
        "{doc}"
    );
    // The lock agrees with the member's own toolchain file.
    assert_eq!(
        findings(&doc),
        ["tool-pin environment rustc: crates/a/rust-tops.lock says 1.98, found 1.99.1"]
    );
}

#[test]
fn path_at_a_member_reads_up_to_the_workspace_root_and_no_further() {
    let repo = two_members("climb");
    repo.write("crates/b/nextest.txt", "cargo-nextest 7.7.7\n");
    let (code, doc) = repo.json_at("crates/b", &[]);
    assert_eq!(code, 3, "{doc}");
    // A lock above the directory is judged with the directory's tools.
    assert_eq!(
        findings(&doc),
        ["tool-pin environment cargo-nextest: ../../rust-tops.lock says 0.9.145, found 7.7.7"]
    );
    // Its own lock wins over the root's.
    let (_, doc) = repo.json_at("crates/a", &[]);
    assert!(
        findings(&doc)
            .iter()
            .any(|line| line.ends_with("cargo-nextest: rust-tops.lock says 0.0.1, found 0.9.145")),
        "{doc}"
    );
    // A lock above the workspace root is not read.
    repo.remove("rust-tops.lock");
    fs::write(repo.root.join("rust-tops.lock"), "[tools]\nrustc = \"1\"\n").expect("write");
    let (code, doc) = repo.json_at("crates/b", &[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(findings(&doc), ["lock repo no rust-tops.lock"]);
    let (_, doc) = repo.json(&[]);
    assert!(
        findings(&doc).contains(
            &"lock repo no rust-tops.lock applies to crates/b/rust-tops.yaml".to_string()
        ),
        "{doc}"
    );
}

#[test]
fn a_member_outside_the_root_reads_its_own_lock_and_climbs_no_further() {
    let repo = two_members("outside");
    let outside = repo.root.join("outside");
    fs::create_dir(&outside).expect("mkdir");
    fs::copy(
        repo.repo().join("crates/a/rust-tops.yaml"),
        outside.join("rust-tops.yaml"),
    )
    .expect("copy");
    repo.metadata(&repo.repo(), &["../outside"]);
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["lock repo no rust-tops.lock applies to ../outside/rust-tops.yaml"]
    );
    fs::write(
        outside.join("rust-tops.lock"),
        "[tools]\ncargo-nextest = \"0.0.1\"\n",
    )
    .expect("write");
    fs::write(outside.join("nextest.txt"), "cargo-nextest 0.0.1\n").expect("write");
    let (_, doc) = repo.json(&[]);
    assert!(
        at(&doc, "/ok")
            .to_string()
            .contains("cargo-nextest 0.0.1 matches ../outside/rust-tops.lock 0.0.1"),
        "{doc}"
    );
}

#[test]
fn a_member_that_does_not_load_has_every_pin_of_its_own_lock_judged() {
    let repo = two_members("broken-member");
    repo.write("crates/a/rust-tops.yaml", "protocol: 3\n");
    repo.lock("rustc = \"1.99.1\"\ncargo-fuzz = \"0.12\"\n");
    repo.write(
        "crates/a/rust-tops.lock",
        "[tools]\ncargo-fuzz = \"0.12\"\n",
    );
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 2, "{doc}");
    let fuzz: Vec<String> = findings(&doc)
        .into_iter()
        .filter(|line| line.contains("cargo-fuzz"))
        .collect();
    assert_eq!(
        fuzz,
        ["tool-pin environment cargo-fuzz: crates/a/rust-tops.lock says 0.12, `cargo fuzz --version` exited 101"]
    );
    // A root lock that no instance reads is listed and not judged.
    repo.write("crates/b/rust-tops.lock", "[tools]\nrustc = \"1.99.1\"\n");
    let (_, doc) = repo.json(&[]);
    assert!(
        info(&doc).contains(&"tool-pin cargo-fuzz 0.12: not needed at tier 1".into()),
        "{doc}"
    );
}

#[test]
fn a_workspace_that_cannot_be_listed_is_an_environment_finding() {
    let repo = Scratch::clean("unlisted");
    repo.write("Cargo.toml", "[workspace]\nmembers = []\n");
    let said = "workspace environment members were not read: `cargo metadata` exited 101";
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    assert_eq!(findings(&doc), [said]);
    // Members may hold the instances, so none here is not called none anywhere.
    repo.remove("rust-tops.yaml");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    assert_eq!(findings(&doc), [said]);
    repo.tool("cargo-metadata", "nonsense");
    let (_, doc) = repo.json(&[]);
    assert!(
        first(&doc).ends_with("`cargo metadata` printed no workspace"),
        "{doc}"
    );
    // A package that declares no workspace has no members to miss.
    repo.write("Cargo.toml", "[package]\nname = \"x\"\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 2, "{doc}");
    assert!(
        first(&doc).starts_with("instance config no rust-tops.yaml"),
        "{doc}"
    );
}

/// [`two_members`] with the manifests `cargo` would read, and a root pin that
/// is not the installed one, so it shows whether the root lock is judged.
fn declared_members(name: &str) -> Scratch {
    let repo = two_members(name);
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n",
    );
    repo.write("crates/a/Cargo.toml", "[package]\nname = \"a\"\n");
    repo.write("crates/b/Cargo.toml", "[package]\nname = \"b\"\n");
    repo.lock("rustc = \"1.99.1\"\ncargo-nextest = \"0.9.998\"\n");
    repo
}

const UNLISTED: &str = "workspace environment members were not read: `cargo metadata` exited 101";

#[test]
fn a_member_whose_workspace_cargo_cannot_list_is_still_held_to_the_root_lock() {
    let repo = declared_members("sibling");
    // As a sibling manifest that does not parse makes `cargo metadata`.
    fs::remove_file(repo.root.join("bin/cargo-metadata")).expect("remove shim");
    let judged =
        "tool-pin environment cargo-nextest: ../../rust-tops.lock says 0.9.998, found 0.9.145";
    let before = repo.tree();
    let (code, doc) = repo.json_at("crates/b", &[]);
    assert_eq!(code, 3, "{doc}");
    assert_eq!(findings(&doc), [UNLISTED, judged]);
    // The root run says the same of the workspace.
    let (_, at_root) = repo.json(&[]);
    assert_eq!(first(&at_root), UNLISTED);
    assert_eq!(
        fix_of(&doc, "members were not read"),
        fix_of(&at_root, "members were not read")
    );
    // A member's own lock still wins.
    let (_, doc) = repo.json_at("crates/a", &[]);
    assert!(
        findings(&doc).contains(
            &"tool-pin environment cargo-nextest: rust-tops.lock says 0.0.1, found 0.9.145".into()
        ),
        "{doc}"
    );
    assert_eq!(repo.tree(), before);
    // A member with no instance of its own is told so, as when `cargo` answers.
    repo.remove("crates/b/rust-tops.yaml");
    let (code, doc) = repo.json_at("crates/b", &[]);
    assert_eq!(code, 2, "{doc}");
    assert_eq!(
        findings(&doc),
        [
            UNLISTED,
            "instance config no rust-tops.yaml here or in a member of a workspace rooted here",
        ]
    );
}

#[test]
fn a_root_manifest_that_does_not_parse_still_declares_its_workspace() {
    let repo = declared_members("bad-root");
    fs::remove_file(repo.root.join("bin/cargo-metadata")).expect("remove shim");
    for manifest in [
        "[workspace]\nmembers = [\n",
        "  [workspace.package]\nversion = \n",
    ] {
        repo.write("Cargo.toml", manifest);
        let (code, doc) = repo.json_at("crates/b", &[]);
        assert_eq!(code, 3, "{manifest}: {doc}");
        assert_eq!(findings(&doc).len(), 2, "{manifest}: {doc}");
        assert_eq!(first(&doc), UNLISTED, "{manifest}");
    }
    // One that names no workspace table is not taken for a root.
    repo.write("Cargo.toml", "[package]\nname = \n");
    let (code, doc) = repo.json_at("crates/b", &[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(findings(&doc), ["lock repo no rust-tops.lock"]);
}

#[test]
fn a_member_under_a_toolchain_the_host_lacks_is_still_held_to_the_root_lock() {
    let repo = declared_members("absent-member");
    repo.script("rustc", ABSENT_PROXY);
    repo.script("cargo", ABSENT_PROXY);
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.97.0\"\n");
    repo.lock("rustc = \"1.97.0\"\n");
    let home = repo.root.join("rustup");
    fs::create_dir(&home).expect("mkdir");
    let (code, doc) = repo.json_at("crates/b", &[]);
    assert_eq!(code, 3, "{doc}");
    let said = findings(&doc);
    assert_eq!(
        first(&doc),
        "workspace environment members were not read: `cargo metadata` exited 1"
    );
    assert!(
        said.contains(&"tool-pin environment rustc: ../../rust-tops.lock says 1.97.0, `rustc --version` exited 1".into()),
        "{doc}"
    );
    assert!(!said.iter().any(|line| line.starts_with("lock ")), "{doc}");
    assert_eq!(fs::read_dir(&home).expect("read dir").count(), 0);
}

#[test]
fn a_workspace_above_the_repository_lends_a_directory_nothing() {
    let repo = Scratch::clean("above");
    repo.remove("rust-tops.lock");
    fs::write(repo.root.join("Cargo.toml"), "[workspace]\n").expect("write");
    fs::write(
        repo.root.join("rust-tops.lock"),
        "[tools]\ncargo-nextest = \"0.0.1\"\n",
    )
    .expect("write");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(findings(&doc), ["lock repo no rust-tops.lock"]);
    // In no repository the walk is `cargo`'s own, all the way up.
    fs::remove_dir_all(repo.repo().join(".git")).expect("remove .git");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    assert_eq!(first(&doc), UNLISTED);
    assert!(
        findings(&doc).contains(
            &"tool-pin environment cargo-nextest: ../rust-tops.lock says 0.0.1, found 0.9.145"
                .into()
        ),
        "{doc}"
    );
}

#[test]
fn a_rust_toolchain_file_is_read_over_the_toml_beside_it() {
    let repo = Scratch::clean("two-files");
    repo.write("rust-toolchain", "1.99.1\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 0, "{doc}");
    // On its own it disagrees with nothing.
    repo.remove("rust-toolchain.toml");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 0, "{doc}");
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.99.1\"\n");
    repo.write("rust-toolchain", "1.95.0\n");
    repo.lock("cargo-nextest = \"0.9.145\"\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 3, "{doc}");
    assert_eq!(
        findings(&doc),
        [
            "toolchain repo rust-toolchain and rust-toolchain.toml disagree, and rustup reads rust-toolchain",
            "toolchain environment rustc: rust-toolchain says 1.95.0, found 1.99.1",
            "toolchain environment cargo: rust-toolchain says 1.95.0, found 1.99.1",
        ]
    );
    assert_eq!(
        fix_of(&doc, "disagree"),
        "keep one of rust-toolchain and rust-toolchain.toml"
    );
    // A file above the directory is named from it.
    repo.remove("rust-toolchain");
    repo.write("rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\n");
    repo.instance("sub/");
    let (_, doc) = repo.json_at("sub", &[]);
    assert!(
        findings(&doc).contains(
            &"toolchain repo ../rust-toolchain.toml: channel stable is not a version".into()
        ),
        "{doc}"
    );
}

#[test]
fn a_link_must_stay_in_the_repository_and_match_the_names_letter_for_letter() {
    let repo = Scratch::clean("strict-links");
    fs::write(repo.root.join("outside.md"), "x\n").expect("write");
    std::os::unix::fs::symlink("nowhere.md", repo.repo().join("dead.md")).expect("symlink");
    repo.write(
        "AGENTS.md",
        "[o](../outside.md)\n[c](docs/NOTES.md)\n[f](docs/notes.md/x)\n[d](Docs/notes.md)\n[s](dead.md)\n[ok](docs/../docs/notes%2Emd) [dir](docs/)\n",
    );
    repo.write("docs/REVIEW.md", "[rooted](/docs/notes.md)\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    let other_case = "differs in letter case from the name on disk";
    assert_eq!(
        findings(&doc),
        [
            "link repo AGENTS.md:1: ../outside.md leaves the repository".to_string(),
            format!("link repo AGENTS.md:2: docs/NOTES.md {other_case}"),
            "link repo AGENTS.md:3: docs/notes.md/x is not there".to_string(),
            format!("link repo AGENTS.md:4: Docs/notes.md {other_case}"),
            "link repo AGENTS.md:5: dead.md is not there".to_string(),
        ]
    );
    // Below the repository's root, a link may go up to it.
    repo.instance("sub/");
    repo.write("sub/AGENTS.md", "[up](../docs/notes.md)\n");
    let (_, doc) = repo.json_at("sub", &[]);
    assert!(
        at(&doc, "/ok")
            .to_string()
            .contains("AGENTS.md: 1 relative link(s) resolve"),
        "{doc}"
    );
}

#[test]
fn a_directory_that_is_in_no_git_repository_is_said_to_be() {
    let repo = Scratch::clean("no-git");
    fs::remove_dir_all(repo.repo().join(".git")).expect("remove .git");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["base-ref repo not in a git repository, so there is no base ref"]
    );
    assert_eq!(
        fix_of(&doc, "git repository"),
        "run doctor in a clone of the repo"
    );
}

#[test]
fn the_help_names_every_cause_of_each_exit() {
    let repo = Scratch::clean("help");
    let out = repo
        .tops()
        .args(["doctor", "--help"])
        .output()
        .expect("spawn help");
    let help = String::from_utf8_lossy(&out.stdout);
    for part in [
        "Directory of the crate, or of the workspace root, to report on",
        "the toolchain, or a tool a layer in range needs",
        "A toolchain the host lacks is reported, not installed.",
    ] {
        assert!(help.contains(part), "{part}: {help}");
    }
}

const SKILL_ENTRIES: [(&str, &[&str]); 5] = [
    ("rust-tops-adopt", &["SKILL.md", "rust-tops-adopt.nu"]),
    ("rust-tops-gate", &["SKILL.md", "rust-tops-gate.nu"]),
    ("rust-tops-review", &["SKILL.md", "rust-tops-review.nu"]),
    (
        "rust-tops-style",
        &["SKILL.md", "rust-tops-style.nu", "rules.toml"],
    ),
    ("rust-tops-port", &["SKILL.md", "rust-tops-port.nu"]),
];

fn skill_files() -> Vec<(String, String)> {
    let templates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("templates/skills");
    let pinned = format!(
        "](https://github.com/Hedronite/rust-tops/blob/v{}/PROTOCOL.md)",
        env!("CARGO_PKG_VERSION")
    );
    let mut files = Vec::new();
    for (skill, entries) in SKILL_ENTRIES {
        for entry in entries {
            let text = fs::read_to_string(templates.join(skill).join(entry)).expect("template");
            let text = text.replace("](../PROTOCOL.md)", &pinned);
            files.push((format!(".agents/skills/{skill}/{entry}"), text));
        }
    }
    files
}

fn mount_skills(repo: &Scratch) {
    for (rel, text) in skill_files() {
        repo.write(&rel, &text);
    }
}

fn skill_fix(fix: &str) {
    for want in ["cargo tops adopt", "cargo tops init --skills --force"] {
        assert!(fix.contains(want), "{want}: {fix}");
    }
}

#[test]
fn only_custom_skills_is_an_info_note_with_no_finding() {
    let repo = Scratch::clean("skills-custom");
    repo.write(".agents/skills/custom/SKILL.md", "mine\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 0, "{doc}");
    assert_eq!(at(&doc, "/findings"), json!([]));
    assert!(
        info(&doc).contains(&"skills no rust-tops-* skills mounted".into()),
        "{doc}"
    );
}

#[test]
fn mounted_skills_match_and_doctor_passes() {
    let repo = Scratch::clean("skills-clean");
    mount_skills(&repo);
    let before = repo.tree();
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 0, "{doc}");
    assert_eq!(at(&doc, "/findings"), json!([]));
    assert!(
        at(&doc, "/ok")
            .to_string()
            .contains("11 .agents/skills/rust-tops-* file(s) match"),
        "{doc}"
    );
    assert!(
        !info(&doc).iter().any(|line| line.starts_with("skills ")),
        "{doc}"
    );
    assert_eq!(repo.tree(), before);
}

#[test]
fn a_missing_managed_skill_file_is_a_repo_finding_with_a_fix() {
    let repo = Scratch::clean("skills-missing");
    mount_skills(&repo);
    repo.remove(".agents/skills/rust-tops-adopt/SKILL.md");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["skills repo .agents/skills/rust-tops-adopt/SKILL.md is missing"]
    );
    let fix = fix_of(&doc, "rust-tops-adopt/SKILL.md");
    skill_fix(&fix);
}

#[test]
fn a_drifted_managed_skill_file_is_a_repo_finding_with_a_fix() {
    let repo = Scratch::clean("skills-drift");
    mount_skills(&repo);
    repo.write(".agents/skills/rust-tops-gate/SKILL.md", "stale\n");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["skills repo .agents/skills/rust-tops-gate/SKILL.md \
             differs from the embedded skill"]
    );
    let fix = fix_of(&doc, "rust-tops-gate/SKILL.md");
    skill_fix(&fix);
}

#[test]
fn a_symlinked_managed_skill_file_is_a_repo_finding() {
    let repo = Scratch::clean("skills-link");
    mount_skills(&repo);
    let path = repo
        .repo()
        .join(".agents/skills/rust-tops-style/rules.toml");
    let moved = repo.root.join("rules-copy.toml");
    fs::rename(&path, &moved).expect("move");
    std::os::unix::fs::symlink(&moved, &path).expect("symlink");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["skills repo .agents/skills/rust-tops-style/rules.toml is a symlink"]
    );
}

#[test]
fn a_symlinked_managed_skill_directory_is_one_repo_finding() {
    let repo = Scratch::clean("skills-dir-link");
    mount_skills(&repo);
    let path = repo.repo().join(".agents/skills/rust-tops-adopt");
    let moved = repo.root.join("adopt-copy");
    fs::rename(&path, &moved).expect("move");
    std::os::unix::fs::symlink(&moved, &path).expect("symlink");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["skills repo .agents/skills/rust-tops-adopt is a symlink"]
    );
}

#[test]
fn a_file_where_a_skill_directory_belongs_is_a_repo_finding() {
    let repo = Scratch::clean("skills-type-dir");
    mount_skills(&repo);
    let dir = repo.repo().join(".agents/skills/rust-tops-style");
    fs::remove_dir_all(&dir).expect("remove dir");
    fs::write(&dir, "not a directory\n").expect("write file");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["skills repo .agents/skills/rust-tops-style is not a directory"]
    );
}

#[test]
fn a_directory_where_a_skill_file_belongs_is_a_repo_finding() {
    let repo = Scratch::clean("skills-type-file");
    mount_skills(&repo);
    let file = repo.repo().join(".agents/skills/rust-tops-port/SKILL.md");
    fs::remove_file(&file).expect("remove file");
    fs::create_dir(&file).expect("mkdir");
    let (code, doc) = repo.json(&[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["skills repo .agents/skills/rust-tops-port/SKILL.md \
             is not a regular file"]
    );
}

#[test]
fn a_read_only_managed_skill_file_is_a_repo_finding() {
    let repo = Scratch::clean("skills-read-only");
    mount_skills(&repo);
    let path = repo.repo().join(".agents/skills/rust-tops-adopt/SKILL.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).expect("chmod");
    let (code, doc) = repo.json(&[]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("restore");
    assert_eq!(code, 1, "{doc}");
    assert_eq!(
        findings(&doc),
        ["skills repo .agents/skills/rust-tops-adopt/SKILL.md is read-only"]
    );
}

#[test]
fn an_unreadable_managed_skill_file_is_a_repo_finding() {
    let repo = Scratch::clean("skills-unreadable");
    mount_skills(&repo);
    let path = repo.repo().join(".agents/skills/rust-tops-gate/SKILL.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).expect("chmod");
    let (code, doc) = repo.json(&[]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("restore");
    assert_eq!(code, 1, "{doc}");
    assert_eq!(findings(&doc).len(), 1, "{doc}");
    assert!(
        first(&doc)
            .starts_with("skills repo .agents/skills/rust-tops-gate/SKILL.md cannot be read: "),
        "{doc}"
    );
}

#[test]
fn an_unsearchable_managed_skill_directory_is_a_repo_finding() {
    let repo = Scratch::clean("skills-unsearchable-dir");
    mount_skills(&repo);
    let dir = repo.repo().join(".agents/skills/rust-tops-gate");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).expect("chmod");
    let (code, doc) = repo.json(&[]);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("restore");
    assert_eq!(code, 1, "{doc}");
    let said = findings(&doc);
    assert_eq!(said.len(), 2, "{doc}");
    for line in said {
        assert!(
            line.starts_with("skills repo .agents/skills/rust-tops-gate/"),
            "{line}"
        );
        assert!(line.contains(" cannot be inspected: "), "{line}");
    }
}

#[test]
fn nightly_status_reports_a_malformed_or_unreadable_value() {
    let repo = Scratch::clean("nightly-bad");
    repo.lock("rustc = \"1.99.1\"\n[notes]\nnightly = 3\n");
    let (code, doc) = repo.json(&["--max-tier", "3"]);
    assert_eq!(code, 2, "{doc}");
    assert!(
        findings(&doc).iter().any(|line| {
            line.starts_with("nightly config ")
                && line.contains("[notes] nightly")
                && line.contains("expected a dated string")
        }),
        "{doc}"
    );
}

#[test]
fn nightly_status_is_judged_only_at_tier_three_and_names_missing_or_bare() {
    let repo = Scratch::clean("nightly");
    repo.lock("rustc = \"1.99.1\"\n[notes]\nnightly = \"nightly-2026-11-16\"\n");
    let (_, doc) = repo.json(&["--max-tier", "1"]);
    assert!(!doc.to_string().contains("nightly"), "{doc}");
    let (_, doc) = repo.json(&["--max-tier", "3"]);
    assert!(
        rows(&doc, "/ok").iter().any(|row| {
            text_at(row, "/check") == "nightly"
                && text_at(row, "/detail").contains("nightly-2026-11-16")
        }),
        "{doc}"
    );
    assert!(
        !findings(&doc)
            .iter()
            .any(|line| line.contains("[notes] nightly")),
        "{doc}"
    );
    repo.lock("rustc = \"1.99.1\"\n[notes]\n");
    let (code, doc) = repo.json(&["--max-tier", "3"]);
    assert_eq!(code, 2, "{doc}");
    assert!(
        findings(&doc)
            .iter()
            .any(|line| line.starts_with("nightly config ")
                && line.contains("[notes] nightly is missing")),
        "{doc}"
    );
    repo.lock("rustc = \"1.99.1\"\n[notes]\nnightly = \"nightly\"\n");
    let (_, doc) = repo.json(&["--max-tier", "3"]);
    assert!(
        findings(&doc)
            .iter()
            .any(|line| line.contains("[notes] nightly = \"nightly\" is not a dated nightly")),
        "{doc}"
    );
}
