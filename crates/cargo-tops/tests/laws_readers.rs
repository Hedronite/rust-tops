//! Table-driven met, unmet and attack fixtures for the 15 law fact readers,
//! plus the X3 required-law honesty checks under protocol 1.8.0 and 1.7.0.
//!
//! Each fixture is a committed `cargo tops init --laws` repo judged through
//! `cargo tops gate --only laws` (or the layers a run-dependent law needs),
//! with stubbed Cargo and plugin tools. Reader rows use protocol 1.7.0 so a
//! target law is read in isolation; the X3 tests use 1.8.0 and 1.7.0 against
//! the same fixture.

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
      printf '%s\n' '{"data":[{"files":[{"filename":"src/lib.rs","summary":{"lines":{"count":1,"covered":1},"regions":{"count":1,"covered":1}}}]}],"entries":[]}' > "$arg"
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

#[derive(Clone, Debug)]
enum WorkflowMode {
    Keep,
    Absent,
    Text(String),
}

#[derive(Clone, Debug)]
enum ToolchainMode {
    Keep,
    Absent,
}

#[derive(Clone, Debug, Default)]
struct Setup {
    class: Option<String>,
    protocol: Option<String>,
    workflow: Option<WorkflowMode>,
    gitlab: bool,
    toolchain: Option<ToolchainMode>,
    cargo_extra: Option<String>,
    parent_config: Option<String>,
    enable_bench: bool,
    gate_args: Option<Vec<String>>,
    version_answer: Option<(String, Option<String>)>,
    fail_cargo: Option<String>,
    dirty_lock: bool,
}

impl Setup {
    fn new() -> Self {
        Self::default()
    }
    fn class(mut self, class: &str) -> Self {
        self.class = Some(class.to_string());
        self
    }
    fn protocol(mut self, protocol: &str) -> Self {
        self.protocol = Some(protocol.to_string());
        self
    }
    fn workflow(mut self, text: impl Into<String>) -> Self {
        self.workflow = Some(WorkflowMode::Text(text.into()));
        self
    }
    fn no_workflow(mut self) -> Self {
        self.workflow = Some(WorkflowMode::Absent);
        self
    }
    fn gitlab(mut self) -> Self {
        self.gitlab = true;
        self
    }
    fn no_toolchain(mut self) -> Self {
        self.toolchain = Some(ToolchainMode::Absent);
        self
    }
    fn cargo(mut self, extra: &str) -> Self {
        self.cargo_extra = Some(extra.to_string());
        self
    }
    fn parent_config(mut self, text: &str) -> Self {
        self.parent_config = Some(text.to_string());
        self
    }
    fn bench(mut self) -> Self {
        self.enable_bench = true;
        self
    }
    fn args(mut self, args: &[&str]) -> Self {
        self.gate_args = Some(args.iter().map(|arg| (*arg).to_string()).collect());
        self
    }
    fn version_answer(mut self, sub: &str, answer: Option<&str>) -> Self {
        self.version_answer = Some((sub.to_string(), answer.map(str::to_string)));
        self
    }
    fn fail_cargo(mut self, pattern: &str) -> Self {
        self.fail_cargo = Some(pattern.to_string());
        self
    }
    fn dirty_lock(mut self) -> Self {
        self.dirty_lock = true;
        self
    }
}

struct Case {
    name: String,
    law: &'static str,
    status: &'static str,
    verdict: Option<&'static str>,
    expected_case: Option<&'static str>,
    setup: Setup,
}

fn checked(
    name: &str,
    law: &'static str,
    verdict: &'static str,
    expected_case: &'static str,
    setup: Setup,
) -> Case {
    Case {
        name: name.to_string(),
        law,
        status: "checked",
        verdict: Some(verdict),
        expected_case: Some(expected_case),
        setup,
    }
}

fn not_evaluated(name: &str, law: &'static str, setup: Setup) -> Case {
    Case {
        name: name.to_string(),
        law,
        status: "not-evaluated",
        verdict: None,
        expected_case: None,
        setup,
    }
}

fn flow(jobs: &[String]) -> String {
    format!("name: readers\non: pull_request\njobs:\n{}", jobs.concat())
}

fn flow_env(env_yaml: &str, jobs: &[String]) -> String {
    format!(
        "name: readers\non: pull_request\nenv:\n{env_yaml}jobs:\n{}",
        jobs.concat()
    )
}

fn job(id: &str, steps: &[String]) -> String {
    format!(
        "  {id}:\n    runs-on: ubuntu-latest\n    steps:\n{}",
        steps.concat()
    )
}

fn run(cmd: &str) -> String {
    format!("      - run: {cmd}\n")
}

fn block(lines: &[&str]) -> String {
    let mut text = String::from("      - run: |\n");
    for line in lines {
        text.push_str(&format!("          {line}\n"));
    }
    text
}

fn pin(version: &str) -> String {
    format!(
        "      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: \"{version}\"\n"
    )
}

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
        let scratch = Scratch::temp(&format!("cargo-tops-readers-{name}")).expect("scratch");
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

