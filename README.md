# Rust-TOPS

<p align="center">
  <img src="docs/brand/rust-tops-banner.jpg" alt="Rust-TOPS product mark and wordmark" width="720" />
</p>

<p align="center">
  <strong>Rust Testing and Optimization Protocol Suite.</strong><br/>
  One ratcheting CI gate, formally verified verdict laws, and a coding-agent skills pack — built on the Cargo tools you already run.
</p>

<p align="center">
  <a href="https://crates.io/crates/cargo-tops"><img alt="crates.io: cargo-tops" src="https://img.shields.io/crates/v/cargo-tops?style=flat-square&label=crates.io&labelColor=1A1A1A&color=B06038" /></a>
  <a href="https://github.com/Hedronite/rust-tops/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/Hedronite/rust-tops?style=flat-square&label=release&labelColor=1A1A1A&color=C9A227" /></a>
  <a href="PROTOCOL.md"><img alt="Protocol 2.2.0" src="https://img.shields.io/badge/protocol-2.2.0-C9A227?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="spec/README.md"><img alt="Lean 4.34.0" src="https://img.shields.io/badge/lean-4.34.0-B06038?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="#pins"><img alt="MSRV 1.99.1" src="https://img.shields.io/badge/msrv-1.99.1-B06038?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="LICENSE"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-C9A227?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="https://github.com/Hedronite/rust-tops/actions/workflows/rust-tops.yml"><img alt="CI workflow: rust-tops" src="https://img.shields.io/github/actions/workflow/status/Hedronite/rust-tops/rust-tops.yml?branch=main&style=flat-square&label=ci&labelColor=1A1A1A" /></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#the-gate">The gate</a> ·
  <a href="#formal-verification">Formal verification</a> ·
  <a href="#agent-skills-pack">Skills pack</a> ·
  <a href="#docs">Docs</a> ·
  <a href="#pins">Pins</a>
</p>

---

Rust-TOPS turns standard Cargo quality tools into **one deterministic CI gate** with clear rules per crate class, a **Lean 4–verified verdict model**, and a **portable skills pack** for coding agents.

- **No tool lock-in:** `cargo-tops` orchestrates `rustfmt`, Clippy, `cargo-deny`, `nextest`, `cargo-llvm-cov`, and `cargo-mutants`, and scores CRAP itself with an in-process native `syn` engine.
- **Adopt legacy repos without rewriting them:** `enforce: ratchet` records existing coverage, CRAP, lint, and suppression debt into a baseline ledger so legacy code cannot get worse while every new or changed function meets strict floors.
- **No silent passes:** Missing tools, stale artifacts, expired exemptions, and unverified locks fail closed.

## Quick start

Requires **Rust 1.99.1** to compile `cargo-tops`.

```bash
cargo install cargo-tops --version 0.14.0 --locked
```

**Adopt an existing Cargo workspace** (two steps, so `rust-tops.lock` is tracked before the first gate):

```bash
cargo tops adopt --yes --owner your-team   # writes configs, prints files to commit
git add ... && git commit -m "Adopt Rust-TOPS"
cargo tops adopt --resume                  # gates every member & writes baselines
```

**Or initialize a single crate:**

```bash
cargo tops init --class library-core       # add --laws for laws layer, --skills for agent skills
cargo tops doctor                          # check toolchain, tool pins, base ref, links
cargo tops gate                            # runs the gate (fails before baseline exists)
cargo tops baseline --init && cargo tops gate
```

The workflow `init` and `adopt` write is a two-job CI floor: `msrv` plus `tops-gate`, which downloads the checksummed and GitHub build-provenance-attested `cargo-tops` release binary pinned by `CARGO_TOPS_VERSION` (no adopter compile) and runs `cargo tops lock --verify` and `cargo tops gate`. Workspaces of two or more members fan out a `tops-gate-member` matrix over the sorted member paths and keep one required `tops-gate` fan-in check.

