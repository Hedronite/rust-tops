//! `cargo tops adopt` on a fixture workspace: five members, one for each rule
//! the class guess applies. `cargo metadata` is the real one; the listing of
//! the tests and every tool the gate runs are stubs, so nothing is built.
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

mod support {
    pub(crate) mod scratch;
}

use serde_json::{json, Value};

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

/// `metadata` is `cargo`'s own; `nextest list` prints `listing.json`; the
/// coverage run writes `junit.xml` and each report is a copy of the file of
/// its name; every other command passes. The files sit beside the stubs.
const CARGO_STUB: &str = r#"#!/bin/sh
here=${0%/bin/cargo}
if [ "$1" = metadata ]; then echo "${RUSTUP_AUTO_INSTALL:-}" > "$here/metadata-installs"; exec "$REAL_CARGO" "$@"; fi
if [ "$1" = mutants ] && [ "$2" != --version ]; then echo ' INFO No mutants to filter' >&2; exit 0; fi
if [ "$1 $2" = "llvm-cov nextest" ]; then
  mkdir -p "$here/ws/target/nextest/ci"
  cp "$here/junit.xml" "$here/ws/target/nextest/ci/junit.xml"
fi
case "$1 $2" in
  "nextest list")
    echo "$* [${RUSTUP_TOOLCHAIN:-}] [${RUSTUP_AUTO_INSTALL:-}]" > "$here/list-args"
    [ -f Cargo.lock ] || echo 'version = 4' > Cargo.lock
    cat "$here/listing.json"; exit $? ;;
  "nextest --version") echo "cargo-nextest 0.9.145 (stub)"; exit 0 ;;
  "llvm-cov --version") echo "cargo-llvm-cov 0.9.1"; exit 0 ;;
  "mutants --version") echo "cargo-mutants 27.1.0"; exit 0 ;;
  "crap --version") echo "cargo-crap 0.9.0"; exit 0 ;;
  "deny --version") echo "cargo-deny 0.18.9"; exit 0 ;;
  "clippy --version") echo "clippy 0.1.99 (stub)"; exit 0 ;;
  "fmt --version") echo "rustfmt 1.10.0-stable (stub)"; exit 0 ;;
esac
prev=
for arg in "$@"; do
  case $prev in
    --output-path | --output)
      mkdir -p "$(dirname "$arg")"
      name=$(basename "$arg")
      if [ -f "$here/$name" ]; then cp "$here/$name" "$arg"
      elif [ "$name" = lcov.info ]; then printf 'SF:src/lib.rs\nDA:1,1\nend_of_record\n' > "$arg"
      else printf 'lcov\n' > "$arg"; fi
      ;;
  esac
  prev=$arg
done
exit 0
"#;

struct Fixture {
    /// Holds the workspace and, beside it, the stubs and the home.
    base: PathBuf,
    root: PathBuf,
    _scratch: support::scratch::Scratch,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.base).ok();
    }
}

/// `rustc` as the `rustup` proxy answers: the toolchain `RUSTUP_TOOLCHAIN`
/// names, or else the one a toolchain file here or above names, or else
/// 1.99.1. One named in `$HOME/missing` is not installed.
const RUSTC_STUB: &str = r#"#!/bin/sh
channel=${RUSTUP_TOOLCHAIN:-}
dir=$PWD
while [ -z "$channel" ] && [ "$dir" != / ]; do
  if [ -f "$dir/rust-toolchain.toml" ]; then
    channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$dir/rust-toolchain.toml")
  fi
  dir=$(dirname "$dir")
done
channel=${channel:-1.99.1}
if [ -f "$HOME/missing" ] && grep -qx "$channel" "$HOME/missing"; then exit 1; fi
case $channel in
  1.89) echo 'rustc 1.89.0 (stub)' ;;
  *) echo "rustc $channel (stub)" ;;
esac
"#;

fn manifest(name: &str, rest: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition.workspace = true\nrust-version.workspace = true\n{rest}"
    )
}

