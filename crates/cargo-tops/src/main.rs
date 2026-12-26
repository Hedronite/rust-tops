use anyhow::{anyhow, Context, Result};
use clap::Parser;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod adopt;
mod baseline;
mod cli;
mod complexity;
mod config;
mod coverage_floor;
mod crap_ratchet;
mod crap_syn;
mod credit;
mod doctor;
mod evidence;
mod exemptions;
mod expiry;
mod facts;
mod floors;
mod gate;
mod hot_paths;
mod init;
mod init_meta;
mod laws;
mod lint_ratchet;
mod lock;
mod migrate;
mod mutation;
mod patch_coverage;
mod profile_data;
mod profiles;
mod schema;
mod scope;
mod scratch;
mod skills;
mod source_facts;
mod steps;
mod strict_lints;
mod suppressions;
mod tiers;
mod tops_core;

#[cfg(test)]
mod parse_oracle;

use cli::{BaselineArgs, Cli, Commands, InitArgs, ProjectCommand};
use config::TopsConfig;

/// The protocol version this build implements.
const PROTOCOL_VERSION: &str = "2.3.0";

/// What `init --skills` says about the Nushell runtime it depends on.
const SKILLS_NOTE: &str =
    "note: the skills run on Nushell (nu) 0.108.0, a required dependency; see the README";

/// The tool pins a repo keeps at its root, beside `rust-tops.yaml`. `init`
/// does not write one. Adopters copy `config/rust-tops.lock.example`.
pub(crate) const TOOL_LOCK: &str = "rust-tops.lock";

