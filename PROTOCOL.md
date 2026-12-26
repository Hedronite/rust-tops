# Rust Testing and Optimization Protocol Suite (Rust-TOPS)

**Protocol ID:** `rust-tops`  
**Version:** 2.3.0
**Status:** Adopted specification  
**Machine schema:** [`schema/rust-tops.schema.json`](schema/rust-tops.schema.json)  
**Example instance:** [`config/rust-tops.example.yaml`](config/rust-tops.example.yaml)  
**Audience:** Rust library and binary authors, CI owners, and coding agents.

This document is the canonical protocol. The JSON Schema is the machine contract. If prose and schema disagree, fix the schema and then the prose.

---

> **Laws:** 1.1.0 adds the `laws` layer (§3.1). It checks the crate's own files and gate reports against 53 laws, written in Lean in [`spec/Laws.lean`](spec/Laws.lean) and judged by `cargo tops`.

> **1.2.0:** states what the CRAP thresholds apply to and how the gate holds existing code (§2.1), when an exhaustive dispatch `match` takes an exemption instead of a split (§2.2), how `max_fn_cc` relates to the CRAP threshold (§5.6), how the gate judges the coverage floors (§7.5) and the CRAP baseline (§16), how exemptions are matched (§19), and the `RUST-TOPS.md` record every adopting repo keeps (§14.4). No default threshold and no part of the CRAP formula changed.

> **1.3.0:** fixes each layer's tier by its id and moves `security-advisory` to tier 0 (§3), makes `cargo tops check` hold an instance to its class floors and required layers (§4), and takes the file name `PROTOCOL.md` (the changelog names the old one). §14.4 still requires each adopting repo's root `RUST-TOPS.md`. No default threshold and no part of the CRAP formula changed.

> **1.4.0:** makes the gate pass a layer only on evidence from the run: the mutation base comes from `--base`, `gates.base_ref` or `origin/HEAD`, and a missing base fails under CI (§8.3); a credited `property` or `acceptance` layer needs a matching passed test (§6.5.1); an expired exemption fails the gate for every layer, and survivors are judged per function (§19); a pinned tool at another version fails its layer with exit 3, and `cargo tops lock` checks and writes the pins (§14.5). The schema adds `gates.base_ref`, `gates.property.test_filter` and `gates.acceptance`. No default threshold and no part of the CRAP formula changed.

> **1.5.0:** adds the enforcement modes `hard`, `ratchet` and `advisory` (§2.3) and the Baseline v2 debt ledger, with its CRAP and coverage ratchets and `cargo tops baseline` (§16.1, §16.2), then the lint ratchet: `lints` and `suppressions` sections, the suppression census (§16.3), the strict-table lint floor (§2.3) and the `tops-strict` table in `init` (§5.7). `cargo tops` itself judges the `laws` layer, from the table the Lean spec writes (§3.1). The schema adds `enforce`, `advisory` and `baseline`. No default threshold and no part of the CRAP formula changed.

> **1.6.0:** in an instance that declares it, a dated `property` or `acceptance` exemption excuses a crate a matching test it does not have: the layer reports `exempt` and is evidence of nothing (§9.5, §19). A workspace member with no lock, toolchain file or workflows of its own reads the nearest one up to the workspace root (§14.5). The schema adds no key. No default threshold and no part of the CRAP formula changed.

> **1.7.0:** the mutation layer runs `cargo-mutants --test-tool nextest` (nextest `[profile.default]`, doctests skipped) and needs both `cargo-mutants` and `cargo-nextest` (§8.3, §14.5). The schema adds optional `gates.mutation.pr_budget_seconds` (default 600 seconds); the gate records `mutation_budget` in `report.json` and prints an advisory summary line on overrun without failing (§8.7). The gate-report schema adds the optional `mutation_budget` object. No default threshold and no part of the CRAP formula changed.

> **1.8.0:** required-law honesty (`X3`): in an instance that declares `protocol.version` 1.8.0 or later, a law in its class's `required_laws` set that comes back `not-evaluated` fails the `laws` layer, names itself in the problems (`laws: required law <name> is not-evaluated (<reason>)`), and sets `cases.json` `passed: false`. The command readers match actual shell segments rather than job labels, so a job id like `miri` running `echo ok` no longer satisfies a law; only GitHub Actions workflows are read (`Q10`), and workflow laws are `not-evaluated` on other or absent CI. `cases.json` and `report.json` add the optional `required` boolean on every `laws` row, and `schema/gate-report.schema.json` accepts it. An instance that declares 1.7.0 or earlier keeps the legacy pass rule. No default threshold and no part of the CRAP formula changed.

> **1.9.0:** the first ten source-backed law readers (`Reader::Source`) inspect production Rust source parsed with `syn`: `H-04`, `H-08`, `H-11`, `H-12`, `H-14`, `H-15`, `H-17`, `H-19`, `H-20` and `H-48`. A source snapshot that cannot be parsed is `not-evaluated` with `reason_code` `"source_unparseable"`; an empty crate scope stays `"run_dependent"`. `H-12` is soft (`Ack`), and `H-48` follows `Q10` when GitHub Actions workflows are absent or another CI system is present. The kit evaluates 23 laws with zero `Refuse`; no schema key, default threshold or part of the CRAP formula changed.

> **1.10.0:** adds optional `gates.coverage.patch_line_min_pct` (§7.6): a floor on changed executable lines from the committed `HEAD` diff against the merge base (`git diff --find-renames --unified=0`) intersected with the coverage run's LCOV. Missing or unresolved bases, missing LCOV records for changed files, malformed diff or LCOV input fail the `coverage` layer closed; an empty diff or zero executable changed lines passes with `status: "empty"`. The schema adds the optional key; Baseline v2, existing thresholds and the CRAP formula are unchanged.

> **2.1.0:** runs the tier-2 `snapshot` and `compile-fail` layers through the same nextest evidence path as `property` and `acceptance`: each takes a qualifying coverage run only on a matching passed test, or runs itself with `--no-tests=fail` and its own name filter. The schema adds the optional `gates.snapshot.test_filter` (default `snapshot`) and `gates.compile_fail.test_filter` (default `compile_fail`; the YAML key uses an underscore while the layer id stays `compile-fail`). Live whole-crate presence exemptions cover both layers, and `cargo tops migrate` emits `2.1.0` for 1.x while valid `2.0.0` instances remain unchanged no-ops under `migrate --check`. No default threshold and no part of the CRAP formula changed.

> **2.0.0:** the atomic Protocol 2.0.0 switch. One class CRAP cap, `gates.crap.threshold` (`6` for the library/kernel classes, `8` for `binary-cli` and `ffi-bridge`, none for `workspace-root`); `enforce` is required; the schema is closed (`additionalProperties: false` on every gate, `performance` and `agent` object, keeping `/performance/release_profile` open). Removed: `/goals`, `/layers/*/runner`, `/gates/crap/{threshold_agent, threshold_production, threshold_human, fail_on, tool, baseline}`, and the generated `gates.lint.{library_only, avoid_breaking_exported_api}` keys. The `crap` layer runs cargo-tops' native `syn` engine in-process over the same run's `lcov.info` and writes canonical `crap.json`; `cargo-crap` is decommissioned (an optional legacy lock row is still tolerated, never required). A 1.x instance exits 2 before schema validation with the `cargo tops migrate --path <dir>` hint (or use `cargo-tops 0.11.x`).

## 0. Purpose

Produce Rust that is:

1. **Correct** under a stacked evidence model (example tests are the floor, not the ceiling).
2. **Dense** — highest useful behavior per production line, without cleverness that hides cost.
3. **Fast** — algorithmic first, then layout/allocation, then codegen. No unexplained hot-path regression.
4. **Change-safe** — complex untested code is treated as a defect; weak tests that cannot kill mutants are treated as a defect.

This suite covers every method raised in the Uncle Bob / CRAP / mutation conversation, plus the Rust-native layers that conversation did not name: property tests, coverage-guided fuzz, Miri, sanitizers, loom, Kani, compile-fail UI tests, snapshot tests, Callgrind instruction counts, advisory/deny, and density audit.


### Sibling Layout Cross-Reference (`§1..§20` ↔ `PROTOCOL.md` `§0..§24`)

`PROTOCOL.md` keeps its historical `§0..§24` numbering stable to preserve external citations. The table below maps the sibling TOPS specification layout (`GO_TOPS.md`, `WEB_TOPS.md`, `NIX_TOPS.md`) onto this document; the five canonical `tops-core` marker blocks are synced byte-for-byte from `tops-core/CORE.md` (pinned by `tops-core.lock`).

| Sibling section | Topic | `PROTOCOL.md` section |
| :--- | :--- | :--- |
| `§1`–`§2` | Purpose & Axioms | `§0`, `§1` |
| `§3` | Layered evidence & Verdicts (`verdicts` block) | `§3` |
| `§4` | Unit classes & tightness | `§4` |
| `§5` | Static lint & density | `§5` |
| `§6` | Report & Enforcement (`enforcement` block) | `§2.3`, `§14`, `§16` |
| `§7`–`§11` | Unit, coverage, mutation, property, deep layers | `§6`–`§12` |
| `§12` | CLI & Exit codes (`report` & `exit-codes` blocks) | `§14`, `§21` |
| `§13`–`§14` | Security, harness, & protocol deltas | `§13`, `§14` |
| `§15`–`§17` | Layout, CI matrix, scoring | `§15`, `§17`, `§18` |
| `§18` | Exemptions (`exemptions` block) | `§19` |
| `§19`–`§20` | Normative rules, versioning, references | `§22`–`§24` |

---

## 1. Axioms

**A1. Tests are allowed to be larger than production. Production is not allowed to be large because of tests.**  
Coverage, CRAP, and mutation exist to constrain *risk*, not to dictate module shape.

**A2. Coverage is reachability, not evidence.**  
A line that executed can still be wrong. Mutation and properties supply the missing assertion strength.

**A3. CRAP is a spotlight, not a design goal.**  
Forcing CRAP below a vanity threshold by splitting functions and adding tautological tests *leaves scars*. Uncle Bob measured this: Hunt-the-Wumpus runs all passed the same acceptance cases; CRAP-below-4 made every program harder to read and did not improve design. Mutation then wrote a second suite aimed at operators, not a different program.

**A4. Do not generate tests from the implementation under test.**  
An agent pointed at `fn foo` will write a passing test that freezes current behavior, including bugs. Tests are derived from a spec, invariant, type contract, or oracle — then the implementation is written or changed to satisfy them.

**A5. Light harness.**  
Models improved while heavy process cages were being built. Keep unit tests, CRAP, mutation, properties, and a few guidelines. Do not treat the agent as a software component inside a workflow engine.

**A6. Density is not golf.**  
Fewest *necessary* lines. A match on an enum that names every state is denser *and* clearer than a boolean tangle. A lookup table is denser than twelve near-duplicate functions. `unwrap()` in a library hot path is not density; it is a missing `Result`.

**A7. Performance is measured, not claimed.**  
Wall-clock Criterion is for local work. CI gates use instruction/cache counts (Gungraun / iai-callgrind) because cloud VMs are noisy.

**A8. Unsafe is a kernel with a contract.**  
Every `unsafe` block has a one-paragraph safety comment, a Miri target, and — when the state space is bounded — a Kani proof or an explicit exemption.

---

## 2. CRAP, restated for Rust

Change Risk Anti-Patterns (Savoia & Evans, 2007):

\[
\mathrm{CRAP}(m) = \mathrm{CC}(m)^{2}\,(1-\mathrm{cov}(m))^{3} + \mathrm{CC}(m)
\]

- \(\mathrm{CC}(m)\) — cyclomatic complexity of production function \(m\), counted from the Rust AST by the normative native `syn 3.0.6` visitor: base `1`; `+1` for each `if`/`else if`, `for`, `while`, `loop`, `&&`, `||`, and each non-default `match` arm (a bare `_` pattern adds `0`; a guarded `_ if` adds `1`). Decisions inside a closure are attributed to its enclosing production function and reported as `closures`; `?` carries weight `0.0` and is reported as `tries`; `let ... else` and macro token bodies are not counted; `#[test]` and `#[cfg(test)]` functions/modules and nested items are skipped.
- \(\mathrm{cov}(m)\) — automated **line** coverage of \(m\) as a fraction in \([0,1]\), joined from the same run's LCOV `DA` records inside the function span `[start..=end]` through `Scope::production` (tests, benches, examples and `exclude_globs` excluded): `covered / executable * 100`, with an empty span at `100.0` and a production file absent from the LCOV at `0.0`. Do not use doctest-only coverage as the CRAP input.

Properties of the curve:

| Situation | Score |
|---|---|
| \(\mathrm{CC}=1\), 100% cov | \(1\) (floor) |
| 100% cov | \(\mathrm{CRAP}=\mathrm{CC}\) |
| 0% cov | \(\mathrm{CC}^{2}+\mathrm{CC}\) |
| \(\mathrm{CC}=10\), 0% | \(110\) |
| \(\mathrm{CC}=6\), 0% | \(42\) |
| \(\mathrm{CC}=15\), 50% | \(43.125\) |
| \(\mathrm{CC}\ge 30\) | cannot get under classic 30 no matter the coverage |

Classic industry threshold: **30 = CRAPpy**.  
This protocol uses tighter numbers on *new production code* because high coverage collapses the score onto raw complexity, and Rust functions should rarely need CC > 8 if pattern matching is used honestly.

**Protocol CRAP cap (production functions only; tests excluded):**

| Class | `gates.crap.threshold` |
|---|---|
| `library-core`, `library-util`, `parser-codec`, `unsafe-kernel`, `no-std-embedded` | **6** |
| `binary-cli`, `ffi-bridge` (and `binary-service`, `concurrency-runtime`, `proc-macro` in the §4 table) | **8** |
| `workspace-root` | none at the root; each package keeps its own class cap |
| Generated (`build.rs`, proto) | exempt when listed in `exemptions` |

The cap is declared once per instance as `gates.crap.threshold`; the class profile in `profiles/` supplies the default. The scar-guard below holds for every class.

### 2.1 New, changed, and existing code (since 1.2.0)

The thresholds above apply to **new and changed** production functions. Existing code is held by a **baseline ratchet**, not by the threshold:

- The **baseline** is the canonical `crap.json` report of the code as it was accepted (§16), or the Baseline v2 debt ledger (§16.1) carrying the same `<file>::<function>` keys. A function is identified by its file and its name.
- A **new** function is one the baseline does not have (a new name, or a function moved to another file). It fails when its CRAP is above the threshold.
- A **changed** function is one the baseline has. A change may not take it above the threshold if its baseline score was at or under it. If its baseline score was already above the threshold, its score may not rise above that baseline score (a rise of 0.01 or less is noise and not a rise).
- With no baseline, every function is new, so the whole crate is held to the threshold.
- Generated and exempted functions (§19) are out of both rules.

The "Legacy / imported: 30 then ratchet" row means that imported code enters through the baseline at whatever it scores, 30 being the classic line, and may then only move down. A function leaves the ratchet for the threshold once a baseline refresh records it at or under the threshold.

The instance's required `enforce` key selects whether a baseline may excuse anything (§2.3), and the baseline it reads is the debt ledger of §16.1. `gates.crap.baseline` and the Baseline v1 report are gone in 2.0.0; a 1.x instance is rejected with the `cargo tops migrate` hint.

`cargo tops gate` implements this in its crap layer: the native `syn` engine scores this run's production functions over the same run's `lcov.info`, writes canonical `crap.json` (§16), compares each production function of the crate with the ratchet, and fails on any new function above `gates.crap.threshold` and any listed function that broke the ratchet. An instance with no threshold (a `workspace-root`) is not judged at the root; each package's own instance is.

### 2.2 Exhaustive dispatch matches (since 1.2.0)

The CC rule above counts every non-trivial `match` arm. So an idiomatic exhaustive dispatch — `enum` + `match` as §5.4 rule 2 asks, one arm per variant, no guards, each arm a single call or expression — scores CC equal to its arm count. A CLI `main` that dispatches 29 subcommands scores at least 29 at full coverage and can never meet a threshold of 6.

Such a match may carry a `layer: crap` exemption (§19) that names the function as `symbol`, with a reason and an expiry, instead of being split. Splitting it into groups only to bring each part under the threshold is a scar-guard violation. The exemption holds only while the function stays a table: an arm that grows a guard, a nested branch, or more than one call or expression is real branching, and the function then answers to the threshold.

Counting such a match as one decision is a candidate CC refinement for a future major version. It changes the CRAP input, so this minor version does not make it.

**Scar-guard (normative):**  
A change whose *only* justification is “CRAP was 7, now 3” and that increases production SLOC or fragments a named abstraction is a protocol violation. Fix CRAP by adding a test that asserts a real behavior, or by simplifying control flow, or by extracting a *named* concept. Never by slicing a function into `foo_part_1`.

