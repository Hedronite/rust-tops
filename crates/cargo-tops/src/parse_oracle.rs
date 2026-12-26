//! Canonical JSON of `TopsConfig` for every bundled profile.
//!
//! Recorded from main `968c390` by decoding with serde_yaml 0.9.34 into this
//! struct (free-form fields as `serde_json::Value`) and sorting object keys.
//! `crate.msrv` is not a field, so it is absent. The templates match that
//! commit; `rust-tops.yaml` there differs from this branch in `msrv` and in
//! what [`without_kit_drop_in`] checks and undoes.
//!
//! `RUST_TOPS_BLESS` rewrites these files for a local re-record.
//! CI does not set it.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
use std::fs;
use std::path::PathBuf;

use super::config::TopsConfig;
use super::{check, load_config};

const CLASSES: &[&str] = &[
    "library-core",
    "parser-codec",
    "no-std-embedded",
    "unsafe-kernel",
    "binary-cli",
];

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/config")
}

fn canonical(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(canonical).collect())
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<String> = map.keys().cloned().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                let child = canonical(map.get(&key).cloned().expect("canonical key from map.keys"));
                out.insert(key, child);
            }
            serde_json::Value::Object(out)
        }
        other => other,
    }
}

fn config_json(cfg: &TopsConfig) -> serde_json::Value {
    canonical(serde_json::to_value(cfg).expect("config serializes to json"))
}

fn load_yaml(label: &str, yaml: &str) -> TopsConfig {
    let dir = crate::scratch::Scratch::temp(&format!("cargo-tops-parse-{label}")).expect("scratch");

    drop(fs::remove_dir_all(&dir));
    fs::create_dir_all(&dir).expect("mkdir fixture");
    fs::write(dir.join("rust-tops.yaml"), yaml).expect("write fixture yaml");
    let cfg = load_config(&dir).expect("parse fixture");
    check(&cfg).expect("check fixture");

    drop(fs::remove_dir_all(&dir));
    cfg
}

/// Protocol 1.1.0 changed the bundled template in two places: it moved
/// `protocol.version` and added a `laws` layer, which the drop-in pack turned
/// off (D3: adopters opt in). Protocol 1.2.0 moved the version again, 1.3.0 once more, and 1.4.0 again. Check
/// both, then undo them so the rest still compares to the `968c390`
/// serde_yaml oracle.
fn without_protocol_1_1(mut value: serde_json::Value) -> serde_json::Value {
    let version = value
        .pointer("/protocol/version")
        .cloned()
        .expect("protocol.version");
    assert_eq!(version, "2.2.0");
    *value
        .pointer_mut("/protocol/version")
        .expect("protocol.version") = serde_json::Value::from("1.0.0");
    let layers = value
        .get_mut("layers")
        .and_then(serde_json::Value::as_array_mut)
        .expect("layers array");
    strip_disabled_layer(layers, "laws");
    strip_disabled_layer(layers, "complexity");
    if let Some(map) = value.as_object_mut() {
        assert_eq!(map.remove("enforce"), Some(serde_json::json!("ratchet")));
    }
    value
}

fn strip_disabled_layer(layers: &mut Vec<serde_json::Value>, id: &str) {
    let found: Vec<serde_json::Value> = layers
        .iter()
        .filter(|layer| layer.get("id").and_then(serde_json::Value::as_str) == Some(id))
        .cloned()
        .collect();
    assert_eq!(
        found,
        [serde_json::json!({"enabled": false, "id": id, "tier": 0})],
        "template must carry one disabled tier-0 {id} layer"
    );
    layers.retain(|layer| layer.get("id").and_then(serde_json::Value::as_str) != Some(id));
}

/// The floors pack types the keys the gate now judges. The oracle typed
/// none of them, so drop them and the rest still compares to `968c390`.
fn without_judged_floors(mut value: serde_json::Value) -> serde_json::Value {
    let keys: [(&str, &[&str]); 1] = [(
        "/gates/coverage",
        &["region_min_pct", "per_file_line_min_pct", "exclude_globs"],
    )];
    for (pointer, names) in keys {
        let map = value
            .pointer_mut(pointer)
            .and_then(serde_json::Value::as_object_mut)
            .expect("the config has the gate");
        for name in names {
            map.remove(*name);
        }
    }
    value
}

/// The unmapped-layers pack turned `acceptance` off in the bundled template:
/// it has no command, and an enabled layer with none fails the gate. Check
/// that, then undo it so the rest still compares to the `968c390` oracle.
fn with_acceptance_restored(mut value: serde_json::Value) -> serde_json::Value {
    let layers = value
        .get_mut("layers")
        .and_then(serde_json::Value::as_array_mut)
        .expect("layers array");
    let acceptance = layers
        .iter_mut()
        .find(|layer| layer.get("id").and_then(serde_json::Value::as_str) == Some("acceptance"))
        .expect("template has an acceptance layer");
    assert_eq!(
        acceptance.get("enabled"),
        Some(&serde_json::Value::from(false)),
        "template must write acceptance off"
    );
    *acceptance.get_mut("enabled").expect("acceptance enabled") = serde_json::Value::from(true);
    value
}

