# spec/

A Lean 4 spec of three `cargo-tops` decisions, of the laws-layer aggregator, and
of the 53 laws. It writes the corpora under [`../conformance/`](../conformance/).
An adopter's gate runs no Lean.

| File | What |
| --- | --- |
| [`TopsCore.lean`](TopsCore.lean) | the run, row and expiry types, `runs_verdict`, `layer_verdict`, `live`, the aggregator `laws_layer`, and theorems C1 to C5 and LA1 to LA5 |
| [`Laws.lean`](Laws.lean) | the 53 laws as data (name, verdict function, hard or soft, every case with its verdict) and the catalog theorems |
| [`Gen.lean`](Gen.lean) | writes `tops_core.json` and `laws.json`: enumerators, printers, and the lemmas `outcomes_are_all` and `lawResults_are_all`, which prove that `outcomes` and `lawResults` list every constructor |
| [`lean-toolchain`](lean-toolchain) | `leanprover/lean4:v4.34.0` |
| [`lean.lock`](lean.lock) | the sha256-pinned Linux archive of that release, which CI installs with [`../scripts/fetch-lean.sh`](../scripts/fetch-lean.sh) |

| Written file | What |
| --- | --- |
| [`../conformance/tops_core.json`](../conformance/tops_core.json) | 3,335 core cases (`runs_verdict`, `layer_verdict`, `live`) and, in `laws_layer`, every list of up to four law results (341 cases) |
| [`../conformance/laws.json`](../conformance/laws.json) | the law table, one law to a line, in [`../laws/NAMES`](../laws/NAMES) order |
| [`../conformance/laws.json.sha256`](../conformance/laws.json.sha256) | the SHA-256 of the table. [`../scripts/lean-spec-check.sh`](../scripts/lean-spec-check.sh) writes it |

## Rust counterparts

| Lean | Rust (`crates/cargo-tops/src`) |
| --- | --- |
| `Outcome` | `steps::Outcome` |
| `runs_verdict` | `runs_verdict` in `gate/judge.rs` |
| `layer_verdict` | `row_verdict` in `gate/judge.rs`, where a missed floor or survivor maximum is `missed` |
| `Expiry`, `live` | `Exemption::live` in `exemptions.rs`; an `Invalid` expiry is a string `steps::valid_expiry` rejects |
| `laws_layer` | `laws_layer_verdict` in `laws.rs` |

The Rust is written by hand. Its tests replay both sections of
`tops_core.json`, and one pins the digest of the core cases. `laws.json` is not
re-written in Rust: `cargo-tops` embeds a copy of it and looks verdicts up.

## Theorems

| ID | Theorem | Says |
| --- | --- | --- |
| C1 | `fail_outranks_all` | a list of runs with a failed one is `Fail` |
| C2 | `green_needs_every_run` | `Pass` needs a run, every run passed, and nothing missed |
| C3 | `order_does_not_matter` | `runs_verdict (a ++ b)` equals `runs_verdict (b ++ a)` |
| C4 | `more_runs_never_better` | adding a run never improves the verdict |
| C5 | `expired_covers_nothing` | an exemption is live only with a real day after today |
| LA1 | `any_refuse_fails` | any `Refuse` fails the laws layer |
| LA2 | `ack_never_fails` | adding an `Ack` changes nothing |
| LA3 | `append_order_does_not_matter` | the verdict of `a ++ b` equals that of `b ++ a` |
| LA4 | `no_refuse_passes` | with no `Refuse` the layer passes |
| LA5 | `not_evaluated_is_reported_never_judged` | every result is reported or judged, not both, and only judged ones decide |

Catalog theorems, decided over the whole list in `Laws.lean`:

| Theorem | Says |
| --- | --- |
| `names_equal_NAMES` | the laws are `laws/NAMES`, in order |
| `names_are_unique`, `verdict_functions_are_unique` | no name and no verdict function twice |
| `no_table_repeats_an_input` | no law lists a case twice |
| `every_law_can_allow` | every law has an `Allow` case |
| `hard_laws_refuse_and_never_ack` | a hard law has a `Refuse` case and no `Ack` |
| `soft_laws_ack_and_never_refuse` | a soft law has an `Ack` case and no `Refuse` |
| `fifty_hard_three_soft` | 50 laws are hard and 3 are soft |

## Trust base

- The proofs are checked by the Lean 4.34.0 kernel.
- [`../scripts/lean-spec-check.sh`](../scripts/lean-spec-check.sh) rejects
  `sorry`, `admit`, `axiom`, `native_decide`, `implemented_by`, `extern`,
  `unsafe`, `partial` and the other routes around the kernel it lists, anywhere
  in the text of the three files, comments included.
- It prints the axioms under each of the 18 theorems above and accepts only
  `propext`, `Classical.choice` and `Quot.sound`.
- It restates each theorem, so a weakened statement fails even when its own
  proof checks.

What is not proved:

- That a law's table says the right thing. The tables are data; the catalog
  theorems check their shape.
- Which case a crate is in. The fact readers in `facts.rs` are Rust that Lean
  does not see.
- That the Rust matches the spec, beyond the replayed cases and the embedded
  table.
- The printers in `Gen.lean`.

## Checking and regenerating

The script needs a `lean` on `PATH` of the version `lean-toolchain` names.
`scripts/fetch-lean.sh` installs the pinned archive on Linux x86_64; elsewhere,
install that version with elan.

```bash
scripts/lean-spec-check.sh           # type-check, theorems, and compare the written files
scripts/lean-spec-check.sh --write   # check the spec, then replace the files under conformance/
cargo run -p xtask -- sync           # copy the table and its digest into the crate
```

Run all three after a change to a law. A change to a theorem's statement also
changes its restatement in the script. The `lean-spec` check runs the script on
every pull request; it is not a required check.