**Normative engine (since 2.0.0):** `cargo-tops` scores CRAP itself with its native `syn 3.0.6` engine (`crates/cargo-tops/src/crap_syn.rs`) over the same run's `lcov.info`. `cargo-crap` is decommissioned as a gate dependency: it is not installed, pinned, or required at any tier; a legacy `cargo-crap` pin in `rust-tops.lock` is tolerated as an optional row and reported "not needed". `cargo-crappy` and `cargo-crap4rust` remain external cross-check tools, never the gate.

### 2.3 Enforcement modes (since 1.5.0)

The top-level key `enforce` says how floors and caps are applied. `cargo tops init` writes `ratchet`. An instance may omit the key: it keeps the 1.4.0 behaviour (§2.1, §16), so 1.2.0 to 1.4.0 instances remain valid.

| `enforce` | What fails the gate |
|---|---|
| `hard` | Every floor and gate binds directly. No baseline excuses a production function over the CRAP cap or a missed coverage floor. A live, dated exemption (§19) can excuse a function, or a file from the per-file floor. |
| `ratchet` | The `hard` rules, except where the debt ledger (§16.1) holds an entry for a function that is over the cap, or for coverage that is below a floor. |
| `advisory` | No finding, while the advisory is live. Config errors and environment faults still fail. The report keeps every problem. |

The **cap** is `gates.crap.threshold` (one number per class profile: `6` or `8`, none for `workspace-root`). An instance with none is not judged for CRAP (§2.1), in any mode. `enforce` changes no threshold and no class floor: `cargo tops check` holds an instance to its class in every mode (§4). `enforce` is required in 2.0.0.

**`hard`.** Every non-exempt production function is held to the cap, new or old, and every `gates.coverage` floor binds in full (§7.5). A ledger file, if there is one, is not read by the gate, its `coverage` object included. An instance that omits `enforce` does not read it either.

**`ratchet`.**

- A function the ledger lists, with a value over the cap, may score up to that value plus 0.01 (a rise of 0.01 or less is noise).
- Every other function, a new, renamed or moved one included, is held to the cap. A function at or under the cap may change up to the cap.
- A crate line or region total below its floor passes only when the ledger holds `coverage.crate_line` or `coverage.crate_region` and the current percent is at least that value minus 0.01.
- A production file below `per_file_line_min_pct` passes only when `coverage.files` lists it and its current percent is at least the listed value minus 0.01. An unlisted file, a new, renamed or moved one included, is held to the full floor.
- Coverage that meets its floor passes whatever the ledger says. The percents are compared as measured, not as rounded for printing.
- A live `coverage` exemption still excuses a file from the per-file floor, and the file still counts toward the crate totals (§19).
- The gate needs a ledger when it judges a CRAP cap or any coverage floor. A missing ledger then fails each of those layers with exit 1 and names `cargo tops baseline --init`. Deleting the file is not a reset. A layer that did not run, or that has no cap or floor to judge, needs no ledger.
- A ledger that cannot be read, or does not validate, fails the gate on each layer that judges against it, and on no other. It is never read as an empty ledger.

**`advisory`.** The instance also carries:

```yaml
enforce: advisory
advisory:
  expires: "2027-03-01"
  reason: adopting on a legacy crate
```

- `expires` is a real day, `YYYY-MM-DD`, in UTC. The advisory expires at 00:00 UTC on that date, as an exemption does (§19).
- `reason` has at least three words.
- A live advisory judges CRAP and coverage as `ratchet` does when there is a ledger. With no ledger file it judges them against the cap and the full floors, and the missing file is not a problem.
- A missing or malformed `advisory`, `expires` or `reason` is a config error: `cargo tops check` exits 2 and `cargo tops gate` exits 2. Malformed means an `expires` that is not in that format or not a real calendar day, or a `reason` of fewer than three words.
- An advisory has **expired** when its date is valid and today, in UTC, is on or after `expires`. It is treated as an expired exemption is (§19): `cargo tops check` warns and exits 0, and `cargo tops gate` fails with exit 1. An expired advisory is not 2: it is 1.
- While the advisory is live, one exit code changes: a run that would exit 1 on what its layers, CRAP rules or laws found exits 0.
- Exit 2 (a config or schema error) and exit 3 (an environment fault: a missing tool, a tool at another version than its pin, a `report.json` that cannot be written) are never turned into 0. `--dry-run` is not changed either.
- Every live-advisory run, other than a dry run or an environment fault, passing or failing, carries `enforced: false` and prints `NOT ENFORCED (advisory, expires <date>)`. A dry run, an environment fault and an unwritable report print no such line.
- `report.json` is not masked. `problems`, `ok` and `kind` say what the run found, so a run with problems has `ok: false` and `kind: "fail"` beside `exit_code: 0`. It carries `enforce: "advisory"`, `advisory_expires`, and `enforced` as above. A CI that must hold part of the gate under `advisory` reads the report.
- `cargo tops baseline` refuses to write.

An `advisory` block in an instance whose `enforce` is not `advisory`, or is absent, is ignored by the gate. `check` may warn about it. The block must still have the shape the schema gives it.

**`static-lint` under `ratchet` and a live `advisory`.** The clippy step counts lint debt instead of stopping at the first warning: `cargo clippy --workspace --all-targets --all-features --message-format=json -- --cap-lints warn`. Each line of the stream is one message. A diagnostic with a lint code is counted by its primary span's file and that code, giving a `lints` count per `<rel-file>::<lint>`; a diagnostic at level `error` is a compile failure and fails the layer whatever code it carries. The census of the crate's own suppressions gives the `suppressions` counts (§16.3). Both land in `<target>/rust-tops/lints.json` and `suppressions.json` and are judged against the ledger (§16.1). `hard` and an instance that omits `enforce` keep `-D warnings` and read neither section, so a 1.2.0 to 1.4.0 instance is unchanged.

Under a live `advisory` the debt is counted, and the sections are judged, only when the ledger file exists. With no ledger the gate runs the plain clippy step (`-- -D warnings`), writes neither artifact, and says nothing about lints or suppressions: the sections are not adopted, and no ledger verdict is recorded for them.

**The lint floor (since 1.5.0).** Every instance that sets `enforce` is held to the class-filtered strict table (§5.7), whatever its mode:

- Each row the table sets to `warn` or `deny` must be set at that rank or above in the crate's own `[lints]` table, or in the `[workspace.lints]` table that applies to it. `deny` and `forbid` rank the same, so `forbid` satisfies a `deny` row. `allow`, and a level the floor does not know, are not a pass. A row the table sets to `allow` is an opt-out, not a requirement.
- The required set is the table's own rows, each at the level the table gives it. A member of `clippy::all` that the table does not name is not a row of the floor: setting it to `allow` is legal, and only the `all` row itself is required.
- A group set below a row it contains fails that row, whatever its priority, for clippy groups and rustc groups alike. Membership comes from `cargo clippy -- -W help` on the pinned toolchain in `rust-tops.lock`, which prints each group with its members in full; the rows a group covers are the pinned listing's. Lint and group names match with `-` and `_` as one character, in `[lints]` tables and in rustflags alike: `missing-docs`, `clippy::unwrap-used` and `rust-2018-idioms` name the same rows as their snake-case spellings. A table that sets one row under both spellings is read at the lower of the two levels. `warnings` holds every row the table sets, the deny rows included, and in the manifest it holds the table's own `all` row as well, that row being a row of the table; on a rustflags line, `-A clippy::all` is what lowers the `all` row. A group that holds none of the table's rows lowers nothing. The rustc groups are `deprecated-safe`, `future-incompatible`, `keyword-idents`, `let-underscore`, `nonstandard-style`, `refining-impl-trait`, `rust-2018-compatibility`, `rust-2018-idioms`, `rust-2021-compatibility`, `rust-2024-compatibility`, `unknown-or-malformed-diagnostic-attributes`, `unused` and `warnings`. Of them, `warnings` holds every table row, as above; `rust-2018-idioms` is itself a required row of the strict table, so lowering the group fails that row; `rust-2024-compatibility` holds `unsafe_op_in_unsafe_fn` and no other table row; and the remaining ten hold no table row. Cargo accepts a lint group at the same priority as a lint; what rejects one is clippy's deny-by-default `lint_groups_priority` lint, and the strict table's own `all = { level = "warn", priority = -1 }` row lowers that lint to a warning, so a crate carrying the table can write one. A name the listing shows as neither a lint nor a group fails closed: it is taken to lower every row.
- Rustflags are read fail-closed. The floor reads `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS` and every `CARGO_TARGET_<TRIPLE>_RUSTFLAGS`, then both config names, `.cargo/config` and `.cargo/config.toml`, in `CARGO_HOME` (or `$HOME/.cargo`) and in every ancestor of the canonical instance directory from the filesystem root down. Every `rustflags` key in a config file counts, `[build]` and every `[target.*]` included. Every source counts and a raising token never cancels a lowering. `--cap-lints <level>` caps every lint at that level, so it lowers each row above the level it names: `warn` lowers the table's `deny` rows and not its `warn` rows, `allow` lowers both, and a value the floor does not know is treated as below every row.
- A live whole-crate `static-lint` exemption whose `path` is `**` and whose `symbol` is the row's lint lifts exactly that row (§19). A record for one file, or one without a `symbol`, is not read by the floor.

The floor is fail-closed on purpose, and that has a cost: a group lowering at any priority fails its rows even where cargo's ordering would let a named row win, and a lowering in any rustflags source fails even where a later source would raise it. One file per table is the answer: set the rows once, in the manifest or in the root's `[workspace.lints]`.

An instance that omits `enforce` is not held to the floor. `cargo tops check` runs the same floor and exits 2 on a problem, before any test runs; the gate reports it in its `static-lint` row.


<!-- tops-core:begin enforcement -->
### Enforcement Modes

Every gate run operates under one of three declared enforcement modes:

- `hard` — every enabled rule, floor, and required law is enforced unconditionally; the debt ledger is ignored.
- `ratchet` — existing debt recorded in the baseline ledger may remain flat or shrink (`ratchet-held`), while new violations, debt increases, or missing baseline entries fail against hard floors.
- `advisory` — while `advisory.expires` is strictly in the future relative to `today_utc`, gate failures (exit `1`) are reported with `run_outcome: "fail"` and `enforced: false`, and exit code `0` is returned. Advisory never masks config errors (`2`), environment errors (`3`), or CI policy refusals (`4`). Once `advisory.expires` is on or before `today_utc`, effective enforcement reverts to `hard` (`enforced: true`) and expired advisory fails the gate with exit `1` even when no other rule violated.
<!-- tops-core:end enforcement -->

---

## 3. Layered evidence model

Every behavior that ships must be justified by the **lowest layer that can actually see it**. Do not stack a UI test on something a unit test can kill.

| Tier | Layer ID | Question it answers | Default cadence |
|---|---|---|---|
| 0 | `static-lint` | Is this even Rust we will accept? | every PR |
| 0 | `unit` | Does this function keep its contract on chosen examples? | every PR |
| 0 | `doc` | Do public examples compile and hold? | every PR |
| 0 | `coverage` | Did tests reach the production regions we claim? | every PR |
| 0 | `crap` | Is untested complexity leaking in? | every PR |
| 0 | `laws` | Do the facts in this crate's files and gate reports clear the laws? | every PR |
| 0 | `security-advisory` | Did we pick up a known-bad crate? | every PR |
| 1 | `integration` | Do crate-public seams work together? | every PR |
| 1 | `acceptance` | Does the named user/oracle behavior hold? | every PR for changed journeys |
| 1 | `mutation` | Would a small bug in this diff survive the suite? | every PR on the diff |
| 1 | `property` | Does the invariant hold for a large sample / shrinkable space? | every PR if the crate class requires it |
| 2 | `snapshot` | Did a stable serialization / diagnostic change? | every PR when snapshots exist |
| 2 | `compile-fail` | Do intended type/API failures still fail? | every PR for proc-macros / public type tricks |
| 3 | `fuzz` | Does a byte/structure boundary panic or hang? | PR smoke + nightly |
| 3 | `concurrency` | Do loom/model schedules catch races? | PR on concurrent crates |
| 3 | `miri` | Does unsafe exhibit UB on the exercised paths? | PR on unsafe crates, else nightly |
| 3 | `sanitizer` | ASan/TSan/LSan on FFI or `unsafe` + alloc? | nightly |
| 4 | `formal-kani` | Is a bounded kernel free of panic/overflow/UB? | PR on kernels, else scheduled |
| 4 | `bench-callgrind` | Did instruction/cache counts regress? | PR on `hot_paths` |
| 5 | `bench-criterion` | What is the wall-clock distribution on this machine? | local / dedicated runner |
| 5 | `density-audit` | Did production SLOC grow without capability? | advisory on PR, blocking on release |

**Tiers are fixed (since 1.3.0).** A layer's tier comes from its id, by this table. An instance `tier` must equal the table's value or be absent; `cargo tops check` fails any other value, and a layer id the table does not list. `security-advisory` moved from tier 5 to tier 0 in 1.3.0, so the default `--max-tier 1` gate runs the advisory check.

### 3.1 The `laws` layer (since 1.1.0)

A law is a verdict function over a small case type: it answers each case with `Allow`, `Ack` or `Refuse`. There are 53, written as data in [`spec/Laws.lean`](spec/Laws.lean) in the order of [`laws/NAMES`](laws/NAMES). A hard law answers its forbidden case with `Refuse`, a soft law with `Ack`. [`spec/Gen.lean`](spec/Gen.lean) writes every case and its verdict to [`conformance/laws.json`](conformance/laws.json), and `cargo tops` is built with a copy of that table. The layer has three parts:

1. **Case.** For each law that has a fact reader, the runner reads one fact from the crate's files (for example `rust-tops.yaml`, `Cargo.toml`, `rust-toolchain.toml`, `.github/workflows/`, `Cargo.lock`), from local `git`, or from this gate run and its reports. From that fact it picks one case of the law. A law with no reader, or with nothing to read on this run, is reported `not-evaluated`. It is never encoded as `Allow`, and a report may not call it a pass.
2. **Judge.** `cargo tops` looks the case up in its table. It writes and runs no judge program, fetches nothing, and needs no network for this layer. The layer runs after the other layers.
3. **Outcome.** The layer fails when any evaluated law is `Refuse`, and the problem line names every law that refused. An `Ack` is recorded and never fails. A `not-evaluated` law is reported and not judged, so a run with no evaluated `Refuse` passes the layer. Since 1.8.0 (`X3`), an instance that declares `protocol.version` `1.8.0` or later applies the class's `required_laws` set (the ten static laws in the bundled profiles): a required law that is `not-evaluated` also fails the layer and adds one problem line, `laws: required law <name> is not-evaluated (<reason>)`, and `cases.json` records `passed: false`. A non-required `not-evaluated` law is reported only. An instance that declares `1.7.0` or earlier keeps the legacy rule above.

An instance that declares `1.8.0` also reads only GitHub Actions workflows (`Q10`): when `.github/workflows` holds no parsed workflow, whether another CI system is present (`.gitlab-ci.yml`, `.github/workflows` absent) or there is no CI, workflow-dependent readers return `not-evaluated` rather than `Allow` or a misleading `Refuse`. Under `X3` a required workflow law therefore reports `not-evaluated` and fails the layer; an adopter on another CI runs with `laws` off until a CI adapter exists.

Since 1.9.0, `Reader::Source` reads production Rust source facts (public items, comments, struct field reads and writes, expression comparisons, confidential buffer names, positive `cfg` target predicates and property tests) for ten laws: `H-04`, `H-08`, `H-11`, `H-12`, `H-14`, `H-15`, `H-17`, `H-19`, `H-20` and `H-48`. A file that fails to parse yields `not-evaluated` with `reason_code` `"source_unparseable"`; an empty crate scope keeps `"run_dependent"`. No source reader returns `Allow` from an unreadable or empty snapshot.

No law may claim to see author intent. `evidence_not_self_served` stays `not-evaluated` until a written pattern exists for it.

**Report.** The layer writes `rust-tops/cases.json` under the Cargo target directory: `protocol_layer` (`laws`), `judge` (`cargo-tops <version>`), `table_sha256` (the SHA-256 of the table it judged by), `passed`, and `laws`, one entry per law in table order. Each entry has `law`, `status` (`checked` or `not-evaluated`), `case`, `read`, `verdict` and `reason_code`; a checked law adds `verdict_fn`, and one not checked adds a `reason`. Under `protocol.version` `1.8.0` or later every entry also carries `required`, a boolean saying whether the law is in the class's required set. When the layer is judged, `report.json` `laws` lists the same status, verdict, reason code and (since 1.8.0) `required` for each law; otherwise it is empty.

**Instance.** The layer is `{ id: laws, tier: 0 }`; `cargo tops init` writes it `enabled: false`, and `cargo tops init --laws` writes it `enabled: true`. Neither writes a law file. Since 2.0.0 `layers[]` entries are closed objects of `id`, `enabled`, `tier`, `scope` and `config_ref`; the old `runner` key is gone and an instance carrying it is rejected by the schema. `cargo tops` is always the judge.

An adopter's gate runs no Lean. This repository checks the spec and the table in CI ([`spec/README.md`](spec/README.md)).


<!-- tops-core:begin verdicts -->
### Verdicts and Outcomes

