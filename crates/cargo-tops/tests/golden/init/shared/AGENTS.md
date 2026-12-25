# Agent standing orders (Rust-TOPS 2.1.0)

Goal: correct, dense, fast Rust.
Production: fewest necessary lines that preserve named invariants and measured performance.
Tests: as many as the contract needs. Never write tests by reading the implementation.

Protocol 2.1.0. The text is [`PROTOCOL.md`](https://github.com/Hedronite/rust-tops/blob/v0.14.0/PROTOCOL.md). This file is the harness. [`RUST-TOPS.md`](RUST-TOPS.md) records what this repo adopted.
The `laws` layer is optional. An instance with no `laws` layer still validates, and `gate` judges no law for it.

## Do this

1. Read the module rustdoc / `rust-tops.yaml` contract first.
2. Write or update the oracle (table, property, acceptance) from that contract.
3. Implement in the smallest production shape that satisfies it.
4. `cargo tops check`, then `cargo tops gate`. Stop when the gate is green.

BeautifulRust is the style companion. The `rust-tops-style`, `rust-tops-review` and `rust-tops-port` skills distill its `rust-best-practices`, `rust-review` and `rust-port` at v1.5.0 (40db61c6fee84bd121cf288755f0e2f22a50e995) into one rule catalog, rewritten in our own words and credited in `NOTICE` (MIT). `rust-tops-review` also runs the style pass on the changed lines and checks that every judgment rule was answered. The gate review stays this protocol.

`cargo tops init --class <class>` adopts the kit. It writes `rust-toolchain.toml` with `channel` set from `crate.msrv`, unless a toolchain file already applies to the crate. It writes the `laws` layer disabled, and `cargo tops init --laws` writes it enabled. Neither writes a law file: the laws are built into `cargo tops`. `cargo tops init --skills` also writes the agent skills, a one-line `CLAUDE.md` that imports this file, and [`docs/REVIEW.md`](https://github.com/Hedronite/rust-tops/blob/v0.14.0/docs/REVIEW.md).

`cargo tops doctor` reports the toolchain, tool pins, base ref and agent-file links, and writes nothing. Run it before the first gate, and when a gate stops on the environment (exit 3). It judges the tools the layers up to `--max-tier` (default 1) need, lists the other pins as info, and gives each finding a fix line. A workspace member with no `rust-tops.lock` of its own is held to the nearest one up to the workspace root. A toolchain the host lacks is reported, not installed. It exits 0, 1 (repo), 2 (config or usage) or 3 (environment); `--json` prints the same report as one object.

`cargo tops adopt` adopts a whole Cargo workspace in two steps. It writes one instance per member and the shared files, and stops with exit 1; you commit what it lists; `cargo tops adopt --resume` gates each member, writes its baseline and gates again. It never commits. `--plan` builds nothing and writes nothing, so it does not verify which members would get a `test_filter` or an exemption. Interrupted (Ctrl-C) during its test build or at its question, it can leave a new `Cargo.lock` behind. After `init --laws`, too, commit `rust-tops.lock` and `Cargo.lock` before the first gate: the `lock_honesty` law refuses a lock that git does not track at `HEAD`, or that differs from it.

In an instance that declares protocol 1.6.0 or later, a live `property`, `acceptance`, `snapshot` or `compile-fail` exemption (whole crate, with an owner and a date) excuses a matching test that is not there. The layer reports `exempt`, which is evidence of nothing. Write the test and drop the record before it expires.

`cargo tops gate` runs the mapped layers, then `laws` when that layer is enabled. `cargo tops` judges the laws itself: any `Refuse` fails the `laws` layer, and every refusal is named. `Ack` never fails it. `not-evaluated` is never a pass. Read `rust-tops/report.json` under the Cargo target directory (`$CARGO_TARGET_DIR` when set, otherwise `cargo metadata`'s `target_directory`). Ignore a file from an earlier run.

The commands the gate runs, when those layers are enabled:

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check
cargo nextest run --workspace --all-features --profile ci
cargo test --doc --workspace --all-features
mkdir -p target/rust-tops
cargo llvm-cov nextest --workspace --all-features --lcov --output-path target/rust-tops/lcov.info
test -s target/rust-tops/lcov.info
cargo llvm-cov report --json --summary-only --output-path target/rust-tops/coverage.json
cargo mutants --test-tool nextest --in-diff <diff>
```

After those commands the gate judges the reports itself. It fails when this crate's line or region coverage, or any of its production files, is under a floor in `rust-tops.yaml`. The `crap` layer runs cargo-tops' native `syn` engine in-process over the same run's `lcov.info` and writes `crap.json`; it enforces `enforce` (`hard` | `ratchet` | `advisory`; §2.3) against the Baseline v2 ledger (`rust-tops-baseline.json`, §16.1): unlisted functions are held to `gates.crap.threshold` and listed ones may not rise. `cargo tops baseline --init` creates it, `cargo tops baseline` refreshes it after a pass, and `cargo tops baseline --check` refuses unrecorded rises.

Do not set `RUSTFLAGS=-D warnings`. Do not pass `--fail-under-lines` unless the instance class floor says so and the LCOV is already nonempty. `cargo tops gate` does not pass it.

## Gates

- New production functions: CRAP ≤ `gates.crap.threshold` (class caps 6, or 8 for binaries and FFI). A function in the baseline may not rise above the threshold, and one already above it may not rise at all.
- Coverage: class minimum in `rust-tops.yaml` (parsers: 95% line / 90% region).
- Mutation on the diff: 0 unexplained survivors. Never `--baseline skip`.
- Every claimed invariant has a `proptest` (or Kani proof).
- Every untrusted byte boundary has a fuzz target.
- Every `unsafe` block has a safety comment and a Miri test.
- Hot paths listed in `rust-tops.yaml` do not pick up an unexplained Callgrind Ir regression.
- Declared MSRV equals the locked graph's max rustc, including target-gated deps.
- FFI / C-ABI features: install sysdeps in every job that builds `--all-features`.
- Record-only jobs still fail on empty artifacts (`test -s` is its own step).

## Module structure

- Put a new responsibility in a module named for that responsibility. Do not append it to the file that is already open.
- One `mod` per file, in one layout, so a path finds the item.
- `pub use` only for a deliberate facade (`lib.rs`, `prelude`) or a dependency type in the public API. After a move, fix the call sites. Do not re-export to silence the compiler.
- `#[path]` only for a `cfg`-selected platform module. `include!` only for generated code under `OUT_DIR`. Otherwise a normal `mod`. `include_str!` and `include_bytes!` are for data; keep those files small.
- Explicit imports in production code. `use super::*` inside `#[cfg(test)]` is fine.
- When a file or function no longer fits one sentence, split it on a named seam. Never split only to quiet a metric.

One restriction or pedantic lint may be enabled by name. `clippy::pedantic` and `clippy::restriction` as a group stay off. A threshold in `clippy.toml` does nothing until that lint is enabled.

## Review

The reviewer is a fresh agent that did not write the diff. Write the inputs before reading the implementation, run them, and review every fix commit again. High-risk changes (business rules, thresholds, scoring, pricing, or a validation gate) get a second reviewer on a different model. The full gate is [`docs/REVIEW.md`](https://github.com/Hedronite/rust-tops/blob/v0.14.0/docs/REVIEW.md). This does not change CRAP, coverage, or mutation gates.

## Forbidden

- Generating tests from the current function body.
- Splitting a function only to lower CRAP (`scar_guard`). No `*_part_2`.
- Inventing a parallel spec type when the interned domain type already exists.
- `#[mutants::skip]` without an equivalent-mutant reason.
- New trait / builder / middleware with a single impl.
- `.clone()` or `format!` on a listed hot path without a why-comment.
- `unwrap` / `expect` on library success paths except programmer-invariant bugs.
- Enabling `clippy::pedantic` or `clippy::restriction` as a group.
- Adding a dependency that does not delete production lines or buy measured safety/perf.
- Masking clippy with stacked `allow` / job-level `RUSTFLAGS` so a real lint never fires.
- Dropping a class-required CI job to look greener on a headerless runner.
- Turning the `laws` layer off to get a green gate.
- Counting `not-evaluated` as a pass.

## If a gate fails

- Coverage hole → add a test for the specified missing branch, not a tautology.
- High CRAP → reduce real branching or cover the risky arm. Do not extract `foo_part_2`.
- An exhaustive dispatch `match` (one arm per enum variant, no guards, each arm one call or expression) over the threshold → a `layer: crap` exemption with a reason and an expiry, not a split (PROTOCOL.md §2.2).
- Never refresh the CRAP baseline to let a score rise.
- Surviving mutant → assert the behavior the mutant broke.
- Perf miss → profile, then algorithm / alloc / layout. `unsafe` is last and Miri-clean.
- Empty LCOV / CRAP JSON → the recorder never ran; fix the kit, do not skip.
- Spawned-bin ENOENT under llvm-cov → honor CARGO_BIN_EXE_* / $CARGO_TARGET_DIR / one-level `target/` scan.
- A law's `Refuse` → read that law in rust-tops/report.json and fix the fact it read. `rust-tops/cases.json`, beside it, lists what each checked law read.
- `not-evaluated` → the law was not checked. It is not a pass. Read `reason` in `report.json`. If the runner has no fact for that law, leave it. Do not encode it as `Allow`.
- Tool missing → install it. `cargo-tops` does not vendor engines. A missing tool is a fail, not a skip.

See [`POLICIES.md`](https://github.com/Hedronite/rust-tops/blob/v0.14.0/POLICIES.md) for the CI floor. A `Refuse` from an enabled `laws` layer fails the layer, and so the gate unless `enforce` says otherwise ([`PROTOCOL.md`](https://github.com/Hedronite/rust-tops/blob/v0.14.0/PROTOCOL.md) §2.3, §3.1, §22).
