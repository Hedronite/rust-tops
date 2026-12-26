# CLI and adoption reference

[Back to README](../README.md). Full command behavior, exit codes, debt ledgers, manual drop-in setup, Nix overlay, and agent skills detail.

## Quick start

`cargo-tops` 0.16.0 ships protocol 2.3.0, including `doctor`, `adopt` with managed skills, the laws catalog (`laws list` / `laws explain`), command-matching law readers with `X3` required-law honesty, ten source-backed law readers with `source_unparseable` reason codes, the 1.6.0 exemption and the 1.7.0 mutation budget. Compiling `cargo-tops` needs Rust 1.99.1.

### Install the orchestrator

The crate needs a license, a commit and, for `parser-codec`, a test with a `::` name segment starting with `property` (such as `property::roundtrip`), or the first `gate` also fails `static-lint`, `mutation` and `property`.

```bash
cargo install cargo-tops --version 0.16.0 --locked
cargo tops init --class parser-codec              # the rest runs in your crate
cargo tops check
cargo tops gate             # fails: enforce is ratchet and there is no ledger yet
cargo tops baseline --init  # records what is over the CRAP cap or under a coverage floor today
cargo tops gate
```

`--class` accepts `library-core` (the default), `parser-codec`, `no-std-embedded`, `unsafe-kernel`, `binary-cli`, `library-util`, `ffi-bridge`, or `workspace-root`. `init` reads `cargo metadata` for the package it runs in and writes that package's `crate.name`, `crate.edition` and `crate.msrv` into `rust-tops.yaml` (protocol 2.3.0, `enforce: ratchet`). It also merges the class-filtered strict lint table into `Cargo.toml`: `[lints]` for a standalone crate, `[workspace.lints]` plus `[lints] workspace = true` for a workspace root, and `[lints] workspace = true` for a member of a root that carries the table. A key the manifest already sets is never rewritten; a key below the table is reported. Comments, line endings and a byte-order mark survive, and a manifest that cannot be merged into is refused with nothing written. `msrv` is the package's `rust-version`; with none, it is the `rustc` pin in `rust-tops.lock`, and stdout says so. `hot_paths` is empty. `unsafe_policy` is `forbid`; stdout notes it when the crate's lint table does not set `unsafe_code = "forbid"`. `init` writes `rust-toolchain.toml` (`channel` = `crate.msrv`) only when no `rust-toolchain.toml` or `rust-toolchain` exists in the crate directory or any parent up to the workspace root; an existing file stays byte-identical, with `--force` too. It also writes `rust-tops.lock`, `AGENTS.md`, `RUST-TOPS.md` (the adoption record, filled from the instance), the drop-in configs, and a class workflow at `.github/workflows/rust-tops.yml`: the two-job `msrv` + `tops-gate` floor (plus the class overlays §4 requires), where `tops-gate` installs the checksummed and build-provenance-attested `cargo-tops` release binary pinned by `CARGO_TOPS_VERSION` and runs `cargo tops lock --verify` then `cargo tops gate`. The `laws` layer is written at tier 0, `runner: cargo-tops`, and disabled. `cargo tops init --laws` writes it `enabled: true`; neither form writes a law file. An instance from an earlier release that says `runner: bend` is judged by `cargo tops` like any other, and warned when the layer is enabled.

With the `laws` layer on (`init --laws`, or an instance that enables it), commit `rust-tops.lock` and `Cargo.lock` before the first `gate`: the `lock_honesty` law refuses a lock that git does not track at `HEAD`, or that differs from it.

`check` validates `rust-tops.yaml` against the instance schema and holds it to the protocol. Among other things it fails a layer whose `tier` is not the one the protocol fixes for its id ([`PROTOCOL.md`](../PROTOCOL.md) §3), a floor looser than the class profile or a disabled layer the class requires (§4), a malformed `advisory` block under `enforce: advisory`, and, when `enforce` is set, a manifest below the strict lint table (§2.3). It also resolves every `crate.hot_paths` entry to a production Rust function through `syn` (§4); a malformed, duplicate, ambiguous, missing, non-function, test-only/`#[cfg(kani)]`, symlinked, excluded or unparseable entry exits 2, as does the `gate` preflight before any gate command runs. `hot_paths: []` passes cleanly.