Execution state (`layerOutcome`) and policy disposition (`lawVerdict`) are disjoint vocabularies. All enum values are lowercase hyphenated; all JSON keys and reason codes are `snake_case`.

**Layer outcomes (`layerOutcome`):**

- `pass` — the layer ran and satisfied its rules and floors.
- `fail` — the layer ran and violated a rule, floor, test, or crashed.
- `skip` — the layer is not required by the unit class (`not_in_class`) or is an optional layer turned off in config (`config_off`). It is never counted as run. Disabling a profile-required layer is a config error (exit `2`), never `skip`.
- `not-run` — the layer is required and in range, but no command or reader is mapped (`no_command`, `no_reader`) or a prerequisite input is missing (`input_missing`). It fails the gate.
- `not-reached` — the layer is required and in range, but execution stopped due to an upstream failure (`upstream_failed`) or fail-fast (`fail_fast`). It fails the gate.
- `vacuous` — subject scoping ran before tool preflight and found an empty subject (`empty_subject`). It is non-failing and never counts as a pass for a law.
- `tool-missing` — a required mapped tool is absent from `PATH` (`tool_missing`). Exit `3`.
- `tool-mismatch` — a mapped tool version or digest disagrees with the lockfile (`lock_mismatch`). Exit `2`.
- `not-evaluated` — an external environmental impossibility outside project control prevented execution (`external_unreachable`). Exit `3`.

An exemption is recorded separately (`exemption_applied`, `exemption_live`, `exemption_expires`) rather than replacing the raw execution outcome.

**Law verdicts (`lawVerdict`):**

- `allow` — the rule is satisfied.
- `ack` — a soft rule is violated with a valid, unexpired acknowledgement. Never counted as `allow`.
- `ack-missing` — a soft rule is violated without a valid acknowledgement. Fails the gate.
- `refuse` — a hard law is violated. Fails the gate.
- `not-evaluated` — the law could not be judged. Fails the gate if and only if the law is required for the requested class and tier.
- `ratchet-held` — a law finding held within an existing ratchet debt ledger entry. Non-failing and never counted as `allow`.
<!-- tops-core:end verdicts -->

---

## 4. Crate classes and default tightness

Set `crate.class` in the instance file. Defaults below are the starting gate set. Tighten; do not loosen without an exemption.

| Class | Line cov | Region cov | CRAP cap | Mutation kill / unexplained | Property | Fuzz | Miri | Kani | Callgrind |
|---|---|---|---|---|---|---|---|---|---|
| `library-core` | 95 | 90 | 6 | 95% / 0 on diff | required on pure functions | optional | if unsafe | kernels | hot paths |
| `library-util` | 90 | 85 | 6 | 90% / 0 on diff | encouraged | no | if unsafe | no | optional |
| `parser-codec` | 95 | 90 | 6 | 95% / 0 | required (roundtrip) | **required** | if unsafe | framing kernels | decode hot path |
| `concurrency-runtime` | 90 | 85 | 8 | advisory + loom | required (ordering) | no | required | selected | hot paths |
| `unsafe-kernel` | 95 | 90 | 6 | 95% / 0 | required | encouraged | **required** | **required** | required |
| `ffi-bridge` | 90 | 85 | 8 | 90% / 0 | optional | required on inbound bytes | required | optional | optional |
| `binary-cli` | 80 lib / journeys 100 | 75 | 8 | diff only | flags/parse | parse path | no | no | no |
| `binary-service` | 85 | 80 | 8 | diff + domain | protocol invariants | public codecs | if unsafe | no | p50 handlers |
| `no-std-embedded` | 90 | 85 | 6 | 95% / 0 | required | optional | required | kernels | size + cycle |
| `proc-macro` | 85 + compile-fail | n/a branch | 8 | trybuild is the mutant analog | optional | no | no | no | no |
| `workspace-root` | inherits per-package | | | | | | | | |

**`check` holds an instance to its class (since 1.3.0).** `cargo tops check` fails an instance when:
- a floor is looser than the class profile in `profiles/`: `gates.coverage.line_min_pct` and `region_min_pct`, the CRAP cap `gates.crap.threshold` (a maximum may not rise), and `gates.mutation.kill_rate_min_pct` and `unexplained_survivors_max`. A floor that is missing counts as looser. A live, dated exemption (§19) for the floor's layer (`coverage`, `crap` or `mutation`) whose `path` covers the whole crate lifts the failure. The path is `**`, `./**`, `**/*`, `.` or `./`, and the record names no `symbol`. An exemption for part of the crate, for one symbol, or an expired one does not.
- a layer the class requires is disabled or absent: `security-advisory` for every class, and each layer a class profile marks `required` (§4 table), except `acceptance`, which no class requires until it has a runner.

Each message names the file, the key, the class value and the one-line fix.

**`crate.hot_paths` resolution (since 2.1.0).** When `crate.hot_paths` is non-empty, both `cargo tops check` and the `gate` preflight resolve every entry to exactly one production Rust function (the same `Scope::production` file set as coverage, skipping `tests/`, `benches/`, `examples/`, `exclude_globs` and symlinks, and skipping `#[cfg(test)]`/`#[test]` and `#[cfg(kani)]`/`#[kani::proof]` items). Entries are file-qualified (`<rel>.rs::<symbol>`, relative to the gate directory, with `.`/`/` normalized and absolute paths or `..` escapes rejected), or crate/module-qualified (`crate::<mod>::<fn>`, `<mod>::<fn>`, `crate::<mod>::Type::method`, unique `Type::method`, unique bare `<fn>`, including trait default methods). Empty entries or segments, whitespace, wildcards (`*`), generics (`<...>`), `self`/`super`, duplicates, ambiguity (error names sorted candidates), non-function items, test-only or Kani-only symbols, symlinks, excluded paths, and unparseable/non-UTF-8/unreadable production `.rs` files (`path:line: error`) fail closed with exit 2 naming `rust-tops.yaml: crate.hot_paths[i]` before any gate command runs. `hot_paths: []` passes cleanly. The example/template hot paths point at real `examples/parser-codec` symbols.

Since 1.5.0, `enforce` (§2.3) does not change what `check` requires of a class. Under `advisory`, `check` also exits 2 on a missing or malformed advisory, and warns about an expired one with exit 0 (§2.3).

Numbers are *minima*. A 40-line pure codec with a spec should sit at 100% region coverage because anything less is laziness, not philosophy.

---

## 5. Static lint and density rules (Tier 0)

### 5.1 Commands

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check
```

`cargo-deny` covers licenses, advisories, bans, sources. Pin `advisory-db` date in CI.

Under `ratchet`, and under a live `advisory` that has a ledger, the gate's clippy step is the counting form of the same command: `--message-format=json` with `-- --cap-lints warn` (§2.3). The classes' rows are the strict table (§5.7), and the floor holds every instance that sets `enforce` to them.

### 5.2 Clippy policy

Deny on every PR:

- `warnings` (rustc + clippy default)
- `clippy::correctness`
- `clippy::suspicious`
- `clippy::perf`
- `clippy::complexity` (the *simplify this* group — this is density)
- `clippy::dbg_macro`, `clippy::todo` in non-test code (allow `todo!` only under `cfg(test)` scaffolding that does not ship)

Pedantic and restriction are **opt-in per lint**, never as a group. Enabling `clippy::pedantic` wholesale produces allow-noise that hides real issues.

Recommended cherry-picks (warn, then deny once the crate is clean):

- `clippy::needless_pass_by_value`
- `clippy::trivially_copy_pass_by_ref`
- `clippy::cloned_instead_of_copied`
- `clippy::map_clone`
- `clippy::redundant_clone`
- `clippy::inefficient_to_string`
- `clippy::large_enum_variant` (then box the heavy variant, do not split the enum for the lint)
- `clippy::fn_to_numeric_cast_any`
- `clippy::undocumented_unsafe_blocks`
- `clippy::multiple_unsafe_ops_per_block`

### 5.3 Complexity lints vs CRAP

Clippy’s `cognitive_complexity` lives in **restriction** and is a coarse readability heuristic (default 25). It is *not* McCabe and must not be the CRAP input.

Use:

- **McCabe / CRAP tool** for the risk gate.
- **Clippy `too_many_lines`** as a soft density alarm, configured in `clippy.toml`:

```toml
cognitive-complexity-threshold = 12
too-many-lines-threshold = 40
too-many-arguments-threshold = 6
type-complexity-threshold = 250
```

Functions that are *tables* (big `match` on a protocol opcode, a perfect hash, a static dispatch table) may exceed `too-many-lines` if each arm is one or two lines. Mark them:

```rust
#[allow(clippy::too_many_lines)] // opcode table; arms are 1-line
fn dispatch(op: Op, s: &mut S) -> Result<(), Error> { /* ... */ }
```

That is density. A 40-line arm with nested `if` is not a table; extract it.

### 5.4 Normative density rules (production)

1. One function, one named job. The name is the spec of the job.
2. Prefer `enum` + `match` over boolean mode flags.
3. Prefer `&[T]`, `&str`, `impl AsRef<Path>` at boundaries; own only when storing.
4. No `.clone()` on a hot path without a comment that says *why the copy is required*.
5. No `Vec` when an array, `SmallVec`, or stack buffer is bounded and measured cheaper.
6. No trait object on a sealed closed set; use an enum or generics.
7. No interior mutability to dodge a borrow the design should have named.
8. `unwrap` / `expect` only when a broken invariant means a programmer bug. Message names the invariant.
9. Do not introduce a trait, builder, or middleware layer for a single call site.
10. Generics stay if they remove a branch from a hot path or enable static dispatch; they go if they exist “for flexibility.”
11. Macros only when they delete repetition that types cannot. Each macro has a compile-fail or expand test.
12. `async` is not a default. Use it when the crate waits on IO or is part of an existing runtime.
13. `unsafe` is never a performance first move. Measure, then isolate.
14. Public API surface is part of density. Every public item has a rustdoc sentence that states the contract. If you cannot write the sentence, the item should be private.
15. Deleted code is the highest-density patch. If a helper exists only for a removed feature, delete it in the same PR.

### 5.5 Test density (different rules)

Tests may repeat structure. Prefer:

- table-driven tests (`rstest`, `test_case`, or a `&[(&str, Expected)]` loop)
- one property instead of twenty examples when the property is the real claim
- `insta` only for things humans read (diagnostics, rendered help, stable IR)

Do not:

- share mutable fixtures across nextest processes (`#[serial]` does not work across nextest processes; use `test-groups` with `max-threads = 1` or isolate)
- test getters that the type system already enforces
- assert `debug` formatting unless that formatting is the product

### 5.6 `max_fn_cc` and the CRAP threshold (since 1.2.0)

`density.max_fn_cc` (default 8) is a design ceiling on any production function's cyclomatic complexity. Reviewers apply it in the `density-audit` layer. The CRAP threshold (§2) is what the gate enforces. Neither default changes here, and both hold.

CRAP is never below CC, and equals it at 100% coverage. So a function that meets a CRAP cap of 8 or less already has CC within `max_fn_cc`: under the `6` class cap, a new function that passes the gate has CC at most 6. The cap is the single `gates.crap.threshold` value (§2, §4); for new and changed code it is the tighter limit and governs, and `max_fn_cc` never loosens it.

`max_fn_cc` governs the functions the threshold does not reach. A legacy function held only by the ratchet (§2.1) can raise its CC and still lower its CRAP by gaining coverage; review holds it to `max_fn_cc`: it may not grow past CC 8, and one already past 8 may not grow. An exempted function is held to `max_fn_cc` too, except an exhaustive dispatch match (§2.2), whose `crap` exemption also covers `max_fn_cc` because density treats such a match as a table (§5.3, `allow_long_table_functions`).

### 5.7 The strict table, and `cargo tops init` (since 1.5.0)

`tops-strict` is the class-filtered lint table: a `[lints.rust]` table and a `[lints.clippy]` table, the rows at `warn`, `deny` or `forbid`, with the `[lib]` rows the class filter keeps only for library classes. Four of its clippy rows are `allow` opt-outs — `module_name_repetitions`, `must_use_candidate`, `module_inception` and `enum_glob_use` — and the floor does not require them (§2.3). It is the source of the lint floor and the table `cargo tops init` merges. It is not a group: pedantic is named lint by lint, and the rows the crate is expected to keep are named.

**The merge is a TOML edit, not a text append.**

- Every legal spelling of a lints table is found: spaced, dotted, quoted, `x.level`, and a table under a header comment. An inline table — `lints = { … }` or a nested inline `clippy = { … }` — is found and refused with exit 2: the merge edits a table, and it does not rewrite one. A key the crate already sets is never rewritten, except a bare `clippy::all` group (a string level, or an inline table with no `priority`), which gains `priority = -1` while keeping its exact level so the merged explicit rows do not collide with Cargo's lint priority check; a present key below the table's level is reported, and left for its owner.
- The file's comments and line endings survive, a leading byte-order mark is kept, and the merged text is parsed before it is written. A manifest that cannot be read or merged into is refused, with nothing written.
- Rows the class filter drops for an application class (`missing_docs`, `print_stdout` and the other `[lib]` rows) are not merged; the library-only rows are merged whole for a library class.

**Placement follows cargo.**

- A virtual workspace root takes `[workspace.lints]`.
- A root that is also a package takes `[workspace.lints]` for its members, and `[lints] workspace = true` for itself: cargo applies `[workspace.lints]` to a package only through that line, the root package included.
- A member of a root whose manifest carries the table gets `[lints] workspace = true`, one line. A member whose root has no table gets nothing written, in the member or in the root: `init` prints a note naming the line for the member's own manifest, and says to run `init` in the root first. Adding the line alone, before the root has a table, makes cargo refuse the crate.
- A member that already owns `[lints]` tables keeps them: a deferred member is complete, and a second run writes nothing.
- A member never edits the root. An excluded crate, an own-workspace crate, and a symlinked crate are standalone. A crate under a workspace root that is in neither the member list nor `exclude` is not: cargo refuses it ('current package believes it's in a workspace when it's not'), and `init` exits 2 with cargo's error until it is listed or excluded.

**`init` is all or nothing.** Every file's bytes, the merge included, are computed and validated before the first write. Each target is staged beside itself in a fresh temporary file and renamed into place; a refusal, a read-only directory, a read-only file, or a failed rename restores every target already renamed and removes every directory this run created, so a failed run leaves the tree exactly as it was, with the same modes. A directory where a target belongs stops the run, with `--force` and without it. Temp files are created exclusively, so a file the crate already holds at a temp name is never touched, and a replaced file keeps its permission bits.

---

## 6. Unit, doc, integration, acceptance (Tiers 0–1)

### 6.1 Runner

```bash
cargo nextest run --workspace --all-features --profile ci
```

Why nextest: per-test process isolation, retries, slow-test detection, JUnit, archives. Configure `.config/nextest.toml`.

```toml
[profile.ci]
retries = 0
fail-fast = false
slow-timeout = { period = "30s", terminate-after = 3 }
status-level = "fail"

[profile.ci.junit]
path = "junit.xml"
```

Retries are **forbidden** on unit and property tests. A retry that makes a race “pass” is a lie. Retries may exist only on known-flaky *external* integration (networked third party), listed in exemptions.

### 6.2 Unit tests

Location: same module, `#[cfg(test)] mod tests`, or `src/.../foo/tests.rs` if the module is large. Do not create `src/lib.rs` dumping grounds.

Each unit test names **one behavior**:

```rust
#[test]
fn parse_rejects_truncated_varint() {
    assert_eq!(parse_varint(&[0x80]), Err(Error::Truncated));
}
```

Not `test_parse_varint_1`.

When the behavior is a grid of inputs, one test + table:

```rust
#[test]
fn sign_extend_4bit() {
    const CASES: &[(u8, i8)] = &[(0x00, 0), (0x07, 7), (0x08, -8), (0x0F, -1)];
    for &(in_, out) in CASES {
        assert_eq!(sign_extend_4(in_), out, "in={in_:#x}");
    }
}
```

That is fewer lines and a stronger spec than four functions.

### 6.3 Doc tests

Public functions with a non-obvious contract get a rustdoc example that compiles. Doc tests are not a coverage strategy; they are API documentation that happens to run. Do not stuff property tests into rustdoc.

```bash
cargo test --doc --workspace --all-features
```

### 6.4 Integration tests

`tests/*.rs` — crate-public API only. One file per *journey*, not per function.

### 6.5 Acceptance tests

Acceptance is an **oracle the implementation is not allowed to see**.

Forms that count:

- Gherkin / rstest given-when-then against a public binary (`assert_cmd` + `predicates`)
- a second, slower, obviously-correct implementation used only in tests (differential)
- a fixture corpus with expected hashes / decoded structures checked into `tests/corpus/`
- protocol traces: bytes in, state out

Uncle Bob’s point stands: agents cannot see the screen and will satisfy the tests they are given. If the product is a CLI, acceptance must run the binary. If the product is a library, acceptance is the public-API oracle, not the private helper.

