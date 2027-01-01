//! Caller-owned runner spec and execution-shadow result protocol.
//!
//! The spec lives outside the candidate head; the `--execute` flag only
//! requests execution and never grants it. Every error returned here is
//! a fixed, filtered reason code: raw spec or runner text is never
//! reflected into CLI diagnostics or report fields.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    ACTUAL_SCHEMA, ActionKind, ActualActionRow, ActualFinding, BoundaryName, CoverageState,
    ExecutionStatus, PlanReport, RUNNER_SCHEMA,
};

/// Exact stdin envelope handed to the caller-bound runner. The runner
/// must echo `grant_id`, permissions, and runner identity in its result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRunEnvelope {
    pub schema: &'static str,
    pub grant_id: String,
    pub permissions: RunnerPermissions,
    pub runner_version: String,
    pub runner_digest: Option<String>,
    pub plan: PlanReport,
}

pub const RUN_ENVELOPE_SCHEMA: &str = "aw-swe-plan-run/1";

/// Caller-owned runner grant. The executable, scratch, and argv are
/// explicit absolute or fixed values, never candidate PATH or cwd.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerSpec {
    pub schema: String,
    pub boundary: BoundaryName,
    pub base: String,
    pub head: String,
    pub runner: RunnerCommand,
    pub permissions: RunnerPermissions,
    #[serde(default)]
    pub scopes: Vec<CallerVerifierScope>,
    #[serde(default)]
    pub batch: Option<CallerBatch>,
    #[serde(default)]
    pub scratch: Option<String>,
    #[serde(default)]
    pub external: Option<CallerExternalGrant>,
}

/// Caller-owned trusted external contract and permitted invocation list,
/// both bound outside the candidate head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallerExternalGrant {
    pub contracts: Vec<CallerExternalContract>,
    pub permitted: Vec<CallerPermittedExternal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallerExternalContract {
    pub name: String,
    pub kind: String,
    pub revision: String,
    pub digest: String,
    pub contract_path: String,
    pub argv: Vec<String>,
    pub applies: Vec<String>,
    pub declared_rules: Vec<String>,
    pub delegate: String,
    pub timeout_millis: u64,
    pub output_cap_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallerPermittedExternal {
    pub name: String,
    pub kind: String,
    pub executable: String,
    pub digest: String,
    pub executable_digest: String,
    pub base_oid: String,
}

/// Caller-supplied dirty-path batch for a handoff boundary. Never inferred
/// from the candidate head or from an absent snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallerBatch {
    pub dirty_paths: Vec<String>,
}

/// Caller-owned verifier scope and exact target set for one rule, supplied
/// outside the candidate head. Never derived from H proposals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallerVerifierScope {
    pub rule_id: String,
    #[serde(default)]
    pub obligation_index: Option<usize>,
    pub verifier: String,
    pub tool_version: String,
    pub granularity: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default)]
    pub narrowing_proof: String,
    #[serde(default)]
    pub consumer_coverage_proof: String,
    #[serde(default)]
    pub widening: String,
    #[serde(default)]
    pub targets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerCommand {
    pub executable: String,
    #[serde(default)]
    pub argv: Vec<String>,
    pub version: String,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerPermissions {
    pub native: bool,
    pub external: bool,
    pub model: bool,
}

/// Result emitted on stdout by the caller-bound runner.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActualResult {
    pub schema: String,
    pub grant_id: String,
    pub permissions: RunnerPermissions,
    pub runner_version: String,
    pub runner_digest: Option<String>,
    pub status: ExecutionStatus,
    pub boundary: BoundaryName,
    pub base_oid: String,
    pub head_oid: String,
    pub executed: Vec<ActualActionRow>,
    pub findings: Vec<ActualFinding>,
    pub required_incomplete: Vec<String>,
    #[serde(default)]
    pub reasons: Vec<String>,
    pub process_count: u32,
    pub materialized_count: u32,
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64)
        && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn check_exact_schema(value: &Value, prefix: &str, exact: &str) -> Result<(), &'static str> {
    let text = value.as_str().ok_or("malformed_schema_version")?;
    let Some(major) = text.strip_prefix(prefix) else {
        return Err("malformed_schema_version");
    };
    if major.is_empty() || !major.bytes().all(|b| b.is_ascii_digit()) {
        return Err("malformed_schema_version");
    }
    if major != "1" {
        return Err("unsupported_schema_major");
    }
    if text != exact {
        return Err("malformed_schema_version");
    }
    Ok(())
}

