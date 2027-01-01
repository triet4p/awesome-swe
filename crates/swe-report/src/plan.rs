//! Versioned shadow-plan report formatting and validation.
//!
//! A plan report carries the pre-run obligation/action plan and, only
//! when the caller opted into `--execute`, an execution shadow. The two
//! are separate: forming or reading a plan never claims a code pass,
//! and an execution pass on the exact boundary is never a review,
//! integration, or merge approval. Formatting only — the caller supplies
//! states, actions, and actual observations; this module never runs a
//! verifier, tool, plugin, or model.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod protocol;
mod validation;
mod verification;

pub use protocol::{
    ActualResult, CallerVerifierScope, PlanRunEnvelope, RUN_ENVELOPE_SCHEMA, RunnerSpec,
    action_matches, validate_actual_result, validate_runner_spec,
};
pub use validation::{ValidationError, validate_v1};
pub use verification::{
    LegOrigin, LegProvenanceView, VERIFICATION_ACTUAL_SCHEMA, VERIFICATION_SCHEMA,
    VerificationActualView, VerificationReport, VerificationStateView, miss_gap_report,
    to_verification_json, to_verification_text, validate_verification_v1,
};

/// Exact plan schema identifier and its major version (1).
pub const SCHEMA: &str = "aw-swe-plan/1";

/// Exact execution-shadow section schema identifier.
pub const ACTUAL_SCHEMA: &str = "aw-swe-plan-actual/1";

/// Exact caller-owned runner-spec schema identifier.
pub const RUNNER_SCHEMA: &str = "aw-swe-plan-runner/1";

/// Execution shadow authority: never review, integration, or merge authority.
pub const EXECUTION_AUTHORITY: &str = "execution_shadow_only";

/// Caller-owned boundary at which obligations are evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryName {
    ReadOnly,
    Trigger,
    Deadline,
    Handoff,
}

impl BoundaryName {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "read_only" => Some(Self::ReadOnly),
            "trigger" => Some(Self::Trigger),
            "deadline" => Some(Self::Deadline),
            "handoff" => Some(Self::Handoff),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Trigger => "trigger",
            Self::Deadline => "deadline",
            Self::Handoff => "handoff",
        }
    }
}

/// Closed action vocabulary from the decision contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Run,
    Skip,
    Defer,
    ReportGap,
    Guide,
    RequestReview,
}

impl ActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Skip => "skip",
            Self::Defer => "defer",
            Self::ReportGap => "report_gap",
            Self::Guide => "guide",
            Self::RequestReview => "request_review",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObligationClass {
    Required,
    Advisory,
}

/// Execution lane required by one planned action. `unadapted` required
/// lanes stay a gap and can never be reported as discharged coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionLane {
    Internal,
    Native,
    External,
    Delegated,
    Unadapted,
}

impl ActionLane {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::Native => "native",
            Self::External => "external",
            Self::Delegated => "delegated",
            Self::Unadapted => "unadapted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObligationState {
    Selected,
    SkippedNotApplicable,
    Gap,
    Undetermined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageState {
    Discharged,
    NotDischarged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    Pass,
    Blocked,
    Incomplete,
}

impl ExecutionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Blocked => "blocked",
            Self::Incomplete => "incomplete",
        }
    }
}

/// Exact bound candidate identities. No absolute paths or content appear.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateView {
    pub view: String,
    pub base_oid: Option<String>,
    pub head_oid: Option<String>,
}

/// One pre-execution obligation with provenance and applicability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObligationRow {
    pub obligation_id: String,
    pub rule_id: String,
    pub version: u64,
    pub source: String,
    pub class: ObligationClass,
    pub consumer: String,
    pub deadline: String,
    pub state: ObligationState,
    pub reasons: Vec<String>,
}

/// One scheduled action with its reason, scope, prerequisites, and boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionRow {
    pub action_id: String,
    pub obligation_ids: Vec<String>,
    pub action: ActionKind,
    pub lane: ActionLane,
    pub required: bool,
    pub boundary: BoundaryName,
    pub tool: String,
    pub tool_version: String,
    pub selection: String,
    pub stage: String,
    pub targets: Vec<String>,
    pub scope: Vec<String>,
    pub reason: String,
    pub prerequisites: Vec<String>,
}

/// One unresolved fact or authority gap with an actionable next step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GapRow {
    pub reason_code: String,
    pub scope: String,
    pub next_step: String,
}

/// Complete pre-run plan. Never a run, verdict, or approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanView {
    pub obligations: Vec<ObligationRow>,
    pub actions: Vec<ActionRow>,
    pub gaps: Vec<GapRow>,
    pub required_complete: bool,
}

/// Filtered identity of the caller-bound runner process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerIdentity {
    pub name: String,
    pub version: String,
    pub digest: Option<String>,
    pub process_count: u32,
    pub materialized_count: u32,
}

