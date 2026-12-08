# Rust-TOPS

<p align="center">
  <img src="docs/brand/rust-tops-banner.jpg" alt="Rust-TOPS product mark and wordmark" width="720" />
</p>

<p align="center"><strong>Testing and Optimization Protocol Suite for Rust — class-based gates, formally verified verdict laws, and an agent skills pack.</strong></p>

<p align="center">
  <a href="https://crates.io/crates/cargo-tops"><img alt="crates.io: cargo-tops" src="https://img.shields.io/crates/v/cargo-tops?style=flat-square&label=crates.io&labelColor=1A1A1A&color=B06038" /></a>
  <a href="https://github.com/Hedronite/rust-tops/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/Hedronite/rust-tops?style=flat-square&label=release&labelColor=1A1A1A&color=C9A227" /></a>
  <a href="PROTOCOL.md"><img alt="Protocol 1.6.0" src="https://img.shields.io/badge/protocol-1.6.0-C9A227?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="spec/README.md"><img alt="Lean 4.34.0" src="https://img.shields.io/badge/lean-4.34.0-B06038?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="LICENSE"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-C9A227?style=flat-square&labelColor=1A1A1A" /></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#three-pillars">Three pillars</a> ·
  <a href="#repository-map">Repository map</a> ·
  <a href="#versions--pins">Pins</a> ·
  <a href="docs/CLI.md">CLI reference</a> ·
  <a href="PROTOCOL.md">Protocol</a>
</p>

## What is Rust-TOPS?

Rust-TOPS is a protocol suite for Rust projects: a written contract, per-class floors, and a thin `cargo-tops` orchestrator that wires the Cargo tools you already run — `fmt`, Clippy, `cargo-deny`, `nextest`, `llvm-cov`, `cargo-crap`, and `cargo-mutants` — into one deterministic, ratcheting CI gate.

Adopt an existing repository incrementally with `enforce: ratchet`: the baseline ledger records today's debt, while strict coverage, CRAP, lint, and mutation floors apply to new and changed code.

It ships with **Lean 4 formally verified verdict laws** — evaluated offline by `cargo-tops`, so adopters need no Lean at runtime — and a **portable coding-agent skills pack** installed with `cargo tops init --skills`.

## Quick start

Install the orchestrator (Rust 1.99.1):

```bash
cargo install cargo-tops --version 0.7.0 --locked
```

Adopt a workspace in three steps:

```bash
cargo tops adopt --yes --owner <team>   # writes the files and stops
git add -- <the files it lists> && git commit -m "Adopt Rust-TOPS"
cargo tops adopt --resume               # gate, baseline --init, gate
```

Adopt a single crate:

```bash
cargo tops init --class library-core
cargo tops check
cargo tops gate              # fails until a ledger exists under ratchet
cargo tops baseline --init
cargo tops gate
```

Full `adopt`, `doctor`, `baseline`, `lock`, manual drop-in, and Nix instructions are in [`docs/CLI.md`](docs/CLI.md).

## Three pillars

### Testing and optimization gates

`cargo tops gate` runs a fixed order and judges the reports: format, Clippy and `cargo-deny`; `nextest` and doctests; coverage; CRAP; mutation limited to the diff; then the protocol laws.

- **Eight crate classes** — `library-core`, `library-util`, `parser-codec`, `binary-cli`, `no-std-embedded`, `unsafe-kernel`, `ffi-bridge`, and `workspace-root`.
- **Three enforcement modes** — `hard`, `ratchet`, and `advisory` — with Baseline v2 ledgers for coverage, CRAP, lint, and suppression debt.
- **`cargo tops doctor`** reports toolchain, lock, tool-version, base-ref, and broken-link findings without writing anything.

### Formal verification

The core verdict rules and 53 protocol laws (`H-01`–`H-53`) are specified and proved in Lean 4 under [`spec/`](spec/). `cargo-tops` evaluates the generated law table offline: 15 laws have Rust fact readers; the remaining 38 report `not-evaluated`, never a false pass.

### Agent skills pack

`cargo tops init --skills` installs five portable skills — `rust-tops-adopt`, `rust-tops-gate`, `rust-tops-review`, `rust-tops-style`, and `rust-tops-port` — plus `AGENTS.md`, `CLAUDE.md`, and the review guidance in [`docs/REVIEW.md`](docs/REVIEW.md). The pack distills BeautifulRust v1.5.0, credited in [`NOTICE`](NOTICE), and installs regular files under `.agents/`, `.claude/`, `.cursor/`, and `.grok/`.