fn answer_version(fixture: &Fixture, sub: &str, answer: Option<&str>) {
    let reply = answer.map_or_else(
        || "exit 101".to_string(),
        |line| format!("echo '{line}'; exit 0"),
    );
    let body = CARGO_STUB.replacen(
        "#!/bin/sh\n",
        &format!("#!/bin/sh\nif [ \"$1 $2\" = \"{sub} --version\" ]; then {reply}; fi\n"),
        1,
    );
    stub(&fixture.bin, "cargo", &body);
}

fn fail_cargo(fixture: &Fixture, pattern: &str) {
    let body = CARGO_STUB.replacen(
        "#!/bin/sh\n",
        &format!("#!/bin/sh\ncase \"$*\" in {pattern})\n  exit 2\n  ;;\nesac\n"),
        1,
    );
    stub(&fixture.bin, "cargo", &body);
}

fn apply_yaml(fixture: &Fixture, setup: &Setup) {
    let protocol = setup.protocol.as_deref().unwrap_or("1.7.0").to_string();
    let bench = setup.enable_bench;
    edit_yaml(fixture, |doc| {
        if let Some(version) = doc.pointer_mut("/protocol/version") {
            *version = json!(protocol);
        }
        if !bench {
            return;
        }
        let layers = doc.pointer_mut("/layers").and_then(Value::as_array_mut);
        for layer in layers.into_iter().flatten() {
            if layer.get("id").and_then(Value::as_str) == Some("bench-criterion") {
                if let Some(enabled) = layer.get_mut("enabled") {
                    *enabled = json!(true);
                }
            }
        }
    });
}

fn apply_files(fixture: &Fixture, setup: &Setup) {
    match setup.workflow.as_ref().unwrap_or(&WorkflowMode::Keep) {
        WorkflowMode::Keep => {}
        WorkflowMode::Absent => {
            fs::remove_dir_all(fixture.repo.join(".github")).ok();
        }
        WorkflowMode::Text(text) => {
            fs::create_dir_all(fixture.repo.join(".github/workflows")).expect("mkdir workflows");
            fs::write(fixture.repo.join(".github/workflows/rust-tops.yml"), text)
                .expect("workflow");
        }
    }
    if setup.gitlab {
        fs::write(fixture.repo.join(".gitlab-ci.yml"), "stages: [test]\n").expect("gitlab");
    }
    if let Some(text) = &setup.parent_config {
        fs::create_dir_all(fixture.root.join(".cargo")).expect("mkdir config");
        fs::write(fixture.root.join(".cargo/config.toml"), text).expect("parent config");
    }
}

fn apply_after(fixture: &Fixture, setup: &Setup) {
    if let Some(extra) = &setup.cargo_extra {
        let manifest = fixture.repo.join("Cargo.toml");
        let mut text = fs::read_to_string(&manifest).expect("manifest");
        text.push_str(extra);
        fs::write(&manifest, text).expect("write manifest");
    }
    if setup.dirty_lock {
        let lock = fixture.repo.join("Cargo.lock");
        let mut text = fs::read_to_string(&lock).expect("lock");
        text.push('\n');
        fs::write(&lock, text).expect("write lock");
    }
    if let Some((sub, answer)) = &setup.version_answer {
        answer_version(fixture, sub, answer.as_deref());
    }
    if let Some(pattern) = &setup.fail_cargo {
        fail_cargo(fixture, pattern);
    }
}

fn apply_setup(fixture: &Fixture, setup: &Setup) {
    apply_yaml(fixture, setup);
    match setup.toolchain.as_ref().unwrap_or(&ToolchainMode::Keep) {
        ToolchainMode::Keep => {}
        ToolchainMode::Absent => {
            fs::remove_file(fixture.repo.join("rust-toolchain.toml")).ok();
        }
    }
    apply_files(fixture, setup);
    adopt(fixture);
    apply_after(fixture, setup);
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

fn report(fixture: &Fixture) -> Value {
    let raw = fs::read_to_string(fixture.repo.join("target/rust-tops/report.json"))
        .expect("read report.json");
    serde_json::from_str(&raw).expect("report.json is json")
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).expect(key)
}

fn law<'a>(cases: &'a Value, name: &str) -> &'a Value {
    field(cases, "laws")
        .as_array()
        .expect("laws")
        .iter()
        .find(|row| field(row, "law") == name)
        .expect("named law row")
}

