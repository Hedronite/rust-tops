# CRAP Study — `syn 3.0.6` vs `cargo-crap 0.9.0`

- **Date:** 2026-12-20
- **Slice:** 3.1 (`Q7` decision note)
- **Base:** `Hedronite/rust-tops` `main` at `da4c295e7e78a6a28b44c0a101b0854261745fad`
- **Scope:** Fresh, matched measurements on three subjects: the kit (`crates/cargo-tops`) and two adopters (`Hedronite/lapis-lattice`, `Hedronite/hedronetes-h3s`). No product code, manifest, lockfile, or adopter repository was edited.

## Decision summary

**Recommendation for Slice 3.2 / Protocol 2.0:** make a native `syn` cyclomatic-complexity count the normative CRAP complexity backend in Protocol 2.0, with closure decisions attributed to their enclosing function and reported separately, while keeping `cargo-crap 0.9.0` as the cross-check and report input during the 3.x transition. The CRAP formula and every default threshold stay unchanged in protocol 1.x.

The study shows that `cargo-crap 0.9.0` and a standalone `syn 3.0.6` visitor agree exactly on every non-closure decision once `try-weight` is matched, with **zero residual** across all 4,498 matched production functions. The remaining differences are three explicit, measurable effects:

1. **Closure decisions disappear in `cargo-crap 0.9.0`.** Its `visit_expr_closure` does not recurse, so decisions inside closures are omitted. The native count attributes them to the enclosing function: 103 functions / 148 decisions (kit), 157 / 345 (`lapis-lattice`), and 109 / 265 (`hedronetes-h3s`).
2. **Wildcard/default match arms differ.** `cargo-crap 0.9.0` counts every `match` arm; the standard McCabe count excludes bare `_` arms. This produces small negative deltas: 47 arms (kit), 167 (`lapis-lattice`), 82 (`hedronetes-h3s`).
3. **`try-weight` configuration drifts.** The kit `.cargo-crap.toml` sets `try-weight = 0.0`; both adopters omit it, so `cargo-crap 0.9.0` uses its default `1.0` and adds every non-closure `?` to CC. This dominates the as-configured adopter deltas and obscures the rule differences until normalized.

Native `syn` parsing is also cheap on the measured production sets: median parse time is 49 ms (kit), 100 ms (`lapis-lattice`), and 44 ms (`hedronetes-h3s`) on an Apple Silicon macOS arm64 build host.

---

## Subjects, versions, and scopes

| Subject | Repository and commit | Instance / production scope | Production files | Toolchain / tools |
|---|---|---|---|---|
| **Kit** | `https://github.com/Hedronite/rust-tops` @ `da4c295e7e78a6a28b44c0a101b0854261745fad` | Package `cargo-tops` at `crates/cargo-tops`; excludes `tests/**`, `benches/**`, `examples/**`, `src/generated/**` | 50 | rustc 1.99.1 (`58cf8f9c3`), cargo 1.99.1 (`5f94df478`), cargo-llvm-cov 0.9.1, cargo-crap 0.9.0, cargo-nextest 0.9.145 |
| **Adopter 1** | `https://github.com/Hedronite/lapis-lattice` @ `8994fca51de27b3dd13ab12d433b8ce79a9424d7` | All 7 workspace packages: `lapis` (root), `lapis-desktop`, `lapis-graph`, `lapis-lattice`, `lapis-notes`, `tome-eval`, `tome-tree`; per-instance excludes `tests/**`, `benches/**`, `examples/**`, `src/generated/**`, plus `cargo-crap` `vendor/**` | 196 (190 contain functions; 6 macro/empty modules contain none) | rustc 1.99.1 (`58cf8f9c3`), cargo 1.99.1 (`5f94df478`), cargo-llvm-cov 0.9.1, cargo-crap 0.9.0, cargo-nextest 0.9.145 |
| **Adopter 2** | `https://github.com/Hedronite/hedronetes-h3s` @ `50a5a41dbe30f7b3f6bd5f8f69113e7c740e0a8c` | All 13 workspace packages: `h3s`, `h3s-api`, `h3s-apiserver`, `h3s-auth`, `h3s-certs`, `h3s-controllers`, `h3s-cri`, `h3s-kubelet`, `h3s-packaging`, `h3s-proxy`, `h3s-scheduler`, `h3s-storage`, `h3s-supervisor`; excludes `tests/**`, `benches/**`, `examples/**`, `src/generated/**` | 83 (includes `crates/h3s-cri/build.rs`) | rustc 1.98.1 (`48a229cea`), cargo 1.98.1 (`797e8a9bc`), cargo-llvm-cov 0.9.1, cargo-crap 0.9.0, cargo-nextest 0.9.145 |