/// The deep-layers pack turns the kit's non-applicable deep layers off
/// (`binary-cli` does not require them). Check that, then undo it so the rest
/// still compares to the `968c390` oracle.
fn with_deep_layers_restored(mut value: serde_json::Value) -> serde_json::Value {
    let layers = value
        .get_mut("layers")
        .and_then(serde_json::Value::as_array_mut)
        .expect("layers array");
    for id in [
        "fuzz",
        "miri",
        "sanitizer",
        "formal-kani",
        "bench-criterion",
        "bench-callgrind",
    ] {
        let layer = layers
            .iter_mut()
            .find(|layer| layer.get("id").and_then(serde_json::Value::as_str) == Some(id))
            .expect("deep layer");
        assert_eq!(
            layer.get("enabled"),
            Some(&serde_json::Value::from(false)),
            "template must write {id} off"
        );
        *layer.get_mut("enabled").expect("enabled") = serde_json::Value::from(true);
    }
    value
}

/// The profiles pack writes each class's CRAP numbers from `profiles/`. Of
/// the oracle classes only binary-cli moved: agent 6 to 8 (PROTOCOL.md §4).
/// Check that, then undo it so the rest still compares to the `968c390` oracle.
fn with_template_crap(class: &str, mut value: serde_json::Value) -> serde_json::Value {
    if class == "binary-cli" {
        let agent = value
            .pointer_mut("/gates/crap/threshold")
            .expect("threshold");
        assert_eq!(*agent, serde_json::json!(8.0), "binary-cli agent CRAP");
        *agent = serde_json::json!(6.0);
    }
    value
}

/// The drop-in pack fixed the kit's own `rust-tops.yaml` (K5): protocol
/// 1.8.0, `enforce: hard` with no ledger, `laws` on, `acceptance` off, no
/// `release_profile`, and no `src/generated/**` exemption. Check that, then
/// undo it so the rest still compares to the `968c390` oracle.
#[expect(
    clippy::too_many_lines,
    reason = "drop-in oracle transform checks and restores every kit-specific field"
)]
fn without_kit_drop_in(mut value: serde_json::Value) -> serde_json::Value {
    let version = value
        .pointer("/protocol/version")
        .cloned()
        .expect("protocol.version");
    assert_eq!(version, "2.0.0");
    *value
        .pointer_mut("/protocol/version")
        .expect("protocol.version") = serde_json::Value::from("1.0.0");
    let coverage = value
        .pointer_mut("/gates/coverage")
        .and_then(serde_json::Value::as_object_mut)
        .expect("gates.coverage");
    assert_eq!(
        coverage.remove("patch_line_min_pct"),
        Some(serde_json::json!(90.0))
    );
    let layers = value
        .get_mut("layers")
        .and_then(serde_json::Value::as_array_mut)
        .expect("layers array");
    let laws: Vec<serde_json::Value> = layers
        .iter()
        .filter(|layer| layer.get("id").and_then(serde_json::Value::as_str) == Some("laws"))
        .cloned()
        .collect();
    assert_eq!(
        laws,
        [serde_json::json!({"enabled": true, "id": "laws", "tier": 0})],
        "the kit must judge its own laws"
    );
    layers.retain(|layer| layer.get("id").and_then(serde_json::Value::as_str) != Some("laws"));
    let mut value = with_deep_layers_restored(with_acceptance_restored(value));
    assert_eq!(
        value
            .get("performance")
            .and_then(|performance| performance.get("release_profile")),
        None,
        "Cargo.toml has no [profile.release]"
    );
    let performance = value
        .as_object_mut()
        .expect("config is an object")
        .entry("performance")
        .or_insert_with(|| serde_json::json!({}));
    performance
        .as_object_mut()
        .expect("performance is an object")
        .insert(
            "release_profile".to_owned(),
            serde_json::json!({
                "codegen-units": 1, "debug": 0, "lto": "thin", "opt-level": 3, "panic": "abort",
            }),
        );
    let exemptions = value.get("exemptions").cloned().expect("exemptions");
    assert_eq!(
        exemptions,
        serde_json::json!([{
            "expires": "2027-06-01",
            "layer": "crap",
            "owner": "protocol",
            "path": "src/main.rs",
            "reason": "exhaustive CLI dispatch: one arm per subcommand, each arm one call or expression (PROTOCOL.md §2.2)",
            "symbol": "run_project",
        }])
    );
    *value.get_mut("exemptions").expect("exemptions") = serde_json::json!([{
        "expires": "2027-09-24", "layer": "crap", "owner": "platform",
        "path": "src/generated/**",
        "reason": "generated protobuf; public decode roundtrip is the oracle",
    }]);
    if let Some(map) = value.as_object_mut() {
        assert_eq!(map.remove("enforce"), Some(serde_json::json!("hard")));
        assert!(
            !map.contains_key("baseline"),
            "the kit under enforce: hard has no debt ledger"
        );
    }
    value
}

