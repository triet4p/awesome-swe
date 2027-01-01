//! Pure assembly of the execution shadow from measured observations.

use std::collections::BTreeMap;

use swe_app::planning::external::{self as plan_external, ExternalPlan, ExternalResult};
use swe_app::planning::{internal, native};
use swe_report::plan::{
    self, ActionKind, ActualActionRow, ActualFinding, ActualView, CoverageState, ExecutionStatus,
    RunnerIdentity,
};

use super::ExecuteInputs;

#[allow(clippy::too_many_arguments)]
pub(super) fn assemble(
    inputs: &ExecuteInputs<'_>,
    indices: &BTreeMap<String, usize>,
    internal_ledger: &internal::ActualLedger,
    native_plan: &native::NativePlan,
    native_result: Option<&native::NativeResult>,
    external_plan: &ExternalPlan,
    external_result: &ExternalResult,
    bound_content_extraction_gap: bool,
) -> ActualView {
    let mut executed = Vec::new();
    let mut findings = Vec::new();
    let mut required_incomplete = Vec::new();
    let allowed_rules: std::collections::BTreeSet<&str> = inputs
        .report
        .plan
        .obligations
        .iter()
        .map(|row| row.rule_id.as_str())
        .collect();
    let allowed_paths: std::collections::BTreeSet<&str> = inputs
        .report
        .plan
        .actions
        .iter()
        .flat_map(|action| action.targets.iter().map(String::as_str))
        .collect();

    for action in &inputs.report.plan.actions {
        if !action.required || action.action != ActionKind::Run {
            continue;
        }
        let index = action.obligation_ids.first().and_then(|id| indices.get(id));
        let native_observation = index.and_then(|index| {
            native_result.and_then(|result| {
                result
                    .observations
                    .iter()
                    .find(|observation| observation.obligation_index == *index)
            })
        });
        let internal_entry = index.and_then(|index| {
            internal_ledger
                .entries
                .iter()
                .find(|entry| entry.obligation_index == *index)
        });
        let external_observation = index.and_then(|index| {
            external_result
                .observations
                .iter()
                .find(|observation| observation.obligation_index == *index)
        });
        let measured = if let Some(observation) = native_observation {
            Some((
                status_of(
                    observation.status == native::NativeStatus::ObservedClean,
                    observation.status == native::NativeStatus::ObservedFinding,
                ),
                observation.native_coverage.discharges_execution(),
                safe_tool(&format!("{:?}", observation.tool)),
                observation
                    .observed_version
                    .clone()
                    .unwrap_or_else(|| action.tool_version.clone()),
                if observation.requested_actual.actual.is_empty() {
                    action.targets.clone()
                } else {
                    observation.requested_actual.actual.clone()
                },
                "observed_clean",
            ))
        } else if let Some(observation) = external_observation {
            Some((
                status_of(
                    observation.status == plan_external::ExternalStatus::ObservedClean,
                    observation.status == plan_external::ExternalStatus::ObservedFinding,
                ),
                observation.coverage.discharges_execution(),
                "external-gate".to_string(),
                action.tool_version.clone(),
                action.targets.clone(),
                "observed_clean",
            ))
        } else {
            internal_entry.map(|entry| {
                (
                    status_of(
                        entry.status == internal::ActualStatus::ObservedClean,
                        entry.status == internal::ActualStatus::ObservedFinding,
                    ),
                    false,
                    "internal-predicate".to_string(),
                    action.tool_version.clone(),
                    action.targets.clone(),
                    "coverage_not_discharged",
                )
            })
        };
        if let Some((status, discharged, tool, version, targets, reason)) = measured {
            executed.push(ActualActionRow {
                action_id: action.action_id.clone(),
                status,
                coverage: if discharged {
                    CoverageState::Discharged
                } else {
                    CoverageState::NotDischarged
                },
                tool,
                tool_version: safe_version(&version),
                selection: action.selection.clone(),
                stage: action.stage.clone(),
                targets: targets
                    .into_iter()
                    .filter(|target| allowed_paths.contains(target.as_str()))
                    .collect(),
                reason: fixed_action_reason(
                    status,
                    if discharged {
                        CoverageState::Discharged
                    } else {
                        CoverageState::NotDischarged
                    },
                ),
            });
            if status == ExecutionStatus::Incomplete {
                required_incomplete.push(action.action_id.clone());
            }
            let _ = reason;
        } else {
            required_incomplete.push(action.action_id.clone());
        }
    }

    if let Some(result) = native_result {
        for finding in result.findings() {
            if finding
                .rule_id
                .as_deref()
                .is_some_and(|rule| allowed_rules.contains(rule))
                && allowed_paths.contains(finding.path.as_str())
            {
                findings.push(ActualFinding {
                    rule_id: finding.rule_id.clone().unwrap_or_default(),
                    severity: finding.severity.clone(),
                    path: finding.path.clone(),
                    reason_code: "observed_blocked".to_string(),
                });
            }
        }
    }
    for finding in internal_ledger.findings() {
        if allowed_rules.contains(finding.rule_id.as_str())
            && allowed_paths.contains(finding.path.as_str())
        {
            findings.push(ActualFinding {
                rule_id: finding.rule_id.clone(),
                severity: "error".to_string(),
                path: finding.path.clone(),
                reason_code: "observed_blocked".to_string(),
            });
        }
    }
    for finding in &external_result.findings {
        if allowed_rules.contains(finding.rule_id.as_str())
            && allowed_paths.contains(finding.path.as_str())
        {
            findings.push(ActualFinding {
                rule_id: finding.rule_id.clone(),
                severity: finding.severity.clone(),
                path: finding.path.clone(),
                reason_code: "observed_blocked".to_string(),
            });
        }
    }
    let mut seen_findings = std::collections::BTreeSet::new();
    findings.retain(|finding| {
        seen_findings.insert((
            finding.rule_id.clone(),
            finding.severity.clone(),
            finding.path.clone(),
            finding.reason_code.clone(),
        ))
    });
    finalize(
        FinalizeContext {
            grant_id: &inputs.grant.grant_id,
            version: &inputs.grant.spec.runner.version,
            digest: inputs.grant.digest.as_deref(),
            boundary: inputs.boundary,
            base: inputs.base,
            head: inputs.head,
            bound_content_extraction_gap,
        },
        executed,
        findings,
        required_incomplete,
        native_plan.admitted.len(),
        native_result,
        !native_plan.gaps.is_empty() || !external_plan.gaps.is_empty(),
        external_result.total_invoke_processes,
    )
}