### Fresh measurement provenance

Every subject was cloned fresh at the exact commit above into a clean scratch directory on the build host. Coverage and CRAP artifacts were generated from scratch, with no stale caches:

```sh
# In each fresh clone:
cargo llvm-cov nextest --workspace --all-features --profile ci \
  --lcov --output-path target/coverage/lcov.info
cargo crap --workspace --lcov target/coverage/lcov.info \
  --format json --output "$WORK/$SUBJECT/crap.json" --no-cache
```

Fresh coverage test counts were: kit 1,775 passed / 0 skipped; `lapis-lattice` 951 passed / 2 skipped; `hedronetes-h3s` 424 passed / 6 skipped. All reports were non-empty. `cargo-crap` reports `"version": "0.9.0"` and carries `try_weight` only for the kit (0.0); `lapis-lattice` and `hedronetes-h3s` omit `try-weight` from `.cargo-crap.toml`, so `cargo-crap 0.9.0` uses `DEFAULT_TRY_WEIGHT = 1.0`.

### Production scope definition

- Production file lists were built from tracked `.rs` files (`git ls-files '*.rs'`) assigned to the deepest workspace package root from `cargo metadata`, then filtered with the same path rules as `cargo-tops` `Scope::production`: exclude `tests/**`, `benches/**`, `examples/**`, each instance's `gates.coverage.exclude_globs`, and `.cargo-crap.toml` excludes (including `vendor/**` for `lapis-lattice`). Globs match the relative path or any trailing component suffix (so `src/workspace/tests/*.rs` is excluded by `tests/**`).
- Because `Scope::production` is path-based, a small number of `src/**` files that are only compiled under `#[cfg(test)]` or are feature-gated remain in the production file set. `cargo-crap` reports them without LCOV rows: 170 matched functions in `lapis-lattice` and 1 in `hedronetes-h3s` (`crates/h3s-cri/build.rs`). These follow `cargo-crap`'s pessimistic missing-coverage rule (0% coverage) and are reported below as coverage-missing functions.
- `cargo-crap` reports functions carrying `#[cfg(test)]` when they are not inside a `#[cfg(test)]` module (it skips only `#[test]` and exact `#[cfg(test)]` modules). The native production scope excludes both `#[test]` and `#[cfg(test)]` functions/modules. This accounts for all unmatched `cargo-crap` rows: **26** (kit), **55** (`lapis-lattice`), and **1** (`hedronetes-h3s`); every one was verified to have `#[cfg(test)]` context. Every native production function matched a `cargo-crap` function (**0 unmatched native functions**).

---

## Measurement method

### Standalone native `syn 3.0.6` harness

The harness was built as a throwaway Cargo project outside the `rust-tops` repository (never committed) with exact dependencies:

```toml
syn = { version = "=3.0.6", features = ["full", "visit"] }
proc-macro2 = { version = "1", features = ["span-locations"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
anyhow = "1"
```

It was compiled in `--release` and invoked per subject as:

```sh
$WORK/harness/target/release/sl-g1-syn-cc \
  --repo "$WORK/$SUBJECT" --files "$WORK/$SUBJECT.files" \
  --out "$WORK/$SUBJECT/syn.json" --try-weight 0.0
```