`gate` runs enabled layers at or below `--max-tier` (default 1). `--only <LAYER>` (repeatable, comma-separated) runs just the named layers, deduplicated in `rust-tops.yaml` order; an unknown, disabled, or above-`--max-tier` layer exits 2, and `--only crap` without `coverage` exits 2 because the native CRAP engine reads the coverage layer's `lcov.info`. `--dry-run` prints the commands and does not run them. A mapped tool missing from `PATH` fails the gate. After the layers run, `gate` judges their reports: the crate's line and region coverage and each production file against the `gates.coverage` floors, and each production function against the CRAP cap (`gates.crap.threshold`) as `enforce` says ([`PROTOCOL.md`](../PROTOCOL.md) §2.3). The `laws` layer runs last, on the reports the other layers wrote, and `cargo tops` judges it without running another command. Timing for the two-lane concurrency change is recorded in [`docs/TIMING-BASELINE.md`](TIMING-BASELINE.md). `report.json` records the optional `only` array on a partial run, marks unselected enabled layers `not-run` with detail `not selected by --only`, and records `wall_seconds` (total gate wall time, also printed as `wall: X.Xs`).

#### Doctor

`cargo tops doctor [--path P] [--base REF] [--max-tier N] [--json]` reads a repo and writes nothing, in the tree or outside it. Its version asks and `cargo metadata` run with `RUSTUP_AUTO_INSTALL=0`, so a toolchain the host lacks is reported, not installed; `lock --verify` and `lock --write` ask the same way. On rustup older than 1.28.1, which ignores `RUSTUP_AUTO_INSTALL=0`, a shared preflight runs `rustup --version` and `rustup toolchain list` before any proxy and refuses a missing effective toolchain with an upgrade or install line, so `doctor`, `adopt` and `lock` never trigger a download. It reports:

- the toolchain pin that applies, against `rustc` and `cargo` on `PATH` and against the `rustc`, `cargo`, `clippy` and `rustfmt` pins in `rust-tops.lock`. As `rustup` does, it reads a `rust-toolchain` file over a `rust-toolchain.toml` beside it, and two that disagree are a finding;
- each tool an enabled layer at or below `--max-tier` (default 1) needs, against its pin, selected as `cargo tops lock --verify --max-tier` selects; a `cargo` pin is judged whenever `rustc` is. Every other pin is listed as `info`;
- a pin that is not a version;
- the base ref (`--base`, then `gates.base_ref`, then `origin/HEAD`), and a shallow clone;
- each relative link in `AGENTS.md`, `CLAUDE.md`, `RUST-TOPS.md` and `docs/REVIEW.md` that is not there, leaves the repository, or differs from the name on disk in letter case;
- the 11 managed `.agents/skills/rust-tops-*` files when any managed skill path exists: an `ok` line when all match, or a `repo` finding (exit 1) with a fix when any is missing, drifted, symlinked, read-only or type-conflicting. A repo with no managed skills (including a `--no-skills` adoption) gets an `info` line and no finding.

The layers come from the instance in `--path` and, when `--path` is a workspace root, from every member's, taken together. Each instance is held to the nearest `rust-tops.lock`: its own, then upward to the workspace root and never above. When `cargo metadata` fails, that is a finding, and the root is the nearest manifest in the repository that declares `[workspace]`; `workspace.exclude` is not read then. When instances exist and none loads, every pin is judged. With no instance anywhere, that is a finding and no pin is judged.

| Exit | Meaning |
| --- | --- |
| 0 | no finding |
| 1 | a repo finding, a pin that is not a version among them |
| 2 | a config or usage finding: no instance, or an instance, lock, toolchain file or agent file that cannot be read |
| 3 | an environment finding: the toolchain or a needed tool is missing or at another version, or `cargo metadata` cannot list the workspace |

Where more than one applies, 2 wins over 3, and 3 over 1. Each finding has a fix line. `--json` prints one object: `schema`, `exit_code`, `findings` (`check`, `status`, `detail`, `fix`), `info` and `ok` (`check`, `detail`).

#### Laws catalog

`cargo tops laws list [--class CLASS]` prints the 53 embedded laws in `H-01`..`H-53` order, one line per law: id, name, severity (`hard` or `soft`), reader (`none`, `file`, `git`, `workflow` or `run`), and the comma-separated classes whose embedded profile `required_laws` names it (`-` when none). `--class CLASS` filters to the laws required by that class and exits 2 on an unknown class.

