//! Separate versioned report shape for the opt-in local verification state.
//!
//! Reuse/join rows are never written into `aw-swe-plan-actual/1`: a v1
//! consumer that sees `executed` with `status: pass` cannot distinguish a
//! reused observation from a fresh invocation. The opt-in report uses its
//! own schema so old parsers reject it explicitly instead of misreading it,
//! while cold `aw-swe-plan/1` output remains byte-identical.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    ActualActionRow, ActualFinding, BoundaryName, CandidateView, EXECUTION_AUTHORITY,
    ExecutionStatus, PlanView, RunnerIdentity, ValidationError, coverage_label, join_or_none,
    state_label,
};

/// Versioned opt-in report schema emitted only with `--verification-state`.
pub const VERIFICATION_SCHEMA: &str = "aw-swe-plan-verification/1";
pub const VERIFICATION_ACTUAL_SCHEMA: &str = "aw-swe-plan-actual-verification/1";

/// Origin of one action's observed measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegOrigin {
    Ran,
    Reused,
    Joined,
    MissGap,
}

impl LegOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ran => "ran",
            Self::Reused => "reused",
            Self::Joined => "joined",
            Self::MissGap => "miss_gap",
        }
    }
}

/// Caller-chosen local state binding; never carries grant or candidate bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationStateView {
    pub enabled: bool,
    pub state_root: String,
    pub identity_version: u32,
    pub record_schema_version: u32,
}