`--try-weight` was `0.0` for the kit (matching the kit `.cargo-crap.toml`) and `1.0` for the two adopters so the harness's `cargo_equiv_cc` diagnostic mirrors each adopter's effective `cargo-crap` configuration. The native `syn_cc` field always uses **try-weight 0.0** and tracks `?` separately, matching the study's standard McCabe rule.

**Function discovery (same identity rules as `cargo-crap 0.9.0`):**

- free functions, `impl` methods named `Type::method`, and default trait methods named `Trait::method`; nested items/functions inside function bodies are separate scopes and not emitted;
- skip `#[test]` functions, `#[cfg(test)]` functions, and `#[cfg(test)]` modules;
- parse every file with `syn::parse_file`; a parse failure is recorded and would fail the measurement (all three subjects had **0 parse failures**).

**Native `syn_cc` counting rule:**

- base `1`;
- `+1` for each `if` / `else if`, `for`, `while`, `loop`, `&&`, `||`, and each **non-default** `match` arm (a bare `_` wildcard pattern is treated as the default arm and excluded; a guarded wildcard is not bare);
- **closures:** decisions inside closure bodies are attributed to the enclosing function; nested closures are counted once, and `closure_decisions` is also reported separately per function;
- **`?` (`Expr::Try`)** is counted separately as `tries` and does not contribute to `syn_cc` (try-weight 0.0);
- `let ... else`, macro token-stream bodies, and nested items are not separately counted by either visitor.

**Diagnostic cargo-equivalent rule (`cargo_equiv_cc`):** same AST walk with every `match` arm counted (including wildcard), closures not recursed, and `try_weight * nonclosure_tries` added. This matched `cargo-crap 0.9.0` `cyclomatic` **exactly for every matched function** (1,335/1,335 kit, 2,263/2,263 `lapis-lattice`, 900/900 `hedronetes-h3s`).

### Matching, decomposition, and CRAP cap

- Paths were normalized to repo-relative `/` paths, then joined by `(file, function_name)` and matched by start line (exact line first, then nearest line within 2 lines for same-name overloads). All native production functions matched.
- For every matched function the delta decomposes exactly as:

```text
syn_cc - cargo_cc
  = closure_decisions
  - default_wildcard_match_arms (non-closure)
  - effective_try_weight * nonclosure_tries
```

Residual was **0** for every one of the 4,498 matched functions. The decomposition totals are reported per subject below.
- **CRAP cap crossings:** used the same fresh LCOV function line coverage from the `cargo-crap` JSON (`coverage` is a percentage; `null` is treated as the pessimistic 0% by `cargo-crap`). For both CC values:

```text
CRAP(CC, cov) = CC^2 * (1 - cov/100)^3 + CC
```

Functions with `CRAP > 6.0` are counted under `syn` CC and under `cargo-crap` CC; flips are reported in both directions. Recomputing the formula from `cargo-crap`'s CC and coverage matched `cargo-crap`'s own reported `crap` score for every function (0 mismatches).

---

## Results

### Headline metrics

