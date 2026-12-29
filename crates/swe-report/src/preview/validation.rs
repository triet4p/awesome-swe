//! Schema-exact validation of one versioned preview report.

use std::fmt;

use serde_json::Value;

use super::{PreviewReport, SCHEMA};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    UnknownMajor(String),
    UnsupportedSchema(String),
    MissingField(&'static str),
    UnknownField(String),
    InvalidValue(&'static str),
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownMajor(schema) => write!(
                f,
                "unsupported preview schema major in `{schema}`; expected `{SCHEMA}`"
            ),
            Self::UnsupportedSchema(schema) => {
                write!(
                    f,
                    "unsupported preview schema `{schema}`; expected `{SCHEMA}`"
                )
            }
            Self::MissingField(name) => write!(f, "missing required preview field `{name}`"),
            Self::UnknownField(name) => write!(f, "unknown preview field `{name}`"),
            Self::InvalidValue(name) => write!(f, "invalid preview field `{name}`"),
        }
    }
}

const ROOT_KEYS: &str = "schema explanation extensions";
const EXPLANATION_KEYS: &str = "mode base_oid head_oid grounding changed_paths python_targets \
protected_proposals profile_proposals grants_protected_gate inventory planned_axes \
mixed_packages undetermined conflicts rejected_proposals limits suggested_profile \
suggested_profile_reason default_profile_in_use profile_state profile_declared \
profile_diagnostic";
const EXPLANATION_REQUIRED: &str = "mode base_oid head_oid grounding changed_paths \
python_targets protected_proposals profile_proposals grants_protected_gate inventory \
planned_axes mixed_packages undetermined conflicts rejected_proposals limits";
const ROW_KEYS: &str = "rule_id version status owner superseded_by logical_role verifier \
language state blocking reasons locator next_step";
const ROW_REQUIRED: &str = "rule_id version status owner superseded_by logical_role verifier \
language state blocking reasons locator";
const AXIS_KEYS: &str = "language rule_id verifier requested gaps state";
const MODES: &str = "local base_head";
const GROUNDINGS: &str = "real_empty missing_data";
const STATES: &str = "selected skipped_not_applicable gap undetermined";
const PROFILES: &str = "lightweight balanced strict";
const PROFILE_STATES: &str = "suggested declared invalid";
const STATUSES: &str = "draft active deprecated dead";
const ROLES: &str = "deterministic native heuristic semantic procedural_skill protocol";
const LIST_KEYS: &str = "changed_paths python_targets protected_proposals profile_proposals \
mixed_packages undetermined conflicts rejected_proposals limits";

type JsonObject = serde_json::Map<String, Value>;

fn exact_keys(
    object: &JsonObject,
    allowed: &'static str,
    required: &'static str,
) -> Result<(), ValidationError> {
    for key in object.keys() {
        if !allowed.split_whitespace().any(|name| name == key) {
            return Err(ValidationError::UnknownField(key.clone()));
        }
    }
    for key in required.split_whitespace() {
        if !object.contains_key(key) {
            return Err(ValidationError::MissingField(key));
        }
    }
    Ok(())
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64)
        && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// ASCII whitespace excluded from the `next_step` check; matches Draft 7 `[^ \t\n\u000B\u000C\r]`.
fn is_ascii_whitespace(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r')
}

fn is_extension_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes[1..].iter().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

