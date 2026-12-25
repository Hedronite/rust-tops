<!-- Rust-TOPS adoption record (PROTOCOL.md §14.4). `cargo tops init` fills
the marks in double braces from the rust-tops.yaml it writes. Keep this file
current by hand: one row per rust-tops.yaml, every exemption in force, every
deviation. -->
# Rust-TOPS adoption record

This repository adopts the Rust-TOPS protocol from
[Hedronite/rust-tops](https://github.com/Hedronite/rust-tops).

| Item | Value |
| --- | --- |
| Protocol version | `2.1.0` |
| Spec | <https://github.com/Hedronite/rust-tops/blob/v0.13.0/PROTOCOL.md> |
| cargo-tops | 0.13.0 (`cargo install cargo-tops --version 0.13.0 --locked`) |

## Crates and thresholds

One row per `rust-tops.yaml`. The numbers are that file's `gates`.

| Crate | Class | Instance | Line % | Region % | Per-file line % | CRAP |
| --- | --- | --- | --- | --- | --- | --- |
| `golden-crate` | `concurrency-runtime` | `rust-tops.yaml` | 90 | 85 | 90 | 8 |

> Note: profile `concurrency-runtime` is **proposed** (no exemplar crate in this kit yet).

## Run the gate locally

Run from the repository root:

```sh
cargo tops check
cargo tops gate --max-tier 1
```

The gate fails when coverage is under a floor above, when a new production
function's CRAP is over the threshold, or when an existing function's
CRAP rises (PROTOCOL.md §2.1, §7.5, §16).

## CRAP baseline

Baseline: `rust-tops-baseline.json`

The debt ledger compares each production function with its ledger. Without it, every function is judged as new. To refresh a ledger, run the gate, then `cargo tops baseline`, and commit the result with the change that moved the scores. Refresh it to record code that got better or code that is new and under the threshold. Never refresh it to let a score rise. In a pull request run `cargo tops baseline --check --base origin/main`; a deliberate rise needs a `regressions` record naming the key, from, to, reason, owner and date (PROTOCOL.md §16.2).

```sh
cargo tops baseline
cargo tops baseline --check --base origin/main
```

## Exemptions in force

Copy each `exemptions` entry of each `rust-tops.yaml` here.

| Path | Symbol | Layer | Reason | Owner | Expires |
| --- | --- | --- | --- | --- | --- |

None.

## Known deviations

None recorded.
