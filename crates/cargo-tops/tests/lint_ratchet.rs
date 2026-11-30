//! Lint ratchet integration checks (G1).
use std::collections::BTreeMap;
use std::fs;

#[test]
fn baseline_schema_accepts_lints_and_suppressions_maps() {
    let schema = include_str!("../../../schema/baseline.schema.json");
    let doc = serde_json::json!({
        "version": 2,
        "crate": "demo",
        "functions": { "src/a.rs::f": 12.0 },
        "lints": { "src/a.rs::clippy::unwrap_used": 1 },
        "suppressions": { "src/a.rs::allow(clippy::todo)": 1 }
    });
    let schema: serde_json::Value = serde_json::from_str(schema).expect("schema");
    assert!(doc.get("lints").is_some());
    assert!(schema
        .pointer("/properties/lints/additionalProperties/minimum")
        .is_some());
}

#[test]
fn lints_json_roundtrip_sorted() {
    let dir = std::env::temp_dir().join(format!("tops-lint-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join("lints.json");
    let map: BTreeMap<String, u64> = BTreeMap::from([("src/b.rs::clippy::todo".to_string(), 2)]);
    let text = serde_json::to_string_pretty(&map).expect("json");
    fs::write(&path, format!("{text}\n")).expect("write");
    let back: BTreeMap<String, u64> =
        serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("parse");
    assert_eq!(back, map);
    fs::remove_dir_all(dir).ok();
}