/// One observed action in the caller-bound execution shadow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActualActionRow {
    pub action_id: String,
    pub status: ExecutionStatus,
    pub coverage: CoverageState,
    pub tool: String,
    pub tool_version: String,
    pub selection: String,
    pub stage: String,
    pub targets: Vec<String>,
    pub reason: String,
}

/// One filtered finding from the execution shadow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActualFinding {
    pub rule_id: String,
    pub severity: String,
    pub path: String,
    pub reason_code: String,
}

/// Execution shadow on the exact boundary, present only with `--execute`.
/// `authority` is always `execution_shadow_only`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActualView {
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
}

/// Versioned shadow-plan report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanReport {
    pub schema: String,
    pub plan_id: String,
    pub boundary: BoundaryName,
    pub candidate: CandidateView,
    pub plan: PlanView,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<ActualView>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

/// Serialize a versioned plan report as one JSON object.
pub fn to_report_json(report: &PlanReport) -> Result<String, String> {
    serde_json::to_string(report).map_err(|err| err.to_string())
}

/// Render the same report as plain text with the same meaning.
pub fn to_report_text(report: &PlanReport) -> String {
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
                    ObligationClass::Required => "required",
                    ObligationClass::Advisory => "advisory",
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

    match &report.actual {
        None => out.push_str("actual: none\n"),
        Some(actual) => {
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
        }
    }
    out
}

pub(crate) fn state_label(state: ObligationState) -> &'static str {
    match state {
        ObligationState::Selected => "selected",
        ObligationState::SkippedNotApplicable => "skipped_not_applicable",
        ObligationState::Gap => "gap",
        ObligationState::Undetermined => "undetermined",
    }
}

pub(crate) fn coverage_label(coverage: CoverageState) -> &'static str {
    match coverage {
        CoverageState::Discharged => "discharged",
        CoverageState::NotDischarged => "not_discharged",
    }
}

pub(crate) fn join_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_report() -> PlanReport {
        PlanReport {
            schema: SCHEMA.to_string(),
            plan_id: "a".repeat(64),
            boundary: BoundaryName::Handoff,
            candidate: CandidateView {
                view: "base_head".to_string(),
                base_oid: Some("a".repeat(40)),
                head_oid: Some("b".repeat(40)),
            },
            plan: PlanView {
                obligations: vec![ObligationRow {
                    obligation_id: "PY-001:1".to_string(),
                    rule_id: "PY-001".to_string(),
                    version: 1,
                    source: "base/.swe/policy.toml".to_string(),
                    class: ObligationClass::Required,
                    consumer: "ruff".to_string(),
                    deadline: "before_execution".to_string(),
                    state: ObligationState::Selected,
                    reasons: vec!["python_targets".to_string()],
                }],
                actions: vec![ActionRow {
                    action_id: "PY-001:1/run".to_string(),
                    obligation_ids: vec!["PY-001:1".to_string()],
                    action: ActionKind::Run,
                    lane: ActionLane::Native,
                    required: true,
                    boundary: BoundaryName::Handoff,
                    tool: "native:ruff".to_string(),
                    tool_version: "0.11.13".to_string(),
                    selection: "base-pin".to_string(),
                    stage: "verify".to_string(),
                    targets: vec!["src/app.py".to_string()],
                    scope: vec!["src/app.py".to_string()],
                    reason: "python_targets".to_string(),
                    prerequisites: vec!["resolved_ledger".to_string()],
                }],
                gaps: Vec::new(),
                required_complete: true,
            },
            actual: None,
            extensions: BTreeMap::new(),
        }
    }

    #[test]
    fn report_roundtrips_through_validator() {
        let report = sample_report();
        let json = to_report_json(&report).expect("serialize");
        assert_eq!(validate_v1(&json).expect("validate"), report);
        let text = to_report_text(&report);
        assert!(text.contains("boundary: handoff"), "{text}");
        assert!(
            text.contains("action=run lane=native required=true"),
            "{text}"
        );
        assert!(text.contains("actual: none"), "{text}");
    }

    #[test]
    fn missing_actual_schema_is_rejected_without_panicking() {
        let mut report = sample_report();
        report.actual = Some(ActualView {
            schema: ACTUAL_SCHEMA.to_string(),
            grant_id: "a".repeat(64),
            status: ExecutionStatus::Incomplete,
            boundary: BoundaryName::Handoff,
            base_oid: Some("a".repeat(40)),
            head_oid: Some("b".repeat(40)),
            authority: EXECUTION_AUTHORITY.to_string(),
            runner: RunnerIdentity {
                name: "caller_runner".to_string(),
                version: "1.0.0".to_string(),
                digest: None,
                process_count: 0,
                materialized_count: 0,
            },
            executed: Vec::new(),
            findings: Vec::new(),
            required_incomplete: Vec::new(),
            reasons: vec!["required_incomplete".to_string()],
        });
        let mut value: serde_json::Value =
            serde_json::from_str(&to_report_json(&report).expect("serialize"))
                .expect("JSON object");
        value["actual"]
            .as_object_mut()
            .expect("actual object")
            .remove("schema");
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::MissingField("schema"))
        );
    }
}
