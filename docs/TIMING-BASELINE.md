# Gate timing baseline

Measured on a 14-core arm64 macOS host with the release `cargo-tops` binary at
`main` `b96b57d0` (baseline) and with the two-lane gate implementation
(`rt/gs-g1-concurrency`) on the same host and repository. All runs used:

```sh
cargo tops gate --max-tier 1 --base origin/main
```

with `HEAD == origin/main`, so the mutation layer was vacuous (no `cargo mutants`
run, ~0.02-0.05 s). Per-layer seconds are `layers[].seconds` from
`report.json`; total wall time is the gate's reported `wall_seconds`
(external process wall matched within 0.01 s). The concurrency run uses Lane A
for `coverage` and Lane B for `static-lint` -> `doc` -> `security-advisory`,
with `cargo` target dirs distinct (`target` vs `target/llvm-cov-target`), then
`crap` after coverage and `mutation` after the join.

## Warm runs (empty diff, warm target caches)

One excluded warm-up run preceded each set. Baseline numbers are the
`b96b57d0` reference from the Slice 4.1 feasibility audit; the concurrent
numbers are from the implemented two-lane gate.

### Before concurrency (`b96b57d0` baseline, 3 runs)

| Run | Wall s | static-lint s | doc s | coverage s | crap s | security-advisory s | laws s | mutation s | wall / coverage |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 144.246 | 1.130 | 0.245 | 141.501 | 0.077 | 0.455 | 0.085 | 0.026 | 1.0194 |
| 2 | 133.004 | 0.680 | 0.190 | 130.689 | 0.073 | 0.681 | 0.103 | 0.046 | 1.0177 |
| 3 | 137.337 | 1.140 | 0.245 | 134.732 | 0.053 | 0.525 | 0.062 | 0.024 | 1.0193 |
| **Mean** | **138.196** | **0.983** | **0.227** | **135.641** | **0.068** | **0.554** | **0.083** | **0.032** | **1.0188** |

`unit`, `integration`, and `property` are 0.0 s entries because they take the
coverage run. Mean wall minus coverage is 2.555 s (1.88% overhead).

### After concurrency (`wall_seconds`, 3 runs)

| Run | Wall s | static-lint s | doc s | coverage s | crap s | security-advisory s | laws s | mutation s | wall / coverage |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 108.271 | 0.679 | 0.197 | 107.708 | 0.056 | 0.549 | 0.061 | 0.024 | 1.0052 |
| 2 | 106.154 | 0.681 | 0.199 | 105.583 | 0.054 | 0.588 | 0.061 | 0.025 | 1.0054 |
| 3 | 109.880 | 0.676 | 0.198 | 109.311 | 0.055 | 0.601 | 0.061 | 0.024 | 1.0052 |
| **Mean** | **108.102** | **0.679** | **0.198** | **107.534** | **0.055** | **0.579** | **0.061** | **0.024** | **1.0053** |

The second set ran in a different warm-cache session, so absolute coverage
seconds are lower than the first set; the overhead is what the change removes:
mean wall minus coverage fell from **2.555 s** to **0.568 s**, and the
wall/coverage ratio fell from **1.0188** to **1.0053**. The maximum observed
`wall_seconds / coverage_seconds` was **1.0054**, well under the **1.3x**
cap (`wall_seconds <= 1.3 * coverage_seconds` holds for all three runs).

## Paired cold-cache comparison (before vs after)

Fresh target directories were used for each cold run (`target/debug` and
`target/llvm-cov-target` absent before starting). The "before" binary was built
from `origin/main` `b96b57d0`; the "after" binary is the two-lane
implementation on the same repository. The old binary has no `wall_seconds`
field, so its total is external process wall time, with the same report-layer
seconds.

| Cold run | Wall s | static-lint s | doc s | coverage s | crap s | security-advisory s | laws s | mutation s | wall / coverage |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Before (sequential, `b96b57d0`) | 122.687 | 6.656 | 2.455 | 112.158 | 0.074 | 0.504 | 0.063 | 0.024 | 1.0939 |
| After (two lanes, current) | 114.434 | 10.937 | 2.785 | 113.861 | 0.056 | 0.432 | 0.061 | 0.024 | 1.0050 |

Cold compilation made `static-lint` and `doc` materially slower (the two-lane
build compiles `clippy`/`doc` in the ordinary target while `coverage` compiles
its instrumented target concurrently). The concurrently hidden non-coverage
work was ~8.2 s: wall fell from 122.687 s to 114.434 s and wall/coverage from
1.0939 to 1.0050 on the paired fresh-cache runs. Warm and cold runs both kept
`wall_seconds / coverage_seconds <= 1.3x`.

## Notes

- Warm runs use the implemented two-lane path; equal `CARGO_TARGET_DIR` /
  `CARGO_LLVM_COV_TARGET_DIR` paths, `--dry-run`, or a missing lane fall back to
  sequential execution with no threads.
- `wall_seconds` is optional in `schema/gate-report.schema.json`; protocol
  remains 1.7.0 and no instance-schema or law-table changes ship with this
  slice.
- No private hostnames or vault paths are recorded in this document.