`cargo tops laws explain <H-NN|name>` accepts `H-24`, `h-24` or the exact snake name (`msrv_enforced`) and prints id, name, severity, reader, `required_by` classes, verdict function, every verdict case from the embedded `conformance/laws.json` table, rationale and fix. Unknown laws exit 2.

Both commands read only the embedded metadata (`laws/H-NN.toml`), profile `required_laws` and law table; they work offline with no `rust-tops.yaml`, git repository, network or Lean installation. The metadata files own `id`, `name`, `severity`, `reader`, `rationale` and `fix`; class membership lives only in `profiles/*.yaml` `required_laws`, so `required_by` is derived at run time.

#### Migrate 1.x instances

`cargo tops migrate [--path DIR] [--plan | --dry-run | --check]` rewrites `1.x` `rust-tops.yaml` instances to canonical Protocol 2.3.0 YAML. At a Cargo workspace root (`cargo metadata --no-deps` succeeds and `workspace_root` is `DIR`) it migrates the root `rust-tops.yaml` and every workspace member's `rust-tops.yaml` (sorted, deduped); at any other directory it migrates only `DIR/rust-tops.yaml`. `--plan`, `--dry-run`, and `--check` are mutually exclusive and write nothing.

The deterministic transforms bump `protocol.version` from `1.x` to `2.3.0`; rewrite `protocol.spec_uri` only when it matches `.../blob/v*/PROTOCOL.md` to the current kit tag, preserving custom or relative URIs and `protocol.adopted`; default an omitted `enforce` to `ratchet` while keeping an existing `hard`/`ratchet`/`advisory`; map legacy `gates.crap` thresholds in order `threshold_agent`, `threshold_production`, `threshold_human` (warning when it takes `threshold_human` or sees conflicting legacy values) to `gates.crap.threshold` and drop the legacy keys plus `fail_on` and `tool`; move `gates.crap.baseline` to top-level `baseline` when absent (keeping top-level with a warning on duplicate); and drop `goals`, `layers[].runner`, and generated `gates.lint.{library_only, avoid_breaking_exported_api}`. Custom floors, `patch_line_min_pct`, `hot_paths`, exemptions, `advisory`, `baseline`, layer settings, and `performance.release_profile` are preserved.

Every transformed document is validated against the current schema before any write; valid `2.0.0` instances are left unchanged as clean no-ops, including under `--check`. An unknown key aborts the entire run naming `file: /pointer` and writes zero files. Symlinks and directory targets are refused. Changed files are written atomically with their permission bits preserved; already-current 2.x files stay byte-for-byte untouched. UTF-8 BOM and CRLF input is parsed and emitted as canonical LF YAML; a second migration is a byte-for-byte no-op.

`--plan` prints planned transforms and warnings per file, `--dry-run` prints a unified diff per changed file (or `unchanged`), and `--check` exits `0` only when every discovered instance is already valid `2.0.0`, `2.1.0`, `2.2.0`, or `2.3.0`.

| Exit | Meaning |
| --- | --- |
| 0 | all instances migrated or already current; `--plan`/`--dry-run`/`--check` with nothing to migrate |
| 1 | `--plan`/`--dry-run` on an unmigratable instance (schema or unknown key); `--check` when an instance needs migration (named on stdout) |
| 2 | usage, missing directory or instance, IO/parse error, symlink/directory target, or schema/unknown-key error under `--check` or write mode; nothing is written |

#### Adopt a workspace

`cargo tops adopt` takes a Cargo workspace to one `rust-tops.yaml` per member, with the shared files written once at the root. Run it at the workspace root of a git repository. It takes two steps, because the `lock_honesty` law refuses a lock that git does not track at `HEAD`, and `adopt` never commits.

```bash
cargo tops adopt --yes --owner <who>   # writes, lists the files and stops: exit 1
git add -- <those files> && git commit -m "Adopt Rust-TOPS"   # adopt prints this line
cargo tops adopt --resume              # gate, baseline --init, gate
```

The first step:

