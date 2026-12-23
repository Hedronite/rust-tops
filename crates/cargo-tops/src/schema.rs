//! `cargo tops check` against `schema/rust-tops.schema.json`.
//!
//! The validator knows the JSON Schema keywords that schema uses and no
//! others. A keyword it does not know is a test failure
//! (`the_schema_uses_only_keywords_the_validator_knows`), never a silent pass.
//! `format` is an annotation, as JSON Schema 2020-12 treats it by default.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use serde_json::Value;

/// Keywords [`validate`] enforces.
#[cfg(test)]
const CHECKED: &[&str] = &[
    "type",
    "const",
    "enum",
    "required",
    "properties",
    "additionalProperties",
    "items",
    "minItems",
    "minimum",
    "maximum",
    "minLength",
    "pattern",
];

/// Keywords that carry no assertion.
#[cfg(test)]
const ANNOTATIONS: &[&str] = &["$schema", "$id", "title", "description", "format"];

/// Every violation of `schema` in `value`, each prefixed with its JSON pointer.
pub(crate) fn validate(schema: &Value, value: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    check(schema, value, "", &mut errors);
    errors
}

/// One per-keyword assertion, called when `rules` has that keyword.
type KeywordCheck = fn(&serde_json::Map<String, Value>, &Value, &str, &mut Vec<String>);

/// Every assertion keyword in the order it runs.
const KEYWORD_CHECKS: &[(&str, KeywordCheck)] = &[
    ("const", check_const),
    ("enum", check_enum),
    ("minimum", check_minimum),
    ("maximum", check_maximum),
    ("minLength", check_min_length),
    ("pattern", check_pattern),
    ("minItems", check_min_items),
    ("items", check_items),
];

fn check(schema: &Value, value: &Value, at: &str, errors: &mut Vec<String>) {
    let Some(rules) = schema.as_object() else {
        return;
    };
    if !type_matches(rules, value, at, errors) {
        return;
    }
    for &(keyword, validate) in KEYWORD_CHECKS {
        if rules.contains_key(keyword) {
            validate(rules, value, at, errors);
        }
    }
    if let Some(map) = value.as_object() {
        object(rules, map, at, errors);
    }
}

fn push_error(errors: &mut Vec<String>, at: &str, message: &str) {
    let here = if at.is_empty() { "/" } else { at };
    errors.push(format!("{here}: {message}"));
}

fn type_matches(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) -> bool {
    let Some(types) = rules.get("type") else {
        return true;
    };
    let names: Vec<&str> = match types {
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        other => other.as_str().into_iter().collect(),
    };
    if names.iter().any(|name| has_type(value, name)) {
        return true;
    }
    push_error(
        errors,
        at,
        &format!("{} is not of type {}", show(value), names.join(" or ")),
    );
    false
}

fn check_const(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(want) = rules.get("const") else {
        return;
    };
    if !same(want, value) {
        push_error(
            errors,
            at,
            &format!("{} is not {}", show(value), show(want)),
        );
    }
}

fn check_enum(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(Value::Array(options)) = rules.get("enum") else {
        return;
    };
    if options.iter().any(|option| same(option, value)) {
        return;
    }
    let list: Vec<String> = options.iter().map(show).collect();
    push_error(
        errors,
        at,
        &format!("{} is not one of {}", show(value), list.join(", ")),
    );
}

fn check_minimum(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(number) = value.as_f64() else {
        return;
    };
    if let Some(min) = rules.get("minimum").and_then(Value::as_f64) {
        if number < min {
            push_error(errors, at, &format!("{number} is below the minimum {min}"));
        }
    }
}

fn check_maximum(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(number) = value.as_f64() else {
        return;
    };
    if let Some(max) = rules.get("maximum").and_then(Value::as_f64) {
        if number > max {
            push_error(errors, at, &format!("{number} is above the maximum {max}"));
        }
    }
}

fn check_min_length(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(text) = value.as_str() else {
        return;
    };
    if let Some(min) = rules.get("minLength").and_then(Value::as_u64) {
        if (text.chars().count() as u64) < min {
            push_error(
                errors,
                at,
                &format!("{} is shorter than {min} characters", show(value)),
            );
        }
    }
}

