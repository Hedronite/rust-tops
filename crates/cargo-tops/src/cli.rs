//! Command-line grammar for `cargo-tops`.

use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};

use crate::{adopt, baseline, doctor, lock, migrate};

#[derive(Parser)]
#[command(
    name = "cargo-tops",
    bin_name = "cargo-tops",
    version,
    about = "Rust-TOPS protocol CLI: init, check, gate. Policy and sequencing only — not a test engine."
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Commands,
}

/// The flags of `init`.
#[derive(clap::Args)]
pub(crate) struct InitArgs {
    /// Crate class: one of the profiles in `profiles/` (default: library-core)
    #[arg(long, default_value = "library-core")]
    pub(crate) class: String,
    /// Directory to initialize (default: cwd)
    #[arg(long, default_value = ".")]
    pub(crate) path: PathBuf,
    /// Crate name written into rust-tops.yaml (default: directory name)
    #[arg(long)]
    pub(crate) name: Option<String>,
    /// Overwrite existing protocol files
    #[arg(long)]
    pub(crate) force: bool,
    /// Also write portable agent skills, CLAUDE.md, and docs/REVIEW.md
    #[arg(long)]
    pub(crate) skills: bool,
    /// Turn the laws layer on
    #[arg(long)]
    pub(crate) laws: bool,
}

/// The flags and subcommands of `cargo tops laws`.
#[derive(clap::Args)]
pub(crate) struct LawsArgs {
    #[command(subcommand)]
    pub(crate) command: LawsCommand,
}

/// `laws list` or `laws explain`.
#[derive(Subcommand)]
pub(crate) enum LawsCommand {
    /// List all laws, or only those required by one class
    List {
        /// Only laws required by this crate class
        #[arg(long)]
        class: Option<String>,
    },
    /// Show one law's metadata and verdict cases
    Explain {
        /// Law id (H-NN) or exact snake name
        law: String,
    },
}

#[derive(clap::Args)]
pub(crate) struct LockArgs {
    /// Ask each pinned tool for its version and compare it with the pin
    #[arg(long, conflicts_with = "write", required_unless_present = "write")]
    verify: bool,
    /// Write the versions the tools print into the [tools] values, keeping comments and order
    #[arg(long)]
    write: bool,
    /// With --verify: only the tools the enabled layers at or below this tier need
    #[arg(long, requires = "verify")]
    max_tier: Option<u8>,
    #[arg(long, default_value = ".")]
    pub(crate) path: PathBuf,
}

impl LockArgs {
    /// `--verify` (with its tier) or, without it, `--write`.
    pub(crate) fn action(&self) -> lock::Action {
        if self.verify {
            lock::Action::Verify {
                max_tier: self.max_tier,
            }
        } else {
            lock::Action::Write
        }
    }
}

/// The flags of `adopt`.
#[derive(clap::Args)]
pub(crate) struct AdoptArgs {
    /// A member's class in place of the guess; repeat for more members
    #[arg(long = "class", value_name = "PKG=CLASS")]
    classes: Vec<String>,
    /// The day the exemptions written expire (default: 90 days from today)
    #[arg(long, value_name = "YYYY-MM-DD")]
    expires: Option<String>,
    /// Replace instances, and the rust-tops workflow, that are already there
    #[arg(long)]
    force: bool,
    /// Who answers for each exemption written; needed when one is
    #[arg(long)]
    owner: Option<String>,
    /// The workspace root (default: cwd)
    #[arg(long, default_value = ".")]
    path: PathBuf,
    #[command(flatten)]
    mode: AdoptMode,
    /// Do not mount .agents/skills/rust-tops-* in the workspace root
    #[arg(long, conflicts_with = "resume")]
    no_skills: bool,
    /// Take the guessed classes without asking
    #[arg(long)]
    yes: bool,
}

#[derive(clap::Args)]
struct AdoptMode {
    /// Print what would be written and run, and write nothing
    #[arg(long)]
    plan: bool,
    /// Once the adoption is committed: gate each member, write its baseline, gate again
    #[arg(long, conflicts_with_all = ["classes", "expires", "force", "owner", "plan", "yes"])]
    resume: bool,
}

