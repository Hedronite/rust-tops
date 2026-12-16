# Rust-TOPS policies (gates / checks)

This is the **practice layer**. It does not amend [`PROTOCOL.md`](PROTOCOL.md).
Protocol 1.1.0 added the `laws` layer. Protocol 1.2.0 says how `cargo tops gate`
judges the coverage floors and the CRAP threshold and ratchet of
`rust-tops.yaml` (§2.1, §7.5, §16). The floors in this file are unchanged.
Instance tightness lives in `rust-tops.yaml`. CI floor lives in
[`config/drop-in/rust-tops.yml`](config/drop-in/rust-tops.yml).

## Floor, not ceiling

The drop-in workflow is the jobs every adopting crate must be able to run.
Class overlays (Darwin, mutants-on-diff, fuzz smoke, Kani, Callgrind) may be
**added**. They may not be dropped to look greener on a headerless runner.

Job ids are load-bearing once branch protection pins them. Renaming a job or
adding a matrix key is a product change — it forks the required-check set.

## CI floor (must)

| Gate | Rule |
| --- | --- |
| `tops-gate` | installs the checksummed and GitHub build-provenance-attested `cargo-tops` release binary pinned by `CARGO_TOPS_VERSION`, runs `cargo tops lock --verify --max-tier 1`, then `cargo tops gate --max-tier 1 --base ...` (one gate enforcing fmt, clippy, deny, nextest, coverage and the instance's enabled layers) |
| `msrv` | `cargo check --workspace --all-features --locked` on the declared MSRV |

Legacy six-job workflows (`fmt-clippy-deny`, `nextest`, `msrv`, `feature-matrix`, `coverage-crap`, `tops-gate`) remain a valid floor: they keep `tops-gate` and `msrv`, and their extra jobs are allowed. Multi-member `adopt` workflows fan out `tops-gate-member` over the member matrix and keep a `tops-gate` fan-in aggregator as the required check.

Do **not**:

- set job-level `RUSTFLAGS=-D warnings` (clippy already denies; a second site double-denies and masks real lints)
- put `--fail-under-lines` in the drop-in (floors live in `rust-tops.yaml` by class)
- fold `test -s` into the previous command's argv (YAML orphans become cargo flags) or chain it onto a cargo command with `&&`
- skip sysdeps because Ubuntu happens to compile without the FFI feature on

## Sysdeps and MSRV

- A feature that links a C ABI is a **build** requirement. `--all-features` counts.
- Install headers / libs in **every** job that enables that feature.
- Declared MSRV = max rustc demanded by the locked graph, **including target-gated deps**. Two targets voting different rustc is not a vote; take the max or split the lock.

## Coverage kit

`cargo llvm-cov --target-dir …` relocates workspace binaries. Integration tests
that spawn a bin via `CARGO_BIN_EXE_*` or a hardcoded `target/debug/<bin>` will
ENOENT. Discover the bin from `CARGO_BIN_EXE_*`, then `$CARGO_TARGET_DIR`, then
a **one-level** scan of `target/*/debug/<bin>` — never hardcode `llvm-cov-target`.

Record-only is not a skip: empty LCOV / empty CRAP JSON is a fail.

## Clippy density

- Trait methods required by a foreign trait are clippy-exempt for `too_many_arguments`.
- Inherent helpers on the same type are **not**. Intern an existing type; do not invent a parallel spec type when the interned node already exists.
- `too-many-lines` 40 and `too-many-arguments` 6 (see `config/drop-in/clippy.toml`). `cognitive-complexity` has no key there: that lint is off, and `rust-tops.yaml` sets `cognitive_complexity_max: 12`.
- Never enable `clippy::pedantic` or `clippy::restriction` as a group.

## scar_guard

High CRAP → reduce real branching or cover the risky arm.
Never extract `foo_part_2`. Never split a function only to please CRAP.
A density extract must have a **domain name**.
An exhaustive dispatch `match` over the threshold takes a dated `layer: crap`
exemption, not a split (§2.2).

## CRAP baseline

The gate ratchets existing functions against a `cargo crap` JSON baseline
(§16). A repo whose CI runs the gate names a tracked `gates.crap.baseline`.
Refresh it with `cargo tops crap-baseline` in the change that moved the
scores, and only to record improvements or new code at or under the
threshold. A refresh that lets a score rise is a loosened gate.

## Tests

- Oracle before impl. Never write tests by reading the function body.
- Every claimed invariant has a `proptest` (or a Kani proof).
- Every untrusted byte boundary has a fuzz target (parser-codec class).
- `#[mutants::skip]` needs an equivalent-mutant reason.
- `--baseline skip` is a lie; baseline must be green before mutants.

## Overlays (not the floor)

| Overlay | When |
| --- | --- |
| `mutants-diff` | class overlay; diff-scoped; required only after one measured GHA wall time |
| Darwin / other `cfg(target_os)` | every cfg needs a lane; file the gap, do not drop the cfg |
| fuzz-smoke | parser-codec; scheduled/manual until a known crash is closed. Crash = fail; timeout = infra |
| Callgrind / Criterion | no runner → not a gate |
| `laws` layer | added in protocol 1.1.0 and judged by `cargo tops` itself; `init` writes it off and `init --laws` writes it on |

## This repository's checks

These are this repository's own and are not part of the drop-in floor. A pull
request runs 17 checks. Branch protection requires six of them:
`fmt-clippy-deny`, `msrv`, `tops-gate`, `nextest-macos`, `publish-dry-run` and
`workflow-lint`. The other eleven are `nextest`, `coverage-crap`, the four
`feature-matrix` legs, `lean-spec`, `law-diff`, `upstream-drift`,
`gate (x86_64-linux, sandbox)` and `gate (Determinate Nix)`.

The laws and the core verdict rules are specified in [`spec/`](spec/), which
writes the two corpora under [`conformance/`](conformance/): `tops_core.json`
and `laws.json`.

| Check | What it holds |
| --- | --- |
| `lean-spec` | [`scripts/lean-spec-check.sh`](scripts/lean-spec-check.sh): the spec type-checks with no banned token, each theorem keeps its statement, and the corpora and the table's digest are byte for byte what the spec writes. The job also runs `scripts/test-fetch-lean.sh`, which checks that a Lean archive off its pin is refused |
| `law-diff` | on a pull request, compares `conformance/laws.json` and `laws/NAMES` with the base. A weakened, removed or reordered law needs the `laws-change-approved` label ([`laws/README.md`](laws/README.md)) |

## Agent standing orders

See [`AGENTS.md`](AGENTS.md). Coding agents fail closed on the gates above.
The `laws` layer is protocol 1.1.0 ([`PROTOCOL.md`](PROTOCOL.md) §3.1). The laws are in [`spec/Laws.lean`](spec/Laws.lean), their names in [`laws/NAMES`](laws/NAMES).
