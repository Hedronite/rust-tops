# Rust-TOPS adoption record

This repository is the source of the Rust-TOPS protocol and of `cargo-tops`,
and it adopts the protocol for its own code
([Hedronite/rust-tops](https://github.com/Hedronite/rust-tops), PROTOCOL.md §14.4).

| Item | Value |
| --- | --- |
| Protocol version | `1.10.0` |
| Spec | [`PROTOCOL.md`](PROTOCOL.md) in this tree |
| cargo-tops | built from this checkout (`cargo install --path crates/cargo-tops --locked`), package 0.11.0 |
| Enforcement | `enforce: hard` (PROTOCOL.md §2.3) |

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
```

CI runs the same gate in the `tops-gate` job. It is one of six required
checks of the 17 a pull request runs ([`POLICIES.md`](POLICIES.md)).

`doctor` reads the toolchain, the tool pins, the base ref and the agent-file
links, and writes nothing. Here it lists `cargo-fuzz`, `kani-verifier` and
`nushell` as info: no layer at tier 1 needs them.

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

## Enforcement: hard, no debt ledger

The kit runs under `enforce: hard` (PROTOCOL.md §2.3) with no debt ledger:
`rust-tops-baseline.json` is removed. Every non-exempt production function is
held directly to CRAP `<= 6`, and every coverage floor in `rust-tops.yaml`
binds directly. `static-lint` runs
`cargo clippy --workspace --all-targets --all-features -- -D warnings` against
the `tops-strict` lint floor.

## The lint floor

Every instance that sets `enforce` is held to the class-filtered strict table (PROTOCOL.md §2.3, §5.7). This crate is a `binary-cli`, so the `[lib]`-only rows are not required, and the workspace [`Cargo.toml`](Cargo.toml) `[workspace.lints]` tables are what the floor reads. They carry every row the application class needs, `unwrap_used` and `indexing_slicing` among them, at or above the table's level. `cargo tops check` runs the same floor before any test.

A row is exempted, never lowered: a live `static-lint` record with `path: "**"` and the lint's own name in `symbol` (PROTOCOL.md §19). No static-lint row is exempted here.

## Exemptions in force

| Path | Symbol | Layer | Reason | Owner | Expires |
| --- | --- | --- | --- | --- | --- |
| `src/main.rs` | `run_project` | `crap` | exhaustive CLI dispatch: one arm per subcommand, each arm one call or expression (PROTOCOL.md §2.2) | `protocol` | `2027-06-01` |

The row above is the only live CRAP exemption. No row of the strict lint table
is exempted; a lint row would be exempted with `layer: static-lint`,
`path: "**"` and the lint's name in `symbol`.

## Known deviations

- The agent threshold is 6, tighter than the `binary-cli` class default of 8.
- `src/parse_oracle.rs` is a `#[cfg(test)]` module. `cargo llvm-cov` and
  `cargo crap` cannot tell, so it is judged as production.
