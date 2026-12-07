# Rust-TOPS adoption record

This repository is the source of the Rust-TOPS protocol and of `cargo-tops`,
and it adopts the protocol for its own code
([Hedronite/rust-tops](https://github.com/Hedronite/rust-tops), PROTOCOL.md §14.4).

| Item | Value |
| --- | --- |
| Protocol version | `1.6.0` |
| Spec | [`PROTOCOL.md`](PROTOCOL.md) in this tree |
| cargo-tops | built from this checkout (`cargo install --path crates/cargo-tops --locked`), package 0.7.0 |
| Enforcement | `enforce: ratchet` (PROTOCOL.md §2.3) |

## Crates and thresholds

One row per `rust-tops.yaml`. The numbers are that file's `gates`.

| Crate | Class | Instance | Line % | Region % | Per-file line % | CRAP agent | CRAP human |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `cargo-tops` | `binary-cli` | [`rust-tops.yaml`](rust-tops.yaml) | 80 | 75 | 90 | 6 | 4 |

The instance sits at the workspace root and names `cargo-tops`, so the
floors and the CRAP rules judge `crates/cargo-tops/` only. `xtask` and the
two `examples/` fixtures are outside that crate.

## Run the gate locally

```sh
cargo install --path crates/cargo-tops --locked
cargo tops doctor
cargo tops check
cargo tops gate --max-tier 1
cargo tops baseline --check --base origin/main
```

CI runs the same gate in the `tops-gate` job. It is one of six required
checks of the 17 a pull request runs ([`POLICIES.md`](POLICIES.md)).

`doctor` reads the toolchain, the tool pins, the base ref and the agent-file
links, and writes nothing. Here it lists `cargo-fuzz`, `kani-verifier` and
`nushell` as info: no layer at tier 1 needs them.

The tree implements protocol 1.6.0; the instance above declares 1.5.0, which
1.6.0 loads unchanged.

## Adopting another workspace

`cargo tops adopt` is for a workspace with no instance. Here it exits 2 and
writes nothing, because instances exist. Elsewhere it takes two steps: it
writes and stops, you commit what it lists, and `cargo tops adopt --resume`
gates each member, writes its baseline and gates again. `--plan` builds
nothing, so it does not verify which members would get a `test_filter` or an
exemption. Interrupted during its test build or at its question, it can leave
a new `Cargo.lock` behind. The [README](README.md#adopt-a-workspace) has the
rest.

## The laws

This instance has the `laws` layer on, with `runner: cargo-tops`. `cargo tops`
judges it from the table that [`spec/Laws.lean`](spec/Laws.lean) writes to
[`conformance/laws.json`](conformance/laws.json); the gate runs no Lean for it.
The `lean-spec` check holds the spec and what it writes, and `law-diff` holds
the table against a pull request's base ([`laws/README.md`](laws/README.md)).
Neither of the two is required by branch protection.

## CRAP baseline

Debt ledger: [`rust-tops-baseline.json`](rust-tops-baseline.json), Baseline v2
(PROTOCOL.md §16.1), tracked. It lists only the functions of `cargo-tops` that
are over the cap. Under `ratchet` a listed function may score up to its entry
plus 0.01 (a rise that small is noise), every other function is held to the cap,
and a missing ledger fails the gate.

The same ledger can hold coverage below a floor, in a `coverage` object
(PROTOCOL.md §7.5); a listed percent may fall by no more than 0.01. This crate
meets its floors, so its ledger has no `coverage` object.

After a passing gate, run `cargo tops baseline` and commit the result with the
change that moved the numbers. The refresh lowers or removes function entries,
raises or removes coverage entries, and never adds one.

In a pull request, run `cargo tops baseline --check --base origin/main` on a
branch that is up to date with `main`. No CI job runs this check yet. Debt that
has to grow is written by hand, with a `regressions` record (PROTOCOL.md §16.2),
and reviewed like any other change to the gate.

## The lint ratchet

The same ledger holds the two count sections (PROTOCOL.md §16.1, §16.3): `lints`, the clippy diagnostics by file and lint code, and `suppressions`, this crate's own `#[allow]`/`#[expect]` attributes by lint, its `#[mutants::skip]`, and the `exclude` entries of [`.cargo-crap.toml`](.cargo-crap.toml). At this commit the crate is clean under `--cap-lints warn`, so `lints` is `{}`; `suppressions` records 90 `expect`, 6 `allow` and 1 `exclude` entry, each at the count the census found.

The gate counts both under `ratchet` and fails on a count above its entry or a key with no entry. Only the refresh lowers or removes a count, and only after a passing gate; a justified rise needs a `regressions` record with `kind` `lints` or `suppressions`. `cargo tops baseline --check --base origin/main` holds the whole ledger to its canonical bytes: two-space pretty JSON, LF, sorted keys one per line, one trailing newline, no zero count.

## The lint floor

Every instance that sets `enforce` is held to the class-filtered strict table (PROTOCOL.md §2.3, §5.7). This crate is a `binary-cli`, so the `[lib]`-only rows are not required, and the workspace [`Cargo.toml`](Cargo.toml) `[workspace.lints]` tables are what the floor reads. They carry every row the application class needs, `unwrap_used` and `indexing_slicing` among them, at or above the table's level. `cargo tops check` runs the same floor before any test.

A row is exempted, never lowered: a live `static-lint` record with `path: "**"` and the lint's own name in `symbol` (PROTOCOL.md §19). None is in force here.

## Exemptions in force

| Path | Symbol | Layer | Reason | Owner | Expires |
| --- | --- | --- | --- | --- | --- |

None. A lint row would be exempted with `layer: static-lint`, `path: "**"` and the lint's name in `symbol`; this crate exempts no row of the strict table.

## Known deviations

- The agent threshold is 6, tighter than the `binary-cli` class default of 8.
- `src/parse_oracle.rs` is a `#[cfg(test)]` module. `cargo llvm-cov` and
  `cargo crap` cannot tell, so it is judged as production.