Full command flags, exit codes, exemptions, manual drop-in setup, and Nix overlay usage live in [`docs/CLI.md`](docs/CLI.md).

**Or enter the reproducible Nix dev shell (`x86_64-linux`, `aarch64-linux`, `aarch64-darwin`):**

```bash
nix develop --no-update-lock-file --no-accept-flake-config
cargo tops lock --verify --max-tier 1
```

All 10 `rust-tops.lock` tools are pinned at exact versions (`cargo 1.99.1`, `cargo-nextest 0.9.145`, `cargo-deny 0.18.9`, and `nushell 0.108.0` via `nix/lock-tools.nix` from official release tarballs; `rustc`/`clippy`/`rustfmt 1.99.1`, `cargo-llvm-cov 0.9.1`, and `cargo-mutants 27.1.0` from `nixpkgs`).

## The gate

`cargo tops gate` runs enabled layers in one fixed order and writes a machine-readable report to `<target>/rust-tops/report.json`:

1. **Static lint & advisories** — `cargo fmt --check`, Clippy (strict class lint table under `ratchet`), `cargo deny check`.
2. **Tests** — `cargo nextest` (`ci` profile) and `cargo test --doc`.
3. **Coverage** — `cargo llvm-cov` (line & region floors per crate and per file; empty LCOV fails).
4. **Complexity risk (CRAP)** — native `syn` engine in-process against the run's `lcov.info`, writing canonical `crap.json` (one class threshold: 6, or 8 for binaries and FFI).
5. **Diff mutation** — `cargo mutants --in-diff` against the merge base (zero unexplained survivors).
6. **Protocol laws** — judged in-process by `cargo-tops` from the Lean-generated law table.

Each crate declares a **class** (`library-core`, `library-util`, `parser-codec`, `binary-cli`, `no-std-embedded`, `unsafe-kernel`, `ffi-bridge`, or `workspace-root`) and an **enforcement mode** (`ratchet`, `hard`, or `advisory`) in `rust-tops.yaml`. Run `cargo tops doctor` anytime to diagnose missing tools, mismatched pins, or broken doc links without modifying the repo.

## Formal verification

The core verdict rules and all **53 protocol laws** (`H-01`–`H-53`) are specified and proven in **Lean 4** ([`spec/`](spec/), checked in CI with zero `sorry` and standard axioms only).

`spec/Gen.lean` generates the law verdict table ([`conformance/laws.json`](conformance/laws.json)) and core conformance corpus ([`conformance/tops_core.json`](conformance/tops_core.json)), which `cargo-tops` embeds directly. Adopters need **no Lean install and no network access** to evaluate laws. Today, **25 of 53 laws** have Rust fact readers; the remaining 28 report `not-evaluated` and are never counted as a pass.

## Agent skills pack

Run `cargo tops init --skills` to install `AGENTS.md`, `CLAUDE.md`, [`docs/REVIEW.md`](docs/REVIEW.md), and five portable skills across `.agents/`, `.claude/`, `.cursor/`, and `.grok/` (distilled from BeautifulRust v1.5.0, credited in [`NOTICE`](NOTICE)):

| Skill | Purpose |
| --- | --- |
| `rust-tops-adopt` | Guided workspace and crate adoption |
| `rust-tops-gate` | Run the gate and read `report.json` verdicts |
| `rust-tops-style` | Style check (Clippy + Nushell probes + judgment checklist) |
| `rust-tops-review` | Diff-scoped adversarial review and style audit |
| `rust-tops-port` | Verify ported Rust tests match every source test |

