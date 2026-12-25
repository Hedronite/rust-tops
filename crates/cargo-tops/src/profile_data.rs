//! Class profiles merged onto the init template as data.
//!
//! Every file in the crate's `templates/profiles/` is embedded with
//! `include_str!`. That directory is the source and the repo-root `profiles/`
//! its synced copy, so the published package holds them. [`merge_profile`]
//! parses the base template and the class file and writes the profile's
//! numbers into the template tree. It does not search-and-replace template
//! text. An unknown class is an error, not a library-core document.
//!
//! `profiles.rs` is the caller.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use serde_json::{Map, Number, Value};

use crate::init_meta::{resolve_unsafe_policy, Settings};

const TEMPLATE: &str = include_str!("../templates/rust-tops.example.yaml");

/// Every `templates/profiles/*.yaml`, keyed by the class id in the file.
const PROFILES: &[(&str, &str)] = &[
    (
        "binary-cli",
        include_str!("../templates/profiles/binary-cli.yaml"),
    ),
    (
        "binary-service",
        include_str!("../templates/profiles/binary-service.yaml"),
    ),
    (
        "concurrency-runtime",
        include_str!("../templates/profiles/concurrency-runtime.yaml"),
    ),
    (
        "ffi-bridge",
        include_str!("../templates/profiles/ffi-bridge.yaml"),
    ),
    (
        "library-core",
        include_str!("../templates/profiles/library-core.yaml"),
    ),
    (
        "library-util",
        include_str!("../templates/profiles/library-util.yaml"),
    ),
    (
        "no-std-embedded",
        include_str!("../templates/profiles/no-std-embedded.yaml"),
    ),
    (
        "parser-codec",
        include_str!("../templates/profiles/parser-codec.yaml"),
    ),
    (
        "proc-macro",
        include_str!("../templates/profiles/proc-macro.yaml"),
    ),
    (
        "unsafe-kernel",
        include_str!("../templates/profiles/unsafe-kernel.yaml"),
    ),
    (
        "workspace-root",
        include_str!("../templates/profiles/workspace-root.yaml"),
    ),
];

const COVERAGE_FLOORS: &[&str] = &[
    "line_min_pct",
    "region_min_pct",
    "per_file_line_min_pct",
    "branch_min_pct",
];
const CRAP_FLOORS: &[&str] = &["threshold"];
const MUTATION_FLOORS: &[&str] = &["kill_rate_min_pct"];

/// Why [`merge_profile`] produced no document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileError {
    /// No embedded profile for this class. Library-core is not a fallback.
    UnknownClass { class: String },
    /// The profile or the template could not be merged.
    Invalid { class: String, detail: String },
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownClass { class } => write!(f, "no profile for class {class}"),
            Self::Invalid { class, detail } => write!(f, "profile {class} is invalid: {detail}"),
        }
    }
}

impl std::error::Error for ProfileError {}

/// Whether clippy should lint changes that break this class's exported API.
///
/// Binary classes say false. Clippy reads that from `clippy.toml`, not from
/// the `gates.lint` copy in `rust-tops.yaml`.
pub(crate) fn avoid_breaking_exported_api(class: &str) -> Result<bool, ProfileError> {
    let source = profile_source(class).ok_or_else(|| ProfileError::UnknownClass {
        class: class.to_string(),
    })?;
    let profile = parse_yaml(source).map_err(|detail| ProfileError::Invalid {
        class: class.to_string(),
        detail,
    })?;
    profile
        .pointer("/strict/avoid_breaking_exported_api")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid(class, "strict.avoid_breaking_exported_api is not a bool"))
}

/// `rust-tops.yaml` for `class`, with `crate.name` set to `crate_name`.
///
/// Coverage, CRAP, and mutation numbers come from the profile file and land
/// on `gates`. `inherits: per-package` drops the template's package floors,
/// so a workspace root does not keep library-core's agent CRAP or line floor.
/// Call this from `init` and `check`. Do not fall back when it returns
/// [`ProfileError::UnknownClass`].
#[must_use = "an unknown class is an error and must not be written as library-core"]
pub(crate) fn merge_profile(class: &str, crate_name: &str) -> Result<String, ProfileError> {
    merge_profile_with(class, crate_name, &Settings::default())
}