| Metric | Kit (`cargo-tops`) | Adopter 1 (`lapis-lattice`) | Adopter 2 (`hedronetes-h3s`) |
|---|---:|---:|---:|
| Production files (with functions) | 50 (50) | 196 (190) | 83 (83) |
| Production functions: `syn` / matched / unmatched `syn` | 1,335 / 1,335 / 0 | 2,263 / 2,263 / 0 | 900 / 900 / 0 |
| `cargo-crap` in-scope rows / unmatched test-only `#[cfg(test)]` | 1,361 / 26 | 2,318 / 55 | 901 / 1 |
| `syn` parse failures | 0 | 0 | 0 |
| Exact CC agreement, as configured | 1,189 / 1,335 (89.06%) | 1,627 / 2,263 (71.90%) | 452 / 900 (50.22%) |
| Exact CC agreement after normalizing `?` to weight 0 | 89.06% | 88.38% | 81.78% |
| Mean / median delta (`syn - cargo`), as configured | +0.076 / 0.0 | -0.374 / 0.0 | -1.499 / 0.0 |
| Mean / sum normalized delta (`?` weight 0 both sides) | +0.076 / +101 | +0.079 / +178 | +0.203 / +183 |
| Closure-hidden decisions: functions / max per fn / total | 103 / 4 / 148 | 157 / 15 / 345 | 109 / 11 / 265 |
| `?` (`Expr::Try`) count | 663 | 1,084 | 1,630 |
| Match-arm count (bare `_` wildcard arms) | 733 (53) | 2,194 (177) | 748 (90) |
| Effective `try-weight` in `cargo-crap` | 0.0 (configured) | 1.0 (default; omitted) | 1.0 (default; omitted) |
| CRAP > 6.0: `syn` / `cargo-crap` / flips to `syn` / to `cargo` | 5 / 1 / 4 / 0 | 376 / 443 / 24 / 91 | 205 / 262 / 16 / 73 |
| Coverage-missing matched functions (pessimistic 0%) | 0 | 170 | 1 |
| `syn` parse runtime median ms (min-max) | 49.08 (48.14-61.98) | 99.72 (99.26-103.17) | 43.53 (42.67-44.18) |
| `syn` full analysis wall median ms (parse + visit) | 53.43 | 109.85 | 48.10 |

Parse timings are medians of five release runs of the standalone harness on the Apple Silicon macOS arm64 build host; the range is shown because the first run included cold cache effects. All counts, including `?` and match arms, are over native production functions.

### Delta decomposition and root causes

| Subject | Sum closure decisions | Sum non-closure wildcard arms (negative) | Sum try-weight effect (negative) | Net delta | Residual | Unmatched cargo test-only rows |
|---|---:|---:|---:|---:|---:|---:|
| Kit | +148 | -47 | 0 | **+101** | 0 | 26 |
| Adopter 1 (`lapis-lattice`) | +345 | -167 | -1,025 | **-847** | 0 | 55 |
| Adopter 2 (`hedronetes-h3s`) | +265 | -82 | -1,532 | **-1,349** | 0 | 1 |

**Root-cause notes:**

- **Closure attribution (positive deltas).** `cargo-crap 0.9.0` explicitly stops at every closure (`visit_expr_closure` is a no-op) and never emits closures as separate entries. The native visitor attributes closure decisions to the enclosing function. The largest hidden sites are `crates/cargo-tops/src/gate/plan.rs::units_of` (+4), `crates/lapis-desktop/src/live/editor/layout.rs::LiveEditor::paint` (+15; CC 1 -> 16), and `crates/h3s-apiserver/src/supervisor.rs::connect` (11 hidden decisions; +3 net because 8 non-closure `?` were counted by `cargo-crap` under its default weight).
- **Wildcard/default match arms (negative deltas).** `cargo-crap` increments on every `visit_arm`; the standard McCabe count excludes bare `_` arms. After removing the `try-weight` effect, the remaining negative deltas are almost entirely wildcard arms, e.g. `crates/cargo-tops/src/adopt/evidence.rs::Scan::bracket` (-1), `crates/h3s-apiserver/src/wire.rs::to_json` (-4; 4 wildcard arms in 32 arms), and `src/tui/keys.rs::App::key_overlay` (-10; 10 wildcard arms in 82 arms).
- **`try-weight` configuration drift (negative deltas on adopters).** `cargo-crap 0.9.0`'s default is `1.0`; the kit explicitly sets `0.0`, while both adopter `.cargo-crap.toml` files omit the key. This accounts for -1,025 CC (`lapis-lattice`) and -1,532 CC (`hedronetes-h3s`), e.g. `src/lua/snapshot.rs::table` (35 `?`, -35) and `crates/h3s/src/main.rs::run_server` (29 `?`, -30). Normalizing both sides to weight 0 raises exact agreement from 71.90% to 88.38% (`lapis-lattice`) and from 50.22% to 81.78% (`hedronetes-h3s`).
- **No other root cause observed.** Both tools parse with `syn` ASTs; `let ... else`, macro token bodies, and nested items produced no residual. `cargo-crap 0.9.0` does not use `rust-code-analysis`; its complexity backend is `syn` + `Visit`. Coverage-missing functions are only the path-scope exceptions noted above and affect CRAP cap crossings, not CC.