```rust
// tests/accept_encode.rs
use assert_cmd::Command;

#[test]
fn encode_empty_emits_single_zero_block() {
    let mut cmd = Command::cargo_bin("enc").unwrap();
    cmd.write_stdin("").assert().success().stdout(predicates::ord::eq(&[0u8][..]));
}
```

#### 6.5.1 What the gate reads

The gate runs the `acceptance` layer the way it runs `property` (§9.5): the same nextest command, narrowed to the tests it selects by name, with its own filter `gates.acceptance.test_filter` (default `acceptance`). A test counts for the layer when one `::`-separated segment of its nextest name starts with the filter, so `acceptance_encode` and `journeys::acceptance_encode` count and `an_acceptance_helper` does not. When the layer takes the coverage run instead of running itself, it passes only if that run's JUnit report holds a passed test that matches. In an instance that declares 1.6.0 or later, a live `acceptance` record excuses a missing matching test exactly as a `property` record does (§9.5, §19).

### 6.6 Compile-fail / UI (proc-macros, tricky APIs)

`trybuild` or `ui_test`. These are the mutation tests of the type system: if a change makes an intended failure compile, the suite must go red.

The gate runs `compile-fail` the way it runs `property` (§9.5): nextest narrowed to the tests it selects by name, with its own filter `gates.compile_fail.test_filter` (default `compile_fail`; the YAML key uses an underscore while the layer id stays `compile-fail`). A test counts when one `::`-separated segment of its nextest name starts with the filter, so `compile_fail_ui` and `ui::compile_fail_case` count and `a_compile_fail_helper` does not. With a qualifying coverage run the layer passes only if that run's fresh JUnit report holds a matching passed test; otherwise it runs its own selected nextest command (`--no-tests=fail`, exit 4 when nothing matches), so an empty selection fails closed and is never vacuous. A matching test that fails, a missing or stale report, and any other failure are `fail`; a live whole-crate `compile-fail` presence record excuses only `NO_MATCH` (§19).

### 6.7 Snapshots

`insta` for diagnostics, help text, pretty IR. Snapshots are reviewed artifacts. Never snapshot a full `Debug` of an unstable struct to “get coverage.”

The gate runs `snapshot` with the same rule and its own filter `gates.snapshot.test_filter` (default `snapshot`): tests named with a `::` segment starting with `snapshot` count, coverage-credited runs require a matching passed test in the fresh JUnit report, and out-of-range coverage runs the selected nextest command with `--no-tests=fail`. No match without a live `snapshot` presence record fails; stale or missing evidence fails closed (§9.5, §19).

---

## 7. Coverage (Tier 0)

### 7.1 Tool

**`cargo-llvm-cov`** wrapping `-C instrument-coverage`. Do not use tarpaulin as the gate; source-based LLVM coverage is the accurate method.

```bash
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov --locked

cargo llvm-cov nextest --workspace --all-features \
  --lcov --output-path target/coverage/lcov.info \
  --fail-under-lines 90
```

HTML for humans: `cargo llvm-cov --html`.  
JSON for machines: `cargo llvm-cov --json --output-path target/coverage/cov.json`.

Branch and MC/DC coverage exist behind unstable flags (`--branch`, `--mcdc`) and have crashed on some async code. Protocol rule:

- Gate on **line** and **region** on stable.
- Collect branch on nightly when it works for the crate; never block a PR on a tool SIGSEGV.
- Do not enable branch coverage as a vanity number if the report is wrong on `async`/desugared state machines.

### 7.2 What to exclude

Default ignore:

- `tests/**`, `benches/**`, `examples/**`
- `target/**`
- generated files (`*.pb.rs`, `OUT_DIR`)
- `#[cfg(test)]` modules

Do **not** exclude production error paths. Untested `Err` arms are how CRAP should fire.

### 7.3 Per-file floors

A workspace average of 95% with one 20% file is a lie. Use `--fail-under-file-lines` or `cargo-coverage-gate` so every production file meets the class minimum, except files listed in exemptions.

### 7.4 How coverage interacts with CRAP

CRAP consumes the LCOV map. Functions with no coverage records score as 0% covered (pessimistic). That is intended: a new function that no test reached is automatically CRAPpy if it has any branching.

### 7.5 How the gate judges the floors (since 1.2.0)

`cargo tops gate` runs the suite once under `cargo llvm-cov nextest --workspace`, writes the LCOV for the native CRAP engine, and writes a per-file summary with `cargo llvm-cov report --json --summary-only`. The run is workspace-wide on purpose: a test in any member counts for the code it reaches, and the one run stands for `unit`, `integration`, and `property`.

The floors judge only the instance's crate. Its root is the directory of the package `crate.name` names, found from the gate directory's `Cargo.toml` or from `cargo metadata`, and otherwise the gate directory itself. A file outside that root belongs to another crate and is not judged by this instance. Inside it, a file is production unless a glob in `gates.coverage.exclude_globs`, or one of `tests/**`, `benches/**`, `examples/**`, matches it. A glob matches the path relative to the crate root or any trailing part of it that starts at a directory, so `tests/**` also leaves out `src/tests/`, as `cargo llvm-cov` does.

The gate fails when the crate's line or region total over its production files is below `line_min_pct` or `region_min_pct`, and lists every production file below `per_file_line_min_pct` that no live `coverage` exemption names. A floor that is absent or `null` is not judged. A floor is met at exactly its value. A report that holds none of the crate's production files fails, because its floors cannot be judged.

Since 1.5.0, `enforce` selects whether the debt ledger (§16.1) may excuse a missed floor (§2.3). Under `hard`, and when `enforce` is omitted, it may not. Under `ratchet`, a crate line total, crate region total or production file below its floor passes when the ledger holds it and the current percent is at least the recorded value minus 0.01. A floor that is absent or `null` is still not judged. Under a live `advisory` the judgment is the same where there is a ledger, and a missed floor or a drop is reported and does not change the exit code.

### 7.6 Patch coverage on changed lines (since 1.10.0)

`gates.coverage.patch_line_min_pct` is an optional number from 0 to 100. It is not derived from `line_min_pct` and is omitted by default, so an existing 1.9.0 instance validates and gates as before. When it is set, the coverage layer plans a patch-diff step after the coverage commands:

```bash
git -c core.quotePath=false diff --find-renames --unified=0 --no-color \
  --no-ext-diff "$(git merge-base "$BASE" HEAD)" HEAD > <report>/patch.diff
```

`$BASE` comes from `--base`, then `gates.base_ref`, then `origin/HEAD`, as for mutation (§8.3). Patch coverage measures committed `HEAD` against the merge base, not uncommitted working-tree edits. Whenever the patch floor is set, a missing base (even outside CI), an unresolved `--base` or `gates.base_ref`, or a failed `git merge-base`/`git diff` fails the `coverage` layer naming the sources tried and `--base` (and `fetch-depth: 0` under CI or a shallow clone). It is never a silent pass.

The diff parser reads `+++ b/<path>`, skips `/dev/null`, decodes git C-quoted paths and rename headers, and counts added lines in each `--unified=0` hunk (handling omitted counts, `,0`, multiple hunks, context, `\ No newline at end of file`, binary and mode-only entries; deleted files contribute no new lines). LCOV reading keeps `SF:` / `DA:<line>,<hits>[,<checksum>]` / `end_of_record`, merges duplicate records (a line is covered when any hit is positive), ignores `TN:`, `FN:`, `FNDA:`, `BRDA:`, `LF:`, `LH:`, `BRF:`, `BRH:`, `FNF:` and `FNH:`, and fails closed on malformed `SF:`/`DA:` lines or a record without `end_of_record`.

Both diff paths and LCOV `SF:` paths pass through the same production scope as the other floors (`Scope::production`), so `tests/**`, `benches/**`, `examples/**` and `gates.coverage.exclude_globs` are excluded before lookup. A live `layer: coverage` file or glob exemption (`Exemption::covers(rel, None)`) skips that file's patch lines; expired exemptions still fail globally (§19). For every in-scope changed production `.rs` file, changed lines are intersected with the LCOV `DA` lines (non-executable comments, blanks and declarations are ignored). If a changed production file is absent from `lcov.info`, the layer fails closed and names the file (never silently skipping uncompiled or untested code). A file's patch percent is `covered * 100.0 / total`, and a floor is met at `>= floor - 0.01`, matching §7.5. An empty diff, a pure rename, excluded-only changes, or comment-only changes yield `changed_lines: 0` and pass the patch part with `status: "empty"`; the crate and per-file coverage floors are still judged normally.

The patch floor binds in full under `enforce: hard` (and omitted `enforce`) and `enforce: ratchet`: changed lines are new code, and Baseline v2 has no patch fields and forbids line numbers (§16.1). Under a live `enforce: advisory`, the same problems and `judged.patch` fields are recorded and the existing advisory masking applies (`ok: false`, `enforced: false`, exit 0); an expired advisory still fails. Each failing file emits one problem line with missed `path:line` values sorted lexicographically:

```text
coverage: <rel> patch coverage <X.XX>% (<cov> of <tot> changed lines) is below gates.coverage.patch_line_min_pct <floor>; missed <path:line>, ...
```

The same line appears in stdout and `report.json` `problems`. `layers[coverage].judged.patch` holds `{ floor, changed_lines, covered_lines, pct, missed, base, base_source, status }` with `status` one of `judged`, `empty` or `not-evaluated` and `missed` a sorted list of repo-relative `path:line` strings.

---

## 8. Mutation testing (Tier 1)

### 8.1 Tool

**`cargo-mutants`** (current line as of 2026-06: v27.x). `mutagen` is unmaintained. Research tools (mutest-rs and similar) may be faster; they are not the protocol default until they are a `cargo install` with a stable report format.

```bash
cargo install --locked cargo-mutants
cargo mutants --version
```

### 8.2 What it does

1. Copy tree, run unmutated baseline (`cargo test` / nextest).
2. Apply AST-level mutants (function-body replacement by return-type default, operator swaps, match-arm removal, `NonZero` edge values, etc.).
3. Rebuild and run tests per mutant until fail or timeout.
4. Report **caught / missed (survived) / unviable / timeout**.

Coverage says a line ran. A survivor says no test *cared*.

### 8.3 PR gate (normative)

On every PR that touches `src/`:

```bash
git diff "$(git merge-base "$BASE" HEAD)" HEAD --unified=0 > /tmp/pr.diff
cargo mutants --test-tool nextest --in-diff /tmp/pr.diff -j 2 -- --skip ignored
```

The mutation layer runs nextest's `[profile.default]` and skips doctests. It needs both `cargo-mutants` and `cargo-nextest` on `PATH` before the diff runs, and `rust-tops.lock` pins both. `.cargo/mutants.toml` sets `test_tool = "nextest"`, so a direct `cargo mutants` invocation runs the same test tool as the gate.

`$BASE` is the PR's base ref, such as `origin/main`. `cargo tops gate` takes it, in this order:

1. `--base <ref>`.
2. `gates.base_ref` in `rust-tops.yaml`.
3. `origin/HEAD`, the remote's default branch.

The first source that is set wins. A ref that is named by the flag or the key and does not name a commit fails the layer, and the failure names the ref. The diff is from `git merge-base <base> HEAD` to `HEAD`. The report names the base and its source (`flag`, `key` or `origin/HEAD`).

`CI` counts as set when it is not empty and is not `0` or `false` (in any case). When no source gives a base, the layer is `fail` if `CI` is set. The report's `detail` and the gate's problem line name `fetch-depth: 0` and `--base`: a checkout that never fetched the base must not read as a clean diff. When `CI` is not set, the layer is `vacuous`, and the detail lists each source tried. A base that resolves but shares no history with `HEAD`, as in a shallow checkout, fails the diff and names `fetch-depth: 0` too. CI workflows pass `--base "origin/${{ github.base_ref || github.event.repository.default_branch }}"` from a checkout with `fetch-depth: 0`, because `actions/checkout` may not create `origin/HEAD`.

How the gate judges the layer: it removes any `mutants.out/outcomes.json` from an earlier run, runs `cargo mutants --test-tool nextest --in-diff <diff> -j 2 --output <report dir>`, and reads the `outcomes.json` that run wrote there, whatever `output` an adopter's own `.cargo/mutants.toml` sets. A diff with nothing to mutate (documentation, comments, tests, CI) makes cargo-mutants 27.1.0 exit 0 and write no `mutants.out`; it says `Diff changes no Rust source files` or `No mutants to filter` on stderr. Exit 0 with no file passes as zero mutants only when the run printed one of those lines; any other missing file fails. The file must be in the shape cargo-mutants 27.1.0 writes; another release, a missing field, an outcome the gate does not know, a failed baseline, or totals that disagree with the listed outcomes (`total_mutants` included) fail the layer and name `outcomes.json`. Exit 2 with no missed outcome listed, and exit 3 with no timeout listed, fail too. cargo-mutants exits 2 when mutants were missed and 3 when some timed out; the gate treats 0, 2 and 3 as a finished run and judges it from the file, and any other exit is a failed command. Survivors are explained per function (§19): a missed mutant inside a function is explained only by a live `layer: mutation` exemption whose `symbol` names that function and whose glob covers its file, and one in no function (`function: null`) only by a live record with no `symbol` whose glob covers its file. Timeouts and unviable mutants are counted and reported; they are not survivors. The layer fails when the survivors nothing explains exceed `gates.mutation.unexplained_survivors_max`, and the problem names each of them. `kill_rate_min_pct` is a floor `check` compares with the class profile; the gate does not judge it. The mutation row's `judged` carries `caught`, `missed`, `explained`, `unexplained`, `timeouts`, `unviable` and `unexplained_survivors_max`, beside `base`.

Pass criteria:

- baseline green
- **0 unexplained survivors** in the diff (`unexplained_survivors_max`)
- kill rate on examined mutants ≥ class minimum (see §4; declarative)

A survivor is explained when a live `layer: mutation` exemption names its function (§19), and the record gives the reason: the mutant is equivalent (`x + 0`, `x | 0` on a proven-zero, debug-only formatting), or a named test covers the behaviour. `#[mutants::skip]` at the tightest scope (expression, then function, never file) with the same reason takes an equivalent mutant out of the run, so it is never a survivor to explain.

```rust
#[mutants::skip] // equivalent: trailing comma in this macro has no runtime effect
```

Skipping a whole module because “mutation is slow” is not an explanation.

### 8.4 Nightly / release

```bash
cargo mutants --test-tool nextest --workspace --jobs 4 --timeout-multiplier 2
```

Shard large workspaces with `--shard <i>/<n> --output mutants-shard-<i>`. `cargo-mutants` 27.1.0 numbers shards from 0, so the four shards are `0/4`, `1/4`, `2/4`, and `3/4` (`4/4` is rejected). The drop-in job template `jobs/mutants-nightly.yml` runs shards `[0, 1, 2, 3]` on a nightly cron and `workflow_dispatch`, uploads each shard's `outcomes.json`, aggregates caught / missed / timeout / unviable counts in a summary table, and exits non-zero if any shard failed or is missing or any mutant was missed. The kit workflow's `workflow_dispatch` also takes an optional `file` input (`type: string`, `required: false`, default empty), passed to the shard step through the `MUTANTS_FILE` environment variable: when non-empty, each shard appends `--file "$MUTANTS_FILE"`, so a manual dispatch verifies all four shards end-to-end quickly while the scheduled nightly run mutates the full workspace. Do not interpolate `github.event.inputs` directly into `run`. Do not require 100% workspace kill rate on UI glue; require it on `hot_paths` and `unsafe`.

### 8.5 Agent rule

The agent may run `cargo mutants --in-diff`. The agent may add a test that kills a survivor **if the test is derived from the spec**. The agent may not:

- weaken an assertion so the mutant is “caught” by a panic in setup
- wrap the function in `#[mutants::skip]`
- replace `==` with a looser comparison to make a flaky property pass

### 8.6 Cost control

Mutation recompiles. Keep it cheap:

- `--in-diff` on PRs
- `--file src/hot.rs` when iterating
- nextest for speed
- exclude generated code in `.cargo/mutants.toml`

```toml
# .cargo/mutants.toml
exclude_re = ["src/generated/", "/pb\\.rs$"]
examine_re = ["src/"]
test_tool = "nextest"
```

### 8.7 PR mutation budget (since 1.7.0)

`gates.mutation.pr_budget_seconds` is an optional integer of at least 1, default **600** seconds. `cargo tops gate` times the mutation layer's commands (the diff and `cargo mutants`) and compares the wall seconds with this budget. Exceeding it is advisory: the gate records `mutation_budget` in `report.json` with `budget_seconds`, `elapsed_seconds` and `within_budget` (`false` on an overrun), and prints one summary line when the mutation layer ran:

```text
mutation budget: 42.3s / 600s (within budget)
mutation budget: 645.1s / 600s (over budget — advisory; missed mutants still fail)
```

An overrun never changes the exit code. Missed mutants and kill-rate floors remain hard failures. `mutation_budget` is absent when the mutation layer did not run (a dry run, a disabled layer, or a layer above `--max-tier`). An instance that omits `pr_budget_seconds`, including a 1.6.0 instance, gets the 600-second default and validates unchanged.