fn check_case(case: &Case) {
    let fixture = Fixture::new(
        &case.name,
        case.setup.class.as_deref().unwrap_or("library-core"),
    );
    apply_setup(&fixture, &case.setup);
    let args = case
        .setup
        .gate_args
        .clone()
        .unwrap_or_else(|| vec!["--only".into(), "laws".into()]);
    let (_, text) = run_gate(&fixture, &args);
    let parsed = cases(&fixture);
    let row = law(&parsed, case.law);
    assert_eq!(
        field(row, "status"),
        case.status,
        "{}: {row}\n{text}",
        case.name
    );
    assert_eq!(
        field(row, "verdict").as_str(),
        case.verdict,
        "{}: {row}\n{text}",
        case.name
    );
    assert_eq!(
        field(row, "case").as_str(),
        case.expected_case,
        "{}: {row}\n{text}",
        case.name
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "one table lists every met and attack fixture for the workflow and msrv readers"
)]
fn workflow_cases() -> Vec<Case> {
    let h06_fuzz_echo = flow(&[
        job("tops-gate", &[run("cargo tops gate --max-tier 1")]),
        job("fuzz-smoke", &[run("echo ok")]),
    ]);
    let h06_not_miri = flow(&[
        job("clippy", &[run("cargo clippy -- -D warnings")]),
        job("nextest", &[run("cargo nextest run --workspace")]),
        job("coverage", &[run("cargo llvm-cov nextest --lcov")]),
        job("kani", &[run("cargo kani --workspace")]),
        job("callgrind", &[run("cargo bench --workspace --bench hot")]),
        job("not-miri", &[run("echo ok")]),
    ]);
    vec![
        checked(
            "h06_live_gate_met",
            "ci_matrix_matches_class",
            "Allow",
            "ClassJobPresent",
            Setup::new(),
        ),
        checked(
            "h06_labels_only_unmet",
            "ci_matrix_matches_class",
            "Refuse",
            "ClassJobMissing",
            Setup::new().workflow(flow(&[
                job("clippy", &[]),
                job("nextest", &[]),
                job("coverage", &[]),
            ])),
        ),
        checked(
            "h06_fuzz_echo_unmet",
            "ci_matrix_matches_class",
            "Refuse",
            "ClassJobMissing",
            Setup::new()
                .class("parser-codec")
                .workflow(h06_fuzz_echo),
        ),
        checked(
            "h06_label_not_miri_unmet",
            "ci_matrix_matches_class",
            "Refuse",
            "ClassJobMissing",
            Setup::new()
                .class("unsafe-kernel")
                .workflow(h06_not_miri),
        ),
        checked(
            "h22_fmt_direct_met",
            "fmt_is_tier0",
            "Allow",
            "FmtTier0",
            Setup::new().workflow(flow(&[job("fmt", &[run("cargo fmt --all -- --check")])])),
        ),
        checked(
            "h22_fmt_echo_unmet",
            "fmt_is_tier0",
            "Refuse",
            "FmtUngated",
            Setup::new().workflow(flow(&[job(
                "fmt",
                &[run("echo 'cargo fmt --all -- --check'")],
            )])),
        ),
        checked(
            "h22_fmt_or_true_unmet",
            "fmt_is_tier0",
            "Refuse",
            "FmtUngated",
            Setup::new().workflow(flow(&[job(
                "fmt",
                &[run("cargo fmt --all -- --check || true")],
            )])),
        ),
        not_evaluated(
            "h22_gitlab_not_evaluated",
            "fmt_is_tier0",
            Setup::new().no_workflow().gitlab(),
        ),
        checked(
            "h22_gate_live_met",
            "fmt_is_tier0",
            "Allow",
            "FmtTier0",
            Setup::new().workflow(flow(&[job(
                "tops-gate",
                &[run("cargo tops gate --max-tier 1")],
            )])),
        ),
        checked(
            "h24_dynamic_channel_met",
            "msrv_enforced",
            "Allow",
            "MsrvJobPresent",
            Setup::new().workflow(flow(&[job(
                "msrv",
                &[
                    "      - id: toolchain\n        run: sed -n p rust-toolchain.toml >> \"$GITHUB_OUTPUT\"\n".to_string(),
                    "      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: ${{ steps.toolchain.outputs.channel }}\n".to_string(),
                    run("cargo check --workspace --locked"),
                ],
            )])),
        ),
        checked(
            "h24_msrv_echo_unmet",
            "msrv_enforced",
            "Refuse",
            "MsrvJobMissing",
            Setup::new().workflow(flow(&[job("msrv", &[pin("1.95"), run("echo ok")])])),
        ),
        checked(
            "h24_wrong_toolchain_unmet",
            "msrv_enforced",
            "Refuse",
            "MsrvJobMissing",
            Setup::new().workflow(flow(&[job("msrv", &[run("cargo +1.99.1 check")])])),
        ),
        checked(
            "h24_cargo_plus_msrv_met",
            "msrv_enforced",
            "Allow",
            "MsrvJobPresent",
            Setup::new().workflow(flow(&[job("msrv", &[run("cargo +1.95 check --locked")])])),
        ),
        checked(
            "h25_toolchain_file_met",
            "clippy_toolchain_pinned",
            "Allow",
            "ClippyPinned",
            Setup::new(),
        ),
        checked(
            "h25_literal_pin_met",
            "clippy_toolchain_pinned",
            "Allow",
            "ClippyPinned",
            Setup::new().no_toolchain().workflow(flow(&[job(
                "lint",
                &[pin("1.95"), run("cargo clippy -- -D warnings")],
            )])),
        ),
        checked(
            "h25_dynamic_absent_refuse",
            "clippy_toolchain_pinned",
            "Refuse",
            "ClippyUnpinned",
            Setup::new().no_toolchain(),
        ),
        checked(
            "h25_echo_clippy_refuse",
            "clippy_toolchain_pinned",
            "Refuse",
            "ClippyUnpinned",
            Setup::new().no_toolchain().workflow(flow(&[job(
                "lint",
                &[run("echo 'cargo clippy -- -D warnings'")],
            )])),
        ),
        not_evaluated(
            "h25_absent_not_evaluated",
            "clippy_toolchain_pinned",
            Setup::new().no_toolchain().no_workflow(),
        ),
        not_evaluated(
            "h25_gitlab_not_evaluated",
            "clippy_toolchain_pinned",
            Setup::new().no_toolchain().no_workflow().gitlab(),
        ),
    ]
}