### Top function-level deltas

Rows show `syn - cargo` CC delta with its exact decomposition. `clos` = closure decisions attributed to the function; `wild` = non-closure bare `_` match arms; `try` = effective try-weight contribution.

#### Top positive deltas (`syn > cargo-crap`)

| Subject | Function (path:line) | Syn CC | Cargo CC | Delta | clos | wild | try | Cov % |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Kit | `crates/cargo-tops/src/gate/plan.rs::units_of:540` | 5 | 1 | +4 | 4 | 0 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/baseline.rs::has_regression:1598` | 4 | 1 | +3 | 3 | 0 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/facts.rs::artifact_own_step:1297` | 4 | 1 | +3 | 3 | 0 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/facts.rs::sets_level:713` | 4 | 1 | +3 | 3 | 0 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/facts.rs::versioned:1046` | 7 | 4 | +3 | 3 | 0 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/gate/judge.rs::command_count:444` | 8 | 5 | +3 | 3 | 0 | 0 | 100.0 |
| Adopter 1 | `crates/lapis-desktop/src/live/editor/layout.rs::LiveEditor::paint:176` | 16 | 1 | +15 | 15 | 0 | 0 | 83.52 |
| Adopter 1 | `crates/lapis-desktop/src/pdf_reader.rs::PdfReader::render:391` | 16 | 8 | +8 | 8 | 0 | 0 | 64.29 |
| Adopter 1 | `crates/lapis-desktop/src/workspace.rs::Workspace::save_to:314` | 12 | 4 | +8 | 8 | 0 | 0 | 84.38 |
| Adopter 1 | `crates/lapis-desktop/src/workspace/panes.rs::Workspace::load_visible_panes:85` | 11 | 3 | +8 | 8 | 0 | 0 | 89.66 |
| Adopter 1 | `src/tui/preview.rs::table_lines:327` | 10 | 3 | +7 | 7 | 0 | 0 | 93.94 |
| Adopter 2 | `crates/h3s-controllers/src/workload/mod.rs::matches:86` | 13 | 3 | +10 | 10 | 0 | 0 | 45.0 |
| Adopter 2 | `crates/h3s-scheduler/src/placement.rs::alive:135` | 14 | 5 | +9 | 9 | 0 | 0 | 97.06 |
| Adopter 2 | `crates/h3s-storage/src/sqlite.rs::SqliteStore::changes:210` | 10 | 1 | +9 | 9 | 0 | 0 | 98.0 |
| Adopter 2 | `crates/h3s-storage/src/sqlite.rs::SqliteStore::mutate:142` | 9 | 1 | +8 | 8 | 0 | 0 | 96.67 |
| Adopter 2 | `crates/h3s-supervisor/src/lib.rs::Registration::serve:203` | 14 | 6 | +8 | 8 | 0 | 0 | 78.95 |

#### Top negative deltas as configured (`syn < cargo-crap`)

| Subject | Function (path:line) | Syn CC | Cargo CC | Delta | clos | wild | try | Cov % |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Kit | `crates/cargo-tops/src/adopt/evidence.rs::Scan::bracket:222` | 3 | 4 | -1 | 0 | 1 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/adopt/tools.rs::install:187` | 3 | 4 | -1 | 0 | 1 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/baseline.rs::Count::deserialize:114` | 4 | 5 | -1 | 0 | 1 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/baseline.rs::StrScan::step:545` | 5 | 6 | -1 | 0 | 1 | 0 | 100.0 |
| Kit | `crates/cargo-tops/src/baseline.rs::check_init_layer:725` | 4 | 5 | -1 | 0 | 1 | 0 | 100.0 |
| Adopter 1 | `src/lua/snapshot.rs::table:17` | 8 | 43 | -35 | 0 | 0 | 35 | 95.74 |
| Adopter 1 | `crates/lapis-lattice/src/sqlite.rs::search:248` | 25 | 39 | -14 | 0 | 0 | 14 | 93.88 |
| Adopter 1 | `crates/lapis-lattice/src/refresh.rs::refresh:33` | 12 | 25 | -13 | 0 | 0 | 13 | 94.34 |
| Adopter 1 | `crates/lapis-lattice/src/sqlite.rs::hydrate_chunk:373` | 3 | 15 | -12 | 0 | 0 | 12 | 88.89 |
| Adopter 1 | `crates/lapis-lattice/src/sqlite.rs::documents:440` | 7 | 18 | -11 | 1 | 0 | 12 | 95.74 |
| Adopter 2 | `crates/h3s/src/main.rs::run_server:912` | 23 | 53 | -30 | 0 | 1 | 29 | 73.25 |
| Adopter 2 | `crates/h3s-kubelet/src/volumes.rs::project:507` | 18 | 43 | -25 | 0 | 0 | 25 | 90.91 |
| Adopter 2 | `crates/h3s-kubelet/src/lib.rs::Agent::connect:174` | 19 | 43 | -24 | 2 | 0 | 26 | 89.66 |
| Adopter 2 | `crates/h3s-apiserver/src/token.rs::create:75` | 24 | 46 | -22 | 0 | 1 | 21 | 78.85 |
| Adopter 2 | `crates/h3s-kubelet/src/runtime.rs::Runtime::sweep:126` | 25 | 45 | -20 | 1 | 0 | 21 | 16.19 |

