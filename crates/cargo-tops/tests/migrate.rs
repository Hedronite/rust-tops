//! `cargo tops migrate`: 1.x to Protocol 2.1.0 migration matrix (2.0.0 stays valid).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};

mod support {
    pub(crate) mod scratch;
}
use support::scratch::Scratch;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn tops(subcommand: &str, dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .arg(subcommand)
        .arg("--path")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn cargo-tops");
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn run(dir: &Path, args: &[&str]) -> Run {
    tops("migrate", dir, args)
}

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("migrate")
        .join(name);
    fs::read_to_string(&path).expect("read migrate fixture")
}

fn golden(class: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join("init")
        .join(class)
        .join("rust-tops.yaml");
    fs::read_to_string(&path).expect("read init golden")
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(path, content).expect("write file");
}

fn yaml_path(dir: &Path) -> std::path::PathBuf {
    dir.join("rust-tops.yaml")
}

fn project(label: &str, yaml: &str) -> Scratch {
    let dir = Scratch::temp(label).expect("scratch");
    write_file(&yaml_path(&dir), yaml);
    dir
}

fn read_doc(dir: &Path) -> Value {
    let raw = fs::read_to_string(yaml_path(dir)).expect("read migrated yaml");
    serde_saphyr::from_str(&raw).expect("migrated yaml parses")
}

fn temp_files(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .expect("read dir")
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.contains(".migrate-") && name.ends_with(".tmp"))
        .collect()
}

fn assert_clean_current(doc: &Value) {
    assert_clean_at(doc, "2.1.0");
}

fn assert_clean_at(doc: &Value, version: &str) {
    assert_eq!(
        doc.pointer("/protocol/version").and_then(Value::as_str),
        Some(version),
        "protocol.version"
    );
    assert!(doc.pointer("/goals").is_none(), "goals dropped");
    let layers = doc
        .pointer("/layers")
        .and_then(Value::as_array)
        .expect("layers array");
    assert!(
        layers.iter().all(|layer| layer.get("runner").is_none()),
        "layers[].runner dropped"
    );
    for pointer in [
        "/gates/crap/threshold_agent",
        "/gates/crap/threshold_production",
        "/gates/crap/threshold_human",
        "/gates/crap/fail_on",
        "/gates/crap/tool",
        "/gates/crap/baseline",
        "/gates/lint/library_only",
        "/gates/lint/avoid_breaking_exported_api",
    ] {
        assert!(
            doc.pointer(pointer).is_none(),
            "{pointer} should be dropped"
        );
    }
}

fn assert_emitted(bytes: &str) {
    assert!(bytes.ends_with('\n'), "canonical YAML ends with LF");
    assert!(!bytes.contains('\r'), "canonical YAML uses LF");
    assert!(!bytes.starts_with('\u{feff}'), "canonical YAML has no BOM");
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "table over all eight init classes checks transforms, output, idempotency and --check"
)]
fn migrates_all_eight_init_classes_and_is_idempotent() {
    let classes = [
        "library-core",
        "parser-codec",
        "no-std-embedded",
        "unsafe-kernel",
        "binary-cli",
        "library-util",
        "ffi-bridge",
        "workspace-root",
    ];
    for class in classes {
        let source = fixture(&format!("init-{class}.yaml"));
        let dir = project(&format!("migrate-init-{class}"), &source);
        let first = run(&dir, &[]);
        assert_eq!(first.code, 0, "{class}: {}", first.stderr);
        assert!(
            first.stdout.contains("migrated:"),
            "{class}: {}",
            first.stdout
        );
        let path = yaml_path(&dir);
        let bytes = fs::read_to_string(&path).expect("read migrated");
        assert_emitted(&bytes);
        let doc = read_doc(&dir);
        assert_clean_current(&doc);
        assert_eq!(
            doc.pointer("/enforce").and_then(Value::as_str),
            Some("ratchet"),
            "{class}: init enforce preserved"
        );
        let threshold = doc.pointer("/gates/crap/threshold").and_then(Value::as_f64);
        let expected = match class {
            "workspace-root" => None,
            "binary-cli" | "ffi-bridge" => Some(8.0),
            _ => Some(6.0),
        };
        assert_eq!(threshold, expected, "{class}: CRAP threshold");
        assert!(
            !bytes.contains("goals:") && !bytes.contains("runner:"),
            "{class}: canonical output has no legacy keys"
        );

        let second = run(&dir, &[]);
        assert_eq!(second.code, 0, "{class}: second pass");
        assert!(
            second.stdout.contains("unchanged:"),
            "{class}: {}",
            second.stdout
        );
        assert_eq!(
            fs::read_to_string(&path).expect("read after second pass"),
            bytes,
            "{class}: byte-idempotent"
        );
        let check = run(&dir, &["--check"]);
        assert_eq!(check.code, 0, "{class}: --check {}", check.stderr);
        assert!(check.stdout.contains("ok: 1"), "{class}: {}", check.stdout);
    }
}