impl AdoptMode {
    fn chosen(&self) -> adopt::Mode {
        if self.resume {
            adopt::Mode::Resume
        } else if self.plan {
            adopt::Mode::Plan
        } else {
            adopt::Mode::Write
        }
    }
}

impl AdoptArgs {
    pub(crate) fn request(&self) -> adopt::Request<'_> {
        adopt::Request {
            dir: &self.path,
            classes: &self.classes,
            yes: self.yes,
            force: self.force,
            mode: self.mode.chosen(),
            owner: self.owner.as_deref(),
            expires: self.expires.as_deref(),
            no_skills: self.no_skills,
        }
    }
}

impl InitArgs {
    /// For a write that keeps every file already there, as `adopt` writes.
    pub(crate) fn keeping(dir: &Path) -> Self {
        InitArgs {
            class: String::new(),
            path: dir.to_path_buf(),
            name: None,
            force: false,
            skills: false,
            laws: false,
        }
    }
}

/// The flags of `doctor`.
#[derive(clap::Args)]
pub(crate) struct DoctorArgs {
    /// Ref the base-ref check resolves, over `gates.base_ref` and the remote's
    /// default branch (`origin/HEAD`)
    #[arg(long, value_name = "REF")]
    base: Option<String>,
    /// Print one JSON object: `schema`, `exit_code`, `findings`, `info`, `ok`
    #[arg(long)]
    json: bool,
    /// Judge only the tools the enabled layers at or below this tier need
    #[arg(long, default_value_t = 1)]
    max_tier: u8,
    /// Directory of the crate, or of the workspace root, to report on
    #[arg(long, default_value = ".")]
    path: PathBuf,
}

impl DoctorArgs {
    pub(crate) fn request(&self) -> doctor::Request<'_> {
        doctor::Request {
            dir: &self.path,
            base: self.base.as_deref(),
            max_tier: self.max_tier,
        }
    }

    pub(crate) fn format(&self) -> doctor::Format {
        if self.json {
            doctor::Format::Json
        } else {
            doctor::Format::Text
        }
    }
}