---

## 9. Property-based testing (Tier 1)

Uncle Bob separately adopted property testing as a hardening layer agents can run. In Rust it is first-class.

### 9.1 Framework

Default: **`proptest`** (strategies + shrinking + seed replay).  
Acceptable: `quickcheck` for tiny crates, `arbtest` if already in tree. Do not mix two frameworks in one crate.

```toml
[dev-dependencies]
proptest = "1"
```

### 9.2 When required

Required for crate classes `library-core`, `parser-codec`, `unsafe-kernel`, `no-std-embedded`, `concurrency-runtime`, and for any function that claims an **invariant** rather than an example:

- roundtrip: `decode(encode(x)) == x` (or `== canonicalize(x)`)
- homomorphism: `f(a).combine(f(b)) == f(a.combine(b))`
- idempotence, commutativity, monotonicity
- bounds: `0 <= idx < len` after a successful parse
- inverse pairs: `compress`/`decompress`
- scheduler: “cancelling a task means it does not run after the cancel point”

### 9.3 Shape

```rust
proptest! {
    #[test]
    fn varint_roundtrip(n in 0u64..=u64::MAX) {
        let mut buf = Vec::new();
        encode_varint(&mut buf, n);
        let (got, rest) = decode_varint(&buf).unwrap();
        prop_assert_eq!(got, n);
        prop_assert!(rest.is_empty());
    }
}
```

Rules:

- Assert **properties**, not “does not panic” alone (panic-freedom is a bonus, not the claim).
- Persist failing seeds (proptest does this under `proptest-regressions/`). Those files are source.
- CI cases: 256 (default-ish) is acceptable; nightly: 1024–4096 on core parsers.
- Range the strategy at the *domain*, not `any::<Vec<u64>>()` if the function only accepts 32-byte keys.
- Independent oracle when possible: a slow encode in the test module, written to be obviously correct, compared against the fast path. The oracle is allowed to be verbose. The production path is not.

### 9.4 Interaction with mutation

A good property kills operator mutants that example tests miss (`<` vs `<=`, off-by-one on max). If a survivor is an inequality on a bound, add a property at the bound, do not add a single magic example unless the bound is a spec constant.

### 9.5 What the gate reads

`gates.property.test_filter` (default `property`) names the tests that count as property tests: a test counts when one `::`-separated segment of its nextest name starts with the filter. The `property` layer passes only on a passed test that matches.

- **It runs itself** when no coverage run is credited. Its command is the shared nextest run with `-E 'test(/(^|::)<filter>/)'` and `--no-tests=fail`, so a filter that selects nothing fails the layer. A filter is letters, digits and underscore only (`^[A-Za-z0-9_]+$`), so it is a plain regex literal and needs no escaping. `check` refuses any other value, and the gate exits 2.
- **It takes the coverage run** when its command carries `--workspace`, `--all-features` and `--profile ci`. The coverage run must also have written a nextest JUnit report, holding at least one passed test that matches. The gate reads the file where nextest wrote it: the workspace root from `cargo metadata`, then nextest's `[store] dir` from `.config/nextest.toml` (default `target/nextest`), then `ci/<path>` with `path` from `[profile.ci.junit]`. `CARGO_TARGET_DIR` and `build.target-dir` do not move it. A report dated before the credited run began, or in the future, was not written by that run, so it is stale and not evidence; the gate never deletes it. No match, only failed or skipped matches, no report, or a stale report is `fail`. The report's `detail`, the failure line and `problems` all name the filter, the path read (relative to the workspace root), and the fix.
- **The same rule** applies to the whole workspace, not to one crate, so credit equals running.
- **A dated exemption** (since 1.6.0, §19). In an instance that declares 1.6.0 or later, with a live `property` record, finding no matching test is not a failure: the verdict is `exempt`, and the line on stdout, the row's `detail` and the summary name the record. It is found in the same two places: the layer's own run selects no test (`cargo nextest` exits 4), or the credited run's report holds none that matches. Only absence is excused. A matching test that fails or is skipped, a missing or stale report, and a failed coverage run are `fail` as before. Because the search covers the whole workspace, a matching test in any member passes the layer, and the record then has nothing to excuse.

The same keys exist for `acceptance` under `gates.acceptance` (§6.5.1), for `snapshot` under `gates.snapshot` (§6.7) and for `compile-fail` under `gates.compile_fail` (§6.6; underscore YAML key, layer id `compile-fail`). Each selecting layer has the same run-itself, coverage-credit, JUnit-freshness, fail-closed `NO_MATCH` and dated presence-exemption rules.

---

## 10. Fuzzing (Tier 3)

### 10.1 Where

Every boundary that turns **untrusted bytes** into structure: parsers, decoders, signature frames, compression, config files, wire protocols, `FromStr` on untrusted input.

```bash
cargo install cargo-fuzz
cargo fuzz init
cargo fuzz run decode_frame -- -max_total_time=30   # PR smoke
```

### 10.2 Target shape

```rust
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(frame) = parse_frame(data) {
        let mut out = Vec::new();
        encode_frame(&mut out, &frame);
        let again = parse_frame(&out).expect("roundtrip");
        assert_eq!(frame, again);
    }
});
```

A fuzzer that only checks “no panic” is acceptable as a *crash* net. Prefer a roundtrip or differential assert once parse succeeds.

### 10.3 Cadence

- PR: 30–60 s smoke on each target touched by the diff (or all targets if few).
- Nightly: hours, corpus checked in or stored as CI cache.
- Crashes become regression unit tests (minimized input in `tests/corpus/`).

Fuzz is not a substitute for CRAP or mutation. It is the layer that finds the input nobody wrote down.

### 10.4 What the gate runs

`gates.fuzz.engine` (default `libfuzzer`) selects the engine; only `libfuzzer` is implemented, and `afl` or `honggfuzz` fails closed with exit 2 naming the unsupported engine. `gates.fuzz.pr_smoke_seconds` (default `30`) is the `-max_total_time=<sec>` budget. When `fuzz` is enabled at or below `--max-tier`, the applying lock's `[notes] nightly` must be a dated `nightly-YYYY-MM-DD`; missing or bare exits 2 naming `[notes] nightly` and the fix. The gate refuses a missing or symlinked `fuzz/Cargo.toml`, and a `fuzz/fuzz_targets/` directory with no `.rs` targets, as a failed `fuzz` layer (exit 1, never a vacuous skip). Otherwise it runs each target once, sorted and deduplicated: `cargo +<nightly> fuzz run <target> -- -max_total_time=<sec>`, after a `cargo +<nightly> fuzz --version` preflight; a missing `cargo-fuzz` or nightly toolchain is `tool-missing` (exit 3). `-max_total_time` failure/timeout is an infrastructure failure, never a pass.

---

## 11. Concurrency, Miri, sanitizers, Kani (Tiers 3–4)

### 11.1 loom

For crates that invent synchronization (`concurrency-runtime`, lock-free queues, custom executors):

```rust
#[cfg(loom)]
#[test]
fn mutex_is_exclusive() {
    loom::model(|| { /* ... */ });
}
```

Run under `RUSTFLAGS="--cfg loom"` in a dedicated CI job. loom explores schedules; it is not a substitute for TSan on FFI.

### 11.2 Miri

```bash
rustup +nightly component add miri
cargo +nightly miri test --lib
```

Required on any crate with `unsafe_policy != forbid` for the modules that contain `unsafe`. Write *mean* tests: zero length, odd alignment, empty slices, maximum `usize` lengths that should fail, overlapping ranges that must be rejected.

Miri is slow. Scope it: `cargo +nightly miri test --lib parse::unsafe_decode`.

**In the gate.** When `miri` is enabled at or below `--max-tier`, the dated `[notes] nightly` is validated as in §10.4. The layer preflights `cargo +<nightly> miri --version` (missing program/non-zero exit is `tool-missing`, a wrong first line is `tool-mismatch`; both are environment exit 3), then runs `cargo +<nightly> miri test --lib --workspace --all-features`. It never silently skips.

### 11.3 Sanitizers

Nightly job on FFI / alloc-heavy / `unsafe` crates:

```bash
RUSTFLAGS="-Zsanitizer=address" cargo test -Zbuild-std --target x86_64-unknown-linux-gnu
RUSTFLAGS="-Zsanitizer=thread"  cargo test -Zbuild-std --target x86_64-unknown-linux-gnu
```

AddressSanitizer for use-after-free / leaks across FFI. ThreadSanitizer for data races the borrow checker cannot see (raw pointers, C threads).

### 11.4 Kani

```bash
cargo install --locked kani-verifier
cargo kani setup
```

```rust
#[kani::proof]
fn decode_never_overflows_len() {
    let bytes: [u8; 8] = kani::any();
    let _ = decode_header(&bytes);
}
```

Use on small kernels: integer codecs, permission bitmaps, ring-buffer indices, `unsafe` slice construction from length+ptr that you already validated.

Set an unwind bound. If Kani times out, shrink the proof; do not delete it.

**In the gate.** `formal-kani` reads `gates.formal.unwind_bound_default` (default `8`) and runs `cargo kani -p <crate> --default-unwind <n>` from tier 4, scoped to the instance's package so a workspace's other crates are not compiled by Kani. Before running it requires at least one `#[kani::proof]` harness in the crate's Rust sources, including `#[cfg(kani)]` modules and skipping symlinks; zero harnesses fail the `formal-kani` layer (exit 1) naming `#[kani::proof]`, and a zero-harness exit 0 is never a pass. `kani-verifier` stays pinned at `0.68.0` and is isolated from the project's `[notes] nightly`.

---

## 12. Performance protocol (Tiers 4–5)

Density without measurement is folklore. This section is the optimization half of the suite.

### 12.1 Order of attack (normative)

1. **Algorithm / complexity** — wrong big-O dwarfs micro-tuning.
2. **Allocations and copies** — count them (`dhat`, Gungraun DHAT, `#[cfg(feature = "count-allocs")]` tests).
3. **Layout** — field order, enum discriminant, SoA vs AoS, pack wire structs explicitly.
4. **Branch regularity** — `match` on compact enums, avoid unpredictable `hashmap` on tiny closed sets.
5. **SIMD / `packed_simd` / `std::simd`** only after 1–4 and with a portable scalar fallback test.
6. **`unsafe`** last, isolated, Miri-clean.

### 12.2 Release profile (default for binaries and measured libs)

```toml
[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
panic = "abort"      # binaries; libraries should leave panic=unwind unless you own the runtime
debug = 0
strip = "none"       # keep symbols until you measure size vs debugability; strip in dist job

[profile.release-lto-fat]
inherits = "release"
lto = "fat"
```

`panic = "abort"` is a binary/dist choice, not a library default. Libraries that abort surprise embedders.

`opt-level = "z"` or `"s"` is for `no-std` size classes; gate on **size of `.text`** plus a cycle count, not on Criterion ms.

### 12.3 Local: Criterion

```toml
[dev-dependencies]
criterion = { version = "0.8", features = ["html_reports"] }

[[bench]]
name = "hot"
harness = false
```

```rust
fn bench_decode(c: &mut Criterion) {
    let bytes = include_bytes!("../tests/corpus/frame.min");
    c.bench_function("decode_min", |b| {
        b.iter(|| parse_frame(std::hint::black_box(&bytes[..])).unwrap())
    });
}
```

Always `black_box` input and use the output. Do not bench `println!`.

Criterion is **not** a CI gate on GitHub-hosted VMs. The tier-5 `bench-criterion` layer is local-only: it has no gate runner in this release and is not wired into CI; `instruction_regression_max_pct` and `estimated_cycles_regression_max_pct` stay declarative.

### 12.4 CI: Gungraun / iai-callgrind

Count instructions (`Ir`), data-cache reads/writes, estimated cycles. Fail the PR if a named hot path exceeds:

| Event | Max regression |
|---|---|
| `Ir` (instructions) | **+2%** on `library-core` / kernels; **+5%** otherwise |
| Estimated cycles | **+5%** / **+8%** |
| Heap bytes (DHAT) on a bounded fixture | **+0%** without a comment |

One-shot, environment-stable. Store baselines in `benches/baselines/` or the tool’s default `target/iai` cache that CI restores.

A regression is allowed only with a written reason in the PR (“adds constant-time compare, +4% Ir, required for A8”) and an instance-file note.

**In the gate.** `bench-callgrind` is Linux/Valgrind-only. When enabled at or below `--max-tier`, a non-Linux host or a missing `valgrind` is a `tool-missing` environment failure (exit 3) with the platform/install hint; it never silently passes and never falls back to wall-clock Criterion on macOS, so `perf_without_runner_is_not_gate` (`H-46`) stays honest. On Linux it preflights `valgrind --version` and then runs `cargo bench --workspace --bench hot`. The instruction and estimated-cycle regression keys remain declarative; the gate judges the runner's exit.

### 12.5 Density-related perf anti-patterns (deny in review)

- Returning `String` when `&str` or `Cow<str>` suffices.
- `format!` in a hot loop.
- `collect::<Vec<_>>()` only to iterate again.
- `Box<dyn Error>` on an inner loop; use a concrete `enum Error`.
- HashMap for `N ≤ 8` closed keys; use `match` or array.
- `async` function that never awaits.
- Logging on the success path at `info` inside a per-packet function.

### 12.6 Size (embedded / wasm)

Track `cargo bloat` or `twiggy` on release artifacts. A new public generic that monomorphizes across 12 types is a density and size defect unless each monomorph is required.

---

## 13. Security and supply chain

```bash
cargo deny check advisories bans licenses sources
cargo audit   # acceptable alternative for advisories-only
```

`RUSTSEC` on a crate you call in a parser or crypto path is a Tier 0 fail. Dev-only advisories may be postponed with an exemption expiry ≤ 30 days.

Pin `Cargo.lock` for binaries and workspaces that ship. Libraries published to crates.io follow crates.io lockfile norms but CI still uses `--locked`.

---

## 14. Light agent harness

This is the entire process cage. Do not add more stages unless a layer in §3 is failing.

### 14.1 Files the agent reads

- `AGENTS.md` (human-facing short form of this spec)
- `rust-tops.yaml` (instance)
- `rust-tops.lock` (tool versions)
- the module-level rustdoc contract

### 14.2 Standing orders to the agent

1. Derive tests from the stated contract, not from the current body.
2. Keep production functions small *because the domain is small*, not because CRAP yelled.
3. After implementation: `fmt`, `clippy -D warnings`, `nextest`, `llvm-cov` (CRAP runs in-process over its LCOV), `cargo mutants --in-diff`.
4. Stop when gates pass. Do not “clean up” by introducing traits, builders, or extra files.
5. If a mutant survives, add the missing assertion or property. If CRAP is high, add coverage on the risky branch or reduce real branching.
6. Do not enable extra clippy groups. Do not add dependencies for a one-liner.
7. Prefer standard library. A new crate must pull its weight in *deleted production lines* or *measured* perf/safety.

### 14.3 `AGENTS.md`