/// [`merge_profile`] with what `init` read from the crate: its edition and
/// `rust-version`, whether its lint table forbids unsafe code, and `--laws`.
/// `hot_paths` is always empty: an adopter names their own.
pub(crate) fn merge_profile_with(
    class: &str,
    crate_name: &str,
    settings: &Settings,
) -> Result<String, ProfileError> {
    let source = profile_source(class).ok_or_else(|| ProfileError::UnknownClass {
        class: class.to_string(),
    })?;
    let mut doc = parse_yaml(TEMPLATE).map_err(|detail| ProfileError::Invalid {
        class: class.to_string(),
        detail,
    })?;
    let profile = parse_yaml(source).map_err(|detail| ProfileError::Invalid {
        class: class.to_string(),
        detail,
    })?;
    apply_profile(&mut doc, &profile, class, crate_name)?;
    apply_settings(&mut doc, &profile, settings, class)?;
    Ok(emit_yaml(&doc))
}

/// The parsed profile for `class`; `None` for a class with no profile.
pub(crate) fn class_profile(class: &str) -> Option<Value> {
    parse_yaml(profile_source(class)?).ok()
}

/// The class ids of the embedded profiles, in `PROFILES` order.
pub(crate) fn classes() -> Vec<&'static str> {
    PROFILES.iter().map(|(name, _)| *name).collect()
}

/// The maturity status declared in the embedded profile (`"stable"` when omitted).
pub(crate) fn status(class: &str) -> Result<&'static str, ProfileError> {
    let source = profile_source(class).ok_or_else(|| ProfileError::UnknownClass {
        class: class.to_string(),
    })?;
    let profile = parse_yaml(source).map_err(|detail| ProfileError::Invalid {
        class: class.to_string(),
        detail,
    })?;
    match profile.get("status").and_then(Value::as_str) {
        Some("proposed") => Ok("proposed"),
        Some("stable") | None => Ok("stable"),
        Some(other) => Err(invalid(class, format!("unknown profile status {other}"))),
    }
}

/// Whether the embedded profile for `class` is marked `status: proposed`.
pub(crate) fn is_proposed(class: &str) -> bool {
    status(class) == Ok("proposed")
}

/// The laws `class` requires, checked against the embedded catalog: every
/// entry must be a known law with a fact reader.
pub(crate) fn required_laws(class: &str) -> Result<Vec<String>, ProfileError> {
    let source = profile_source(class).ok_or_else(|| ProfileError::UnknownClass {
        class: class.to_string(),
    })?;
    let profile = parse_yaml(source).map_err(|detail| invalid(class, detail))?;
    required_laws_in(class, &profile)
}

fn required_laws_in(class: &str, profile: &Value) -> Result<Vec<String>, ProfileError> {
    let raw = profile
        .get("required_laws")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(class, "required_laws is not an array"))?;
    let catalog = crate::laws::meta::all().map_err(|err| invalid(class, err))?;
    raw.iter()
        .map(|entry| required_name(class, entry, &catalog))
        .collect()
}

fn required_name(
    class: &str,
    entry: &Value,
    catalog: &[crate::laws::meta::LawMeta],
) -> Result<String, ProfileError> {
    let name = entry
        .as_str()
        .ok_or_else(|| invalid(class, "required_laws entry is not a string"))?;
    let Some(law) = catalog.iter().find(|law| law.name == name) else {
        return Err(invalid(
            class,
            format!("required law {name} is not in the catalog"),
        ));
    };
    if law.reader == crate::laws::meta::Reader::None {
        return Err(invalid(
            class,
            format!("required law {name} has no fact reader"),
        ));
    }
    Ok(name.to_string())
}

fn profile_source(class: &str) -> Option<&'static str> {
    PROFILES
        .iter()
        .find(|(name, _)| *name == class)
        .map(|(_, body)| *body)
}

fn apply_profile(
    doc: &mut Value,
    profile: &Value,
    class: &str,
    crate_name: &str,
) -> Result<(), ProfileError> {
    let declared = profile.get("class").and_then(Value::as_str).unwrap_or("");
    if declared != class {
        return Err(invalid(class, format!("file says class {declared}")));
    }
    set_crate(doc, class, crate_name, profile)?;
    for (key, pointer) in [
        ("coverage", "/gates/coverage"),
        ("crap", "/gates/crap"),
        ("mutation", "/gates/mutation"),
    ] {
        if let Some(src) = profile.get(key) {
            overlay(doc, pointer, src, class)?;
        }
    }
    apply_layer_flags(doc, profile, class)?;
    if inherits_per_package(profile) {
        drop_unset_floors(doc, profile);
    }
    Ok(())
}

