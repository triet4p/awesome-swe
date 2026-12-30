//! Bounded external execution for trusted plugin and declared-gate contracts.
//!
//! [`admit`] derives applicability from the trusted contract and complete
//! tree-to-tree diff before any materialization or spawn; a `KnownEmpty` skip
//! requires an explicit file-local clause in that contract. [`run`]
//! revalidates the exact plan binding and invocation permit, then executes
//! only the bound trusted executable in a scrubbed, byte-capped, deadline-
//! bounded direct process. Version-1 plugin and gate sources of truth are
//! consumed through their existing primitives, never modified.

mod bundle;
mod clause;
mod contract;
mod gate;
mod git_read;
mod plugin;
mod types;

pub use types::*;

use std::path::Path;
use std::time::Instant;

use swe_context::scope_diff::ScopeStatus;
use swe_model::Finding;
use swe_verifier::wire::{ChangedFile, ChangedStatus};

use super::internal::{BoundCandidate, check_ledger_identity, check_obligation_identity};

use contract::{admission_gap, decide_leg, precheck};
use gate::execute_gate;
use plugin::execute_plugin;

/// Pure admission: no verifier probe, materialization, or spawn occurs.
/// Commit-object reads for offered files and skip clauses happen only after
/// `precheck` succeeds; each admission owns an operation-local
/// [`git_read::GitReadMeter`] reported in `input_git_processes`, distinct
/// from verifier `probe_processes` and immune to unrelated concurrent git use.
pub fn admit(request: ExternalAdmissionRequest<'_>) -> ExternalPlan {
    let mut decisions = Vec::with_capacity(request.legs.len());
    let mut gaps = Vec::new();
    let meter = git_read::GitReadMeter::new();

    for leg in request.legs {
        let permitted = match precheck(
            request.ledger,
            &request.candidate,
            request.diff,
            request.grant,
            request.schedule,
            leg,
        ) {
            Ok(permitted) => permitted,
            Err((reason, detail)) => {
                let (decision, gap) = admission_gap(leg, reason, detail);
                decisions.push(decision);
                gaps.push(gap);
                continue;
            }
        };
        let (offered, offering_errors) = bundle::offered_from_diff(
            &request.grant.fixture_root,
            request.diff,
            &leg.contract.applies,
            Some(&meter),
        );
        let clause_authenticated = match &leg.contract.empty_skip {
            Some(_) => {
                match clause::load_skip_clause(&request.grant.fixture_root, &leg.contract, &meter) {
                    Ok(()) => true,
                    Err(detail) => {
                        let (decision, gap) = admission_gap(
                            leg,
                            ExternalGapReason::UnauthenticatedSkipClause,
                            detail,
                        );
                        decisions.push(decision);
                        gaps.push(gap);
                        continue;
                    }
                }
            }
            None => false,
        };
        let (decision, gap) = decide_leg(
            request.diff,
            leg,
            &offered,
            &offering_errors,
            &permitted,
            clause_authenticated,
        );
        if let Some(gap) = gap {
            gaps.push(gap);
        }
        decisions.push(decision);
    }
    let input_git_processes = meter.processes();

    let binding = ExternalPlanBinding {
        candidate: request.candidate.clone(),
        ledger_identity: request.ledger.identity.clone(),
        boundary: request.grant.boundary.clone(),
        grant: request.grant.clone(),
        diff: request.diff.clone(),
        legs: request.legs.to_vec(),
    };
    let gap_indices: Vec<usize> = gaps.iter().map(|gap| gap.obligation_index).collect();
    let required_incomplete =
        merge_sorted(&[request.other_incomplete.to_vec(), gap_indices].concat());

    ExternalPlan {
        binding,
        decisions,
        gaps,
        required_incomplete,
        probe_processes: 0,
        input_git_processes,
        materialize_calls: 0,
        invoke_processes: 0,
    }
}

