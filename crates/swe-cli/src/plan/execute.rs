//! Caller-granted execution shadow built from real internal predicate,
//! native admission/run, and external admission/run measurements.

mod assemble;
mod legs;

use std::collections::BTreeMap;
use std::path::Path;

use swe_app::planning::external::{
    self, ExternalAdmissionRequest, ExternalGrant, ExternalInvocationPermit, RunnerIsolation,
};
use swe_app::planning::internal::{self, BoundCandidate, InternalRequest};
use swe_app::planning::native::{
    self, NativeAdmissionRequest, NativeGrant, NativeInvocationPermit, NativeTool,
};
use swe_app::planning::obligations::{RevisionId, ViewId};
use swe_app::planning::schedule::ExecutionGrant;
use swe_report::plan::{
    self, ActionKind, ActionLane, ActualView, BoundaryName, ExecutionStatus, RunnerIdentity,
};

use super::Grant;
use super::file_digest;
use super::ledger::PlannerCore;
use assemble::assemble;
use assemble::safe_version;
use legs::{
    caller_external_contracts, caller_permitted_external, external_legs, full_diff, internal_legs,
    native_legs,
};

pub(super) struct ExecuteInputs<'a> {
    pub(super) boundary: BoundaryName,
    pub(super) base: &'a str,
    pub(super) head: &'a str,
    pub(super) grant: &'a Grant,
    pub(super) report: &'a plan::PlanReport,
    pub(super) core: PlannerCore,
}

pub(super) fn execute(inputs: ExecuteInputs<'_>) -> ActualView {
    let grant = inputs.grant;
    let permissions = &grant.spec.permissions;
    let required_runs: Vec<&plan::ActionRow> = inputs
        .report
        .plan
        .actions
        .iter()
        .filter(|action| action.required && action.action == ActionKind::Run)
        .collect();
    let denied: Vec<&str> = required_runs
        .iter()
        .filter(|action| !lane_permitted(action.lane, permissions.native, permissions.external))
        .map(|action| action.action_id.as_str())
        .collect();
    if !denied.is_empty()
        || inputs
            .report
            .plan
            .gaps
            .iter()
            .any(|gap| gap.reason_code == "permission_not_granted")
    {
        return incomplete(
            &inputs,
            "permission_not_granted",
            denied.iter().map(|id| (*id).to_string()).collect(),
            0,
            0,
        );
    }
    if !inputs.report.plan.required_complete {
        return incomplete(&inputs, "required_gap", Vec::new(), 0, 0);
    }

    let action_indices = obligation_indices(inputs.report);
    let candidate = bound_candidate(&inputs.core, inputs.base, inputs.head);
    let tool_root = grant.tool_root.clone();
    let execution = ExecutionGrant {
        owner: "caller".to_string(),
        policy_revision: "base_authority".to_string(),
        toolchain_revision: grant.spec.runner.version.clone(),
    };
    let boundary_stamp = inputs.core.schedule.boundary.clone();

    // Internal predicate measurements over exact bound head content and diff.
    let bound_internal = internal_legs(&inputs.core, &candidate, inputs.base, inputs.head);
    let internal_ledger = internal::derive(InternalRequest {
        ledger: &inputs.core.ledger,
        candidate: candidate.clone(),
        legs: &bound_internal.legs,
        other_incomplete: &[],
    });

    // Native admission and measurement for caller-granted native legs.
    let native_grant = NativeGrant {
        source: native::PolicySource::Caller,
        execution: Some(execution.clone()),
        invocation: permissions.native.then_some(NativeInvocationPermit {
            owner: "caller".to_string(),
            policy_revision: execution.policy_revision.clone(),
            toolchain_revision: execution.toolchain_revision.clone(),
            permitted_tools: vec![NativeTool::RuffLintFormat],
        }),
        boundary: Some(boundary_stamp.clone()),
        cwd: inputs.core.root.clone(),
        tool_root: tool_root.clone(),
        scratch_root: grant.cwd.clone(),
    };
    let native_legs = native_legs(&inputs, &action_indices, &tool_root);
    let native_plan = native::admit(NativeAdmissionRequest {
        ledger: &inputs.core.ledger,
        candidate: candidate.clone(),
        grant: &native_grant,
        schedule: Some(&inputs.core.schedule),
        legs: &native_legs,
        other_incomplete: &[],
    });
    if permissions.native && !native_plan.admitted.is_empty() {
        if let Some(selected) = swe_adapter::ruff::resolve_in(std::slice::from_ref(&tool_root)) {
            let selected = std::fs::canonicalize(&selected).unwrap_or(selected);
            let expected = std::fs::canonicalize(&grant.executable)
                .unwrap_or_else(|_| grant.executable.clone());
            if selected != expected
                || grant.digest.as_ref().is_some_and(|digest| {
                    file_digest(&selected).ok().as_deref() != Some(digest.as_str())
                })
            {
                return incomplete(&inputs, "digest_mismatch", Vec::new(), 0, 0);
            }
        }
    }
    let native_result = if permissions.native && !native_plan.admitted.is_empty() {
        Some(native::run(native::NativeRunRequest {
            plan: &native_plan,
            ledger: &inputs.core.ledger,
            grant: &native_grant,
            schedule: Some(&inputs.core.schedule),
        }))
    } else {
        None
    };

    // External admission and measurement for caller-granted external legs.
    let contracts = caller_external_contracts(&grant.spec);
    let external_grant = ExternalGrant {
        source: native::PolicySource::Caller,
        execution: Some(execution),
        invocation: permissions.external.then_some(ExternalInvocationPermit {
            owner: "caller".to_string(),
            policy_revision: "base_authority".to_string(),
            toolchain_revision: grant.spec.runner.version.clone(),
            permitted: caller_permitted_external(&grant.spec),
        }),
        boundary: Some(boundary_stamp),
        fixture_root: inputs.core.root.clone(),
        tool_root: grant
            .external_tool_root
            .clone()
            .unwrap_or_else(|| tool_root.clone()),
        scratch_root: grant.cwd.clone(),
        isolation: RunnerIsolation::HostBounded,
    };
    let diff = full_diff(&inputs.core);
    let external_legs = external_legs(&inputs, &action_indices, &contracts);
    let external_plan = external::admit(ExternalAdmissionRequest {
        ledger: &inputs.core.ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &external_grant,
        schedule: Some(&inputs.core.schedule),
        legs: &external_legs,
        other_incomplete: &[],
    });
    let external_result = external::run(external::ExternalRunRequest {
        plan: &external_plan,
        ledger: &inputs.core.ledger,
        diff: &diff,
        grant: &external_grant,
        schedule: Some(&inputs.core.schedule),
        other_findings: &[],
    });

    if let Some(result) = &native_result {
        for observation in &result.observations {
            if let Some(selected) = observation.tool_executable.as_deref() {
                let selected = Path::new(selected);
                let digest = file_digest(selected).unwrap_or_default();
                if !selected.starts_with(&tool_root)
                    || grant
                        .digest
                        .as_ref()
                        .is_some_and(|expected| expected.as_str() != digest)
                {
                    return incomplete(&inputs, "digest_mismatch", Vec::new(), 0, 0);
                }
            }
        }
    }

    assemble(
        &inputs,
        &action_indices,
        &internal_ledger,
        &native_plan,
        native_result.as_ref(),
        &external_plan,
        &external_result,
        !bound_internal.missing_targets.is_empty(),
    )
}