impl Fixture {
    fn new(name: &str) -> Self {
        let scratch =
            support::scratch::Scratch::temp(&format!("cargo-tops-adopt-{name}")).expect("scratch");
        let base = scratch.0.clone();
        let root = base.join("ws");
        for dir in [&root, &base.join("bin"), &base.join("home")] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let fixture = Fixture {
            base,
            root,
            _scratch: scratch,
        };
        fixture.stubs();
        fixture.listing(&["property_ok", "acceptance_ok"]);
        fixture.write("Cargo.toml", ROOT);
        fixture.write("deny.toml", DENY);
        fixture.members();
        fixture.write(".gitignore", "/target\n");
        fixture.write("Cargo.lock", "version = 4\n");
        for args in [
            &["init", "-q", "-b", "main"][..],
            // `git commit` would start a detached maintenance run that holds
            // `.git/objects/maintenance.lock` for a while: a snapshot of `.git`
            // would catch it.
            &["config", "maintenance.auto", "false"],
            &["config", "gc.auto", "0"],
            &["add", "-A"],
            &["commit", "-q", "-m", "one"],
            &["update-ref", "refs/remotes/origin/main", "HEAD"],
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        ] {
            fixture.git(args);
        }
        fixture
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .env("HOME", self.base.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .output()
            .expect("spawn git");
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    fn report(&self, name: &str, text: &str) {
        fs::write(self.base.join(name), text).expect("write report");
    }

    fn stub(&self, name: &str, body: &str) {
        let path = self.base.join("bin").join(name);
        fs::write(&path, body).expect("write stub");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod stub");
    }

    fn stubs(&self) {
        self.stub("cargo", CARGO_STUB);
        self.stub("rustc", RUSTC_STUB);
        for plugin in [
            "cargo-nextest",
            "cargo-llvm-cov",
            "cargo-crap",
            "cargo-deny",
            "cargo-mutants",
            "cargo-clippy",
            "cargo-fmt",
        ] {
            self.stub(plugin, "#!/bin/sh\nexit 0\n");
        }
        let full = json!({"covered": 100, "count": 100});
        let coverage = json!({"type": "llvm.coverage.json.export", "data": [{"files": [
            {"filename": "src/lib.rs", "summary": {"lines": full, "regions": full}}]}]});
        self.report("coverage.json", &coverage.to_string());
        let crap = json!({"version": "0.9.0", "entries": []});
        self.report("crap.json", &crap.to_string());
    }

    /// What `cargo nextest list` will name, and the coverage run will report as
    /// passed.
    fn listing(&self, names: &[&str]) {
        let cases: serde_json::Map<String, Value> = names
            .iter()
            .map(|name| ((*name).to_string(), json!({"ignored": false})))
            .collect();
        let doc = json!({"rust-suites": {"fixture": {"testcases": cases}}});
        self.report("listing.json", &doc.to_string());
        let cases: String = names
            .iter()
            .map(|name| format!("<testcase name=\"{name}\" classname=\"fixture\"/>"))
            .collect();
        self.report("junit.xml", &format!("<testsuites>{cases}</testsuites>"));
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
        let search = std::env::join_paths([
            self.base.join("bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("PATH");
        Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
            .env("PATH", search)
            .env("HOME", self.base.join("home"))
            .env("REAL_CARGO", env!("CARGO"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CEILING_DIRECTORIES", &self.base)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CI")
            .env_remove("RUSTUP_TOOLCHAIN")
            .env_remove("RUSTUP_AUTO_INSTALL")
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

    /// `adopt` that writes: exit 1, waiting to be committed.
    fn written(&self, args: &[&str]) -> String {
        let (code, out, err) = self.adopt(args);
        assert_eq!(code, 1, "{out}{err}");
        assert!(out.contains("\n  cargo tops adopt --resume"), "{out}{err}");
        out
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "adopt"]);
    }

    /// Write, commit and resume: what `--resume` printed.
    fn adopted(&self, args: &[&str]) -> String {
        self.written(args);
        self.commit();
        let (code, out, err) = self.adopt(&["--resume"]);
        assert_eq!(code, 0, "{out}{err}");
        out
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
    assert!(
        out.contains("this plan builds nothing, so which layers would get a test_filter or a dated exemption is not verified"),
        "{out}"
    );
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

/// The listing of a workspace where `core-x`'s property tests are the only
/// tests there are.
const ONLY_CORE: [&str; 3] = ["tests::rp_one", "tests::rp_two", "tests::plain"];

#[test]
fn a_gap_gets_the_filter_the_tests_support_or_a_dated_exemption() {
    let fixture = Fixture::new("gaps");
    fixture.listing(&ONLY_CORE);
    let out = fixture.written(&["--yes", "--owner", "me", "--expires", "2099-01-01"]);
    assert!(
        out.contains("core-x: no test matches `property`; will write gates.property.test_filter: rp_ (2 test(s) match)"),
        "{out}"
    );
    let core = fixture.read("crates/core/rust-tops.yaml");
    assert!(core.contains("test_filter: \"rp_\""), "{core}");
    assert!(!core.contains("layer: \"property\""), "{core}");
    assert!(core.contains("layer: \"acceptance\""), "{core}");
    // A member whose class requires neither still gets both records.
    let ffi = fixture.read("crates/ffi/rust-tops.yaml");
    for want in [
        "layer: \"property\"",
        "layer: \"acceptance\"",
        "owner: \"me\"",
        "expires: \"2099-01-01\"",
        "class ffi-bridge does not require the property layer",
        // A record excuses only in an instance that declares this protocol.
        "version: \"2.0.0\"",
    ] {
        assert!(ffi.contains(want), "{want}: {ffi}");
    }
    assert!(fixture
        .read("crates/cli/rust-tops.yaml")
        .contains("class binary-cli requires the acceptance layer"),);
    // The held summary names each record.
    fixture.commit();
    let (code, held, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{held}{err}");
    assert!(
        held.contains("    acceptance (path **, owner me, expires 2099-01-01): class"),
        "{held}"
    );
}

#[test]
fn a_layer_some_test_in_the_workspace_passes_gets_nothing() {
    let fixture = Fixture::new("credit");
    // One member's tests, counted for every member as the gate counts them.
    fixture.listing(&["property_one", "journeys::acceptance_two"]);
    let out = fixture.written(&["--yes"]);
    assert!(!out.contains("no test"), "{out}");
    fixture.commit();
    let (code, held, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{held}{err}");
    assert_eq!(held.matches("  exemptions: none").count(), 5, "{held}");
    // Each member's ledger is counted, section by section.
    let ledger = "  ledger: 0 functions, 0 files under a coverage floor, 0 lint counts, \
                  0 suppression counts";
    assert_eq!(held.matches(ledger).count(), 5, "{held}");
}

#[test]
fn an_exemption_with_no_owner_stops_before_anything_is_written() {
    let fixture = Fixture::new("no-owner");
    fixture.listing(&ONLY_CORE);
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(
        out.contains("will write an exemption (owner <--owner>"),
        "{out}"
    );
    assert!(err.contains("each needs an owner"), "{err}");
    assert_eq!(fixture.tree(), before);
    for (args, said) in [
        (&["--owner", " "][..], "--owner is empty"),
        (&["--expires", "2020-01-01"], "give a real day after"),
        (&["--expires", "soon"], "give a real day after"),
    ] {
        let mut all = vec!["--yes"];
        all.extend(args);
        let (code, _, err) = fixture.adopt(&all);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(err.contains(said), "{args:?}: {err}");
        assert_eq!(fixture.tree(), before, "{args:?}");
    }
}

#[test]
fn a_cargo_lock_the_listing_made_is_removed_when_nothing_is_written() {
    let fixture = Fixture::new("new-lock");
    fs::remove_file(fixture.root.join("Cargo.lock")).expect("remove");
    // The stub listing writes the lock as `cargo` would.
    fixture.stub(
        "cargo",
        &CARGO_STUB.replace("\"nextest list\") ", "\"nextest list\") : > Cargo.lock; "),
    );
    let before = fixture.tree();
    let (code, _, err) = fixture.adopt(&[]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(fixture.tree(), before);
}

#[test]
fn a_listing_that_fails_writes_nothing() {
    let fixture = Fixture::new("no-listing");
    fs::remove_file(fixture.base.join("listing.json")).expect("remove");
    let before = fixture.tree();
    let (code, _, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("`cargo nextest list` failed"), "{err}");
    assert_eq!(fixture.tree(), before);
}

fn ledgers(fixture: &Fixture) -> usize {
    ["bare", "cli", "core", "ffi", "os"]
        .iter()
        .filter(|member| {
            fixture
                .root
                .join(format!("crates/{member}/rust-tops-baseline.json"))
                .exists()
        })
        .count()
}

#[test]
fn a_gate_that_fails_keeps_the_files_names_the_layer_and_leaves_no_baseline() {
    let fixture = Fixture::new("hard");
    // The advisory check fails for the third member only, after two ledgers.
    fixture.stub(
        "cargo",
        &CARGO_STUB.replace(
            "prev=\n",
            "if [ \"$1\" = deny ]; then case \"$PWD\" in */crates/core) exit 1 ;; esac; fi\nprev=\n",
        ),
    );
    fixture.written(&["--yes"]);
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        out.contains("stopped: core-x: security-advisory failed; no baseline is written."),
        "{out}"
    );
    assert!(fixture.root.join("crates/core/rust-tops.yaml").exists());
    assert_eq!(ledgers(&fixture), 0, "{out}");
}

/// A gate stub that copies `coverage.<n>.json` for the n-th gate of the
/// member, so one member's measurement can drift between gates.
fn drift_stub() -> String {
    CARGO_STUB.replace(
        "      name=$(basename \"$arg\")\n      if [ -f \"$here/$name\" ]; then cp \"$here/$name\" \"$arg\"\n      elif [ \"$name\" = lcov.info ]; then printf 'SF:src/lib.rs\\nDA:1,1\\nend_of_record\\n' > \"$arg\"\n      else printf 'lcov\\n' > \"$arg\"; fi",
        r#"      name=$(basename "$arg")
      gen=1
      if [ "$name" = coverage.json ]; then
        gen=$(( $(cat .rt-gen 2>/dev/null || echo 0) + 1 ))
        echo "$gen" > .rt-gen
        if [ -f "$here/crap-drift" ] && [ "$gen" = 2 ] && [ "$(basename "$PWD")" = core ]; then
          printf '\npub fn f() -> bool { true && true && true && true && true && true && true }\n' >> src/lib.rs
        fi
      elif [ -f .rt-gen ]; then
        gen=$(cat .rt-gen)
      fi
      alt="$here/${name%.json}.$gen.json"
      if [ -f "$alt" ]; then cp "$alt" "$arg"; elif [ -f "$here/$name" ]; then cp "$here/$name" "$arg"
      elif [ "$name" = lcov.info ]; then printf 'SF:src/lib.rs\nDA:1,1\nend_of_record\n' > "$arg"
      else printf 'lcov\n' > "$arg"; fi"#,
    )
}

fn coverage_report(covered: u64) -> String {
    let summary = json!({"covered": covered, "count": 100});
    json!({"type": "llvm.coverage.json.export", "data": [{"files": [
        {"filename": "src/lib.rs", "summary": {"lines": summary, "regions": summary}}]}]})
    .to_string()
}

#[test]
fn a_second_gate_that_drifted_on_coverage_settles_and_confirms() {
    let fixture = Fixture::new("settle");
    fixture.stub("cargo", &drift_stub());
    fixture.report("coverage.1.json", &coverage_report(100));
    fixture.report("coverage.2.json", &coverage_report(94));
    fixture.report("coverage.3.json", &coverage_report(94));
    fixture.written(&["--yes"]);
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("quiet host"), "{out}");
    assert!(out.contains("coverage.crate_line"), "{out}");
    assert!(out.contains("94.00"), "{out}");
    assert_eq!(ledgers(&fixture), 5, "{out}");
    let ledger = fixture.read("crates/core/rust-tops-baseline.json");
    assert!(ledger.contains("\"crate_line\": 94.0"), "{ledger}");
}

#[test]
fn a_second_gate_that_drifted_on_crap_settles_and_confirms() {
    let fixture = Fixture::new("settle-crap");
    fixture.stub("cargo", &drift_stub());
    for n in 1..=3 {
        fixture.report(&format!("coverage.{n}.json"), &coverage_report(100));
    }
    fs::write(fixture.base.join("crap-drift"), "1").expect("marker");
    fixture.written(&["--yes"]);
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("crap src/lib.rs::f"), "{out}");
    assert_eq!(ledgers(&fixture), 5, "{out}");
    let ledger = fixture.read("crates/core/rust-tops-baseline.json");
    assert!(ledger.contains("\"src/lib.rs::f\": 7.0"), "{ledger}");
}

#[test]
fn a_second_gate_that_failed_on_a_non_debt_layer_never_settles() {
    let fixture = Fixture::new("no-settle");
    fixture.stub(
        "cargo",
        &CARGO_STUB.replace(
            "prev=\n",
            "if [ \"$1\" = deny ]; then case \"$PWD\" in */crates/core) \
             [ -f rust-tops-baseline.json ] && exit 1 ;; esac; fi\nprev=\n",
        ),
    );
    fixture.written(&["--yes"]);
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(!out.contains("quiet host"), "{out}");
    assert_eq!(ledgers(&fixture), 0, "{out}");
}

#[test]
fn a_confirmation_gate_that_still_drifts_stops_without_a_baseline() {
    let fixture = Fixture::new("confirm-fail");
    fixture.stub("cargo", &drift_stub());
    fixture.report("coverage.1.json", &coverage_report(100));
    fixture.report("coverage.2.json", &coverage_report(94));
    fixture.report("coverage.3.json", &coverage_report(93));
    fixture.written(&["--yes"]);
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(out.contains("confirmation gate still fails"), "{out}");
    assert_eq!(ledgers(&fixture), 0, "{out}");
}

#[test]
fn adopt_stops_with_the_paths_to_commit_and_runs_no_gate() {
    let fixture = Fixture::new("handover");
    let out = fixture.written(&["--yes"]);
    assert!(!out.contains("=== cargo tops gate"), "{out}");
    assert_eq!(ledgers(&fixture), 0);
    let add = out
        .lines()
        .find_map(|line| line.trim().strip_prefix("git add -- "))
        .expect("the git add line");
    let paths = add
        .strip_suffix(" && git commit -m \"Adopt Rust-TOPS\"")
        .expect("one commit");
    // Exactly what changed in the tree, so the line commits all of it.
    let args: Vec<&str> = ["add", "--"].into_iter().chain(paths.split(' ')).collect();
    fixture.git(&args);
    fixture.git(&["commit", "-q", "-m", "adopt"]);
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&fixture.root)
        .output()
        .expect("git status");
    assert_eq!(String::from_utf8_lossy(&status.stdout), "");
    for path in paths.split(' ') {
        assert!(out.contains(&format!("\n  {path}\n")), "{path}: {out}");
    }
}

#[test]
fn resume_needs_the_adoption_committed_and_no_baseline_yet() {
    let fixture = Fixture::new("resume");
    let refused = |said: &str| {
        let before = fixture.tree();
        let (code, out, err) = fixture.adopt(&["--resume"]);
        assert_eq!(code, 2, "{said}: {out}{err}");
        assert!(err.contains(said), "{said}: {err}");
        assert_eq!(
            differences(&before, &fixture.tree()),
            Vec::<String>::new(),
            "{said}"
        );
    };
    refused("crates/bare/rust-tops.yaml is not there");
    fixture.written(&["--yes"]);
    refused("crates/bare/rust-tops.yaml is not committed at HEAD");
    fixture.git(&["add", "-A", "--", "crates"]);
    fixture.git(&["commit", "-q", "-m", "members"]);
    refused("rust-tops.lock is not committed at HEAD");
    fixture.commit();
    let record = fixture.read("RUST-TOPS.md");
    fixture.write("RUST-TOPS.md", &format!("{record}\nedited\n"));
    refused("RUST-TOPS.md differs from HEAD");
    fixture.write("RUST-TOPS.md", &record);
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(ledgers(&fixture), 5);
    refused("has a baseline already");
}

#[test]
fn resume_takes_no_flag_that_would_write_and_adopt_hints_at_it() {
    let fixture = Fixture::new("flags");
    for flag in [
        &["--yes"][..],
        &["--force"],
        &["--plan"],
        &["--owner", "me"],
        &["--no-skills"],
    ] {
        let mut args = vec!["--resume"];
        args.extend(flag);
        let (code, _, err) = fixture.adopt(&args);
        assert_eq!(code, 2, "{flag:?}: {err}");
        assert!(err.contains("cannot be used with"), "{flag:?}: {err}");
    }
    fixture.written(&["--yes"]);
    let (code, _, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains("--resume to gate them once they are committed"),
        "{err}"
    );
}

#[test]
fn yes_writes_the_shared_files_once_and_one_instance_per_member() {
    let fixture = Fixture::new("write");
    let out = fixture.written(&["--yes"]);
    for rel in [
        "rust-tops.lock",
        "RUST-TOPS.md",
        "AGENTS.md",
        "clippy.toml",
        ".config/nextest.toml",
        ".cargo/mutants.toml",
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
        .contains("channel = \"1.89.0\""));
}

#[test]
fn every_instance_loads_with_the_tier_0_and_1_layers_on() {
    let fixture = Fixture::new("layers");
    let out = fixture.adopted(&["--yes"]);
    let held = "  layers: static-lint, unit, doc, integration, acceptance, coverage, crap, mutation, property, security-advisory, laws";
    assert_eq!(out.lines().filter(|line| *line == held).count(), 5, "{out}");
    assert_eq!(ledgers(&fixture), 5, "{out}");
    assert_eq!(out.matches("  exemptions: none").count(), 5, "{out}");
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
    fixture.written(&["--yes"]);
    let root = fixture.read("Cargo.toml");
    assert!(root.contains("[workspace.lints.clippy]"), "{root}");
    assert!(root.contains("unwrap_used = \"warn\""), "{root}");
    assert!(
        root.contains("all = { level = \"warn\", priority = -1 }"),
        "{root}"
    );
    let own = fixture.read("crates/os/Cargo.toml");
    assert!(own.contains("unwrap_used = \"warn\""), "{own}");
    assert!(own.contains("unsafe_code = \"allow\""), "{own}");
    let inheriting = fixture.read("crates/core/Cargo.toml");
    assert!(!inheriting.contains("unwrap_used"), "{inheriting}");
    let deferred = fixture.read("crates/ffi/Cargo.toml");
    assert!(deferred.contains("workspace = true\n"), "{deferred}");
}

#[test]
fn a_bare_clippy_all_at_the_root_or_in_a_member_gains_priority_minus_one() {
    let fixture = Fixture::new("all-priority");
    let root = format!("{ROOT}\n[workspace.lints.clippy]\nall = \"warn\"\n");
    fixture.write("Cargo.toml", &root);
    let own = format!("{}[lints.clippy]\nall = \"deny\"\n", manifest("os-x", ""));
    fixture.write("crates/os/Cargo.toml", &own);
    fixture.written(&["--yes"]);
    let root = fixture.read("Cargo.toml");
    assert!(
        root.contains("all = { level = \"warn\", priority = -1 }"),
        "{root}"
    );
    let os = fixture.read("crates/os/Cargo.toml");
    assert!(
        os.contains("all = { level = \"deny\", priority = -1 }"),
        "{os}"
    );
}

#[test]
fn the_record_lists_each_member_with_its_reason_and_links_resolve() {
    let fixture = Fixture::new("record");
    fixture.written(&["--yes"]);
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
    fixture.written(&["--yes", "--force"]);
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
    let out = fixture.written(&args);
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

#[test]
fn the_lock_holds_the_toolchain_adopt_names() {
    // The members ask for 1.89; the toolchain at hand is 1.99.1.
    let fixture = Fixture::new("msrv");
    fixture.written(&["--yes"]);
    assert!(fixture
        .read("rust-toolchain.toml")
        .contains("channel = \"1.89.0\""));
    let lock = fixture.read("rust-tops.lock");
    for tool in ["rustc", "clippy", "rustfmt"] {
        let pin = format!("{tool} = \"1.89.0\"");
        assert!(lock.contains(&pin), "{pin}: {lock}");
    }
}

#[test]
fn a_toolchain_file_that_is_there_is_the_one_locked() {
    let fixture = Fixture::new("pinned");
    fixture.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.95.0\"\n");
    fixture.written(&["--yes"]);
    let lock = fixture.read("rust-tops.lock");
    assert!(lock.contains("rustc = \"1.95.0\""), "{lock}");
}

#[test]
fn a_toolchain_the_host_lacks_stops_before_anything_is_written() {
    let fixture = Fixture::new("no-toolchain");
    fs::write(fixture.base.join("home/missing"), "1.89.0\n").expect("write");
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 3, "{out}{err}");
    for want in [
        "rustc: the adoption needs 1.89.0, `rustc --version` exited 1; run `rustup toolchain \
         install 1.89.0 --component clippy,rustfmt,llvm-tools-preview`",
        "Nothing was written",
    ] {
        assert!(err.contains(want), "{want}: {err}");
    }
    assert_eq!(fixture.tree(), before);
    let (code, out, err) = fixture.adopt(&["--plan"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("would stop: rustc: the adoption needs 1.89.0,"),
        "{out}"
    );
}

#[test]
fn a_workflow_that_is_there_stops_the_run_unless_forced() {
    let fixture = Fixture::new("workflow");
    fixture.write(".github/workflows/rust-tops.yml", "old\n");
    let before = fixture.tree();
    for args in [&["--yes"][..], &["--plan"]] {
        let (code, _, err) = fixture.adopt(args);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(
            err.contains("nothing was written. Workflow: .github/workflows/rust-tops.yml. Pass"),
            "{err}"
        );
        assert_eq!(fixture.tree(), before, "{args:?}");
    }
    fixture.written(&["--yes", "--force"]);
    let workflow = fixture.read(".github/workflows/rust-tops.yml");
    assert!(workflow.contains("tops-gate:"), "{workflow}");
}

/// Run actionlint on a workflow when the host has it; a Rust CI runner does
/// not install it. The workflow must still parse in every case.
fn actionlint_if_available(path: &std::path::Path) {
    let available = Command::new("actionlint")
        .arg("--version")
        .output()
        .ok()
        .is_some_and(|out| out.status.success());
    if !available {
        return;
    }
    let out = Command::new("actionlint")
        .arg(path)
        .output()
        .expect("spawn actionlint");
    assert!(
        out.status.success(),
        "actionlint: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn step_runs(job: &Value) -> Vec<&str> {
    job.get("steps")
        .and_then(Value::as_array)
        .expect("steps")
        .iter()
        .filter_map(|step| step.get("run").and_then(Value::as_str))
        .collect()
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one test checks the multi-member workflow matrix, fan-in aggregator, and actionlint"
)]
fn multi_member_adopt_writes_a_member_matrix_and_tops_gate_fan_in() {
    let fixture = Fixture::new("multi-workflow");
    fixture.written(&["--yes"]);
    let workflow = fixture.read(".github/workflows/rust-tops.yml");
    let doc: Value = serde_saphyr::from_str(&workflow).expect("workflow parses as YAML");
    let jobs = doc.get("jobs").and_then(Value::as_object).expect("jobs");
    for id in [
        "msrv",
        "tops-gate-member",
        "tops-gate",
        "miri",
        "kani",
        "callgrind-hot",
    ] {
        assert!(jobs.contains_key(id), "{id}: {workflow}");
    }
    for id in [
        "fmt-clippy-deny",
        "nextest",
        "feature-matrix",
        "coverage-crap",
    ] {
        assert!(!jobs.contains_key(id), "{id}: {workflow}");
    }
    let member = &jobs["tops-gate-member"];
    assert_eq!(
        member.pointer("/strategy/fail-fast"),
        Some(&Value::from(false))
    );
    assert_eq!(
        member.pointer("/strategy/matrix/member"),
        Some(&json!([
            "crates/bare",
            "crates/cli",
            "crates/core",
            "crates/ffi",
            "crates/os"
        ]))
    );
    assert_eq!(
        member.pointer("/env/CARGO_TOPS_VERSION"),
        Some(&json!(env!("CARGO_PKG_VERSION")))
    );
    let runs = step_runs(member);
    assert!(
        runs.contains(&"cargo tops lock --verify --max-tier 1 --path \"${{ matrix.member }}\""),
        "{runs:?}"
    );
    assert!(
        runs.iter().any(|run| run.starts_with(
            "cargo tops gate --max-tier 1 --path \"${{ matrix.member }}\" --base \"origin/"
        )),
        "{runs:?}"
    );
    assert!(
        runs.contains(
            &"cargo tops baseline --check --path \"${{ matrix.member }}\" --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\""
        ),
        "{runs:?}"
    );
    let fan = &jobs["tops-gate"];
    assert_eq!(fan.get("needs"), Some(&json!(["tops-gate-member"])));
    assert_eq!(fan.get("if"), Some(&Value::from("always()")));
    assert_eq!(
        fan.pointer("/steps/0/env/MEMBER_RESULT"),
        Some(&Value::from("${{ needs.tops-gate-member.result }}"))
    );
    let fan_run = step_runs(fan).join("\n");
    assert!(fan_run.contains("exit 1"), "{fan_run}");
    let path = fixture.base.join("multi-rust-tops.yml");
    fs::write(&path, &workflow).expect("write lint target");
    actionlint_if_available(&path);
}

#[test]
fn single_member_adopt_writes_the_two_job_floor() {
    let fixture = Fixture::new("single-workflow");
    let root = ROOT.replace("members = [\"crates/*\"]", "members = [\"crates/core\"]");
    fixture.write("Cargo.toml", &root);
    for member in ["bare", "cli", "ffi", "os"] {
        fs::remove_dir_all(fixture.root.join("crates").join(member)).expect("remove member");
    }
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-q", "-m", "single"]);
    fixture.written(&["--yes"]);
    let workflow = fixture.read(".github/workflows/rust-tops.yml");
    let doc: Value = serde_saphyr::from_str(&workflow).expect("workflow parses as YAML");
    let jobs = doc.get("jobs").and_then(Value::as_object).expect("jobs");
    let mut ids: Vec<&str> = jobs.keys().map(String::as_str).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["msrv", "tops-gate"], "{workflow}");
    assert!(!workflow.contains("tops-gate-member"), "{workflow}");
    let gate = &jobs["tops-gate"];
    assert_eq!(
        gate.pointer("/env/CARGO_TOPS_VERSION"),
        Some(&json!(env!("CARGO_PKG_VERSION")))
    );
    let runs = step_runs(gate);
    assert!(
        runs.contains(&"cargo tops lock --verify --max-tier 1"),
        "{runs:?}"
    );
    assert!(
        runs.contains(
            &"cargo tops gate --max-tier 1 --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\""
        ),
        "{runs:?}"
    );
    assert!(
        runs.contains(
            &"cargo tops baseline --check --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\""
        ),
        "{runs:?}"
    );
    let path = fixture.base.join("single-rust-tops.yml");
    fs::write(&path, &workflow).expect("write lint target");
    actionlint_if_available(&path);
}

#[test]
fn a_two_member_adopt_uses_the_member_matrix_not_the_single_floor() {
    let fixture = Fixture::new("two-workflow");
    let root = ROOT.replace(
        "members = [\"crates/*\"]",
        "members = [\"crates/core\", \"crates/cli\"]",
    );
    fixture.write("Cargo.toml", &root);
    for member in ["bare", "ffi", "os"] {
        fs::remove_dir_all(fixture.root.join("crates").join(member)).expect("remove member");
    }
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-q", "-m", "two"]);
    fixture.written(&["--yes"]);
    let workflow = fixture.read(".github/workflows/rust-tops.yml");
    let doc: Value = serde_saphyr::from_str(&workflow).expect("workflow parses as YAML");
    let jobs = doc.get("jobs").and_then(Value::as_object).expect("jobs");
    assert!(jobs.contains_key("tops-gate-member"), "{workflow}");
    assert_eq!(
        jobs["tops-gate-member"].pointer("/strategy/matrix/member"),
        Some(&json!(["crates/cli", "crates/core"]))
    );
    assert!(jobs.contains_key("msrv"), "{workflow}");
    assert!(jobs.contains_key("tops-gate"), "{workflow}");
}

#[test]
fn a_tool_at_another_version_stops_before_anything_is_written() {
    let fixture = Fixture::new("old-mutants");
    fixture.stub(
        "cargo",
        &CARGO_STUB.replace("cargo-mutants 27.1.0", "cargo-mutants 27.0.0"),
    );
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains(
            "cargo-mutants: the adoption needs 27.1.0, found 27.0.0; run `cargo install --locked \
             cargo-mutants@27.1.0`"
        ),
        "{err}"
    );
    assert!(!out.contains("listing the workspace's tests"), "{out}");
    assert_eq!(fixture.tree(), before);
}

#[test]
fn a_class_flag_names_one_member_and_no_other() {
    let fixture = Fixture::new("one-class");
    let out = fixture.written(&["--yes", "--class", "core-x=library-util"]);
    assert!(
        out.contains("core-x: library-util (given with --class)"),
        "{out}"
    );
    assert!(out.contains("os-x: unsafe-kernel ("), "{out}");
    assert_eq!(out.matches("(given with --class)").count(), 1, "{out}");
}

#[test]
fn an_instance_at_a_virtual_root_stops_the_run() {
    let fixture = Fixture::new("root-instance");
    fixture.write("rust-tops.yaml", "old\n");
    let (code, _, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("Instances: rust-tops.yaml."), "{err}");
}

#[test]
fn a_filter_no_listed_test_matches_is_not_written() {
    let fixture = Fixture::new("unlisted-prefix");
    // `core-x` has property tests by structure, and none of them is listed.
    fixture.listing(&["plain"]);
    let out = fixture.written(&["--yes", "--owner", "me"]);
    assert!(!out.contains("test_filter"), "{out}");
    let core = fixture.read("crates/core/rust-tops.yaml");
    assert!(core.contains("layer: \"property\""), "{core}");
}

#[test]
fn with_no_rust_version_the_toolchain_is_the_one_the_kit_pins() {
    let fixture = Fixture::new("no-msrv");
    let members = ["bare", "cli", "core", "ffi", "os"].map(|name| format!("crates/{name}/"));
    for dir in std::iter::once(String::new()).chain(members) {
        let rel = format!("{dir}Cargo.toml");
        let kept: String = fixture
            .read(&rel)
            .lines()
            .filter(|line| !line.starts_with("rust-version"))
            .map(|line| format!("{line}\n"))
            .collect();
        fixture.write(&rel, &kept);
    }
    fixture.written(&["--yes"]);
    let toolchain = fixture.read("rust-toolchain.toml");
    assert!(toolchain.contains("channel = \"1.99.1\""), "{toolchain}");
}

#[test]
fn only_tests_that_run_a_crate_s_own_binary_look_like_acceptance_tests() {
    let fixture = Fixture::new("journeys");
    fixture.write(
        "crates/cli/tests/other.rs",
        "#[test]\nfn other() {\n    cargo_bin(\"cli-x\");\n}\n",
    );
    fixture.write("crates/cli/tests/plain.rs", "#[test]\nfn nothing() {}\n");
    // `ffi-x` builds no binary, whatever its tests say.
    fixture.write(
        "crates/ffi/tests/j.rs",
        "#[test]\nfn j() {\n    cargo_bin(\"x\");\n}\n",
    );
    fixture.listing(&["plain"]);
    fixture.written(&["--yes", "--owner", "me"]);
    let ffi = fixture.read("crates/ffi/rust-tops.yaml");
    assert!(!ffi.contains("look like"), "{ffi}");
    let cli = fixture.read("crates/cli/rust-tops.yaml");
    let want = "3 of this crate's tests look like acceptance tests";
    assert!(cli.contains(want), "{cli}");
}

#[test]
fn the_tests_are_listed_with_the_ci_profile_when_there_is_one() {
    let listed_with = |name: &str, config: Option<&str>| {
        let fixture = Fixture::new(name);
        if let Some(config) = config {
            fixture.write(".config/nextest.toml", config);
        }
        fixture.written(&["--yes"]);
        fs::read_to_string(fixture.base.join("list-args")).expect("listed")
    };
    let plain = listed_with("no-profile", None);
    assert!(!plain.contains("--profile"), "{plain}");
    let ci = listed_with("ci-profile", Some("[profile.ci]\n"));
    assert!(ci.contains("--profile ci"), "{ci}");
}

#[test]
fn a_gate_that_cannot_run_gives_resume_its_exit_code() {
    let fixture = Fixture::new("no-run");
    fixture.written(&["--yes"]);
    fixture.commit();
    fixture.stub(
        "cargo",
        &CARGO_STUB.replace("cargo-nextest 0.9.145", "cargo-nextest 0.9.100"),
    );
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(out.contains("the gate stopped with exit 3"), "{out}");
}

#[test]
fn a_hand_over_with_nothing_to_warn_of_has_no_note() {
    let fixture = Fixture::new("no-note");
    let out = fixture.written(&["--yes"]);
    assert!(!out.contains("note:"), "{out}");
    assert!(out.contains("  git add -- "), "{out}");
    assert!(!out.contains("Cargo.lock"), "{out}");
}

#[test]
fn a_cargo_lock_the_run_made_is_handed_over_with_the_rest() {
    let fixture = Fixture::new("made-lock");
    fixture.git(&["rm", "-q", "Cargo.lock"]);
    fixture.git(&["commit", "-q", "-m", "no lock"]);
    let out = fixture.written(&["--yes"]);
    assert!(out.contains(" Cargo.lock && git commit"), "{out}");
    assert!(!out.contains("note:"), "{out}");
}

#[test]
fn the_hand_over_says_what_the_commit_would_miss() {
    let fixture = Fixture::new("notes");
    // A lock that is there and not tracked, an ignored file, an old ledger.
    fixture.git(&["rm", "-q", "--cached", "Cargo.lock"]);
    fixture.git(&["commit", "-q", "-m", "untracked lock"]);
    fixture.write(".gitignore", "/target\nRUST-TOPS.md\n");
    fixture.write("crates/core/rust-tops-baseline.json", "{}\n");
    let out = fixture.written(&["--yes"]);
    for want in [
        "note: Cargo.lock is not committed, and the lock_honesty law asks for it to be",
        "note: RUST-TOPS.md is ignored by git",
        "git add --force -- ",
        "note: remove crates/core/rust-tops-baseline.json before --resume",
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}

#[test]
fn a_pinned_toolchain_the_host_lacks_is_the_one_asked_for() {
    let fixture = Fixture::new("pinned-missing");
    fixture.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.95.0\"\n");
    fs::write(fixture.base.join("home/missing"), "1.95.0\n").expect("write");
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains("rustc: the adoption needs 1.95.0,"), "{err}");
}

#[test]
fn a_root_file_under_the_other_name_its_tool_reads_is_kept() {
    let fixture = Fixture::new("also-read");
    fixture.write(".clippy.toml", "# ours\n");
    let out = fixture.written(&["--yes"]);
    assert!(out.contains("kept existing .clippy.toml"), "{out}");
    assert!(!fixture.root.join("clippy.toml").exists());
}

/// A `rustup` that lists the components installed, minus those named in
/// `$HOME/missing-component`.
const RUSTUP_STUB: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "rustup 1.29.4 (stub)"; exit 0; fi
[ "$*" = "component list --installed" ] || exit 1
for c in cargo clippy rustfmt rust-std rustc llvm-tools; do
  grep -qx "$c" "$HOME/missing-component" 2>/dev/null || echo "$c-aarch64-apple-darwin"
done
"#;

/// `rustup` before 1.28.1: it ignores `RUSTUP_AUTO_INSTALL=0`; a proxy called
/// for a missing toolchain writes `$HOME/download-sentinel`.
const OLD_RUSTUP_STUB: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "rustup 1.26.0 (stub)"; exit 0; fi
if [ "$1 $2" = "toolchain list" ]; then echo "1.99.1-aarch64-apple-darwin (default)"; exit 0; fi
echo "old rustup proxy $*" >> "$HOME/download-sentinel"
exit 1
"#;

fn stub_old_rustup(fixture: &Fixture) {
    fixture.stub("rustup", OLD_RUSTUP_STUB);
    fixture.stub(
        "rustc",
        &RUSTC_STUB.replace(
            "case $channel in",
            "if [ \"$channel\" = \"1.80.0\" ]; then : > \"$HOME/download-sentinel\"; fi\ncase $channel in",
        ),
    );
    fixture.stub(
        "cargo",
        &CARGO_STUB.replace(
            "here=${0%/bin/cargo}",
            "here=${0%/bin/cargo}\nif [ \"${RUSTUP_TOOLCHAIN:-}\" = \"1.80.0\" ]; then : > \"$HOME/download-sentinel\"; fi",
        ),
    );
}

#[test]
fn an_old_rustup_refuses_missing_toolchains_before_any_proxy_runs() {
    let fixture = Fixture::new("old-rustup");
    let root = fixture
        .read("Cargo.toml")
        .replace("rust-version = \"1.89\"", "rust-version = \"1.80\"");
    fixture.write("Cargo.toml", &root);
    fixture.git(&["commit", "-qam", "msrv 1.80"]);
    stub_old_rustup(&fixture);
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--plan"]);
    assert_eq!(code, 0, "{out}{err}");
    for want in [
        "would stop: rustc: the adoption needs 1.80.0",
        "rustup 1.26.0",
        "rustup 1.28.1+",
        "rustup toolchain install 1.80.0",
    ] {
        assert!(out.contains(want), "{want}: {out}{err}");
    }
    assert!(!fixture.base.join("home/download-sentinel").exists());
    let (code, out, err) = fixture.adopt(&["--yes", "--owner", "me"]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains("1.80.0") && err.contains("rustup 1.28.1+"),
        "{err}"
    );
    assert_eq!(fixture.tree(), before);
    assert!(!fixture.base.join("home/download-sentinel").exists());
}

#[test]
fn the_toolchain_written_is_the_exact_one_the_lock_pins_with_its_components() {
    let fixture = Fixture::new("exact");
    fixture.written(&["--yes"]);
    let toolchain = fixture.read("rust-toolchain.toml");
    assert!(toolchain.contains("channel = \"1.89.0\""), "{toolchain}");
    let want = "components = [\"clippy\", \"rustfmt\", \"llvm-tools-preview\"]";
    assert!(toolchain.contains(want), "{toolchain}");
    assert!(fixture
        .read("rust-tops.lock")
        .contains("rustc = \"1.89.0\""));
}

#[test]
fn a_missing_llvm_tools_component_stops_before_anything_is_written() {
    let fixture = Fixture::new("no-llvm-tools");
    fixture.stub("rustup", RUSTUP_STUB);
    let (code, out, _) = fixture.adopt(&["--plan"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        !out.contains("would stop:"),
        "all components installed: {out}"
    );
    let before = fixture.tree();
    fs::write(fixture.base.join("home/missing-component"), "llvm-tools\n").expect("write");
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(
        err.contains(
            "llvm-tools: the coverage layer needs it; run `rustup component add \
             llvm-tools-preview --toolchain 1.89.0`"
        ),
        "{err}"
    );
    assert!(!out.contains("listing the workspace's tests"), "{out}");
    assert_eq!(fixture.tree(), before);
    let (code, out, _) = fixture.adopt(&["--plan"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("would stop: llvm-tools:"), "{out}");
}

#[test]
fn a_missing_clippy_gives_the_component_line() {
    let fixture = Fixture::new("no-clippy");
    fixture.stub(
        "cargo",
        &CARGO_STUB.replace(
            "\"clippy --version\") echo \"clippy 0.1.99 (stub)\"; exit 0 ;;",
            "\"clippy --version\") exit 1 ;;",
        ),
    );
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 3, "{out}{err}");
    let want = "clippy: the adoption needs 1.89.0, `cargo clippy --version` exited 1; \
                run `rustup component add clippy --toolchain 1.89.0`";
    assert!(err.contains(want), "{err}");
    assert_eq!(fixture.tree(), before);
}

#[test]
fn a_kept_toolchain_file_is_named_and_listed_with_the_tests_built_under_it() {
    let fixture = Fixture::new("kept-toolchain");
    fixture.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.95.0\"\n");
    let out = fixture.written(&["--yes"]);
    assert!(out.contains("kept existing rust-toolchain.toml"), "{out}");
    let listed = fs::read_to_string(fixture.base.join("list-args")).expect("listed");
    assert!(listed.ends_with("[1.95.0] [0]\n"), "{listed}");
}

#[test]
fn the_tests_are_listed_under_the_toolchain_adopt_will_write() {
    let fixture = Fixture::new("listed-under");
    fixture.written(&["--yes"]);
    let listed = fs::read_to_string(fixture.base.join("list-args")).expect("listed");
    assert!(listed.ends_with("[1.89.0] [0]\n"), "{listed}");
}

#[test]
fn a_gate_with_an_invalid_config_gives_resume_exit_2() {
    let fixture = Fixture::new("gate-config");
    fixture.written(&["--yes"]);
    // A lock that is not TOML: the gate cannot read the pins it needs.
    fixture.write("rust-tops.lock", "[tools\n");
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("the gate stopped with exit 2"), "{out}");
}

/// What differs between two snapshots, by path.
fn differences(
    before: &BTreeMap<PathBuf, Vec<u8>>,
    after: &BTreeMap<PathBuf, Vec<u8>>,
) -> Vec<String> {
    let mut found = Vec::new();
    for (path, bytes) in before {
        match after.get(path) {
            None => found.push(format!("removed {}", path.display())),
            Some(now) if now != bytes => found.push(format!("changed {}", path.display())),
            Some(_) => {}
        }
    }
    found.extend(
        after
            .keys()
            .filter(|path| !before.contains_key(*path))
            .map(|path| format!("added {}", path.display())),
    );
    found
}

impl Fixture {
    /// Makes every tracked file look touched, so that a command which
    /// refreshes the index has something to write back.
    fn touch_tracked(&self) {
        let out = Command::new("git")
            .args(["ls-files"])
            .current_dir(&self.root)
            .output()
            .expect("git ls-files");
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        for rel in String::from_utf8_lossy(&out.stdout).lines() {
            let file = fs::OpenOptions::new()
                .write(true)
                .open(self.root.join(rel))
                .expect("open");
            file.set_modified(later).expect("touch");
        }
    }
}

#[test]
fn a_command_that_must_not_write_leaves_git_as_it_found_it() {
    let fixture = Fixture::new("git-quiet");
    fixture.written(&["--yes"]);
    fixture.commit();
    // A ledger already there stops `--resume` after it has read every file.
    fixture.write("crates/core/rust-tops-baseline.json", "{}\n");
    for (args, code) in [
        (&["--resume"][..], 2),
        (&["--plan"][..], 2),
        (&["--yes"][..], 2),
    ] {
        fixture.touch_tracked();
        let before = fixture.tree();
        let (got, out, err) = fixture.adopt(args);
        assert_eq!(got, code, "{args:?}: {out}{err}");
        assert_eq!(fixture.tree(), before, "{args:?}");
    }
    fixture.touch_tracked();
    let before = fixture.tree();
    fixture.tops("", &["doctor"]);
    assert_eq!(fixture.tree(), before, "doctor");
}

/// The version and directory of the toolchain these tests run under, when it
/// is a plain release.
fn running_toolchain() -> Option<(String, PathBuf)> {
    let say = |args: &[&str]| {
        let out = Command::new("rustc").args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let version = say(&["--version"])?.split_whitespace().nth(1)?.to_string();
    let parts: Vec<&str> = version.split('.').collect();
    let release = parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok());
    if !release {
        return None;
    }
    Some((version, PathBuf::from(say(&["--print", "sysroot"])?)))
}

/// The toolchain, its directory and the real `rustup`, or why a test on real
/// `rustup` does not run here.
fn real_rustup() -> Option<(String, PathBuf, PathBuf)> {
    let found = running_toolchain().zip(rustup_dir());
    if found.is_none() {
        eprintln!("not run: it needs `rustup` on PATH and a release toolchain");
    }
    found.map(|((version, sysroot), rustup)| (version, sysroot, rustup))
}

/// A directory of `PATH` that holds the real `rustup`.
fn rustup_dir() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find(|dir| dir.join("rustup").is_file())
}

/// A fixture on real `rustup`: no stand-in for `cargo`, `rustc` or `rustup`, a
/// `RUSTUP_HOME` of our own, and the toolchain at hand linked in under its
/// channel name only.
struct Real {
    fixture: Fixture,
    minor: String,
    triple: String,
    sysroot: PathBuf,
    rustup: PathBuf,
}

impl Real {
    fn new(version: &str, sysroot: PathBuf, rustup: PathBuf) -> Self {
        let fixture = Fixture::new("real-rustup");
        let minor = version
            .rsplit_once('.')
            .map(|(minor, _)| minor)
            .expect("a minor");
        let triple = sysroot
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split_once('-'))
            .map(|(_, triple)| triple.to_string())
            .expect("a toolchain directory");
        let real = Self {
            minor: minor.to_string(),
            fixture,
            triple,
            sysroot,
            rustup,
        };
        real.plugins();
        real.rust_version("1.89", &real.minor);
        fs::create_dir_all(real.toolchains()).expect("mkdir");
        real.link(&real.minor);
        real
    }

