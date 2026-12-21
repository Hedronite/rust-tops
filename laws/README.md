# The laws

53 laws, H-01 through H-53, judged by the `laws` layer of the protocol
([`../PROTOCOL.md`](../PROTOCOL.md) §3.1). The laws are kit data, not protocol
text.

A law is a verdict function over a small case type. A hard law answers its
forbidden case with `Refuse`, which fails the layer. A soft law answers it with
`Ack`, which is recorded and does not fail. 50 laws are hard; the three soft ones
are `no_write_only_state`, `bounded_range_io` and `pub_contract_doc_example`.

| File | What |
| --- | --- |
| [`NAMES`](NAMES) | the law names, one to a line, in H-01 to H-53 order |
| [`H-01.toml`..`H-53.toml`](H-01.toml) | one metadata file per law: `id`, `name`, `severity`, `reader`, `rationale` and `fix`, in `NAMES` order |
| [`../spec/Laws.lean`](../spec/Laws.lean) | the source: every law's cases and verdicts, in Lean |
| [`../conformance/laws.json`](../conformance/laws.json) | the table `spec/Gen.lean` writes from it, 110 cases |
| [`../crates/cargo-tops/templates/laws.json`](../crates/cargo-tops/templates/laws.json) | the copy `cargo-tops` is built with |

## Consulting the catalog

`cargo tops laws list [--class CLASS]` prints all 53 laws in `H-01` to `H-53`
order with id, name, severity, reader kind and the classes that require the law;
`--class` filters to one class and rejects an unknown class with exit 2.
`cargo tops laws explain H-24` (or `h-24`, or `msrv_enforced`) prints the law
metadata, its verdict function and cases from the embedded table, and the
`required_by` classes.

Class membership lives only in `profiles/*.yaml` under `required_laws`, not in
these metadata files; the CLI derives `required_by` from the embedded profiles at
run time. Both commands work offline without `rust-tops.yaml`, git, the network
or Lean. The metadata files are synced to `crates/cargo-tops/templates/laws/`
by `cargo run -p xtask -- sync` so `cargo publish` packages them.

## On an adopting crate

`cargo tops init` writes the `laws` layer into `rust-tops.yaml` with
`enabled: false`, `tier: 0` and `runner: cargo-tops`, and `cargo tops init
--laws` writes it enabled. Neither writes a law file. When the layer is on, `cargo tops gate`
reads a fact for each law that has a reader (twenty-five do), picks a case, and
takes its verdict from the embedded table. Nothing is installed or fetched. The
other twenty-eight are `not-evaluated`, and so is one of the twenty-five with
nothing to read on that run; `not-evaluated` is never a pass. Every refusal is named, and
the rows are written to `cases.json` under the target directory's `rust-tops/`
folder.

## Changing a law

1. Edit `../spec/Laws.lean`. A new law goes at the end, there and in `NAMES`.
   Add or update its `H-NN.toml` metadata beside `NAMES`, and update the
   `required_laws` lists in `profiles/*.yaml` when class membership changes.
2. `scripts/lean-spec-check.sh --write`, then `cargo run -p xtask -- sync`, then
   `scripts/lean-spec-check.sh` ([`../spec/README.md`](../spec/README.md)).
3. A change to the number of hard or soft laws also changes the theorem
   `fifty_hard_three_soft` and its restatement in the script. A new law also
   changes the `cargo-tops` tests that count 53.

Do not weaken a law to get a green gate.

## What law-diff guards

The `law-diff` check runs on pull requests and compares
`conformance/laws.json` and `laws/NAMES` between base and head
([`../scripts/law-diff.rs`](../scripts/law-diff.rs)). It is not a required check.

Refused with or without a label:

- a missing file, a table in a layout `spec/Gen.lean` does not write, or a
  `NAMES` that is not one name to a line;
- a head whose `NAMES` and table do not name the same laws in the same order.

Need the `laws-change-approved` label:

- a removed law or `NAMES` row;
- a reordered law or row, or a law added anywhere but the end;
- a removed case, which is also how a changed argument list shows;
- a verdict that drops (`Refuse` to `Ack` or `Allow`, `Ack` to `Allow`);
- a new case on an existing law that is weaker than the strongest verdict that
  law has;
- a changed verdict function, or severity dropping from hard to soft.

A law added at the end passes, and so does a stricter verdict. The label states
intent; it does not authorize. `law-diff` does not look at the fact readers, so a
change to which case a crate gets is for code review. Its tests read frozen
copies under `scripts/testdata/law-diff/`.

## Nix

The overlay's `rust-tops-laws` package holds `laws.json` and `NAMES` under
`$out/share/rust-tops/laws`. `checks.<system>.law-catalog-names` fails when the
two do not name the same laws in the same order.