/// What `cargo tops version` prints: package, protocol, then the `[tools]`
/// pins of the lock text, or one line saying why there are none.
/// `lock` is `None` when `./rust-tops.lock` does not exist.
fn version_text(lock: Option<&str>) -> String {
    let mut lines = vec![
        format!("cargo-tops {}", env!("CARGO_PKG_VERSION")),
        format!("protocol {PROTOCOL_VERSION}"),
    ];
    match lock.map(str::parse::<toml::Table>) {
        None => lines.push("tool pins: none (no ./rust-tops.lock)".to_string()),
        Some(Err(err)) => {
            lines.push(format!(
                "tool pins: ./rust-tops.lock is not valid TOML: {err}"
            ));
        }
        Some(Ok(table)) => {
            lines.push("tool pins (./rust-tops.lock):".to_string());
            let pins = table.get("tools").and_then(toml::Value::as_table);
            for (name, pin) in pins.into_iter().flatten() {
                lines.push(format!("  {name} = {}", pin.as_str().unwrap_or("?")));
            }
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

/// `cargo tops version`: reads the nearest `rust-tops.lock` from the current
/// directory, its own or one inherited up to the workspace root.
fn print_version() {
    let lock = lock::nearest_lock(Path::new(".")).and_then(|path| fs::read_to_string(path).ok());
    print!("{}", version_text(lock.as_deref()));
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(2)
        }
    }
}

/// The argv clap parses. `cargo tops …` execs this binary with `argv[1]` ==
/// "tops"; `cargo-tops …` does not. Drop that one word so both forms parse.
fn subcommand_argv(mut args: Vec<std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    if args.get(1).and_then(|arg| arg.to_str()) == Some("tops") {
        args.remove(1);
    }
    args
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse_from(subcommand_argv(std::env::args_os().collect()));
    dispatch(cli.command)
}

fn dispatch(command: Commands) -> Result<ExitCode> {
    match command {
        Commands::Init(args) => init_command(&args),
        Commands::Adopt(args) => adopt::command(&args.request()),
        Commands::Laws(args) => laws::catalog::command(&args),
        Commands::Project(command) => run_project(command),
        Commands::Version => {
            print_version();
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn init_command(args: &InitArgs) -> Result<ExitCode> {
    init::init(args)?;
    Ok(ExitCode::SUCCESS)
}

/// A command that acts on a project.
fn run_project(command: ProjectCommand) -> Result<ExitCode> {
    match command {
        ProjectCommand::Check { path } => check_command(&path),
        ProjectCommand::Gate {
            path,
            max_tier,
            only,
            dry_run,
            core_exit_codes,
            base,
        } => Ok(run_gate(
            &path,
            gate::Options {
                max_tier,
                mode: dry_run.into(),
                only: &only,
                core_exit_codes,
            },
            base.as_deref(),
        )),
        ProjectCommand::Lock(args) => lock::command(&args.path, &args.action()),
        ProjectCommand::Doctor(args) => Ok(doctor::command(args.request(), args.format())),
        ProjectCommand::Baseline(args) => baseline_cmd(&args),
        ProjectCommand::Migrate(args) => migrate::command(&args.path, args.mode()),
        ProjectCommand::CrapBaseline { path } => crap_baseline_cmd(&path),
        ProjectCommand::GateArtifacts { path } => gate_artifacts(&path),
        ProjectCommand::Complexity(args) => complexity::command(&args),
    }
}

fn crap_baseline_cmd(path: &Path) -> Result<ExitCode> {
    eprintln!(
        "warning: `cargo tops crap-baseline` is deprecated; use `cargo tops baseline` (PROTOCOL.md §16.2)"
    );
    load_config(path)?;
    floors::record_baseline(path)?;
    Ok(ExitCode::SUCCESS)
}

fn gate_artifacts(path: &Path) -> Result<ExitCode> {
    laws::begin_gate();
    let cfg = load_config(path)?;
    let report = std::path::absolute(laws::artifact_dir(path))
        .with_context(|| format!("resolve the report dir of {}", path.display()))?;
    lint_ratchet::build_artifacts(path, &cfg, &report).map_err(|err| anyhow!(err))?;
    Ok(ExitCode::SUCCESS)
}

/// A `rust-tops.lock` that is there must read as pins, as it does in the gate
/// and in `lock`: a pin that is not a string, a `tools` that is not a table, a
/// pin that is not dotted digits, no `[tools]` table, or a file that cannot be
/// read is an error naming the key or the file. No lock file is no pins.
fn baseline_cmd(args: &BaselineArgs) -> Result<ExitCode> {
    let cfg = load_config(&args.path)?;
    baseline::command(&args.path, &cfg, args.mode(), args.base())
}

fn check_lock(path: &Path) -> Result<()> {
    match lock::nearest_lock(path) {
        Some(lock) => lock::lock_file_pins_at(&lock).map(|_| ()),
        None => Ok(()),
    }
}

/// `cargo tops check`: an expired exemption is a warning here and a failure
/// of the gate; the config is still valid.
fn check_command(path: &Path) -> Result<ExitCode> {
    let cfg = load_config(path)?;
    check(&cfg)?;
    hot_paths::verify(path, &cfg)?;
    let problems = facts::strict_lint_floor_problems(path, &cfg);
    if !problems.is_empty() {
        // Every missing or lowered row is named once: a table with no rust
        // rows and no clippy rows is two families of debt, not one.
        return Err(anyhow!(problems.join("\n\nerror: ")));
    }
    check_lock(path)?;
    for problem in gate::judge::expired_problems(&cfg) {
        println!("warning: {problem}");
    }
    for warning in cfg.check_warnings(&exemptions::today()) {
        println!("warning: {warning}");
    }
    println!(
        "ok: {} ({}) matches rust-tops {}",
        cfg.crate_.name, cfg.crate_.class, cfg.protocol.version
    );
    Ok(ExitCode::SUCCESS)
}

/// `cargo tops gate`: a config that does not load, or fails `check`, is exit
/// 2 with a report; anything else is the gate's own verdict.
fn run_gate(path: &Path, opts: gate::Options<'_>, base: Option<&str>) -> ExitCode {
    match load_config(path).and_then(|cfg| {
        check(&cfg)?;
        hot_paths::verify(path, &cfg)?;
        Ok(cfg)
    }) {
        Ok(cfg) => gate::run(path, &cfg, opts, base),
        Err(err) => gate::config_error(path, &err, opts),
    }
}

/// `rust-tops.yaml` under `path`, typed, with a class profile, and valid
/// against `schema/rust-tops.schema.json`, with tiers and floors that hold the
/// class (`tiers::check`). Any of the four failing is a `check` failure.
fn load_config(path: &Path) -> Result<TopsConfig> {
    let file = config_path(path);
    let raw = fs::read_to_string(&file)
        .with_context(|| format!("missing {}; run `cargo tops init`", file.display()))?;
    let cfg = parse_config(&file, &raw)?;
    check_protocol_version(path, &cfg.protocol.version)?;
    profiles::profile_yaml(&cfg.crate_.class, &cfg.crate_.name)
        .with_context(|| format!("{}: crate.class", file.display()))?;
    let doc = facts::parse_yaml(&raw)
        .map_err(|err| anyhow!("invalid YAML: {}: {err}", file.display()))?;
    let schema: serde_json::Value =
        serde_json::from_str(profiles::SCHEMA_JSON).context("bundled rust-tops.schema.json")?;
    let errors = schema::validate(&schema, &doc);
    if !errors.is_empty() {
        return Err(anyhow!(
            "{} does not match schema/rust-tops.schema.json:\n  {}",
            file.display(),
            errors.join("\n  ")
        ));
    }
    let problems = tiers::check(&file.display().to_string(), &doc, &exemptions::today());
    if !problems.is_empty() {
        return Err(anyhow!("{}", problems.join("\n")));
    }
    Ok(cfg)
}

/// Protocol 2.x is the accepted major, so 2.0.0, 2.1.0, 2.2.0, and 2.3.0 instances all load;
/// an older instance names the migration command before any schema error.
fn check_protocol_version(dir: &Path, version: &str) -> Result<()> {
    if version.split('.').next() == Some("2") {
        return Ok(());
    }
    Err(anyhow!(
        "rust-tops.yaml is protocol {version}; cargo-tops {} implements {PROTOCOL_VERSION}. \
         Run cargo tops migrate --path {} (or use cargo-tops 0.11.x for 1.x instances).",
        env!("CARGO_PKG_VERSION"),
        dir.display()
    ))
}

/// The typed decode alone, with YAML 1.2 booleans.
fn parse_config(file: &Path, raw: &str) -> Result<TopsConfig> {
    // YAML 1.2 booleans: only true/false. Unquoted yes/no/on/off/y/n stay strings.
    serde_saphyr::from_str_with_options(
        raw,
        serde_saphyr::options! {
            strict_booleans: true,
        },
    )
    .with_context(|| format!("invalid YAML: {}", file.display()))
}

fn config_path(dir: &Path) -> PathBuf {
    dir.join("rust-tops.yaml")
}

fn check(cfg: &TopsConfig) -> Result<()> {
    if cfg.protocol.id != "rust-tops" {
        return Err(anyhow!("protocol.id must be rust-tops"));
    }
    if cfg.protocol.version.is_empty() {
        return Err(anyhow!("protocol.version is required"));
    }
    if cfg.crate_.name.is_empty() {
        return Err(anyhow!("crate.name is required"));
    }
    if cfg
        .gates
        .crap
        .threshold
        .is_some_and(|threshold| threshold < 1.0)
    {
        return Err(anyhow!("gates.crap.threshold must be >= 1"));
    }
    cfg.check_advisory().map_err(|msg| anyhow!(msg))?;
    let records = exemptions::presence_records(&cfg.protocol.version, cfg.exemptions.as_ref());
    let problems = exemptions::presence_problems(records);
    if !problems.is_empty() {
        return Err(anyhow!(problems.join("\n")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type Plant = fn(&mut TopsConfig);

    /// The library-core golden, typed.
    fn golden_cfg() -> TopsConfig {
        let raw = include_str!("../tests/golden/init/library-core/rust-tops.yaml");
        parse_config(Path::new("rust-tops.yaml"), raw).expect("golden parses")
    }

    #[test]
    fn check_accepts_the_golden_and_names_each_typed_fault() {
        assert!(check(&golden_cfg()).is_ok());
        let mut boundary = golden_cfg();
        boundary.gates.crap.threshold = Some(1.0);
        assert!(
            check(&boundary).is_ok(),
            "threshold 1.0 is the inclusive minimum"
        );
        let faults: [(&str, Plant); 4] = [
            ("protocol.id must be rust-tops", |c| {
                c.protocol.id = "other".into();
            }),
            ("protocol.version is required", |c| {
                c.protocol.version.clear();
            }),
            ("crate.name is required", |c| c.crate_.name.clear()),
            ("gates.crap.threshold must be >= 1", |c| {
                c.gates.crap.threshold = Some(0.5);
            }),
        ];
        for (message, plant) in faults {
            let mut cfg = golden_cfg();
            plant(&mut cfg);
            let err = check(&cfg).expect_err(message);
            assert_eq!(err.to_string(), message);
        }
    }

    /// Cargo passes the subcommand name; the bare binary does not. The
    /// `cargo_argv` journey runs whichever `cargo-tops` Cargo finds first,
    /// so this rule has its own oracle here.
    #[test]
    fn cargo_s_tops_word_is_dropped_and_nothing_else_is() {
        let argv = |words: &[&str]| -> Vec<std::ffi::OsString> {
            words.iter().map(std::ffi::OsString::from).collect()
        };
        let cases: [(&[&str], &[&str]); 4] = [
            (&["cargo-tops", "tops", "gate"], &["cargo-tops", "gate"]),
            (
                &["cargo-tops", "gate", "tops"],
                &["cargo-tops", "gate", "tops"],
            ),
            (&["cargo-tops", "check"], &["cargo-tops", "check"]),
            (&["cargo-tops"], &["cargo-tops"]),
        ];
        for (given, want) in cases {
            assert_eq!(subcommand_argv(argv(given)), argv(want), "{given:?}");
        }
    }

    #[test]
    fn version_text_names_package_protocol_and_each_tools_pin() {
        let pkg = env!("CARGO_PKG_VERSION");
        assert_eq!(
            version_text(None),
            format!("cargo-tops {pkg}\nprotocol 2.3.0\ntool pins: none (no ./rust-tops.lock)\n")
        );
        let lock = "[tools]\nrustc = \"1.99.1\"\n[notes]\nx = \"y\"\n";
        assert_eq!(
            version_text(Some(lock)),
            format!(
                "cargo-tops {pkg}\nprotocol 2.3.0\ntool pins (./rust-tops.lock):\n  rustc = 1.99.1\n"
            )
        );
        assert!(version_text(Some("[tools\n")).contains("is not valid TOML"));
    }

    #[test]
    fn check_lock_reads_the_root_lock_from_a_member_and_ignores_none() {
        let outer = crate::scratch::Scratch::temp("cargo-tops-check-lock").expect("scratch");
        std::fs::remove_dir_all(&outer).ok();
        let root = outer.join("ws");
        let member = root.join("crates/a");
        std::fs::create_dir_all(&member).expect("mkdir");
        std::fs::create_dir_all(root.join(".git")).expect("git");
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/a\"]\n",
        )
        .expect("manifest");
        assert!(check_lock(&member).is_ok());
        let lock = root.join(crate::TOOL_LOCK);
        std::fs::write(&lock, "[tools]\nrustc = \"1.99.1\"\n").expect("lock");
        assert!(check_lock(&member).is_ok());
        std::fs::write(&lock, "[tools\n").expect("bad lock");
        assert!(check_lock(&member).is_err());
        std::fs::remove_dir_all(&outer).ok();
    }
}