/// One action's provenance with an explicit origin and original-run link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegProvenanceView {
    pub action_id: String,
    pub tool: String,
    pub origin: LegOrigin,
    pub original_run_ref: Option<String>,
    pub identity_hash: Option<String>,
    pub record_digest: Option<String>,
    pub invoked_processes: u32,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationActualView {
    pub schema: String,
    pub grant_id: String,
    pub status: ExecutionStatus,
    pub boundary: BoundaryName,
    pub base_oid: Option<String>,
    pub head_oid: Option<String>,
    pub authority: String,
    pub runner: RunnerIdentity,
    pub executed: Vec<ActualActionRow>,
    pub findings: Vec<ActualFinding>,
    pub required_incomplete: Vec<String>,
    pub reasons: Vec<String>,
    pub verification_state: VerificationStateView,
    pub provenance: Vec<LegProvenanceView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationReport {
    pub schema: String,
    pub plan_id: String,
    pub boundary: BoundaryName,
    pub candidate: CandidateView,
    pub plan: PlanView,
    pub actual: VerificationActualView,
}

pub fn to_verification_json(report: &VerificationReport) -> Result<String, String> {
    serde_json::to_string(report).map_err(|err| err.to_string())
}

pub fn to_verification_text(report: &VerificationReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "schema: {}", report.schema);
    let _ = writeln!(out, "plan_id: {}", report.plan_id);
    let _ = writeln!(out, "boundary: {}", report.boundary.as_str());
    let _ = writeln!(out, "candidate view: {}", report.candidate.view);
    let _ = writeln!(
        out,
        "candidate base: {}",
        report.candidate.base_oid.as_deref().unwrap_or("none")
    );
    let _ = writeln!(
        out,
        "candidate head: {}",
        report.candidate.head_oid.as_deref().unwrap_or("none")
    );
    let _ = writeln!(out, "required_complete: {}", report.plan.required_complete);
    if report.plan.obligations.is_empty() {
        out.push_str("obligations: none\n");
    } else {
        out.push_str("obligations:\n");
        for row in &report.plan.obligations {
            let _ = writeln!(
                out,
                "  {} {} v{} class={} state={} consumer={} deadline={} source={} reasons={}",
                row.obligation_id,
                row.rule_id,
                row.version,
                match row.class {
                    super::ObligationClass::Required => "required",
                    super::ObligationClass::Advisory => "advisory",
                },
                state_label(row.state),
                row.consumer,
                row.deadline,
                row.source,
                join_or_none(&row.reasons)
            );
        }
    }
    if report.plan.actions.is_empty() {
        out.push_str("actions: none\n");
    } else {
        out.push_str("actions:\n");
        for row in &report.plan.actions {
            let _ = writeln!(
                out,
                "  {} action={} lane={} required={} boundary={} tool={} tool_version={} selection={} stage={} obligations={} targets={} scope={} reason={} prerequisites={}",
                row.action_id,
                row.action.as_str(),
                row.lane.as_str(),
                row.required,
                row.boundary.as_str(),
                row.tool,
                row.tool_version,
                row.selection,
                row.stage,
                join_or_none(&row.obligation_ids),
                join_or_none(&row.targets),
                join_or_none(&row.scope),
                row.reason,
                join_or_none(&row.prerequisites)
            );
        }
    }
    if report.plan.gaps.is_empty() {
        out.push_str("gaps: none\n");
    } else {
        out.push_str("gaps:\n");
        for gap in &report.plan.gaps {
            let _ = writeln!(
                out,
                "  {} scope={} next_step={}",
                gap.reason_code, gap.scope, gap.next_step
            );
        }
    }
    let actual = &report.actual;
    out.push_str("actual:\n");
    let _ = writeln!(out, "  schema: {}", actual.schema);
    let _ = writeln!(out, "  grant_id: {}", actual.grant_id);
    let _ = writeln!(out, "  status: {}", actual.status.as_str());
    let _ = writeln!(out, "  boundary: {}", actual.boundary.as_str());
    let _ = writeln!(
        out,
        "  base: {}",
        actual.base_oid.as_deref().unwrap_or("none")
    );
    let _ = writeln!(
        out,
        "  head: {}",
        actual.head_oid.as_deref().unwrap_or("none")
    );
    let _ = writeln!(out, "  authority: {}", actual.authority);
    let _ = writeln!(
        out,
        "  runner: {} version={} digest={} processes={} materialized={}",
        actual.runner.name,
        actual.runner.version,
        actual.runner.digest.as_deref().unwrap_or("none"),
        actual.runner.process_count,
        actual.runner.materialized_count
    );
    if actual.executed.is_empty() {
        out.push_str("  executed: none\n");
    } else {
        out.push_str("  executed:\n");
        for row in &actual.executed {
            let _ = writeln!(
                out,
                "    {} status={} coverage={} tool={} tool_version={} selection={} stage={} targets={} reason={}",
                row.action_id,
                row.status.as_str(),
                coverage_label(row.coverage),
                row.tool,
                row.tool_version,
                row.selection,
                row.stage,
                join_or_none(&row.targets),
                row.reason
            );
        }
    }
    if actual.findings.is_empty() {
        out.push_str("  findings: none\n");
    } else {
        out.push_str("  findings:\n");
        for finding in &actual.findings {
            let _ = writeln!(
                out,
                "    path={} rule_id={} severity={} reason_code={}",
                finding.path, finding.rule_id, finding.severity, finding.reason_code
            );
        }
    }
    let _ = writeln!(
        out,
        "  required_incomplete: {}",
        join_or_none(&actual.required_incomplete)
    );
    let _ = writeln!(out, "  reasons: {}", join_or_none(&actual.reasons));
    let _ = writeln!(
        out,
        "  verification_state: enabled={} state_root={} identity_version={} record_schema_version={}",
        actual.verification_state.enabled,
        actual.verification_state.state_root,
        actual.verification_state.identity_version,
        actual.verification_state.record_schema_version
    );
    if actual.provenance.is_empty() {
        out.push_str("  provenance: none\n");
    } else {
        out.push_str("  provenance:\n");
        for row in &actual.provenance {
            let _ = writeln!(
                out,
                "    {} origin={} tool={} invoked_processes={} original_run_ref={} identity_hash={} record_digest={} detail={}",
                row.action_id,
                row.origin.as_str(),
                row.tool,
                row.invoked_processes,
                row.original_run_ref.as_deref().unwrap_or("none"),
                row.identity_hash.as_deref().unwrap_or("none"),
                row.record_digest.as_deref().unwrap_or("none"),
                row.detail
            );
        }
    }
    out
}

