# TOPS Core Specification

Shared language-neutral prose for the TOPS protocol family. Consuming protocol specs sync the five named marker blocks byte-for-byte into their own documents and place language-specific notes outside the markers.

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

<!-- tops-core:begin enforcement -->
### Enforcement Modes

Every gate run operates under one of three declared enforcement modes:

- `hard` — every enabled rule, floor, and required law is enforced unconditionally; the debt ledger is ignored.
- `ratchet` — existing debt recorded in the baseline ledger may remain flat or shrink (`ratchet-held`), while new violations, debt increases, or missing baseline entries fail against hard floors.
- `advisory` — while `advisory.expires` is strictly in the future relative to `today_utc`, gate failures (exit `1`) are reported with `run_outcome: "fail"` and `enforced: false`, and exit code `0` is returned. Advisory never masks config errors (`2`), environment errors (`3`), or CI policy refusals (`4`). Once `advisory.expires` is on or before `today_utc`, effective enforcement reverts to `hard` (`enforced: true`) and expired advisory fails the gate with exit `1` even when no other rule violated.
<!-- tops-core:end enforcement -->

<!-- tops-core:begin exemptions -->
### Exemptions and Calendar Dates

Every exemption carries an explicit `reason` and an ISO calendar expiry date (`expires`, `YYYY-MM-DD`).

- Expiry comparison is strict: an exemption is live if and only if `expires > today_utc`. When `expires == today_utc`, the exemption is expired.
- `today_utc` is captured once in UTC at process start and reused for every expiry check in the run.
- Dates are validated both lexically (`^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$`) and against the proleptic Gregorian calendar, including leap-year rules (`2024-02-29` valid; `2025-02-29` and `2026-02-29` invalid). Malformed or impossible calendar dates are config errors (exit `2`).
- A layer-level exemption never silently converts a required law verdict into `allow`.
<!-- tops-core:end exemptions -->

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
