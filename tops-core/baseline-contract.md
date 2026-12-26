# TOPS Core Baseline Contract

Shared invariants governing debt-ledger baselines across the TOPS protocol family. Language-specific metric buckets extend the open `schema/baseline-header.schema.json` core fragment without weakening these rules.

## Invariants

1. **One ledger per unit:** Each governed crate, module, package, or workspace unit maintains exactly one baseline file.
2. **Deterministic encoding:** Baseline JSON uses sorted object keys, UTF-8, LF line endings, and **zero source line numbers** so harmless edits above an item never create diff noise.
3. **Write guard:** Baseline files are written only by the explicit baseline command after a **passing** execution (`exit_code` in `{0, 1}` with completed execution — never dry runs, never incomplete scope, never environment/config faults). Under truthy `CI`, baseline writes are refused with exit `4`.
4. **Hard-floor default for absent entries:** Items not present in the baseline are judged against the unit's hard floor, never grandfathered silently.
5. **Regression audit record:** Any increase in tracked debt requires an explicit audit record conforming to `$defs.regressionRecord` (`id`, `reason`, `author`, `recorded_utc`, `previous`, `next`, `approved_ref`).
6. **Mode semantics:** Under `hard`, the baseline ledger is ignored. Under `ratchet`, debt may remain equal (`ratchet-held`) or shrink. Under live `advisory`, regressions are recorded as `run_outcome: "fail"` with `enforced: false`.