#[expect(
    clippy::too_many_lines,
    reason = "one table lists every met and attack fixture for the pedantic and artifact readers"
)]
fn workflow_cases_2() -> Vec<Case> {
    let env_pedantic = flow_env(
        "  RUSTFLAGS: \"-W clippy::pedantic\"\n",
        &[job("test", &[run("cargo test")])],
    );
    let env_encoded_pedantic = flow_env(
        "  CARGO_ENCODED_RUSTFLAGS: \"-W\\u001fclippy::pedantic\"\n",
        &[job("test", &[run("cargo test")])],
    );
    let mutants_echo = flow(&[job(
        "mutation",
        &[block(&[
            "cargo mutants --in-diff d",
            "echo cargo mutants --baseline skip",
        ])],
    )]);
    vec![
        checked(
            "h26_per_lint_met",
            "no_pedantic_group",
            "Allow",
            "PerLint",
            Setup::new().cargo("[lints.clippy]\nneedless_return = \"warn\"\n"),
        ),
        checked(
            "h26_workflow_env_pedantic_refuse",
            "no_pedantic_group",
            "Refuse",
            "PedanticGroup",
            Setup::new().workflow(env_pedantic),
        ),
        checked(
            "h26_encoded_env_pedantic_refuse",
            "no_pedantic_group",
            "Refuse",
            "PedanticGroup",
            Setup::new().workflow(env_encoded_pedantic),
        ),
        checked(
            "h26_command_restriction_refuse",
            "no_pedantic_group",
            "Refuse",
            "PedanticGroup",
            Setup::new().workflow(flow(&[job(
                "lint",
                &[run("cargo clippy -- -W clippy::restriction")],
            )])),
        ),
        checked(
            "h26_manifest_pedantic_refuse",
            "no_pedantic_group",
            "Refuse",
            "PedanticGroup",
            Setup::new().cargo("[lints.clippy]\npedantic = \"warn\"\n"),
        ),
        checked(
            "h26_ancestor_config_refuse",
            "no_pedantic_group",
            "Refuse",
            "PedanticGroup",
            Setup::new().parent_config("[build]\nrustflags = [\"-W\", \"clippy::pedantic\"]\n"),
        ),
        checked(
            "h30_baseline_green_met",
            "baseline_green_before_mutants",
            "Allow",
            "BaselineGreen",
            Setup::new().workflow(flow(&[job(
                "mutation",
                &[run("cargo mutants --in-diff d")],
            )])),
        ),
        checked(
            "h30_baseline_skip_refuse",
            "baseline_green_before_mutants",
            "Refuse",
            "BaselineSkip",
            Setup::new().workflow(flow(&[job(
                "mutation",
                &[run("cargo mutants --baseline skip")],
            )])),
        ),
        checked(
            "h30_echo_skip_ignored_met",
            "baseline_green_before_mutants",
            "Allow",
            "BaselineGreen",
            Setup::new().workflow(mutants_echo),
        ),
        checked(
            "h50_standalone_met",
            "artifact_check_is_its_own_step",
            "Allow",
            "ArtifactOwnStep",
            Setup::new().workflow(flow(&[job(
                "cov",
                &[run("test -s target/rust-tops/lcov.info")],
            )])),
        ),
        not_evaluated(
            "h50_echo_attack_not_met",
            "artifact_check_is_its_own_step",
            Setup::new().workflow(flow(&[job(
                "cov",
                &[run("echo test -s target/rust-tops/lcov.info")],
            )])),
        ),
        checked(
            "h50_chain_folded_refuse",
            "artifact_check_is_its_own_step",
            "Refuse",
            "ArtifactFolded",
            Setup::new().workflow(flow(&[job(
                "cov",
                &[run(
                    "cargo llvm-cov nextest --lcov && test -s target/rust-tops/lcov.info",
                )],
            )])),
        ),
        checked(
            "h50_or_true_neutralized_refuse",
            "artifact_check_is_its_own_step",
            "Refuse",
            "ArtifactFolded",
            Setup::new().workflow(flow(&[job(
                "cov",
                &[run("test -s target/rust-tops/lcov.info || true")],
            )])),
        ),
        not_evaluated(
            "h50_comment_ignored",
            "artifact_check_is_its_own_step",
            Setup::new().workflow(flow(&[job(
                "cov",
                &[block(&["# test -s target/rust-tops/lcov.info", "echo ok"])],
            )])),
        ),
        not_evaluated(
            "h50_gate_only_static_not_covered",
            "artifact_check_is_its_own_step",
            Setup::new().workflow(flow(&[job(
                "gate",
                &[run("cargo tops gate --max-tier 1 --only static-lint")],
            )])),
        ),
        not_evaluated(
            "h50_dry_run_gate_not_covered",
            "artifact_check_is_its_own_step",
            Setup::new().workflow(flow(&[job(
                "gate",
                &[run("cargo tops gate --max-tier 1 --dry-run")],
            )])),
        ),
    ]
}