fn lane_permitted(lane: ActionLane, native: bool, external: bool) -> bool {
    match lane {
        ActionLane::Internal | ActionLane::Native => native,
        ActionLane::External => external,
        ActionLane::Delegated | ActionLane::Unadapted => false,
    }
}

fn incomplete(
    inputs: &ExecuteInputs<'_>,
    reason: &'static str,
    required_incomplete: Vec<String>,
    process_count: u32,
    materialized_count: u32,
) -> ActualView {
    let mut reasons = vec![reason.to_string(), "required_incomplete".to_string()];
    if inputs.grant.digest.is_some() {
        reasons.push("digest_bound".to_string());
    }
    ActualView {
        schema: plan::ACTUAL_SCHEMA.to_string(),
        grant_id: inputs.grant.grant_id.clone(),
        status: ExecutionStatus::Incomplete,
        boundary: inputs.boundary,
        base_oid: Some(inputs.base.to_string()),
        head_oid: Some(inputs.head.to_string()),
        authority: plan::EXECUTION_AUTHORITY.to_string(),
        runner: runner_identity(inputs, process_count, materialized_count),
        executed: Vec::new(),
        findings: Vec::new(),
        required_incomplete,
        reasons,
    }
}

fn runner_identity(
    inputs: &ExecuteInputs<'_>,
    process_count: u32,
    materialized_count: u32,
) -> RunnerIdentity {
    RunnerIdentity {
        name: "caller_runner".to_string(),
        version: safe_version(&inputs.grant.spec.runner.version),
        digest: inputs.grant.digest.clone(),
        process_count,
        materialized_count,
    }
}

fn bound_candidate(core: &PlannerCore, base: &str, head: &str) -> BoundCandidate {
    let view = core
        .ledger
        .identity
        .view
        .as_ref()
        .map(|value| value.value.0.clone())
        .unwrap_or_default();
    BoundCandidate {
        base: RevisionId::from(base),
        head: RevisionId::from(head),
        view: ViewId::from(view),
    }
}

fn obligation_indices(report: &plan::PlanReport) -> BTreeMap<String, usize> {
    report
        .plan
        .obligations
        .iter()
        .enumerate()
        .map(|(index, row)| (row.obligation_id.clone(), index))
        .collect()
}