1. Guesses a class for each member and prints the reason. The first rule that holds wins: `no_std` is `no-std-embedded`; a `cdylib` or `staticlib` is `ffi-bridge`; an `unsafe` block where `unsafe_code` is not `forbid` is `unsafe-kernel`; only binaries is `binary-cli`; anything else is `library-core`. `parser-codec` and `library-util` are never guessed. `--class <package>=<class>` replaces a guess.
2. Lists the workspace's tests with `cargo nextest list`, which builds them. A gate credits `property` and `acceptance` from a matching test anywhere in the workspace ([`PROTOCOL.md`](../PROTOCOL.md) §9.5), so only a layer with no such test needs anything. For each member it then writes `gates.<layer>.test_filter` when one prefix matches exactly the member's tests of that kind (those in `proptest!` or `quickcheck!` blocks; those in `tests/` files that run its binary) and at least one listed test, and a dated exemption otherwise. A filter is read against the whole workspace's tests, because the gate credits a layer from a matching passed test in any member (§9.5): that is why a member whose own tests have no such name can need none, and why the filter is still written for the one whose tests are the only ones that do. An exemption needs `--owner`, and expires on `--expires`, by default 90 days on. Both are printed before anything is asked.
3. Asks for confirmation at a terminal. Without one it needs `--yes`, or `--class` for every member.
4. Writes one instance per member, with `enforce: ratchet`, the `laws` layer and every tier 0 and tier 1 layer on; at the root `rust-tops.lock`, `RUST-TOPS.md`, `AGENTS.md`, `deny.toml`, `clippy.toml`, `.config/nextest.toml`, `.cargo/mutants.toml`, `.cargo-crap.toml`, a workflow, and `rust-toolchain.toml` when none applies; and the strict lint rows in the manifests. By default it also mounts the 11 managed `.agents/skills/rust-tops-{adopt,gate,port,review,style}` files at the root (same bytes as `init --skills`, with protocol links pinned to this cargo-tops version): missing files are written, drifted files are refreshed without `--force`, and unchanged files are skipped. Non-`rust-tops-*` skills under `.agents/skills/` and the `.claude`, `.cursor` and `.grok` roots stay untouched. Any symlink at `.agents`, `.agents/skills`, a managed skill directory or file, or any file-vs-directory or read-only conflict refuses the whole adoption before any file lands. `--no-skills` skips this mount and conflicts with `--resume`. A single-member adoption writes the two-job `msrv` + `tops-gate` floor; a workspace with two or more members writes `msrv`, a `tops-gate-member` matrix over the sorted member paths (`fail-fast: false`, `--path "${{ matrix.member }}"`, installing the attested `cargo-tops` release binary), a `tops-gate` fan-in aggregator (`needs: [tops-gate-member]`, `if: always()`, failing unless the matrix succeeded) that keeps the single required check name, and any class overlays the members require (deduplicated). A root file that is already there is kept and named, except `.github/workflows/rust-tops.yml`: like an instance it stops `adopt`. The `rust-toolchain.toml` it writes names one exact toolchain, and `adopt` checks it, builds the tests under it, locks it and writes it. A `rust-version` of `1.89` means `1.89.0`, the first release that satisfies it; `1.99.1` stays `1.99.1`. `rustup` keeps `1.89`, `1.89.0` and `1.89.1` as separate toolchains, so one installed under another name does not count. The file lists `clippy`, `rustfmt` and `llvm-tools-preview`, which the layers run. One that is already there is kept and named, and the tests are built under it.

The lock keeps the kit's tool pins, the versions the configs `adopt` writes are for, and pins `rustc`, `clippy` and `rustfmt` to the toolchain that applies. Before anything is built or written, each tool an enabled layer needs is checked against its pin, with `rustup` installs off. On rustup older than 1.28.1, which ignores `RUSTUP_AUTO_INSTALL=0`, a shared preflight runs `rustup --version` and `rustup toolchain list` before any proxy and refuses a missing effective toolchain with an upgrade or install line, so no download starts; `adopt` and `--plan` report the missing toolchain without invoking a proxy. A toolchain that is not installed under that exact name stops `adopt` with exit 3, before any build, and the line it prints (`rustup toolchain install 1.89.0 --component clippy,rustfmt,llvm-tools-preview`) installs exactly that one, so the next run passes. `adopt` never installs a toolchain itself: every process it starts before the files are written, `--plan` included, runs with `rustup`'s installs off. A `rust-toolchain.toml` that is already there and names a toolchain the host lacks gets the same exit 3 and install line, before any `cargo` runs; `rustup` would otherwise install it for the file. A tool that is missing or at another version, newer included, also stops `adopt` with exit 3, naming the tool, the version needed and the command that installs it (`cargo install --locked <tool>@<version>`). So does a toolchain component the layers run that the toolchain lacks: `llvm-tools-preview` for coverage, `clippy` and `rustfmt`, with `rustup component add <component> --toolchain <toolchain>`. Left to itself, `cargo llvm-cov` stops to ask before it installs `llvm-tools-preview`.

