//! Small Draft 7 subset evaluator for `schema/plan-v1.schema.json`.
//! Supports the keywords used by that schema: `$ref`, `oneOf`, `allOf`,
//! `if`/`then`, `const`, `enum`, `type`, `required`, `properties`,
//! `additionalProperties`, `propertyNames`, `items`, `minLength`,
//! `maxItems`, `minimum`, `maximum`, and `pattern`.

use serde_json::Value;

pub(crate) fn schema() -> Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/plan-v1.schema.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("plan schema bytes"))
        .expect("valid plan schema JSON")
}

pub(crate) fn valid(value: &Value, node: &Value, root: &Value) -> bool {
    if let Some(reference) = node.get("$ref").and_then(Value::as_str) {
        let Some(target) = root.pointer(reference.trim_start_matches('#')) else {
            return false;
        };
        return valid(value, target, root);
    }
    if let Some(branches) = node.get("oneOf").and_then(Value::as_array) {
        if branches
            .iter()
            .filter(|branch| valid(value, branch, root))
            .count()
            != 1
        {
            return false;
        }
    }
    if let Some(branches) = node.get("allOf").and_then(Value::as_array) {
        if !branches.iter().all(|branch| valid(value, branch, root)) {
            return false;
        }
    }
    if let (Some(condition), Some(then)) = (node.get("if"), node.get("then")) {
        if valid(value, condition, root) && !valid(value, then, root) {
            return false;
        }
    }
    if let Some(expected) = node.get("const") {
        if value != expected {
            return false;
        }
    }
    if let Some(allowed) = node.get("enum").and_then(Value::as_array) {
        if !allowed.contains(value) {
            return false;
        }
    }
    if let Some(expected) = node.get("type").and_then(Value::as_str) {
        if !matches_type(value, expected) {
            return false;
        }
    }
    if let Some(minimum) = node.get("minimum").and_then(Value::as_u64) {
        if !value.as_u64().is_some_and(|v| v >= minimum) {
            return false;
        }
    }
    if let Some(maximum) = node.get("maximum").and_then(Value::as_u64) {
        if !value.as_u64().is_some_and(|v| v <= maximum) {
            return false;
        }
    }
    if let Some(min_length) = node.get("minLength").and_then(Value::as_u64) {
        if !value
            .as_str()
            .is_some_and(|s| s.chars().count() >= min_length as usize)
        {
            return false;
        }
    }
    if let Some(max_items) = node.get("maxItems").and_then(Value::as_u64) {
        if !value
            .as_array()
            .is_some_and(|a| a.len() <= max_items as usize)
        {
            return false;
        }
    }
    if let Some(pattern) = node.get("pattern").and_then(Value::as_str) {
        let Some(text) = value.as_str() else {
            return false;
        };
        match pattern {
            "^([0-9a-f]{40}|[0-9a-f]{64})$" => {
                if !(text.len() == 40 || text.len() == 64)
                    || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return false;
                }
            }
            "^[0-9a-f]{64}$" => {
                if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return false;
                }
            }
            "^[a-z0-9][a-z0-9._-]{0,63}$" => {
                let bytes = text.as_bytes();
                if bytes.is_empty()
                    || bytes.len() > 64
                    || !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
                    || !bytes[1..].iter().all(|b| {
                        b.is_ascii_lowercase()
                            || b.is_ascii_digit()
                            || matches!(b, b'.' | b'_' | b'-')
                    })
                {
                    return false;
                }
            }
            other => panic!("unhandled schema pattern `{other}`"),
        }
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = node.get("required").and_then(Value::as_array) {
            for key in required {
                if !key.as_str().is_some_and(|key| object.contains_key(key)) {
                    return false;
                }
            }
        }
        if let Some(max_properties) = node.get("maxProperties").and_then(Value::as_u64) {
            if object.len() > max_properties as usize {
                return false;
            }
        }
        if let Some(property_names) = node.get("propertyNames") {
            for key in object.keys() {
                if !valid(&Value::String(key.clone()), property_names, root) {
                    return false;
                }
            }
        }
        if let Some(properties) = node.get("properties").and_then(Value::as_object) {
            for (key, child) in properties {
                if let Some(value) = object.get(key) {
                    if !valid(value, child, root) {
                        return false;
                    }
                }
            }
        }
        if node.get("additionalProperties") == Some(&Value::Bool(false)) {
            if let Some(properties) = node.get("properties").and_then(Value::as_object) {
                for key in object.keys() {
                    if !properties.contains_key(key) {
                        return false;
                    }
                }
            }
        }
    }
    if let (Some(items), Some(array)) = (node.get("items"), value.as_array()) {
        if !array.iter().all(|item| valid(item, items, root)) {
            return false;
        }
    }
    true
}

fn matches_type(value: &Value, expected: &str) -> bool {
    match expected {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "integer" => value.as_u64().is_some() || (value.as_f64().is_some_and(|f| f.fract() == 0.0)),
        other => panic!("unhandled schema type `{other}`"),
    }
}