fn apply_layer_flags(doc: &mut Value, profile: &Value, class: &str) -> Result<(), ProfileError> {
    if profile.get("compile_fail").and_then(Value::as_bool) == Some(true) {
        enable_layer(doc, "compile-fail", class)?;
    }
    if profile.get("concurrency").and_then(Value::as_bool) == Some(false) {
        disable_layer(doc, "concurrency", class)?;
    }
    Ok(())
}

fn set_crate(
    doc: &mut Value,
    class: &str,
    crate_name: &str,
    profile: &Value,
) -> Result<(), ProfileError> {
    let Some(slot) = doc.pointer_mut("/crate").and_then(Value::as_object_mut) else {
        return Err(invalid(class, "template has no crate"));
    };
    slot.insert("name".to_string(), Value::String(crate_name.to_string()));
    slot.insert("class".to_string(), Value::String(class.to_string()));
    if let Some(policy) = profile.get("unsafe_policy").and_then(Value::as_str) {
        slot.insert(
            "unsafe_policy".to_string(),
            Value::String(policy.to_string()),
        );
    }
    Ok(())
}

/// The crate facts onto the merged document. `unsafe_policy` comes from
/// [`resolve_unsafe_policy`], the P0-R7 rule.
fn apply_settings(
    doc: &mut Value,
    profile: &Value,
    settings: &Settings,
    class: &str,
) -> Result<(), ProfileError> {
    let Some(slot) = doc.pointer_mut("/crate").and_then(Value::as_object_mut) else {
        return Err(invalid(class, "template has no crate"));
    };
    if let Some(edition) = &settings.edition {
        slot.insert("edition".to_string(), Value::String(edition.clone()));
    }
    if let Some(msrv) = &settings.msrv {
        slot.insert("msrv".to_string(), Value::String(msrv.clone()));
    }
    slot.insert("hot_paths".to_string(), Value::Array(Vec::new()));
    let class_policy = profile.get("unsafe_policy").and_then(Value::as_str);
    let unsafe_policy = resolve_unsafe_policy(settings.unsafe_lint.as_deref(), class_policy).policy;
    slot.insert("unsafe_policy".to_string(), Value::String(unsafe_policy));
    if settings.laws {
        enable_layer(doc, "laws", class)?;
    }
    Ok(())
}

fn enable_layer(doc: &mut Value, id: &str, class: &str) -> Result<(), ProfileError> {
    layer_slot_mut(doc, id, class)?.insert("enabled".to_string(), Value::Bool(true));
    Ok(())
}

fn disable_layer(doc: &mut Value, id: &str, class: &str) -> Result<(), ProfileError> {
    layer_slot_mut(doc, id, class)?.insert("enabled".to_string(), Value::Bool(false));
    Ok(())
}

fn layer_slot_mut<'a>(
    doc: &'a mut Value,
    id: &str,
    class: &str,
) -> Result<&'a mut Map<String, Value>, ProfileError> {
    doc.pointer_mut("/layers")
        .and_then(Value::as_array_mut)
        .and_then(|layers| {
            layers
                .iter_mut()
                .find(|l| l.get("id").and_then(Value::as_str) == Some(id))
        })
        .and_then(Value::as_object_mut)
        .ok_or_else(|| invalid(class, format!("template has no {id} layer")))
}

fn overlay(doc: &mut Value, pointer: &str, src: &Value, class: &str) -> Result<(), ProfileError> {
    let Some(src_map) = src.as_object() else {
        return Err(invalid(
            class,
            format!("{pointer} profile value is not a map"),
        ));
    };
    let Some(slot) = doc.pointer_mut(pointer).and_then(Value::as_object_mut) else {
        return Err(invalid(class, format!("template has no {pointer}")));
    };
    for (key, value) in src_map {
        if value.is_null() {
            slot.remove(key);
        } else {
            slot.insert(key.clone(), value.clone());
        }
    }
    Ok(())
}

fn inherits_per_package(profile: &Value) -> bool {
    profile.get("inherits").and_then(Value::as_str) == Some("per-package")
}

