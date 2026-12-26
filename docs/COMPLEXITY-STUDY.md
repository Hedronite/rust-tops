# Complexity Study — Static Asymptotic Complexity v1 Across 7 Real Rust Trees

- **Date:** 2026-12-26
- **Base:** `Hedronite/rust-tops` `main` at `bc3f2d1c4e5b3d4744f7a614a2f8f2e761108ddf` (Protocol `2.2.0`, package `0.14.0`)
- **Host:** Apple Silicon macOS (Rust `1.99.1`, release build of `cargo-tops`)
- **Scope:** Read-only `cargo tops complexity --json` audit across the kit (`rust-tops` root), the `examples/parser-codec` exemplar, and shallow read-only `/tmp` clones of all 5 public `Hedronite/*` Rust adopters (`geode`, `phantom`, `facet`, `lapis-lattice`, `hedronetes-h3s`). **Zero edits, commits, or PRs were made to any adopter repository.**

## Executive summary

Across **46 crates and 10,389 production functions**, `cargo tops complexity --json` completes in **890.8 ms total** (~**0.086 ms/function**), matching the cost of the existing `syn`-based `cargo tops check` scan (`132.4 ms` vs `127.2 ms` median on `rust-tops` root).

Three empirical conclusions directly calibrate v2:

1. **Keep `complexity` opt-in / advisory by default and enforce on `hot_paths` + diffs.** On `examples/parser-codec` (tight library hot path), the analyzer produces **0 structural and 0 heuristic findings**. Across broad workspaces, `O(n^2+)` structural hits occur in ~1.3% of functions (`140 / 10,389`), and `alloc-in-loop` dominates finding volume (`1,018 / 1,351` = `75.4%`).
2. **Keep `contains-in-loop` strictly `untyped-heuristic` (advisory).** It flags `189` sites (`1.8%` of functions) — catching real `O(n^2)`/`O(n^3)` `Vec::contains` deduplication bugs (e.g., `lapis-lattice`'s `graph_data.rs:397`), while also firing on `HashSet`/`BTreeSet::contains`, `str::contains`/`str::find`, and tiny constant slices because `syn` lacks type information.
3. **Top three high-ROI v2 precision upgrades:**
   - **Branch-aware recursion counting:** distinguish same-path multi-recursion (true `O(2^n)` backtracking like `scope.rs::{path_matches, name_matches}`) from mutually exclusive `match` arms walking disjoint AST/JSON subtrees (linear in tree size).
   - **Constant-binding propagation for `const [&str; K]`:** eliminate false loop-depth inflation when iterating named constant arrays (e.g., `FLAG_ENV_KEYS: [&str; 2]` in `facts/commands.rs:634-640`).
   - **No Lean law `H-54` yet:** defer `H-54` until receiver-type and branch-aware recursion refinements stabilize; `complexity-underclaim` already enforces verified `// tops:complexity` assertions without adding a noisy protocol law.

---

## Subjects, commits, and methodology

| Subject | Commit | Crates | Config handling | Production fns | Wall time (ms) |
| :--- | :--- | ---: | :--- | ---: | ---: |
| `Hedronite/rust-tops` (root) | `bc3f2d1c` | 1 | Native `2.x` | 1,793 | 133.0 |
| `Hedronite/rust-tops/examples/parser-codec` | `bc3f2d1c` | 1 | Native `2.x` | 7 | 4.9 |
| `Hedronite/geode` | `2ea830d7` | 5 | In-scratch `migrate` (exit 0, 261 ms) | 1,147 | 115.7 |
| `Hedronite/phantom` | `a7be9b72` | 10 | In-scratch `migrate` (exit 0, 282 ms) | 2,370 | 177.9 |
| `Hedronite/facet` | `193a7b0d` | 10 | Native `2.x` | 1,371 | 134.5 |
| `Hedronite/lapis-lattice` | `26d77392` | 6 | In-scratch `migrate` (exit 0, 31 ms) | 1,352 | 123.6 |
| `Hedronite/hedronetes-h3s` | `7641b504` | 13 | In-scratch `migrate` (exit 0, 89 ms) | 2,349 | 201.2 |
| **Total** | — | **46** | **0 scan errors** | **10,389** | **890.8** |

**Exact reproduction (read-only scratch clones):**

```sh
cargo build --release --locked -p cargo-tops
BIN="$PWD/target/release/cargo-tops"
for repo in geode phantom facet lapis-lattice hedronetes-h3s; do
  git clone --depth 1 "https://github.com/Hedronite/$repo.git" "/tmp/study/$repo"
  # If the adopter is still on Protocol 1.x, migrate strictly inside the /tmp clone:
  # "$BIN" migrate --path "/tmp/study/$repo"
  for yaml in "/tmp/study/$repo"/crates/*/rust-tops.yaml; do
    "$BIN" complexity --path "$(dirname "$yaml")" --json
  done
done
```

> **Transparency note:** Four adopters (`geode`, `phantom`, `lapis-lattice`, `hedronetes-h3s`) were on Protocol `1.x` at audit time, so `cargo tops migrate --path .` was run **strictly inside the disposable `/tmp` clones** (31–282 ms, exit `0`, zero warnings preventing scan) before invoking `cargo tops complexity --json`. `rust-tops` root, `examples/parser-codec`, and `facet` ran natively on `2.x`. All `/tmp` clones were deleted after data collection.

---

## Wall-clock cost vs existing `syn` scans

Measured on `rust-tops` root (`1,793` production functions, median of 5 runs on Apple Silicon macOS, Rust `1.99.1`):

| Command | Median | Min | Max | Notes |
| :--- | ---: | ---: | ---: | :--- |
| `cargo-tops complexity --json` | **132.4 ms** | 132.1 ms | 132.9 ms | Full AST scan, call graph, under-claim check, JSON emit |
| `cargo-tops check` (incl. `hot_paths` `syn` scan) | **127.2 ms** | 123.1 ms | 128.0 ms | Config/schema/tier/lock + `hot_paths` `syn` walk |

For reference, `docs/CRAP-STUDY.md` measured raw `syn` parsing alone at `49 ms` (kit), `100 ms` (`lapis-lattice`), and `44 ms` (`hedronetes-h3s`). Adding full complexity analysis + call-graph reachability + JSON output runs in **~2.7× raw parse** on the kit and stays under **202 ms** on even the largest 13-crate, 2,349-function workspace (`hedronetes-h3s`), confirming `complexity` belongs cleanly in Tier `0`.

---

## Order distribution and findings breakdown

### Time-order distribution (functions)

| Subject | `O(1)` | `O(n)` | `O(n log n)` | `O(n^2)` | `O(n^3)` | `O(2^n)` | Functions with `unknown_reasons` |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `rust-tops` (root) | 1,514 | 237 | 24 | 14 | 1 | 3 | 732 (40.8%) |
| `examples/parser-codec` | 5 | 2 | 0 | 0 | 0 | 0 | 3 (42.9%) |
| `Hedronite/geode` | 982 | 137 | 9 | 17 | 0 | 2 | 659 (57.5%) |
| `Hedronite/phantom` | 1,941 | 350 | 41 | 36 | 2 | 0 | 951 (40.1%) |
| `Hedronite/facet` | 1,178 | 157 | 14 | 15 | 1 | 6 | 681 (49.7%) |
| `Hedronite/lapis-lattice` | 1,101 | 189 | 22 | 31 | 5 | 4 | 499 (36.9%) |
| `Hedronite/hedronetes-h3s` | 2,075 | 237 | 14 | 16 | 2 | 5 | 1,336 (56.9%) |
| **Total** | **8,796** | **1,309** | **124** | **129** | **11** | **20** | **4,861 (46.8%)** |

Space bounds across all 10,389 functions: `O(1)` `9,899` (`95.3%`), `O(n)` `449` (`4.3%`), `O(n^2)` `37` (`0.4%`), `O(n^3)` `4` (`0.04%`).

### Findings by kind

| Subject | `alloc-in-loop` | `nested-loop` | `mutual-recursion` | `recursion` | `exponential-recursion` | `sort-in-loop` | `shift-in-loop` | `contains-in-loop` (heuristic) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `rust-tops` (root) | 111 | 16 | 33 | 12 | 3 | 0 | 0 | 21 |
| `examples/parser-codec` | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `Hedronite/geode` | 118 | 18 | 0 | 1 | 2 | 1 | 0 | 22 |
| `Hedronite/phantom` | 218 | 41 | 40 | 3 | 0 | 4 | 0 | 31 |
| `Hedronite/facet` | 220 | 19 | 2 | 16 | 6 | 0 | 0 | 37 |
| `Hedronite/lapis-lattice` | 233 | 48 | 6 | 11 | 4 | 2 | 0 | 53 |
| `Hedronite/hedronetes-h3s` | 118 | 26 | 12 | 2 | 5 | 0 | 0 | 25 |
| **Total** | **1,018** | **168** | **93** | **45** | **20** | **7** | **0** | **189** |

### Explicit `unknown_reasons` markers (function-tag counts)

| Subject | `cross-module-call` | `async-state-machine` | `dyn-trait-dispatch` | `macro-loop` | `indirect-call` |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `rust-tops` (root) | 717 | 0 | 0 | 27 | 3 |
| `examples/parser-codec` | 3 | 0 | 0 | 0 | 0 |
| `Hedronite/geode` | 655 | 0 | 1 | 10 | 2 |
| `Hedronite/phantom` | 930 | 0 | 28 | 7 | 2 |
| `Hedronite/facet` | 652 | 32 | 9 | 16 | 1 |
| `Hedronite/lapis-lattice` | 477 | 43 | 38 | 4 | 0 |
| `Hedronite/hedronetes-h3s` | 1,052 | 608 | 74 | 7 | 1 |
| **Total** | **4,486** | **683** | **150** | **71** | **9** |

---

## Manual false-positive triage

### 1. Structural `O(2^n)` (`exponential-recursion`, 20 total)

- **Genuine worst-case `O(2^n)` backtracking (true positives):**
  - `rust-tops/crates/cargo-tops/src/scope.rs:142` (`path_matches`) — recursive `**` glob matching with `(0..=parts.len()).any(...)` backtracking.
  - `rust-tops/crates/cargo-tops/src/scope.rs:157` (`name_matches`) — recursive `*` wildcard matching with `(0..=name.len()).any(...)` backtracking.
- **Disjoint-branch tree walks (false positives for `O(2^n)`; actually `O(size)`):**
  - `rust-tops/crates/cargo-tops/src/source_facts.rs:1408` (`static_path`) — mutually exclusive `match expr` arms unwrapping `Expr::Reference` / `Expr::Paren`.
  - `geode/crates/geode-core/src/event.rs:119` (`walk`) and `manifest.rs:72` (`write_canonical`) — `serde_json::Value` tree traversals across disjoint `Object` / `Array` arms.
  - `facet/crates/core/src/request_resolution.rs:283` (`transform_authentication_value`) and `crates/facet/src/lib.rs:455` (`redact_strings`) — disjoint `match` arms walking structured values.
  - `hedronetes-h3s/crates/h3s-apiserver/src/lib.rs:149` (`json_at_mut`), `patch/strategic.rs:258` (`fresh`, explicitly capped at `depth > 64`), and `crates/h3s-proxy/src/nft.rs:199` (`normalize`) — recursive JSON tree transforms.

**Takeaway:** In real Rust code, ~80–90% of `>= 2` self-call sites are disjoint `match`-arm tree walks rather than true exponential branching. Distinguishing same-arm/same-path multi-recursion from mutually exclusive arms is the single highest-precision v2 improvement.

### 2. Structural `O(n^2)` / `O(n^3)` (`nested-loop`, `sort-in-loop`)

- **True algorithmic hotspots worth tracking:**
  - `phantom/crates/phantom-fractal-git/src/score.rs:171` (`score`, `O(n^3)`) — pairwise co-change tallying `for a` × `for b in &kept[i+1..]` inside a commit loop.
  - `hedronetes-h3s/crates/h3s-apiserver/src/authz.rs:364` (`granted`, `O(n^3)`) — 4-level Cartesian product over `verbs × groups × resources × names` cloning all strings in the inner loop.
  - `hedronetes-h3s/crates/h3s-apiserver/src/services.rs:98` (`published`, `O(n^3)`) — nested scan over services and ports.
  - `facet/crates/facet-record/src/diff.rs:290` (`unified_diff`) — quadratic/cubic diff structure (expected for general diffing, candidate for a documented bound).
- **Benign / overstated structural patterns:**
  - `rust-tops/crates/cargo-tops/src/facts/commands.rs:640` (`workflow_env_tokens`, flagged `O(n^3)`) — inner loop iterates `const FLAG_ENV_KEYS: [&str; 2]`, a named constant array rather than an inline literal `[a, b]`.
  - `rust-tops/crates/cargo-tops/src/adopt/workspace.rs:265` (`rust_files`, flagged `O(n^2)`) — `while let Some(next) = open.pop()` + `for entry in read_dir(&next)` is a graph/tree walk of total cost `O(V + E)`, not `O(V × E)`.
  - `rust-tops/crates/cargo-tops/src/adopt/flow.rs:48` (`prove`, flagged `O(n^2)`) — error-rollback cleanup running at most once on early return.

### 3. Untyped heuristic (`contains-in-loop`, 189 total = `1.8%` of functions)

- **Genuine `O(n^2)`/`O(n^3)` bug caught:**
  - `lapis-lattice/crates/lapis-desktop/src/graph_data.rs:397` (`scene_for`) — `if seen.contains(&id) { continue; } seen.push(id);` on a `Vec` inside a 2-level hop-expansion loop. Converting `seen` to a `HashSet` eliminates linear membership scans.
- **Benign / false-positive noise without type info:**
  - `HashSet`/`BTreeSet::contains` (e.g., `lapis-lattice/crates/lapis-desktop/src/code_view.rs:283,286`, `hedronetes-h3s/crates/h3s-api/src/pod_profile.rs:507`).
  - `str::contains` / `str::find` on single short tokens or delimiters (e.g., `facet/crates/core/src/environment.rs:553,557`, `hedronetes-h3s/crates/h3s/src/main.rs:411`, `lapis-lattice/crates/lapis-desktop/src/html.rs:48,120`).
  - Small constant slice lookups (e.g., `hedronetes-h3s/crates/h3s-apiserver/src/admission.rs:202`, `SAFE_SYSCTLS.contains(...)`).

This directly validates keeping `contains-in-loop` tagged `untyped-heuristic` and excluded from structural floor checks.

---

## Recommendations for v2 calibration

| Class | Recommended `hot_path_max` | Recommended `diff_max` | Rationale |
| :--- | :--- | :--- | :--- |
| `parser-codec`, `no-std-embedded`, `unsafe-kernel` | `O(n log n)` | `O(n^2)` | Zero findings on `examples/parser-codec`; matches default Protocol `2.2.0` policy |
| `library-core`, `ffi-bridge` | `O(n log n)` | `O(n^2)` | Protects hot library entry points while allowing occasional non-hot `O(n^2)` |
| `binary-cli`, `binary-service`, `library-util` | `O(n^2)` (advisory first) | `O(n^2)` | Reduces noise on CLI orchestration / config walks until branch-aware recursion lands |
| `concurrency-runtime`, `proc-macro` | `O(n^2)` (advisory) | `O(n^2)` | High `async-state-machine` / macro rates (`36.9%–57.5%` unknown) favor advisory signal first |

### Prioritized v2 backlog

1. **Branch-aware recursion classification** — separate same-path multi-recursion from mutually exclusive `match` arms so tree walks report `recursion` (or `tree-walk`) rather than `exponential-recursion` `O(2^n)`.
2. **Named `const` array bound propagation** — track `const X: [T; K]` within the same file so `for k in FLAG_ENV_KEYS` is excluded just like an inline array literal.
3. **Optional receiver-type hint for `contains-in-loop`** — recognize obvious `HashSet`/`BTreeSet`/`str` literals/annotations locally before escalating to full type resolution; keep `contains-in-loop` advisory until precision exceeds `>= 70%`.
4. **Defer `H-54` Lean law** — `complexity-underclaim` plus opt-in `gates.complexity` already enforce the anti-rubber-stamp invariant cleanly in Protocol `2.2.0`. Revisit a bookkeeping-only `H-54` law once items 1–2 ship and the false-positive rate on `O(2^n)`/`O(n^3)` drops below `20%`.