`cargo tops init` writes `AGENTS.md`. That file is the maintained harness for protocol 1.5.0. The agent runs `cargo tops check` (which resolves `crate.hot_paths` against production sources), then `cargo tops gate` (whose preflight repeats that resolution before any command). A `Refuse` fails the `laws` layer. `not-evaluated` is never a pass. Read `rust-tops/report.json` under the Cargo target directory (`$CARGO_TARGET_DIR` when it is set, otherwise `cargo metadata`'s `target_directory`). Do not turn the `laws` layer off to get a green gate. Do not pass `--fail-under-lines` unless the class floor says so and the LCOV is already nonempty.

### 14.4 The adoption record `RUST-TOPS.md` (since 1.2.0)

Every adopting repository keeps a `RUST-TOPS.md` at its root. It is the one page a reader or an agent opens to learn what the repo adopted. It records:

1. that the repo adopts this protocol, with a link to <https://github.com/Hedronite/rust-tops>;
2. the adopted protocol version and the URL of that version of this spec;
3. the `cargo-tops` version the gate uses;
4. each crate's class and thresholds, one row per `rust-tops.yaml`, taken from that file's `gates`;
5. how to run the gate locally;
6. where the CRAP baseline lives and how to refresh it;
7. every exemption in force;
8. known deviations from this protocol.

The template is [`config/drop-in/RUST-TOPS.md`](config/drop-in/RUST-TOPS.md). `cargo tops init` writes it beside the instance, with items 2–4 and 6 filled from that instance. When `init` runs in one crate's directory of a larger repo, move its row into the root record and delete the copy. Keep it current when an instance, an exemption, or the baseline path changes. A record that disagrees with a `rust-tops.yaml` is wrong; the instance wins.

### 14.5 The tool lock (since 1.4.0)

`rust-tops.lock` pins the tools the gate runs, under `[tools]`. A pin the gate does not check is only a comment, so the gate asks each tool for its version and compares the answer with the pin.

**Which file (since 1.6.0).** The gate reads the `rust-tops.lock` in the crate's directory. A workspace member with none reads the nearest one above it, up to the workspace root and never above; `cargo tops lock`, `cargo tops check` and `cargo tops version` resolve the nearest lock the same way. The laws find a toolchain file and `.github/workflows` the same way, and `cases.json` names the file each law read. A directory's own file always wins.

**The lock.** A pin is a string of dot-separated digits, such as `0.9.0` or `0.9`. A `[tools]` value that is not a string, a `tools` that is not a table, a pin of a tool that is not dot-separated digits, and a lock with no `[tools]` table (a misspelt `[tool]` header, say) are errors that name the key or the table: exit 2 in `cargo tops lock`, in `cargo tops check` and in the gate. So is a lock file that cannot be read (a directory, not UTF-8, no permission). A lock file that is not there pins nothing.

**What is asked.** One row per tool. The first line of the output is read, and the version is the first word after the tool's name. Each ask has 10 seconds in all, its output included. It runs in a process group of its own, and one that runs past the limit is killed with everything it started.

| Lock key | Asked | Line starts with |
|---|---|---|
| `rustc` | `rustc --version` | `rustc ` |
| `clippy`, `rustfmt` | judged by the toolchain: `rustc --version`; `cargo clippy --version` and `cargo fmt --version` must also exit 0 | `rustc ` |
| `cargo-nextest` | `cargo nextest --version` | `cargo-nextest ` |
| `cargo-llvm-cov` | `cargo llvm-cov --version` | `cargo-llvm-cov ` |
| `cargo-mutants` | `cargo mutants --version` | `cargo-mutants ` |
| `cargo-deny` | `cargo deny --version` | `cargo-deny ` |
| `cargo-fuzz` | `cargo fuzz --version` | `cargo-fuzz ` |
| `kani-verifier` | `cargo kani --version` | `Kani Rust Verifier ` |
| `nushell` | `nu --version` | (the version alone) |

Keys that name a library or a runner (`proptest`, `criterion`, `callgrind-runner`) are not tools on `PATH`: they print `skipped`. A legacy `cargo-crap` key is an optional row: it is still read and validated as a pin, never required at any tier, and `doctor` lists it as `not needed at tier 1`. Any other key is not a tool this protocol knows (a misspelt one, say): `lock --verify` (at any `--max-tier`) and `lock --write` print `unknown`, and the gate prints a warning naming the key (since 1.5.0 also listed in `report.json` `warnings`), and none of them checks it. When a layer that runs needs a tool that has no pin while such keys exist, the gate's warning names both. The exit code is not changed.

**Matching.** A first word after the tool's name that is digits and dots is the version (a trailing dot goes). A pin matches when its dot-separated parts are the first parts of the version found: `0.12` matches `0.12.0` and `0.12.3`, and does not match `0.120.0`; `0.12.3` does not match `0.12`. A pre-release or a build (`0.9.0-rc.1`, `1.99.1-nightly`, `0.9.0+abc`) matches no pin, and the whole word is named as found. A line that does not have the shape above is a mismatch and is named as found; empty output reads `no version line`. A command that cannot be run, does not exit 0, or runs past the limit is a missing tool, and the line names the command and how it failed (`exited 101`, `timed out`).

**In the gate.**
- Before the commands of a layer that runs a command, the gate asks each pinned tool that layer needs, once per gate. The layers and tools are: `static-lint` (`rustc`, `clippy`, `rustfmt`, `cargo-deny`), `unit`, `integration`, `property`, `acceptance`, `snapshot` and `compile-fail` (`cargo-nextest`), `doc` (`rustc`), `coverage` (`cargo-llvm-cov`, `cargo-nextest`), `security-advisory` (`cargo-deny`), `mutation` (`cargo-mutants`, `cargo-nextest`), `fuzz` (`cargo-fuzz`) and `formal-kani` (`kani-verifier`). `miri` and `bench-callgrind` use the dated nightly toolchain and `valgrind` respectively, which have no `[tools]` row; their preflights fail as `tool-missing`/`tool-mismatch` exit 3.
- A tool that prints another version fails its layer with the verdict `tool-mismatch`. The layer's `detail`, its problem and the line on stdout carry the same words: `mismatch <tool>: pin <pin>, found <found>`. The kind is `environment` and the exit code is 3. None of the layer's commands run.
- A tool that cannot be run is the `tool-missing` verdict, in the same words in the same three places: `missing  <tool>: pin <pin>, `<command>` <how it failed>`.
- A layer that takes another layer's run takes its verdict, `tool-mismatch` included.
- A layer above `--max-tier`, or one that is off, asks nothing. A tool with no pin in the lock is not asked. With no lock file the gate asks nothing.
- A `rust-tops.lock` that cannot be read or parsed, that has no `[tools]` table, or that holds a pin that cannot be read, when a layer in range needs a pinned tool, is a config error: exit 2.
- **Dated nightly.** When `miri` or `fuzz` is enabled at or below `--max-tier`, the applying lock's `[notes] nightly` must match `^nightly-\d{4}-\d{2}-\d{2}$`. Missing, bare (`nightly`) or unreadable exits 2 naming `[notes] nightly` and the fix (`set nightly = "nightly-YYYY-MM-DD" under [notes]`). At lower tiers or with both layers off, the field is not judged.

**`cargo tops lock --verify [--max-tier N] [--path P]`.** Reads the nearest `rust-tops.lock` at or above `P`, up to the workspace root (`P`'s own wins). It asks every tool in the lock, or, with `--max-tier`, only the tools that the enabled layers at or below `N` need (this includes `cargo-fuzz` from tier 3 and `kani-verifier` from tier 4 when those layers are enabled); with `--max-tier` and no `rust-tops.yaml` at `P`, it asks the tools of every layer in the layer table at or below `N`, so a workspace root holding only `rust-tops.lock` still verifies. When `--max-tier` is 3 or higher and `miri` or `fuzz` is enabled in range, it also validates `[notes] nightly` and prints `ok       nightly <nightly-YYYY-MM-DD> ([notes] nightly)`; missing or bare nightly is exit 2 naming `[notes] nightly` and the fix. At tier 1 this line is absent and nightly is not judged. It prints one line per tool: `ok`, `mismatch`, `missing`, `skipped` or `unknown`. A lock with an empty `[tools]` prints `nothing pinned in [tools]`. Exit 0 when none is a mismatch or missing, 2 when no lock applies, the lock cannot be read, has no `[tools]` table or holds a pin that cannot be read (or the config beside `P` exists and cannot be loaded for `--max-tier`), 3 otherwise. It never writes a file.

**`cargo tops lock --write [--path P]`.** Replaces the value of each pinned tool whose pin does not match what the tool prints now, with that release version; a partial pin that already matches is left alone, and a tool that cannot be run or prints a pre-release keeps its value. Only a plain `key = "value"` line under `[tools]` is rewritten, and comments, order, spacing and other tables are kept. Any other form of a key to be written (a quoted or dotted key, an inline table, a literal or multi-line string, a header written `[ tools ]`) is exit 2 naming the key, and the lock is not changed. A lock that is read-only (no write permission bit, such as mode `0444`) or hard-linked (`nlink > 1`) is refused with exit 2 before any tool is asked, and is not changed. The edited lock is read back before it is written, and it is written through a new temporary file of its own in the same directory, opened only if no file has that name, which is then renamed into place. It prints `wrote` only for a value it changed.

The reference workflow runs `cargo tops lock --verify` after the tools are installed and before the gate (section 17).


<!-- tops-core:begin report -->
### Report Envelope

Every run whose target directory is known writes a machine-readable report containing the `tops_core` envelope.

- `run_outcome` (`pass`, `fail`, or `not-run`) is independent of `scope_complete` (boolean) and `exit_cause` (`pass`, `gate_failure`, `config_error`, `env_error`, or `ci_policy_refusal`).
- `scope_complete` is `false` only when explicit selection flags exclude one or more layers or laws required for the requested tier and unit class. Sharding, changed-file filtering, and higher-tier release-only laws outside the requested tier do not make `scope_complete` false.
- Layer counters (`layers`) and law counters (`laws`) are mutually exclusive and cover every executed, skipped, exempt, held, refused, missing-ack, or unevaluated item.
- `problems_count` counts distinct root failures rather than cascading downstream skips or unreached items.
- Wall-clock timings live outside canonical conformance hashes.
- Unwritable report destinations or symlinked report paths fail with exit `3`.
<!-- tops-core:end report -->

<!-- tops-core:begin exit-codes -->
### Exit Codes and Execution Order

Normative precedence is `2 > 4 > 3 > 1 > 0` across five strict phases:

1. **Config and custody validation → Exit `2`:** CLI flags, schema validation, unknown keys, lockfile version or digest mismatch (`lock_mismatch`), and malformed calendar dates.
2. **Scope completeness and CI policy → Exit `4`:** when `CI` is truthy (any value other than unset, empty string, `"0"`, or case-insensitive `"false"`), refuse dry runs, incomplete required scope, and baseline writes with exit `4`. Local dry runs outside CI exit `0`.
3. **Environment and tool preflight → Exit `3`:** subject scoping runs first so empty subjects become `vacuous` rather than `tool-missing`; missing required tools, missing git/compiler, unwritable report paths, or unreachable external services exit `3`. Never masked by `advisory`.
4. **Gate and law execution → Exit `1` (or `0` under live `advisory`):** layer/floor/ratchet failures, `not-run`, `not-reached`, `refuse`, `ack-missing`, required `not-evaluated`, expired exemptions, expired `advisory`, zero-test runs, and caught top-level CLI panics exit `1`.
5. **Pass → Exit `0`.**

Workspace and shard joins combine member exit codes using the precedence lattice `2 > 4 > 3 > 1 > 0`, never numeric `max(exit_code)`.
<!-- tops-core:end exit-codes -->

> **Rust-TOPS `0.16.0` note (outside synced markers):** Protocol `2.3.0` ships the opt-in `--core-exit-codes` flag and canonical `tops_core` report envelope (Path E-1). Without `--core-exit-codes`, legacy defaults remain (`cargo tops lock --verify` exits `3` on version mismatch and `cargo tops gate` uses `0/1/2/3` without `CI=true` exit `4`); breaking default flips are deferred to Protocol `3.0.0`.

---

## 15. Repository layout

```
.
├── rust-tops.yaml                 # instance of the schema
├── rust-tops.lock                 # pinned CLI versions
├── rust-toolchain.toml            # channel = crate.msrv
├── AGENTS.md
├── RUST-TOPS.md                   # adoption record (§14.4)
├── clippy.toml
├── deny.toml
├── .cargo/mutants.toml
├── .config/nextest.toml
├── Cargo.toml
├── Cargo.lock
├── src/
├── tests/                         # integration + acceptance
│   ├── accept_*.rs
│   └── corpus/
├── tests/compile-fail/            # trybuild (if any)
├── benches/
│   ├── hot.rs                     # criterion and/or gungraun
│   └── baselines/
├── fuzz/
│   └── fuzz_targets/
├── proptest-regressions/
└── .github/workflows/rust-tops.yml
```

`RUST-TOPS.md` (the adoption record, §14.4) sits at the repo root beside `AGENTS.md`. A tracked CRAP baseline (§16) is source, and so is the debt ledger `rust-tops-baseline.json` (§16.1, since 1.5.0), which sits beside the instance.

Generated reports (`target/coverage`, mutants scratch, iai output, `target/rust-tops/cases.json`) are artifacts, not source.

---

## 16. Native CRAP engine, `crap.json`, and coverage wiring (since 2.0.0)

`cargo-crap` is decommissioned. The `crap` layer runs cargo-tops' native `syn 3.0.6` engine in-process: it reads the **same run's** `<target>/rust-tops/lcov.info` written by the `coverage` layer, walks production sources under the crate root (skipping `.git`, `target`, `vendor`, `tests`, `benches`, `examples` and `gates.coverage.exclude_globs`), joins each function's span to the LCOV `DA` lines (§2), and atomically writes the canonical `<target>/rust-tops/crap.json` (symlink-safe temp+rename, never a symlink target). `--only crap` without `coverage` exits 2. Missing, empty or malformed `lcov.info` and unreadable, non-UTF-8 or unparseable production source fail the `crap` layer closed. The same-run artifact is non-empty and read back by the gate; the engine is `H-35`/`H-42`/`H-43` clean, and `report.json` records the layer as judged in-process with no command.

Pipeline in CI, as `cargo tops gate` runs it (artifacts in `<target>/rust-tops/`):

```bash
cargo llvm-cov nextest --workspace --all-features --profile ci \
  --lcov --output-path target/rust-tops/lcov.info
cargo llvm-cov report --json --summary-only --output-path target/rust-tops/coverage.json
# the crap layer runs in-process over lcov.info and writes target/rust-tops/crap.json
```

The gate then judges the coverage floors (§7.5) and fails if any *non-exempt production* function is new and has `crap > gates.crap.threshold`, or is in the ledger and broke the ratchet (§2.1).

**`crap.json` envelope.** `{ "version": "2.0.0", "generator": "cargo-tops <package>", "entries": [...] }`, entries sorted by `(file, function, line)` with deterministic field order and a final LF; each entry carries `file`, `function`, `line`, `cyclomatic`, `coverage`, `crap`, `closures` and `tries`. Writing, parsing and writing again is a fixed point.

**`.cargo-crap.toml`.** `init` and `adopt` no longer write it and the gate never invokes `cargo-crap`. A legacy file left in a repo is ignored by the CRAP layer; its `exclude` array is still counted by the suppression census (§16.3) as `.cargo-crap.toml::exclude`.

**Baseline.** Baseline v1 (a `cargo crap` report at `target/crap-baseline.json` and the `gates.crap.baseline` key) is removed in 2.0.0. Every 2.0.0 instance requires `enforce` and uses the Baseline v2 debt ledger below. `cargo tops crap-baseline` remains only as a legacy compatibility alias that copies the last gate's `crap.json` to `target/crap-baseline.json` with a deprecation hint; the gate ignores it. A 1.x instance is rejected by the loader with the `cargo tops migrate --path <dir>` hint (or use `cargo-tops 0.11.x` for 1.x instances).

### 16.1 Baseline v2: the debt ledger (since 1.5.0)

The ledger lists only what is over the line today. It is one tracked JSON file per crate, `rust-tops-baseline.json` in the instance directory, or the path the top-level `baseline` key names, relative to that directory. Its shape is [`schema/baseline.schema.json`](schema/baseline.schema.json).

```json
{
  "version": 2,
  "crate": "demo",
  "functions": {
    "src/main.rs::main": 29.0,
    "src/parse.rs::Parser::next": 14.2
  },
  "coverage": {
    "crate_line": 87.1,
    "files": {
      "src/main.rs": 61.5,
      "src/parse.rs": 84.0
    }
  },
  "lints": {
    "src/main.rs::clippy::print_stdout": 4,
    "src/parse.rs::dead_code": 1
  },
  "suppressions": {
    "src/main.rs::allow(clippy::unwrap_used)": 2,
    "src/parse.rs::mutants::skip": 1
  }
}
```

- `version` is `2`. `crate` is the instance's `crate.name`.
- A `functions` key is `<rel-file>::<function>`: the file's path relative to the crate root, with `/` separators, then the function's name as the CRAP report writes it. The value is its CRAP score when it was recorded.
- **No line numbers**, in keys or values. A function that moves within its file keeps its entry. One that is renamed, or moves to another file, is new.
- Where several production functions of one file have the same name in the report, they share one entry, which records the highest score.
- Keys are sorted lexicographically, one entry per line. So parallel branches that change non-adjacent entries, or add entries in different gaps, merge cleanly under plain git. Changes to adjacent lines can still raise an ordinary git context conflict.
- It holds **only** non-exempt production functions over the cap (§2.3). A function at or under the cap, or covered by a live `crap` exemption, has no entry. With nothing over the cap, `functions` is `{}`.
- `coverage` is the optional record of coverage below the floors. It allows these keys and no other (`additionalProperties: false`), each optional: `crate_line` and `crate_region`, the crate totals in percent, and `files`, which maps a production file to its line percent. Every value is from 0 to 100, as measured.
- A `coverage.files` key is the file's path relative to the crate root, with `/` separators. The keys are sorted lexicographically, one entry per line, with no line numbers. A key written another way (a leading `./`, a backslash, an absolute path) matches no file.
- It holds **only** what is below its floor. A file covered by a live `coverage` exemption has no `files` entry. With every floor met, `coverage` is omitted.
- `lints` and `suppressions` are optional objects of integer counts. Each key is one entry, sorted lexicographically, one per line, and every count is at least 1: a key at 0 is a key to remove. Absent means the ratchet is not adopted for that section: the gate reports it and judges nothing. Present and `{}` means the debt is zero, and any count the run measures fails.
- A `lints` key is `<rel-file>::<lint>`: the file's path as git lists it, relative to the crate root with `/` separators, then the compiler's own code for the diagnostic — `clippy::unwrap_used`, or a rustc lint such as `dead_code`. The key is byte-exact: a leading `./`, a backslash, an absolute path or a `#L` line marker matches no file, and a count that moves to another file is a new key.
- A `suppressions` key is `<rel-file>::allow(<lint>)`, `<rel-file>::expect(<lint>)`, `<rel-file>::mutants::skip`, or `.cargo-crap.toml::exclude` (§16.3). The same byte-exact rule holds.
- `regressions` is an optional array of audit records for debt that was allowed to grow. Each has `kind` (`functions`, `coverage`, `coverage.files`, `lints` or `suppressions`), `key` (a `functions`, `lints` or `suppressions` key; `crate_line` or `crate_region`; or a `coverage.files` path), `from` (the old value, `null` for a new entry or key), `to`, `reason`, `owner` and `date` (`YYYY-MM-DD`). A record covers one rise; two identical records are refused.
- `exemptions` is an optional object reserved for the exemption ledger. No gate reads it in 1.5.0; live exemptions are read from `rust-tops.yaml` (§19).

### 16.2 `cargo tops baseline` (since 1.5.0)

`cargo tops baseline` is the writer of the ledger. All three forms take `--path` like the other commands.

**`cargo tops baseline --init`** records the first ledger from the last gate run. It records what was measured, so neither a function over the cap nor a missed coverage floor stops it:

- That run's tests must have passed.
- The `crap` and `coverage` layers, where they ran, must have passed, or have failed with their numbers judged (the row carries `judged`).
- A layer is *judged* here when the last `report.json` has it as `pass` or `fail` and the instance sets a CRAP cap, or at least one coverage floor. A judged layer needs its report: a non-empty CRAP report, or a coverage summary that holds production files of the crate.
- When `crap` was not judged, `functions` is `{}` and no CRAP report is read, so a crate that ratchets coverage alone can start a ledger. When `coverage` was not judged, there is no `coverage` object. To record a layer turned on later, delete the ledger, run the gate and init again.
- `functions` takes the non-exempt production functions over the cap. `coverage` takes `crate_line`, `crate_region` and the non-exempt `files` that are below their floors.

- `lints` and `suppressions` take the last run's counts: `static-lint` writes `lints.json` and `suppressions.json` whenever it counts (§2.3), and `--init` records both sections, always present, `{}` when the census is empty. It refuses when static-lint does not count on this instance, when the last run did not run the layer, when either artifact is missing or unreadable, and when an artifact key names a file that is not in the instance (stale artifacts from another crate).

It refuses when a test failed, when the last run was a dry run or did not complete, when a judged layer's report is missing or empty, when the ledger already exists, and under `advisory`.

**`cargo tops baseline`** refreshes the ledger, and writes **only after a passing gate**: the last run's `report.json` has `ok: true` and `exit_code: 0`, it is not a dry run, and each of `crap` and `coverage` that was judged (as above) passed. It refuses under `advisory`, and when there is no ledger.

- In `functions` it only lowers a value or removes an entry (the function is now at or under the cap, is exempt, or is gone). A function more than 0.01 above its entry, or over the cap with no entry, is refused.
- In `coverage` it only raises a value or removes an entry (the total or file now meets its floor, the file is exempt or gone, or that floor is no longer set). A value no more than 0.01 below its entry keeps the higher, recorded value, so repeated refreshes cannot move the ratchet down. A value more than 0.01 below its entry, or below its floor with no entry, is refused. An empty `coverage` object is omitted.
- A layer that was not judged keeps its part of the ledger as it is.
- In `lints` and `suppressions` a refresh only lowers a count or removes a key (the run no longer reports it). A count above its entry, or a key with no entry, is refused. An absent section is adopted whole; an adopted section is never deleted.

A refusal exits 1 and the file is not written. Failing to read the evidence exits 2: no `report.json` from a gate run, a `rust-tops.yaml` that does not parse, or a `--check` without a git base to compare. A refresh keeps the `exemptions` object and `regressions` as they are.

**`cargo tops baseline --check [--base REF]`** writes nothing. It checks that the tracked file validates and is in the form of §16.1 (version 2, no line numbers, sorted `functions`, `coverage.files`, `lints` and `suppressions` keys, one entry per line, no zero counts), then compares it, through git, with the ledger of the compared commit, which is `HEAD`, or `REF`. A `functions` entry whose score is at or under the instance's CRAP cap (§2.3) is rejected with exit 1: the ledger holds over-cap functions only. So is a `coverage` entry whose value is at or above its floor, or whose floor is not set. A `lints` or `suppressions` key at 0 is rejected: the entry is removed instead, not recorded at zero.

Every section is also compared byte for byte with the canonical form the writer produces: two-space pretty JSON, LF line endings, the field order of the struct, sorted keys one per line, and one trailing newline. A difference is reported as its first differing line with both texts, the canonical length and its git blob sha, so `git hash-object --stdin` reproduces the expected file.

**Which ledger is compared.** `--check` reads the compared commit's own `rust-tops.yaml` and takes the path from it: its `baseline` key if set, else `rust-tops-baseline.json`. A commit with no `rust-tops.yaml` has the default path; one whose `rust-tops.yaml` cannot be parsed fails the check. So a change that moves `baseline` to a new path has the new file compared with the compared commit's ledger at the old path. The file is a first ledger only when the compared commit has no ledger at its own resolved path: there is then nothing to compare, and the command says so.

**What is refused.** Debt that grew: a `functions` score greater than in the compared ledger, a `coverage` percent lower than in it, or an entry it does not have. Each fails with exit 1 unless a `regressions` record matches it on all four of: `kind` (`functions`; `coverage` for `crate_line` and `crate_region`; `coverage.files` for a file); `key`; `from`, equal to the compared commit's value, or `null` when it had no entry; and `to`, equal to the new value. The 0.01 tolerance does not apply here: any lower coverage value needs a record. Every offending key is named.

`lints` and `suppressions` are compared on the same terms. A count greater than the compared ledger's, or a key it does not have, fails with exit 1 unless a `regressions` record matches it on all four of `kind` (`lints` or `suppressions`), `key`, `from` (the compared count, or `null` when the key was absent) and `to`. Deleting a section the compared ledger adopted fails; adopting a section it lacks is accepted, and the command says so.

Without `--base` the comparison is with `HEAD`, which shows only uncommitted changes. For a pull request, pass the target branch: `cargo tops baseline --check --base origin/main`. The comparison is with that commit itself, not with the merge base, so bring the branch up to date first.

A rise is therefore recorded by hand, in the entry and in a `regressions` record, and is reviewed like any other change to a gate.

### 16.3 The suppression census (since 1.5.0)

The `suppressions` counts describe what the crate's own sources declare, not what the compiler happens to emit:

- The census reads the tracked Rust files: `git ls-files '*.rs'` in the instance, skipping `target/` and any `vendor/` path. Test files count (`tests/`, a `#[cfg(test)]` module), and `gates.coverage.exclude_globs` is not applied: a suppression in a test file is still suppression debt. Outside a git work tree there are no tracked files, the census is empty, and the gate reports that rather than counting nothing silently.
- Comments and literals are removed before counting, so a mention in a comment or a string is not a suppression. Line comments, nested block comments, string and byte-string literals, raw strings with any number of hashes, and char and byte-char literals are all removed. A lifetime (`'a`) and a label (`'outer:`) are not literals and stay.
- `#[allow(...)]` and `#![allow(...)]` count as `allow(<lint>)`; `#[expect(...)]` and `#![expect(...)]` count as `expect(<lint>)`, one per lint the attribute names. A comma-separated list counts each name, a nested `allow(...)` or `expect(...)` group is counted through, and an argument such as `reason = "..."` is not a lint.
- `#[cfg_attr(pred, attr, ...)]` counts every attribute after its predicate; the predicate can hold commas inside `all(...)`, `any(...)` or `not(...)`, so the split is by balanced parentheses.
- `#[mutants::skip]` counts as `mutants::skip`, under its file. So does the same attribute inside a `cfg_attr`.
- Each string in the `exclude` array of `.cargo-crap.toml` counts one, under the key `.cargo-crap.toml::exclude`.

The census counts the attributes a crate writes, not the suppressions clippy honours at a given level; a row the lint floor requires still has to be set (§2.3), and a suppression that hides it is the `lints` and `suppressions` ratchet's business.

---

---

## 17. CI matrix (reference workflow)

Jobs are separated so a 90-minute Miri run cannot hide a 20-second clippy fail.

The drop-in workflow is a **two-job floor**: `msrv` and `tops-gate` (plus any class-specific tier-2+ overlay jobs: `fuzz-smoke`, `miri`, `kani`, `callgrind-hot`). `tops-gate` installs the `cargo-tops` release binary pinned by `CARGO_TOPS_VERSION: "<workspace-version>"` after verifying both `SHA256SUMS` and its GitHub build-provenance attestation (`gh attestation verify --repo Hedronite/rust-tops --signer-workflow Hedronite/rust-tops/.github/workflows/release.yml`), mapped from `Linux-x86_64` to `x86_64-unknown-linux-gnu` and `Darwin-arm64` to `aarch64-apple-darwin` and failing closed on any other platform. Adopter CI never compiles `cargo-tops`. The job then runs `cargo tops lock --verify --max-tier 1` and `cargo tops gate --max-tier 1 --base ...`; the gate itself is the single lint/test/coverage authority (no separate `cargo clippy -- -D warnings` job conflicts with `enforce: ratchet`).

A workspace of two or more members generated by `cargo tops adopt` emits `msrv`, a `tops-gate-member` matrix over the sorted member paths (`fail-fast: false`, `matrix.member`, the same attested installer, and `cargo tops lock --verify --max-tier 1 --path "${{ matrix.member }}"` followed by `cargo tops gate --max-tier 1 --path "${{ matrix.member }}" --base ...`), and a lightweight `tops-gate` fan-in aggregator (`needs: [tops-gate-member]`, `if: always()`, exiting non-zero unless `needs.tops-gate-member.result == 'success'`) that keeps the single required check name. Class overlays any member needs are appended once.

Legacy six-job workflows (`fmt-clippy-deny`, `nextest`, `msrv`, `feature-matrix`, `coverage-crap`, `tops-gate`) remain valid and keep every adopter law passing, because `H-52`'s floor jobs are `tops-gate` and `msrv` and both are present in legacy and new workflows. The workflow fact readers are gate-aware without changing the 53-law table:

- `ci_matrix_matches_class` (`H-06`): a workflow running `cargo tops gate` satisfies the tier-0/1 baseline keywords (`clippy`, `nextest`, `coverage`), while class-specific tier-2+ keywords (`fuzz`, `miri`, `kani`, `callgrind`, `loom`) still require their jobs.
- `fmt_is_tier0` (`H-22`): satisfied by a direct `cargo fmt ... --check` segment or a `cargo tops gate` segment when `static-lint` is enabled at tier 0 with `fmt_check` not off.
- `msrv_enforced` (`H-24`): unchanged; the `msrv` job satisfies it in single-crate and multi-member workflows.
- `clippy_toolchain_pinned` (`H-25`): without a toolchain file, a job running `cargo clippy` or `cargo tops gate` must install a versioned toolchain.
- `coverage_features_match_workspace` (`H-45`): a `cargo tops gate` workflow with no conflicting separate `cargo llvm-cov` / `cargo nextest` segments is `Allow`; explicit disagreeing segments still `Refuse`.
- `artifact_check_is_its_own_step` (`H-50`): `cargo tops gate` is `Allow` (it fails closed on missing or empty `lcov.info` and `crap.json`); a workflow that folds `test -s` into cargo argv or chains it onto a cargo command with `&&` still `Refuse`s.
- `drop_in_is_a_floor_not_a_ceiling` (`H-52`): `floor_jobs()` reads the drop-in template's `msrv` and `tops-gate` jobs; every legacy six-job, new two-job and multi-member matrix workflow has both.

**Deep nightly workflow (since 2.1.0).** This kit ships `.github/workflows/deep-nightly.yml` (`schedule` at `0 4 * * *` + `workflow_dispatch`, `permissions: contents: read`, `concurrency` with `cancel-in-progress: false`, `ubuntu-24.04` x86_64, `fetch-depth: 0`, `persist-credentials: false`, pinned action SHAs). Its `deep-gate-exemplar` job installs the pinned tools (Rust `1.99.1`, `nightly-2026-11-16` with `miri` and `rust-src`, `cargo-fuzz 0.13.2`, `kani-verifier 0.68.0` + `cargo kani setup`, `valgrind`, Gungraun runner) and runs `cargo tops lock --verify --max-tier 4 --path examples/parser-codec` then `cargo tops gate --path examples/parser-codec --max-tier 4 --base origin/main`. Class-keyword jobs cover `fuzz-smoke` (`fuzz run`), `miri` (`miri test --lib --workspace --all-features` with `MIRIFLAGS=-Zmiri-disable-isolation` for proptest failure persistence), `kani` (`kani -p parser-codec --default-unwind 12`) and `callgrind-hot` (`bench --workspace --bench hot`), keeping `H-06`, `H-22`, `H-37`, `H-45`, `H-46`, `H-52`, `H-53` and `Q10` green with zero `Refuse`.

| Job | When | Blocks merge |
|---|---|---|
| `tops-gate` | all PRs | yes |
| `msrv` | all PRs | yes |
| `mutants-diff` | PRs touching `src/` | yes |
| `property` | included in gate nextest | yes (if present) |
| `fuzz-smoke` | PRs touching parsers | yes (timeout fail = infra, crash = fail) |
| `loom` | concurrent crates | yes |
| `miri` | unsafe crates | yes |
| `kani` | kernels | yes |
| `callgrind-hot` | PRs touching `hot_paths` | yes |
| `fuzz-nightly` | schedule | no (ticket on crash) |
| `mutants-full` | schedule / release | release only |
| `criterion` | dedicated runner optional | no |
| `sanitizers` | schedule | release for ffi/unsafe |

A job that runs `cargo tops gate` runs `cargo tops lock --verify` first, with the same `--max-tier`, after the pinned tools are installed (section 14.5).

---

## 18. Scoring model (optional dashboard)

Not a vanity badge. Use it internally to see which layer is carrying the crate.

\[
\mathrm{Score} = 0.25\,\mathrm{Kill} + 0.20\,(1-\mathrm{CrapNorm}) + 0.20\,\mathrm{RegionCov} + 0.15\,\mathrm{Prop} + 0.10\,\mathrm{Fuzz} + 0.10\,\mathrm{Perf}
\]

- \(\mathrm{Kill}\) — mutation kill rate on in-scope mutants, \(0..1\)
- \(\mathrm{CrapNorm}\) — fraction of production functions with CRAP above agent threshold
- \(\mathrm{RegionCov}\) — region coverage \(0..1\)
- \(\mathrm{Prop}\) — 1 if every documented invariant has a property or proof, else 0
- \(\mathrm{Fuzz}\) — 1 if every untrusted boundary has a target, else 0
- \(\mathrm{Perf}\) — 1 if no unexplained Callgrind miss on hot paths

Do **not** put this score in README marketing. It is a diagnostic.

---

## 19. Exemption record

Every skip is data.

```yaml
exemptions:
  - path: src/generated/schema.rs
    layer: crap
    reason: prost output; regenerated; covered by decode roundtrip on public API
    owner: platform
    expires: "2027-01-01"
  - path: src/wire.rs
    symbol: encode_legacy_v1
    layer: mutation
    reason: mutant replaces deprecated encoder body with Default; journey accept_legacy_v1 kills behavior
    owner: protocol
    expires: "2026-12-01"
```

Expired exemptions fail CI. Reasons shorter than one clause are rejected.

Since 1.5.0, exemptions are the only way past the cap under `enforce: hard`, and an exempt function has no ledger entry under `ratchet` (§2.3, §16.1). Under a live `advisory`, an expired record is still a problem line in the report, and the gate exits 0.

`cargo tops gate` checks every record, whatever its `layer`, whether that layer is on or off, and at any `--max-tier`: a record that has expired, or whose `expires` is not a real day, is a problem line in the report and the gate exits 1 (never 2; the config is still valid). `cargo tops check` prints the same lines as warnings and exits 0. The day is UTC: a record expires at 00:00 UTC on its `expires` date, whatever the local time zone.

How the gate reads them (since 1.2.0): `path` is a glob matched like the coverage exclude globs (§7.5), relative to the crate root. A `crap` exemption covers the functions of the matching files, or, with `symbol`, only the function of that name (`run` also matches a method `Cli::run`). A `mutation` exemption explains survivors per function. A missed mutant inside a function is explained only by a record whose `symbol` names that function (matched as for `crap`) and whose `path` covers its file. A missed mutant in no function (cargo-mutants writes `function: null` for a `const` or `static` initialiser, a type alias or a field type) is explained only by a record with no `symbol` whose `path` covers its file. No record, of any shape or path, explains every survivor, so `gates.mutation.unexplained_survivors_max` always decides. A record with no `symbol` and a whole-crate `path` (`**`, `./**`, `**/*`, `.` or `./`) still lifts the class floor on `unexplained_survivors_max` in `cargo tops check` (§4), as for the other floors; it explains no survivor inside a function. A `coverage` exemption takes a file out of the per-file floor (and out of `coverage.files`, §16.1); its `symbol` is not read, and the file still counts toward the crate total. A `static-lint` exemption lifts one row of the lint floor (§2.3): its `path` must be the whole-crate form `**`, and its `symbol` is the row's lint name as the strict table writes it (`unwrap_used`, or a rustc lint's own name). A record for one file, or one without a `symbol`, is not read by the floor; it is still checked for its shape and its expiry like every other record. An exemption counts until its `expires` date. On that date and after, or when `expires` is not a real day, it exempts nothing and the gate reports it as a failure.

The `symbol` of a `crap` or `mutation` record matches the function name as cargo-mutants 27.1.0 writes it, either in full or as a `::` suffix. A bare `run` therefore matches every function called `run` under the record's `path`, and a bare `twice` matches that method in every impl there. Write the qualified form. The forms 27.1.0 writes are:

| Function | Name written |
|---|---|
| a free function `run` | `run` |
| a method of `Cli` | `Cli::run` |
| a function in an inline `mod inner` | `inner::run` |
| a method in `impl Twice for Cli` | `<impl Twice for Cli>::twice` |
| a method of a generic type | `Wrap<T>::get` |
| a function in a file module (`src/a/b.rs`) | `run`, with no `a::b::` prefix |

A `Cli::twice` record does not match the trait-impl form above, since that name ends in `Cli>::twice`; write it as the table shows. The `path` is what tells two file modules apart.

**`property`, `acceptance`, `snapshot` and `compile-fail` records (since 1.6.0; the last two since 2.1.0).** This applies to an instance that declares `protocol.version` `1.6.0` or a later additive version such as `1.7.0`, `2.0.0` or `2.1.0`. An instance that declares an earlier version reads such a record as before: it may name any path and a `symbol`, and it excuses no missing test. In a 1.6.0 or later instance such a record is about a test that is not there, so it is for the whole crate: its `path` is `.` or `**`, and it has no `symbol`. Any other shape is a config error, and `check` and `gate` exit 2 naming the record. While it is live, the layer stays enabled and a missing matching test (`NO_MATCH` from a credited run, or nextest exit 4 from its own run) gives the verdict `exempt` instead of `fail` (§9.5, §6.6, §6.7). `exempt` does not fail the gate. It is never evidence: no law counts the run, and the `ok:` line does not count it as passed. A matching test that fails or is skipped, a missing or stale JUnit report, and a failed coverage run are never excused. It excuses nothing else, and on its `expires` date it excuses nothing and is reported like every expired record.

```yaml
exemptions:
  - path: "**"
    layer: property
    reason: no property test yet; the redaction invariants are listed to be written
    owner: platform
    expires: "2027-03-01"
```


<!-- tops-core:begin exemptions -->
### Exemptions and Calendar Dates

Every exemption carries an explicit `reason` and an ISO calendar expiry date (`expires`, `YYYY-MM-DD`).

- Expiry comparison is strict: an exemption is live if and only if `expires > today_utc`. When `expires == today_utc`, the exemption is expired.
- `today_utc` is captured once in UTC at process start and reused for every expiry check in the run.
- Dates are validated both lexically (`^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$`) and against the proleptic Gregorian calendar, including leap-year rules (`2024-02-29` valid; `2025-02-29` and `2026-02-29` invalid). Malformed or impossible calendar dates are config errors (exit `2`).
- A layer-level exemption never silently converts a required law verdict into `allow`.
<!-- tops-core:end exemptions -->

---

## 20. Worked protocol — a 40-line codec

Target: varint encode/decode, `library-core` + `parser-codec` traits.

**Contract (the spec, written first):**

- Unsigned LEB128.
- `encode` writes the minimal byte sequence.
- `decode` consumes exactly those bytes and returns `(value, rest)`.
- Overlong encodings are `Error::NonCanonical`.
- Truncation is `Error::Truncated`.
- 10-byte overflow is `Error::Overflow`.

**Production shape (density):** two functions, one error enum, no traits.

**Tests that must exist before the agent is done:**

1. Table of canonical encodings (0, 1, 127, 128, 300, `u64::MAX`).
2. Property: `decode(encode(n)) == (n, empty)` for all `u64`.
3. Property: any successful decode of random bytes, if re-encoded, matches the consumed prefix (canonicalizes or rejects overlong — pick one and test it).
4. Fuzz target on `&[u8]` with the same roundtrip assert.
5. Mutation on `src/varint.rs` — survivors on `< 0x80` vs `<=` are killed by the 127/128 table plus the property.

**CRAP expectation:** each function CC ≈ 3–5, 100% region coverage, CRAP = CC ≤ 6. If someone writes a 12-branch god decoder, reject the design, do not add 12 tests to paint it green.

**Perf:** Callgrind on `decode` of a 1-byte and a 10-byte fixture. No heap allocation on decode into `u64`.

That is the whole suite applied to a small surface. Larger crates are the same protocol with more files, not more process.

---

## 21. Command cookbook

```bash
# install (once)
cargo install --locked cargo-nextest cargo-llvm-cov cargo-mutants cargo-deny cargo-fuzz
rustup component add llvm-tools-preview clippy rustfmt
# optional
cargo install --locked kani-verifier && cargo kani setup
cargo install --locked gungraun-runner   # or iai-callgrind-runner; follow current crate name

# PR loop
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check
cargo nextest run --workspace --all-features --profile ci
cargo test --doc --workspace
cargo llvm-cov nextest --workspace --all-features \
  --lcov --output-path target/coverage/lcov.info --fail-under-lines 90
# CRAP is scored in-process by cargo-tops from lcov.info
cargo tops lock --verify   # the installed tools are the pinned ones (section 14.5)
git diff "$(git merge-base "$BASE" HEAD)" HEAD --unified=0 > /tmp/pr.diff   # BASE: section 8.3
cargo mutants --in-diff /tmp/pr.diff

# extra by class
cargo +nightly miri test --lib
cargo kani
cargo fuzz run decode_frame -- -max_total_time=60
cargo bench --bench hot          # local criterion
# callgrind bench via the crate's harness
```

---

## 22. Normative vs advisory

**Normative (non-compliance is a failed protocol run):** §§1 A1–A8, 2 (formula + scar-guard + thresholds for new and changed code + the baseline ratchet), 2.3 enforcement modes, the static-lint counting and the strict-table lint floor, and 16.1–16.3 the debt ledger and the suppression census (since 1.5.0), 5.7 the strict table and `init` (since 1.5.0), 4 class minima, 5.4 density rules, 6.5 acceptance-oracle rule, 7 coverage floors, 14.4 the adoption record, 8.3 zero unexplained survivors on the diff, 9.2 required properties, 11.2 Miri on unsafe, 12.1 order of attack, 12.4 Callgrind on listed hot paths, 14.2 agent orders, 19 exemption shape, 3.1 a `Refuse` from an enabled `laws` layer.

**Advisory:** clippy pedantic cherry-picks, dashboard score, Criterion numbers on laptops, `cargo-crappy` idiom penalty, branch coverage until LLVM is stable on the crate, mutation `pr_budget_seconds` overrun notice (§8.7).

---

## 23. Versioning

This spec is `2.1.0`. Additive layers bump minor. Changing a default threshold or the CRAP formula bump major. Instances pin `protocol.version`.

1.1.0 added the `laws` layer (§3.1). A 1.0.0 instance that does not list `laws` still validates.

1.2.0 states how the thresholds apply to new and changed code and the baseline ratchet (§2.1, §16), the dispatch-match exemption (§2.2), the relation of `max_fn_cc` to CRAP (§5.6), how the floors are judged (§7.5), how exemptions are read (§19), and the adoption record (§14.4). The schema adds the optional `gates.crap.baseline`. A 1.1.0 instance still validates. No default threshold and no part of the formula changed.

1.3.0 fixes the tier of each layer by its id and moves `security-advisory` to tier 0 (§3), makes `check` hold an instance to its class (§4), and takes the file name `PROTOCOL.md`. The schema describes `tier` as fixed by layer id. A 1.2.0 instance with a loose floor or a wrong tier now fails `check` until it is fixed or carries a dated exemption. No default threshold and no part of the formula changed.

1.4.0 makes the gate honest about what a pass rests on. The mutation base resolves from `--base`, then `gates.base_ref`, then `origin/HEAD`, and none found fails under CI (§8.3). A credited `property` or `acceptance` layer passes only when the credited run's nextest report holds a matching passed test, found by the new `test_filter` keys (§6.5.1). Every expired exemption fails the gate, and survivors are judged per function (§19). A pinned tool at another version is an environment failure with exit 3, and `cargo tops lock --verify` and `--write` check and record the pins (§14.5). Every change to the schema is additive, so a 1.3.0 instance still validates. A 1.3.0 gate that went green without a base, without a matching test, or past an expiry can now fail until it is fixed. No default threshold and no part of the formula changed.

1.5.0 adds the enforcement modes `hard`, `ratchet` and `advisory` (§2.3) and the Baseline v2 debt ledger with `cargo tops baseline` (§16.1, §16.2). The ledger ratchets CRAP scores and, in its `coverage` object, the crate and per-file coverage that is below a floor (§7.5); `baseline --init` records both, so a missed floor does not stop it. It then adds the lint ratchet: under `ratchet` and a live `advisory` with a ledger, static-lint counts clippy diagnostics by file and lint code into `lints.json` and censuses the crate's own suppressions into `suppressions.json` (§2.3, §16.3); the ledger's `lints` and `suppressions` objects ratchet those counts, with `regressions` kinds `lints` and `suppressions`, and `baseline`, `--init` and `--check` write, adopt and hold them (§16.1, §16.2). Every instance that sets `enforce` is held to the class-filtered strict table: a missing or lowered row, a group below a row it contains, a lowering rustflag and a lowering `--cap-lints allow` all fail (§2.3). `cargo tops init` merges that table, format-preserving, into the manifest or the workspace root's `[workspace.lints]` (§5.7). No schema key is added for the ratchet: `lints` and `suppressions` were optional objects in `schema/baseline.schema.json` already, and are read now. `cargo tops init` writes `enforce: ratchet`, so a new instance needs a ledger before its gate passes. The schema adds the optional `enforce`, `advisory` and `baseline`, and the new `schema/baseline.schema.json` describes the ledger; 1.2.0 to 1.4.0 instances still validate, and one that omits `enforce` is judged for CRAP and coverage as before. The gate report adds the optional `enforce`, `enforced`, `advisory_expires` and `warnings`, where unknown lock keys are listed. `cargo tops lock --write` refuses a read-only or hard-linked lock (§14.5). Baseline v1 is deprecated. The `laws` layer is judged by `cargo tops` from the table the Lean spec writes (§3.1): the evaluated laws and the pass rule are as before, `runner` stays a free string, no schema key is added or removed, and a retired runner name is accepted with a warning. `cases.json` names the judge and the table's digest. No default threshold and no part of the formula changed.

1.6.0 adds the dated `property` and `acceptance` exemption with its `exempt` verdict (§9.5, §19), for instances that declare it, and lets a workspace member read the workspace's lock, toolchain file and workflows (§14.5). The schema adds no key.

1.7.0 runs the mutation layer through `cargo-mutants --test-tool nextest` (nextest `[profile.default]`, doctests skipped) and requires both `cargo-mutants` and `cargo-nextest` (§8.3, §14.5). The schema adds the optional `gates.mutation.pr_budget_seconds` (default 600 seconds, minimum 1); the gate times the mutation layer, records the optional `mutation_budget` object in `report.json`, and prints an advisory summary line on overrun without failing (§8.7). `.cargo/mutants.toml` sets `test_tool = "nextest"`, and the drop-in job template `jobs/mutants-nightly.yml` shards full mutation runs across four nightly shards. A 1.6.0 instance validates and gates unchanged. No default threshold and no part of the CRAP formula changed.

1.8.0 adds `X3` required-law honesty (§3.1) and the command-matching fact readers with the GitHub Actions-only `Q10` probe. An instance that declares 1.8.0 fails the `laws` layer when any law in its class's `required_laws` set is `not-evaluated`, and its `cases.json` and `report.json` `laws` rows carry the optional `required` boolean; `schema/gate-report.schema.json` accepts that property. The command readers inspect parsed shell segments instead of job ids or names, and workflow-dependent readers return `not-evaluated` outside GitHub Actions rather than a false pass or refusal. An instance that declares 1.7.0 or earlier keeps the legacy laws outcome and omits `required`; no instance schema key is added and no default threshold or part of the CRAP formula changed.

1.9.0 adds the first ten source-backed law readers under `Reader::Source` (§3.1): `H-04`, `H-08`, `H-11`, `H-12`, `H-14`, `H-15`, `H-17`, `H-19`, `H-20` and `H-48`, with `H-11` contracts near their owner, `H-12` write-only state (soft `Ack`), `H-17` ordinary equality on auth tags, `H-19` zeroization of confidential buffers (excluding generic `token`), and `H-48` positive `cfg` target lanes with `Q10`. A source snapshot that fails to parse reports `reason_code` `"source_unparseable"`; empty production source keeps `"run_dependent"`. No schema key is added and no default threshold or part of the CRAP formula changed.

1.10.0 adds optional `gates.coverage.patch_line_min_pct` and patch coverage on changed executable lines (§7.6) with a pure diff/LCOV engine, fail-closed missing base and LCOV behavior, structured `layers[coverage].judged.patch` in `report.json`, and named `path:line` failure lines. The schema adds the optional key; `gates.coverage` floors and the 8 profiles are unchanged, Baseline v2 and `schema/baseline.schema.json` gain no fields, and no default threshold or part of the CRAP formula changed.

2.0.0 is the major atomic switch: the closed schema (`enforce` required, no `/goals`, no `/layers/*/runner`, one `gates.crap.threshold` cap per class, no `gates.crap.{tool, threshold_agent, threshold_production, threshold_human, fail_on, baseline}`, no generated `gates.lint.{library_only, avoid_breaking_exported_api}`; `additionalProperties: false` on the gates, `performance` and `agent` objects, with `/performance/release_profile` kept open), the native `syn` CRAP engine in-process for the `crap` layer (line-based LCOV join, canonical fixed-point `crap.json`), the `cargo-crap` decommission (optional legacy lock row only), and the loader's exit-2 rejection of 1.x instances naming `cargo tops migrate --path <dir>`. Profiles set `threshold: 6` for the five library/kernel classes, `8` for `binary-cli` and `ffi-bridge`, and none for `workspace-root`; the kit keeps explicit `threshold: 6`. `init` and `adopt` stop writing `.cargo-crap.toml`; the suppression census keeps `.cargo-crap.toml::exclude`. Baseline v2 and the CRAP formula are unchanged.

2.1.0 adds tier-2 `snapshot` and `compile-fail` gate execution and crediting (§6.6, §6.7, §9.5): both take a qualifying coverage run only on a matching passed test in a fresh JUnit report, or run their own filter-selected nextest command with `--no-tests=fail`, and both join the dated whole-crate presence exemptions (§19). The schema adds the optional `gates.snapshot.test_filter` (default `snapshot`) and `gates.compile_fail.test_filter` (default `compile_fail`; the YAML key is underscored, the layer id stays `compile-fail`). `init` emits `2.1.0`; `migrate` upgrades 1.x to `2.1.0`, while valid `2.0.0` instances remain valid and `migrate --check` leaves them as clean no-ops. No default threshold and no part of the CRAP formula changed.

2.1.0 also resolves `crate.hot_paths` in `cargo tops check` and the `gate` preflight with the native `syn` engine (§4): every entry must name one production function; malformed, duplicate, ambiguous, non-function, test-only/Kani-only, excluded or unparseable entries exit 2 before any gate command. The example/template hot paths name real `examples/parser-codec` symbols, and enforcement rises to **34 / 80 = 42.5%** with `/crate/hot_paths` judged. No schema key is added and no default threshold or CRAP formula changes.

2.2.0 adds the opt-in tier-0 `complexity` layer (`TIERS` 21 → 22) and optional `gates.complexity` (`additionalProperties: false`, 4 judged keys: `mode`, `hot_path_max`, `diff_max`, `fail_on_underclaim`, rising enforcement to **38 / 84 = 45.2%**), plus the optional `judged.complexity` summary object in `schema/gate-report.schema.json`. Valid `2.0.0` and `2.1.0` instances remain valid with no forced migration; `init` emits `2.2.0` with `complexity` disabled by default (matching `laws`), and `migrate` upgrades `1.x` to `2.2.0`.

---

## 24. References (tools and origins)

- Savoia & Evans, Change Risk Anti-Patterns / Google Testing Blog (CRAP formula).
- Robert C. Martin, 2026 notes on light agent harnesses, CRAP, mutation, property testing, and scars.
- Rich Sutton, *The Bitter Lesson*.
- `cargo-llvm-cov`, `cargo-mutants` (`mutants.rs`), `cargo-crap` / `cargo-crappy` / `cargo-crap4rust`.
- `proptest`, `cargo-fuzz`, `loom`, Miri, Kani, Criterion, Gungraun / iai-callgrind.
- Clippy lint configuration (`cognitive-complexity-threshold`, `too-many-lines-threshold`).
- cargo-deny, nextest.

Tool versions belong in `rust-tops.lock`, not in this paragraph.