/// A workspace root sets no coverage, CRAP, or mutation floors of its own.
/// Keys the profile did not supply are removed so the template's library-core
/// numbers do not remain.
fn drop_unset_floors(doc: &mut Value, profile: &Value) {
    if profile.get("coverage").is_none() {
        remove_keys(doc, "/gates/coverage", COVERAGE_FLOORS);
    }
    if profile.get("crap").is_none() {
        remove_keys(doc, "/gates/crap", CRAP_FLOORS);
    }
    if profile.get("mutation").is_none() {
        remove_keys(doc, "/gates/mutation", MUTATION_FLOORS);
    }
}

fn remove_keys(doc: &mut Value, pointer: &str, keys: &[&str]) {
    let Some(slot) = doc.pointer_mut(pointer).and_then(Value::as_object_mut) else {
        return;
    };
    for key in keys {
        slot.remove(*key);
    }
}

fn invalid(class: &str, detail: impl Into<String>) -> ProfileError {
    ProfileError::Invalid {
        class: class.to_string(),
        detail: detail.into(),
    }
}

fn parse_yaml(raw: &str) -> Result<Value, String> {
    serde_saphyr::from_str_with_options(
        raw,
        serde_saphyr::options! {
            strict_booleans: true,
        },
    )
    .map_err(|err| err.to_string())
}

pub(crate) fn emit_yaml(value: &Value) -> String {
    let mut out = String::new();
    match value {
        Value::Object(map) => write_map(&mut out, map, 0),
        other => {
            write_scalar(&mut out, other);
            out.push('\n');
        }
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn write_map(out: &mut String, map: &Map<String, Value>, indent: usize) {
    for (key, value) in map {
        write_entry(out, key, value, indent);
    }
}

fn write_entry(out: &mut String, key: &str, value: &Value, indent: usize) {
    pad(out, indent);
    out.push_str(&plain_key(key));
    match value {
        Value::Object(map) if !map.is_empty() => {
            out.push_str(":\n");
            write_map(out, map, indent + 2);
        }
        Value::Array(items) if !items.is_empty() => {
            out.push_str(":\n");
            write_array(out, items, indent + 2);
        }
        Value::Object(_) => out.push_str(": {}\n"),
        Value::Array(_) => out.push_str(": []\n"),
        other => {
            out.push_str(": ");
            write_scalar(out, other);
            out.push('\n');
        }
    }
}

fn write_array(out: &mut String, items: &[Value], indent: usize) {
    for item in items {
        pad(out, indent);
        out.push('-');
        match item {
            Value::Object(map) if !map.is_empty() => {
                out.push('\n');
                write_map(out, map, indent + 2);
            }
            Value::Array(nested) if !nested.is_empty() => {
                out.push('\n');
                write_array(out, nested, indent + 2);
            }
            other => {
                out.push(' ');
                write_scalar(out, other);
                out.push('\n');
            }
        }
    }
}

fn write_scalar(out: &mut String, value: &Value) {
    match value {
        Value::Null | Value::Bool(_) => out.push_str(&value.to_string()),
        Value::Number(number) => out.push_str(&emit_number(number)),
        Value::String(text) => write_string(out, text),
        Value::Array(_) | Value::Object(_) => out.push_str("null"),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "integerish checks finite whole value inside the i64 range before cast"
)]
fn integerish(value: f64) -> Option<i64> {
    if !value.is_finite() || value.fract() != 0.0 || value.abs() >= i64::MAX as f64 {
        return None;
    }
    Some(value as i64)
}

fn emit_number(number: &Number) -> String {
    if let Some(value) = number.as_i64() {
        return value.to_string();
    }
    if let Some(value) = number.as_u64() {
        return value.to_string();
    }
    if let Some(value) = number.as_f64() {
        return integerish(value).map_or_else(|| value.to_string(), |n| n.to_string());
    }
    number.to_string()
}

const ESCAPES: &[(char, &str)] = &[
    ('\\', "\\\\"),
    ('"', "\\\""),
    ('\n', "\\n"),
    ('\r', "\\r"),
    ('\t', "\\t"),
];

fn escape_char(c: char) -> Option<&'static str> {
    ESCAPES
        .iter()
        .find(|(from, _)| *from == c)
        .map(|(_, to)| *to)
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match escape_char(c) {
            Some(escaped) => out.push_str(escaped),
            None => out.push(c),
        }
    }
    out.push('"');
}