fn expect_value(name: &str, value: &serde_json::Value) {
    let path = golden_dir().join(format!("{name}.json"));
    if std::env::var_os("RUST_TOPS_BLESS").is_some() {
        fs::create_dir_all(golden_dir()).expect("mkdir golden");

        let pretty = format!(
            "{}\n",
            serde_json::to_string_pretty(&value).expect("pretty json")
        );
        fs::write(&path, pretty).expect("write golden");
        return;
    }
    let expected = fs::read_to_string(&path).expect("read golden");
    let expected_value: serde_json::Value = serde_json::from_str(&expected).expect("golden json");
    assert_eq!(
        *value, expected_value,
        "bundled profile {name} no longer parses to the pre-migration config"
    );
}

#[test]
fn bundled_profile_templates_parse_to_pre_migration_config() {
    for class in CLASSES {
        let yaml = super::profiles::profile_yaml(class, "golden-crate").expect("profile merges");
        let cfg = load_yaml(class, &yaml);
        assert_eq!(cfg.crate_.name, "golden-crate");
        assert_eq!(cfg.crate_.class, *class);
        assert_eq!(cfg.protocol.id, "rust-tops");
        expect_value(
            class,
            &with_template_crap(
                class,
                with_acceptance_restored(without_protocol_1_1(without_judged_floors(config_json(
                    &cfg,
                )))),
            ),
        );
    }
}

#[test]
fn workspace_instance_parses_to_pre_migration_config() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let instance = root.join("rust-tops.yaml");
    assert!(
        instance.is_file(),
        "workspace golden requires {}",
        instance.display()
    );
    let cfg = load_config(&root).expect("parse workspace instance");
    check(&cfg).expect("check workspace instance");
    assert_eq!(cfg.crate_.name, "cargo-tops");
    assert_eq!(cfg.crate_.class, "binary-cli");
    // `unsafe_policy` is not a config field; the workspace forbids unsafe.
    let raw = fs::read_to_string(&instance).expect("read workspace instance");
    let doc = super::facts::parse_yaml(&raw).expect("workspace instance parses");

    let unsafe_policy = doc
        .pointer("/crate/unsafe_policy")
        .cloned()
        .expect("crate.unsafe_policy");
    assert_eq!(unsafe_policy, "forbid");
    let hot_paths = doc
        .pointer("/crate/hot_paths")
        .cloned()
        .expect("crate.hot_paths");
    assert_eq!(
        hot_paths,
        serde_json::json!(["crates/cargo-tops/src/gate/mod.rs::run"])
    );
    let mut value = without_kit_drop_in(without_judged_floors(config_json(&cfg)));
    let crate_ = value
        .pointer_mut("/crate")
        .and_then(serde_json::Value::as_object_mut)
        .expect("crate object");
    assert_eq!(
        crate_.remove("hot_paths"),
        Some(serde_json::json!([
            "crates/cargo-tops/src/gate/mod.rs::run"
        ]))
    );
    expect_value("workspace", &value);
}

const YAML11_BOOL_WORDS: &[&str] = &["yes", "no", "on", "off", "y", "n"];

fn strict_bool_yaml() -> String {
    include_str!("../tests/golden/strict-bool/instance.yaml").to_string()
}

/// Pins `strict_booleans`. This file is the serde-saphyr decode, not the
/// `968c390` serde_yaml oracle above.
#[test]
fn strict_booleans_keep_yaml11_words_as_strings() {
    let path = PathBuf::from("strict-bool/rust-tops.yaml");
    let cfg = super::parse_config(&path, &strict_bool_yaml()).expect("parse strict-bool");
    let density = config_json(&cfg)
        .get("density")
        .cloned()
        .expect("density present");
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/strict-bool/density.json");
    let expected: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read density golden"))
            .expect("strict-bool density golden");
    assert_eq!(density, expected);

    assert!(cfg.layers.first().expect("one layer").enabled);
}

#[test]
fn strict_booleans_reject_yaml11_words_on_typed_bool() {
    let base = strict_bool_yaml();
    for word in YAML11_BOOL_WORDS {
        let yaml = base.replace("enabled: true", &format!("enabled: {word}"));
        let dir =
            crate::scratch::Scratch::temp(&format!("cargo-tops-bool-{word}")).expect("scratch");

        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).expect("mkdir bool fixture");
        fs::write(dir.join("rust-tops.yaml"), yaml).expect("write bool fixture yaml");
        let err = match load_config(&dir) {
            Err(err) => err,
            Ok(_) => unreachable!("typed bool accepted {word}"),
        };
        let message = format!("{err:#}");
        assert!(
            message.contains("invalid boolean"),
            "enabled: {word} did not reject as a strict bool: {message}"
        );

        drop(fs::remove_dir_all(&dir));
    }
}