#[test]
fn migrate_check_accepts_current_init_goldens_without_writing() {
    for class in [
        "library-core",
        "parser-codec",
        "no-std-embedded",
        "unsafe-kernel",
        "binary-cli",
        "library-util",
        "ffi-bridge",
        "workspace-root",
    ] {
        let source = golden(class);
        let dir = project(&format!("migrate-current-{class}"), &source);
        let path = yaml_path(&dir);
        for args in [&["--check"][..], &["--plan"][..], &["--dry-run"][..]] {
            let result = run(&dir, args);
            assert_eq!(result.code, 0, "{class} {args:?}: {}", result.stderr);
            assert_eq!(
                fs::read_to_string(&path).expect("read"),
                source,
                "{class} {args:?}: read-only mode writes nothing"
            );
        }
        let write = run(&dir, &[]);
        assert_eq!(write.code, 0, "{class}: {}", write.stderr);
        assert!(
            write.stdout.contains("unchanged:"),
            "{class}: {}",
            write.stdout
        );
        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            source,
            "{class}: no-op write preserves bytes"
        );
    }
}

#[test]
fn migrates_kit_fixture_preserving_ratchets_and_exemptions() {
    let dir = project("migrate-kit", &fixture("kit-1.10.0.yaml"));
    let result = run(&dir, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert!(
        result.stdout.contains("warning:") && result.stdout.contains("legacy thresholds"),
        "kit warning: {}",
        result.stdout
    );
    let doc = read_doc(&dir);
    assert_clean_current(&doc);
    assert_eq!(doc.pointer("/enforce"), Some(&json!("hard")), "enforce");
    assert_eq!(
        doc.pointer("/protocol/spec_uri"),
        Some(&json!(
            "https://github.com/Hedronite/rust-tops/blob/v0.13.0/PROTOCOL.md"
        )),
        "spec_uri"
    );
    assert_eq!(
        doc.pointer("/protocol/adopted"),
        Some(&json!("2026-09-25")),
        "adopted"
    );
    assert_eq!(
        doc.pointer("/crate/hot_paths"),
        Some(&json!(["crates/cargo-tops/src/gate/mod.rs::run"])),
        "hot_paths"
    );
    assert_eq!(
        doc.pointer("/gates/coverage"),
        Some(&json!({
            "tool": "cargo-llvm-cov",
            "line_min_pct": 80,
            "region_min_pct": 75,
            "branch_min_pct": null,
            "per_file_line_min_pct": 90,
            "patch_line_min_pct": 90,
            "exclude_globs": [
                "tests/**",
                "benches/**",
                "examples/**",
                "src/generated/**"
            ]
        })),
        "coverage settings"
    );
    assert_eq!(
        doc.pointer("/gates/crap"),
        Some(&json!({
            "formula": "CC^2 * (1 - cov)^3 + CC",
            "threshold": 6,
            "classic_crappy": 30,
            "scar_guard": true
        })),
        "crap settings"
    );
    assert_eq!(
        doc.pointer("/exemptions"),
        Some(&json!([{
            "path": "src/main.rs",
            "symbol": "run_project",
            "layer": "crap",
            "reason": "exhaustive CLI dispatch: one arm per subcommand, each arm one call or expression (PROTOCOL.md §2.2)",
            "owner": "protocol",
            "expires": "2027-06-01"
        }])),
        "exemptions"
    );
    assert_eq!(
        doc.pointer("/agent/must_not_split_for_crap_alone"),
        Some(&json!(true)),
        "agent block"
    );
    assert_eq!(
        doc.pointer("/performance/hot_path_requirements"),
        Some(&json!([
            "decode allocates nothing on the success path",
            "encode writes into impl Write; callers supply the buffer",
            "Callgrind Ir regression on listed symbols ≤ 2%"
        ])),
        "performance block"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "asserts every preserved example fixture floor and release profile key"
)]
fn migrates_example_fixture_preserving_floors_and_release_profile() {
    let dir = project("migrate-example", &fixture("example-1.10.0.yaml"));
    let result = run(&dir, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    let doc = read_doc(&dir);
    assert_clean_current(&doc);
    assert_eq!(
        doc.pointer("/protocol/version"),
        Some(&json!("2.1.0")),
        "version"
    );
    assert_eq!(doc.pointer("/enforce"), Some(&json!("ratchet")), "enforce");
    assert_eq!(doc.pointer("/crate/class"), Some(&json!("parser-codec")));
    assert_eq!(doc.pointer("/crate/edition"), Some(&json!("2024")));
    assert_eq!(doc.pointer("/crate/msrv"), Some(&json!("1.88")));
    assert_eq!(
        doc.pointer("/crate/hot_paths"),
        Some(&json!([
            "src/varint.rs::encode",
            "src/varint.rs::decode",
            "src/frame.rs::parse_frame"
        ])),
        "hot_paths"
    );
    assert_eq!(
        doc.pointer("/gates/coverage/line_min_pct"),
        Some(&json!(95))
    );
    assert_eq!(
        doc.pointer("/gates/coverage/region_min_pct"),
        Some(&json!(90))
    );
    assert_eq!(
        doc.pointer("/gates/coverage/per_file_line_min_pct"),
        Some(&json!(90))
    );
    assert_eq!(
        doc.pointer("/gates/crap/threshold"),
        Some(&json!(6)),
        "threshold"
    );
    assert_eq!(
        doc.pointer("/performance/release_profile"),
        Some(&json!({
            "opt-level": 3,
            "lto": "thin",
            "codegen-units": 1,
            "panic": "abort",
            "debug": 0
        })),
        "release_profile"
    );
    assert_eq!(
        doc.pointer("/exemptions/0/path"),
        Some(&json!("src/generated/**")),
        "exemption preserved"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "asserts preserved Poire fields and relative spec_uri"
)]
fn migrates_poire_and_preserves_relative_spec_uri() {
    let dir = project("migrate-poire", &fixture("poire-1.5.0.yaml"));
    let result = run(&dir, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    let doc = read_doc(&dir);
    assert_clean_current(&doc);
    assert_eq!(
        doc.pointer("/protocol/spec_uri"),
        Some(&json!("./PROTOCOL.md")),
        "relative spec_uri preserved"
    );
    assert_eq!(
        doc.pointer("/protocol/adopted"),
        Some(&json!("2026-09-24")),
        "adopted"
    );
    assert_eq!(doc.pointer("/enforce"), Some(&json!("hard")), "enforce");
    assert_eq!(doc.pointer("/crate/hot_paths"), Some(&json!([])));
    assert_eq!(doc.pointer("/exemptions"), Some(&json!([])));
    assert_eq!(
        doc.pointer("/gates/coverage/line_min_pct"),
        Some(&json!(90))
    );
    assert_eq!(
        doc.pointer("/gates/coverage/region_min_pct"),
        Some(&json!(85))
    );
    assert_eq!(
        doc.pointer("/gates/crap/threshold"),
        Some(&json!(6)),
        "threshold"
    );
    assert_eq!(
        doc.pointer("/performance/release_profile"),
        Some(&json!({
            "codegen-units": 1,
            "debug": 0,
            "lto": "thin",
            "opt-level": 3,
            "panic": "abort"
        })),
        "release_profile"
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "one table-driven adopter YAML fixture"
)]
fn adopter_yaml(extra_gates: &str, extra_top: &str) -> String {
    format!(
        r#"protocol:
  id: rust-tops
  version: "1.2.0"
  spec_uri: "./PROTOCOL.md"
crate:
  name: legacy-crate
  class: library-core
  edition: "2021"
  unsafe_policy: forbid
  hot_paths:
    - "src/lib.rs::hot"
layers:
  - {{ id: unit, enabled: true, tier: 0, scope: lib, config_ref: "custom-layer" }}
gates:
  unit:
    must_pass: true
  coverage:
    line_min_pct: 88
    region_min_pct: 77
    per_file_line_min_pct: 66
    patch_line_min_pct: 55
    branch_min_pct: 44
  crap:
{extra_gates}
  mutation:
    tool: "cargo-mutants"
  lint:
    fmt_check: true
density:
  production_sloc_policy: "minimum necessary lines that preserve named invariants, performance, and reviewability"
  rules:
    - "one function, one named job"
  max_fn_cc: 7
performance:
  release_profile:
    opt-level: 3
    custom-key: "keep"
exemptions:
  - path: "src/legacy.rs"
    symbol: "legacy_fn"
    layer: crap
    reason: "legacy code has not been split yet"
    owner: platform
    expires: "2027-06-01"
{extra_top}"#
    )
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "checks plan, dry-run, check and write on one legacy adopter fixture"
)]
fn migrates_legacy_adopter_with_defaults_baseline_and_custom_preservation() {
    let yaml = adopter_yaml(
        "    baseline: \"crap-baseline.json\"\n    threshold_production: 5.5",
        "",
    );
    let dir = project("migrate-adopter", &yaml);
    let path = yaml_path(&dir);
    let plan = run(&dir, &["--plan"]);
    assert_eq!(plan.code, 0, "{}", plan.stderr);
    assert!(
        plan.stdout.contains("enforce omitted -> ratchet"),
        "{}",
        plan.stdout
    );
    assert!(
        plan.stdout
            .contains("moved gates.crap.baseline -> baseline"),
        "{}",
        plan.stdout
    );
    assert!(
        plan.stdout.contains("protocol.version 1.2.0 -> 2.1.0"),
        "{}",
        plan.stdout
    );
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        yaml,
        "--plan writes nothing"
    );

    let dry = run(&dir, &["--dry-run"]);
    assert_eq!(dry.code, 0, "{}", dry.stderr);
    assert!(dry.stdout.contains("--- a/"), "{}", dry.stdout);
    assert!(dry.stdout.contains("+++ b/"), "{}", dry.stdout);
    assert!(
        dry.stdout.contains("+baseline: \"crap-baseline.json\""),
        "{}",
        dry.stdout
    );
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        yaml,
        "--dry-run writes nothing"
    );

    let check = run(&dir, &["--check"]);
    assert_eq!(check.code, 1, "{}", check.stderr);
    assert!(
        check.stdout.contains("needs migration:"),
        "{}",
        check.stdout
    );
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        yaml,
        "--check writes nothing"
    );

    let write = run(&dir, &[]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    assert!(write.stdout.contains("migrated:"), "{}", write.stdout);
    let doc = read_doc(&dir);
    assert_clean_current(&doc);
    assert_eq!(doc.pointer("/enforce"), Some(&json!("ratchet")), "enforce");
    assert_eq!(
        doc.pointer("/protocol/spec_uri"),
        Some(&json!("./PROTOCOL.md")),
        "relative spec_uri preserved"
    );
    assert_eq!(
        doc.pointer("/baseline"),
        Some(&json!("crap-baseline.json")),
        "baseline moved"
    );
    assert_eq!(
        doc.pointer("/gates/crap/threshold"),
        Some(&json!(5.5)),
        "threshold from threshold_production"
    );
    assert_eq!(
        doc.pointer("/gates/coverage"),
        Some(&json!({
            "line_min_pct": 88,
            "region_min_pct": 77,
            "per_file_line_min_pct": 66,
            "patch_line_min_pct": 55,
            "branch_min_pct": 44
        })),
        "custom floors preserved"
    );
    assert_eq!(
        doc.pointer("/layers"),
        Some(&json!([{
            "id": "unit",
            "enabled": true,
            "tier": 0,
            "scope": "lib",
            "config_ref": "custom-layer"
        }])),
        "layer settings preserved"
    );
    assert_eq!(
        doc.pointer("/performance/release_profile"),
        Some(&json!({"opt-level": 3, "custom-key": "keep"})),
        "open release_profile preserved"
    );
    assert_eq!(
        doc.pointer("/crate/hot_paths"),
        Some(&json!(["src/lib.rs::hot"])),
        "hot_paths preserved"
    );
    assert_eq!(
        doc.pointer("/exemptions/0/reason"),
        Some(&json!("legacy code has not been split yet")),
        "exemptions preserved"
    );
    assert_eq!(doc.pointer("/density/max_fn_cc"), Some(&json!(7)));
    let second = run(&dir, &[]);
    assert_eq!(second.code, 0);
    assert!(second.stdout.contains("unchanged:"), "{}", second.stdout);
    let check = run(&dir, &["--check"]);
    assert_eq!(check.code, 0, "{}", check.stderr);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "table over legacy CRAP threshold precedence and duplicate baseline warnings"
)]
fn threshold_precedence_warnings_and_duplicate_baseline() {
    let cases = [
        (
            "    threshold_agent: 7\n    threshold_production: 5\n    threshold_human: 4",
            "    baseline: \"legacy.json\"",
            7.0,
            "conflicting legacy thresholds",
        ),
        (
            "    threshold_production: 5\n    threshold_human: 9",
            "",
            5.0,
            "conflicting legacy thresholds",
        ),
        ("    threshold_human: 4", "", 4.0, "threshold_human"),
        (
            "    threshold: 3\n    threshold_agent: 9\n    threshold_human: 2",
            "    baseline: \"legacy.json\"",
            3.0,
            "kept threshold",
        ),
    ];
    for (index, (gates, extra, expected, warning)) in cases.iter().enumerate() {
        let extra_top = if *extra == "    baseline: \"legacy.json\"" {
            "baseline: \"top.json\"\n"
        } else {
            ""
        };
        let full_gates = format!("{gates}\n{extra}");
        let yaml = adopter_yaml(&full_gates, extra_top);
        let dir = project(&format!("migrate-threshold-{index}"), &yaml);
        let result = run(&dir, &[]);
        assert_eq!(result.code, 0, "{index}: {}", result.stderr);
        assert!(
            result.stdout.contains(warning),
            "{index}: expected warning {warning:?} in {}",
            result.stdout
        );
        if index == 3 {
            assert!(
                result
                    .stdout
                    .contains("gates.crap.baseline dropped; top-level baseline kept"),
                "{index}: duplicate baseline warning in {}",
                result.stdout
            );
        }
        let doc = read_doc(&dir);
        assert_eq!(
            doc.pointer("/gates/crap/threshold").and_then(Value::as_f64),
            Some(*expected),
            "{index}: threshold"
        );
        if *extra == "    baseline: \"legacy.json\"" {
            assert_eq!(
                doc.pointer("/baseline"),
                Some(&json!("top.json")),
                "{index}: top-level baseline kept"
            );
        }
    }
}