fn check_pattern(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(text) = value.as_str() else {
        return;
    };
    let Some(pattern) = rules.get("pattern").and_then(Value::as_str) else {
        return;
    };
    match regex::Regex::new(pattern) {
        Ok(re) if re.is_match(text) => {}
        Ok(_) => push_error(
            errors,
            at,
            &format!("{} does not match {pattern}", show(value)),
        ),
        Err(err) => push_error(
            errors,
            at,
            &format!("schema pattern {pattern} is invalid: {err}"),
        ),
    }
}

fn check_min_items(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(items) = value.as_array() else {
        return;
    };
    if let Some(min) = rules.get("minItems").and_then(Value::as_u64) {
        if (items.len() as u64) < min {
            push_error(
                errors,
                at,
                &format!("has {} item(s), fewer than {min}", items.len()),
            );
        }
    }
}

fn check_items(
    rules: &serde_json::Map<String, Value>,
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    let Some(items) = value.as_array() else {
        return;
    };
    if let Some(item_schema) = rules.get("items") {
        for (index, item) in items.iter().enumerate() {
            check(item_schema, item, &format!("{at}/{index}"), errors);
        }
    }
}

fn object(
    rules: &serde_json::Map<String, Value>,
    map: &serde_json::Map<String, Value>,
    at: &str,
    errors: &mut Vec<String>,
) {
    errors.extend(required_problems(rules, map, at));
    property_problems(rules, map, at, errors);
}

fn required_problems(
    rules: &serde_json::Map<String, Value>,
    map: &serde_json::Map<String, Value>,
    at: &str,
) -> Vec<String> {
    let here = if at.is_empty() { "/" } else { at };
    let Some(Value::Array(required)) = rules.get("required") else {
        return Vec::new();
    };
    required
        .iter()
        .filter_map(Value::as_str)
        .filter(|key| !map.contains_key(*key))
        .map(|key| format!("{here}: missing required key {key}"))
        .collect()
}

fn property_problems(
    rules: &serde_json::Map<String, Value>,
    map: &serde_json::Map<String, Value>,
    at: &str,
    errors: &mut Vec<String>,
) {
    let properties = rules.get("properties").and_then(Value::as_object);
    for (key, child) in map {
        let path = format!("{at}/{key}");
        match properties.and_then(|props| props.get(key)) {
            Some(child_schema) => check(child_schema, child, &path, errors),
            None => extra_problem(rules, key, child, at, &path, errors),
        }
    }
}

fn extra_problem(
    rules: &serde_json::Map<String, Value>,
    key: &str,
    child: &Value,
    at: &str,
    path: &str,
    errors: &mut Vec<String>,
) {
    let here = if at.is_empty() { "/" } else { at };
    match rules.get("additionalProperties") {
        Some(Value::Bool(false)) => errors.push(format!("{here}: key {key} is not allowed")),
        Some(extra @ Value::Object(_)) => check(extra, child, path, errors),
        _ => {}
    }
}

/// The JSON types a schema `type` name accepts.
type TypeCheck = fn(&Value) -> bool;

const TYPES: &[(&str, TypeCheck)] = &[
    ("object", Value::is_object),
    ("array", Value::is_array),
    ("string", Value::is_string),
    ("boolean", Value::is_boolean),
    ("null", Value::is_null),
    ("number", Value::is_number),
    ("integer", is_integer),
];

fn is_integer(value: &Value) -> bool {
    value.as_f64().is_some_and(|n| n.fract() == 0.0)
}

fn has_type(value: &Value, name: &str) -> bool {
    TYPES
        .iter()
        .any(|(type_name, matches)| *type_name == name && matches(value))
}

/// JSON Schema equality: `30` and `30.0` are the same number.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