Nushell 0.108.0 is required by the style and review skills. Install it with `cargo install nu --locked --version 0.108.0`, or download the [0.108.0 release](https://github.com/nushell/nushell/releases/tag/0.108.0).

## Repository map

| Path | Role |
| --- | --- |
| [`PROTOCOL.md`](PROTOCOL.md) | Normative protocol 1.6.0 |
| [`docs/CLI.md`](docs/CLI.md) | Full CLI, adoption, ledger, drop-in, and Nix reference |
| [`POLICIES.md`](POLICIES.md) | CI floor and the checks harvested from applying the protocol |
| [`docs/ADOPT-gates.md`](docs/ADOPT-gates.md) | Multi-crate workspace gate floor |
| [`docs/REVIEW.md`](docs/REVIEW.md) | Additive review guidance |
| [`spec/`](spec/) | Lean 4 verdict rules, laws, and generated conformance data |
| [`laws/`](laws/) | Law names and the law catalog |
| [`profiles/`](profiles/) | One class profile per `--class` value |
| [`schema/`](schema/) | Draft 2020-12 schemas for instances, ledgers, reports, and enforcement |
| [`flake.nix`](flake.nix) | Nix overlay and packages |
| [`CHANGELOG.md`](CHANGELOG.md) | Package history |

## Versions & pins

| Plane | Pin | Where |
| --- | --- | --- |
| Protocol | 1.6.0 | [`PROTOCOL.md`](PROTOCOL.md) |
| Package | 0.7.0 | workspace [`Cargo.toml`](Cargo.toml) |
| Class floors | 8 CLI classes | Eight profile files; the schema allows eleven class names |
| Tool lock | rustc 1.99.1, cargo-nextest 0.9.145, cargo-crap 0.9.0, cargo-deny 0.18.9, nushell 0.108.0 | [`rust-tops.lock`](rust-tops.lock) |
| Lean | 4.34.0 | [`spec/lean.lock`](spec/lean.lock) |

<details>
<summary>Schema enforcement map (29 of 86 keys judged — 33.7%)</summary>

<!-- enforcement:start -->
| Section | Keys | Judged | Declarative |
| --- | ---: | ---: | ---: |
| `advisory` | 2 | 2 | 0 |
| `agent` | 5 | 0 | 5 |
| `baseline` | 1 | 1 | 0 |
| `crate` | 6 | 2 | 4 |
| `density` | 5 | 0 | 5 |
| `enforce` | 1 | 1 | 0 |
| `exemptions` | 6 | 4 | 2 |
| `gates` | 1 | 1 | 0 |
| `gates.acceptance` | 1 | 1 | 0 |
| `gates.coverage` | 6 | 4 | 2 |
| `gates.crap` | 9 | 4 | 5 |
| `gates.formal` | 2 | 0 | 2 |
| `gates.fuzz` | 3 | 0 | 3 |
| `gates.lint` | 5 | 2 | 3 |
| `gates.mutation` | 5 | 1 | 4 |
| `gates.performance` | 4 | 0 | 4 |
| `gates.property` | 5 | 1 | 4 |
| `gates.unit` | 3 | 0 | 3 |
| `goals` | 4 | 0 | 4 |
| `layers` | 6 | 3 | 3 |
| `performance` | 2 | 0 | 2 |
| `protocol` | 4 | 2 | 2 |
| **All** | **86** | **29** | **57** |

29 of 86 schema keys are judged (33.7%).
<!-- enforcement:end -->
</details>

<details>
<summary>Scope and current limits</summary>

- Rust-TOPS orchestrates the Cargo tools named here; it does not replace them with a new test engine.
- Lean proves the verdict rules and law tables, not properties of your crate.
- Fifteen of the 53 laws have Rust fact readers; the other 38 report `not-evaluated`.
- `cargo tops gate` runs layers through tier 1 by default; raise it with `--max-tier`.
- `cargo tops init` covers eight CLI classes; three schema-only class names have no profile file.
- Nix flake support omits `x86_64-darwin`; the supported systems are `aarch64-darwin`, `aarch64-linux`, and `x86_64-linux`.

</details>

## Contributing and license

Start with [`PROTOCOL.md`](PROTOCOL.md) and [`schema/rust-tops.schema.json`](schema/rust-tops.schema.json). [`POLICIES.md`](POLICIES.md) is the CI floor, [`AGENTS.md`](AGENTS.md) is the editing harness, and package history is [`CHANGELOG.md`](CHANGELOG.md).

Built by [Hedronite](https://github.com/Hedronite). Licensed under MIT OR Apache-2.0, at your option. See [`LICENSE`](LICENSE). CRAP scores use the 2007 Change Risk Anti-Patterns formula; this kit did not originate that metric.