#[expect(
    clippy::too_many_lines,
    reason = "one table lists every met and attack fixture for the floor and deny readers"
)]
fn workflow_cases_3() -> Vec<Case> {
    let multi = flow(&[
        job("msrv", &[pin("1.95"), run("cargo check --locked")]),
        job(
            "tops-gate-member",
            &[run("cargo tops gate --max-tier 1")],
        ),
        "  tops-gate:\n    needs: [tops-gate-member]\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ok\n".to_string(),
    ]);
    let no_needs = flow(&[
        job("msrv", &[pin("1.95"), run("cargo check --locked")]),
        job("tops-gate-member", &[run("cargo tops gate --max-tier 1")]),
        job("tops-gate", &[run("echo ok")]),
    ]);
    let legacy = flow(&[
        job(
            "fmt-clippy-deny",
            &[
                run("cargo fmt --all -- --check"),
                run("cargo clippy -- -D warnings"),
            ],
        ),
        job("nextest", &[run("cargo nextest run --workspace")]),
        job("msrv", &[pin("1.95"), run("cargo check --locked")]),
        job(
            "feature-matrix",
            &[run("cargo check --no-default-features")],
        ),
        job("coverage-crap", &[run("cargo llvm-cov nextest --lcov")]),
        job("tops-gate", &[run("cargo tops gate --max-tier 1")]),
    ]);
    vec![
        checked(
            "h52_two_job_met",
            "drop_in_is_a_floor_not_a_ceiling",
            "Allow",
            "DropInFloor",
            Setup::new(),
        ),
        checked(
            "h52_legacy_six_job_met",
            "drop_in_is_a_floor_not_a_ceiling",
            "Allow",
            "DropInFloor",
            Setup::new().workflow(legacy),
        ),
        checked(
            "h52_multi_member_met",
            "drop_in_is_a_floor_not_a_ceiling",
            "Allow",
            "DropInFloor",
            Setup::new().workflow(multi),
        ),
        checked(
            "h52_echo_ok_unmet",
            "drop_in_is_a_floor_not_a_ceiling",
            "Refuse",
            "DropInCeiling",
            Setup::new().workflow(flow(&[
                job("msrv", &[pin("1.95"), run("echo ok")]),
                job("tops-gate", &[run("cargo tops gate --max-tier 1")]),
            ])),
        ),
        checked(
            "h52_empty_steps_unmet",
            "drop_in_is_a_floor_not_a_ceiling",
            "Refuse",
            "DropInCeiling",
            Setup::new().workflow(flow(&[
                job("msrv", &[]),
                job("tops-gate", &[run("cargo tops gate --max-tier 1")]),
            ])),
        ),
        checked(
            "h52_dry_run_unmet",
            "drop_in_is_a_floor_not_a_ceiling",
            "Refuse",
            "DropInCeiling",
            Setup::new().workflow(flow(&[
                job("msrv", &[pin("1.95"), run("cargo check --locked")]),
                job(
                    "tops-gate",
                    &[run("cargo tops gate --max-tier 1 --dry-run")],
                ),
            ])),
        ),
        checked(
            "h52_only_unmet",
            "drop_in_is_a_floor_not_a_ceiling",
            "Refuse",
            "DropInCeiling",
            Setup::new().workflow(flow(&[
                job("msrv", &[pin("1.95"), run("cargo check --locked")]),
                job(
                    "tops-gate",
                    &[run("cargo tops gate --max-tier 1 --only static-lint")],
                ),
            ])),
        ),
        checked(
            "h52_fan_in_without_needs_unmet",
            "drop_in_is_a_floor_not_a_ceiling",
            "Refuse",
            "DropInCeiling",
            Setup::new().workflow(no_needs),
        ),
        checked(
            "h53_single_deny_met",
            "single_deny_site",
            "Allow",
            "DenySingle",
            Setup::new(),
        ),
        checked(
            "h53_workflow_env_refuse",
            "single_deny_site",
            "Refuse",
            "DenyDouble",
            Setup::new().workflow(env_deny()),
        ),
        checked(
            "h53_encoded_env_refuse",
            "single_deny_site",
            "Refuse",
            "DenyDouble",
            Setup::new().workflow(env_encoded_deny()),
        ),
        checked(
            "h53_command_prefix_refuse",
            "single_deny_site",
            "Refuse",
            "DenyDouble",
            Setup::new().workflow(flow(&[job(
                "lint",
                &[run("RUSTFLAGS=\"-D warnings\" cargo clippy")],
            )])),
        ),
        checked(
            "h53_ancestor_config_refuse",
            "single_deny_site",
            "Refuse",
            "DenyDouble",
            Setup::new().parent_config("[build]\nrustflags = [\"-D\", \"warnings\"]\n"),
        ),
        checked(
            "h53_manifest_deny_refuse",
            "single_deny_site",
            "Refuse",
            "DenyDouble",
            Setup::new().cargo("[lints.rust]\nwarnings = \"deny\"\n"),
        ),
        not_evaluated(
            "h53_absent_not_evaluated",
            "single_deny_site",
            Setup::new().no_workflow(),
        ),
        not_evaluated(
            "h53_gitlab_not_evaluated",
            "single_deny_site",
            Setup::new().no_workflow().gitlab(),
        ),
        checked(
            "h53_manifest_deny_on_gitlab_refuse",
            "single_deny_site",
            "Refuse",
            "DenyDouble",
            Setup::new()
                .no_workflow()
                .gitlab()
                .cargo("[lints.rust]\nwarnings = \"deny\"\n"),
        ),
    ]
}