pub(super) struct FinalizeContext<'a> {
    pub(super) grant_id: &'a str,
    pub(super) version: &'a str,
    pub(super) digest: Option<&'a str>,
    pub(super) boundary: plan::BoundaryName,
    pub(super) base: &'a str,
    pub(super) head: &'a str,
    pub(super) bound_content_extraction_gap: bool,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finalize(
    ctx: FinalizeContext<'_>,
    executed: Vec<ActualActionRow>,
    findings: Vec<ActualFinding>,
    mut required_incomplete: Vec<String>,
    native_admitted: usize,
    native_result: Option<&native::NativeResult>,
    admission_gap: bool,
    external_processes: u32,
) -> ActualView {
    for row in &executed {
        if row.status == ExecutionStatus::Pass
            && row.coverage == CoverageState::NotDischarged
            && !required_incomplete.contains(&row.action_id)
        {
            required_incomplete.push(row.action_id.clone());
        }
    }
    required_incomplete.sort();
    required_incomplete.dedup();

    let mut reasons = Vec::new();
    if ctx.digest.is_some() {
        reasons.push("digest_bound".to_string());
    }
    if admission_gap {
        reasons.push("admission_gap".to_string());
    }
    if ctx.bound_content_extraction_gap {
        reasons.push("bound_content_extraction_gap".to_string());
    }
    let has_blocked = !findings.is_empty()
        || executed
            .iter()
            .any(|row| row.status == ExecutionStatus::Blocked);
    let (status, status_reason) = disposition(
        !required_incomplete.is_empty()
            || native_result.is_none_and_has_legs(native_admitted)
            || ctx.bound_content_extraction_gap,
        has_blocked,
    );
    reasons.push(status_reason.to_string());
    let process_count = native_result
        .map(|result| result.total_probe_processes + result.total_invoke_processes)
        .unwrap_or(0)
        + external_processes;
    let materialized_count = native_result
        .map(|result| result.total_materialize_calls)
        .unwrap_or(0);

    ActualView {
        schema: plan::ACTUAL_SCHEMA.to_string(),
        grant_id: ctx.grant_id.to_string(),
        status,
        boundary: ctx.boundary,
        base_oid: Some(ctx.base.to_string()),
        head_oid: Some(ctx.head.to_string()),
        authority: plan::EXECUTION_AUTHORITY.to_string(),
        runner: RunnerIdentity {
            name: "caller_runner".to_string(),
            version: safe_version(ctx.version),
            digest: ctx.digest.map(str::to_string),
            process_count,
            materialized_count,
        },
        executed,
        findings,
        required_incomplete,
        reasons,
    }
}