    /// The workspace's `rust-version`, from `from` to `to`.
    fn rust_version(&self, from: &str, to: &str) {
        let root = self.fixture.read("Cargo.toml").replace(
            &format!("rust-version = \"{from}\""),
            &format!("rust-version = \"{to}\""),
        );
        self.fixture.write("Cargo.toml", &root);
        self.fixture.git(&["commit", "-qam", "msrv"]);
    }

    /// The cargo plugins answer their versions, and `list` the listing.
    fn plugins(&self) {
        let bin = self.fixture.base.join("bin");
        for stub in ["cargo", "rustc"] {
            fs::remove_file(bin.join(stub)).expect("remove stub");
        }
        let listing = self.fixture.base.join("listing.json");
        for (plugin, line) in [
            ("cargo-nextest", "cargo-nextest 0.9.145 (stub)"),
            ("cargo-llvm-cov", "cargo-llvm-cov 0.9.1"),
            ("cargo-mutants", "cargo-mutants 27.1.0"),
            ("cargo-crap", "cargo-crap 0.9.0"),
            ("cargo-deny", "cargo-deny 0.18.9"),
        ] {
            let script = format!(
                "#!/bin/sh\ncase \"$2\" in\n  --version) echo '{line}'; exit 0 ;;\n  list) cat '{}'; exit 0 ;;\nesac\nexit 0\n",
                listing.display()
            );
            self.fixture.stub(plugin, &script);
        }
    }