/// Validate a caller-supplied runner spec against the bound B/H pair
/// and boundary. Only fixed reason codes are returned.
pub fn validate_runner_spec(
    text: &str,
    expected_boundary: BoundaryName,
    expected_base: &str,
    expected_head: &str,
) -> Result<RunnerSpec, &'static str> {
    let value: Value = serde_json::from_str(text).map_err(|_| "malformed_runner_spec")?;
    let object = value.as_object().ok_or("malformed_runner_spec")?;
    check_exact_schema(
        object.get("schema").ok_or("malformed_schema_version")?,
        "aw-swe-plan-runner/",
        RUNNER_SCHEMA,
    )?;
    let spec: RunnerSpec = serde_json::from_value(value).map_err(|_| "malformed_runner_spec")?;
    if spec.boundary != expected_boundary
        || spec.base != expected_base
        || spec.head != expected_head
    {
        return Err("runner_binding_mismatch");
    }
    if !is_full_oid(&spec.base) || !is_full_oid(&spec.head) {
        return Err("malformed_oid");
    }
    if !std::path::Path::new(&spec.runner.executable).is_absolute()
        || spec.runner.executable.trim().is_empty()
        || spec.runner.version.trim().is_empty()
    {
        return Err("unbound_runner_executable");
    }
    if spec
        .runner
        .digest
        .as_deref()
        .is_some_and(|digest| !is_digest(digest))
    {
        return Err("malformed_runner_digest");
    }
    if spec
        .scratch
        .as_deref()
        .is_some_and(|scratch| !std::path::Path::new(scratch).is_absolute())
    {
        return Err("unbound_runner_scratch");
    }
    if spec.permissions.model {
        return Err("model_execution_not_permitted");
    }
    if !spec.permissions.native && !spec.permissions.external {
        return Err("no_execution_permission");
    }
    if let Some(batch) = &spec.batch
        && (batch.dirty_paths.len() > 256
            || !batch.dirty_paths.iter().all(|path| is_safe_target(path)))
    {
        return Err("malformed_caller_batch");
    }
    if let Some(external) = &spec.external {
        if !spec.permissions.external {
            return Err("no_execution_permission");
        }
        if external.contracts.is_empty()
            || external.contracts.len() > 8
            || external.permitted.is_empty()
            || external.permitted.len() > 8
        {
            return Err("malformed_external_grant");
        }
        for contract in &external.contracts {
            if !safe_token(&contract.name)
                || !matches!(contract.kind.as_str(), "plugin" | "declared_gate")
                || contract.revision != expected_base
                || !is_digest(&contract.digest)
                || !std::path::Path::new(&contract.contract_path).is_absolute()
                || contract.contract_path.len() > 1024
                || contract.argv.is_empty()
                || contract.argv.len() > 32
                || contract.argv.iter().any(|arg| {
                    arg.is_empty() || arg.len() > 512 || arg.chars().any(char::is_control)
                })
                || contract.applies.len() > 64
                || !contract.applies.iter().all(|path| is_safe_target(path))
                || contract.declared_rules.len() > 16
                || !contract.declared_rules.iter().all(|rule| safe_token(rule))
                || contract.delegate != "host_bound_trusted"
                || contract.timeout_millis == 0
                || contract.timeout_millis > 600_000
                || !(1024..=10_485_760).contains(&contract.output_cap_bytes)
            {
                return Err("malformed_external_grant");
            }
        }
        for permitted in &external.permitted {
            if !std::path::Path::new(&permitted.executable).is_absolute()
                || permitted.executable.len() > 1024
                || !is_digest(&permitted.digest)
                || !is_digest(&permitted.executable_digest)
                || permitted.base_oid != expected_base
                || !external.contracts.iter().any(|contract| {
                    contract.name == permitted.name
                        && contract.kind == permitted.kind
                        && contract.digest == permitted.digest
                })
            {
                return Err("malformed_external_grant");
            }
        }
    }
    for scope in &spec.scopes {
        if (scope.rule_id.is_empty() && scope.obligation_index.is_none())
            || scope.rule_id.len() > 64
            || scope.obligation_index.is_some_and(|index| index >= 4096)
            || scope.verifier.is_empty()
            || scope.verifier.len() > 64
            || scope.tool_version.is_empty()
            || scope.tool_version.len() > 32
            || !scope
                .tool_version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
            || !matches!(
                scope.granularity.as_str(),
                "changed_lines"
                    | "file_local"
                    | "dependency_closure"
                    | "type_root"
                    | "whole_tree"
                    | "stage"
                    | "history"
                    | "candidate_review"
            )
            || !matches!(
                scope.narrowing_proof.as_str(),
                "unproven" | "verifier_contract"
            )
            || !matches!(
                scope.consumer_coverage_proof.as_str(),
                "unproven" | "complete_for_declared_roots"
            )
            || !matches!(
                scope.widening.as_str(),
                "none" | "declared_root" | "whole_tree"
            )
            || scope.targets.len() > 64
            || !scope.targets.iter().all(|target| is_safe_target(target))
            || !scope.roots.iter().all(|root| is_safe_target(root))
        {
            return Err("malformed_verifier_scope");
        }
    }
    Ok(spec)
}