fn disposition(incomplete: bool, blocked: bool) -> (ExecutionStatus, &'static str) {
    if incomplete {
        (ExecutionStatus::Incomplete, "required_incomplete")
    } else if blocked {
        (ExecutionStatus::Blocked, "blocked_on_boundary")
    } else {
        (ExecutionStatus::Pass, "observed_clean")
    }
}

fn status_of(clean: bool, finding: bool) -> ExecutionStatus {
    if finding {
        ExecutionStatus::Blocked
    } else if clean {
        ExecutionStatus::Pass
    } else {
        ExecutionStatus::Incomplete
    }
}

pub(super) fn safe_version(text: &str) -> String {
    if !text.is_empty()
        && text.len() <= 32
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    {
        text.to_string()
    } else {
        "filtered".to_string()
    }
}

fn fixed_action_reason(status: ExecutionStatus, coverage: CoverageState) -> String {
    match (status, coverage) {
        (ExecutionStatus::Pass, CoverageState::Discharged) => "observed_clean",
        (ExecutionStatus::Pass, CoverageState::NotDischarged) => "coverage_not_discharged",
        (ExecutionStatus::Blocked, _) => "observed_blocked",
        (ExecutionStatus::Incomplete, _) => "required_incomplete",
    }
    .to_string()
}

fn safe_tool(text: &str) -> String {
    let normalized: String = text
        .chars()
        .take(32)
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    normalized.trim_matches('-').to_string()
}

trait HasAdmittedLegs {
    fn is_none_and_has_legs(&self, admitted: usize) -> bool;
}

impl HasAdmittedLegs for Option<&native::NativeResult> {
    fn is_none_and_has_legs(&self, admitted: usize) -> bool {
        self.is_none() && admitted > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocking_measurement_yields_blocked_not_incomplete() {
        assert_eq!(
            disposition(false, true),
            (ExecutionStatus::Blocked, "blocked_on_boundary")
        );
        assert_eq!(
            disposition(false, false),
            (ExecutionStatus::Pass, "observed_clean")
        );
        assert_eq!(
            disposition(true, true),
            (ExecutionStatus::Incomplete, "required_incomplete")
        );
    }

    #[test]
    fn clean_but_undischarged_required_row_is_incomplete_and_valid() {
        let base = "a".repeat(40);
        let head = "b".repeat(40);
        let view = finalize(
            FinalizeContext {
                grant_id: &"c".repeat(64),
                version: "0.11.13",
                digest: None,
                boundary: plan::BoundaryName::Deadline,
                base: &base,
                head: &head,
                bound_content_extraction_gap: false,
            },
            vec![ActualActionRow {
                action_id: "ob-001-SUP-001:1/run".to_string(),
                status: ExecutionStatus::Pass,
                coverage: CoverageState::NotDischarged,
                tool: "internal-predicate".to_string(),
                tool_version: "0.11.13".to_string(),
                selection: "base_lock_matched".to_string(),
                stage: "verify".to_string(),
                targets: vec!["src/app.py".to_string()],
                reason: "coverage_not_discharged".to_string(),
            }],
            Vec::new(),
            Vec::new(),
            0,
            None,
            false,
            0,
        );
        assert_eq!(view.status, ExecutionStatus::Incomplete);
        assert_eq!(
            view.required_incomplete,
            vec!["ob-001-SUP-001:1/run".to_string()]
        );
        let report = serde_json::json!({
            "schema": "aw-swe-plan/1",
            "plan_id": "plan-1",
            "boundary": "deadline",
            "candidate": { "view": "base_head", "base_oid": base, "head_oid": head },
            "plan": {
                "obligations": [], "actions": [], "gaps": [], "required_complete": false
            },
            "actual": view
        });
        assert_eq!(
            plan::validate_v1(&report.to_string())
                .expect("valid incomplete report")
                .actual,
            Some(
                serde_json::from_value::<ActualView>(report["actual"].clone())
                    .expect("typed actual"),
            )
        );
    }

    #[test]
    fn extraction_gap_surfaces_fixed_reason_and_incomplete() {
        let base = "a".repeat(40);
        let head = "b".repeat(40);
        let view = finalize(
            FinalizeContext {
                grant_id: &"c".repeat(64),
                version: "0.11.13",
                digest: None,
                boundary: plan::BoundaryName::Deadline,
                base: &base,
                head: &head,
                bound_content_extraction_gap: true,
            },
            Vec::new(),
            Vec::new(),
            Vec::new(),
            0,
            None,
            false,
            0,
        );
        assert_eq!(view.status, ExecutionStatus::Incomplete);
        assert!(
            view.reasons
                .iter()
                .any(|reason| reason == "bound_content_extraction_gap")
        );
    }
}