#[test]
fn equal_legacy_thresholds_map_without_conflict_warning() {
    let yaml = adopter_yaml(
        "    threshold_agent: 6\n    threshold_production: 6\n    threshold_human: 6",
        "",
    );
    let dir = project("migrate-equal-thresholds", &yaml);
    let plan = run(&dir, &["--plan"]);
    assert_eq!(plan.code, 0, "{}", plan.stderr);
    assert!(
        plan.stdout.contains("dropped legacy gates.crap thresholds"),
        "{}",
        plan.stdout
    );
    assert!(
        !plan.stdout.contains("warning:"),
        "equal legacy values warn nothing: {}",
        plan.stdout
    );
    let write = run(&dir, &[]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    assert!(
        !write.stdout.contains("warning:"),
        "equal legacy values warn nothing: {}",
        write.stdout
    );
    let doc = read_doc(&dir);
    assert_eq!(
        doc.pointer("/gates/crap/threshold").and_then(Value::as_f64),
        Some(6.0),
        "equal legacy threshold mapped"
    );
}

#[test]
fn preserves_advisory_and_existing_enforce_values() {
    let base = adopter_yaml("    threshold_agent: 6", "")
        .replace(
            "version: \"1.2.0\"",
            "version: \"1.4.0\"\n  adopted: \"2026-01-01\"",
        )
        .replace(
            "spec_uri: \"./PROTOCOL.md\"",
            "spec_uri: \"./PROTOCOL.md\"\nenforce: advisory",
        );
    let yaml = format!(
        "{base}advisory:\n  expires: \"2027-01-01\"\n  reason: \"migrating legacy crate now\"\n"
    );
    let dir = project("migrate-advisory", &yaml);
    let result = run(&dir, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    let doc = read_doc(&dir);
    assert_eq!(doc.pointer("/enforce"), Some(&json!("advisory")), "enforce");
    assert_eq!(
        doc.pointer("/advisory"),
        Some(&json!({
            "expires": "2027-01-01",
            "reason": "migrating legacy crate now"
        })),
        "advisory block preserved"
    );
    assert_eq!(
        doc.pointer("/protocol/adopted"),
        Some(&json!("2026-01-01")),
        "adopted preserved"
    );
}

#[test]
fn rewrites_only_kit_blob_spec_uris_and_strips_legacy_from_two_point_zero() {
    let yaml = adopter_yaml("    threshold_agent: 6", "").replace(
        "spec_uri: \"./PROTOCOL.md\"",
        "spec_uri: \"https://github.com/Hedronite/rust-tops/blob/v0.4.0/PROTOCOL.md\"",
    );
    let dir = project("migrate-spec-uri", &yaml);
    let result = run(&dir, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    let doc = read_doc(&dir);
    assert_eq!(
        doc.pointer("/protocol/spec_uri"),
        Some(&json!(
            "https://github.com/Hedronite/rust-tops/blob/v0.13.0/PROTOCOL.md"
        )),
        "kit blob URI rewritten to current kit tag"
    );

    let source =
        fixture("init-library-core.yaml").replace("version: \"1.10.0\"", "version: \"2.0.0\"");
    let dir = project("migrate-leftover", &source);
    let plan = run(&dir, &["--plan"]);
    assert_eq!(plan.code, 0, "{}", plan.stderr);
    assert!(plan.stdout.contains("dropped goals"), "{}", plan.stdout);
    assert!(
        plan.stdout.contains("dropped layers[].runner"),
        "{}",
        plan.stdout
    );
    assert!(
        !plan.stdout.contains("protocol.version"),
        "already 2.0.0 does not rewrite version: {}",
        plan.stdout
    );
    let result = run(&dir, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert!(result.stdout.contains("migrated:"), "{}", result.stdout);
    let doc = read_doc(&dir);
    assert_clean_at(&doc, "2.0.0");
    let second = run(&dir, &[]);
    assert_eq!(second.code, 0);
    assert!(second.stdout.contains("unchanged:"), "{}", second.stdout);
}

#[test]
fn migrate_check_treats_a_valid_2_0_0_instance_as_a_clean_noop() {
    let source = golden("library-core").replace("version: \"2.1.0\"", "version: \"2.0.0\"");
    assert!(source.contains("version: \"2.0.0\""));
    let dir = project("migrate-valid-2-0-0", &source);
    let path = yaml_path(&dir);
    for args in [&["--check"][..], &["--plan"][..], &["--dry-run"][..]] {
        let result = run(&dir, args);
        assert_eq!(result.code, 0, "{args:?}: {}", result.stderr);
        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            source,
            "{args:?}: read-only mode writes nothing"
        );
    }
    let write = run(&dir, &[]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    assert!(write.stdout.contains("unchanged:"), "{}", write.stdout);
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        source,
        "no-op write preserves bytes"
    );
}

fn make_workspace(label: &str, member_yamls: &[(&str, &str)]) -> Scratch {
    let dir = Scratch::temp(label).expect("scratch");
    let members = member_yamls
        .iter()
        .map(|(name, _)| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(", ");
    write_file(
        &dir.join("Cargo.toml"),
        &format!("[workspace]\nmembers = [{members}]\nresolver = \"2\"\n"),
    );
    for (name, yaml) in member_yamls {
        let member = dir.join(name);
        write_file(
            &member.join("Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        );
        write_file(&member.join("src/lib.rs"), "// fixture\n");
        write_file(&member.join("rust-tops.yaml"), yaml);
    }
    dir
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "workspace discovery, rollback, read-only modes and sorted output in one fixture"
)]
fn workspace_discovery_rollback_modes_and_sorted_output() {
    let root_yaml = fixture("init-workspace-root.yaml");
    let member_yaml = fixture("init-library-core.yaml");
    let mut bad = member_yaml.clone();
    bad.push_str("bogus: true\n");
    let dir = make_workspace("migrate-ws-bad", &[("a", &member_yaml), ("b", &bad)]);
    write_file(&yaml_path(&dir), &root_yaml);
    write_file(
        &dir.join("outside/rust-tops.yaml"),
        &fixture("init-library-core.yaml"),
    );
    let paths = [
        yaml_path(&dir),
        dir.join("a/rust-tops.yaml"),
        dir.join("b/rust-tops.yaml"),
        dir.join("outside/rust-tops.yaml"),
    ];
    let before: Vec<String> = paths
        .iter()
        .map(|path| fs::read_to_string(path).expect("read before"))
        .collect();
    let write = run(&dir, &[]);
    assert_eq!(write.code, 2, "write: {}", write.stderr);
    assert!(
        write
            .stderr
            .contains("b/rust-tops.yaml: /bogus: unknown key bogus"),
        "file: pointer diagnostic: {}",
        write.stderr
    );
    let plan = run(&dir, &["--plan"]);
    assert_eq!(plan.code, 1, "plan: {}", plan.stderr);
    let dry = run(&dir, &["--dry-run"]);
    assert_eq!(dry.code, 1, "dry-run: {}", dry.stderr);
    let check = run(&dir, &["--check"]);
    assert_eq!(check.code, 2, "check: {}", check.stderr);
    for (path, expected) in paths.iter().zip(&before) {
        assert_eq!(
            &fs::read_to_string(path).expect("read after"),
            expected,
            "{}: zero writes on failure",
            path.display()
        );
    }
    assert!(temp_files(&dir).is_empty(), "no temp files on failure");

    write_file(&dir.join("b/rust-tops.yaml"), &member_yaml);
    let plan = run(&dir, &["--plan"]);
    assert_eq!(plan.code, 0, "plan: {}", plan.stderr);
    assert!(
        plan.stdout.contains("protocol.version 1.10.0 -> 2.1.0"),
        "{}",
        plan.stdout
    );
    let dry = run(&dir, &["--dry-run"]);
    assert_eq!(dry.code, 0, "dry-run: {}", dry.stderr);
    assert!(
        dry.stdout.contains("-goals:") && dry.stdout.contains("+protocol:"),
        "workspace diff present: {}",
        dry.stdout
    );
    let check = run(&dir, &["--check"]);
    assert_eq!(check.code, 1, "check: {}", check.stderr);
    assert!(
        check.stdout.matches("needs migration:").count() == 3,
        "{}",
        check.stdout
    );
    let write = run(&dir, &[]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    let migrated: Vec<&str> = write
        .stdout
        .lines()
        .filter(|line| line.starts_with("migrated:"))
        .collect();
    assert_eq!(migrated.len(), 3, "{}", write.stdout);
    let mut sorted = migrated.clone();
    sorted.sort();
    assert_eq!(sorted, migrated, "sorted discovery order");
    for suffix in ["/a/rust-tops.yaml", "/b/rust-tops.yaml", "/rust-tops.yaml"] {
        assert!(
            migrated.iter().any(|line| line.ends_with(suffix)),
            "missing {suffix} in {migrated:?}"
        );
    }
    for path in [&paths[0], &paths[1], &paths[2]] {
        let raw = fs::read_to_string(path).expect("read migrated");
        assert!(raw.contains("version: \"2.1.0\""), "{}", path.display());
    }
    assert_eq!(
        fs::read_to_string(&paths[3]).expect("read outside"),
        fixture("init-library-core.yaml"),
        "non-member rust-tops.yaml untouched"
    );
    let check = run(&dir, &["--check"]);
    assert_eq!(check.code, 0, "{}", check.stderr);
    assert!(check.stdout.contains("ok: 3"), "{}", check.stdout);
}

#[test]
fn member_path_migrates_only_that_member() {
    let root_yaml = fixture("init-workspace-root.yaml");
    let member_yaml = fixture("init-library-core.yaml");
    let dir = make_workspace(
        "migrate-ws-member",
        &[("a", &member_yaml), ("b", &member_yaml)],
    );
    write_file(&yaml_path(&dir), &root_yaml);
    let member = dir.join("a");
    let result = run(&member, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert!(
        result.stdout.contains("/a/rust-tops.yaml"),
        "{}",
        result.stdout
    );
    let check = run(&dir, &["--check"]);
    assert_eq!(check.code, 1, "{}", check.stderr);
    assert!(
        check.stdout.contains("/rust-tops.yaml") && check.stdout.contains("/b/rust-tops.yaml"),
        "{}",
        check.stdout
    );
    assert!(
        !check.stdout.contains("/a/rust-tops.yaml"),
        "migrated member is current: {}",
        check.stdout
    );
    assert!(fs::read_to_string(dir.join("a/rust-tops.yaml"))
        .expect("read a")
        .contains("version: \"2.1.0\""));
    assert_eq!(
        fs::read_to_string(yaml_path(&dir)).expect("read root"),
        root_yaml,
        "root untouched"
    );
    assert_eq!(
        fs::read_to_string(dir.join("b/rust-tops.yaml")).expect("read b"),
        member_yaml,
        "member b untouched"
    );
}

#[test]
fn crlf_and_bom_input_migrates_to_canonical_lf() {
    let source = fixture("init-library-core.yaml").replace('\n', "\r\n");
    let bom = format!("\u{feff}{source}");
    let dir = project("migrate-crlf-bom", &bom);
    let path = yaml_path(&dir);
    let plan = run(&dir, &["--plan"]);
    assert_eq!(plan.code, 0, "{}", plan.stderr);
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        bom,
        "--plan writes nothing"
    );
    let write = run(&dir, &[]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    let bytes = fs::read_to_string(&path).expect("read output");
    assert_emitted(&bytes);
    let doc = read_doc(&dir);
    assert_clean_current(&doc);
    assert_eq!(doc.pointer("/protocol/version"), Some(&json!("2.1.0")));
    let check = run(&dir, &["--check"]);
    assert_eq!(check.code, 0, "{}", check.stderr);
    let second = run(&dir, &[]);
    assert_eq!(second.code, 0);
    assert!(second.stdout.contains("unchanged:"), "{}", second.stdout);
    assert_eq!(fs::read_to_string(&path).expect("read after"), bytes);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "table over nested unknown-key pointers checks zero writes and exact diagnostics"
)]
fn unknown_keys_fail_closed_at_nested_pointers() {
    let cases = [
        (
            adopter_yaml("    threshold_agent: 6\n    bogus: true", ""),
            "/gates/crap/bogus",
        ),
        (
            adopter_yaml("    threshold_agent: 6", "").replace(
                "    expires: \"2027-06-01\"",
                "    expires: \"2027-06-01\"\n    bogus: true",
            ),
            "/exemptions/0/bogus",
        ),
        (
            adopter_yaml("    threshold_agent: 6", "")
                .replace("protocol:\n", "protocol:\n  bogus: true\n"),
            "/protocol/bogus",
        ),
    ];
    for (index, (yaml, pointer)) in cases.iter().enumerate() {
        let dir = project(&format!("migrate-unknown-{index}"), yaml);
        let path = yaml_path(&dir);
        let result = run(&dir, &[]);
        assert_eq!(result.code, 2, "{pointer}: {}", result.stderr);
        assert!(
            result
                .stderr
                .contains(&format!("rust-tops.yaml: {pointer}: unknown key bogus")),
            "{pointer}: {}",
            result.stderr
        );
        assert!(
            !result.stderr.contains("is not allowed"),
            "{pointer}: no duplicate schema extra-key line: {}",
            result.stderr
        );
        assert_eq!(
            &fs::read_to_string(&path).expect("read"),
            yaml,
            "{pointer}: zero writes"
        );
    }
}

#[cfg(unix)]
#[test]
fn refuses_symlink_and_directory_targets_without_writing() {
    use std::os::unix::fs::symlink;

    let source = fixture("init-library-core.yaml");
    let dir = Scratch::temp("migrate-symlink").expect("scratch");
    let target = dir.join("target.yaml");
    write_file(&target, &source);
    symlink(&target, yaml_path(&dir)).expect("symlink");
    for args in [&[][..], &["--plan"][..], &["--check"][..]] {
        let result = run(&dir, args);
        assert_eq!(result.code, 2, "{args:?}: {}", result.stderr);
        assert!(
            result.stderr.contains("refusing to migrate a symlink"),
            "{args:?}: {}",
            result.stderr
        );
    }
    assert_eq!(fs::read_to_string(&target).expect("read target"), source);
    assert!(
        fs::symlink_metadata(yaml_path(&dir))
            .expect("metadata")
            .file_type()
            .is_symlink(),
        "symlink remains"
    );

    let dir = Scratch::temp("migrate-dir-target").expect("scratch");
    fs::create_dir(yaml_path(&dir)).expect("mkdir target");
    for args in [&[][..], &["--dry-run"][..]] {
        let result = run(&dir, args);
        assert_eq!(result.code, 2, "{args:?}: {}", result.stderr);
        assert!(
            result
                .stderr
                .contains("refusing to migrate a directory or non-regular file"),
            "{args:?}: {}",
            result.stderr
        );
    }
    assert!(yaml_path(&dir).is_dir(), "directory target remains");
}

#[test]
fn missing_path_or_instance_and_parse_errors_exit_two() {
    let empty = Scratch::temp("migrate-empty").expect("scratch");
    for args in [&[][..], &["--plan"][..], &["--check"][..]] {
        let result = run(&empty, args);
        assert_eq!(result.code, 2, "{args:?}: {}", result.stderr);
        assert!(
            result.stderr.contains("no rust-tops.yaml found"),
            "{args:?}: {}",
            result.stderr
        );
    }
    let missing = empty.join("does-not-exist");
    let result = run(&missing, &[]);
    assert_eq!(result.code, 2, "{}", result.stderr);
    assert!(result.stderr.contains("resolve"), "{}", result.stderr);

    let invalid = "protocol: [unclosed\n";
    let dir = project("migrate-parse-error", invalid);
    for args in [
        &[][..],
        &["--plan"][..],
        &["--dry-run"][..],
        &["--check"][..],
    ] {
        let result = run(&dir, args);
        assert_eq!(result.code, 2, "{args:?}: {}", result.stderr);
        assert!(
            result.stderr.contains("error:"),
            "{args:?}: {}",
            result.stderr
        );
    }
    assert_eq!(fs::read_to_string(yaml_path(&dir)).expect("read"), invalid);
}

#[cfg(unix)]
#[test]
fn atomic_writes_preserve_permissions_and_noop_files_stay_untouched() {
    use std::os::unix::fs::PermissionsExt;

    let current = golden("library-core");
    let dir = project("migrate-noop", &current);
    let path = yaml_path(&dir);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("chmod file");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("chmod dir readonly");
    let result = run(&dir, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert!(result.stdout.contains("unchanged:"), "{}", result.stdout);
    let meta = fs::metadata(&path).expect("metadata");
    assert_eq!(meta.permissions().mode() & 0o777, 0o640);
    assert_eq!(fs::read_to_string(&path).expect("read"), current);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod dir");

    let changed = fixture("init-library-core.yaml");
    let dir = project("migrate-permissions", &changed);
    let path = yaml_path(&dir);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("chmod file");
    let result = run(&dir, &[]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    let meta = fs::metadata(&path).expect("metadata");
    assert_eq!(meta.permissions().mode() & 0o777, 0o640);
    assert!(temp_files(&dir).is_empty(), "atomic temp files cleaned up");

    let dir = project("migrate-readonly", &changed);
    let path = yaml_path(&dir);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("chmod dir readonly");
    let result = run(&dir, &[]);
    assert_eq!(result.code, 2, "{}", result.stderr);
    assert!(result.stderr.contains("create"), "{}", result.stderr);
    assert_eq!(fs::read_to_string(&path).expect("read"), changed);
    assert!(temp_files(&dir).is_empty(), "failed write leaves no temp");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod dir");
}

#[test]
fn migrated_fixture_round_trips_through_cargo_tops_check() {
    let dir = Scratch::temp("migrate-roundtrip").expect("scratch");
    write_file(
        &dir.join("Cargo.toml"),
        "[package]\nname = \"golden-crate\"\nversion = \"0.0.0\"\nedition = \"2021\"\nrust-version = \"1.95\"\n\n[lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    write_file(&dir.join("src/lib.rs"), "// fixture\n");
    let init = tops(
        "init",
        &dir,
        &["--class", "library-core", "--name", "golden-crate"],
    );
    assert_eq!(init.code, 0, "init: {}", init.stderr);
    let fresh = fs::read_to_string(yaml_path(&dir)).expect("read fresh init");
    assert!(
        fresh.contains("version: \"2.1.0\""),
        "init emits protocol 2.1.0: {fresh}"
    );
    let fresh_check = run(&dir, &["--check"]);
    assert_eq!(fresh_check.code, 0, "fresh init: {}", fresh_check.stderr);
    write_file(&yaml_path(&dir), &fixture("init-library-core.yaml"));
    let migrate = run(&dir, &[]);
    assert_eq!(migrate.code, 0, "migrate: {}", migrate.stderr);
    let check = tops("check", &dir, &[]);
    assert_eq!(check.code, 0, "check: {}", check.stderr);
    assert!(
        check
            .stdout
            .contains("ok: golden-crate (library-core) matches rust-tops 2.1.0"),
        "{}",
        check.stdout
    );
    let migrate_check = run(&dir, &["--check"]);
    assert_eq!(migrate_check.code, 0, "{}", migrate_check.stderr);
}