/// The commands that take a `--path` to a project that is already set up, and
/// read its `rust-tops.yaml` or `rust-tops.lock`. `init` writes them, and
/// `version` reads the lock of the working directory.
#[derive(Subcommand)]
pub(crate) enum ProjectCommand {
    /// Analyze static asymptotic complexity annotations on production Rust functions, offline
    Complexity(ComplexityArgs),
    /// Validate rust-tops.yaml against the protocol schema (typed check)
    Check {
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Run the enabled layers at or below --max-tier (default 1) in protocol order, then the laws layer
    #[command(after_help = "Writes <target>/rust-tops/report.json on every run.\n\
Exit codes:\n  0  pass, or a live advisory run (writes report with enforced: false, even with findings)\n  1  the gate ran and failed (a dry run included)\n  \
2  the config is invalid, or the request cannot be gated: rust-tops.yaml missing, unreadable \
or failing check, no enabled layer at or below --max-tier, or rust-tops.lock unreadable \
when a layer in range needs a pinned tool (every pinned tool a running layer needs reads \
the lock); a command-line usage error is 2 too and writes no report. An expired \
exemption or an expired advisory is not 2: it is 1\n  \
3  the environment: a required tool or cargo metadata is missing, a pinned tool prints \
another version than its pin in rust-tops.lock, or report.json cannot be written\n\
Where more than one applies, 2 wins over 3, and 3 over 1.")]
    Gate {
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Only run layers at or below this tier (default 1)
        #[arg(long, default_value_t = 1)]
        max_tier: u8,
        /// Run only these layers (repeatable, comma-separated); default runs every enabled layer at or below --max-tier
        #[arg(long, value_name = "LAYER", value_delimiter = ',')]
        only: Vec<String>,
        /// Print commands without running them
        #[arg(long)]
        dry_run: bool,
        /// Opt into canonical tops-core 5-phase exit codes (2 > 4 > 3 > 1 > 0)
        #[arg(long)]
        core_exit_codes: bool,
        /// Ref the mutation diff starts from, over `gates.base_ref` and the
        /// remote's default branch (`origin/HEAD`). In CI pass
        /// `origin/<default branch>` from a checkout with `fetch-depth: 0`
        #[arg(long, value_name = "REF")]
        base: Option<String>,
    },
    /// Check or rewrite the tool pins in rust-tops.lock against the tools on PATH
    #[command(
        after_help = "Exit codes:\n  0  every pin matches (verify) or the lock is written\n  \
2  rust-tops.lock is unreadable, --write refuses a read-only or hard-linked lock, the config does not load for --max-tier, or a usage error\n  \
3  a pinned tool is missing or prints another version than its pin"
    )]
    Lock(LockArgs),
    /// Report the toolchain, tool pins, base ref and agent-file links, writing nothing
    #[command(
        after_help = "Exit codes:\n  0  no finding\n  1  a repo finding, a pin that is not a version among them\n  \
2  a usage finding, or an instance, lock, toolchain file or agent file that cannot be read\n  \
3  an environment finding: the toolchain, or a tool a layer in range needs, is missing or at \
another version, or `cargo metadata` cannot list the workspace\n\
Where more than one applies, 2 wins over 3, and 3 over 1.\n\
A toolchain the host lacks is reported, not installed."
    )]
    Doctor(DoctorArgs),
    /// Initialize, refresh, or check the Baseline v2 debt ledger (rust-tops-baseline.json)
    #[command(
        after_help = "Exit codes:\n  0  baseline written or checked\n  1  refused under advisory, score rose, coverage dropped, unexcused regression, or invalid ledger\n  2  config invalid, missing gate report, or usage error"
    )]
    Baseline(BaselineArgs),
    /// Migrate 1.x rust-tops.yaml instances to Protocol 2.3.0
    #[command(
        after_help = "Exit codes:\n  0  all instances migrated or already current\n  \
1  --plan/--dry-run: an instance cannot be migrated; --check: an instance needs migration\n  \
2  usage, IO, parse, unknown-key (--check/write), or refused target error; nothing is written"
    )]
    Migrate(MigrateArgs),
    /// Compatibility alias for legacy v1 CRAP baselines (use `cargo tops baseline`)
    CrapBaseline {
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Internal: write lint/suppression artifacts after a ratchet clippy run.
    #[command(hide = true)]
    GateArtifacts {
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
}

/// The flags of `migrate`.
#[derive(clap::Args)]
pub(crate) struct MigrateArgs {
    /// Directory to migrate (default: cwd)
    #[arg(long, default_value = ".")]
    pub(crate) path: PathBuf,
    /// Print the planned transforms per file and write nothing
    #[arg(long, conflicts_with_all = ["dry_run", "check"])]
    plan: bool,
    /// Print a unified diff per changed file and write nothing
    #[arg(long, conflicts_with_all = ["plan", "check"])]
    dry_run: bool,
    /// Exit 0 only when every instance is already valid 2.0.0, 2.1.0, 2.2.0 or 2.3.0
    #[arg(long, conflicts_with_all = ["plan", "dry_run"])]
    check: bool,
}

impl MigrateArgs {
    pub(crate) fn mode(&self) -> migrate::Mode {
        if self.plan {
            migrate::Mode::Plan
        } else if self.dry_run {
            migrate::Mode::DryRun
        } else if self.check {
            migrate::Mode::Check
        } else {
            migrate::Mode::Write
        }
    }
}

#[derive(clap::Args)]
pub(crate) struct BaselineArgs {
    /// Write the first Baseline v2 ledger from the last gate run
    #[arg(long, conflicts_with = "check")]
    init: bool,
    /// Validate and compare the ledger against git (HEAD or --base REF)
    #[arg(long, conflicts_with = "init")]
    check: bool,
    /// Git ref to compare against (default HEAD; requires --check)
    #[arg(long, value_name = "REF", requires = "check")]
    base: Option<String>,
    #[arg(long, default_value = ".")]
    pub(crate) path: PathBuf,
}

impl BaselineArgs {
    pub(crate) fn mode(&self) -> baseline::Mode {
        if self.init {
            baseline::Mode::Init
        } else if self.check {
            baseline::Mode::Check
        } else {
            baseline::Mode::Refresh
        }
    }

    pub(crate) fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_no_skills_parses_and_conflicts_with_resume() {
        let parsed = Cli::try_parse_from(["cargo-tops", "adopt", "--no-skills", "--plan"])
            .expect("parse adopt --no-skills");
        let Commands::Adopt(args) = parsed.command else {
            unreachable!("expected adopt command");
        };
        assert!(args.no_skills);
        assert!(
            Cli::try_parse_from(["cargo-tops", "adopt", "--resume", "--no-skills"]).is_err(),
            "--resume and --no-skills conflict"
        );
    }

    #[test]
    fn gate_only_accepts_repeated_and_comma_separated_layers_in_order() {
        let parsed = Cli::try_parse_from([
            "cargo-tops",
            "gate",
            "--only",
            "crap,coverage",
            "--only",
            "unit",
        ])
        .expect("parse gate --only");
        let Commands::Project(ProjectCommand::Gate { only, .. }) = parsed.command else {
            unreachable!("expected gate command");
        };
        assert_eq!(only, ["crap", "coverage", "unit"]);
    }

    #[test]
    fn migrate_flags_choose_one_mode_and_conflict() {
        let parsed = Cli::try_parse_from(["cargo-tops", "migrate", "--plan", "--path", "x"])
            .expect("parse migrate --plan");
        let Commands::Project(ProjectCommand::Migrate(args)) = parsed.command else {
            unreachable!("expected migrate command");
        };
        assert_eq!(args.mode(), migrate::Mode::Plan);
        assert_eq!(args.path, PathBuf::from("x"));
        for args in [
            ["cargo-tops", "migrate", "--plan", "--dry-run"],
            ["cargo-tops", "migrate", "--plan", "--check"],
            ["cargo-tops", "migrate", "--dry-run", "--check"],
        ] {
            assert!(Cli::try_parse_from(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn baseline_check_keeps_its_base_ref() {
        let named =
            Cli::try_parse_from(["cargo-tops", "baseline", "--check", "--base", "origin/main"])
                .expect("parse baseline --check --base");
        let Commands::Project(ProjectCommand::Baseline(args)) = named.command else {
            unreachable!("expected baseline command");
        };
        assert_eq!(args.base(), Some("origin/main"));
        let unnamed =
            Cli::try_parse_from(["cargo-tops", "baseline", "--check"]).expect("parse baseline");
        let Commands::Project(ProjectCommand::Baseline(args)) = unnamed.command else {
            unreachable!("expected baseline command");
        };
        assert_eq!(args.base(), None);
    }
}

/// Arguments for `cargo tops complexity`.
#[derive(clap::Args)]
pub(crate) struct ComplexityArgs {
    /// Directory containing rust-tops.yaml
    #[arg(long, default_value = ".")]
    pub(crate) path: PathBuf,
    /// Optional git base ref to filter findings to touched functions
    #[arg(long)]
    pub(crate) base: Option<String>,
    /// Emit machine-readable JSON
    #[arg(long)]
    pub(crate) json: bool,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Write rust-tops.yaml, rust-tops.lock, AGENTS.md, RUST-TOPS.md and the drop-in tool configs, read from the crate's Cargo.toml
    Init(InitArgs),
    /// Adopt a Cargo workspace: one instance per member, the shared files once at the root
    #[command(
        after_help = "A member's class is guessed and printed with its reason. Without a terminal, \
pass --yes, or --class for every member.\nWhere no test would pass `property` or `acceptance`, \
the member gets a test_filter from its tests, or a dated exemption that needs --owner.\nAdopting \
takes two steps: adopt writes and stops; you commit what it lists; `adopt --resume` gates each \
member, writes its baseline and gates again.\nExit codes:\n  0  --resume with every gate green, \
or --plan\n  1  written and waiting to be committed; or, under --resume, a gate failed and no \
baseline is left\n  2  a usage or config error, an instance or the rust-tops workflow already there without --force, \
unconfirmed classes, a missing --owner or an unmet --resume condition (nothing was written); or, \
under --resume, a gate's config is invalid and no baseline is left\n  3  a tool or component the \
adoption needs is missing or at another version (nothing was written); or, under --resume, a gate's \
environment is wrong and no baseline is left"
    )]
    Adopt(AdoptArgs),
    /// List the embedded law catalog or explain one law, offline
    Laws(LawsArgs),
    #[command(flatten)]
    Project(ProjectCommand),
    /// Print the package version, the protocol it implements, and the pins in ./rust-tops.lock
    Version,
}
