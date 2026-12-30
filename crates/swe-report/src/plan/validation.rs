//! Strict structural and version validation of one `aw-swe-plan/1` report.

use std::fmt;

use serde_json::Value;

use super::{ACTUAL_SCHEMA, EXECUTION_AUTHORITY, PlanReport, SCHEMA};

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
            Self::UnknownMajor(value) => write!(f, "unknown major version: {value}"),
            Self::UnsupportedSchema(value) => write!(f, "unsupported schema identifier: {value}"),
            Self::MissingField(field) => write!(f, "missing required field `{field}`"),
            Self::UnknownField(field) => write!(f, "unknown field `{field}`"),
            Self::InvalidValue(field) => write!(f, "invalid value for `{field}`"),
        }
    }
}

impl std::error::Error for ValidationError {}

const ROOT_KEYS: &str = "schema plan_id boundary candidate plan actual extensions";
const ROOT_REQUIRED: &str = "schema plan_id boundary candidate plan";
const CANDIDATE_KEYS: &str = "view base_oid head_oid";
const CANDIDATE_REQUIRED: &str = "view base_oid head_oid";
const OBLIGATION_KEYS: &str =
    "obligation_id rule_id version source class consumer deadline state reasons";
const OBLIGATION_REQUIRED: &str = OBLIGATION_KEYS;
const ACTION_KEYS: &str = "action_id obligation_ids action lane required boundary tool tool_version selection stage \
     targets scope reason prerequisites";
const ACTION_REQUIRED: &str = ACTION_KEYS;
const GAP_KEYS: &str = "reason_code scope next_step";
const GAP_REQUIRED: &str = GAP_KEYS;
const PLAN_KEYS: &str = "obligations actions gaps required_complete";
const PLAN_REQUIRED: &str = PLAN_KEYS;
const ACTUAL_KEYS: &str = "schema grant_id status boundary base_oid head_oid authority runner executed findings \
     required_incomplete reasons";
const ACTUAL_REQUIRED: &str = ACTUAL_KEYS;
const RUNNER_KEYS: &str = "name version digest process_count materialized_count";
const RUNNER_REQUIRED: &str = RUNNER_KEYS;
const EXECUTED_KEYS: &str =
    "action_id status coverage tool tool_version selection stage targets reason";
const EXECUTED_REQUIRED: &str = EXECUTED_KEYS;
const FINDING_KEYS: &str = "rule_id severity path reason_code";
const FINDING_REQUIRED: &str = FINDING_KEYS;

const BOUNDARIES: &str = "read_only trigger deadline handoff";
const ACTIONS: &str = "run skip defer report_gap guide request_review";
const LANES: &str = "internal native external delegated unadapted";
const CLASSES: &str = "required advisory";
const STATES: &str = "selected skipped_not_applicable gap undetermined";
const COVERAGES: &str = "discharged not_discharged";
const STATUSES: &str = "pass blocked incomplete";
const VIEWS: &str = "local base_head";

type JsonObject = serde_json::Map<String, Value>;

fn exact_keys(
    object: &JsonObject,
    allowed: &'static str,
    required: &'static str,
) -> Result<(), ValidationError> {
    for key in required.split_whitespace() {
        if !object.contains_key(key) {
            return Err(ValidationError::MissingField(key));
        }
    }
    for key in object.keys() {
        if !allowed.split_whitespace().any(|item| item == key) {
            return Err(ValidationError::UnknownField(key.clone()));
        }
    }
    Ok(())
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64)
        && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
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

fn as_object<'a>(value: &'a Value, field: &'static str) -> Result<&'a JsonObject, ValidationError> {
    value
        .as_object()
        .ok_or(ValidationError::InvalidValue(field))
}

fn as_array<'a>(value: &'a Value, field: &'static str) -> Result<&'a [Value], ValidationError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or(ValidationError::InvalidValue(field))
}