/// Revalidate the exact admitted binding and invocation permit, then run
/// only the permitted whole-tree or non-empty legs.
pub fn run(request: ExternalRunRequest<'_>) -> ExternalResult {
    let plan = request.plan;
    let expected_binding = ExternalPlanBinding {
        candidate: plan.binding.candidate.clone(),
        ledger_identity: request.ledger.identity.clone(),
        boundary: request.grant.boundary.clone(),
        grant: request.grant.clone(),
        diff: request.diff.clone(),
        legs: plan.binding.legs.clone(),
    };
    let identity_issue =
        check_ledger_identity(&plan.binding.ledger_identity, &plan.binding.candidate)
            .err()
            .or_else(|| {
                for leg in &plan.binding.legs {
                    if let Some(obligation) = request.ledger.obligations.get(leg.obligation_index)
                        && let Err(detail) =
                            check_obligation_identity(obligation, &plan.binding.candidate)
                    {
                        return Some(detail);
                    }
                }
                None
            });

    if plan.binding != expected_binding || identity_issue.is_some() {
        let detail = identity_issue.unwrap_or_else(|| {
            "plan binding, contract, diff, or grant changed before execution".to_string()
        });
        let observations = plan
            .decisions
            .iter()
            .map(|leg| {
                incomplete_observation(
                    leg,
                    &plan.binding.candidate,
                    ExternalFailurePhase::Admission,
                    detail.clone(),
                    ExternalPhases::default(),
                )
            })
            .collect();
        let gap_indices: Vec<usize> = plan
            .decisions
            .iter()
            .map(|leg| leg.obligation_index)
            .collect();
        return finish(
            expected_binding,
            observations,
            Vec::new(),
            merge_sorted(&[plan.required_incomplete.clone(), gap_indices].concat()),
            request.other_findings,
            0,
            plan.input_git_processes,
            0,
            0,
            0,
        );
    }

    let mut observations = Vec::with_capacity(plan.decisions.len());
    let mut gaps = Vec::new();
    let mut total_materialize_calls = 0;
    let mut total_materialize_processes = 0;
    let mut total_invoke_processes = 0;

    for leg in &plan.decisions {
        match &leg.decision {
            Decision::Skip(_) => observations.push(ExternalObservation {
                obligation_index: leg.obligation_index,
                name: leg.name.clone(),
                kind: leg.kind,
                candidate: plan.binding.candidate.clone(),
                status: ExternalStatus::Skipped,
                coverage: ExternalCoverage::NotDischarged,
                findings: Vec::new(),
                runs: Vec::new(),
                counters: Vec::new(),
                gate_results: Vec::new(),
                reasons: Vec::new(),
                phases: ExternalPhases::default(),
                executable: None,
                output_digest: None,
                output_truncated: false,
                failure: None,
            }),
            Decision::Gap(reason) => {
                gaps.push(ExternalGap {
                    obligation_index: leg.obligation_index,
                    name: Some(leg.name.clone()),
                    reason: *reason,
                    detail: format!("admission gap: {reason:?}"),
                });
                observations.push(incomplete_observation(
                    leg,
                    &plan.binding.candidate,
                    ExternalFailurePhase::Admission,
                    format!("admission gap: {reason:?}"),
                    ExternalPhases::default(),
                ));
            }
            Decision::Run(_) => {
                let contract = plan
                    .binding
                    .legs
                    .iter()
                    .find(|selected| {
                        selected.obligation_index == leg.obligation_index
                            && selected.contract.name == leg.name
                    })
                    .expect("plan decisions mirror plan legs");
                let Some(executable) = &leg.executable else {
                    observations.push(incomplete_observation(
                        leg,
                        &plan.binding.candidate,
                        ExternalFailurePhase::Admission,
                        "no bound permitted executable".into(),
                        ExternalPhases::default(),
                    ));
                    continue;
                };
                let (observation, leg_gaps) = match contract.contract.kind {
                    ExternalKind::Plugin => execute_plugin(
                        leg,
                        &contract.contract,
                        &plan.binding.candidate,
                        executable,
                        &request,
                    ),
                    ExternalKind::DeclaredGate => execute_gate(
                        leg,
                        &contract.contract,
                        &plan.binding.candidate,
                        executable,
                        &request,
                    ),
                };
                total_materialize_calls += observation.phases.materialize_calls;
                total_materialize_processes += observation.phases.materialize_processes;
                total_invoke_processes += observation.phases.invoke_processes;
                gaps.extend(leg_gaps);
                observations.push(observation);
            }
        }
    }

    let incomplete_indices: Vec<usize> = observations
        .iter()
        .filter(|observation| {
            observation.status != ExternalStatus::Skipped
                && (observation.status == ExternalStatus::Incomplete
                    || !observation.coverage.discharges_execution())
        })
        .map(|observation| observation.obligation_index)
        .collect();
    let required_incomplete = merge_sorted(
        &[
            plan.required_incomplete.clone(),
            gaps.iter().map(|gap| gap.obligation_index).collect(),
            incomplete_indices,
        ]
        .concat(),
    );
    finish(
        expected_binding,
        observations,
        gaps,
        required_incomplete,
        request.other_findings,
        0,
        plan.input_git_processes,
        total_materialize_calls as u32,
        total_materialize_processes,
        total_invoke_processes,
    )
}

