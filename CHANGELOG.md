# Changelog

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

Versioning follows [SemVer 2.0.0](https://semver.org/) **per artifact**:

| Plane | What | Where |
| --- | --- | --- |
| Protocol | rust-tops contract | `PROTOCOL.md` header (`2.3.0`) and `schema/` |
| Package | `cargo-tops` and git tag | `v0.16.0`, Cargo `0.16.0` |

Do not mix planes. Protocol 1.0.0 shipped under tags `v0.1.0` through `v0.1.4`. Protocol 1.1.0 first ships with package 0.2.0. Protocol 1.2.0 first ships with package 0.4.0. Protocol 1.3.0 and 1.4.0 first ship with package 0.5.0. Protocol 1.5.0 first ships with package 0.6.0. Protocol 1.6.0 first ships with package 0.7.0. Protocol 1.7.0 first ships with package 0.8.0. Protocol 1.8.0 first ships with package 0.9.0. Protocol 1.9.0 first ships with package 0.10.0. Protocol 2.0.0 first ships with package 0.12.0. Protocol 2.1.0 first ships with package 0.13.0. Protocol 2.2.0 first ships with package 0.15.0. Protocol 2.3.0 first ships with package 0.16.0.

## [Unreleased]

## [0.16.0] - 2026-12-26

**Package 0.16.0, Protocol `2.3.0` (additive): closes Phase 6 Family Core (`45/45` roadmap slices) by vendoring `Hedronite/tops-core v1.0.0` offline, embedding Option P-B synced `PROTOCOL.md` sections, replaying Tier A Lean algebra in production `tops_core.rs`, shipping opt-in `--core-exit-codes` (`2 > 4 > 3 > 1 > 0`, Path E-1 legacy defaults preserved) and the canonical offline-validated `tops_core` report envelope, and verifying Tier B `conformance/cli-map.toml` + `TC-01`..`TC-30` behavioral tests.** `Cargo.lock` changes strictly `cargo-tops 0.15.0 → 0.16.0`; `rust-tops.lock`, `flake.lock`, `tops-core.lock`, `tops-core/`, and frozen files are untouched.

### Added

- **Offline `Hedronite/tops-core v1.0.0` vendor & Option P-B sync.** Vendors `tops-core/` pinned by `tops-core.lock` (`manifest_sha256` verified by `xtask/src/tops_core.rs`), embeds 5 synced `PROTOCOL.md` marker blocks alongside the sibling §1..§20 index table while keeping §0..§24 anchors stable, and enforces drift checks in `xtask sync --check`.
- **Production `tops_core.rs` Tier A replay & opt-in `--core-exit-codes`.** Implements `worse`, `layer_verdict`, `live_expiry`, `laws_layer_x3`, `ci_truthy`, `join_exit`, `resolve_phase4`, and `scope_complete` replaying all 7 tables of `tops-core/conformance/core-algebra.json`. Adds opt-in `--core-exit-codes` (`Kind::CiPolicy` exit `4` for `CI=true` `--dry-run` or incomplete `--only` scope, `2 > 4 > 3 > 1 > 0` precedence) while keeping legacy exit defaults intact under Path E-1 (breaking flips deferred to `3.0.0`).
- **Protocol 2.3.0 (additive): `tops_core` report envelope.** Bumps `PROTOCOL_VERSION` and `migrate` target to `2.3.0` (`2.0.0`, `2.1.0`, and `2.2.0` instances remain valid with no forced migration). Embeds the canonical `tops_core` summary object in `report.json` matching vendored `tops-core/schema/report-envelope.schema.json` (single `today_utc` capture, `exit_code_compat: "legacy" | "v1-core"`, `laws.ratchet_held: 0`, `only: array | null`, deduplicated `problems_count`, `members_summary: null`), adds `"ci-policy-refusal"`, exit code `4`, and optional `"tops_core"` to `schema/gate-report.schema.json`, and validates emitted `report.json` `tops_core` offline (`retrieve=deny_retrieve`) in CI.
- **Tier B behavioral conformance (`conformance/cli-map.toml` & `TC-01`..`TC-30`).** Maps all 30 scenarios from `tops-core/conformance/cli-scenarios.json` with zero gaps and zero duplicates (`22` tested in `crates/cargo-tops/tests/tops_core_conformance.rs`, `8` code-cited `not_applicable` under Path E-1 / single-unit CLI scope), guarded by `cli_map_covers_all_thirty_scenarios_with_zero_gaps`.

### Fixed

- **Live-advisory failure preservation under `--core-exit-codes` (`TC-18`).** `core_exit_kind` now retains `1` in `join_exit` whenever `!judged.failed.is_empty()` so failing live-advisory runs keep `exit_code: 0` and `enforced: false` while faithfully reporting `kind: "fail"`, `ok: false`, `exit_cause: "gate_failure"`, and `run_outcome: "fail"`.

## [0.15.0] - 2026-12-26

**Package 0.15.0, Protocol `2.2.0` (additive): ships Static Asymptotic Complexity v1 — native `syn 3.0.6` complexity analyzer, verified `// tops:complexity` anti-rubber-stamp annotations, opt-in tier-0 `complexity` gate layer (`38/84 = 45.2%` judged, `trick_corpus` `30/32 = 93.8%`), agent skills integration (`133` synced copies), and the empirical 5-adopter study (`docs/COMPLEXITY-STUDY.md`).** `Cargo.lock` changes strictly `cargo-tops 0.14.0 → 0.15.0`; `rust-tops.lock`, `flake.lock`, and frozen files are untouched.

### Added

- **Native static asymptotic complexity engine & `cargo tops complexity` CLI.** Added `crates/cargo-tops/src/complexity/` powered by `syn 3.0.6` (zero new external `Cargo.lock` crates): `Order` lattice, `// tops:complexity` annotation parser (skipping contiguous `//` and `#[...]` attributes) with verified anti-rubber-stamp `complexity-underclaim` detection, AST loop/sort/shift/alloc/heuristic/unknown scanner with constant-bound exclusions, direct/mutual/exponential recursion detection, concrete rewrite hints, and `--base <REF>` diff filtering via `patch_coverage::parse_diff`.
- **Protocol 2.2.0 (additive): opt-in tier-0 `complexity` layer and `gates.complexity` policy.** Adds `("complexity", 0)` to `TIERS` (`21 → 22`), `"complexity"` to `schema/rust-tops.schema.json` `layers[].id`, optional `gates.complexity` (`mode`, `hot_path_max`, `diff_max`, `fail_on_underclaim`, `additionalProperties: false`, enforcement map **38/84 = 45.2%**), and optional `judged.complexity` in `schema/gate-report.schema.json`. Valid `2.0.0` and `2.1.0` instances remain valid with no forced migration; `init` emits `2.2.0` with `complexity` disabled by default across all 11 init goldens, and `migrate` upgrades `1.x` to `2.2.0`.
- **Tier-0 in-process `complexity` gate runner & 2 adversarial trick fixtures.** Wires in-process execution and judging against `diff_max` and `crate.hot_paths` (`hot_path_max`), honoring active dated exemptions, keeping `untyped-heuristic` advisory, and failing on `complexity-underclaim` when `fail_on_underclaim: true` even in advisory mode. Adds `complexity-underclaim` and `nested-loop-hot-path` trick fixtures (`trick_corpus` **30/32 = 93.8%**, packaged payload **166 / 167** total).
- **Agent skills integration for `complexity-v1`.** `rust-tops-style.nu` attaches structured asymptotic complexity findings and rewrite hints under `data.complexity` when `cargo-tops` is on `PATH` and `rust-tops.yaml` exists (degrading cleanly to `[]` otherwise without altering `ok` for advisory findings); `rust-tops-review.nu style` filters and passes through `data.complexity` with exact diff parity; `rust-tops-gate.nu` adds `complexity:` remedies enriched with `judged.complexity` finding hints. Synced across all 4 tool directories (`133` copies) with seeded quadratic and under-claim evaluation tests.
- **Empirical complexity study (`docs/COMPLEXITY-STUDY.md`).** Audits `cargo tops complexity --json` across 46 crates / 10,389 production functions (`rust-tops`, `examples/parser-codec`, and read-only clones of `geode`, `phantom`, `facet`, `lapis-lattice`, and `hedronetes-h3s`; `890.8 ms` total, `132.4 ms` median on `rust-tops` root vs `127.2 ms` for `check`), documenting manual false-positive triage across `O(2^n)`, `O(n^3)`, `O(n^2)`, and `contains-in-loop` plus v2 calibration recommendations. Linked from `README.md`.

## [0.14.0] - 2026-12-25

**Package 0.14.0 (protocol stays `2.1.0`), closing Phase 4 (7/7): all 11 schema crate classes ship embedded profiles (8 stable, 3 proposed), and the Nix `devShell` pins all 10 `rust-tops.lock` tools at exact versions with `nix flake check` running in CI.** `Cargo.lock` changes strictly `cargo-tops 0.13.0 → 0.14.0`; `rust-tops.lock`, `flake.lock`, and frozen files are untouched.

### Added

- **Nix `devShell` at exact `rust-tops.lock` versions and `nix flake check` in CI.** Added `nix/lock-tools.nix` pinning `cargo 1.99.1` (official `gnu` tarball with `autoPatchelfHook` on Linux because upstream `musl` `cargo` is dynamically linked), `cargo-nextest 0.9.145`, `cargo-deny 0.18.9`, and `nushell 0.108.0` (static `musl` on Linux) from official release tarballs with real SRI hashes across `x86_64-linux`, `aarch64-linux`, and `aarch64-darwin` (no `x86_64-darwin`, zero new flake inputs, `rust-tops.lock` and `flake.lock` untouched). Expanded `devShells.<system>.default` to all 10 locked tools alongside `rustc`/`clippy`/`rustfmt 1.99.1`, `cargo-llvm-cov 0.9.1`, and `cargo-mutants 27.1.0` from `nixpkgs`. Added sandboxed `checks.<system>.devshell-lock-verify` verifying `cargo-tops lock --verify --max-tier 1` and exact `cargo`/`cargo-nextest`/`cargo-deny`/`nu` versions, plus a `flake-check` job running `nix flake check --no-update-lock-file --no-accept-flake-config --system x86_64-linux` in `.github/workflows/nix-tops.yml`. Updated `README.md` and `docs/CLI.md`.

- **Three proposed crate-class profiles (`binary-service`, `concurrency-runtime`, `proc-macro`).** All 11 schema classes now ship embedded profiles under `crates/cargo-tops/templates/profiles/` synced to `profiles/` (`copies.toml` 97 blocks / 133 copies, packaged payload 162 / 163 total). Each new profile carries `status: proposed` (omitted from closed `rust-tops.yaml` instances), the 10 static `required_laws`, `crap.threshold: 8`, and `mutation: diff / 85 / 0`: `binary-service` (`85/80`), `concurrency-runtime` (`90/85`, `concurrency` layer disabled until a loom runner ships), and `proc-macro` (`85`, `region_min_pct` explicitly dropped via null overlay, `compile-fail` layer enabled at tier 2). `cargo tops init` prints a proposed-profile note on stderr and records it in `RUST-TOPS.md`. All 11 init goldens, `profiles_cli`, `tiers`, and `README.md` are updated.

## [0.13.0] - 2026-12-25

**Protocol 2.1.0 (additive) on package 0.13.0: tier-2 `snapshot`/`compile-fail` crediting, fail-closed deep Tier 3–4 runners (`miri`, `fuzz`, `bench-callgrind`, `formal-kani` + `.github/workflows/deep-nightly.yml`), `crate.hot_paths` real-symbol resolver, `examples/parser-codec` exemplar with zero new root `Cargo.lock` crates, Kani `0.68.0` varint pilot (`--default-unwind 12`) + `cfg(kani)` scanner skips, enforcement map 34 of 80 keys judged (42.5%), and trick corpus 28 of 30 caught (93.3%).** Valid `2.0.0` instances remain valid with no forced migration; `Cargo.lock` changes strictly `cargo-tops 0.12.0 → 0.13.0`.

### Added

- **Kani varint pilot and `cfg(kani)` scanner skips.** `examples/parser-codec` now ships bounded `#[kani::proof]` / `#[kani::unwind(12)]` harnesses in `src/kani_proofs.rs` (referenced by `#[cfg(kani)] mod kani_proofs;` in `src/lib.rs`, with `unexpected_cfgs = { level = "warn", check-cfg = ['cfg(kani)'] }` under `[lints.rust]` and `unsafe_code = "forbid"` untouched): arbitrary-`u64` varint encode→decode round-trip with a `1..=10`-byte bound, and arbitrary `0..=10`-byte input decode panic-freedom with canonical remainder and re-encode equivalence. `source_facts` and native `syn` CRAP skip `#[cfg(kani)]`/`#[kani::proof]` modules/items/functions so proofs never inflate public API, complexity, closure, unwrap or assertion facts or `crap.json`; `hot_paths` already rejects them and now tests module- and file-qualified forms. `.cargo/mutants.toml` excludes `src/kani_proofs\.rs$` across the template, drop-in and init golden. The `formal-kani` runner now runs `cargo kani -p <crate> --default-unwind <n>` so the multi-crate workspace compiles only the gated package; `.github/workflows/deep-nightly.yml`'s `kani` job runs `cargo kani -p parser-codec --default-unwind 12`, and its `miri` job sets `MIRIFLAGS=-Zmiri-disable-isolation` so proptest's `getcwd` failure persistence works under Miri. `PROTOCOL.md`, `README.md`, tests and `deep-nightly` stay in sync; package `0.13.0`; root `Cargo.lock` and frozen files unchanged (only the release bump moves `cargo-tops` to `0.13.0`).

- **`examples/parser-codec` deep-layers exemplar.** `decode_varint` is refactored into semantic helpers (`piece_at`, `check_canonical`) so every production function in the fixture stays `CC <= 6`, `<= 40` lines and `CRAP <= 6.0`, with `unsafe_code = "forbid"` untouched and new boundary tests for max-`u64` 10-byte encoding, shift-63 and 11-byte overflow, truncated/non-canonical inputs, and 0/1/255/truncated/oversize frame boundaries. Added `examples/parser-codec/rust-tops.yaml` (protocol `2.1.0`, `parser-codec` floors, `enforce: hard`, real `hot_paths`, `formal.unwind_bound_default: 12`, `fuzz`/`formal-kani`/`bench-callgrind` enabled, `bench-criterion`/`miri`/`laws` disabled); `cargo tops check` and `cargo tops gate --max-tier 1` pass on the exemplar. Added root-`workspace.exclude` crates `examples/parser-codec/fuzz/` (libFuzzer `decode` target exercising varint and frame round-trips) and `examples/parser-codec/alloc-test/` (zero-dep counting `GlobalAlloc` proving `0` heap allocations on `decode_varint` and `decode_frame` hot paths), plus zero-dep `examples/parser-codec/benches/hot.rs` (`[[bench]] name = "hot", harness = false`, runnable via `cargo bench --workspace --bench hot`). Root `Cargo.lock` is untouched (0 diff lines); `rust-tops.yml` wires the exemplar `check`, `gate`, alloc test and hot bench into PR CI. Gate coverage runs now pass `--no-default-ignore-filename-regex` with an explicit target/registry/rustc ignore regex so cargo-llvm-cov keeps workspace members under `examples/` in `lcov.info`/`coverage.json` instead of dropping them by default; the `.cargo/mutants.toml` drop-in/template/golden no longer exclude `examples/`, so the exemplar gate tests its real diff mutants (`27` caught, `0` missed/timeout). Package `0.13.0`.

- **`crate.hot_paths` real-symbol resolver.** New `crates/cargo-tops/src/hot_paths.rs` walks production `.rs` files once through `Scope::production` / `scope::crate_root` with `syn 3.0.6` (skipping symlinks, `tests/`/`benches/`/`examples/`, `exclude_globs`, and `#[cfg(test)]`/`#[test]`/`#[cfg(kani)]`/`#[kani::proof]` items; unreadable/non-UTF-8/unparseable files fail closed as `path:line: error`). It resolves file-qualified `<rel>.rs::<symbol>` (normalized `.`/`/`, rejecting absolute paths and `..` escapes) and crate/module-qualified `crate::<mod>::<fn>`, `<mod>::<fn>`, `crate::<mod>::Type::method`, unique `Type::method`, unique bare `<fn>`, and trait default methods, rejecting empty entries/segments, whitespace, wildcards, generics, `self`/`super`, duplicates, ambiguity with sorted candidates, non-function items, and test-only/Kani-only symbols. Both `cargo tops check` and the `gate` preflight call `hot_paths::verify` and exit 2 naming `rust-tops.yaml: crate.hot_paths[i]` before any gate command; `hot_paths: []` passes cleanly. Stale example/template hot paths now name real `examples/parser-codec` symbols (`src/varint.rs::encode_varint`, `src/varint.rs::decode_varint`, `src/lib.rs::decode_frame`); `/crate/hot_paths` is judged in `schema/enforcement.json` (`34 / 80 = 42.5%`), `README.md`, `PROTOCOL.md` (§4, §14, §23), `docs/CLI.md`, `tests/enforcement_map.rs`, and `tests/hot_paths.rs` cover the matrix. `trick_corpus` packaged payload count rises `158 → 159` for `src/hot_paths.rs`; package `0.13.0`; root `Cargo.lock` and frozen files unchanged (only the release bump moves `cargo-tops` to `0.13.0`).

- **Deep Tier 3–4 runners, nightly lock validation, and `deep-nightly.yml`.** `cargo-fuzz` pin aligned `0.12 → 0.13.2` across root/template locks, stubs, fixtures and goldens. `[notes] nightly` is validated as `^nightly-\d{4}-\d{2}-\d{2}$` whenever `miri` or `fuzz` is enabled in range: missing, bare or unreadable exits 2 naming `[notes] nightly` and the fix; `lock --verify --max-tier >= 3` prints the checked nightly line and `doctor` reports it while tier 1 stays clean. `miri` preflights `cargo +<nightly> miri --version` (missing/mismatch → exit 3) then runs `cargo +<nightly> miri test --lib --workspace --all-features`. `fuzz` honours `gates.fuzz.engine` (`libfuzzer`; `afl`/`honggfuzz` exit 2 naming the engine) and `gates.fuzz.pr_smoke_seconds` (default 30), refuses missing/symlink `fuzz/Cargo.toml` or empty targets as a layer failure (never vacuous), and runs sorted/deduped targets via `cargo +<nightly> fuzz run <target> -- -max_total_time=<sec>`; missing cargo-fuzz or nightly toolchain exits 3. `bench-callgrind` is Linux/Valgrind-only: non-Linux or missing `valgrind` is a missing-tool exit 3 with the platform/install hint (never wall-clock fallback); on Linux it runs `valgrind --version` then `cargo bench --workspace --bench hot`. `bench-criterion` stays tier-5 local-only; instruction/cycle regression keys remain declarative. `formal-kani` reads `gates.formal.unwind_bound_default` (default 8) and runs `cargo kani -p <crate> --default-unwind <n>` after requiring at least one `#[kani::proof]` harness in crate sources (including `#[cfg(kani)]` modules, skipping symlinks); zero harnesses fail the layer naming `#[kani::proof]`, never vacuous exit 0; `kani-verifier` stays 0.68.0 isolated from nightly. Root kit `rust-tops.yaml` disables the non-applicable deep layers (`fuzz`, `miri`, `sanitizer`, `formal-kani`, `bench-callgrind`, `bench-criterion`). Added actionlint-clean `.github/workflows/deep-nightly.yml` (`schedule` + `workflow_dispatch`, `permissions: contents: read`, `cancel-in-progress: false`, `ubuntu-24.04`, pinned action SHAs, `--max-tier 4` gate on `examples/parser-codec` plus `fuzz-smoke`/`miri`/`kani`/`callgrind-hot` keyword jobs). Enforcement map rises **30/80 (37.5%) → 33/80 (41.3%)** with judged `/gates/fuzz/engine`, `/gates/fuzz/pr_smoke_seconds`, and `/gates/formal/unwind_bound_default`; README, `PROTOCOL.md` (§10–§12, §14.5, §17), config tests, lock/doctor/gate stubs cover every fail-closed path. Package `0.13.0`; zero new external `Cargo.lock` crates, frozen files untouched.

- **Protocol 2.1.0 additive: tier-2 `snapshot` and `compile-fail` crediting.** `PROTOCOL.md` moves to `2.1.0` with additive `gates.snapshot.test_filter` (default `"snapshot"`) and `gates.compile_fail.test_filter` (default `"compile_fail"`, underscore YAML key while the layer id stays `"compile-fail"`; pattern `^[A-Za-z0-9_]+$`). Both layers now run through the same nextest evidence path as `property` and `acceptance`: `credit::takes_coverage`, `Filters::for_layer`, `plan_for`/`tool_plan` (`selected_tests`), the pinned `cargo-nextest` tool ask, and `exemptions::PRESENCE_LAYERS` (`"snapshot"`, `"compile-fail"`) are extended, with `"2.1.0"` added to `PRESENCE_PROTOCOLS`. A qualifying coverage run credits the layer only on a fresh JUnit report holding a matching passed test; out of range or uncredited it runs `cargo nextest run --no-tests=fail -E 'test(/(^|::)<filter>/)'`; missing or stale reports, failed matching tests and empty selections fail closed; a live whole-crate presence record excuses only `NO_MATCH`/exit 4 as `exempt` (`Vacuous`), and expired or malformed records fail. Valid `2.0.0` instances remain valid (defaults apply without the new keys); `init` emits `2.1.0`, `migrate` upgrades `1.x → 2.1.0`, and `migrate --check` treats valid `2.0.0` configs as clean exit-0 no-ops. Package `0.13.0` with zero new external crates; `crap_syn::CRAP_VERSION`, `rust-tops.lock` `[notes] schema`, `spec/Laws.lean`, `conformance/laws.json`, `laws/NAMES`, `scripts/law-diff.rs` and `schema/baseline.schema.json` are untouched. `schema/enforcement.json` rises from 28/78 (35.9%) to **30/80 (37.5%)** with the two judged gate keys; `xtask docs`, README, `PROTOCOL.md` (§6.6–§6.7, §9.5, §19, §23), example instances, templates, `AGENTS.md`, and all eight init goldens are updated. Additive protocol minor; no default threshold and no part of the CRAP formula changed.

## [0.12.0] - 2026-12-23

**Protocol 2.0.0 on package 0.12.0: closed schema with one CRAP cap per class and required `enforce`, native syn CRAP engine in-process, `cargo-crap` decommission, `cargo tops migrate` with workspace discovery and fail-closed unknown keys, Trick #16 caught (28 of 30 = 93.3%), and enforcement map 28 of 78 keys judged (35.9%).** Package `0.12.0` carries the `Cargo.toml`/`Cargo.lock` bump. Protocol 2.0.0 is a breaking major: the schema is closed, `enforce` is required, and 1.x instances exit 2 naming `cargo tops migrate --path <dir>` (or `cargo-tops 0.11.x`).

### Changed

- **Protocol 2.0.0 closed schema and single CRAP cap.** `gates.crap.threshold` replaces `threshold_agent`/`threshold_production`/`threshold_human`; dropped `/goals`, `/layers/*/runner`, `/gates/crap/{tool, fail_on, baseline}`, and generated `gates.lint.{library_only, avoid_breaking_exported_api}`; `additionalProperties: false` on every gate object, `/performance`, `/agent` and `/exemptions/*`, keeping `/performance/release_profile` open; `enforce` is required. `profiles/*.yaml` set `threshold: 6` for `library-core`, `library-util`, `parser-codec`, `unsafe-kernel` and `no-std-embedded`, `8` for `binary-cli` and `ffi-bridge`, and none for `workspace-root` (the kit keeps explicit `threshold: 6` with its existing `run_project` exemption). `load_config` rejects non-2 majors before schema validation with exit 2 and the migration hint.
- **Native `syn` CRAP layer in-process.** `gate` runs `crap_syn::analyze_project` + `crap_syn::write_report` over the same run's `lcov.info`, writes canonical fixed-point `crap.json` under the target directory, records `crap` as judged in-process with no command (`command_count` counts it like `laws`), and keeps `--only crap` without `coverage` exit 2. `cargo-crap` is removed from `LAYER_TOOLS`, gate planning/steps, `init`/`adopt` (no `.cargo-crap.toml` written; the `.cargo-crap.toml::exclude` suppression census remains), lock templates, and CI installs while all six required checks remain; `lock::ROWS` keeps `cargo-crap` as an optional legacy row (`not needed at tier 1`, never required).
- **Docs, configs and goldens.** `PROTOCOL.md` §2/§4/§5.6/§16 and version history rewritten for 2.0.0; `schema/enforcement.json` updated to **78 leaves / 28 judged = 35.9%** with `tests/enforcement_map.rs` and the README enforcement table; kit `rust-tops.yaml`, `config/rust-tops.example.yaml`, `templates/rust-tops.example.yaml`, `poire/rust/rust-tops.yaml`, `rust-tops.lock` (`notes.schema = "2.0.0"`, `cargo-crap` dropped), the eight init goldens and shared `AGENTS.md`/`RUST-TOPS.md` migrated.

### Added

- **`cargo tops migrate` for 1.x instances.** `cargo tops migrate [--path DIR] [--plan | --dry-run | --check]` discovers a single `rust-tops.yaml` or every workspace-member plus root instance at a Cargo workspace root (sorted, deduped), rewrites 1.x files to canonical Protocol 2.0.0 YAML via `emit_yaml`, and proves a second pass is a byte-for-byte no-op. The exact transforms bump `protocol.version`, rewrite only `.../blob/v*/PROTOCOL.md` `spec_uri` values, default omitted `enforce` to `ratchet`, map legacy CRAP thresholds to `gates.crap.threshold` in precedence order with duplicate/fallback warnings, move `gates.crap.baseline` to top-level `baseline`, and strip `goals`, `layers[].runner`, dead CRAP keys, and generated lint extras while preserving custom floors, `patch_line_min_pct`, `hot_paths`, exemptions, `advisory`, `baseline`, layer settings, and `performance.release_profile`. Every transformed document is validated against the closed 2.0.0 schema before any write; unknown keys fail closed naming `file: /pointer` with zero writes, symlinks/directories are refused, writes are atomic and preserve permissions, and existing 2.0.0 files stay untouched. `--plan` prints planned transforms, `--dry-run` prints a unified diff, and `--check` exits 0/1/2 for current/needing migration/error; all read-only modes write nothing. Adds the full migration test matrix (all eight 1.x init classes, kit 1.10.0, example, poire 1.5.0, adopter patterns, CRLF/BOM, symlink refusal, multi-member rollback, exit codes, idempotency, round-trip `cargo tops check`), the kit CI `cargo tops migrate --check` step, and the packaged payload count 158 for `src/migrate.rs`. Package `0.12.0`, protocol `2.0.0`.

- **Trick corpus 28 of 30 caught (93.3%).** Tricks 15 and 16 carry short `reports/lcov.info` fixtures so the native `syn` CRAP engine runs live; Trick #16 (`16-closure-hidden-crap`) flips to caught (`outer CRAP 7.00 is above the threshold 6`, exit 1). Published rate rises to 28 of 30 with 2 honest known gaps (`Result::unwrap_or_default()`, production `Box::leak`); `xtask docs` raises the caught floor to 28 and `doc_truth` tests follow.

## [0.11.0] - 2026-12-22

**Patch-coverage and trick-corpus release on protocol 1.10.0.** Package `0.11.0` ships the opt-in `gates.coverage.patch_line_min_pct` changed-line floor with the pure diff/LCOV engine and structured `report.json` `judged.patch` summaries, the 30-fixture adversarial trick corpus with its honest `27 of 30 caught (90.0%)` catch rate and `xtask docs` README lock, and the stale laws-count correction. No default threshold or part of the CRAP formula changed; zero new external crates.

### Added

- **Adversarial trick corpus (30 single-cheat fixtures) and docs lock.** `crates/cargo-tops/tests/fixtures/tricks/` adds `manifest.toml` and 30 under-30-line fixtures across lints, suppressions, unsafe, coverage, patch coverage, CRAP, mutation, property, workflow/law and source-law cheats. The fast stub-tool `tests/trick_corpus.rs` runs each fixture's actual gate outcome, asserts every payload stays under 30 lines and `caught >= 27`, verifies `cargo package --list --locked -p cargo-tops` stays at 157 files (156 before G1 added `src/patch_coverage.rs`) with zero `tests/` or `fixtures/tricks/` entries, and prints `Trick corpus: 27 of 30 caught (90.0%) — 3 known gaps: closure-hidden CRAP, `Result::unwrap_or_default()`, production `Box::leak`.` The three known misses are asserted to exit 0. The `nextest` CI job prints the catch rate with no new tool installs; `cargo xtask docs` locks the manifest against the README `<!-- trick-corpus:start -->` block, and the stale README laws count is fixed to 25 of 53. Protocol stays `1.10.0`; package moves to `0.11.0`.

- **Protocol 1.10.0 — optional patch coverage on changed lines (`gates.coverage.patch_line_min_pct`).** The coverage layer reads the committed `HEAD` diff against the merge base (`git -c core.quotePath=false diff --find-renames --unified=0 --no-color --no-ext-diff <merge-base> HEAD`) and intersects changed lines with LCOV `SF:`/`DA:`/`end_of_record` through `Scope::production` (tests, benches, examples and `exclude_globs` excluded). Missing or unresolved bases (even outside CI), failed diffs, malformed LCOV and changed production files absent from LCOV fail the coverage layer closed; empty diffs, pure renames and zero executable changed lines pass with `status: "empty"`. Live `coverage` exemptions skip a file's patch lines; the floor binds under `hard` and `ratchet` and is recorded/masked under `advisory`; Baseline v2 gains no fields. `report.json` adds `layers[coverage].judged.patch` and failure lines name sorted missed `path:line` values. The schema adds the optional key; `profiles/*.yaml` defaults and the CRAP formula/thresholds are unchanged. Package moves to `0.11.0` on protocol `1.10.0`.

## [0.10.0] - 2026-12-21

**Closing source-laws release on protocol 1.9.0.** Package `0.10.0` ships the `syn` source-facts engine with zero new external crates, the first ten source-backed law readers under `Reader::Source` with fail-closed `"source_unparseable"` rows, and the `syn` vs `cargo-crap 0.9.0` Q7 complexity study. Kit evaluated laws rise from 13 to 23 with zero `Refuse`; no default threshold or part of the CRAP formula changed.

### Added

- `docs/CRAP-STUDY.md` (Slice 3.1, Q7): reproducible `cargo-crap 0.9.0` vs native `syn 3.0.6` cyclomatic-complexity study on the kit and two adopter subjects, with exact non-closure agreement across 4,498 matched production functions and the Protocol 2.0 recommendation to make native `syn` complexity normative while keeping `cargo-crap 0.9.0` as a 3.x cross-check. No new crates and no formula or threshold change.

- `source_facts`: a single-pass `syn` source scanner for the `laws` layer. It walks the crate tree without following symlinks (skipping `.git/`, `target/`, `vendor/`, `tests/fixtures/**`, `tests/golden/**`), scans production, test, and fuzz sources, and builds a `SourceSnapshot` once per laws run on `facts::Ctx`. Parse or read failures are fail-closed (`SourceSnapshot::Unparseable`, reason code `source_unparseable`); empty production source is `Empty`. Production facts cover closure decision counts attributed to the enclosing function, `unwrap_or*` sites with syntactic `Result`/parse/IO provenance, and production-only `Box::leak` sites. No new law readers are registered in this slice (kit laws remain 13 evaluated). `crates/cargo-tops` adds direct dependency edges to already-locked `syn 3.0.6` and `proc-macro2 1.0.107` with no new external crates.

- **Protocol 1.9.0 — next five source-backed law readers and `source_unparseable` reason code.** `Reader::Source` now covers ten laws: `H-11` (`contract_lives_near_its_owner`), `H-12` (`no_write_only_state`, soft `Ack`), `H-17` (`constant_time_tag_cmp`), `H-19` (`zeroize_confidential_buffers`, excluding generic `token`) and `H-48` (`every_cfg_target_has_a_lane`, positive `cfg` predicates with `Q10` `not-evaluated` outside GitHub Actions), joining `H-04`, `H-08`, `H-14`, `H-15` and `H-20`. A `SourceSnapshot::Unparseable` row carries `reason_code: "source_unparseable"` while empty source keeps `"run_dependent"`. Kit evaluated laws rise from 18 to 23 with zero `Refuse`; protocol moves to 1.9.0 while package `0.10.0` and the 10-law `required_laws` sets are unchanged.

- `Reader::Source` (`"source"`) and the first five source-backed law readers: `H-04` (`no_source_text_assertions`, flagging tests that read static production `.rs` paths and assert on text), `H-08` (`no_unowned_hardening_todo`, refusing unowned production hardening `TODO`/`FIXME`/`HACK`/`XXX` comments with `path:line` provenance), `H-14` (`fuzz_untrusted_ingress`, requiring a fuzz manifest and target for `parser-codec` public byte/text ingress), `H-15` (`roundtrip_property`, requiring a roundtrip property test for public codec pairs, not plain derives), and `H-20` (`pub_contract_doc_example`, soft `Ack` for public API items without a rustdoc example or skip marker). Each reader returns `not-evaluated` (`source_unparseable` or `no Rust source in crate scope`) before reading facts, never `Allow`. Kit evaluated laws rise from 13 to 18 with zero `Refuse`; the 10-law `required_laws` sets are unchanged.

## [0.9.0] - 2026-12-20

**Additive protocol minor.** Protocol **1.8.0** adds `X3` required-law honesty and GitHub Actions-only command-matching readers, with optional `required` booleans on law rows while 1.7.0 instances keep legacy semantics. Package `0.9.0` adds `cargo tops adopt` default `.agents/skills/rust-tops-*` mounting with `--no-skills` and opt-in `doctor` skill drift checks, the 53-law metadata catalog with 10-law profile `required_laws` and offline `cargo tops laws list/explain`, and the #98-tokenized 68-fixture met/unmet/attack reader suite. No default threshold and no part of the CRAP formula changed.

### Added

- The law catalog is now data: 53 per-law metadata files `laws/H-01.toml`..`laws/H-53.toml` (`id`, `name`, `severity`, `reader`, `rationale`, `fix`), copied into `crates/cargo-tops/templates/laws/` by `xtask sync` and embedded with `include_str!` (zero new crates, no `build.rs`). All eight class profiles declare the 10-law static `required_laws` set (`ci_matrix_matches_class`, `fmt_is_tier0`, `lock_honesty`, `msrv_enforced`, `clippy_toolchain_pinned`, `no_pedantic_group`, `coverage_features_match_workspace`, `artifact_check_is_its_own_step`, `drop_in_is_a_floor_not_a_ceiling`, `single_deny_site`) through the checked `profile_data::required_laws(class)` helper. `cargo tops laws list [--class CLASS]` and `cargo tops laws explain <H-NN|name>` work offline with no config, git or Lean, accept `H-01`/`h-01`/exact snake names, derive `required_by` classes dynamically from the embedded profiles, and exit 2 on an unknown law or class. The metadata catalog added no verdict change at that slice; protocol moves to 1.8.0 with the `X3` + command-reader slice below.
- **Protocol 1.8.0 — required-law honesty (`X3`) and command-matching readers (`Q10`).** The `laws` fact readers now match parsed shell segments instead of job labels or ids: `H-06` (`ci_matrix_matches_class`), `H-24` (`msrv_enforced`) and `H-52` (`drop_in_is_a_floor_not_a_ceiling`) require real cargo/gate commands and reject `echo ok`, empty steps, `--dry-run` and `--only` bypasses; `H-22`/`H-25`/`H-45`/`H-50`/`H-53` return `not-evaluated` when no GitHub Actions workflow exists (another CI marker or absent CI, `Q10`), ignore `echo` and comments, reject `|| true` neutralization, resolve the `steps.<id>.outputs.channel` toolchain read, add `CARGO_ENCODED_RUSTFLAGS`, command-prefix rustflags and ancestor `.cargo/config` walks, and treat `ToolMismatch` as `ToolMissing` (`H-37`). Under `protocol.version` 1.8.0 (numeric `>= (1, 8, 0)`), a required law returning `not-evaluated` fails the `laws` layer with `laws: required law <name> is not-evaluated (<reason>)`, sets `cases.json` `passed: false`, and fails `hard`/`ratchet` gates with exit 1 (`advisory` keeps exit 0 with `ok: false` recorded); `cases.json` and `report.json` `laws` rows carry the optional `required` boolean and `schema/gate-report.schema.json` accepts it. Instances declaring 1.7.0 or earlier keep the legacy outcome. `PROTOCOL_VERSION` is `1.8.0`.
- `cargo tops adopt` now mounts the 11 managed `.agents/skills/rust-tops-{adopt,gate,port,review,style}` files at the workspace root by default: missing files are written, drifted files are refreshed without `--force`, identical files are skipped, non-`rust-tops-*` skills and other harness roots are preserved, and symlink, file-vs-directory or read-only conflicts refuse the whole adoption atomically before any file lands. `--no-skills` skips the mount and conflicts with `--resume`; `--plan` lists planned writes, refreshes and the `--no-skills` skip, and the handover `git add` line includes written skill paths. `cargo tops doctor` reports an info line when no managed skills are mounted and a repo finding (exit 1) when any managed skill path exists with missing, drifted, symlinked or type-conflicting files, with an actionable fix; `cargo tops init --skills` keeps its 46-file four-root layout.

## [0.8.2] - 2026-12-18

**Patch release on protocol 1.7.0.** Package `0.8.2` adds two-lane `gate` concurrency with optional `wall_seconds`, `cargo tops gate --only <LAYER>` layer selection, and refusal of partial `--only` reports by `baseline --init` and baseline refresh. No protocol change and no new external crates.

### Added

- (#108) `cargo tops gate --only <LAYER>` (repeatable, comma-separated) runs just the selected layers, normalized to `rust-tops.yaml` order, with fail-closed exit 2 for unknown, disabled, above-`--max-tier`, or `crap`-without-`coverage` selections; `report.json` gains the optional `only` array and unselected enabled layers are marked `not-run` with detail `not selected by --only`. `cargo tops baseline --init` and baseline refresh refuse a partial `--only` report with exit 1 and name the selected layers, while `baseline --check` is unaffected. The schema stays protocol 1.7.0.

### Changed

- (#107) `cargo tops gate` runs live `coverage` beside a sequential `static-lint` -> `doc` -> `security-advisory` lane with `std::thread::scope` when the coverage and ordinary Cargo target dirs are distinct, capturing raw lane output and replaying it in `rust-tops.yaml` protocol order; `crap` and `mutation` stay after the join, and equal target dirs, `--dry-run`, or a single active lane fall back to sequential execution. Pre-existing nextest JUnit evidence is cleared before coverage starts, and `report.json` gains the optional `wall_seconds` field (also printed as `wall: X.Xs`) with the protocol unchanged at 1.7.0. Timing results are recorded in [`docs/TIMING-BASELINE.md`](docs/TIMING-BASELINE.md).

## [0.8.1] - 2026-12-17

**Patch release on protocol 1.7.0.** Package `0.8.1` fixes mutation isolation, hardens workflow command parsing and baseline checks, modernizes the adoption record, and adds the rustup `<1.28.1` read-only preflight. No protocol change and no new external crates.

### Fixed

- (#97) `cargo tops gate` removes inherited `CARGO_TARGET_DIR`, `CARGO_BUILD_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR` from the `cargo-mutants` child and passes relative `--cargo-arg=--config build.target-dir="mutants-target"` / `build.build-dir="mutants-build"` overrides, so parallel mutation workers build in distinct per-worker directories under the run scratch instead of sharing one target or repo config directory; reports stay under `<requested target>/rust-tops`. Real-tool regressions cover shared absolute env vars, repo config, the known survivor and two-assertion worker differentiation.
- (#98) The workflow command reader in `facts.rs` is now a quote-, escape- and comment-aware shell-word lexer (single/double quotes, backslash escapes, inline `#` comments, unquoted separators, opaque `$VAR`/`${...}`/`$(...)`/backtick expansions). H-30 refuses dequoted `--baseline "skip"` / `--baseline='skip'`, allows inline comments and escaped `\#`, and returns `not-evaluated` for opaque expansions unless a baseline skip is explicit; the 53-law table is unchanged.
- (#99) Generated PR workflows now run `cargo tops baseline --check --base "origin/<base>"` in the single job and as a per-member `--path "${{ matrix.member }}"` step for workspaces. `baseline --check` exits 0 with a note for `enforce: hard` or legacy instances with no ledger, refuses a deleted ratchet ledger with exit 1 instead of a raw IO error, handles first and moved/custom ledger paths, and holds rises to exact `regressions` records.
- (#100) The workspace `RUST-TOPS.md` record is generated per member: virtual-workspace roots get `--path <member>` check/gate commands, per-member ledger paths and `cargo tops baseline` refresh/check commands, and every live exemption row from the member instances (root packages keep bare root commands; hand-maintained records are still never overwritten). The adoption-record template replaces deprecated `crap-baseline` wording with current `cargo tops baseline --check --base origin/main` and `regressions` guidance; goldens and synced copies follow.
- (#101) On rustup older than 1.28.1, which ignores `RUSTUP_AUTO_INSTALL=0`, a shared read-only preflight in `lock/probe.rs` runs `rustup --version` and `rustup toolchain list` before any proxy and refuses a missing effective toolchain (explicit, nearest toolchain file, or default) with a clear upgrade (`rustup 1.28.1+`) or `rustup toolchain install <channel>` line, so `adopt --plan`, `adopt`, `doctor`, `lock --verify` and component checks cannot start a download. Rustup 1.28.1+ keeps `RUSTUP_AUTO_INSTALL=0` as defense in depth.
- (#102) The `rust-tops-review` skill's `style` subcommand matches style findings against the current worktree lines from one merge-base diff, decodes git-quoted paths and fails closed on undecodable or binary git output, rejects option-like `--base` values, and gates its non-UTF-8 path test to Linux so macOS APFS (`EILSEQ`) skips it.

### Changed

- (#102 follow-up) Sibling `rust-tops-style.nu` hardening: the script uses the same hardened diff path: `diff --git` file-boundary reset, strict JSON quoted-path decoding with fail-closed error, `--merge-base` and `--end-of-options`, `--no-textconv`, a binary git stdout guard, and NUL-delimited untracked listing. All four installed copies are synced and regressions cover `++` comments, quoted paths, option injection and the Linux non-UTF-8 path.

## [0.8.0] - 2026-12-16

**Additive protocol minor.** Protocol **1.7.0** runs the mutation layer through `cargo-mutants --test-tool nextest`, adds an advisory per-PR mutation budget, and ships the attested release-binary drop-in floor that adopts `cargo-tops` 0.8.0 without compiling it. No default threshold and no part of the CRAP formula changed.

### Added

- Protocol 1.7.0: the mutation layer runs `cargo-mutants --test-tool nextest` (nextest `[profile.default]`, doctests skipped) and requires both `cargo-mutants` and `cargo-nextest` on `PATH`; the schema adds optional `gates.mutation.pr_budget_seconds` (default 600 seconds, minimum 1); the gate times the mutation layer, records the optional `mutation_budget` object (`budget_seconds`, `elapsed_seconds`, `within_budget`) in `report.json`, and prints an advisory summary line on overrun without changing the exit code. `.cargo/mutants.toml` sets `test_tool = "nextest"`. A 1.6.0 instance validates and gates unchanged, and the 1.6.0 exemption shape applies to 1.6.0 and later additive versions.
- Sharded nightly mutation workflow (`mutants-nightly.yml` and its drop-in `jobs/mutants-nightly.yml` template): four `cargo-mutants` 27.1.0 shards numbered from 0 (`0/4`..`3/4`), per-shard `outcomes.json` artifacts, and an aggregator that fails on any missed mutant or missing/failed shard. The kit workflow's `workflow_dispatch` accepts an optional `file` input passed via `MUTANTS_FILE` as `--file "$MUTANTS_FILE"`, so manual runs verify all four shards quickly while the scheduled nightly mutates the full workspace.
- Slice 4.2 drop-in installer (`AR-L15`): `tops-gate` downloads `cargo-tops-v${CARGO_TOPS_VERSION}-<target>.tar.gz` and `SHA256SUMS` from the GitHub release for `Linux-x86_64` / `Darwin-arm64` (failing closed on other platforms), verifies the checksum and the build-provenance attestation (`gh attestation verify --repo Hedronite/rust-tops --signer-workflow Hedronite/rust-tops/.github/workflows/release.yml`), installs the binary to `${HOME}/.local/bin`, and appends it to `GITHUB_PATH`. Adopter CI no longer compiles `cargo-tops`. `xtask pins` checks `CARGO_TOPS_VERSION` against the workspace version.
- Multi-member workflow generation (`AR-L15(3)`): `cargo tops adopt` for two or more members writes `msrv`, a `tops-gate-member` matrix over sorted member paths (`fail-fast: false`, per-member `--path`, attested installer), and a `tops-gate` fan-in aggregator (`needs: [tops-gate-member]`, `if: always()`, failing unless the matrix succeeded) that keeps the required `tops-gate` check name, plus deduplicated class overlays. Single-crate `init` and single-member `adopt` emit the two-job `msrv` + `tops-gate` floor.

### Changed

- Slice 4.2 / `AR-L15(2)` drop-in floor collapsed to two base jobs, `msrv` and `tops-gate`, removing `fmt-clippy-deny`, `nextest`, `feature-matrix`, and `coverage-crap` so `cargo tops gate` is the single lint/test/coverage authority (no standalone `cargo clippy -- -D warnings` conflict under `enforce: ratchet`).
- Gate-aware workflow fact readers (`crates/cargo-tops/src/facts.rs`), with the 53-law table (`spec/Laws.lean`, `laws.json`, `NAMES`) untouched: a workflow running `cargo tops gate` satisfies `H-06` baseline keywords while still requiring class tier-2+ jobs, `H-22` fmt tier-0, `H-25` pinned-toolchain fallback, `H-45` matching coverage features (still refusing explicit disagreeing `cargo llvm-cov` / nextest segments), and `H-50` artifact checks (still refusing `test -s` folded into or `&&`-chained onto a cargo command). `H-24` and `H-52` keep passing on legacy six-job, new two-job, and multi-member matrix workflows.
- `cargo tops lock`, `cargo tops check`, `cargo tops gate` and `cargo tops version` resolve the nearest `rust-tops.lock` at or above the path up to the workspace root (an own lock still wins); `cargo tops lock --verify --max-tier N` with no `rust-tops.yaml` at the path verifies every layer tool at or below `N`, so a workspace root holding only `rust-tops.lock` verifies.
- `cargo tops init` and `cargo tops adopt` manifest merge give an existing bare `clippy::all` group (a string level or an inline table with no `priority`) `priority = -1` while keeping its level, so it no longer collides with the explicit rows of the strict lint table.
- Baseline v2 JSON round-trips 1-ULP-sensitive floats identically (`serde_json` `float_roundtrip` feature; no new external crate), so canonical ledger bytes survive write and check.
- `AR-L9`: the drop-in nextest `ci` profile raises `slow-timeout` from `{ period = "10s", terminate-after = 2 }` to `{ period = "30s", terminate-after = 3 }` (90-second hang kill), so legitimate 20–30 second integration tests on 2-core runners are not falsely killed; `[profile.default]` is unchanged.
- Phase 2 closeout (slices 2.5 and 2.6): split `crates/cargo-tops/src/main.rs` into `cli.rs` and `init.rs`, removed the dead non-Unix `PathParent` writer, burned the CRAP debt down to zero functions over the cap, and burned down the Q14 legacy suppression boilerplate across `crates/`, `xtask/` and `examples/`.
- The kit now runs under `enforce: hard` with no debt ledger: `rust-tops-baseline.json` is removed, the root `rust-tops.yaml` declares protocol 1.7.0 with the real gate entrypoint in `crate.hot_paths`, and every non-exempt function and coverage floor binds directly.

## [0.7.0] - 2026-12-07

**Breaking 0.x minor.** `crap` with `coverage` off now fails; a workspace member with no `rust-tops.lock`, toolchain file or workflows now reads the nearest one up to the workspace root; and a 1.6.0 instance restricts `property` and `acceptance` exemptions to `path` `.` or `**` with no `symbol`.

Protocol **1.6.0**: a dated `property` or `acceptance` exemption with an `exempt` verdict, for instances that declare 1.6.0 only, and a workspace member that reads the lock, toolchain file and workflows above it.

### Added

- `cargo tops doctor [--path P] [--base REF] [--max-tier N] [--json]` ([#84](https://github.com/Hedronite/rust-tops/pull/84)): reports the toolchain pin, the tool pins, the base ref, a shallow clone and broken relative links in the agent files, each with a fix line, and writes nothing. Exits 0, 1 (repo), 2 (config or usage) or 3 (environment).
- `cargo tops adopt` ([#85](https://github.com/Hedronite/rust-tops/pull/85), [#86](https://github.com/Hedronite/rust-tops/pull/86)): takes a Cargo workspace to one instance per member under `ratchet`, with the shared files at the root. It guesses each member's class, gives a layer with no matching test a `test_filter` or a dated exemption, writes, and stops for the commit; `cargo tops adopt --resume` gates each member, writes its baseline and gates again. The lock keeps the kit's tool pins, and `adopt` stops with exit 3, writing nothing, when a tool or toolchain component (`llvm-tools-preview`, `clippy`, `rustfmt`) an enabled layer needs is missing or at another version. The `rust-toolchain.toml` it writes names the exact toolchain the lock pins and lists those components.
- Protocol 1.6.0 ([#85](https://github.com/Hedronite/rust-tops/pull/85)) (`PROTOCOL.md` §9.5, §19): in an instance that declares 1.6.0, a live `property` or `acceptance` exemption excuses a matching test that is not there. The layer reports `exempt`, which does not fail the gate and counts for no law. The schema adds no key; the gate report schema adds the verdict `exempt`.
- An `upstream-drift` CI job ([#83](https://github.com/Hedronite/rust-tops/pull/83)), not required, runs the one test that needs the network.

### Changed

- ([#83](https://github.com/Hedronite/rust-tops/pull/83)) A gate with a `coverage` or `crap` layer removes `lcov.info`, `coverage.json` and `crap.json` from the report directory before its first command, so nothing reads a file an earlier run left. After a failed coverage run the two laws about those files refuse, as they did for an absent file. A `crap` layer with `coverage` off now fails for lack of an LCOV. Fix: enable `coverage` with it.
- ([#83](https://github.com/Hedronite/rust-tops/pull/83)) The `xtask` upstream comparison runs only with `XTASK_NETWORK_TESTS=1`, and the `fmt-clippy-deny` job also checks the format of `scripts/*.rs`.
- ([#84](https://github.com/Hedronite/rust-tops/pull/84)) `cargo tops lock --verify` and `--write` ask for versions with `RUSTUP_AUTO_INSTALL=0`: a toolchain the host lacks is reported, not installed.
- ([#85](https://github.com/Hedronite/rust-tops/pull/85)) 1.6.0 only: in an instance that declares protocol 1.6.0, a `property` or `acceptance` exemption must be for the whole crate, `path` `.` or `**` and no `symbol`; any other is a config error and `check` and `gate` exit 2. An instance of an earlier version loads and judges such a record as before. When moving to 1.6.0, write `path: "**"` and drop `symbol`, or remove the record.
- ([#85](https://github.com/Hedronite/rust-tops/pull/85)) A workspace member with no `rust-tops.lock`, toolchain file or `.github/workflows` of its own now reads the nearest one up to the workspace root, in the gate and the laws, for instances of every protocol version, so a member's verdicts can change. `cases.json` names the file each law read.
- ([#85](https://github.com/Hedronite/rust-tops/pull/85)) `cargo tops init` writes protocol 1.6.0, and `init` and `adopt` write their `AGENTS.md` links to kit files, and the protocol link of `docs/REVIEW.md`, as URLs at the tag of the `cargo-tops` version. `xtask pins` checks that version.
- ([#86](https://github.com/Hedronite/rust-tops/pull/86)) `cargo tops gate --help` says which layers run: those at or below `--max-tier`.

### Fixed

- `cargo tops adopt --resume` settles a second gate that failed only on coverage or CRAP: it keeps the lower coverage and the higher CRAP of the two gates, prints every metric that moved, and runs one confirmation gate; a second failure leaves no baseline.
- `lock_honesty` reads `HEAD` with index-free git calls, so no gate rewrites `.git/index`.
- `cargo tops doctor` names `llvm-tools-preview` in the rustup install line.
- Gate steps run with stdin closed, so a tool prompt cannot hang a local gate.
- Test and gate scratch directories are removed on drop, and each gate runs its steps with a per-run `TMPDIR` under the target directory.
- ([#85](https://github.com/Hedronite/rust-tops/pull/85)) In a workspace member, the lint ratchet names clippy's files from the workspace root and counts only the member's own. Before, it counted the other members' diagnostics under keys no file had, and `cargo tops baseline --init` refused.
- ([#83](https://github.com/Hedronite/rust-tops/pull/83)) `xtask sync` refuses a link swapped in mid-walk on macOS (`EINVAL`) the same way as one that was already there.

## [0.6.0] - 2026-12-04

**Breaking 0.x minor.** The Nix package `rust-tops-bend` is removed, a repository's own `LAWS.bend` is no longer read, the header keys of `cases.json` changed, and the lint floor judges more: every instance that sets `enforce` is held to the `tops-strict` table. Package plane moves to **0.6.0**.

Protocol **1.5.0**: enforcement modes and the Baseline v2 debt ledger, with CRAP, coverage and lint ratchets. The laws are specified in Lean and judged by `cargo tops`.

### Added

- Spec and schemas ([#62](https://github.com/Hedronite/rust-tops/pull/62)): `PROTOCOL.md` defines `enforce` (`hard`, `ratchet`, `advisory`) and the debt ledger (§2.3, §16.1, §16.2). The instance schema adds the optional `enforce`, `advisory` and `baseline`; the gate report adds the optional `enforce`, `enforced`, `advisory_expires` and `warnings`; `schema/baseline.schema.json` is new.
- Engine and command ([#65](https://github.com/Hedronite/rust-tops/pull/65)): the gate applies the three modes. `cargo tops baseline [--init | --check] [--base REF]` creates, lowers and checks `rust-tops-baseline.json`. Unknown `[tools]` keys in `rust-tops.lock` are listed in `report.json` `warnings`.
- Enforcement map and docs: `/enforce`, `/advisory/expires`, `/advisory/reason` and `/baseline` are classed as judged, 29 of 86 schema keys (33.7%). The README, `RUST-TOPS.md` and the spec describe 1.5.0 ([#68](https://github.com/Hedronite/rust-tops/pull/68)).
- Nix-TOPS tier 1 ([#67](https://github.com/Hedronite/rust-tops/pull/67)): this repository adopts gates 1 to 4 under `ratchet`, with `nix-tops.toml`, its own baseline and a `nix-tops` CI workflow.
- Coverage ratchet ([#71](https://github.com/Hedronite/rust-tops/pull/71)): Baseline v2 `coverage` (`crate_line`, `crate_region`, `files`) is read. Under `ratchet`, and a live `advisory` with a ledger, listed coverage below a floor passes down to 0.01 under its entry; `baseline`, `--init` and `--check` write and hold those entries, and `regressions` records take the kinds `coverage` and `coverage.files`.
- Writer mode for `rust-tops-style` ([#70](https://github.com/Hedronite/rust-tops/pull/70)): `check --base <ref>` reads the working tree and untracked `.rs` files and keeps findings on changed lines; `--committed-only` and `--audit` are new. Test code is exempt from `PANIC-1` and `PANIC-2`, restriction lints follow the crate's own configuration, judgment rules are scoped to the diff, and `vendor/` is skipped.
- Protocol, README and adoption-record text for the coverage ratchet and writer mode ([#72](https://github.com/Hedronite/rust-tops/pull/72)).
- Lint ratchet engine and floor ([#74](https://github.com/Hedronite/rust-tops/pull/74)): under `ratchet`, and a live `advisory` with a ledger, static-lint runs `cargo clippy --workspace --all-targets --all-features --message-format=json -- --cap-lints warn` and counts every diagnostic by primary-span file and lint code into `target/rust-tops/lints.json`; a compile error still fails the layer. The suppression census strips comments, string, raw-string and char literals, reads `git ls-files '*.rs'` (skipping `target/` and `vendor/`, tests included, coverage excludes not applied), and counts `#[allow]`/`#[expect]` per lint, `#[mutants::skip]` and `.cargo-crap.toml`'s `exclude` entries into `suppressions.json`. Every instance that sets `enforce` is held to the class-filtered `tops-strict` table: a missing or lowered row, a clippy group the pinned listing puts below a row it contains, any lowering rustflag (`RUSTFLAGS`, the `CARGO_*RUSTFLAGS` variables, and every `.cargo/config` / `.cargo/config.toml` from `CARGO_HOME` down), and `--cap-lints allow` fail; a live whole-crate `static-lint` exemption naming the lint lifts one row; `forbid` satisfies a `deny` row. `hard` and omitted `enforce` keep `-D warnings` and read neither section.
- Ledger CLI for the two count sections ([#75](https://github.com/Hedronite/rust-tops/pull/75)): `cargo tops baseline` writes, refreshes and checks `lints` and `suppressions` in `rust-tops-baseline.json`. `--init` records both from the last run's artifacts, always present (`{}` when empty), and refuses a run that did not measure them, a missing artifact, or an artifact key naming a file the crate does not have. The refresh only lowers or removes a count and adopts an absent section whole. `--check` holds the whole file to its canonical bytes (two-space pretty, LF, sorted keys one per line, one trailing newline, no zero count), names the first differing line with both texts, the canonical length and its git blob sha, and refuses a rise or a new key without a `regressions` record whose kind is `lints` or `suppressions`; two identical records are refused, and deleting an adopted section fails while adopting one the compared ledger lacks is accepted and printed. The kit's own ledger carries the census: 100 suppression entries (93 `expect`, 6 `allow`, 1 `exclude`) and an empty `lints` object.
- `tops-strict` in `init` ([#76](https://github.com/Hedronite/rust-tops/pull/76)): `init` merges the class-filtered strict table as a TOML edit. Every legal spelling of a lints table is found; a key the manifest already sets is never rewritten, and a row below the table is reported; comments, line endings and a byte-order mark survive; the merged text is parsed before it is written. A workspace root gets `[workspace.lints]`, a root that is also a package also gets `[lints] workspace = true` for itself, a member of such a root gets that one line, a member whose root has no table gets the line printed instead of an edit to the root, and a member never edits the root. Every write, the skills tree included, is staged beside its target and committed all or nothing; a directory at a target path stops the run with or without `--force`; temp files are created exclusively, so a file already at a temp name is untouched, and a replaced file keeps its permission bits. Closes the coverage ratchet's F1: a crate from a fresh `init` opts into the restriction lints writer mode reads, and a test shows writer mode reporting `PANIC-1` on a new `unwrap()` in that crate.
- Protocol, README and adoption-record text for the lint ratchet, the lint floor and the strict table ([#77](https://github.com/Hedronite/rust-tops/pull/77)).

### Changed

- ([#65](https://github.com/Hedronite/rust-tops/pull/65)) `cargo tops init` writes protocol 1.5.0 and `enforce: ratchet`, and the templates and init goldens follow. This repository moved from `crap-baseline.json` to `enforce: ratchet` with `rust-tops-baseline.json`.
- `cargo tops crap-baseline` and `gates.crap.baseline` (Baseline v1) are deprecated. The command prints a warning that names `cargo tops baseline`.
- ([#71](https://github.com/Hedronite/rust-tops/pull/71)) Under `ratchet` the gate needs the ledger when it judges any coverage floor, even with the `crap` layer off.
- ([#70](https://github.com/Hedronite/rust-tops/pull/70)) `rust-tops-style` and `rust-tops-review` accept a newer Nushell of the locked major. `rust-tops-style check --base` now compares the working tree; add `--committed-only` for the former `<ref>...HEAD` range.
- ([#74](https://github.com/Hedronite/rust-tops/pull/74)) Under `ratchet`, and a live `advisory` with a ledger, the `static-lint` clippy step is the counting command, so a warning no longer stops it at `-D warnings`; the floor and the ledger now decide. Fix: keep the crate clean, or record the debt in the ledger with `cargo tops baseline --init`.
- ([#76](https://github.com/Hedronite/rust-tops/pull/76)) `cargo tops init` merges the strict lint table into the manifest, so an existing crate gains `[lints]` rows (or a workspace root gains `[workspace.lints]`) on its first run. A key the crate already sets is left as it is.
- ([#77](https://github.com/Hedronite/rust-tops/pull/77)) The lint floor's required set, group reading and cap change in ways an adopter can see:
  - a `--cap-lints` below a row's level fails it: a `warn` cap now fails a `deny` row, where only `--cap-lints allow` failed before;
  - an unknown or misspelled lint or group name in `[lints]` fails every row, fail closed; rustflags already failed closed for such a name and still do;
  - rustc groups are judged by their membership in the pinned toolchain's listing, in `[lints.rust]` and in rustflags alike: `rust_2024_compatibility = "allow"` now fails `unsafe_op_in_unsafe_fn`, where a non-`warnings` rustc group in `[lints.rust]` was ignored before; and `-A unused` now fails nothing, where every rustc group in rustflags failed every row before;
  - lint and group names match `-` and `_` as one character, in `[lints]` tables and in rustflags alike, so `-A clippy::unwrap-used`, `-A missing-docs` and `-A rust-2018-idioms` lower the rows they name; a row set under both spellings in one table is read at the lower of the two levels;
  - the unnamed `clippy::all` members `ptr_arg` and `too_many_arguments` are no longer required rows, so a direct `allow` on either is legal.
  The absent-section warning no longer names an internal number, and the member-without-a-root-table note leads with `init` in the root.
- ([#78](https://github.com/Hedronite/rust-tops/pull/78), [#79](https://github.com/Hedronite/rust-tops/pull/79), [#80](https://github.com/Hedronite/rust-tops/pull/80), [#81](https://github.com/Hedronite/rust-tops/pull/81)) The `laws` layer is judged by `cargo tops` itself. The 53 laws and the core verdict rules are specified in Lean 4 under `spec/`, which writes `conformance/laws.json` and `conformance/tops_core.json`; the table is built into `cargo-tops`. The same laws are evaluated, with the same pass rule and verdicts, and nothing is fetched. What an adopter can see:
  - `runner: bend` is still accepted: the laws are judged the same way, and an enabled layer that says it adds a warning on stdout and in `report.json` `warnings`.
  - `init` writes `runner: cargo-tops`, and `init --laws` only enables the layer. Law files an earlier `init --laws` wrote are no longer read and can be deleted.
  - `cases.json` now has the header keys `protocol_layer`, `judge`, `table_sha256` and `passed`; the keys that named the old judge are gone. `laws` keeps its shape.
  - The laws row of `report.json` has an empty `argv` and `cargo-tops <version>` as its `tool_version`, and the `count:` line says the laws were judged without a command.
  - This repository's CI has a `lean-spec` check, and `law-diff` compares `conformance/laws.json` and `laws/NAMES`. The Nix package `rust-tops-laws` ships those two files.

### Removed

- ([#79](https://github.com/Hedronite/rust-tops/pull/79), [#80](https://github.com/Hedronite/rust-tops/pull/80)) Bend: the laws pack and `BEND2-INTEGRATION.md`, the Bend spec of the core rules and its generators, the Bend scripts and the `setup-bend` action, the CI jobs `bend-proof`, `bend-verdict`, `bend-proof-macos` and `bend-gate-matrix`, the Nix package `rust-tops-bend` and its `bend-proof` check, the files `init --laws` wrote (`LAWS.bend`, `laws/bend.lock`, `scripts/fetch-bend.sh`), and the gate's fetch and run of `bend`, so a repository's own `LAWS.bend` is no longer read.

### Fixed

- ([#71](https://github.com/Hedronite/rust-tops/pull/71)) `cargo tops baseline --init` succeeds when the tests passed and a coverage floor was missed, and records the shortfall.
- ([#70](https://github.com/Hedronite/rust-tops/pull/70)) `rust-tops-style` and `rust-tops-review` no longer crash on a diff hunk without a line count. `--committed-only` refuses a tree with uncommitted tracked changes, which could shift findings off the committed lines. `rust-tops-review` with no subcommand names its own invocation.
- ([#63](https://github.com/Hedronite/rust-tops/pull/63)) `SIGINT` and `SIGTERM` sent during a tool probe are forwarded to the probe's process group, with no `unsafe` code.
- ([#63](https://github.com/Hedronite/rust-tops/pull/63)) A probe whose child leaves the process group with `setsid` still ends at the deadline; a test holds that bound.
- ([#63](https://github.com/Hedronite/rust-tops/pull/63)) `cargo tops lock --write` refuses a read-only (`0444`) or hard-linked lock with exit 2 and leaves it unchanged. It writes through a new, uniquely named temporary file.
- ([#63](https://github.com/Hedronite/rust-tops/pull/63)) Unit tests use their own scratch directories, and the gate's `ok:` and `count:` summary lines agree.

### Upgrade

An instance that omits `enforce` keeps working with its v1 baseline. To move to the debt ledger:

1. Set `protocol.version: "1.5.0"` and `enforce: ratchet`, and remove `gates.crap.baseline`.
2. Run `cargo tops gate`. It fails because there is no ledger.
3. Run `cargo tops baseline --init`. It records the functions over the cap and the coverage below its floors. It needs that run's tests to have passed; a missed floor does not stop it.
4. Run `cargo tops gate` again, commit `rust-tops-baseline.json`, and delete the old `crap-baseline.json`.
5. In pull requests, run `cargo tops baseline --check --base origin/main` on a branch that is up to date, with the target branch fetched.

These keys and the `baseline` command need `cargo-tops` 0.6.0; 0.5.0 rejects them.

## [0.5.0] - 2026-11-25

**Breaking 0.x minor.** First release shipping protocol **1.3.0** and protocol **1.4.0**. Package plane moves to **0.5.0**.

### Added

- Skills from BeautifulRust v1.5.0, rewritten in our own words and credited in `NOTICE` (MIT). Nushell 0.108.0 is their required runtime (`[tools] nushell` in `rust-tops.lock`). `cargo tops init --skills` now writes five skills and the rule catalog, and prints a line naming the Nushell requirement.
  - Rule catalog ([#40](https://github.com/Hedronite/rust-tops/pull/40)): `rules.toml` with 75 rules, each an ID and a kind (`lint`, `probe` or `judgment`), and `docs/beautifulrust-map.md`, which maps the upstream bullets to rule IDs or to `dropped: <reason>`.
  - Lint proof ([#41](https://github.com/Hedronite/rust-tops/pull/41)): a test proves every lint rule in the catalog is a lint clippy knows and fires on a probe line.
  - `rust-tops-style` ([#42](https://github.com/Hedronite/rust-tops/pull/42)): `check [--path] [--base]` runs clippy for the lint rules and twelve Nushell probes, prints sorted JSON findings with the catalog's fix text, and keeps only changed lines with `--base`.
  - `rust-tops-port` ([#44](https://github.com/Hedronite/rust-tops/pull/44)): `inventory` lists the original tests of a C, C++, Python, Go, JavaScript or TypeScript tree, and `verify` fails when an original test has no passing Rust counterpart. The catalog gains the port rule PORT-13.
  - `rust-tops-review` ([#45](https://github.com/Hedronite/rust-tops/pull/45)): the new `style` command gives the style findings on the review range, and `answers` checks that every judgment rule was answered. `files` and `diff` are unchanged byte for byte.
  - Eval regression ([#46](https://github.com/Hedronite/rust-tops/pull/46)): fixtures that check the skills against upstream's eval cases.

- Verdict pack (protocol 1.3.0). Protocol file rename and wiring: [#53](https://github.com/Hedronite/rust-tops/pull/53).
  - Tidy-up ([#49](https://github.com/Hedronite/rust-tops/pull/49), [#48](https://github.com/Hedronite/rust-tops/pull/48)): `port inventory` finds C and C++ tests outside `tests/`, `answers` prints relative paths, the skills share one `command` rule and one golden variable (`RUST_TOPS_BLESS`), the README pin table names Nushell and `xtask docs` guards it, the adopter `nextest.toml` carries no kit-only overrides, the `init` unsafe note is exact for the `forbid` fallback, and the toolchain-pin search walks up to the workspace or git root.
  - One report ([#51](https://github.com/Hedronite/rust-tops/pull/51)): every `cargo tops gate` run writes `<target>/rust-tops/report.json` (schema `schema/gate-report.schema.json`) with per-layer verdicts, commands, tool versions and seconds, and the law verdicts. `cases.json` is still written for Bend.
  - Exit codes ([#51](https://github.com/Hedronite/rust-tops/pull/51)): 0 pass; 1 the gate ran and failed (including a dry run and the short-command rule); 2 the config is invalid; 3 the environment (a required tool, or `cargo metadata`, is unavailable). Any non-zero exit still fails CI; the codes only say which kind.
  - Gate skill ([#52](https://github.com/Hedronite/rust-tops/pull/52)): `rust-tops-gate` reads `report.json`, not `cases.json`.
  - Fixed tiers ([#50](https://github.com/Hedronite/rust-tops/pull/50)): a layer's tier comes from its id (§3), and `security-advisory` moved from tier 5 to tier 0 so the default `--max-tier 1` gate runs the advisory check. `cargo tops check` now fails an instance whose layer tier differs from the table, whose floor is looser than its class profile, or that disables a layer its class requires.
  - Protocol file rename ([#53](https://github.com/Hedronite/rust-tops/pull/53)): `RUST_TOPS.md` is now `PROTOCOL.md` (§14.4 still requires each repo's root `RUST-TOPS.md`). A test fails if a tracked file other than this changelog names the old file.

- Honest pack (protocol 1.4.0). The gate passes a layer only on evidence from the run.
  - Mutation base ([#55](https://github.com/Hedronite/rust-tops/pull/55)): the diff starts at the merge base with `--base <ref>`, then `gates.base_ref`, then `origin/HEAD`. A missing base fails under CI (fix: `fetch-depth: 0` and `--base`) and is `vacuous` otherwise, and the report names the base used.
  - Credited layers ([#56](https://github.com/Hedronite/rust-tops/pull/56)): a credited `property` or `acceptance` layer passes only when the credited run's nextest JUnit report holds a passed test with a `::` segment of its name starting with `gates.<layer>.test_filter` (default the layer id; letters, digits and underscore only). A layer that runs itself selects tests the same way, with `-E 'test(/(^|::)<filter>/)'` instead of a positional filter. `acceptance` now runs (it was `NotRun`). Fix for a failing layer: add a matching test, or set the filter.
  - Tidy-up ([#54](https://github.com/Hedronite/rust-tops/pull/54)): the fresh-init test gets a nextest slow-timeout override, and the Bend script, its README and `BEND2-INTEGRATION.md` use neutral wording.
  - Exemptions and survivors ([#57](https://github.com/Hedronite/rust-tops/pull/57)): an expired exemption, or one whose `expires` is not a real day, fails the gate with exit 1 whatever its layer, whether that layer is on, and whatever `--max-tier`; `check` prints it as a warning. The mutation layer reads cargo-mutants' `outcomes.json` and judges each missed mutant per function: only a live `layer: mutation` record whose `symbol` names the function and whose `path` covers the file explains it, and `gates.mutation.unexplained_survivors_max` always decides. A survivor outside any function is explained only by a record with no `symbol`. Fix for a failing run: kill the mutant, or add a dated record that names the function.
  - Tool pins ([#59](https://github.com/Hedronite/rust-tops/pull/59)): every tool in `rust-tops.lock` that a running layer uses is checked against its pin, not only `cargo-crap`. A tool at another version fails its layer with the verdict `tool-mismatch` and exit 3 (the `cargo-crap` pin mismatch exited 1 before). A new `cargo tops lock --verify` checks the pins and `--write` rewrites them. Fix: install the pinned version, or run `cargo tops lock --write` and review the diff.
  - Enforcement map and protocol 1.4.0 ([#60](https://github.com/Hedronite/rust-tops/pull/60)): `schema/enforcement.json` classes every schema key as judged or declarative, with the reading file for the judged ones, and `cargo run -p xtask -- docs` prints the ratio and fails when the README table disagrees. `cargo tops version` prints protocol 1.4.0. The schema changes are additive: `gates.base_ref`, `gates.property.test_filter` and the new `gates.acceptance` object with `test_filter`; the gate report gains the `tool-mismatch` verdict and the survivor and exemption detail.

  Behaviour changes in this group, each with its fix:
  - A CI run with no resolvable base now fails the mutation layer (it used to be a silent `vacuous` pass). Fix: `fetch-depth: 0` and `--base`.
  - A credited `property` or `acceptance` layer now needs a matching passed test in the credited run. Fix: add one, or set `test_filter`.
  - An expired exemption of any layer now fails the gate. Fix: renew it with a reason, or remove it.
  - Mutation survivors are judged per function. Fix: name the function in the record's `symbol`; use the qualified form (§19).
  - A `cargo-crap` pin mismatch now exits 3, not 1, and every pinned tool is checked. Fix: install the pinned version.

### Changed

- The `AGENTS.md` template (and its copies) no longer calls the upstream review skill an optional style pass; `rust-tops-review` runs it.
- `.gitignore` lists `/mutants.out*`, the output the gate's mutation layer leaves in the repository root.

### Upgrade

- `cargo tops gate --base` and `cargo tops lock --verify` require `cargo-tops` 0.5.0 (earlier releases reject `--base` with exit 2 and have no `lock` subcommand).
- Protocol 1.3.0: set `protocol.version: "1.3.0"` (or `"1.4.0"`). `cargo tops check` now fails these, each with a message naming the file, key, class value and fix:
  - `layers[id=<layer>].tier` that differs from §3: set the table's tier or delete the key.
  - A floor looser than the class profile (`gates.coverage.line_min_pct`, `region_min_pct`, `gates.crap.threshold_agent`, `threshold_human`, `gates.mutation.kill_rate_min_pct`, `unexplained_survivors_max`) or a missing one: set the class value, or add a dated exemption for that layer with `path: "**"` and no `symbol`.
  - A disabled or absent `security-advisory` layer, or a layer your class requires: add it with `enabled: true`.
  - Links to `RUST_TOPS.md` break: use `PROTOCOL.md`.

## [0.4.0] - 2026-11-17

**Breaking 0.x minor.** `cargo tops gate` now fails on the coverage floors and the CRAP threshold and ratchet that `rust-tops.yaml` names. Protocol plane moves to **1.2.0** (prose and one optional schema key; no default threshold and no part of the CRAP formula changed). Package plane moves to **0.4.0**.

### Upgrade

- An instance with the `coverage` or `crap` layer enabled is now held to its numbers. Before the first 0.4.0 gate in CI, add `gates.crap.baseline: <tracked path>` to `rust-tops.yaml`, run `cargo tops gate` once, run `cargo tops crap-baseline`, and commit the baseline. Without a baseline every function is judged as new.
- Set `protocol.version: "1.2.0"` when you adopt the 1.2.0 text. A 1.1.0 instance still validates.
- Add a root `RUST-TOPS.md` from [`config/drop-in/RUST-TOPS.md`](config/drop-in/RUST-TOPS.md) (§14.4).

### Added

- Coverage floors in `cargo tops gate`: the crate's line and region totals against `gates.coverage.line_min_pct` and `region_min_pct`, and each production file against `per_file_line_min_pct`, with every failing file listed. The coverage layer adds `cargo llvm-cov report --json --summary-only` after its run and judges that summary (§7.5).
- The CRAP threshold and ratchet in `cargo tops gate`: a new production function fails above `gates.crap.threshold_agent` (or `threshold_production`); a function in the baseline fails when it rises above the threshold, or, if it was already above it, above its baseline score plus 0.01 (§2.1, §16).
- `cargo tops crap-baseline`: writes the last gate's CRAP report, sorted by file and function, to `gates.crap.baseline` or to `crap-baseline.json` in the Cargo target directory.
- `gates.crap.baseline` in the schema and the typed config.
- §19 exemptions in the gate: `layer: crap` by path glob and optional `symbol`, `layer: coverage` by path for the per-file floor. An expired exemption, or one whose date is not a day, exempts nothing and fails the gate.
- `cargo tops init` writes `RUST-TOPS.md`, the adoption record, filled from the instance it writes. The template is `config/drop-in/RUST-TOPS.md`, a hand copy of `crates/cargo-tops/templates/drop-in/RUST-TOPS.md` that `xtask sync` checks.
- This repository's own baseline, [`crap-baseline.json`](crap-baseline.json), is the CRAP report of `main` at the 0.3.0 release merge, and its root [`RUST-TOPS.md`](RUST-TOPS.md) records its own adoption.
- `cargo-tops --version` and `cargo tops --version` print the package version. `cargo tops version` prints the package, the protocol it implements (`1.2.0`) and the tool pins in `./rust-tops.lock`, or says there is none.
- `.github/workflows/release.yml`: on a pushed `v*` tag it builds `cargo-tops` for `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`, writes sha256 sums, attests build provenance, and creates the GitHub release with this changelog section. Its crates.io job uses trusted publishing and runs only when the repository variable `CRATES_IO_TRUSTED_PUBLISHING` is `true`. No registry token is stored.
- A `publish-dry-run` job in the kit workflow (`cargo publish --dry-run -p cargo-tops --locked`), and `cargo run -p xtask -- pins`, which fails when the drop-in's `cargo-tops` install version differs from the workspace version. CI runs it.
- A `nextest-macos` job (macOS, Rust 1.99.1, Nushell 0.108.0 fetched by sha256) and a `workflow-lint` job (actionlint 1.7.12 fetched by checksum, over `.github/workflows/` and `config/drop-in/`, with the bare job files wrapped before they are linted).
- `cargo run -p xtask -- docs`: fails when the README pin table disagrees with `Cargo.toml`, the `rust-tops.lock` tool pins, or the number of `profiles/*.yaml`. CI runs it.

### Changed

- Protocol 1.2.0 ([`RUST_TOPS.md`](RUST_TOPS.md)): §2.1 says the thresholds apply to new and changed production functions and existing code is held by the baseline ratchet; §2.2 allows a dated `crap` exemption for an exhaustive dispatch `match` instead of a split, and names counting such a match as one decision as a candidate for a future major version; §5.6 reconciles `density.max_fn_cc` with the agent CRAP threshold without changing either; §7.5 and §16 say how the gate judges the floors and the baseline; §14.4 requires the `RUST-TOPS.md` record; §19 says how exemptions are matched. The §16 `.cargo-crap.toml` example matches the drop-in.
- Coverage and CRAP rows belong to the instance's crate: the package `crate.name` names (from the gate directory's `Cargo.toml` or `cargo metadata`), else the gate directory. Files under any `tests/`, `benches/` or `examples/` directory, and files that `gates.coverage.exclude_globs` match at any depth, are not production. This is what kept `src/tests/` files, which `cargo llvm-cov` leaves out of its report, from reaching the CRAP judgment with no coverage. The coverage run itself stays workspace-wide, so a test in any member counts and the run still stands for `unit`, `integration` and `property`.
- Both schema `$id`s, the example instance, the init template and this repository's `rust-tops.yaml` move to `1.2.0`. `config/rust-tops.lock.example` sets `[notes] schema` to `1.2.0`.
- `AGENTS.md` (repo root, init template, init golden) is the 1.2.0 harness: the gate judges the floors, the baseline ratchet, the dispatch-match exemption, and never refreshing the baseline to let a score rise.
- The drop-in workflow installs `cargo-tops` 0.4.0 and says to name a tracked baseline. The init goldens are re-recorded for that pin, `RUST-TOPS.md`, and `protocol.version`.
- `cargo tops init` reads the crate it runs in: `crate.name`, `edition` and `msrv` come from `cargo metadata` (`msrv` from `rust-version`, else the lock's `rustc`, said on stdout), `hot_paths` is empty, and `unsafe_policy` follows the crate's lint table. It no longer writes parser-codec defaults. It writes `rust-tops.lock`, writes no `rust-toolchain.toml` when one exists in the crate directory or a parent up to the workspace root, and writes the Bend files only with `--laws`, which also enables the `laws` layer. Plain `init` leaves it disabled.
- The gate runs each `cargo deny` check kind once: `static-lint` runs `bans`, `licenses` and `sources`, and `security-advisory` runs `advisories`.
- The drop-in installs `cargo-deny`, `cargo-nextest`, `cargo-llvm-cov` and `cargo-mutants` at the versions in `config/rust-tops.lock.example`. Every overlay checkout sets `persist-credentials: false`. The Miri and fuzz overlays use one dated nightly, recorded in the lock notes. Both schema `$id`s are `https` URLs for this repository at `v0.4.0`.
- The `nextest` and `coverage-crap` jobs stay in this repository's workflow as the drop-in floor jobs that the laws layer requires. They are not required checks: `tops-gate` runs the same suite and coverage on Linux.

### Fixed

- The coverage and crap layers judged nothing: `gate` passed with any coverage and any CRAP score once the reports were nonempty.
- A relative `CARGO_TARGET_DIR` is read under the gate directory, where the gate runs Cargo, not under the caller's working directory. With `--path` pointing at a crate, the reports now sit where Cargo writes its build.
- `cargo publish` could not build the `cargo-tops` tarball: the profile data was read from outside the crate. The profiles are copied under `crates/cargo-tops/templates/profiles/`, and `xtask sync` keeps them equal to `profiles/`.
- The `cargo_argv` test runs the binary it just built, with an empty `CARGO_HOME` and only the environment cargo needs. The `xtask` sync tests run the built `xtask` binary instead of `cargo run`, which took about 1 s in all and ended the 20 s timeouts.
- The README, the laws guide and the policies note stated facts that were no longer true: the previous tag, the tool lock rustc, the protocol version in the contrast table, the number of profile files and `--class` values, the docs.rs row for a version not yet published, what `init` writes for the laws layer, and a `cognitive-complexity` key the drop-in does not have. The `rust-tops.lock` notes name schema 1.2.0.

## [0.3.0] - 2026-11-13

Package plane only. Protocol stays **1.1.0**.

Changes since v0.2.0 (`e0fa684`, 2026-10-21).

### Security

- `rustix` 1.1.5 → 1.1.6 (direct dependency of `cargo-tops` and `xtask`) to clear RUSTSEC-2026-0486 (unsound zero-length xattr buffer). MSRV stays **1.99.1**.

### Added

- Three agent skills, `rust-tops-adopt`, `rust-tops-gate`, and `rust-tops-review`. Each is a `SKILL.md` plus a Nushell script that prints `{ok, command, data}`. The script wraps `cargo tops`; it does not re-implement it. `rust-tops-gate` returns `ok: true` only when `cargo tops gate` exits 0 and every law row is `checked` with verdict `Allow` or `Ack`. `data.gate_green` is true when that command exits 0 and every checked law passed. A `not-evaluated` law with `reason_code` `no_fact_reader` is a `data.gaps` item. One with `reason_code` `run_dependent` stays in `data.fixes`. Either list keeps `ok` false. The script does not read the report's top-level pass bit. A non-zero exit reports that code and the stderr tail before the report is read.
- `cargo tops init --skills` writes that layout as ordinary files: `.agents/skills/<name>/`, `.claude/skills/<name>/`, `.cursor/skills/<name>/`, and `.grok/skills/<name>/` hold the same bytes. It does not create symlinks. A drift test in `cargo test --workspace` fails when any copy differs or is a symlink. It also writes a one-line `CLAUDE.md` (`@AGENTS.md`) and `docs/REVIEW.md`. Default `cargo tops init` does not write those files.
- The repository `nextest` job installs Nushell 0.108.0 from the official GitHub release tarball `nu-0.108.0-x86_64-unknown-linux-gnu.tar.gz` (sha256 `f0daaa0256b0f7dd5f4d9925b4d5522d8de5e947ed9ad64a43526e5cffeb05df`) and sets `RUST_TOPS_REQUIRE_NU` so the skill envelope tests fail when `nu` is missing. No other job changes.
- [`docs/REVIEW.md`](docs/REVIEW.md), the review gate. It does not change CRAP, coverage, or mutation.
- Class profiles as data: `library-util`, `ffi-bridge`, and `workspace-root`, merged over the template. `init` writes the chosen class profile as data, and `check` refuses a crate that has none ([#17](https://github.com/Hedronite/rust-tops/pull/17)).
- `xtask sync` writes and checks the hand copies listed in `copies.toml`. `init` refuses a symlinked `main.bend` ([#19](https://github.com/Hedronite/rust-tops/pull/19)).
- The kit CI run of `cargo tops gate` in the drop-in, so an adopting tree can take the same gate the kit uses ([#18](https://github.com/Hedronite/rust-tops/pull/18)).
- A BeautifulRust v1.5.0 strict lint table as the style companion for the kit, with the MIT terms noticed and the lint table marked as adapted. The BeautifulRust MIT text ships in the `cargo-tops` package ([#25](https://github.com/Hedronite/rust-tops/pull/25)).

### Changed

- `cargo tops` and `cargo-tops` are the same binary. Cargo passes `tops` as the first argument; the binary drops that word before clap parses. `cargo tops check` and `cargo-tops check` both run.
- `rust-tops-gate` deletes the previous `cases.json` with Nushell's `rm`, so a PATH without coreutils still prints JSON. `rust-tops-review` `diff` includes `data.untracked`, the same name list as `files`. Untracked bodies stay out of the patch.
- A `not-evaluated` row in `cases.json` includes `reason_code`. `no_fact_reader` means this release has no reader for that law. `run_dependent` means the reader exists and this run did not give it a fact.
- `AGENTS.md` (repo root, the init template, and the init golden) is the protocol 1.1.0 harness: `cargo tops check` then `cargo tops gate`, the optional `laws` layer, Refuse / not-evaluated / unreported, and the pinned kit files. It adds the module-structure rules and a short review section.
- `cargo tops gate` writes `cases.bend` and `cases.json` under `$CARGO_TARGET_DIR/rust-tops` when that variable is set, otherwise under `cargo metadata`'s `target_directory`, otherwise under `<project>/target/rust-tops`.
- [`BEND2-INTEGRATION.md`](BEND2-INTEGRATION.md) states that the laws layer is normative in protocol 1.1.0. [`RUST_TOPS.md`](RUST_TOPS.md) §14.3 points at the harness `init` writes.
- Gate layers are judged as argv steps. An enabled layer with no command is `NotRun` and fails the gate. A missing `origin/main` is an empty mutation diff, reported as such ([#15](https://github.com/Hedronite/rust-tops/pull/15), [#16](https://github.com/Hedronite/rust-tops/pull/16)).
- One coverage run is the test run of unit, integration, and property tests. CRAP is wired only to a fresh lcov file from a coverage run that passed ([#20](https://github.com/Hedronite/rust-tops/pull/20)).
- The workspace MSRV, `rust-version`, and `rust-toolchain.toml` channel are **1.99.1**.
- `cargo-crap` is pinned to 0.9.0 and to `rust-tops.lock`, with parent directories held open around the report path ([#22](https://github.com/Hedronite/rust-tops/pull/22)).
- `verified_on` lines in `laws/bend.lock` and the init template (and its golden) no longer name people or machines; they keep the dates and the verification method.
- README tool-lock row: `cargo-crap` 0.5.0 → 0.9.0, matching [`rust-tops.lock`](rust-tops.lock).
- The kit and drop-in workflows pin `taiki-e/install-action` to v2.88.1, with no fallback install of `cargo-crap` ([#23](https://github.com/Hedronite/rust-tops/pull/23)). The opt-in fuzz job installs `cargo-fuzz` with Cargo and pins its actions ([#24](https://github.com/Hedronite/rust-tops/pull/24)). Remaining `Swatinem/rust-cache` steps are pinned to v2.9.3 ([#26](https://github.com/Hedronite/rust-tops/pull/26), [#27](https://github.com/Hedronite/rust-tops/pull/27)).
- `unwrap` and `expect` are denied outside tests in the kit modules. The strict lint table names its pedantic lints instead of enabling the whole group, and stores lint scope on each class profile.

### Fixed

- Report-directory handling reuses one `cargo metadata` answer, writes lcov and CRAP under that directory, and creates parent directories before looking for them ([#21](https://github.com/Hedronite/rust-tops/pull/21)).
- Every gate fixture stubs `curl`, and a failed proof is rerun. Clippy on the coverage flag check is satisfied. A second project spawns its own `cargo metadata`.

## [0.2.0] - 2026-10-21

**Breaking 0.x minor.** Protocol plane moves to **1.1.0** (additive `laws` layer). Package plane moves to **0.2.0**.

Pre-1.0 SemVer: the incompatible gate change below takes the minor from published `0.1.4` to `0.2.0`.

### Breaking

- With the `laws` layer enabled, and not on `--dry-run`, `cargo tops gate` resolves Bend before any other layer ([#10]). It needs the version in `laws/bend.lock` (2.0.36), looked up on `PATH` and then in `$HOME/.bend/bin`. If that binary is absent, `gate` runs `sh scripts/fetch-bend.sh`. A missing `laws/bend.lock`, or a lock with no `[bend] version`, exits 1 before any other layer runs. A missing `scripts/fetch-bend.sh` exits 1 before any other layer runs when that Bend is not already installed. A failed fetch exits 1 the same way. Those stops print `fail: laws: ...`. In 0.1.4, `gate` never looked for Bend. A `Refuse` from `bend` fails the run.
- A failing run that gets past that check prints `fail: N problem(s), M command(s) run`. 0.1.4 printed `fail: N of M command(s)`. The success line stays `ok: N command(s) passed`.
- `cargo tops init` writes `rust-toolchain.toml` with `channel` set from the profile's `crate.msrv`. Every bundled profile sets `crate.msrv` to `1.88`.
- The drop-in workflow does not install `stable`. Each job reads `channel` from `rust-toolchain.toml` and passes it to `dtolnay/rust-toolchain` at commit `683b588`, which has no default toolchain. A missing `rust-toolchain.toml` fails that read. An empty `channel` fails the install. The `msrv` job lost its unsubstituted `@{MSRV}` placeholder.

### Migration from 0.1.4

- A config with `protocol.version: "1.0.0"` and no `laws` layer still validates. The schema accepts any `MAJOR.MINOR.PATCH` version, and `laws` is an optional layer id. `cargo tops check` accepts that file. `cargo tops gate` does not call Bend. The failure summary above is the change for that repo.
- To adopt the layer, set `protocol.version: "1.1.0"` and add `{ id: laws, enabled: true, tier: 0, runner: bend }`. The schema requires `id`, `enabled`, and `runner` on every layer. The bundled template also sets `scope: workspace`.
- Copy in `laws/bend.lock` and `scripts/fetch-bend.sh` (mode 0755) beside `LAWS.bend`. `cargo tops init` writes those files and `rust-toolchain.toml`.
- `init` skips a file that already exists and prints `skip existing <path>`. The overwrite flag is `--force` (`cargo tops init --force`). `cargo-tops init --help` prints `--force` as "Overwrite existing protocol files". There is no short flag.

### Added

- `RUST_TOPS.md` §3.1 defines the `laws` layer. The runner chooses one case per law from the crate's files or this gate's reports. `bend` judges a program that imports `LAWS.bend`. A `Refuse` fails the run, an `Ack` is recorded, and a law with no fact is `not-evaluated`, never a pass. §15 lists `LAWS.bend`, `laws/bend.lock`, and `scripts/fetch-bend.sh`. §22 makes a `Refuse` from an enabled `laws` layer normative.
- `schema/rust-tops.schema.json` adds `laws` to the layer-id enum. Both schema `$id`s move to `v1.1.0`. `config/rust-tops.lock.example` sets `[notes] schema` to `1.1.0` (it was `1.0.0`). `init` does not write `rust-tops.lock`.
- `cargo tops init` writes `protocol.version: "1.1.0"` and the enabled `laws` layer. Beside `LAWS.bend` it copies `laws/bend.lock` and `scripts/fetch-bend.sh`. Both are byte copies, held by drift tests.
- `init` appends one job per job keyword §4 requires for the class: `fuzz-smoke` (parser-codec), `miri` (no-std-embedded, unsafe-kernel), `kani` and `callgrind-hot` (unsafe-kernel). Each runs the real tool and fails when it is missing: `cargo +nightly fuzz list` must name a target, `cargo +nightly miri test`, `cargo kani` (kani-verifier 0.68.0), `cargo bench --bench hot` under valgrind (gungraun-runner 0.20.0). library-core and binary-cli get no extra jobs. `config/drop-in/` mirrors the templates.
- A fresh `cargo tops init && cargo tops gate` exits 0 for every class `init` offers (tested with a stubbed Bend and with Bend 2.0.36).
- `cargo tops gate` runs the `laws` layer after every other layer, by the same tier rule. It writes `target/rust-tops/cases.bend`, runs the pinned `bend` on it, and writes `target/rust-tops/cases.json` (law, verdict function, case, files read, `bend`'s verdict, or the `not-evaluated` reason). It prints every law.
- Fifteen laws get a case: `ci_matrix_matches_class`, `fmt_is_tier0`, `lock_honesty`, `msrv_enforced`, `clippy_toolchain_pinned`, `no_pedantic_group`, `baseline_green_before_mutants`, `record_only_artifacts_are_nonempty`, `missing_tool_not_green`, `crap_wires_coverage`, `coverage_features_match_workspace`, `perf_without_runner_is_not_gate`, `artifact_check_is_its_own_step`, `drop_in_is_a_floor_not_a_ceiling`, and `single_deny_site`. Each can still be `not-evaluated` when its file or report is absent. The other 38 are always `not-evaluated`. `evidence_not_self_served` is one of them: no file shows intent.
- Nix: `overlays.default` exposes `rust-tops-bend` (Bend 2.0.36 from the lock sha256) on `x86_64-linux` and `aarch64-linux`, and `checks.bend-proof` now uses it. Darwin has no Nix Bend. Use `scripts/fetch-bend.sh` there.
- CI: `bend-gate-matrix` runs `laws_gate -- --ignored`, so the real pinned Bend judges a refusing and a passing `init` repo.

### Changed

- `cargo-tops` depends on `toml` 1 (kit file reads: `laws/bend.lock`, `Cargo.toml` lints, Cargo config rustflags, `rust-toolchain.toml`).
- README badge block is two rows ([#8]). The Bend gate docs say what `bend PROOF.bend` proves on this repository and what an adopter's `laws` layer does not prove ([#9]).

### Note

Carried from 0.1.4: `rust-tops.yaml` is still read by serde-saphyr 2.0.0 with `strict_booleans` (leading-zero numbers, integers outside 64 bits, dropped tags, `~` in a `String`, duplicate keys, `<<` merge keys, `.inf`/`.nan` rejected on a `serde_json::Value`, strict booleans), and building `cargo-tops` still needs Rust 1.99.1. That 1.99.1 floor is the tool's MSRV; `cargo tops init` writes the adopter's `crate.msrv` (`1.88` in every bundled profile) into `rust-toolchain.toml`. The parse list is under `[0.1.4]`.

- No source scanner. Source laws wait for a Rust parser.
- The Lean `--verdict` recheck stays this repository's proof of the catalog. An adopter's `gate` never downloads Lean.
- `bend` stops at the first refusal. Laws after it print `unreported`.

## [0.1.4] - 2026-10-20

Compatible 0.x patch. Protocol plane stays **1.0.0**.

Hard Bend gate (TOFU-pinned Bend 2.0.36), Lean 4.34.0 `--verdict` tier, and a law ownership guard. GitHub Actions in `.github/workflows/rust-tops.yml` are pinned by commit SHA. Protocol 1.0.0 is unchanged.

Compiling `cargo-tops` from source needs Rust **1.99.1**. Cargo reads `rust-version` and refuses an older compiler before the build.

### Added

- `laws/bend.lock` pins Bend 2.0.36 (linux-x64, linux-arm64, darwin-arm64, darwin-x64) and `lean-4.34.0-linux.tar.zst`. The Bend upstream release is mutable and unsigned; the pin is trust-on-first-use.
- `scripts/fetch-bend.sh` verifies sha256 on every run and refuses an unverified platform. `scripts/bend-proof-ci.sh` refuses `BEND_GATE_NAMES_ONLY` and `RUST_TOPS_LAWS`. A missing `bend` exits 1.
- Jobs `bend-proof`, `bend-verdict` (cold wall time 21.87s, so it is a required check under the 5 minute line), `bend-gate-matrix`, and informational `bend-proof-macos` (never a required check).
- `law-diff` in its own workflow, and `.github/CODEOWNERS` for `@VirtualMachinist`.
- Template drift check: `laws/LAWS.bend` must match `crates/cargo-tops/templates/LAWS.bend`.

### Changed

- `laws/PROOF.bend` is laid out one claim per line and one call per line, with a `#` comment above each group of laws (H-01..H-10, H-11..H-20, H-21..H-30, H-31..H-40, H-41..H-53). `scripts/gen-laws.rs` writes the layout and stays the only writer. The 53 claim strings are unchanged and in the same order; the call tuple is still right-nested. `laws/LAWS.bend` and `laws/NAMES` are byte-identical. Bend 2.0.36 passes `bend PROOF.bend` and `--verdict`.
- `scripts/law-diff.rs` reads `main`'s signature from `def main(` to the header colon across lines, drops `#` comment lines, and compares the same claim strings. A layout change is no change; an edited claim still needs `laws-change-approved`. `scripts/testdata/PROOF.one-line.bend` keeps the old one-line proof as the fixture for that test.
- `scripts/bend-verdict-step.sh` reads `PIPESTATUS` once. A `tee` failure now reports `bend-verdict: tee exited N` and writes no `VERDICT-TIMING.md`. The old second read was the assignment's status and was always 0.
- `scripts/test-bend-gate.sh` exits 1 when `CI` is set and any case was skipped. A local run keeps its skips and exits 0.
- `scripts/bend-gate.sh` and `scripts/fetch-bend.sh` refuse `RUST_TOPS_ROOT` when `CI` is set. Nix still sets it without `CI`.
- `cargo-deny` is pinned to `0.18.9` in `.github/workflows/rust-tops.yml`.
- `cargo-tops` reads `rust-tops.yaml` with serde-saphyr 2.0.0 and `strict_booleans`. Unquoted `yes`, `no`, `on`, `off`, `y`, and `n` stay strings. A typed bool rejects `yes`. Free-form fields are `serde_json::Value`. `unsafe-libyaml` is no longer in the lock, and the `RUSTSEC-2024-0449` ignore is gone.
- Against serde_yaml 0.9: a leading-zero `017` reads as a number, integers outside the 64-bit range lose precision, custom tags are dropped, `~` in a string field is an error, duplicate keys are an error, `<<` merge keys are applied, and `.inf` / `-.inf` / `.nan` are rejected on a `serde_json::Value` field (an `f64` field still accepts them). These reader and MSRV changes are incompatible with 0.1.3. They shipped in this patch. The 0.2.0 note "Carried from 0.1.4" points here. This entry originally called the release compatible and omitted merge keys and non-finite floats.
- Workspace `rust-version`, `rust-toolchain.toml`, and the CI toolchain pins are Rust 1.99.1, the current stable. The `msrv` job still runs `cargo check --workspace --all-features --locked` on that exact compiler.
- `RUST_TOPS_BLESS` rewrites the golden files for a local re-record. CI does not set it.

Protocol 1.0.0 is unchanged.

### Note

`config/drop-in/rust-tops.yml` and `crates/cargo-tops/templates/drop-in/rust-tops.yml` stay tag-pinned. Repinning them changes `cargo tops init` and is a follow-up. Nix `bend-proof` is local feedback: no CI job runs `nix flake check`. Darwin's `checks.bend-proof` is absent.

## [0.1.3] - 2026-09-25

Compatible 0.x patch. Protocol plane stays **1.0.0**.

Maintainer tooling: `scripts/gen-laws.py` → `scripts/gen-laws.rs` (native Cargo script, RFC 3502, std-only). Regenerated H-01..H-53 pack is byte-identical. Package-plane wiring bumped to 0.1.3.

### Changed

- `scripts/gen-laws.rs` replaces the Python generator; regenerate with `cargo +nightly -Zscript scripts/gen-laws.rs`.
- Pins table and package metadata updated to 0.1.3.

### Note

Vendored `crates/cargo-tops/templates/LAWS.bend` is a byte-copy of `laws/LAWS.bend` today; a drift guard is queued for a later slice.

## [0.1.2] - 2026-09-25

Compatible 0.x patch. Protocol plane stays **1.0.0**.

Provisional Bend2 pack (`laws/LAWS.bend`, 53 harvest laws H-01..H-53) plus a Nix flake overlay (`cargo-tops`, `rust-tops-laws`). Not a protocol bump. Schema stays Bend-free. Soft rows map to `Ack`; hard rows map to `Refuse`.

### Added

- [`laws/`](laws/) Bend pack + [`PROOF.bend`](laws/PROOF.bend). Gate: `./scripts/bend-gate.sh`.
- Nix flake overlay. Adopting flakes take `overlays.default`.
- `cargo tops init` writes `LAWS.bend`.

## [0.1.1] - 2026-09-25

Compatible 0.x patch. `cargo-tops` is now a crates.io crate (`cargo install cargo-tops`). Drop-in kit is vendored under `crates/cargo-tops/templates/` so `cargo package` is self-contained. CLI verbs `init` / `check` / `gate` unchanged. Protocol plane stays 1.0.0.

### Fixed

- `include_str!` paths pointed at workspace files outside the crate, so `cargo publish` could not verify the tarball.

## [0.1.0] - 2026-09-25

First public kit. Protocol body is rust-tops **1.0.0**. Package / git tag is **0.1.0** (first published tag; not `0.0.x`).

### Added

- Normative protocol [`RUST_TOPS.md`](RUST_TOPS.md) + JSON Schema.
- Class profiles, example instance, tool-lock template.
- Drop-in kit: `clippy.toml`, nextest, mutants, crap, deny, GHA floor.
- Harvested GHA floor: sysdeps-before-all-features, honest MSRV, feature-matrix, nonempty record-only coverage artifacts. No job-level `RUSTFLAGS`. No `--fail-under-lines`.
- [`POLICIES.md`](POLICIES.md) gates/checks from applying the protocol.
- [`BEND2-INTEGRATION.md`](BEND2-INTEGRATION.md) candidate laws (not protocol 1.0).
- `cargo-tops` CLI: `init` / `check` / `gate` (orchestrates existing Cargo tools).
- Fixtures: `examples/parser-codec`, `examples/no-std-embedded`.

[Unreleased]: https://github.com/Hedronite/rust-tops/compare/v0.13.0...HEAD
[0.13.0]: https://github.com/Hedronite/rust-tops/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/Hedronite/rust-tops/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/Hedronite/rust-tops/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/Hedronite/rust-tops/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/Hedronite/rust-tops/compare/v0.8.2...v0.9.0
[0.8.2]: https://github.com/Hedronite/rust-tops/compare/v0.8.1...v0.8.2
[0.8.1]: https://github.com/Hedronite/rust-tops/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/Hedronite/rust-tops/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Hedronite/rust-tops/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Hedronite/rust-tops/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Hedronite/rust-tops/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/Hedronite/rust-tops/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Hedronite/rust-tops/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Hedronite/rust-tops/compare/v0.1.4...v0.2.0
[0.1.4]: https://github.com/Hedronite/rust-tops/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/Hedronite/rust-tops/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/Hedronite/rust-tops/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/Hedronite/rust-tops/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/Hedronite/rust-tops/releases/tag/v0.1.0
[#8]: https://github.com/Hedronite/rust-tops/pull/8
[#9]: https://github.com/Hedronite/rust-tops/pull/9
[#10]: https://github.com/Hedronite/rust-tops/pull/10