#### Top negative deltas after removing `try-weight` (rule-only)

These are the negative rule deltas (wildcard arms minus closure attribution) once both sides are normalized to `?` weight 0. They isolate the match-arm wording decision for Protocol 2.0.

| Subject | Function (path:line) | Syn CC | Cargo CC at weight 0 | Normalized delta | clos | wild |
|---|---|---:|---:|---:|---:|---:|
| Kit | `crates/cargo-tops/src/adopt/evidence.rs::Scan::bracket:222` | 3 | 4 | -1 | 0 | 1 |
| Kit | `crates/cargo-tops/src/adopt/tools.rs::install:187` | 3 | 4 | -1 | 0 | 1 |
| Adopter 1 | `src/tui/keys.rs::App::key_overlay:300` | 85 | 95 | -10 | 0 | 10 |
| Adopter 1 | `src/tui/preview.rs::render_blocks:135` | 66 | 70 | -4 | 0 | 4 |
| Adopter 1 | `crates/lapis-desktop/src/vim.rs::Vim::key:141` | 91 | 94 | -3 | 2 | 5 |
| Adopter 1 | `crates/lapis-desktop/src/workspace.rs::Workspace::key:456` | 58 | 61 | -3 | 0 | 3 |
| Adopter 2 | `crates/h3s-apiserver/src/wire.rs::to_json:120` | 35 | 39 | -4 | 0 | 4 |
| Adopter 2 | `crates/h3s-apiserver/src/authz.rs::escalation:229` | 15 | 17 | -2 | 0 | 2 |
| Adopter 2 | `crates/h3s-apiserver/src/read.rs::watch:121` | 14 | 16 | -2 | 0 | 2 |
| Adopter 2 | `crates/h3s-apiserver/src/rest.rs::verb:79` | 18 | 20 | -2 | 0 | 2 |

### CRAP cap crossings (`CRAP > 6.0`)

| Subject | `syn` over cap | `cargo-crap` over cap | Flips to `syn` (new over) | Flips to `cargo` (no longer over) | Coverage-missing |
|---|---:|---:|---:|---:|---:|
| Kit | 5 | 1 | 4 | 0 | 0 |
| Adopter 1 (`lapis-lattice`) | 376 | 443 | 24 | 91 | 170 |
| Adopter 2 (`hedronetes-h3s`) | 205 | 262 | 16 | 73 | 1 |