`--resume` needs every instance, `rust-tops.lock` and `RUST-TOPS.md` tracked at `HEAD` and unchanged, and no baseline yet. It reads them as they are. For each member it runs the gate, `baseline --init` and the gate again. The first gate may fail only on what the ledger records (`static-lint`, `coverage`, `crap`); any other failure stops the run, keeps the files and leaves no ledger. When every gate is green it prints what each member is held to: layers, ledger counts and exemptions. Commit the ledgers it wrote.

On a quiet host the second gate can measure slightly differently, so `--resume` settles a second gate that failed only on coverage or CRAP: it keeps the lower coverage and the higher CRAP of the two gates, prints every metric that moved, and runs one confirmation gate, and a second failure leaves no baseline.

| Exit | Meaning |
| --- | --- |
| 0 | `--resume` with every gate green, or `--plan` |
| 1 | written and waiting to be committed; or, under `--resume`, a gate failed and no baseline is left |
| 2 | a usage or config error, an instance or the rust-tops workflow already there without `--force`, unconfirmed classes, a missing `--owner` or an unmet `--resume` condition (nothing was written); or, under `--resume`, a gate's config is invalid and no baseline is left |
| 3 | a tool or toolchain component the adoption needs is missing or at another version (nothing was written); or, under `--resume`, a gate's environment is wrong and no baseline is left |

`--plan` prints the files it would write and the commands it would run, including `would write` or `would refresh` for each managed skill file, or `would not mount .agents/skills/rust-tops-* (--no-skills)`. It builds nothing and writes nothing, so which members would get a `test_filter` or an exemption is not verified. It does name the tools and components that are missing or at another version. An instance or `.github/workflows/rust-tops.yml` that is already there stops `adopt` with exit 2 and nothing written; `--force` replaces them. The handover `git add` line includes every written skill path.

Because the build comes before the confirmation, it fills the target directory and can create `Cargo.lock`. A run that then stops without writing removes a `Cargo.lock` it created and never touches one that was there. Interrupting it (Ctrl-C) during the build or at the question skips that cleanup, so the new `Cargo.lock` stays.

#### A test layer you cannot meet yet

In an instance that declares `protocol.version: "1.6.0"` or later, as `init` and `adopt` write, a live `property` or `acceptance` exemption excuses a crate a matching test it does not have:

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

- `cargo tops baseline --init` writes the first ledger from the last gate run. The tests must have passed; a function over the cap or a missed coverage floor does not stop it. A partial `cargo tops gate --only` report is refused (exit 1); run a full `cargo tops gate` without `--only` first.
- `cargo tops baseline` refreshes it after a passing full gate, and likewise refuses a partial `--only` report (exit 1). It lowers or removes function entries and raises or removes coverage entries, and refuses new or worse debt.
- `cargo tops baseline --check` refuses debt that grew without a `regressions` record. In a pull request run `cargo tops baseline --check --base origin/main`.

The ledger also holds two count sections. `lints` counts clippy diagnostics by file and lint code, such as `src/parse.rs::clippy::unwrap_used` or `src/main.rs::dead_code`; `suppressions` counts the crate's own `#[allow]`/`#[expect]` attributes by lint, its `#[mutants::skip]`, and the strings in `.cargo-crap.toml`'s `exclude` array. Both are written by `gate` under `ratchet`, and by a live `advisory` once a ledger exists. An absent section means the ratchet is not adopted for it and the gate says so; `{}` means zero debt, and any count then fails. Each key is a path as git lists it plus the lint or suppression form, byte for byte: a `./` prefix or a line marker matches nothing.

Adopt the ratchet on an existing crate:

1. `cargo tops init` merges the class-filtered lint table into your manifest (or your workspace root's `[workspace.lints]`), and writes `enforce: ratchet`.
2. `cargo tops gate` fails: there is no ledger yet.
3. `cargo tops baseline --init` records the functions over the cap, the coverage below its floors, and the `lints` and `suppressions` counts the same run measured.
4. `cargo tops gate` passes. Commit `rust-tops-baseline.json` with the change.
5. In pull requests, run `cargo tops baseline --check --base origin/main` on a branch up to date with the target.

A rise is refused, not absorbed: the gate applies the counts in the ledger and fails on a count above its entry or a key with no entry. A justified rise is written by hand, as the new count plus a `regressions` record naming `kind` (`lints` or `suppressions`), `key`, `from`, `to`, a `reason`, an `owner` and a `date`. `--check` accepts exactly that record and refuses two identical ones. Deleting a section the compared ledger adopted fails; adopting one it lacks is accepted and printed.

The rules are [`PROTOCOL.md`](../PROTOCOL.md) §2.3, §7.5, §16.1, §16.2 and §16.3.

#### The lint floor

Every instance that sets `enforce` is held to the lint table `init` merges ([`PROTOCOL.md`](../PROTOCOL.md) §2.3, §5.7). `cargo tops check` and `cargo tops gate` fail when a lint the table sets to `warn` or `deny` is missing from the manifest, set to `allow`, lowered by a group (clippy or rustc) the pinned toolchain lists below that row, or lowered by rustflags anywhere: `RUSTFLAGS`, the `CARGO_*RUSTFLAGS` variables, or a `rustflags` key in either `.cargo/config` name in `CARGO_HOME` (or `$HOME/.cargo`) and in every ancestor directory of the crate from the filesystem root down. A `--cap-lints` below a row's level lowers it: `warn` caps a `deny` row. A row the table sets to `allow` is an opt-out; `forbid` satisfies a `deny` row, and a lint or group name matches with `-` and `_` as one character, in the manifest and in rustflags alike. The floor is fail-closed, so a group lowering at any priority fails and a later raising token does not cancel an earlier lowering.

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

Run these in your crate, with `kit` naming a checkout of the [`v0.16.0`](https://github.com/Hedronite/rust-tops/tree/v0.16.0) tag:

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

The example instance is a `parser-codec` sketch: edition 2024, MSRV 1.88. Replace `crate.name`, `crate.class`, `crate.edition`, `crate.msrv`, coverage floors, `exemptions`, and `hot_paths`. Its sample hot paths resolve in [`examples/parser-codec`](../examples/parser-codec): `src/varint.rs::encode_varint`, `src/varint.rs::decode_varint`, and `src/lib.rs::decode_frame`. Turn off a layer you have no tests for yet, such as `acceptance`.

Copying does not do what `init` does for you:

- Merge [`config/lints/tops-strict.toml`](../config/lints/tops-strict.toml) into the lint tables of your `Cargo.toml`. The example sets `enforce`, so `cargo tops check` fails without those rows.
- Write a `rust-toolchain.toml` whose `channel` is your `crate.msrv`. The workflow reads it.
- In the workflow, replace `{SYSDEPS}` in `msrv` and `tops-gate`, keep `CARGO_TOPS_VERSION` equal to the `cargo-tops` release your gate runs, and add the jobs your class requires from [`config/drop-in/jobs/`](../config/drop-in/jobs/). The copied workflow is the two-job floor (`msrv` + `tops-gate`, which installs the attested release binary pinned by `CARGO_TOPS_VERSION`). See [`POLICIES.md`](../POLICIES.md).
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

`overlays.default` exposes `cargo-tops` and `rust-tops-laws`. Flake systems are `aarch64-darwin`, `aarch64-linux`, and `x86_64-linux`, all following `nixos-unstable`. Intel macOS (`x86_64-darwin`) is not supported: nixpkgs 26.11 dropped it. `devShells.default` includes all 10 `rust-tops.lock` tools at exact pinned versions: `cargo-tops`, `rustc`, `clippy`, `rustfmt` (`1.99.1`), `cargo-llvm-cov` (`0.9.1`), and `cargo-mutants` (`27.1.0`) from `nixpkgs`, plus `cargo` (`1.99.1`, official `gnu` tarball with `autoPatchelfHook` on Linux because upstream `musl` `cargo` is dynamically linked), `cargo-nextest` (`0.9.145`), `cargo-deny` (`0.18.9`), and `nushell` (`0.108.0`, static `musl` on Linux) pinned via `nix/lock-tools.nix` (real SRI hashes, zero new flake inputs). Enter it with `nix develop --no-update-lock-file --no-accept-flake-config`.

`rust-tops-laws` holds `laws.json` and `NAMES`.

```bash
nix flake check
```

`nix flake check` builds the host system's checks, which include both packages, `law-catalog-names` (fails when `laws.json` and `NAMES` disagree), and `devshell-lock-verify` (runs `cargo-tops lock --verify --max-tier 1` and checks exact `cargo`/`cargo-nextest`/`cargo-deny`/`nu` versions inside the sandbox). `.github/workflows/nix-tops.yml` runs `nix flake check --no-update-lock-file --no-accept-flake-config --system x86_64-linux` alongside both `nixtops gate --max-tier 1` jobs (CppNix sandbox and Determinate Nix); none is a required check.

## Agent skills detail

`cargo tops init --skills` writes a portable skill layout. The canonical copy is `.agents/skills/<name>/`. Codex and omp read that path. Cursor's native directory is `.cursor/skills/<name>/`; its docs also list `.agents/skills/` and `.claude/skills/`. `.claude/skills/<name>/`, `.cursor/skills/<name>/`, and `.grok/skills/<name>/` are ordinary-file copies of the same bytes. The layout uses regular files. `cargo test --workspace` fails if any copy differs or is a symlink. `CLAUDE.md` is one line, `@AGENTS.md`, so Claude Code imports the harness. `AGENTS.md` stays the instruction file. Default `cargo tops init` does not write those files.

`cargo tops adopt` writes the 11 managed files under `.agents/skills/rust-tops-{adopt,gate,port,review,style}` by default, refreshing drifted bytes and skipping unchanged ones without touching non-`rust-tops-*` skills or the other harness roots; `--no-skills` skips the mount and conflicts with `--resume`.

The skills are five: `rust-tops-adopt`, `rust-tops-gate`, `rust-tops-review`, `rust-tops-style` and `rust-tops-port`. One rule catalog, `rules.toml`, sits beside `rust-tops-style` and is read by the style, review and port skills. Each rule has an ID and a kind. A `lint` rule is decided by clippy, a `probe` rule by a Nushell check, and a `judgment` rule by the agent. `rust-tops-style check` runs the first two and prints the findings with the catalog's fix text. `rust-tops-review style` runs the style check on the changed lines of a review range, and `rust-tops-review answers` checks that every judgment rule was answered. `rust-tops-port` lists the tests of the code being ported and verifies that each has a passing Rust counterpart. The catalog and the skills distill BeautifulRust v1.5.0, rewritten and credited in [`NOTICE`](../NOTICE).

`rust-tops-style check` has two modes:

- **Writer mode**, `check --base <ref>`, is for a draft. It compares the working tree with `<ref>`, so staged and unstaged lines and untracked `.rs` files count, and keeps only findings on changed lines. `--committed-only` takes `<ref>...HEAD` instead; it needs a clean tree and refuses when a tracked file has uncommitted changes. Clippy restriction lints run only where the crate turns them on. `PANIC-1` and `PANIC-2` are not reported for `tests/`, `*_test.rs` or `#[cfg(test)]` code. The judgment list holds only the rules the changed non-test lines give a reason to ask.
- **Audit mode**, no `--base` or `--audit`, checks the whole tree with every catalog lint and every judgment rule.

In both modes the probes skip `vendor/`, as they skip `target/`, `.git/` and `node_modules/`.

`rust-tops-review style` takes a range, by default `origin/main...HEAD` plus the working tree, and `--committed-only` refuses a dirty tracked tree there too. It does not apply the writer profile: it forces the restriction lints, reports `PANIC-1` and `PANIC-2` in test code, and lists every judgment rule.

Nushell 0.108.0 is a required, deliberate dependency of these skills. Their scripts do the file, JSON, TOML and diff work with Nushell builtins, so the output is the same bytes on every run. The version is `[tools] nushell` in `rust-tops.lock`. `rust-tops-style` and `rust-tops-review` accept that version or a newer one of the same major (found >= required), and refuse an older or other-major Nushell. `rust-tops-port` requires the locked minor. A refusal says `nu <lock> required, found <version>`. `rust-tops-adopt` and `rust-tops-gate` do not check the version. Install it with `cargo install nu --locked --version 0.108.0`, or download the 0.108.0 archive for your platform from the [Nushell releases](https://github.com/nushell/nushell/releases/tag/0.108.0); this repository's workflow fetches that archive and checks its sha256. `cargo tops init --skills` prints a line naming this requirement. Without `nu` on PATH a skill has no JSON to read.