#[allow(clippy::too_many_arguments)]
fn finish(
    binding: ExternalPlanBinding,
    observations: Vec<ExternalObservation>,
    gaps: Vec<ExternalGap>,
    required_incomplete: Vec<usize>,
    other_findings: &[ExternalFinding],
    total_probe_processes: u32,
    total_input_git_processes: u32,
    total_materialize_calls: u32,
    total_materialize_processes: u32,
    total_invoke_processes: u32,
) -> ExternalResult {
    let mut findings: Vec<ExternalFinding> = other_findings.to_vec();
    for observation in &observations {
        findings.extend(observation.findings.iter().cloned());
    }
    findings.sort_by(|left, right| {
        (
            &left.rule_id,
            &left.severity,
            &left.path,
            left.line,
            left.column,
            &left.message,
        )
            .cmp(&(
                &right.rule_id,
                &right.severity,
                &right.path,
                right.line,
                right.column,
                &right.message,
            ))
    });
    findings.dedup();
    ExternalResult {
        binding,
        observations,
        gaps,
        required_incomplete,
        findings,
        total_probe_processes,
        total_input_git_processes,
        total_materialize_calls,
        total_materialize_processes,
        total_invoke_processes,
    }
}

pub(super) fn merge_sorted(indices: &[usize]) -> Vec<usize> {
    let mut out = indices.to_vec();
    out.sort_unstable();
    out.dedup();
    out
}

pub(super) fn incomplete_observation(
    leg: &LegDecision,
    candidate: &BoundCandidate,
    phase: ExternalFailurePhase,
    reason: String,
    phases: ExternalPhases,
) -> ExternalObservation {
    ExternalObservation {
        obligation_index: leg.obligation_index,
        name: leg.name.clone(),
        kind: leg.kind,
        candidate: candidate.clone(),
        status: ExternalStatus::Incomplete,
        coverage: ExternalCoverage::NotDischarged,
        findings: Vec::new(),
        runs: Vec::new(),
        counters: Vec::new(),
        gate_results: Vec::new(),
        reasons: vec![reason.clone()],
        phases,
        executable: None,
        output_digest: None,
        output_truncated: false,
        failure: Some(ExternalFailure { phase, reason }),
    }
}

pub(super) fn permitted_entry(
    contract: &ExternalContract,
    executable: &Path,
    grant: &ExternalGrant,
    candidate: &BoundCandidate,
) -> Result<PermittedExternal, String> {
    let permit = grant
        .invocation
        .as_ref()
        .ok_or_else(|| "invocation permit is absent".to_string())?;
    permit
        .permitted
        .iter()
        .find(|entry| {
            entry.name == contract.name
                && entry.kind == contract.kind
                && entry.executable == executable
                && entry.contract_digest == contract.contract_digest
                && entry.base_oid == candidate.base.0
                && entry.delegate == contract.delegate
        })
        .cloned()
        .ok_or_else(|| "executable is not bound and permitted for this exact contract".to_string())
}

pub(super) fn changed_files(diff: &FullDiff) -> Vec<ChangedFile> {
    let map_status = |status: ScopeStatus| match status {
        ScopeStatus::Added => ChangedStatus::Added,
        ScopeStatus::Copied => ChangedStatus::Copied,
        ScopeStatus::Deleted => ChangedStatus::Deleted,
        ScopeStatus::Modified => ChangedStatus::Modified,
        ScopeStatus::Renamed => ChangedStatus::Renamed,
        ScopeStatus::TypeChanged => ChangedStatus::TypeChanged,
    };
    diff.entries
        .iter()
        .map(|entry| ChangedFile {
            status: map_status(entry.status),
            path: entry.path.clone(),
            old_path: entry.old_path.clone(),
        })
        .collect()
}

pub(super) fn map_finding(
    finding: &Finding,
    obligation_index: usize,
    candidate: &BoundCandidate,
) -> ExternalFinding {
    ExternalFinding {
        obligation_index,
        rule_id: finding.rule_id.clone(),
        severity: finding.severity.clone(),
        path: finding.path.clone(),
        line: finding.line,
        column: finding.column,
        message: finding.message.clone(),
        candidate: candidate.clone(),
    }
}

pub(super) fn failure_from_reasons(
    reasons: &[String],
    fallback: ExternalFailurePhase,
) -> ExternalFailure {
    let reason = reasons
        .first()
        .cloned()
        .unwrap_or_else(|| "external leg failed".into());
    let phase = if reason.contains("plugin-output-invalid")
        || reason.contains("wire")
        || reason.contains("parse")
    {
        ExternalFailurePhase::Parse
    } else if reason.contains("coverage")
        || reason.contains("required-run-missing")
        || reason.contains("undeclared-rule")
    {
        ExternalFailurePhase::Coverage
    } else {
        fallback
    };
    ExternalFailure { phase, reason }
}

pub(super) fn elapsed_micros(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX)
}