fn safe_token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_safe_target(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 160
        && !text.starts_with('/')
        && !text.contains('\\')
        && !text.contains("..")
        && !text.contains(':')
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'))
}

/// Validate a runner's actual-result JSON on the exact B/H boundary.
/// Only fixed reason codes are returned.
#[allow(clippy::too_many_arguments)]
pub fn validate_actual_result(
    text: &str,
    expected_boundary: BoundaryName,
    expected_base: &str,
    expected_head: &str,
    expected_grant_id: &str,
    expected_permissions: &RunnerPermissions,
    expected_runner_version: &str,
    expected_runner_digest: Option<&str>,
) -> Result<ActualResult, &'static str> {
    let value: Value = serde_json::from_str(text).map_err(|_| "malformed_actual_result")?;
    let object = value.as_object().ok_or("malformed_actual_result")?;
    check_exact_schema(
        object.get("schema").ok_or("malformed_schema_version")?,
        "aw-swe-plan-actual/",
        ACTUAL_SCHEMA,
    )?;
    let result: ActualResult =
        serde_json::from_value(value).map_err(|_| "malformed_actual_result")?;
    if result.boundary != expected_boundary
        || result.base_oid != expected_base
        || result.head_oid != expected_head
    {
        return Err("runner_binding_mismatch");
    }
    if result.grant_id != expected_grant_id
        || &result.permissions != expected_permissions
        || result.runner_version != expected_runner_version
        || result.runner_digest.as_deref() != expected_runner_digest
    {
        return Err("grant_identity_mismatch");
    }
    let mut ids = std::collections::BTreeSet::new();
    for row in &result.executed {
        if row.action_id.trim().is_empty() || !ids.insert(row.action_id.as_str()) {
            return Err("malformed_actual_action");
        }
        if result.status == ExecutionStatus::Pass
            && (row.status != ExecutionStatus::Pass || row.coverage != CoverageState::Discharged)
        {
            return Err("malformed_actual_status");
        }
    }
    if result.status == ExecutionStatus::Pass
        && (!result.required_incomplete.is_empty() || !result.findings.is_empty())
    {
        return Err("malformed_actual_status");
    }
    Ok(result)
}

/// Whether a runner-reported action matches a planned action.
pub fn action_matches(planned: ActionKind, reported: &ActualActionRow) -> bool {
    match planned {
        ActionKind::Run | ActionKind::Skip | ActionKind::Defer => !reported.tool.is_empty(),
        ActionKind::ReportGap | ActionKind::Guide | ActionKind::RequestReview => {
            reported.coverage == CoverageState::NotDischarged
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runner_spec_rejects_unknown_major_and_model_permission() {
        let base = "a".repeat(40);
        let head = "b".repeat(40);
        let mut spec = RunnerSpec {
            external: None,
            schema: RUNNER_SCHEMA.to_string(),
            boundary: BoundaryName::Handoff,
            base: base.clone(),
            head: head.clone(),
            runner: RunnerCommand {
                executable: "C:\\runner\\run.exe".to_string(),
                argv: Vec::new(),
                version: "1.0.0".to_string(),
                digest: None,
            },
            permissions: RunnerPermissions {
                native: true,
                external: false,
                model: false,
            },
            scopes: Vec::new(),
            batch: None,
            scratch: None,
        };
        let mut text = serde_json::to_string(&spec).expect("serialize");
        assert!(validate_runner_spec(&text, BoundaryName::Handoff, &base, &head).is_ok());

        spec.schema = "aw-swe-plan-runner/2".to_string();
        text = serde_json::to_string(&spec).expect("serialize");
        assert_eq!(
            validate_runner_spec(&text, BoundaryName::Handoff, &base, &head),
            Err("unsupported_schema_major")
        );

        spec.schema = RUNNER_SCHEMA.to_string();
        spec.permissions.model = true;
        text = serde_json::to_string(&spec).expect("serialize");
        assert_eq!(
            validate_runner_spec(&text, BoundaryName::Handoff, &base, &head),
            Err("model_execution_not_permitted")
        );
    }
}