fn string_value(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    if !object.get(key).is_some_and(Value::is_string) {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn nonempty_string(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    if !object
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
    {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn string_list(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    as_array(
        object.get(key).ok_or(ValidationError::MissingField(key))?,
        key,
    )?
    .iter()
    .all(Value::is_string)
    .then_some(())
    .ok_or(ValidationError::InvalidValue(key))
}

fn nullable_full_oid(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    let value = object.get(key).ok_or(ValidationError::MissingField(key))?;
    if value.is_null() {
        return Ok(());
    }
    if value.as_str().is_some_and(is_full_oid) {
        return Ok(());
    }
    Err(ValidationError::InvalidValue(key))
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
    if allowed.split_whitespace().any(|item| item == value) {
        Ok(())
    } else {
        Err(ValidationError::InvalidValue(key))
    }
}

fn bool_value(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    if !object.get(key).and_then(Value::as_bool).is_some() {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn u32_value(object: &JsonObject, key: &'static str) -> Result<(), ValidationError> {
    if !object
        .get(key)
        .and_then(Value::as_u64)
        .is_some_and(|v| v <= u32::MAX as u64)
    {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn check_schema_major(value: &Value, prefix: &str, exact: &str) -> Result<(), ValidationError> {
    let text = value
        .as_str()
        .ok_or(ValidationError::InvalidValue("schema"))?;
    let Some(major) = text.strip_prefix(prefix) else {
        return Err(ValidationError::UnsupportedSchema(text.to_string()));
    };
    if major.is_empty() || !major.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ValidationError::UnsupportedSchema(text.to_string()));
    }
    if major != "1" {
        return Err(ValidationError::UnknownMajor(major.to_string()));
    }
    if text != exact {
        return Err(ValidationError::UnsupportedSchema(text.to_string()));
    }
    Ok(())
}

fn validate_extensions(object: &JsonObject) -> Result<(), ValidationError> {
    let Some(extensions) = object.get("extensions") else {
        return Ok(());
    };
    let map = as_object(extensions, "extensions")?;
    if map.len() > 16 {
        return Err(ValidationError::InvalidValue("extensions"));
    }
    for key in map.keys() {
        if !is_extension_key(key) {
            return Err(ValidationError::UnknownField(key.clone()));
        }
    }
    Ok(())
}

fn validate_candidate(value: &Value) -> Result<(), ValidationError> {
    let object = as_object(value, "candidate")?;
    exact_keys(object, CANDIDATE_KEYS, CANDIDATE_REQUIRED)?;
    enum_value(object, "view", VIEWS)?;
    nullable_full_oid(object, "base_oid")?;
    nullable_full_oid(object, "head_oid")?;
    if object["view"] == "base_head"
        && (object["base_oid"].is_null() || object["head_oid"].is_null())
    {
        return Err(ValidationError::InvalidValue("candidate"));
    }
    Ok(())
}

fn validate_plan(value: &Value) -> Result<(), ValidationError> {
    let object = as_object(value, "plan")?;
    exact_keys(object, PLAN_KEYS, PLAN_REQUIRED)?;
    bool_value(object, "required_complete")?;

    for row in as_array(&object["obligations"], "obligations")? {
        let row = as_object(row, "obligations")?;
        exact_keys(row, OBLIGATION_KEYS, OBLIGATION_REQUIRED)?;
        nonempty_string(row, "obligation_id")?;
        nonempty_string(row, "rule_id")?;
        if !row["version"].as_u64().is_some() {
            return Err(ValidationError::InvalidValue("version"));
        }
        string_value(row, "source")?;
        enum_value(row, "class", CLASSES)?;
        string_value(row, "consumer")?;
        string_value(row, "deadline")?;
        enum_value(row, "state", STATES)?;
        string_list(row, "reasons")?;
    }

    for row in as_array(&object["actions"], "actions")? {
        let row = as_object(row, "actions")?;
        exact_keys(row, ACTION_KEYS, ACTION_REQUIRED)?;
        nonempty_string(row, "action_id")?;
        string_list(row, "obligation_ids")?;
        enum_value(row, "action", ACTIONS)?;
        enum_value(row, "lane", LANES)?;
        bool_value(row, "required")?;
        enum_value(row, "boundary", BOUNDARIES)?;
        string_value(row, "tool")?;
        string_value(row, "tool_version")?;
        string_value(row, "selection")?;
        string_value(row, "stage")?;
        string_list(row, "targets")?;
        string_list(row, "scope")?;
        string_value(row, "reason")?;
        string_list(row, "prerequisites")?;
    }

    for row in as_array(&object["gaps"], "gaps")? {
        let row = as_object(row, "gaps")?;
        exact_keys(row, GAP_KEYS, GAP_REQUIRED)?;
        nonempty_string(row, "reason_code")?;
        string_value(row, "scope")?;
        string_value(row, "next_step")?;
    }
    Ok(())
}

fn validate_actual(value: &Value, boundary: &str) -> Result<(), ValidationError> {
    let object = as_object(value, "actual")?;
    let schema = object
        .get("schema")
        .ok_or(ValidationError::MissingField("schema"))?;
    check_schema_major(schema, "aw-swe-plan-actual/", ACTUAL_SCHEMA)?;
    exact_keys(object, ACTUAL_KEYS, ACTUAL_REQUIRED)?;
    nonempty_string(object, "grant_id")?;
    enum_value(object, "status", STATUSES)?;
    enum_value(object, "boundary", BOUNDARIES)?;
    if object["boundary"] != boundary {
        return Err(ValidationError::InvalidValue("boundary"));
    }
    nullable_full_oid(object, "base_oid")?;
    nullable_full_oid(object, "head_oid")?;
    if object["authority"] != EXECUTION_AUTHORITY {
        return Err(ValidationError::InvalidValue("authority"));
    }

    let runner = as_object(&object["runner"], "runner")?;
    exact_keys(runner, RUNNER_KEYS, RUNNER_REQUIRED)?;
    string_value(runner, "name")?;
    nonempty_string(runner, "version")?;
    if !runner["digest"].is_null() {
        if !runner["digest"].as_str().is_some_and(|d| {
            d.len() == 64 && d.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }) {
            return Err(ValidationError::InvalidValue("digest"));
        }
    }
    u32_value(runner, "process_count")?;
    u32_value(runner, "materialized_count")?;

    let mut executed_ids = std::collections::BTreeSet::new();
    for row in as_array(&object["executed"], "executed")? {
        let row = as_object(row, "executed")?;
        exact_keys(row, EXECUTED_KEYS, EXECUTED_REQUIRED)?;
        nonempty_string(row, "action_id")?;
        enum_value(row, "status", STATUSES)?;
        enum_value(row, "coverage", COVERAGES)?;
        string_value(row, "tool")?;
        string_value(row, "tool_version")?;
        string_value(row, "selection")?;
        string_value(row, "stage")?;
        string_list(row, "targets")?;
        string_value(row, "reason")?;
        if !executed_ids.insert(row["action_id"].as_str().unwrap_or_default()) {
            return Err(ValidationError::InvalidValue("action_id"));
        }
        if object["status"] == "pass"
            && (row["status"] != "pass" || row["coverage"] != "discharged")
        {
            return Err(ValidationError::InvalidValue("status"));
        }
    }

    for row in as_array(&object["findings"], "findings")? {
        let row = as_object(row, "findings")?;
        exact_keys(row, FINDING_KEYS, FINDING_REQUIRED)?;
        string_value(row, "rule_id")?;
        string_value(row, "severity")?;
        string_value(row, "path")?;
        string_value(row, "reason_code")?;
    }
    string_list(object, "required_incomplete")?;
    string_list(object, "reasons")?;
    if object["status"] == "pass"
        && (!as_array(&object["required_incomplete"], "required_incomplete")?.is_empty()
            || !as_array(&object["findings"], "findings")?.is_empty())
    {
        return Err(ValidationError::InvalidValue("status"));
    }
    Ok(())
}

/// Validate a raw JSON report against the `aw-swe-plan/1` contract.
/// An unrecognized major version is rejected before any field is read.
pub fn validate_v1(text: &str) -> Result<PlanReport, ValidationError> {
    let value: Value =
        serde_json::from_str(text).map_err(|_| ValidationError::InvalidValue("json"))?;
    let object = as_object(&value, "root")?;
    let schema = object
        .get("schema")
        .ok_or(ValidationError::MissingField("schema"))?;
    check_schema_major(schema, "aw-swe-plan/", SCHEMA)?;
    exact_keys(object, ROOT_KEYS, ROOT_REQUIRED)?;
    validate_extensions(object)?;
    nonempty_string(object, "plan_id")?;
    enum_value(object, "boundary", BOUNDARIES)?;
    validate_candidate(&object["candidate"])?;
    validate_plan(&object["plan"])?;
    if let Some(actual) = object.get("actual") {
        validate_actual(actual, object["boundary"].as_str().unwrap_or_default())?;
    }
    serde_json::from_value(value).map_err(|_| ValidationError::InvalidValue("report"))
}