fn plain_key(key: &str) -> String {
    let plain = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if plain {
        key.to_string()
    } else {
        let mut quoted = String::new();
        write_string(&mut quoted, key);
        quoted
    }
}

fn pad(out: &mut String, indent: usize) {
    out.push_str(&" ".repeat(indent));
}

#[cfg(test)]
mod strict_profile {
    use super::merge_profile;

    #[test]
    fn merged_yaml_omits_generated_lint_extras_and_keeps_clippy_behavior() {
        let lib = merge_profile("library-util", "demo").unwrap();
        assert!(!lib.contains("library_only"), "{lib}");
        assert!(!lib.contains("avoid_breaking_exported_api"), "{lib}");
        let bin = merge_profile("binary-cli", "demo").unwrap();
        assert!(!bin.contains("library_only"), "{bin}");
        assert!(!bin.contains("avoid_breaking_exported_api"), "{bin}");
        assert_eq!(super::avoid_breaking_exported_api("library-util"), Ok(true));
        assert_eq!(super::avoid_breaking_exported_api("binary-cli"), Ok(false));
    }
}

/// `init` writes the merged profile with [`emit_yaml`]; what it writes must
/// read back as the tree it was given.
#[cfg(test)]
mod emit {
    use super::{emit_number, emit_yaml, integerish, parse_yaml};
    use serde_json::{json, Number};

    #[test]
    fn integerish_accepts_only_in_range_whole_finite_floats() {
        assert_eq!(integerish(2.0), Some(2));
        assert_eq!(integerish(-3.0), Some(-3));
        assert_eq!(integerish(0.5), None);
        assert_eq!(integerish(f64::NAN), None);
        assert_eq!(integerish(f64::INFINITY), None);
        assert_eq!(integerish(i64::MAX as f64), None);
    }

    #[test]
    fn emitted_yaml_reads_back_as_the_same_tree() {
        let tree = json!({
            "plain_key": "text",
            "needs quotes": "a \"quoted\" \\ back\nslash\r\t",
            "": null,
            "flags": [true, false],
            "numbers": [0, -7, 18_446_744_073_709_551_615_u64, 0.5, -2.25],
            "empty_map": {},
            "empty_list": [],
            "nested": [[1, [2]], {"k": [{"deep": "v"}]}],
        });
        assert_eq!(parse_yaml(&emit_yaml(&tree)), Ok(tree));
    }

    #[test]
    fn a_whole_float_is_written_as_an_integer() {
        let cases: [(f64, &str); 4] = [(2.0, "2"), (-3.0, "-3"), (0.5, "0.5"), (-2.25, "-2.25")];
        for (value, want) in cases {
            let number = Number::from_f64(value).expect("finite");
            assert_eq!(emit_number(&number), want, "{value}");
        }
    }

    #[test]
    fn a_scalar_document_is_one_line() {
        assert_eq!(emit_yaml(&json!("x")), "\"x\"\n");
        assert_eq!(emit_yaml(&json!(null)), "null\n");
        assert_eq!(emit_yaml(&json!(7)), "7\n");
    }
}

/// A profile that cannot be merged is an error that names the class and
/// the reason, never a document.
#[cfg(test)]
mod errors {
    use super::{avoid_breaking_exported_api, overlay, remove_keys, set_crate, ProfileError};
    use serde_json::json;

    fn invalid(detail: &str) -> ProfileError {
        ProfileError::Invalid {
            class: "x".to_string(),
            detail: detail.to_string(),
        }
    }

    #[test]
    fn an_unknown_class_has_no_lint_scope() {
        let err = avoid_breaking_exported_api("no-such-class").unwrap_err();
        assert_eq!(
            err,
            ProfileError::UnknownClass {
                class: "no-such-class".to_string()
            }
        );
        assert_eq!(err.to_string(), "no profile for class no-such-class");
        assert_eq!(invalid("why").to_string(), "profile x is invalid: why");
    }