const ROOT_KEYS: &str = "schema plan_id boundary candidate plan actual";
const ACTUAL_KEYS: &str = "schema grant_id status boundary base_oid head_oid authority runner executed findings \
     required_incomplete reasons verification_state provenance";
const STATE_KEYS: &str = "enabled state_root identity_version record_schema_version";
const PROVENANCE_KEYS: &str =
    "action_id tool origin original_run_ref identity_hash record_digest invoked_processes detail";

fn as_object<'a>(
    value: &'a Value,
    field: &'static str,
) -> Result<&'a serde_json::Map<String, Value>, ValidationError> {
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

fn string_value(
    object: &serde_json::Map<String, Value>,
    key: &'static str,
) -> Result<(), ValidationError> {
    if !object.get(key).is_some_and(Value::is_string) {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn enum_value(
    object: &serde_json::Map<String, Value>,
    key: &'static str,
    allowed: &str,
) -> Result<(), ValidationError> {
    if !object
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|value| allowed.split_whitespace().any(|item| item == value))
    {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn u32_value(
    object: &serde_json::Map<String, Value>,
    key: &'static str,
) -> Result<(), ValidationError> {
    if !object
        .get(key)
        .and_then(Value::as_u64)
        .is_some_and(|value| value <= u32::MAX as u64)
    {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn nullable_full_oid(
    object: &serde_json::Map<String, Value>,
    key: &'static str,
) -> Result<(), ValidationError> {
    if object[key].is_null() {
        return Ok(());
    }
    object[key]
        .as_str()
        .filter(|text| {
            (text.len() == 40 || text.len() == 64)
                && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
        .map(|_| ())
        .ok_or(ValidationError::InvalidValue(key))
}

fn string_list(
    object: &serde_json::Map<String, Value>,
    key: &'static str,
) -> Result<(), ValidationError> {
    if !as_array(&object[key], key)?.iter().all(Value::is_string) {
        return Err(ValidationError::InvalidValue(key));
    }
    Ok(())
}

fn check_schema(value: &Value, exact: &str) -> Result<(), ValidationError> {
    if value.as_str() != Some(exact) {
        return Err(ValidationError::UnsupportedSchema(value.to_string()));
    }
    Ok(())
}

fn check_exact_keys(
    object: &serde_json::Map<String, Value>,
    allowed: &'static str,
    required: &'static str,
) -> Result<(), ValidationError> {
    for key in required.split_whitespace() {
        if !object.contains_key(key) {
            return Err(ValidationError::MissingField(key));
        }
    }
    for key in object.keys() {
        if !allowed.split_whitespace().any(|k| k == key) {
            return Err(ValidationError::UnknownField(key.clone()));
        }
    }
    Ok(())
}

/// Strictly validate one opt-in `aw-swe-plan-verification/1` report.
pub fn validate_verification_v1(text: &str) -> Result<VerificationReport, ValidationError> {
    let value: Value =
        serde_json::from_str(text).map_err(|_| ValidationError::InvalidValue("json"))?;
    let object = as_object(&value, "root")?;
    check_schema(
        object
            .get("schema")
            .ok_or(ValidationError::MissingField("schema"))?,
        VERIFICATION_SCHEMA,
    )?;
    check_exact_keys(
        object,
        ROOT_KEYS,
        "schema plan_id boundary candidate plan actual",
    )?;
    string_value(object, "plan_id")?;
    enum_value(object, "boundary", "read_only trigger deadline handoff")?;
    let actual = as_object(&object["actual"], "actual")?;
    check_schema(
        actual
            .get("schema")
            .ok_or(ValidationError::MissingField("schema"))?,
        VERIFICATION_ACTUAL_SCHEMA,
    )?;
    check_exact_keys(actual, ACTUAL_KEYS, ACTUAL_KEYS)?;
    string_value(actual, "grant_id")?;
    enum_value(actual, "status", "pass blocked incomplete")?;
    enum_value(actual, "boundary", "read_only trigger deadline handoff")?;
    if actual["boundary"] != object["boundary"] {
        return Err(ValidationError::InvalidValue("boundary"));
    }
    nullable_full_oid(actual, "base_oid")?;
    nullable_full_oid(actual, "head_oid")?;
    if actual["authority"] != EXECUTION_AUTHORITY {
        return Err(ValidationError::InvalidValue("authority"));
    }
    let runner = as_object(&actual["runner"], "runner")?;
    string_value(runner, "name")?;
    string_value(runner, "version")?;
    u32_value(runner, "process_count")?;
    u32_value(runner, "materialized_count")?;
    for row in as_array(&actual["executed"], "executed")? {
        let row = as_object(row, "executed")?;
        check_exact_keys(
            row,
            "action_id status coverage tool tool_version selection stage targets reason",
            "action_id status coverage tool tool_version selection stage targets reason",
        )?;
        string_value(row, "action_id")?;
        enum_value(row, "status", "pass blocked incomplete")?;
        enum_value(row, "coverage", "discharged not_discharged")?;
        string_list(row, "targets")?;
    }
    let state = as_object(&actual["verification_state"], "verification_state")?;
    check_exact_keys(state, STATE_KEYS, STATE_KEYS)?;
    if !state["enabled"].as_bool().unwrap_or(false) || !state["state_root"].is_string() {
        return Err(ValidationError::InvalidValue("verification_state"));
    }
    u32_value(state, "identity_version")?;
    u32_value(state, "record_schema_version")?;
    for row in as_array(&actual["provenance"], "provenance")? {
        let row = as_object(row, "provenance")?;
        check_exact_keys(row, PROVENANCE_KEYS, PROVENANCE_KEYS)?;
        string_value(row, "action_id")?;
        string_value(row, "tool")?;
        string_value(row, "detail")?;
        enum_value(row, "origin", "ran reused joined miss_gap")?;
        u32_value(row, "invoked_processes")?;
    }
    string_list(actual, "required_incomplete")?;
    string_list(actual, "reasons")?;
    let report: VerificationReport =
        serde_json::from_value(value).map_err(|_| ValidationError::InvalidValue("report"))?;
    if report.schema != VERIFICATION_SCHEMA
        || report.actual.schema != VERIFICATION_ACTUAL_SCHEMA
        || report.actual.boundary != report.boundary
    {
        return Err(ValidationError::InvalidValue("schema"));
    }
    Ok(report)
}

/// Construct a miss-gap verification report when execution never started.
pub fn miss_gap_report(
    report: &super::PlanReport,
    cold: &super::ActualView,
    state: VerificationStateView,
) -> VerificationReport {
    VerificationReport {
        schema: VERIFICATION_SCHEMA.to_string(),
        plan_id: report.plan_id.clone(),
        boundary: report.boundary,
        candidate: report.candidate.clone(),
        plan: report.plan.clone(),
        actual: VerificationActualView {
            schema: VERIFICATION_ACTUAL_SCHEMA.to_string(),
            grant_id: cold.grant_id.clone(),
            status: cold.status,
            boundary: cold.boundary,
            base_oid: cold.base_oid.clone(),
            head_oid: cold.head_oid.clone(),
            authority: cold.authority.clone(),
            runner: cold.runner.clone(),
            executed: cold.executed.clone(),
            findings: cold.findings.clone(),
            required_incomplete: cold.required_incomplete.clone(),
            reasons: cold.reasons.clone(),
            verification_state: state,
            provenance: report
                .plan
                .actions
                .iter()
                .filter(|row| row.required && row.action == super::ActionKind::Run)
                .map(|row| LegProvenanceView {
                    action_id: row.action_id.clone(),
                    tool: row.tool.clone(),
                    origin: LegOrigin::MissGap,
                    original_run_ref: None,
                    identity_hash: None,
                    record_digest: None,
                    invoked_processes: 0,
                    detail: "execution_not_attempted".to_string(),
                })
                .collect(),
        },
    }
}
