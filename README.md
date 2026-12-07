# Rust-TOPS

<p align="center">
  <img src="docs/brand/rust-tops-banner.jpg" alt="Rust-TOPS product mark and wordmark" width="720" />
</p>

<p align="center"><strong>A protocol and drop-in kit for Rust that is correct, dense, and fast.</strong><br/>
Spec, schema, class gates, and a thin orchestrator for the Cargo tools you already run.</p>

<p align="center">
  <a href="https://www.rust-lang.org"><img alt="Rust edition 2021" src="https://img.shields.io/badge/rust-2021-B06038?style=flat-square&logo=rust&logoColor=E8C39E&labelColor=1A1A1A" /></a>
  <a href="https://github.com/Hedronite"><img alt="Hedronite" src="https://img.shields.io/badge/org-Hedronite-C9A227?style=flat-square&logo=github&logoColor=E8C39E&labelColor=1A1A1A" /></a>
  <a href="PROTOCOL.md"><img alt="Protocol 1.6.0" src="https://img.shields.io/badge/protocol-1.6.0-C9A227?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="spec/README.md"><img alt="Lean 4.34.0" src="https://img.shields.io/badge/lean-4.34.0-B06038?style=flat-square&labelColor=1A1A1A" /></a>
  <br/>
  <a href="https://crates.io/crates/cargo-tops"><img alt="crates.io: cargo-tops" src="https://img.shields.io/crates/v/cargo-tops?style=flat-square&label=crates.io&labelColor=1A1A1A&color=B06038" /></a>
  <a href="https://github.com/Hedronite/rust-tops/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/Hedronite/rust-tops?style=flat-square&label=release&labelColor=1A1A1A&color=C9A227" /></a>
  <a href="#pins"><img alt="MSRV 1.99.1" src="https://img.shields.io/badge/msrv-1.99.1-B06038?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="LICENSE"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-C9A227?style=flat-square&labelColor=1A1A1A" /></a>
  <a href="https://github.com/Hedronite/rust-tops/actions/workflows/rust-tops.yml"><img alt="CI workflow: rust-tops" src="https://img.shields.io/github/actions/workflow/status/Hedronite/rust-tops/rust-tops.yml?branch=main&style=flat-square&label=ci&labelColor=1A1A1A" /></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#what-you-get">What you get</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#status">Status</a> ·
  <a href="PROTOCOL.md">Protocol</a> ·
  <a href="POLICIES.md">CI floor</a> ·
  <a href="laws/README.md">Laws</a> ·
  <a href="AGENTS.md">Harness</a>
</p>

<p align="center">
  Built by <a href="https://github.com/Hedronite">Hedronite</a>.<br/>
  CRAP scores use the 2007 Change Risk Anti-Patterns formula. This kit did not originate that metric.
</p>

---

Rust-TOPS (Rust Testing and Optimization Protocol Suite) is a protocol: a written spec, a JSON Schema, per-crate class floors, and the practice layer in [`POLICIES.md`](POLICIES.md). This repository is the public kit for adopting that protocol.

It is for Rust library and binary authors, and for the people who own their CI, who want one gate order: lint, tests, coverage, CRAP, mutation on the diff, then the extra layers the crate class names.

`cargo-tops` 0.6.0 was the first release of protocol 1.5.0. `cargo-tops` 0.7.0 is the first release of protocol 1.6.0, which adds dated `property` and `acceptance` exemptions for 1.6.0 instances and lets a workspace member read the nearest lock, toolchain file and workflows above it ([`PROTOCOL.md`](PROTOCOL.md) §9.5, §19, §14.5). Protocol 1.5.0 adds the enforcement modes `hard`, `ratchet` and `advisory`, a Baseline v2 debt ledger of the functions over the CRAP cap and the coverage below its floors, written and checked by `cargo tops baseline` ([`PROTOCOL.md`](PROTOCOL.md) §2.3, §16.1, §16.2), and a lint ratchet on top of the same ledger: clippy diagnostics by file and lint code, and a census of the crate's own suppressions ([`PROTOCOL.md`](PROTOCOL.md) §16.3). The same version has every instance that sets `enforce` held to the class-filtered strict lint table, and `cargo tops init` merges that table into the manifest ([`PROTOCOL.md`](PROTOCOL.md) §2.3, §5.7). Protocol 1.4.0 passes a layer only on evidence from the run: a resolved mutation base, a matching passed test for a credited layer, unexpired exemptions and pinned tool versions ([`PROTOCOL.md`](PROTOCOL.md) §8.3, §6.5.1, §19, §14.5). Protocol 1.3.0 fixes each layer's tier by its id and has `cargo tops check` hold an instance to its class ([`PROTOCOL.md`](PROTOCOL.md) §3, §4). Protocol 1.2.0 says how the CRAP thresholds apply to new and changed code, with a baseline ratchet for existing code, and how the gate judges the coverage floors ([`PROTOCOL.md`](PROTOCOL.md) §2.1, §7.5, §16). Protocol 1.1.0 added the `laws` layer ([`PROTOCOL.md`](PROTOCOL.md) §3.1), which checks an adopting crate against the 53 laws in [`laws/NAMES`](laws/NAMES). For each law with a fact reader, `cargo tops` reads one fact from the crate's files or this gate run and picks a case, and judges it itself from the table the Lean spec writes. A `Refuse` fails the layer. Fifteen of the 53 laws have fact readers. The other thirty-eight are reported `not-evaluated`, never as a pass. The judge is part of `cargo-tops`, so the layer installs and fetches nothing.