fn env_deny() -> String {
    flow_env(
        "  RUSTFLAGS: \"-D warnings\"\n",
        &[job("test", &[run("cargo test")])],
    )
}

fn env_encoded_deny() -> String {
    flow_env(
        "  CARGO_ENCODED_RUSTFLAGS: \"-D\\u001fwarnings\"\n",
        &[job("test", &[run("cargo test")])],
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "one table lists every met and attack fixture for the lock, coverage and run readers"
)]
fn coverage_cases() -> Vec<Case> {
    let match_flow = flow(&[
        job(
            "cov",
            &[run(
                "cargo llvm-cov nextest --workspace --all-features --lcov",
            )],
        ),
        job(
            "tests",
            &[run("cargo nextest run --workspace --all-features")],
        ),
    ]);
    let narrow = flow(&[
        job("cov", &[run("cargo llvm-cov nextest --lcov")]),
        job(
            "tests",
            &[run("cargo nextest run --workspace --all-features")],
        ),
    ]);
    let gate_only = flow(&[job(
        "gate",
        &[run("cargo tops gate --max-tier 1 --only static-lint")],
    )]);
    let echo_cov = flow(&[
        job(
            "cov",
            &[run(
                "echo 'cargo llvm-cov nextest --workspace --all-features'",
            )],
        ),
        job(
            "tests",
            &[run("cargo nextest run --workspace --all-features")],
        ),
    ]);
    let cov_args = ["--only", "coverage,crap,laws"];
    vec![
        checked(
            "h23_lock_honest_met",
            "lock_honesty",
            "Allow",
            "LockHonest",
            Setup::new(),
        ),
        checked(
            "h23_lock_drift_refuse",
            "lock_honesty",
            "Refuse",
            "LockDrift",
            Setup::new().dirty_lock(),
        ),
        checked(
            "h45_coverage_match_met",
            "coverage_features_match_workspace",
            "Allow",
            "CoverageMatch",
            Setup::new().workflow(match_flow),
        ),
        checked(
            "h45_coverage_narrow_refuse",
            "coverage_features_match_workspace",
            "Refuse",
            "CoverageNarrow",
            Setup::new().workflow(narrow),
        ),
        not_evaluated(
            "h45_gate_only_static_not_satisfied",
            "coverage_features_match_workspace",
            Setup::new().workflow(gate_only),
        ),
        not_evaluated(
            "h45_echo_coverage_not_satisfied",
            "coverage_features_match_workspace",
            Setup::new().workflow(echo_cov),
        ),
        not_evaluated(
            "h45_gitlab_not_evaluated",
            "coverage_features_match_workspace",
            Setup::new().no_workflow().gitlab(),
        ),
        checked(
            "h35_record_nonempty_met",
            "record_only_artifacts_are_nonempty",
            "Allow",
            "RecordNonempty",
            Setup::new().args(&cov_args),
        ),
        checked(
            "h35_record_empty_refuse",
            "record_only_artifacts_are_nonempty",
            "Refuse",
            "RecordEmpty",
            Setup::new()
                .args(&cov_args)
                .fail_cargo("\"llvm-cov nextest\"*|\"crap --lcov\"*"),
        ),
        checked(
            "h43_crap_wired_met",
            "crap_wires_coverage",
            "Allow",
            "CrapWired",
            Setup::new().args(&cov_args),
        ),
        checked(
            "h43_crap_unwired_refuse",
            "crap_wires_coverage",
            "Refuse",
            "CrapUnwired",
            Setup::new()
                .args(&cov_args)
                .fail_cargo("\"llvm-cov nextest\"*|\"crap --lcov\"*"),
        ),
        checked(
            "h37_tool_present_met",
            "missing_tool_not_green",
            "Allow",
            "ToolPresent",
            Setup::new().args(&["--only", "static-lint,laws"]),
        ),
        checked(
            "h37_tool_mismatch_refuse",
            "missing_tool_not_green",
            "Refuse",
            "ToolMissing",
            Setup::new()
                .args(&["--only", "static-lint,laws"])
                .version_answer("deny", Some("cargo-deny 0.18.8")),
        ),
        checked(
            "h37_tool_missing_refuse",
            "missing_tool_not_green",
            "Refuse",
            "ToolMissing",
            Setup::new()
                .args(&["--only", "static-lint,laws"])
                .version_answer("deny", None),
        ),
        checked(
            "h46_perf_no_runner_refuse",
            "perf_without_runner_is_not_gate",
            "Refuse",
            "PerfNoRunner",
            Setup::new()
                .bench()
                .args(&["--only", "laws", "--max-tier", "5"]),
        ),
        not_evaluated(
            "h46_perf_out_of_range_not_evaluated",
            "perf_without_runner_is_not_gate",
            Setup::new().bench(),
        ),
    ]
}