fn show(value: &Value) -> String {
    let text = value.to_string();
    if text.len() > 60 {
        format!("{}…", &text[..text.floor_char_boundary(57)])
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::{validate, ANNOTATIONS, CHECKED};
    use serde_json::{json, Value};

    fn schema() -> Value {
        serde_json::from_str(crate::profiles::SCHEMA_JSON).expect("schema is JSON")
    }

    fn keywords(schema: &Value, out: &mut Vec<String>) {
        let Some(rules) = schema.as_object() else {
            return;
        };
        for (key, child) in rules {
            out.push(key.clone());
            match key.as_str() {
                "properties" => {
                    for sub in child.as_object().into_iter().flat_map(|m| m.values()) {
                        keywords(sub, out);
                    }
                }
                "items" | "additionalProperties" => keywords(child, out),
                _ => {}
            }
        }
    }

    #[test]
    fn the_schema_uses_only_keywords_the_validator_knows() {
        let mut seen = Vec::new();
        keywords(&schema(), &mut seen);
        let unknown: Vec<&String> = seen
            .iter()
            .filter(|k| !CHECKED.contains(&k.as_str()) && !ANNOTATIONS.contains(&k.as_str()))
            .collect();
        assert!(unknown.is_empty(), "unchecked schema keywords: {unknown:?}");
    }

    #[test]
    fn every_keyword_rejects_what_it_should() {
        let cases = [
            (json!({"type": "integer"}), json!(1.5)),
            (json!({"type": ["number", "null"]}), json!("x")),
            (json!({"const": 30}), json!(31)),
            (json!({"enum": ["a", "b"]}), json!("c")),
            (json!({"required": ["k"]}), json!({})),
            (json!({"additionalProperties": false}), json!({"k": 1})),
            (
                json!({"properties": {"k": {"type": "string"}}}),
                json!({"k": 1}),
            ),
            (json!({"items": {"type": "string"}}), json!([1])),
            (json!({"minItems": 1}), json!([])),
            (json!({"minimum": 1}), json!(0)),
            (json!({"maximum": 100}), json!(101)),
            (json!({"minLength": 3}), json!("ab")),
            (json!({"pattern": "^[0-9]+$"}), json!("1a")),
        ];
        for (rule, bad) in cases {
            assert_eq!(validate(&rule, &bad).len(), 1, "{rule} accepted {bad}");
        }
        assert!(validate(&json!({"const": 30}), &json!(30.0)).is_empty());
        assert!(validate(&json!({"minItems": 1}), &json!([1])).is_empty());
        assert!(validate(&json!({"type": "integer"}), &json!(4.0)).is_empty());
        assert!(validate(&json!({"format": "date"}), &json!("not a date")).is_empty());
    }

    #[test]
    fn a_violation_names_its_pointer() {
        let rule = json!({"properties": {"gates": {"properties": {"crap": {"properties": {
            "threshold": {"type": "number", "minimum": 1}
        }}}}}});
        let doc = json!({"gates": {"crap": {"threshold": 0}}});
        assert_eq!(
            validate(&rule, &doc),
            ["/gates/crap/threshold: 0 is below the minimum 1"]
        );
    }

    #[test]
    fn every_closed_gate_and_object_rejects_an_unknown_key() {
        let schema = schema();
        let pointers = [
            "/properties/gates/properties/lint",
            "/properties/gates/properties/unit",
            "/properties/gates/properties/coverage",
            "/properties/gates/properties/crap",
            "/properties/gates/properties/mutation",
            "/properties/gates/properties/property",
            "/properties/gates/properties/acceptance",
            "/properties/gates/properties/fuzz",
            "/properties/gates/properties/formal",
            "/properties/gates/properties/performance",
            "/properties/performance",
            "/properties/agent",
            "/properties/exemptions/items",
        ];
        for pointer in pointers {
            let node = schema.pointer(pointer).expect(pointer);
            let errors = validate(node, &json!({"unknown_key": 1}));
            assert!(
                errors
                    .iter()
                    .any(|e| e.contains("key unknown_key is not allowed")),
                "{pointer}: {errors:?}"
            );
        }
        let release = schema
            .pointer("/properties/performance/properties/release_profile")
            .expect("release_profile");
        assert!(validate(release, &json!({"opt-level": 3, "custom": true})).is_empty());
    }
}
