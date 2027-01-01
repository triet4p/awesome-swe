//! Merge one joined/reused positive leg with cold outcomes of all other legs.

use std::collections::BTreeSet;

use super::super::native::{
    self, NativeLeg, NativeObservation, NativePlan, NativeResult, NativeRunRequest,
};
use super::super::run_reuse::{self, LegProvenance};
use super::{JoinCounters, JoinRunRequest, JoinRunResult, gap_result};

/// Cold-run every non-participating admitted leg and merge it with the one
/// joined/reused positive leg. Nothing about the other obligations is dropped.
pub(super) fn merge_positive_leg(
    request: &JoinRunRequest<'_>,
    positive: &NativeLeg,
    positive_observation: NativeObservation,
    positive_provenance: LegProvenance,
    joined_legs: usize,
    reused_legs: usize,
) -> JoinRunResult {
    let Some(positive_index) = request.plan.admitted.iter().position(|admitted| {
        admitted.leg.obligation_index == positive.obligation_index
            && admitted.leg.tool == positive.tool
            && admitted.leg.side == positive.side
    }) else {
        return gap_result(request, "positive leg no longer admitted");
    };
    let remaining = run_reuse::filtered_plan(request.plan, &BTreeSet::from([positive_index]));
    let mut cold_result = if remaining.admitted.is_empty() {
        cold_empty_result(&remaining)
    } else {
        native::run(NativeRunRequest {
            plan: &remaining,
            ledger: request.ledger,
            grant: request.grant,
            schedule: request.schedule,
        })
    };
    let mut cold_observations = std::mem::take(&mut cold_result.observations).into_iter();
    let mut observations = Vec::with_capacity(request.plan.admitted.len());
    let mut provenance = Vec::with_capacity(request.plan.admitted.len());
    for (index, admitted) in request.plan.admitted.iter().enumerate() {
        if index == positive_index {
            observations.push(positive_observation.clone());
            provenance.push(positive_provenance.clone());
        } else {
            observations.push(cold_observations.next().expect("remaining observation"));
            provenance.push(LegProvenance::ran(&admitted.leg));
        }
    }
    let invoked_processes = cold_result.total_invoke_processes;
    cold_result.observations = observations;
    JoinRunResult {
        result: cold_result,
        provenance,
        counters: JoinCounters {
            invoked_legs: remaining.admitted.len(),
            joined_legs,
            reused_legs,
            invoked_processes,
            published_records: 0,
        },
    }
}
fn cold_empty_result(plan: &NativePlan) -> NativeResult {
    NativeResult {
        binding: plan.binding.clone(),
        observations: Vec::new(),
        gaps: plan.gaps.clone(),
        required_incomplete: plan.required_incomplete.clone(),
        total_probe_processes: 0,
        total_invoke_processes: 0,
        total_materialize_calls: 0,
        total_materialize_processes: 0,
    }
}