fn run_range(build: fn() -> Vec<Case>, start: usize, take: usize) {
    let cases = build();
    for case in cases.iter().skip(start).take(take) {
        check_case(case);
    }
}

macro_rules! reader_chunks {
    ($($name:ident = ($builder:ident, $start:expr)),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                run_range($builder, $start, 3);
            }
        )*
    };
}

reader_chunks! {
    workflow_reader_fixtures_1 = (workflow_cases, 0),
    workflow_reader_fixtures_2 = (workflow_cases, 3),
    workflow_reader_fixtures_3 = (workflow_cases, 6),
    workflow_reader_fixtures_4 = (workflow_cases, 9),
    workflow_reader_fixtures_5 = (workflow_cases, 12),
    workflow_reader_fixtures_6 = (workflow_cases, 15),
    workflow_reader_fixtures_7 = (workflow_cases, 18),
    pedantic_artifact_fixtures_1 = (workflow_cases_2, 0),
    pedantic_artifact_fixtures_2 = (workflow_cases_2, 3),
    pedantic_artifact_fixtures_3 = (workflow_cases_2, 6),
    pedantic_artifact_fixtures_4 = (workflow_cases_2, 9),
    pedantic_artifact_fixtures_5 = (workflow_cases_2, 12),
    pedantic_artifact_fixtures_6 = (workflow_cases_2, 15),
    floor_deny_fixtures_1 = (workflow_cases_3, 0),
    floor_deny_fixtures_2 = (workflow_cases_3, 3),
    floor_deny_fixtures_3 = (workflow_cases_3, 6),
    floor_deny_fixtures_4 = (workflow_cases_3, 9),
    floor_deny_fixtures_5 = (workflow_cases_3, 12),
    floor_deny_fixtures_6 = (workflow_cases_3, 15),
    lock_coverage_run_fixtures_1 = (coverage_cases, 0),
    lock_coverage_run_fixtures_2 = (coverage_cases, 3),
    lock_coverage_run_fixtures_3 = (coverage_cases, 6),
    lock_coverage_run_fixtures_4 = (coverage_cases, 9),
    lock_coverage_run_fixtures_5 = (coverage_cases, 12),
    lock_coverage_run_fixtures_6 = (coverage_cases, 15),
}

#[test]
fn reader_table_covers_all_15_laws_with_at_least_30_fixtures() {
    let all: Vec<Case> = workflow_cases()
        .into_iter()
        .chain(workflow_cases_2())
        .chain(workflow_cases_3())
        .chain(coverage_cases())
        .collect();
    assert!(all.len() >= 30, "{} fixtures", all.len());
    let mut seen: Vec<&str> = all.iter().map(|case| case.law).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 15, "readers covered: {seen:?}");
}