fn enum_value(
    object: &JsonObject,
    key: &'static str,
    allowed: &str,
) -> Result<(), ValidationError> {
    let value = object
        .get(key)
        .and_then(Value::as_str)
        .ok_or(ValidationError::InvalidValue(key))?;
    if !allowed.split_whitespace().any(|name| name == value) {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn string_value(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    if !object.get(key).is_some_and(Value::is_string) {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn string_list(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    let items = object
        .get(key)
        .and_then(Value::as_array)
        .ok_or(ValidationError::InvalidValue(key))?;
    if !items.iter().all(Value::is_string) {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn nullable_string(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    let value = object.get(key).ok_or(ValidationError::MissingField(key))?;
    if !(value.is_null() || value.is_string()) {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

/// Minimal raw-JSON structural scanner. It decodes JSON string keys
/// with `serde_json` (handling escapes such as `\u0069`) and skips
/// nested values, so version lexemes can be bound to their exact
/// `/explanation/inventory/<index>/version` path without enabling
/// `arbitrary_precision` crate-wide.
struct RawScanner<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> RawScanner<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_non_ws(&self) -> Option<u8> {
        self.bytes[self.pos..]
            .iter()
            .find(|b| !b.is_ascii_whitespace())
            .copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, expected: u8) -> bool {
        self.skip_ws();
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn read_string_decoded(&mut self) -> String {
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => self.pos = (self.pos + 2).min(self.bytes.len()),
                b'"' => {
                    self.pos += 1;
                    break;
                }
                _ => self.pos += 1,
            }
        }
        serde_json::from_str::<String>(&self.input[start..self.pos]).unwrap_or_default()
    }

    fn read_number_lexeme(&mut self) -> Option<&'a str> {
        self.skip_ws();
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        (self.pos > start).then_some(&self.input[start..self.pos])
    }

    fn skip_value(&mut self) {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => {
                self.read_string_decoded();
            }
            Some(b'{' | b'[') => {
                let mut depth = 0_usize;
                while let Some(byte) = self.peek() {
                    match byte {
                        b'"' => {
                            self.read_string_decoded();
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            self.pos += 1;
                            if depth == 0 {
                                break;
                            }
                            continue;
                        }
                        _ => {}
                    }
                    self.pos += 1;
                }
            }
            _ => {
                while let Some(byte) = self.peek() {
                    if matches!(byte, b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                        break;
                    }
                    self.pos += 1;
                }
            }
        }
    }

    fn scan_object<F: FnMut(&mut Self, &str)>(&mut self, mut on_key_value: F) {
        if !self.expect(b'{') {
            return;
        }
        loop {
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return;
            }
            if self.peek() != Some(b'"') {
                return;
            }
            let key = self.read_string_decoded();
            if !self.expect(b':') {
                return;
            }
            on_key_value(self, &key);
            self.skip_ws();
            if self.peek() == Some(b',') {
                self.pos += 1;
                continue;
            }
            if self.peek() == Some(b'}') {
                self.pos += 1;
            }
            return;
        }
    }
}

/// Collect one raw version lexeme slot per inventory row, bound to the
/// exact path `/explanation/inventory/<index>/version`. Duplicate
/// `"explanation"`, `"inventory"`, and `"version"` keys follow
/// serde_json's last-wins semantics; every other `"version"` key
/// (including root `extensions` and row-level nested objects) is
/// skipped. JSON escapes in keys are decoded before comparison.
fn version_lexemes(input: &str) -> Vec<Option<&str>> {
    let mut versions = Vec::new();
    let mut scanner = RawScanner::new(input);
    scanner.scan_object(|scanner, key| {
        if key == "explanation" {
            versions.clear();
            if scanner.peek_non_ws() == Some(b'{') {
                scanner.scan_object(|scanner, key| {
                    if key == "inventory" {
                        versions.clear();
                        if scanner.expect(b'[') {
                            loop {
                                scanner.skip_ws();
                                if scanner.peek() == Some(b']') {
                                    scanner.pos += 1;
                                    break;
                                }
                                if scanner.peek() == Some(b'{') {
                                    versions.push(None);
                                    scanner.scan_object(|scanner, key| {
                                        if key == "version"
                                            && let Some(lexeme) = scanner.read_number_lexeme()
                                        {
                                            if let Some(slot) = versions.last_mut() {
                                                *slot = Some(lexeme);
                                            }
                                        } else {
                                            scanner.skip_value();
                                        }
                                    });
                                } else {
                                    scanner.skip_value();
                                }
                                scanner.skip_ws();
                                if scanner.peek() == Some(b',') {
                                    scanner.pos += 1;
                                    continue;
                                }
                                if scanner.peek() == Some(b']') {
                                    scanner.pos += 1;
                                }
                                break;
                            }
                        } else {
                            scanner.skip_value();
                        }
                    } else {
                        scanner.skip_value();
                    }
                });
            } else {
                scanner.skip_value();
            }
        } else {
            scanner.skip_value();
        }
    });
    versions
}

/// Exact decimal-to-u64 conversion of one JSON number lexeme. No
/// binary floating-point path is used: the exponent-adjusted digit
/// string must leave no nonzero fractional digit and must fit `u64`.
/// Zero-valued lexemes (`-0`, `-0.0`, `0e21`, `0.0e-5`) are exactly 0.
fn u64_from_lexeme(lexeme: &str) -> Option<u64> {
    let (negative, unsigned) = match lexeme.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, lexeme),
    };
    let (mantissa, exponent_text) = match unsigned.find(['e', 'E']) {
        Some(position) => (&unsigned[..position], &unsigned[position + 1..]),
        None => (unsigned, ""),
    };
    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((int_part, frac_part)) => (int_part, frac_part),
        None => (mantissa, ""),
    };
    if int_part.is_empty() && frac_part.is_empty()
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    if int_part.bytes().chain(frac_part.bytes()).all(|b| b == b'0') {
        return Some(0);
    }
    if negative {
        return None;
    }
    let exponent: i32 = if exponent_text.is_empty() {
        0
    } else {
        exponent_text.parse().ok()?
    };
    if !(-4096..=4096).contains(&exponent) {
        return None;
    }
    let mut digits = String::with_capacity(int_part.len() + frac_part.len());
    digits.push_str(int_part);
    digits.push_str(frac_part);
    let scale = exponent - frac_part.len() as i32;
    let trimmed = match scale.cmp(&0) {
        std::cmp::Ordering::Less => {
            let split = digits.len().saturating_sub((-scale) as usize);
            if !digits[split..].bytes().all(|b| b == b'0') {
                return None;
            }
            digits.truncate(split);
            digits
        }
        std::cmp::Ordering::Equal => digits,
        std::cmp::Ordering::Greater => {
            if digits.len() + scale as usize > 20 {
                return None;
            }
            digits.extend(std::iter::repeat_n('0', scale as usize));
            digits
        }
    };
    let normalized = trimmed.trim_start_matches('0');
    if normalized.is_empty() {
        return Some(0);
    }
    if normalized.len() > 20 {
        return None;
    }
    normalized.parse::<u64>().ok()
}