Nushell 0.108.0 is required by the skill scripts for deterministic JSON/TOML/diff checks (`cargo install nu --locked --version 0.108.0`, or download from [Nushell releases](https://github.com/nushell/nushell/releases/tag/0.108.0)).

## Docs

| Path | What it covers |
| --- | --- |
| [`docs/CLI.md`](docs/CLI.md) | Full CLI reference (`init`, `adopt`, `doctor`, `baseline`, `lock`), exemptions, drop-ins, Nix overlay, and skill modes |
| [`PROTOCOL.md`](PROTOCOL.md) | Normative Rust-TOPS 2.2.0 specification |
| [`POLICIES.md`](POLICIES.md) | CI floor and operational rules |
| [`docs/ADOPT-gates.md`](docs/ADOPT-gates.md) | Multi-crate workspace CI adoption pattern |
| [`docs/REVIEW.md`](docs/REVIEW.md) | Fresh-agent code review gate |
| [`docs/TIMING-BASELINE.md`](docs/TIMING-BASELINE.md) | Gate timing baseline for two-lane concurrency |
| [`docs/COMPLEXITY-STUDY.md`](docs/COMPLEXITY-STUDY.md) | Empirical complexity study across kit and 5 public adopters (10,389 fns) |
| [`spec/`](spec/) & [`laws/`](laws/) | Lean 4 specification, proofs, and `H-01`–`H-53` law catalog |
| [`profiles/`](profiles/) & [`schema/`](schema/) | Per-class floor profiles and JSON Schemas (draft 2020-12) |
| [`config/`](config/) & [`examples/`](examples/) | Drop-in configs, GitHub Actions floor, and fixture crates |
| [`CHANGELOG.md`](CHANGELOG.md) | Release history (package and protocol version planes) |

## Pins

| Plane | Pin | Details |
| --- | --- | --- |
| Protocol | 2.2.0 | [`PROTOCOL.md`](PROTOCOL.md), [`schema/rust-tops.schema.json`](schema/rust-tops.schema.json) |
| Package | 0.14.0 | [`Cargo.toml`](Cargo.toml), [`v0.14.0`](https://github.com/Hedronite/rust-tops/releases/tag/v0.14.0), [crates.io](https://crates.io/crates/cargo-tops) (MSRV 1.99.1) |
| Class floors | 11 CLI classes | Eleven profile files in [`profiles/`](profiles/) (8 stable, 3 proposed); the schema names eleven classes |
| Tool lock | rustc 1.99.1, cargo-nextest 0.9.145, cargo-deny 0.18.9, nushell 0.108.0 | [`rust-tops.lock`](rust-tops.lock) |
| Lean | 4.34.0 TOFU | [`spec/lean.lock`](spec/lean.lock) (CI spec check only; adopters need no Lean) |

<details>
<summary>Schema enforcement map (38 of 84 keys judged — 45.2%)</summary>

Every key in `schema/rust-tops.schema.json` is classified in [`schema/enforcement.json`](schema/enforcement.json) as **judged** (read by `check`/`gate`) or **declarative**, verified in CI by `xtask docs`:

<!-- enforcement:start -->
| Section | Keys | Judged | Declarative |
| --- | ---: | ---: | ---: |
| `advisory` | 2 | 2 | 0 |
| `agent` | 5 | 0 | 5 |
| `baseline` | 1 | 1 | 0 |
| `crate` | 6 | 3 | 3 |
| `density` | 5 | 0 | 5 |
| `enforce` | 1 | 1 | 0 |
| `exemptions` | 6 | 4 | 2 |
| `gates` | 1 | 1 | 0 |
| `gates.acceptance` | 1 | 1 | 0 |
| `gates.compile_fail` | 1 | 1 | 0 |
| `gates.complexity` | 4 | 4 | 0 |
| `gates.coverage` | 7 | 5 | 2 |
| `gates.crap` | 4 | 1 | 3 |
| `gates.formal` | 2 | 1 | 1 |
| `gates.fuzz` | 3 | 2 | 1 |
| `gates.lint` | 5 | 2 | 3 |
| `gates.mutation` | 6 | 2 | 4 |
| `gates.performance` | 4 | 0 | 4 |
| `gates.property` | 5 | 1 | 4 |
| `gates.snapshot` | 1 | 1 | 0 |
| `gates.unit` | 3 | 0 | 3 |
| `layers` | 5 | 3 | 2 |
| `performance` | 2 | 0 | 2 |
| `protocol` | 4 | 2 | 2 |
| **All** | **84** | **38** | **46** |

38 of 84 schema keys are judged (45.2%).
<!-- enforcement:end -->

</details>

### Adversarial trick corpus

<!-- trick-corpus:start -->
Trick corpus: **30 of 32 caught (93.8%)** — 2 known gaps: `Result::unwrap_or_default()`, production `Box::leak`.
<!-- trick-corpus:end -->

The corpus at `crates/cargo-tops/tests/fixtures/tricks/` holds 32 single-cheat fixtures. `xtask docs` locks this published rate to `manifest.toml`.

<details>
<summary>Scope & current limits</summary>

- **Orchestrator, not a test runner:** `cargo-tops` invokes existing Cargo tools; it does not vendor them.
- **Verdict proofs, not crate proofs:** Lean proves the verdict rules and law tables; Rust code reads repository facts (`spec/README.md`).
- **Tier 0–1 by default:** `cargo tops gate` runs through tier 1 unless `--max-tier` raises it. Tier 3–4 runners are wired and fail closed: `miri` (`cargo +<nightly> miri test --lib --workspace --all-features` after a `cargo +<nightly> miri --version` preflight), `fuzz` (dated-nightly `cargo +<nightly> fuzz run <target> -- -max_total_time=<n>` for sorted targets, libFuzzer only), `formal-kani` (`cargo kani -p <crate> --default-unwind <n>` with a `#[kani::proof]` harness preflight), and Linux-only `bench-callgrind` (`valgrind --version` then `cargo bench --workspace --bench hot`; non-Linux/missing Valgrind exits 3, never falls back). `bench-criterion` stays tier-5 local-only; `concurrency` (loom), `sanitizer`, and `density-audit` are not yet wired. `[notes] nightly` (`^nightly-\d{4}-\d{2}-\d{2}$`) is validated whenever `miri` or `fuzz` is enabled in range.
- **`hot_paths` resolved, not just carried:** `cargo tops check` and the `gate` preflight both resolve every `crate.hot_paths` entry against production Rust functions (file-qualified, module-qualified, `Type::method` and trait defaults); unknown, ambiguous, duplicate, test-only/`#[cfg(kani)]`, symlinked, excluded or unparseable entries exit 2 before any gate command. `hot_paths: []` passes cleanly.
- **Deep nightly CI:** `.github/workflows/deep-nightly.yml` runs `--max-tier 4` on `examples/parser-codec` plus the class-keyword `fuzz-smoke`, `miri`, `kani`, and `callgrind-hot` jobs on Ubuntu x86_64.
- **25 of 53 laws wired:** The other 28 laws report `not-evaluated` until source readers land.
- **11 CLI classes:** 8 stable profiles plus 3 proposed profiles (`binary-service`, `concurrency-runtime`, `proc-macro`; no exemplar crate in this kit yet).
- **Nix platforms:** `aarch64-darwin`, `aarch64-linux`, and `x86_64-linux` (`x86_64-darwin` dropped with nixpkgs 26.11).

</details>

## Contributing & license

Read [`PROTOCOL.md`](PROTOCOL.md), [`POLICIES.md`](POLICIES.md), and [`AGENTS.md`](AGENTS.md) before changing a gate; work on protocol laws starts at [`laws/README.md`](laws/README.md).

Built by [Hedronite](https://github.com/Hedronite). Licensed under MIT OR Apache-2.0 ([`LICENSE`](LICENSE), [`LICENSE-MIT`](LICENSE-MIT), [`LICENSE-APACHE`](LICENSE-APACHE)). CRAP scores use the 2007 Change Risk Anti-Patterns formula, cited in [`PROTOCOL.md`](PROTOCOL.md).