    #[test]
    fn a_profile_value_must_land_on_a_template_map() {
        let mut doc = json!({"gates": {"coverage": {}}});
        assert_eq!(
            overlay(&mut doc, "/gates/coverage", &json!(5), "x"),
            Err(invalid("/gates/coverage profile value is not a map"))
        );
        assert_eq!(
            overlay(&mut doc, "/gates/crap", &json!({}), "x"),
            Err(invalid("template has no /gates/crap"))
        );
        assert_eq!(
            set_crate(&mut doc, "x", "demo", &json!({})),
            Err(invalid("template has no crate"))
        );
        remove_keys(&mut doc, "/gates/crap", &["threshold"]);
        assert_eq!(doc, json!({"gates": {"coverage": {}}}));
    }
}

#[cfg(test)]
mod required {
    use super::{classes, required_laws, required_laws_in, ProfileError};
    use serde_json::json;
    use serde_json::Value;

    const REQUIRED: [&str; 10] = [
        "ci_matrix_matches_class",
        "fmt_is_tier0",
        "lock_honesty",
        "msrv_enforced",
        "clippy_toolchain_pinned",
        "no_pedantic_group",
        "coverage_features_match_workspace",
        "artifact_check_is_its_own_step",
        "drop_in_is_a_floor_not_a_ceiling",
        "single_deny_site",
    ];

    #[test]
    fn every_embedded_profile_lists_the_static_ten_required_laws() {
        let classes = classes();
        assert_eq!(classes.len(), 11, "{classes:?}");
        for class in classes {
            let found = required_laws(class).expect("required laws");
            assert_eq!(found, REQUIRED, "{class}");
        }
    }

    #[test]
    fn profile_status_marks_only_the_three_proposed_classes() {
        let proposed = ["binary-service", "concurrency-runtime", "proc-macro"];
        for class in classes() {
            let expected = if proposed.contains(&class) {
                "proposed"
            } else {
                "stable"
            };
            assert_eq!(super::status(class), Ok(expected), "{class}");
            assert_eq!(super::is_proposed(class), expected == "proposed", "{class}");
        }
        assert!(matches!(
            super::status("no-such-class"),
            Err(ProfileError::UnknownClass { .. })
        ));
        assert!(!super::is_proposed("no-such-class"));
    }

    #[test]
    fn proc_macro_omits_region_min_pct_and_enables_compile_fail() {
        let yaml = super::merge_profile("proc-macro", "pm").expect("merge");
        let doc = super::parse_yaml(&yaml).expect("parse");
        assert!(doc.pointer("/gates/coverage/region_min_pct").is_none());
        let layers = doc
            .pointer("/layers")
            .and_then(Value::as_array)
            .expect("layers");
        let cf = layers
            .iter()
            .find(|l| l.get("id").and_then(Value::as_str) == Some("compile-fail"))
            .expect("compile-fail layer");
        assert_eq!(cf.get("enabled"), Some(&Value::Bool(true)));
        let conc_yaml = super::merge_profile("concurrency-runtime", "cr").expect("merge");
        let conc_doc = super::parse_yaml(&conc_yaml).expect("parse");
        let conc = conc_doc
            .pointer("/layers")
            .and_then(Value::as_array)
            .expect("layers")
            .iter()
            .find(|l| l.get("id").and_then(Value::as_str) == Some("concurrency"))
            .expect("concurrency layer");
        assert_eq!(conc.get("enabled"), Some(&Value::Bool(false)));
        assert!(conc_doc.get("status").is_none());
    }

    #[test]
    fn unknown_classes_and_malformed_required_sets_fail_closed() {
        assert_eq!(
            required_laws("no-such-class"),
            Err(ProfileError::UnknownClass {
                class: "no-such-class".to_string()
            })
        );
        let cases = [
            (json!({}), "required_laws is not an array"),
            (
                json!({"required_laws": "ci_matrix_matches_class"}),
                "required_laws is not an array",
            ),
            (
                json!({"required_laws": [3]}),
                "required_laws entry is not a string",
            ),
            (
                json!({"required_laws": ["no_such_law"]}),
                "required law no_such_law is not in the catalog",
            ),
            (
                json!({"required_laws": ["evidence_not_self_served"]}),
                "required law evidence_not_self_served has no fact reader",
            ),
        ];
        for (profile, want) in cases {
            let err = required_laws_in("x", &profile).expect_err(want);
            assert!(err.to_string().contains(want), "{err}");
        }
        assert_eq!(
            required_laws_in("x", &json!({"required_laws": ["ci_matrix_matches_class"]}))
                .expect("valid"),
            ["ci_matrix_matches_class"]
        );
    }
}