fn required_failure() -> Fixture {
    let fixture = Fixture::new("x3-required", "library-core");
    apply_setup(&fixture, &Setup::new().protocol("1.8.0").no_workflow());
    fixture
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture covers hard, ratchet, cases.json, report.json and layer rows"
)]
fn x3_1_8_fails_hard_and_ratchet_on_required_not_evaluated() {
    for mode in ["hard", "ratchet"] {
        let fixture = required_failure();
        edit_yaml(&fixture, |doc| {
            if let Some(enforce) = doc.get_mut("enforce") {
                *enforce = json!(mode);
            }
        });
        let (out, text) = run_gate(&fixture, &["--only".into(), "laws".into()]);
        assert_eq!(out.status.code(), Some(1), "{mode}: {text}");
        assert!(
            text.contains(
                "laws: required law ci_matrix_matches_class is not-evaluated (no workflow under .github/workflows)"
            ),
            "{mode}: {text}"
        );
        let parsed = cases(&fixture);
        assert_eq!(field(&parsed, "passed"), false, "{mode}: {parsed}");
        let row = law(&parsed, "ci_matrix_matches_class");
        assert_eq!(field(row, "required"), true, "{mode}: {row}");
        assert_eq!(
            field(law(&parsed, "evidence_not_self_served"), "required"),
            false,
            "{mode}"
        );
        let report = report(&fixture);
        assert_eq!(field(&report, "ok"), false, "{mode}: {report}");
        assert_eq!(field(&report, "exit_code"), 1, "{mode}: {report}");
        let report_row = field(&report, "laws")
            .as_array()
            .expect("report laws")
            .iter()
            .find(|row| field(row, "law") == "ci_matrix_matches_class")
            .expect("report law row");
        assert_eq!(field(report_row, "required"), true, "{mode}: {report_row}");
        let layer = field(&report, "layers")
            .as_array()
            .expect("layers")
            .iter()
            .find(|row| field(row, "id") == "laws")
            .expect("laws layer");
        assert_eq!(field(layer, "verdict"), "fail", "{mode}: {layer}");
    }
}

#[test]
fn x3_1_7_instance_keeps_legacy_semantics_and_omits_required() {
    let fixture = Fixture::new("x3-legacy", "library-core");
    apply_setup(&fixture, &Setup::new().protocol("1.7.0").no_workflow());
    let (out, text) = run_gate(&fixture, &["--only".into(), "laws".into()]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    let parsed = cases(&fixture);
    assert_eq!(field(&parsed, "passed"), true, "{parsed}");
    assert!(field(&parsed, "laws")
        .as_array()
        .expect("laws")
        .iter()
        .all(|row| row.get("required").is_none()));
    let report = report(&fixture);
    assert_eq!(field(&report, "ok"), true, "{report}");
    assert!(field(&report, "laws")
        .as_array()
        .expect("laws")
        .iter()
        .all(|row| row.get("required").is_none()));
}

#[test]
fn x3_live_advisory_keeps_exit_zero_with_ok_false() {
    let fixture = required_failure();
    edit_yaml(&fixture, |doc| {
        let advisory = json!({
            "expires": "2999-01-01",
            "reason": "adopting on a legacy crate",
        });
        if let Some(object) = doc.as_object_mut() {
            object.insert("enforce".into(), json!("advisory"));
            object.insert("advisory".into(), advisory);
        }
    });
    let (out, text) = run_gate(&fixture, &["--only".into(), "laws".into()]);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("NOT ENFORCED (advisory, expires 2999-01-01)"),
        "{text}"
    );
    let parsed = cases(&fixture);
    assert_eq!(field(&parsed, "passed"), false, "{parsed}");
    let report = report(&fixture);
    assert_eq!(field(&report, "ok"), false, "{report}");
    assert_eq!(field(&report, "kind"), "fail", "{report}");
    assert_eq!(field(&report, "exit_code"), 0, "{report}");
    assert_eq!(field(&report, "enforced"), false, "{report}");
    let layer = field(&report, "layers")
        .as_array()
        .expect("layers")
        .iter()
        .find(|row| field(row, "id") == "laws")
        .expect("laws layer");
    assert_eq!(field(layer, "verdict"), "fail", "{layer}");
}

fn check_generated_workflow(class: &str) {
    let fixture = Fixture::new(&format!("x3-fresh-{class}"), class);
    apply_setup(&fixture, &Setup::new().protocol("1.8.0"));
    let (out, text) = run_gate(&fixture, &["--only".into(), "laws".into()]);
    assert_eq!(out.status.code(), Some(0), "{class}: {text}");
    let parsed = cases(&fixture);
    assert_eq!(field(&parsed, "passed"), true, "{class}: {parsed}");
    for name in [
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
    ] {
        let row = law(&parsed, name);
        assert_eq!(field(row, "required"), true, "{class} {name}: {row}");
        assert_eq!(field(row, "status"), "checked", "{class} {name}: {row}");
        assert_eq!(field(row, "verdict"), "Allow", "{class} {name}: {row}");
    }
}

macro_rules! class_x3_tests {
    ($($name:ident => $class:literal),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                check_generated_workflow($class);
            }
        )*
    };
}

class_x3_tests! {
    x3_fresh_library_core => "library-core",
    x3_fresh_parser_codec => "parser-codec",
    x3_fresh_no_std_embedded => "no-std-embedded",
    x3_fresh_unsafe_kernel => "unsafe-kernel",
    x3_fresh_binary_cli => "binary-cli",
    x3_fresh_library_util => "library-util",
    x3_fresh_ffi_bridge => "ffi-bridge",
    x3_fresh_workspace_root => "workspace-root",
}