/// Validate one JSON preview report against the v1 contract.
/// The exact schema identifier (and therefore the major version) is
/// checked first, before any other field is interpreted. Row versions
/// are validated from their raw JSON lexemes so integer-valued float
/// forms such as `1.0` and `9007199254740993.0` keep their exact
/// decimal value while lossy forms like `1.00000000000000001` are
/// rejected; no binary-float rounding is permitted for version.
pub fn validate_v1(input: &str) -> Result<PreviewReport, ValidationError> {
    let lexemes = version_lexemes(input);
    let mut value: Value = serde_json::from_str(input)
        .map_err(|_| ValidationError::InvalidValue("root JSON object"))?;
    let object = value
        .as_object_mut()
        .ok_or(ValidationError::InvalidValue("root JSON object"))?;
    let schema = object
        .get("schema")
        .and_then(Value::as_str)
        .ok_or(ValidationError::MissingField("schema"))?;
    if schema != SCHEMA {
        if let Some(major) = schema.strip_prefix("aw-swe-preview/")
            && !major.is_empty()
            && major.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(ValidationError::UnknownMajor(schema.to_string()));
        }
        return Err(ValidationError::UnsupportedSchema(schema.to_string()));
    }
    exact_keys(object, ROOT_KEYS, "schema explanation")?;
    let explanation = object
        .get_mut("explanation")
        .and_then(Value::as_object_mut)
        .ok_or(ValidationError::InvalidValue("explanation"))?;
    exact_keys(explanation, EXPLANATION_KEYS, EXPLANATION_REQUIRED)?;
    enum_value(explanation, "mode", MODES)?;
    enum_value(explanation, "grounding", GROUNDINGS)?;
    for key in ["base_oid", "head_oid"] {
        let oid = explanation
            .get(key)
            .ok_or(ValidationError::MissingField(key))?;
        if !oid.is_null() && !oid.as_str().is_some_and(is_full_oid) {
            return Err(ValidationError::InvalidValue(key));
        }
    }
    if explanation.get("grants_protected_gate") != Some(&Value::Bool(false)) {
        return Err(ValidationError::InvalidValue("grants_protected_gate"));
    }
    for key in LIST_KEYS.split_whitespace() {
        string_list(explanation, key)?;
    }
    for key in [
        "suggested_profile",
        "default_profile_in_use",
        "profile_state",
    ] {
        if explanation.contains_key(key) {
            enum_value(
                explanation,
                key,
                if key == "profile_state" {
                    PROFILE_STATES
                } else {
                    PROFILES
                },
            )?;
        }
    }
    if explanation.contains_key("suggested_profile_reason") {
        string_value(explanation, "suggested_profile_reason")?;
    }
    if explanation.contains_key("profile_diagnostic") {
        nullable_string(explanation, "profile_diagnostic")?;
    }
    if explanation.contains_key("profile_declared") {
        let declared = explanation
            .get("profile_declared")
            .ok_or(ValidationError::InvalidValue("profile_declared"))?;
        if !declared.is_null() {
            let profile = declared
                .as_str()
                .ok_or(ValidationError::InvalidValue("profile_declared"))?;
            if !PROFILES.split_whitespace().any(|name| name == profile) {
                return Err(ValidationError::InvalidValue("profile_declared"));
            }
        }
    }
    let inventory = explanation["inventory"]
        .as_array_mut()
        .ok_or(ValidationError::InvalidValue("inventory"))?;
    if lexemes.len() != inventory.len() || !lexemes.iter().all(Option::is_some) {
        return Err(ValidationError::InvalidValue("version"));
    }
    for (index, row) in inventory.iter_mut().enumerate() {
        let row = row
            .as_object_mut()
            .ok_or(ValidationError::InvalidValue("inventory"))?;
        exact_keys(row, ROW_KEYS, ROW_REQUIRED)?;
        let rule_id = row
            .get("rule_id")
            .and_then(Value::as_str)
            .ok_or(ValidationError::InvalidValue("rule_id"))?;
        if rule_id.is_empty() {
            return Err(ValidationError::InvalidValue("rule_id"));
        }
        let raw_version = row
            .get("version")
            .ok_or(ValidationError::MissingField("version"))?;
        if !raw_version.is_number() {
            return Err(ValidationError::InvalidValue("version"));
        }
        let version =
            u64_from_lexeme(lexemes[index].ok_or(ValidationError::InvalidValue("version"))?)
                .ok_or(ValidationError::InvalidValue("version"))?;
        row.insert("version".to_string(), Value::from(version));
        enum_value(row, "status", STATUSES)?;
        enum_value(row, "logical_role", ROLES)?;
        enum_value(row, "state", STATES)?;
        for key in ["owner", "verifier", "language"] {
            string_value(row, key)?;
        }
        for key in ["superseded_by", "locator"] {
            nullable_string(row, key)?;
        }
        if row.get("blocking").is_none_or(|value| !value.is_boolean()) {
            return Err(ValidationError::InvalidValue("blocking"));
        }
        string_list(row, "reasons")?;
        let state = row["state"].as_str().expect("state enum checked");
        if matches!(state, "gap" | "undetermined") {
            let step = row
                .get("next_step")
                .ok_or(ValidationError::MissingField("next_step"))?;
            let actionable = |s: &str| s.chars().any(|ch| !is_ascii_whitespace(ch));
            if !step.as_str().is_some_and(actionable) {
                return Err(ValidationError::InvalidValue("next_step"));
            }
        } else if row.contains_key("next_step") {
            string_value(row, "next_step")?;
        }
    }
    for axis in explanation["planned_axes"]
        .as_array()
        .ok_or(ValidationError::InvalidValue("planned_axes"))?
    {
        let axis = axis
            .as_object()
            .ok_or(ValidationError::InvalidValue("planned_axes"))?;
        exact_keys(axis, AXIS_KEYS, AXIS_KEYS)?;
        for key in ["language", "rule_id", "verifier"] {
            string_value(axis, key)?;
        }
        string_list(axis, "requested")?;
        string_list(axis, "gaps")?;
        enum_value(axis, "state", STATES)?;
    }
    if let Some(extensions) = object.get("extensions") {
        let map = extensions
            .as_object()
            .ok_or(ValidationError::InvalidValue("extensions"))?;
        if map.len() > 16 || !map.keys().all(|key| is_extension_key(key)) {
            return Err(ValidationError::InvalidValue("extensions"));
        }
    }
    serde_json::from_value::<PreviewReport>(value)
        .map_err(|_| ValidationError::InvalidValue("explanation"))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{ValidationError, validate_v1, version_lexemes};

    fn sample() -> Value {
        json!({
          "schema": "aw-swe-preview/1",
          "explanation": {
            "mode": "local",
            "base_oid": null,
            "head_oid": null,
            "grounding": "missing_data",
            "changed_paths": [],
            "python_targets": [],
            "protected_proposals": [],
            "profile_proposals": [],
            "grants_protected_gate": false,
            "inventory": [
              {
                "rule_id": "SUP-001",
                "version": 1,
                "status": "active",
                "owner": "aw-swe",
                "superseded_by": null,
                "logical_role": "deterministic",
                "verifier": "check:suppression/bare",
                "language": "python",
                "state": "selected",
                "blocking": true,
                "reasons": ["selected"],
                "locator": "rules/SUP-001.toml"
              },
              {
                "rule_id": "CFG-002",
                "version": 1,
                "status": "active",
                "owner": "aw-swe",
                "superseded_by": null,
                "logical_role": "native",
                "verifier": "check:ruff/pin",
                "language": "python",
                "state": "gap",
                "blocking": true,
                "reasons": ["required binding missing"],
                "locator": "rules/CFG-002.toml",
                "next_step": "Resolve the binding at the approved base"
              }
            ],
            "planned_axes": [],
            "mixed_packages": [],
            "undetermined": [],
            "conflicts": [],
            "rejected_proposals": [],
            "limits": [],
            "suggested_profile": "lightweight",
            "suggested_profile_reason": "no effective catalog; `.swe/config.toml` is absent",
            "default_profile_in_use": "balanced",
            "profile_state": "suggested",
            "profile_declared": null,
            "profile_diagnostic": null
          }
        })
    }

    #[test]
    fn next_step_is_required_and_actionable_for_gap_and_undetermined() {
        assert!(
            validate_v1(&sample().to_string()).is_ok(),
            "{:?}",
            validate_v1(&sample().to_string())
        );

        let mut missing = sample();
        missing["explanation"]["inventory"][1]
            .as_object_mut()
            .expect("row")
            .remove("next_step");
        assert_eq!(
            validate_v1(&missing.to_string()),
            Err(ValidationError::MissingField("next_step"))
        );

        let mut blank = sample();
        blank["explanation"]["inventory"][1]["next_step"] = Value::from("   ");
        assert_eq!(
            validate_v1(&blank.to_string()),
            Err(ValidationError::InvalidValue("next_step"))
        );

        let mut wrong_type = sample();
        wrong_type["explanation"]["inventory"][0]["next_step"] = Value::from(1);
        assert_eq!(
            validate_v1(&wrong_type.to_string()),
            Err(ValidationError::InvalidValue("next_step"))
        );

        let mut undetermined = sample();
        undetermined["explanation"]["inventory"][1]["state"] = Value::from("undetermined");
        undetermined["explanation"]["inventory"][1]
            .as_object_mut()
            .expect("row")
            .remove("next_step");
        assert_eq!(
            validate_v1(&undetermined.to_string()),
            Err(ValidationError::MissingField("next_step"))
        );
    }

    #[test]
    fn additive_profile_fields_accept_valid_and_reject_unknown_values() {
        let mut declared = sample();
        declared["explanation"]["profile_state"] = Value::from("declared");
        declared["explanation"]["profile_declared"] = Value::from("strict");
        assert!(validate_v1(&declared.to_string()).is_ok());

        let mut invalid = sample();
        invalid["explanation"]["profile_state"] = Value::from("invalid");
        invalid["explanation"]["profile_diagnostic"] =
            Value::from("invalid .swe/config.toml at `profile`");
        assert!(validate_v1(&invalid.to_string()).is_ok());

        for (key, value) in [
            ("suggested_profile", Value::from("unknown")),
            ("default_profile_in_use", Value::from("unknown")),
            ("profile_state", Value::from("unknown")),
            ("profile_declared", Value::from("unknown")),
            ("profile_declared", Value::from(7)),
            ("suggested_profile_reason", Value::Null),
            ("profile_diagnostic", Value::from(7)),
        ] {
            let mut bad = sample();
            bad["explanation"][key] = value;
            assert!(
                validate_v1(&bad.to_string()).is_err(),
                "accepted invalid {key}"
            );
        }
    }

    #[test]
    fn binds_only_inventory_row_versions_and_decodes_escaped_keys() {
        let input = r#"{
          "extensions": {"version": 999},
          "explanation": {
            "inventory": [
              {"vers\u0069on": 9007199254740993.0, "extensions": {"version": 777}},
              {"version": 1.0}
            ]
          }
        }"#;
        assert_eq!(
            version_lexemes(input),
            vec![Some("9007199254740993.0"), Some("1.0")]
        );
    }

    #[test]
    fn duplicate_row_version_keys_follow_last_wins_per_row() {
        let input = r#"{
          "explanation": {"inventory": [
            {"version": 1, "vers\u0069on": 3},
            {"version": 2, "version": 9007199254740993.0}
          ]}
        }"#;
        assert_eq!(
            version_lexemes(input),
            vec![Some("3"), Some("9007199254740993.0")]
        );
    }

    #[test]
    fn duplicate_container_keys_follow_last_wins() {
        let input = r#"{
          "explanation": {"inventory": [{"version": 1.5}, {"version": 2.5}]},
          "expl\u0061nation": {
            "inventory": [{"version": 3.5}],
            "inventor\u0079": [{"version": 9007199254740993.0}]
          }
        }"#;
        assert_eq!(version_lexemes(input), vec![Some("9007199254740993.0")]);
    }

    #[test]
    fn non_object_duplicate_containers_do_not_stop_the_scan() {
        let input = r#"{
          "explanation": null,
          "explanation": {"inventory": [null, "stale"]},
          "expl\u0061nation": {
            "inventory": [42],
            "inventor\u0079": [{"version": 9007199254740993.0}]
          }
        }"#;
        assert_eq!(version_lexemes(input), vec![Some("9007199254740993.0")]);
    }
}