This tree implements protocol 1.6.0. In an instance that declares it, a dated `property` or `acceptance` exemption excuses a crate a matching test it does not have ([`PROTOCOL.md`](PROTOCOL.md) §9.5, §19). A workspace member reads the lock, toolchain file and workflows above it when it has none (§14.5).

## Pins

| Plane | Pin | Where |
| --- | --- | --- |
| Protocol | 1.6.0 | [`PROTOCOL.md`](PROTOCOL.md), [`schema/rust-tops.schema.json`](schema/rust-tops.schema.json) |
| Package | 0.7.0 | workspace [`Cargo.toml`](Cargo.toml). Current tag [`v0.7.0`](https://github.com/Hedronite/rust-tops/releases/tag/v0.7.0) (protocol 1.5.0). Previous tag [`v0.5.0`](https://github.com/Hedronite/rust-tops/releases/tag/v0.5.0) at commit `f968c0f`. |
| This package | edition 2021, MSRV 1.99.1 | [`Cargo.toml`](Cargo.toml); the `msrv` job uses Rust 1.99.1. Compiling this package needs Rust 1.99.1, and Cargo stops on an older compiler before the build. |
| Crate page | 0.7.0 | [crates.io/crates/cargo-tops](https://crates.io/crates/cargo-tops). A binary crate: `cargo install cargo-tops` |
| Tool lock | rustc 1.99.1, cargo-nextest 0.9.145, cargo-crap 0.9.0, cargo-deny 0.18.9, nushell 0.108.0 | [`rust-tops.lock`](rust-tops.lock) |
| Lean | 4.34.0 TOFU | [`spec/lean.lock`](spec/lean.lock) archive `lean-4.34.0-linux.tar.zst`, which the `lean-spec` check installs to run [`scripts/lean-spec-check.sh`](scripts/lean-spec-check.sh). An adopter needs no Lean. |

The tool lock is the version set used to evaluate gates. It is a different number from the MSRV. [`config/rust-tops.lock.example`](config/rust-tops.lock.example) is the same pin list, for copying into an adopting crate.

## Quick start

`cargo-tops` 0.7.0 ships protocol 1.6.0, and the commands and files below are that protocol's, except where a part says it is not in a release yet: `doctor`, `adopt` and the 1.6.0 exemption. For those, build from this tree with `cargo install --path crates/cargo-tops --locked`. Compiling either needs Rust 1.99.1.

### Install the orchestrator

The crate needs a license, a commit and, for `parser-codec`, a test with a `::` name segment starting with `property` (such as `property::roundtrip`), or the first `gate` also fails `static-lint`, `mutation` and `property`.

```bash
cargo install cargo-tops --version 0.7.0 --locked
cargo tops init --class parser-codec              # the rest runs in your crate
cargo tops check
cargo tops gate             # fails: enforce is ratchet and there is no ledger yet
cargo tops baseline --init  # records what is over the CRAP cap or under a coverage floor today
cargo tops gate
```

`--class` accepts `library-core` (the default), `parser-codec`, `no-std-embedded`, `unsafe-kernel`, `binary-cli`, `library-util`, `ffi-bridge`, or `workspace-root`. `init` reads `cargo metadata` for the package it runs in and writes that package's `crate.name`, `crate.edition` and `crate.msrv` into `rust-tops.yaml` (protocol 1.5.0, `enforce: ratchet`). It also merges the class-filtered strict lint table into `Cargo.toml`: `[lints]` for a standalone crate, `[workspace.lints]` plus `[lints] workspace = true` for a workspace root, and `[lints] workspace = true` for a member of a root that carries the table. A key the manifest already sets is never rewritten; a key below the table is reported. Comments, line endings and a byte-order mark survive, and a manifest that cannot be merged into is refused with nothing written. `msrv` is the package's `rust-version`; with none, it is the `rustc` pin in `rust-tops.lock`, and stdout says so. `hot_paths` is empty. `unsafe_policy` is `forbid`; stdout notes it when the crate's lint table does not set `unsafe_code = "forbid"`. `init` writes `rust-toolchain.toml` (`channel` = `crate.msrv`) only when no `rust-toolchain.toml` or `rust-toolchain` exists in the crate directory or any parent up to the workspace root; an existing file stays byte-identical, with `--force` too. It also writes `rust-tops.lock`, `AGENTS.md`, `RUST-TOPS.md` (the adoption record, filled from the instance), the drop-in configs, and a class workflow at `.github/workflows/rust-tops.yml`. The `laws` layer is written at tier 0, `runner: cargo-tops`, and disabled. `cargo tops init --laws` writes it `enabled: true`; neither form writes a law file. An instance from an earlier release that says `runner: bend` is judged by `cargo tops` like any other, and warned when the layer is enabled.

With the `laws` layer on (`init --laws`, or an instance that enables it), commit `rust-tops.lock` and `Cargo.lock` before the first `gate`: the `lock_honesty` law refuses a lock that git does not track at `HEAD`, or that differs from it.

`check` validates `rust-tops.yaml` against the instance schema and holds it to the protocol. Among other things it fails a layer whose `tier` is not the one the protocol fixes for its id ([`PROTOCOL.md`](PROTOCOL.md) §3), a floor looser than the class profile or a disabled layer the class requires (§4), a malformed `advisory` block under `enforce: advisory`, and, when `enforce` is set, a manifest below the strict lint table (§2.3).

`gate` runs enabled layers at or below `--max-tier` (default 1). `--dry-run` prints the commands and does not run them. A mapped tool missing from `PATH` fails the gate. After the layers run, `gate` judges their reports: the crate's line and region coverage and each production file against the `gates.coverage` floors, and each production function against the CRAP cap (`gates.crap.threshold_agent`, or `threshold_production` when the instance has no agent threshold) as `enforce` says ([`PROTOCOL.md`](PROTOCOL.md) §2.3). The `laws` layer runs last, on the reports the other layers wrote, and `cargo tops` judges it without running another command.

#### Doctor

Not in a release yet.

`cargo tops doctor [--path P] [--base REF] [--max-tier N] [--json]` reads a repo and writes nothing, in the tree or outside it. Its version asks and `cargo metadata` run with `RUSTUP_AUTO_INSTALL=0`, so a toolchain the host lacks is reported, not installed; `lock --verify` and `lock --write` ask the same way. It reports:

- the toolchain pin that applies, against `rustc` and `cargo` on `PATH` and against the `rustc`, `cargo`, `clippy` and `rustfmt` pins in `rust-tops.lock`. As `rustup` does, it reads a `rust-toolchain` file over a `rust-toolchain.toml` beside it, and two that disagree are a finding;
- each tool an enabled layer at or below `--max-tier` (default 1) needs, against its pin, selected as `cargo tops lock --verify --max-tier` selects; a `cargo` pin is judged whenever `rustc` is. Every other pin is listed as `info`;
- a pin that is not a version;
- the base ref (`--base`, then `gates.base_ref`, then `origin/HEAD`), and a shallow clone;
- each relative link in `AGENTS.md`, `CLAUDE.md`, `RUST-TOPS.md` and `docs/REVIEW.md` that is not there, leaves the repository, or differs from the name on disk in letter case.

The layers come from the instance in `--path` and, when `--path` is a workspace root, from every member's, taken together. Each instance is held to the nearest `rust-tops.lock`: its own, then upward to the workspace root and never above. When `cargo metadata` fails, that is a finding, and the root is the nearest manifest in the repository that declares `[workspace]`; `workspace.exclude` is not read then. When instances exist and none loads, every pin is judged. With no instance anywhere, that is a finding and no pin is judged.

| Exit | Meaning |
| --- | --- |
| 0 | no finding |
| 1 | a repo finding, a pin that is not a version among them |
| 2 | a config or usage finding: no instance, or an instance, lock, toolchain file or agent file that cannot be read |
| 3 | an environment finding: the toolchain or a needed tool is missing or at another version, or `cargo metadata` cannot list the workspace |

Where more than one applies, 2 wins over 3, and 3 over 1. Each finding has a fix line. `--json` prints one object: `schema`, `exit_code`, `findings` (`check`, `status`, `detail`, `fix`), `info` and `ok` (`check`, `detail`).

#### Adopt a workspace

Not in a release yet.

`cargo tops adopt` takes a Cargo workspace to one `rust-tops.yaml` per member, with the shared files written once at the root. Run it at the workspace root of a git repository. It takes two steps, because the `lock_honesty` law refuses a lock that git does not track at `HEAD`, and `adopt` never commits.

```bash
cargo tops adopt --yes --owner <who>   # writes, lists the files and stops: exit 1
git add -- <those files> && git commit -m "Adopt Rust-TOPS"   # adopt prints this line
cargo tops adopt --resume              # gate, baseline --init, gate
```

The first step:

1. Guesses a class for each member and prints the reason. The first rule that holds wins: `no_std` is `no-std-embedded`; a `cdylib` or `staticlib` is `ffi-bridge`; an `unsafe` block where `unsafe_code` is not `forbid` is `unsafe-kernel`; only binaries is `binary-cli`; anything else is `library-core`. `parser-codec` and `library-util` are never guessed. `--class <package>=<class>` replaces a guess.
2. Lists the workspace's tests with `cargo nextest list`, which builds them. A gate credits `property` and `acceptance` from a matching test anywhere in the workspace ([`PROTOCOL.md`](PROTOCOL.md) §9.5), so only a layer with no such test needs anything. For each member it then writes `gates.<layer>.test_filter` when one prefix matches exactly the member's tests of that kind (those in `proptest!` or `quickcheck!` blocks; those in `tests/` files that run its binary) and at least one listed test, and a dated exemption otherwise. A filter is read against the whole workspace's tests, because the gate credits a layer from a matching passed test in any member (§9.5): that is why a member whose own tests have no such name can need none, and why the filter is still written for the one whose tests are the only ones that do. An exemption needs `--owner`, and expires on `--expires`, by default 90 days on. Both are printed before anything is asked.
3. Asks for confirmation at a terminal. Without one it needs `--yes`, or `--class` for every member.
4. Writes one instance per member, with `enforce: ratchet`, the `laws` layer and every tier 0 and tier 1 layer on; at the root `rust-tops.lock`, `RUST-TOPS.md`, `AGENTS.md`, `deny.toml`, `clippy.toml`, `.config/nextest.toml`, `.cargo/mutants.toml`, `.cargo-crap.toml`, a workflow, and `rust-toolchain.toml` when none applies; and the strict lint rows in the manifests. A root file that is already there is kept and named, except `.github/workflows/rust-tops.yml`: like an instance it stops `adopt`. The `rust-toolchain.toml` it writes names one exact toolchain, and `adopt` checks it, builds the tests under it, locks it and writes it. A `rust-version` of `1.89` means `1.89.0`, the first release that satisfies it; `1.99.1` stays `1.99.1`. `rustup` keeps `1.89`, `1.89.0` and `1.89.1` as separate toolchains, so one installed under another name does not count. The file lists `clippy`, `rustfmt` and `llvm-tools-preview`, which the layers run. One that is already there is kept and named, and the tests are built under it.

The lock keeps the kit's tool pins, the versions the configs `adopt` writes are for, and pins `rustc`, `clippy` and `rustfmt` to the toolchain that applies. Before anything is built or written, each tool an enabled layer needs is checked against its pin, with `rustup` installs off. A toolchain that is not installed under that exact name stops `adopt` with exit 3, before any build, and the line it prints (`rustup toolchain install 1.89.0 --component clippy,rustfmt,llvm-tools-preview`) installs exactly that one, so the next run passes. `adopt` never installs a toolchain itself: every process it starts before the files are written, `--plan` included, runs with `rustup`'s installs off. A `rust-toolchain.toml` that is already there and names a toolchain the host lacks gets the same exit 3 and install line, before any `cargo` runs; `rustup` would otherwise install it for the file. A tool that is missing or at another version, newer included, also stops `adopt` with exit 3, naming the tool, the version needed and the command that installs it (`cargo install --locked <tool>@<version>`). So does a toolchain component the layers run that the toolchain lacks: `llvm-tools-preview` for coverage, `clippy` and `rustfmt`, with `rustup component add <component> --toolchain <toolchain>`. Left to itself, `cargo llvm-cov` stops to ask before it installs `llvm-tools-preview`.

`--resume` needs every instance, `rust-tops.lock` and `RUST-TOPS.md` tracked at `HEAD` and unchanged, and no baseline yet. It reads them as they are. For each member it runs the gate, `baseline --init` and the gate again. The first gate may fail only on what the ledger records (`static-lint`, `coverage`, `crap`); any other failure stops the run, keeps the files and leaves no ledger. When every gate is green it prints what each member is held to: layers, ledger counts and exemptions. Commit the ledgers it wrote.

On a quiet host the second gate can measure slightly differently, so `--resume` settles a second gate that failed only on coverage or CRAP: it keeps the lower coverage and the higher CRAP of the two gates, prints every metric that moved, and runs one confirmation gate, and a second failure leaves no baseline.

| Exit | Meaning |
| --- | --- |
| 0 | `--resume` with every gate green, or `--plan` |
| 1 | written and waiting to be committed; or, under `--resume`, a gate failed and no baseline is left |
| 2 | a usage or config error, an instance or the rust-tops workflow already there without `--force`, unconfirmed classes, a missing `--owner` or an unmet `--resume` condition (nothing was written); or, under `--resume`, a gate's config is invalid and no baseline is left |
| 3 | a tool or toolchain component the adoption needs is missing or at another version (nothing was written); or, under `--resume`, a gate's environment is wrong and no baseline is left |

`--plan` prints the files it would write and the commands it would run. It builds nothing and writes nothing, so which members would get a `test_filter` or an exemption is not verified. It does name the tools and components that are missing or at another version. An instance or `.github/workflows/rust-tops.yml` that is already there stops `adopt` with exit 2 and nothing written; `--force` replaces them.

Because the build comes before the confirmation, it fills the target directory and can create `Cargo.lock`. A run that then stops without writing removes a `Cargo.lock` it created and never touches one that was there. Interrupting it (Ctrl-C) during the build or at the question skips that cleanup, so the new `Cargo.lock` stays.

#### A test layer you cannot meet yet

Protocol 1.6.0, not in a release yet. In an instance that declares `protocol.version: "1.6.0"`, as `init` and `adopt` from this tree write, a live `property` or `acceptance` exemption excuses a crate a matching test it does not have:

```yaml
exemptions:
  - path: "**"
    layer: property
    reason: no property test yet; the invariants are listed to be written
    owner: platform
    expires: "2027-03-01"
```

The layer stays enabled and reports `exempt` in place of `fail`. `exempt` does not fail the gate and is never evidence: no law counts the run, and the `ok:` line does not count it as passed. Only absence is excused, so a matching test that fails still fails the layer. The record is for the whole crate: `path` is `.` or `**` and there is no `symbol`; any other shape is a config error (exit 2). From its `expires` date it excuses nothing and is reported like every expired record.

An instance that declares an earlier version reads such a record as before: it may name a path and a `symbol`, and it excuses no missing test.

#### The debt ledger

Under `enforce: ratchet` the gate holds existing code to `rust-tops-baseline.json` (Baseline v2) and new code to the cap and the floors. The ledger's `functions` object lists the functions over the CRAP cap. Its optional `coverage` object lists what is below a coverage floor: `crate_line`, `crate_region`, and one line per file under `files`. A listed score may rise, and a listed percent may fall, by no more than 0.01. A file the ledger does not list is held to the full floor. `hard`, and an instance that omits `enforce`, do not read the ledger.

- `cargo tops baseline --init` writes the first ledger from the last gate run. The tests must have passed; a function over the cap or a missed coverage floor does not stop it.
- `cargo tops baseline` refreshes it after a passing gate. It lowers or removes function entries and raises or removes coverage entries, and refuses new or worse debt.
- `cargo tops baseline --check` refuses debt that grew without a `regressions` record. In a pull request run `cargo tops baseline --check --base origin/main`.

The ledger also holds two count sections. `lints` counts clippy diagnostics by file and lint code, such as `src/parse.rs::clippy::unwrap_used` or `src/main.rs::dead_code`; `suppressions` counts the crate's own `#[allow]`/`#[expect]` attributes by lint, its `#[mutants::skip]`, and the strings in `.cargo-crap.toml`'s `exclude` array. Both are written by `gate` under `ratchet`, and by a live `advisory` once a ledger exists. An absent section means the ratchet is not adopted for it and the gate says so; `{}` means zero debt, and any count then fails. Each key is a path as git lists it plus the lint or suppression form, byte for byte: a `./` prefix or a line marker matches nothing.

Adopt the ratchet on an existing crate:

1. `cargo tops init` merges the class-filtered lint table into your manifest (or your workspace root's `[workspace.lints]`), and writes `enforce: ratchet`.
2. `cargo tops gate` fails: there is no ledger yet.
3. `cargo tops baseline --init` records the functions over the cap, the coverage below its floors, and the `lints` and `suppressions` counts the same run measured.
4. `cargo tops gate` passes. Commit `rust-tops-baseline.json` with the change.
5. In pull requests, run `cargo tops baseline --check --base origin/main` on a branch up to date with the target.

A rise is refused, not absorbed: the gate applies the counts in the ledger and fails on a count above its entry or a key with no entry. A justified rise is written by hand, as the new count plus a `regressions` record naming `kind` (`lints` or `suppressions`), `key`, `from`, `to`, a `reason`, an `owner` and a `date`. `--check` accepts exactly that record and refuses two identical ones. Deleting a section the compared ledger adopted fails; adopting one it lacks is accepted and printed.

The rules are [`PROTOCOL.md`](PROTOCOL.md) §2.3, §7.5, §16.1, §16.2 and §16.3.

#### The lint floor

Every instance that sets `enforce` is held to the lint table `init` merges ([`PROTOCOL.md`](PROTOCOL.md) §2.3, §5.7). `cargo tops check` and `cargo tops gate` fail when a lint the table sets to `warn` or `deny` is missing from the manifest, set to `allow`, lowered by a group (clippy or rustc) the pinned toolchain lists below that row, or lowered by rustflags anywhere: `RUSTFLAGS`, the `CARGO_*RUSTFLAGS` variables, or a `rustflags` key in either `.cargo/config` name in `CARGO_HOME` (or `$HOME/.cargo`) and in every ancestor directory of the crate from the filesystem root down. A `--cap-lints` below a row's level lowers it: `warn` caps a `deny` row. A row the table sets to `allow` is an opt-out; `forbid` satisfies a `deny` row, and a lint or group name matches with `-` and `_` as one character, in the manifest and in rustflags alike. The floor is fail-closed, so a group lowering at any priority fails and a later raising token does not cancel an earlier lowering.

Exempt one lint with a live, dated `static-lint` exemption whose `path` is `**` and whose `symbol` is the lint's own name:

```yaml
exemptions:
  - path: "**"
    symbol: unwrap_used
    layer: static-lint
    reason: these constructors take the only argument that can fail, and each caller is a typed test
    owner: parsing
    expires: "2027-01-01"
```

`unwrap_used` is a restriction row the table sets for every class; `print_stdout` is a `[lib]` row, so a binary class does not require it and its record would lift nothing.

A record for one file, or one without a `symbol`, does not lift a row.

`crap-baseline` is deprecated. It still serves instances that omit `enforce`: it copies the last gate run's CRAP report to `gates.crap.baseline` when the instance names one, otherwise `crap-baseline.json` in the Cargo target directory. For those instances, without a baseline every function is judged as new.

### Or copy the files

Run these in your crate, with `kit` naming a checkout of the [`v0.7.0`](https://github.com/Hedronite/rust-tops/tree/v0.7.0) tag:

```bash
kit=../rust-tops
mkdir -p .config .cargo .github/workflows
cp "$kit/config/rust-tops.example.yaml" ./rust-tops.yaml
cp "$kit/config/rust-tops.lock.example" ./rust-tops.lock
cp "$kit/AGENTS.md"                     ./AGENTS.md
cp "$kit/config/drop-in/clippy.toml"    ./clippy.toml
cp "$kit/config/drop-in/nextest.toml"   ./.config/nextest.toml
cp "$kit/config/drop-in/mutants.toml"   ./.cargo/mutants.toml
cp "$kit/config/drop-in/cargo-crap.toml" ./.cargo-crap.toml
cp "$kit/config/drop-in/deny.toml"      ./deny.toml
cp "$kit/config/drop-in/rust-tops.yml"  ./.github/workflows/rust-tops.yml
```

The example instance is a `parser-codec` sketch: edition 2024, MSRV 1.88. Replace `crate.name`, `crate.class`, `crate.edition`, `crate.msrv`, coverage floors, `exemptions`, and `hot_paths`. The sample hot paths are not a file list of [`examples/parser-codec`](examples/parser-codec) (that fixture has `src/varint.rs` and no `src/frame.rs`). Turn off a layer you have no tests for yet, such as `acceptance`.

Copying does not do what `init` does for you:

- Merge [`config/lints/tops-strict.toml`](config/lints/tops-strict.toml) into the lint tables of your `Cargo.toml`. The example sets `enforce`, so `cargo tops check` fails without those rows.
- Write a `rust-toolchain.toml` whose `channel` is your `crate.msrv`. The workflow reads it.
- In the workflow, replace `{PRIMARY_PKG}`, `{SYSDEPS}`, and `{FFI_FEATURE}`, and add the jobs your class requires from [`config/drop-in/jobs/`](config/drop-in/jobs/). The copied workflow is a floor. See [`POLICIES.md`](POLICIES.md).
- The example sets `enforce: ratchet`, so after the first `cargo tops gate` run `cargo tops baseline --init`.

### Nix

```nix
{
  inputs.rust-tops.url = "github:Hedronite/rust-tops";
  outputs = { nixpkgs, rust-tops, ... }:
    let
      pkgs = import nixpkgs {
        system = "aarch64-darwin";
        overlays = [ rust-tops.overlays.default ];
      };
    in {
      packages.aarch64-darwin.default = pkgs.cargo-tops;
      # pkgs.rust-tops-laws -> $out/share/rust-tops/laws
    };
}
```

`overlays.default` exposes `cargo-tops` and `rust-tops-laws`. Flake systems are `aarch64-darwin`, `aarch64-linux`, and `x86_64-linux`, all following `nixos-unstable`. Intel macOS (`x86_64-darwin`) is not supported: nixpkgs 26.11 dropped it. `devShells.default` includes `cargo-tops`, `rustc`, `cargo`, `clippy`, and `rustfmt`.

`rust-tops-laws` holds `laws.json` and `NAMES`.

```bash
nix flake check
```

`nix flake check` builds the host system's checks, which include both packages. One of them, `law-catalog-names`, fails when `laws.json` and `NAMES` do not name the same laws in the same order. No GitHub Actions job runs `nix flake check`. The two `nix-tops` jobs run `nixtops gate --max-tier 1` on x86_64-linux; neither is a required check.

## What you get

| | Cargo alone | This kit |
| --- | --- | --- |
| Contract | Docs and tests you arrange | Protocol 1.6.0 and a draft 2020-12 JSON Schema |
| Class floors | None | Eight profile files; the schema allows eleven class names |
| Drop-in configs | None | clippy, nextest, mutants, cargo-crap, cargo-deny, GitHub Actions floor |
| Orchestrator | You sequence the commands | `cargo tops init`, `adopt`, `check`, `gate`, `baseline`, and `doctor` |
| CI on this repo | — | A pull request runs 17 checks. Required: `fmt-clippy-deny`, `msrv`, `tops-gate`, `nextest-macos`, `publish-dry-run`, `workflow-lint`. Not required: `nextest` and `coverage-crap` (the drop-in floor jobs; `tops-gate` runs the same suite and coverage), `feature-matrix` (four), `lean-spec`, `law-diff`, `upstream-drift` (the one test that needs the network), and the two `nix-tops` gates. `release` runs on a `v*` tag |
| CRAP config | — | [`.cargo-crap.toml`](.cargo-crap.toml): threshold `6.0`; excludes `src/generated/**`, `tests/**`, `benches/**`, `examples/**` |
| Laws | — | 53 laws, H-01 through H-53, specified in Lean. `cargo tops` judges them itself, from a table generated from that spec: an adopter needs no Lean, no Bend and no network for the laws. Fifteen have fact readers; thirty-eight are `not-evaluated` |
| Nix | — | Overlay and packages `cargo-tops`, `rust-tops-laws` |

### What you do not get

| Claim | Reality |
| --- | --- |
| A test engine | `cargo-tops` shells out to `cargo fmt`, Clippy, nextest, `cargo llvm-cov`, `cargo-crap`, `cargo-mutants`, and `cargo-deny`. |
| A general JSON Schema validator | `cargo tops check` validates `rust-tops.yaml` against [`schema/rust-tops.schema.json`](schema/rust-tops.schema.json) and knows only the keywords that schema uses (`format` is an annotation). For other documents or schemas use a draft 2020-12 validator. |
| Fuzz, Miri, loom, sanitizers, Criterion or Callgrind from `cargo tops gate` | `fuzz`, `miri`, `concurrency`, `sanitizer`, `bench-criterion`, `bench-callgrind`, `snapshot`, `compile-fail` and `density-audit` have no command. Above `--max-tier` they are named as not judged; at or below it, an enabled one is `NotRun` and fails the gate. `formal-kani` has one, `cargo kani --workspace`, from `--max-tier 4`. |
| Dedicated mutants, `darwin-check` or fuzz jobs in this repo | Those three are comments in [`.github/workflows/rust-tops.yml`](.github/workflows/rust-tops.yml). Mutation on the diff runs inside `tops-gate`, and `nextest-macos` runs the tests on macOS. The feature matrix checks `cargo-tops` and `parser-codec` with `--no-default-features`, and `no-std-embedded` both with `--no-default-features` and with `--features std`. |
| Every law judged on your crate | Fifteen laws have fact readers. Thirty-eight, including `evidence_not_self_served`, are reported `not-evaluated` and never count as a pass ([`PROTOCOL.md`](PROTOCOL.md) §3.1). The schema names the `laws` layer; the laws are in [`spec/Laws.lean`](spec/Laws.lean). A hard law refuses its forbidden case; a soft law answers `Ack`, which does not fail. |
| A proof about your crate | The Lean theorems are about the verdict rules and the shape of the law tables. Which case a crate is in is read by Rust code that Lean does not check ([`spec/README.md`](spec/README.md)). |
| `cargo tops init` for every schema class | The CLI classes are the eight named above, one profile file each. The schema also lists `binary-service`, `concurrency-runtime`, and `proc-macro`. Those three have no profile file and no `--class` value. |
| Published example crates | [`examples/parser-codec`](examples/parser-codec) and [`examples/no-std-embedded`](examples/no-std-embedded) set `publish = false`. |
| A written gate report | Every `cargo tops gate` run writes `report.json` under the target directory's `rust-tops/` folder, shaped by [`schema/gate-report.schema.json`](schema/gate-report.schema.json). |

## What the gate enforces

A key is **judged** when a different value can change what `cargo tops check` or `cargo tops gate` decides; the ratio below counts keys the tools read, and it is not test coverage. Every key the instance schema defines is classed in [`schema/enforcement.json`](schema/enforcement.json) as judged (with the source file that reads it) or declarative (documented and carried, never read). `crates/cargo-tops/tests/enforcement_map.rs` fails on an unclassified key, a stale entry, or a reader that lacks its key, and `cargo run -p xtask -- docs` fails when this table disagrees with the map. The ratio rounds down, so it never overstates what is enforced.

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
## How it works

Write the oracle from the contract, then the smallest production code that meets it. A test taken from the function body freezes current behavior, including bugs. Splitting a function only to lower its CRAP score violates the spec's scar-guard.

Order for a gated change, from [`PROTOCOL.md`](PROTOCOL.md):

1. `cargo fmt`, Clippy with `-D warnings` (under `ratchet`, or a live `advisory` with a ledger, the gate's clippy step is the counting form: `--message-format=json -- --cap-lints warn`), `cargo deny check`.
2. `cargo nextest` (profile `ci`) and `cargo test --doc`.
3. `cargo llvm-cov` writing LCOV, then `test -s` on that file.
4. `cargo crap --lcov` against that LCOV. The drop-in threshold is 6.0. Pass `--lcov` on the CLI. `fail = true` is not a cargo-crap config field. `cargo tops gate` reads the JSON report and fails on a new function over the threshold or, under `ratchet`, a function that got worse than its ledger entry. Coverage floors ratchet the same way (§7.5).
5. `cargo mutants --in-diff`. The diff starts at the merge base with `--base`, then `gates.base_ref`, then `origin/HEAD`. A missing base fails under CI and is vacuous otherwise.
6. Property tests, fuzz, Miri, Kani, and Callgrind when the crate class requires them. Of these, `cargo tops gate` takes `property` from the tests whose names it selects ([`PROTOCOL.md`](PROTOCOL.md) §6.5.1) and runs `cargo kani` for `formal-kani` at tier 4. It has no command for fuzz, Miri, or Callgrind.

The protocol cap for new human-authored code is CRAP 4. The cap for new code written by a coding agent is CRAP 6. A class table can set other numbers: [`profiles/binary-cli.yaml`](profiles/binary-cli.yaml) uses human 6 and agent 8. Coverage floors live in `rust-tops.yaml`, and `cargo tops gate` judges them on the run's summary. The drop-in workflow does not pass `--fail-under-lines`.

| Path | Role |
| --- | --- |
| [`PROTOCOL.md`](PROTOCOL.md) | Normative protocol 1.6.0 |
| [`schema/`](schema/) | Draft 2020-12 schemas for an instance, the debt ledger and the gate report |
| [`POLICIES.md`](POLICIES.md) | CI floor and the checks harvested from applying the protocol |
| [`docs/ADOPT-gates.md`](docs/ADOPT-gates.md) | Floor for a multi-crate workspace: five mandatory jobs, advisory layers, per-crate class |
| [`config/rust-tops.example.yaml`](config/rust-tops.example.yaml) | Example `parser-codec` instance |
| [`config/drop-in/`](config/drop-in/) | Files to copy into an adopting crate |
| [`profiles/`](profiles/) | One class profile for each `--class` value: `library-core`, `library-util`, `parser-codec`, `binary-cli`, `no-std-embedded`, `unsafe-kernel`, `ffi-bridge`, `workspace-root` |
| [`crates/cargo-tops`](crates/cargo-tops) | The `cargo-tops` binary. Published templates live in `crates/cargo-tops/templates/` |
| [`examples/`](examples/) | Fixtures: a small frame and varint codec, and a `no_std` ring buffer |
| [`AGENTS.md`](AGENTS.md) | Harness for coding agents editing a crate under the protocol |
| [`laws/`](laws/) | `NAMES` (H-01..H-53) and what the laws are |
| [`spec/`](spec/) | The Lean 4 spec: the core verdict rules, the 53 laws, and the generator of [`conformance/`](conformance/) |
| [`flake.nix`](flake.nix) | Nix overlay |
| [`CHANGELOG.md`](CHANGELOG.md) | Package history. Protocol and package are separate version planes |

## Status

This tree is package **0.7.0** and protocol **1.6.0**. The current GitHub and crates.io release is [`v0.7.0`](https://github.com/Hedronite/rust-tops/releases/tag/v0.7.0), the first to ship protocol 1.6.0 (see [`CHANGELOG.md`](CHANGELOG.md) `[0.7.0]`). The previous package release is [`v0.6.0`](https://github.com/Hedronite/rust-tops/releases/tag/v0.6.0), the first to ship protocol 1.5.0.

This repository's workflow runs format and Clippy, `cargo deny`, nextest, doc tests, an MSRV check on 1.99.1, the feature matrix above, a coverage job that fails when `lcov.info` or the CRAP JSON is empty, `cargo publish --dry-run`, actionlint over the workflows and the drop-ins, and nextest on macOS. `tops-gate` runs this repository's own `cargo tops gate`. `lean-spec` checks the Lean spec and the files it writes. A separate `release` workflow builds, attests and publishes a GitHub release when a `v*` tag is pushed. `law-diff` is a separate workflow that runs on pull requests, and the two Nix-TOPS gates are in `nix-tops`. The workspace lint `unsafe_code = "forbid"` applies to `cargo-tops` and both fixtures.

The laws are specified in [`spec/`](spec/). `spec/Gen.lean` writes [`conformance/laws.json`](conformance/laws.json), every case of the 53 laws with its verdict, and [`conformance/tops_core.json`](conformance/tops_core.json), the cases of the core verdict rules, which the Rust tests replay. [`scripts/lean-spec-check.sh`](scripts/lean-spec-check.sh) type-checks the spec, rejects `sorry`, new axioms and `native_decide`, holds each theorem to its stated form, and fails when a written file differs from the committed one. `law-diff` compares the law table of a pull request with its base and fails on a weakened, removed or reordered law without the `laws-change-approved` label ([`laws/README.md`](laws/README.md)). Moving a law into [`PROTOCOL.md`](PROTOCOL.md) takes an explicit spec bump. Public [`PROTOCOL.md`](PROTOCOL.md) still stops at §24. The review gate in [`docs/REVIEW.md`](docs/REVIEW.md) is additive guidance, not a protocol section.

`cargo tops init --skills` writes a portable skill layout. The canonical copy is `.agents/skills/<name>/`. Codex and omp read that path. Cursor's native directory is `.cursor/skills/<name>/`; its docs also list `.agents/skills/` and `.claude/skills/`. `.claude/skills/<name>/`, `.cursor/skills/<name>/`, and `.grok/skills/<name>/` are ordinary-file copies of the same bytes. The layout uses regular files. `cargo test --workspace` fails if any copy differs or is a symlink. `CLAUDE.md` is one line, `@AGENTS.md`, so Claude Code imports the harness. `AGENTS.md` stays the instruction file. Default `cargo tops init` does not write those files.

The skills are five: `rust-tops-adopt`, `rust-tops-gate`, `rust-tops-review`, `rust-tops-style` and `rust-tops-port`. One rule catalog, `rules.toml`, sits beside `rust-tops-style` and is read by the style, review and port skills. Each rule has an ID and a kind. A `lint` rule is decided by clippy, a `probe` rule by a Nushell check, and a `judgment` rule by the agent. `rust-tops-style check` runs the first two and prints the findings with the catalog's fix text. `rust-tops-review style` runs the style check on the changed lines of a review range, and `rust-tops-review answers` checks that every judgment rule was answered. `rust-tops-port` lists the tests of the code being ported and verifies that each has a passing Rust counterpart. The catalog and the skills distill BeautifulRust v1.5.0, rewritten and credited in [`NOTICE`](NOTICE).

`rust-tops-style check` has two modes:

- **Writer mode**, `check --base <ref>`, is for a draft. It compares the working tree with `<ref>`, so staged and unstaged lines and untracked `.rs` files count, and keeps only findings on changed lines. `--committed-only` takes `<ref>...HEAD` instead; it needs a clean tree and refuses when a tracked file has uncommitted changes. Clippy restriction lints run only where the crate turns them on. `PANIC-1` and `PANIC-2` are not reported for `tests/`, `*_test.rs` or `#[cfg(test)]` code. The judgment list holds only the rules the changed non-test lines give a reason to ask.
- **Audit mode**, no `--base` or `--audit`, checks the whole tree with every catalog lint and every judgment rule.

In both modes the probes skip `vendor/`, as they skip `target/`, `.git/` and `node_modules/`.

`rust-tops-review style` takes a range, by default `origin/main...HEAD` plus the working tree, and `--committed-only` refuses a dirty tracked tree there too. It does not apply the writer profile: it forces the restriction lints, reports `PANIC-1` and `PANIC-2` in test code, and lists every judgment rule.

Nushell 0.108.0 is a required, deliberate dependency of these skills. Their scripts do the file, JSON, TOML and diff work with Nushell builtins, so the output is the same bytes on every run. The version is `[tools] nushell` in `rust-tops.lock`. `rust-tops-style` and `rust-tops-review` accept that version or a newer one of the same major (found >= required), and refuse an older or other-major Nushell. `rust-tops-port` requires the locked minor. A refusal says `nu <lock> required, found <version>`. `rust-tops-adopt` and `rust-tops-gate` do not check the version. Install it with `cargo install nu --locked --version 0.108.0`, or download the 0.108.0 archive for your platform from the [Nushell releases](https://github.com/nushell/nushell/releases/tag/0.108.0); this repository's workflow fetches that archive and checks its sha256. `cargo tops init --skills` prints a line naming this requirement. Without `nu` on PATH a skill has no JSON to read.

Current limits:

- `cargo tops gate` runs through tier 1 unless `--max-tier` raises it.
- `cargo tops init` covers eight classes. The other three names exist in the schema and the spec table.
- The `laws` layer has fact readers for fifteen of the 53 laws. The rest are `not-evaluated`.
- Flake support for `x86_64-darwin` is dropped, because nixpkgs 26.11 dropped Intel macOS.

## Contributing

Read [`PROTOCOL.md`](PROTOCOL.md) and [`schema/rust-tops.schema.json`](schema/rust-tops.schema.json) before changing a gate. When prose and schema disagree, fix the schema, then the prose.

[`POLICIES.md`](POLICIES.md) is the CI floor. [`AGENTS.md`](AGENTS.md) is the editing harness. Work on a law starts at [`laws/README.md`](laws/README.md). Do not weaken a law to get a green gate.

Package history is [`CHANGELOG.md`](CHANGELOG.md).

## Credits and license

Built by Hedronite. Licensed under MIT OR Apache-2.0, at your option. See [`LICENSE`](LICENSE), [`LICENSE-MIT`](LICENSE-MIT), and [`LICENSE-APACHE`](LICENSE-APACHE).

The CRAP formula is Change Risk Anti-Patterns (2007), cited in [`PROTOCOL.md`](PROTOCOL.md). Names such as `cargo-llvm-cov`, `cargo-mutants`, `cargo-crap`, nextest, and `cargo-deny` refer to those tools.