    fn toolchains(&self) -> PathBuf {
        self.fixture.base.join("rustup/toolchains")
    }

    /// What `rustup toolchain install <name>` would leave: one more toolchain.
    fn link(&self, name: &str) {
        let at = self.toolchains().join(format!("{name}-{}", self.triple));
        std::os::unix::fs::symlink(&self.sysroot, at).expect("link");
    }

    /// Under the toolchain `cargo` hands down, and with installs off.
    fn adopt(&self, args: &[&str]) -> (i32, String, String) {
        let mut command = self.command(args);
        command
            .env("RUSTUP_AUTO_INSTALL", "0")
            .env("RUSTUP_TOOLCHAIN", &self.minor);
        Self::finish(&mut command)
    }

    /// With no toolchain handed down and no setting for installs: `rustup`
    /// reads the toolchain file where it finds one, as it does for a person.
    fn adopt_as_it_comes(&self, args: &[&str]) -> (i32, String, String) {
        let mut command = self.command(args);
        command
            .env_remove("RUSTUP_AUTO_INSTALL")
            .env_remove("RUSTUP_TOOLCHAIN");
        Self::finish(&mut command)
    }

    fn command(&self, args: &[&str]) -> Command {
        let search = std::env::join_paths([
            self.fixture.base.join("bin"),
            self.rustup.clone(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("PATH");
        let mut command = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
        command
            .env("PATH", search)
            .env("HOME", self.fixture.base.join("home"))
            .env("RUSTUP_HOME", self.fixture.base.join("rustup"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("CARGO_TARGET_DIR")
            .arg("tops")
            .arg("adopt")
            .args(args)
            .arg("--path")
            .arg(&self.fixture.root)
            .stdin(Stdio::null());
        command
    }

    fn finish(command: &mut Command) -> (i32, String, String) {
        let out = command.output().expect("spawn cargo-tops");
        (
            out.status.code().expect("a code"),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

#[test]
fn a_toolchain_installed_only_by_its_channel_name_is_not_the_exact_one() {
    let Some((version, sysroot, rustup)) = real_rustup() else {
        return;
    };
    let real = Real::new(&version, sysroot, rustup);
    let minor = real.minor.clone();
    // A `rust-version` of `x.y` asks for `x.y.0`, which is not the toolchain
    // installed as `x.y`.
    let (code, out, err) = real.adopt(&["--yes", "--owner", "me"]);
    assert_eq!(code, 3, "{out}{err}");
    let said = format!("rustc: the adoption needs {minor}.0, `rustc --version` exited 1; run `rustup toolchain install {minor}.0 --component");
    assert!(err.contains(&said), "{err}");
    real.rust_version(&minor, &version);
    // The same with an exact `rust-version`, and only the channel name there.
    let before = real.fixture.tree();
    let (code, out, err) = real.adopt(&["--yes", "--owner", "me"]);
    assert_eq!(code, 3, "{out}{err}");
    let said = format!(
        "rustc: the adoption needs {version}, `rustc --version` exited 1; run `rustup toolchain \
         install {version} --component clippy,rustfmt,llvm-tools-preview`"
    );
    assert!(err.contains(&said), "{err}");
    // Every other check goes through the missing toolchain: they say nothing.
    assert_eq!(err.matches("error:").count(), 1, "{err}");
    assert!(!out.contains("listing the workspace's tests"), "{out}");
    let after = real.fixture.tree();
    assert_eq!(differences(&before, &after), Vec::<String>::new());
    // Following that line leaves the exact toolchain, and the next run asks for no second one.
    real.link(&version);
    let (code, out, err) = real.adopt(&["--plan"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("would stop: rustc:"), "{out}");
    assert!(!out.contains("toolchain install"), "{out}");
    assert_eq!(fs::read_dir(real.toolchains()).expect("list").count(), 2);
}

#[test]
fn a_kept_toolchain_that_lacks_clippy_is_asked_for_it_by_name() {
    let fixture = Fixture::new("kept-no-clippy");
    fixture.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.95.0\"\n");
    fixture.stub(
        "cargo",
        &CARGO_STUB.replace(
            "\"clippy --version\") echo \"clippy 0.1.99 (stub)\"; exit 0 ;;",
            "\"clippy --version\") exit 1 ;;",
        ),
    );
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 3, "{out}{err}");
    let want = "clippy: the adoption needs 1.95.0, `cargo clippy --version` exited 1; \
                run `rustup component add clippy --toolchain 1.95.0`";
    assert!(err.contains(want), "{err}");
    assert_eq!(differences(&before, &fixture.tree()), Vec::<String>::new());
}

#[test]
fn nothing_adopt_runs_before_the_files_are_written_may_install() {
    let fixture = Fixture::new("no-installs");
    for args in [&["--plan"][..], &["--yes"]] {
        fs::remove_file(fixture.base.join("metadata-installs")).ok();
        fixture.adopt(args);
        let said = fs::read_to_string(fixture.base.join("metadata-installs")).expect("metadata");
        assert_eq!(said, "0\n", "{args:?}");
        fixture.git(&["checkout", "-q", "--", "."]);
        fixture.git(&["clean", "-qfd", "--", "."]);
    }
}

#[test]
fn a_kept_toolchain_the_host_lacks_is_exit_3_before_anything_runs() {
    let fixture = Fixture::new("kept-absent");
    fixture.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.95.0\"\n");
    fs::write(fixture.base.join("home/missing"), "1.95.0\n").expect("write");
    let before = fixture.tree();
    let line = "rustc: the adoption needs 1.95.0, `rustc --version` exited 1; run `rustup \
                toolchain install 1.95.0 --component clippy,rustfmt,llvm-tools-preview`";
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains(line), "{err}");
    let (code, out, _) = fixture.adopt(&["--plan"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("would stop: {line}")), "{out}");
    assert!(
        !fixture.base.join("metadata-installs").exists(),
        "no cargo ran"
    );
    assert_eq!(differences(&before, &fixture.tree()), Vec::<String>::new());
}

#[test]
fn a_kept_file_naming_an_absent_toolchain_installs_nothing() {
    let Some((version, sysroot, rustup)) = real_rustup() else {
        return;
    };
    let real = Real::new(&version, sysroot, rustup);
    // The toolchain is there under its channel name only; the file names the exact one.
    real.fixture.write(
        "rust-toolchain.toml",
        &format!("[toolchain]\nchannel = \"{version}\"\n"),
    );
    let before = real.fixture.tree();
    let line = format!(
        "rustc: the adoption needs {version}, `rustc --version` exited 1; run `rustup toolchain \
         install {version} --component clippy,rustfmt,llvm-tools-preview`"
    );
    // `rustup` is left to its own settings: it would install a toolchain for the file.
    let (code, out, err) = real.adopt_as_it_comes(&["--plan"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains(&format!("would stop: {line}")), "{out}");
    let (code, out, err) = real.adopt_as_it_comes(&["--yes", "--owner", "me"]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains(&line), "{err}");
    assert_eq!(err.matches("error:").count(), 1, "{err}");
    assert_eq!(fs::read_dir(real.toolchains()).expect("list").count(), 1);
    assert_eq!(
        differences(&before, &real.fixture.tree()),
        Vec::<String>::new()
    );
    // Following the line leaves the toolchain the file names, and the next run asks for no more.
    real.link(&version);
    let (code, out, err) = real.adopt_as_it_comes(&["--plan"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!out.contains("would stop: rustc:"), "{out}");
    assert_eq!(fs::read_dir(real.toolchains()).expect("list").count(), 2);
}

fn library_member(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\nrust-version = \"1.89\"\n\n[lints]\nworkspace = true\n"
    )
}

const CLIPPY_ALL_TESTS: &str = "mod tests {\n    proptest! {\n        #[test]\n        fn rp_one(x in 0..9u8) {}\n        #[test]\n        fn rp_two(x in 0..9u8) {}\n    }\n    #[test]\n    fn plain() {}\n}\n";

fn two_virtual_members(name: &str) -> Fixture {
    let fixture = Fixture::new(name);
    fs::remove_dir_all(fixture.root.join("crates")).expect("remove crates");
    let root = "[workspace]\nresolver = \"2\"\nmembers = [\"a\", \"b\"]\n\n[workspace.package]\nedition = \"2021\"\nrust-version = \"1.89\"\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
    fixture.write("Cargo.toml", root);
    for member in ["a", "b"] {
        fixture.write(&format!("{member}/Cargo.toml"), &library_member(member));
        fixture.write(&format!("{member}/src/lib.rs"), CLIPPY_ALL_TESTS);
    }
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-qm", "two libraries"]);
    fixture.listing(&["tests::rp_one", "tests::rp_two", "tests::plain"]);
    fixture
}

fn run_printed(fixture: &Fixture, args: &[&str]) -> Output {
    let search = std::env::join_paths([
        fixture.base.join("bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ])
    .expect("PATH");
    Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .env("PATH", search)
        .env("HOME", fixture.base.join("home"))
        .env("REAL_CARGO", env!("CARGO"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", &fixture.base)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CI")
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("RUSTUP_AUTO_INSTALL")
        .arg("tops")
        .args(args)
        .current_dir(&fixture.root)
        .stdin(Stdio::null())
        .output()
        .expect("spawn cargo-tops")
}

fn run_printed_ok(fixture: &Fixture, commands: &[&[&str]]) {
    for args in commands {
        let out = run_printed(fixture, args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn assert_record_exemptions(fixture: &Fixture, record: &str) {
    for member in ["a", "b"] {
        let doc: Value = serde_saphyr::from_str(&fixture.read(&format!("{member}/rust-tops.yaml")))
            .expect("member yaml");
        let exemptions = doc
            .get("exemptions")
            .and_then(Value::as_array)
            .expect("exemptions");
        assert!(
            exemptions
                .iter()
                .any(|entry| entry.get("layer").and_then(Value::as_str) == Some("acceptance")),
            "{member}: {exemptions:?}"
        );
        for entry in exemptions {
            let text = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or("");
            let symbol = entry.get("symbol").and_then(Value::as_str).unwrap_or("-");
            let want = format!(
                "| `{member}/{}` | {symbol} | `{}` | {} | {} | `{}` |",
                text("path"),
                text("layer"),
                text("reason"),
                text("owner"),
                text("expires")
            );
            assert!(record.contains(&want), "{want}\n{record}");
        }
    }
}

#[test]
fn a_virtual_workspace_record_names_each_member_ledger_exemption_and_command() {
    let fixture = two_virtual_members("guide-virtual");
    fixture.written(&["--yes", "--owner", "fixture", "--expires", "2099-01-01"]);
    let record = fixture.read("RUST-TOPS.md");
    assert!(!record.contains("crap-baseline"), "{record}");
    for want in [
        "cargo tops check --path a",
        "cargo tops gate --max-tier 1 --path a",
        "cargo tops check --path b",
        "cargo tops gate --max-tier 1 --path b",
        "Baseline: `a/rust-tops-baseline.json`",
        "Baseline: `b/rust-tops-baseline.json`",
        "cargo tops baseline --path a",
        "cargo tops baseline --check --base origin/main --path b",
    ] {
        assert!(record.contains(want), "{want}\n{record}");
    }
    assert_record_exemptions(&fixture, &record);
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{out}{err}");
    for ledger in ["a/rust-tops-baseline.json", "b/rust-tops-baseline.json"] {
        assert!(fixture.root.join(ledger).is_file(), "{ledger} missing");
    }
    run_printed_ok(
        &fixture,
        &[
            &["check", "--path", "a"],
            &["gate", "--max-tier", "1", "--path", "a"],
            &["check", "--path", "b"],
            &["gate", "--max-tier", "1", "--path", "b"],
        ],
    );
}

#[test]
fn a_root_package_and_nested_member_keep_bare_root_commands() {
    let fixture = Fixture::new("guide-root-package");
    fs::remove_dir_all(fixture.root.join("crates")).expect("remove crates");
    let root = "[package]\nname = \"root\"\nversion = \"0.1.0\"\nedition = \"2021\"\nrust-version = \"1.89\"\n\n[workspace]\nresolver = \"2\"\nmembers = [\"nested\"]\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
    fixture.write("Cargo.toml", root);
    fixture.write("src/lib.rs", CLIPPY_ALL_TESTS);
    fixture.write("nested/Cargo.toml", &library_member("nested"));
    fixture.write("nested/src/lib.rs", CLIPPY_ALL_TESTS);
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-qm", "root and nested"]);
    fixture.listing(&["tests::rp_one", "tests::rp_two", "tests::plain"]);
    fixture.written(&["--yes", "--owner", "fixture"]);
    let record = fixture.read("RUST-TOPS.md");
    for want in [
        "\ncargo tops check\n",
        "\ncargo tops gate --max-tier 1\n",
        "cargo tops check --path nested",
        "cargo tops gate --max-tier 1 --path nested",
        "Baseline: `rust-tops-baseline.json`",
        "Baseline: `nested/rust-tops-baseline.json`",
        "cargo tops baseline\n",
        "cargo tops baseline --check --base origin/main\n",
        "cargo tops baseline --path nested",
        "cargo tops baseline --check --base origin/main --path nested",
    ] {
        assert!(record.contains(want), "{want}\n{record}");
    }
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{out}{err}");
    run_printed_ok(
        &fixture,
        &[
            &["check"],
            &["gate", "--max-tier", "1"],
            &["check", "--path", "nested"],
            &["gate", "--max-tier", "1", "--path", "nested"],
        ],
    );
}

#[test]
fn a_hand_maintained_record_is_kept_and_resume_never_rewrites_it() {
    let fixture = Fixture::new("guide-hand-record");
    fixture.write("RUST-TOPS.md", "# Hand maintained record\n");
    let out = fixture.written(&["--yes"]);
    assert!(out.contains("kept existing RUST-TOPS.md"), "{out}");
    assert_eq!(fixture.read("RUST-TOPS.md"), "# Hand maintained record\n");
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(fixture.read("RUST-TOPS.md"), "# Hand maintained record\n");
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

fn skill_files() -> Vec<(String, Vec<u8>)> {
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
            files.push((format!(".agents/skills/{skill}/{entry}"), text.into_bytes()));
        }
    }
    files
}

#[test]
fn plan_surfaces_all_eleven_skill_writes_and_the_no_skills_skip() {
    let fixture = Fixture::new("plan-skills");
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--plan"]);
    assert_eq!(code, 0, "{out}{err}");
    for (rel, _) in skill_files() {
        assert!(
            out.lines().any(|line| line == format!("would write {rel}")),
            "{rel}: {out}"
        );
    }
    assert!(!out.contains("would not mount"), "{out}");
    assert_eq!(fixture.tree(), before);
    let (code, out, err) = fixture.adopt(&["--plan", "--no-skills"]);
    assert_eq!(code, 0, "{out}{err}");
    let skip = "would not mount .agents/skills/rust-tops-* (--no-skills)";
    assert!(out.lines().any(|line| line == skip), "{out}");
    assert!(
        !out.lines()
            .any(|line| line.contains(".agents/skills/rust-tops-") && line != skip),
        "{out}"
    );
    assert_eq!(fixture.tree(), before);
}

fn seed_skills(fixture: &Fixture, stale: &str) {
    for (rel, bytes) in &skill_files() {
        if rel != stale {
            fixture.write(rel, std::str::from_utf8(bytes).expect("skill UTF-8"));
        }
    }
}

#[test]
fn plan_marks_a_drifted_skill_for_refresh_and_identical_skills_as_kept() {
    let fixture = Fixture::new("plan-skill-refresh");
    let files = skill_files();
    let drifted = ".agents/skills/rust-tops-gate/SKILL.md";
    seed_skills(&fixture, drifted);
    fixture.write(drifted, "stale\n");
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--plan"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.lines()
            .any(|line| line == format!("would refresh {drifted}")),
        "{out}"
    );
    for (rel, _) in &files {
        if rel != drifted {
            assert!(
                out.lines()
                    .any(|line| line == format!("would keep existing {rel}")),
                "{rel}: {out}"
            );
        }
    }
    assert_eq!(fixture.tree(), before);
}

#[test]
fn adopt_mounts_eleven_managed_skills_and_hands_them_to_git_add() {
    let fixture = Fixture::new("mount-skills");
    let out = fixture.written(&["--yes"]);
    let files = skill_files();
    assert_eq!(files.len(), 11);
    for (rel, bytes) in &files {
        let path = fixture.root.join(rel);
        let meta = fs::symlink_metadata(&path).expect("skill metadata");
        assert!(meta.file_type().is_file(), "{rel}");
        assert_eq!(&fs::read(&path).expect("skill bytes"), bytes, "{rel}");
        assert!(out.contains(&format!("\n  {rel}")), "{rel}: {out}");
    }
    let add = out
        .lines()
        .find(|line| line.trim_start().starts_with("git add -- "))
        .expect("git add line");
    for (rel, _) in &files {
        assert!(add.contains(rel), "{rel}: {add}");
    }
    for rel in [".claude", ".cursor", ".grok", "CLAUDE.md", "docs/REVIEW.md"] {
        assert!(!fixture.root.join(rel).exists(), "{rel}");
    }
}

fn assert_refreshed_output(
    fixture: &Fixture,
    files: &[(String, Vec<u8>)],
    drifted: &str,
) -> String {
    let out = fixture.written(&["--yes"]);
    for (rel, bytes) in files {
        assert_eq!(
            &fs::read(fixture.root.join(rel)).expect("skill"),
            bytes,
            "{rel}"
        );
        let kept = format!("kept existing {rel}");
        let found = out.lines().any(|line| line == kept);
        assert_eq!(found, rel != drifted, "{rel}: {out}");
    }
    let add = out
        .lines()
        .find(|line| line.trim_start().starts_with("git add -- "))
        .expect("git add line");
    assert!(add.contains(drifted), "{add}");
    for (rel, _) in files {
        assert!(rel == drifted || !add.contains(rel), "{rel}: {add}");
    }
    out
}

#[test]
fn adopt_refreshes_drifted_skills_skips_identical_and_preserves_other_skills() {
    let fixture = Fixture::new("refresh-skills");
    let files = skill_files();
    let drifted = ".agents/skills/rust-tops-gate/SKILL.md";
    seed_skills(&fixture, drifted);
    fixture.write(drifted, "stale\n");
    fixture.write(".agents/skills/custom/SKILL.md", "mine\n");
    fixture.write(".claude/skills/rust-tops-adopt/SKILL.md", "claude mine\n");
    fixture.write(".cursor/skills/rust-tops-adopt/SKILL.md", "cursor mine\n");
    fixture.write(".grok/skills/rust-tops-gate/SKILL.md", "grok mine\n");
    let out = assert_refreshed_output(&fixture, &files, drifted);
    assert!(
        !out.contains(".grok/skills/rust-tops-gate/SKILL.md"),
        "{out}"
    );
    assert_eq!(fixture.read(".agents/skills/custom/SKILL.md"), "mine\n");
    assert_eq!(
        fixture.read(".claude/skills/rust-tops-adopt/SKILL.md"),
        "claude mine\n"
    );
    assert_eq!(
        fixture.read(".cursor/skills/rust-tops-adopt/SKILL.md"),
        "cursor mine\n"
    );
    assert_eq!(
        fixture.read(".grok/skills/rust-tops-gate/SKILL.md"),
        "grok mine\n"
    );
}

#[test]
fn no_skills_skips_the_mount_and_resume_stays_clean() {
    let fixture = Fixture::new("no-skills");
    fixture.write(".agents/skills/custom/SKILL.md", "mine\n");
    let out = fixture.written(&["--yes", "--no-skills"]);
    assert!(!out.contains(".agents/skills/rust-tops-"), "{out}");
    assert!(!fixture.root.join(".agents/skills/rust-tops-adopt").exists());
    assert_eq!(fixture.read(".agents/skills/custom/SKILL.md"), "mine\n");
    fixture.commit();
    let (code, out, err) = fixture.adopt(&["--resume"]);
    assert_eq!(code, 0, "{out}{err}");
}

fn refused(name: &str, seed: impl FnOnce(&Fixture), parts: &[&str]) {
    let fixture = Fixture::new(name);
    seed(&fixture);
    let before = fixture.tree();
    let (code, out, err) = fixture.adopt(&["--yes"]);
    assert_eq!(code, 2, "{out}{err}");
    for part in parts {
        assert!(err.contains(part), "{part}: {err}");
    }
    assert_eq!(fixture.tree(), before, "{name}: {err}");
}

#[test]
fn adopt_refuses_a_symlinked_agents_directory_before_writing() {
    refused(
        "skills-link-agents",
        |fixture| {
            fs::create_dir(fixture.root.join("real-agents")).expect("mkdir");
            symlink("real-agents", fixture.root.join(".agents")).expect("symlink");
        },
        &["refusing to mount", ".agents is a symlink"],
    );
}

#[test]
fn adopt_refuses_a_symlinked_skills_directory_before_writing() {
    refused(
        "skills-link-skills",
        |fixture| {
            fs::create_dir_all(fixture.root.join(".agents")).expect("mkdir");
            fs::create_dir(fixture.root.join("real-skills")).expect("mkdir");
            symlink("../real-skills", fixture.root.join(".agents/skills")).expect("symlink");
        },
        &["refusing to mount", ".agents/skills is a symlink"],
    );
}

#[test]
fn adopt_refuses_a_symlinked_skill_file_before_writing() {
    refused(
        "skills-link-file",
        |fixture| {
            fixture.write("target.txt", "target\n");
            let dir = fixture.root.join(".agents/skills/rust-tops-port");
            fs::create_dir_all(&dir).expect("mkdir");
            symlink(
                fixture.root.join("target.txt"),
                dir.join("rust-tops-port.nu"),
            )
            .expect("symlink");
        },
        &[
            "refusing to mount .agents/skills/rust-tops-port/rust-tops-port.nu",
            "is a symlink",
        ],
    );
}

#[test]
fn adopt_refuses_a_file_where_a_skill_directory_belongs() {
    refused(
        "skills-type-dir",
        |fixture| fixture.write(".agents/skills/rust-tops-style", "not a directory\n"),
        &[
            "refusing to mount .agents/skills/rust-tops-style/SKILL.md",
            "is not a directory",
        ],
    );
}

#[test]
fn adopt_refuses_a_directory_where_a_skill_file_belongs() {
    refused(
        "skills-type-file",
        |fixture| {
            fs::create_dir_all(fixture.root.join(".agents/skills/rust-tops-adopt/SKILL.md"))
                .expect("mkdir");
        },
        &[
            "refusing to mount .agents/skills/rust-tops-adopt/SKILL.md",
            "is not a regular file",
        ],
    );
}

#[test]
fn adopt_refuses_a_read_only_skill_file_before_writing() {
    refused(
        "skills-read-only",
        |fixture| {
            let path = fixture.root.join(".agents/skills/rust-tops-adopt/SKILL.md");
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(&path, "stale\n").expect("write");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).expect("chmod");
        },
        &[
            "refusing to mount .agents/skills/rust-tops-adopt/SKILL.md",
            "is read-only",
        ],
    );
}

#[test]
fn adopt_refuses_an_unreadable_skill_file_before_writing() {
    let fixture = Fixture::new("skills-unreadable-file");
    let path = fixture.root.join(".agents/skills/rust-tops-adopt/SKILL.md");
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, "target\n").expect("write");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).expect("chmod");
    let (code, out, err) = fixture.adopt(&["--yes"]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("restore");
    assert_eq!(code, 2, "{out}{err}");
    assert!(err.contains("Permission denied"), "{err}");
    assert!(!fixture.root.join("rust-tops.lock").exists());
}

#[test]
fn adopt_refuses_an_unsearchable_agents_directory_before_writing() {
    let fixture = Fixture::new("skills-unsearchable");
    let agents = fixture.root.join(".agents");
    fs::create_dir(&agents).expect("mkdir");
    fs::set_permissions(&agents, fs::Permissions::from_mode(0o000)).expect("chmod");
    let (code, out, err) = fixture.adopt(&["--yes"]);
    fs::set_permissions(&agents, fs::Permissions::from_mode(0o755)).expect("restore");
    assert_eq!(code, 2, "{out}{err}");
    assert!(err.contains("cannot be inspected"), "{err}");
    assert!(err.contains("Permission denied"), "{err}");
    assert!(!fixture.root.join("rust-tops.lock").exists());
}