- **Kit new crossings under `syn`:** `crates/cargo-tops/src/gate/judge.rs::command_count` (CC 5 -> 8, 100% cov, CRAP 5 -> 8), `crates/cargo-tops/src/facts.rs::versioned` (CC 4 -> 7, CRAP 4 -> 7), `crates/cargo-tops/src/doctor.rs::tool_pins` (CC 6 -> 7, CRAP 6 -> 7), `crates/cargo-tops/src/baseline.rs::check_object_layout` (CC 4 -> 6, 86.36% cov, CRAP 4.04 -> 6.09). The kit's existing over-cap function `crates/cargo-tops/src/main.rs::run_project` (CC 8, CRAP 8) is over under both tools and remains covered by its existing `crap` exemption.
- **Adopter flips:** `lapis-lattice` gains 24 crossings and loses 91; `hedronetes-h3s` gains 16 and loses 73. New crossings are closure-heavy functions (e.g. `LiveEditor::paint` 1.00 -> 17.15, `workload/mod.rs::matches` 4.50 -> 41.12, `placement.rs::alive` 5.00 -> 14.00). Functions that stop crossing under `syn` are mostly the `try-weight` configuration effect (e.g. `crates/h3s-proxy/src/nft.rs::Backend::command`, `crates/h3s-storage/src/postgres.rs::PostgresStore::*`, `crates/tome-eval/src/answer.rs::*`), with some wildcard-arm reductions and some coverage-missing (pessimistic 0%) functions.
- These crossing counts are not a threshold change; they show why a switch to native CC must be a Protocol 2.0 migration decision with a ratchet/migration plan, not a silent 1.x patch.

---

## Recommendation for Slice 3.2 / Protocol 2.0

1. **Make native `syn` CC the normative complexity backend in Protocol 2.0.** Count base `1` plus `if`/`else if`, `for`, `while`, `loop`, `&&`, `||`, and non-default `match` arms; attribute decisions inside closures to the enclosing function and report closure-hidden decisions separately. Use `syn` alone (the kit already locks `syn 3.0.6`); no external `cargo-crap` process is required for the complexity metric.
2. **Codify the match-arm rule explicitly.** The current protocol wording excludes a trivial `_` discard; `cargo-crap 0.9.0` counts every arm. Protocol 2.0 should state one rule (recommended: non-default match arms, matching this study) so the native implementation and the wording cannot drift.
3. **Remove `try-weight` configuration drift.** Make `?` weight a single protocol rule (this study's native baseline uses `0.0` matching the kit drop-in `.cargo-crap.toml`, and always reports `?` counts separately), rather than letting an omitted `.cargo-crap.toml` key silently select `cargo-crap`'s default `1.0`. Both adopters currently omit the key; that is the largest source of as-configured disagreement.
4. **Keep `cargo-crap 0.9.0` as the cross-check during 3.x.** Continue ingesting `cargo-crap` JSON and comparing native CC until Protocol 2.0 lands. `cargo-crap 0.9.0` is a useful independent oracle and its coverage report is already part of the gate; the native backend closes the closure hole and removes config ambiguity.
5. **Plan the migration/ratchet before switching.** Under the kit's hard cap 6, native `syn` yields 5 functions over cap versus 1 with `cargo-crap` (4 new crossings listed above). The 2.0 baseline/migration step in Slice 3.2 should record or address those crossings (and adopter flips) rather than silently changing pass/fail behavior in 1.x.
6. **No CRAP formula or threshold changes in 1.x.** `CRAP = CC^2 * (1 - cov)^3 + CC`, the 6/4/8 class caps, and all existing `1.7.0`/`1.8.0` compatibility remain untouched by this decision note. The formula/threshold backend change belongs with the Protocol 2.0 rewrite and migration.
