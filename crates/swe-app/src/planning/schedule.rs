//! Pure action selection at one caller-owned boundary.
//!
//! Scheduling consumes one immutable observer snapshot (optionally paired with
//! its exact dirty batch) and never runs a verifier or dispatches delegated work.
//! Deliberately, no prior report or in-flight run can be supplied here: every
//! action is decided from current obligations, impact, boundary, and permission.

use super::impact::{ImpactDisposition, ImpactPlan, ObligationImpact, ScopeSelection, ScopeTarget};
use super::obligations::{
    Applicability, Deadline, LedgerIdentity, Obligation, ObligationClass, ObligationLedger,
    ObligationScope, SourceKind, UnresolvedPart,
};
use crate::observer::{BatchKey, DirtyBatch};
use swe_model::observer::{ReadScope, Snapshot, SnapshotState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostTier {
    Observe,
    Feedback,
    Verify,
    Assure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryKind {
    ReadOnly,
    Trigger,
    Deadline,
    Handoff,
}

/// Monotonic caller-owned boundary identity. A finite sequence makes a wake
/// boundary comparable without giving this module a clock or a scheduler loop.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct BoundaryId {
    pub sequence: u64,
    pub label: String,
}

#[derive(Debug, Clone, Copy)]
pub enum BoundaryInput<'a> {
    Missing,
    Snapshot(&'a Snapshot),
    Batch {
        key: &'a BatchKey,
        batch: &'a DirtyBatch,
        snapshot: &'a Snapshot,
    },
}

/// One caller-supplied boundary and exactly one immutable snapshot input.
#[derive(Debug, Clone)]
pub struct ScheduleBoundary<'a> {
    pub id: BoundaryId,
    pub kind: BoundaryKind,
    pub new_trigger: bool,
    pub identity: BoundaryIdentity,
    pub input: BoundaryInput<'a>,
    pub policy_revision: &'a str,
    pub toolchain_revision: &'a str,
}

/// Full caller-expected snapshot metadata. Generation alone is not a snapshot
/// identity: head, index, digest, and read scope are bound as well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotIdentity {
    pub generation: u64,
    pub state: SnapshotState,
    pub head_ref: Option<String>,
    pub head_oid: Option<String>,
    pub index_oid: Option<String>,
    pub digest: Option<String>,
    pub read_scope: Option<ReadScope>,
    pub unavailable_reason: Option<String>,
}

impl From<&Snapshot> for SnapshotIdentity {
    fn from(snapshot: &Snapshot) -> Self {
        Self {
            generation: snapshot.generation,
            state: snapshot.state,
            head_ref: snapshot.head_ref.clone(),
            head_oid: snapshot.head_oid.clone(),
            index_oid: snapshot.index_oid.clone(),
            digest: snapshot.digest.clone(),
            read_scope: snapshot.read_scope.clone(),
            unavailable_reason: snapshot.unavailable_reason.clone(),
        }
    }
}

/// Caller-bound identity tuple for the ledger and the one M1 batch/snapshot.
/// `batch_key` retains context/worktree/view/generation without conflating those
/// identities with the ledger's distinct typed identity fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryIdentity {
    pub ledger: LedgerIdentity,
    pub batch_key: Option<BatchKey>,
    pub batch: Option<DirtyBatch>,
    pub snapshot: Option<SnapshotIdentity>,
}

/// A caller-supported future boundary/consumer pair. A defer is allowed only
/// when this exact registration exists in the current request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeRegistration {
    pub boundary: BoundaryId,
    pub owner: String,
    pub consumer: String,
}

/// Explicit permission to schedule a run for these exact policy/toolchain facts.
/// It is not permission for this module to invoke a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionGrant {
    pub owner: String,
    pub policy_revision: String,
    pub toolchain_revision: String,
}

/// The caller's due boundary and owner for one ledger obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationTiming {
    pub obligation_index: usize,
    pub due_at: BoundaryId,
    pub owner: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionKind {
    Run,
    Skip,
    Defer,
    ReportGap,
    Guide,
    RequestReview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionReason {
    ProvenNotApplicable,
    RequiredDue,
    NotDueYet,
    MissingOrAmbiguousTiming,
    MissingWakeOwner,
    InvalidWakeBoundary,
    UnsupportedWake,
    UnknownApplicability,
    ImpactUnavailable,
    ImpactGap,
    LedgerUnresolved,
    MissingSnapshot,
    SnapshotUnavailable,
    SnapshotMismatch,
    BoundaryIdentityMismatch,
    BatchContentMismatch,
    LedgerIdentityMismatch,
    HandoffRequiresBatch,
    ReadOnlyBoundary,
    MissingExecutionGrant,
    StaleExecutionGrant,
    MissingConsumer,
    AdvisoryGuidance,
    BaseAuthorityReview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionTarget {
    Obligation(ObligationScope),
    Selected(Vec<ScopeTarget>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prerequisite {
    ProvenNotApplicable,
    DueAtBoundary,
    FutureWakeBoundary,
    WakeOwner,
    SupportedWakeConsumer,
    KnownApplicability,
    CompleteImpact,
    ResolvedLedger,
    CurrentSnapshot,
    BatchSnapshotMatch,
    NonReadOnlyBoundary,
    CurrentExecutionGrant,
    EstablishedConsumer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecuteEligibility {
    Eligible,
    Ineligible(ActionReason),
    NotAnExecution,
}

/// A plan action is descriptive data only; it is neither a verdict nor a
/// delivery request. Guide/review actions require a known consumer and carry a
/// description, but never send a message or wake a consumer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleAction {
    pub obligation_index: usize,
    pub kind: ActionKind,
    pub reason: ActionReason,
    pub target: ActionTarget,
    pub owner: Option<String>,
    pub wake_boundary: Option<BoundaryId>,
    pub cost_tier: CostTier,
    pub prerequisites: Vec<Prerequisite>,
    pub execute_eligibility: ExecuteEligibility,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchStamp {
    pub key: BatchKey,
    pub batch: DirtyBatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotStamp {
    pub identity: SnapshotIdentity,
    pub batch: Option<BatchStamp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryStamp {
    pub id: BoundaryId,
    pub kind: BoundaryKind,
    pub new_trigger: bool,
    pub identity: BoundaryIdentity,
    pub policy_revision: String,
    pub toolchain_revision: String,
    pub snapshot: Option<SnapshotStamp>,
}

/// A schedule has no PASS/blocker disposition. Required due work remains
/// incomplete until a later execution/reporting surface supplies measurements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanGapReason {
    LedgerUnresolved,
    ImpactLedgerMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanGap {
    pub reason: PlanGapReason,
    pub unresolved: Vec<UnresolvedPart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulePlan {
    pub boundary: BoundaryStamp,
    pub actions: Vec<ScheduleAction>,
    pub required_incomplete: Vec<usize>,
    pub plan_gaps: Vec<PlanGap>,
}

impl SchedulePlan {
    pub fn is_incomplete(&self) -> bool {
        !self.required_incomplete.is_empty() || !self.plan_gaps.is_empty()
    }
}

pub struct ScheduleRequest<'a> {
    pub ledger: &'a ObligationLedger,
    pub impact: &'a ImpactPlan<'a>,
    pub timings: &'a [ObligationTiming],
    pub wake_registrations: &'a [WakeRegistration],
    pub boundary: ScheduleBoundary<'a>,
    pub grant: Option<ExecutionGrant>,
}

/// Derive a pure action graph for the supplied ledger and one exact boundary.
/// No report input exists, so a caller's old report can never cause reuse/join.
pub fn derive(request: ScheduleRequest<'_>) -> SchedulePlan {
    let boundary_stamp = stamp_boundary(&request.boundary);
    let boundary_issue = boundary_issue(request.ledger, &request.boundary);
    let impact_identity_matches = std::ptr::eq(
        request.impact.ledger_unresolved,
        request.ledger.unresolved.as_slice(),
    );
    let ledger_unresolved = !request.ledger.unresolved.is_empty() || !impact_identity_matches;
    let mut actions = Vec::with_capacity(request.ledger.obligations.len());
    let mut required_incomplete = Vec::new();
    let mut plan_gaps = Vec::new();
    if !request.ledger.unresolved.is_empty() {
        plan_gaps.push(PlanGap {
            reason: PlanGapReason::LedgerUnresolved,
            unresolved: request.ledger.unresolved.clone(),
        });
    }
    if !impact_identity_matches {
        plan_gaps.push(PlanGap {
            reason: PlanGapReason::ImpactLedgerMismatch,
            unresolved: Vec::new(),
        });
    }

    for (index, obligation) in request.ledger.obligations.iter().enumerate() {
        let timing = unique_timing(request.timings, index);
        let due = timing.is_none_or(|timing| {
            matches!(&obligation.deadline, &Deadline::BeforeExecution)
                || request.boundary.id.sequence >= timing.due_at.sequence
        });
        let impact = exact_impact(request.impact, obligation, index, impact_identity_matches);
        let target = action_target(obligation, impact);
        let cost_tier = cost_tier(impact);
        let consumer_owner = established_consumer(obligation);

        let action = if obligation.applicability == Applicability::NotApplicable {
            ScheduleAction {
                obligation_index: index,
                kind: ActionKind::Skip,
                reason: ActionReason::ProvenNotApplicable,
                target,
                owner: None,
                wake_boundary: None,
                cost_tier: CostTier::Observe,
                prerequisites: vec![Prerequisite::ProvenNotApplicable],
                execute_eligibility: ExecuteEligibility::NotAnExecution,
                description: None,
            }
        } else if obligation.class == ObligationClass::Required && boundary_issue.is_some() {
            gap_action(
                index,
                obligation,
                target,
                cost_tier,
                boundary_issue
                    .clone()
                    .expect("boundary issue checked above"),
                vec![
                    Prerequisite::CurrentSnapshot,
                    Prerequisite::BatchSnapshotMatch,
                ],
                consumer_owner,
            )
        } else if timing.is_none() {
            gap_action(
                index,
                obligation,
                target,
                cost_tier,
                ActionReason::MissingOrAmbiguousTiming,
                vec![Prerequisite::DueAtBoundary],
                consumer_owner,
            )
        } else if !due {
            let Some(timing) = timing else {
                unreachable!("timing checked above");
            };
            let owner = timing
                .owner
                .as_deref()
                .map(str::trim)
                .filter(|owner| !owner.is_empty());
            if owner.is_none() {
                gap_action(
                    index,
                    obligation,
                    target,
                    cost_tier,
                    ActionReason::MissingWakeOwner,
                    vec![Prerequisite::WakeOwner],
                    consumer_owner,
                )
            } else if timing.due_at.label.trim().is_empty()
                || timing.due_at.sequence <= request.boundary.id.sequence
            {
                gap_action(
                    index,
                    obligation,
                    target,
                    cost_tier,
                    ActionReason::InvalidWakeBoundary,
                    vec![Prerequisite::FutureWakeBoundary],
                    consumer_owner,
                )
            } else if !consumer_owner.as_deref().is_some_and(|consumer| {
                owner.is_some_and(|owner| {
                    wake_is_registered(request.wake_registrations, &timing.due_at, owner, consumer)
                })
            }) {
                gap_action(
                    index,
                    obligation,
                    target,
                    cost_tier,
                    ActionReason::UnsupportedWake,
                    vec![
                        Prerequisite::FutureWakeBoundary,
                        Prerequisite::WakeOwner,
                        Prerequisite::SupportedWakeConsumer,
                    ],
                    consumer_owner,
                )
            } else {
                ScheduleAction {
                    obligation_index: index,
                    kind: ActionKind::Defer,
                    reason: ActionReason::NotDueYet,
                    target,
                    owner: owner.map(str::to_owned),
                    wake_boundary: Some(timing.due_at.clone()),
                    cost_tier,
                    prerequisites: vec![
                        Prerequisite::FutureWakeBoundary,
                        Prerequisite::WakeOwner,
                        Prerequisite::SupportedWakeConsumer,
                    ],
                    execute_eligibility: ExecuteEligibility::NotAnExecution,
                    description: None,
                }
            }
        } else if obligation.class == ObligationClass::Advisory {
            advisory_action(index, obligation, target, cost_tier, consumer_owner)
        } else {
            required_action(
                index,
                obligation,
                target,
                cost_tier,
                impact,
                ledger_unresolved,
                boundary_issue.clone(),
                &request.boundary,
                request.grant.as_ref(),
                consumer_owner,
            )
        };

        if obligation.class == ObligationClass::Required
            && obligation.applicability != Applicability::NotApplicable
            && ((due && action.kind == ActionKind::Run) || action.kind == ActionKind::ReportGap)
        {
            required_incomplete.push(index);
        }
        actions.push(action);
    }

    SchedulePlan {
        boundary: boundary_stamp,
        actions,
        required_incomplete,
        plan_gaps,
    }
}

fn stamp_boundary(boundary: &ScheduleBoundary<'_>) -> BoundaryStamp {
    let snapshot = match boundary.input {
        BoundaryInput::Missing => None,
        BoundaryInput::Snapshot(snapshot) => Some(SnapshotStamp {
            identity: SnapshotIdentity::from(snapshot),
            batch: None,
        }),
        BoundaryInput::Batch {
            key,
            batch,
            snapshot,
        } => Some(SnapshotStamp {
            identity: SnapshotIdentity::from(snapshot),
            batch: Some(BatchStamp {
                key: key.clone(),
                batch: batch.clone(),
            }),
        }),
    };
    BoundaryStamp {
        id: boundary.id.clone(),
        kind: boundary.kind,
        new_trigger: boundary.new_trigger,
        identity: boundary.identity.clone(),
        policy_revision: boundary.policy_revision.to_owned(),
        toolchain_revision: boundary.toolchain_revision.to_owned(),
        snapshot,
    }
}

fn boundary_issue(
    ledger: &ObligationLedger,
    boundary: &ScheduleBoundary<'_>,
) -> Option<ActionReason> {
    if boundary.identity.ledger != ledger.identity {
        return Some(ActionReason::LedgerIdentityMismatch);
    }
    match boundary.input {
        BoundaryInput::Missing => {
            if boundary.identity.batch_key.is_some()
                || boundary.identity.batch.is_some()
                || boundary.identity.snapshot.is_some()
            {
                Some(ActionReason::BoundaryIdentityMismatch)
            } else {
                Some(ActionReason::MissingSnapshot)
            }
        }
        BoundaryInput::Snapshot(snapshot) => {
            if boundary.identity.batch_key.is_some()
                || boundary.identity.batch.is_some()
                || boundary.identity.snapshot.as_ref() != Some(&SnapshotIdentity::from(snapshot))
            {
                Some(ActionReason::BoundaryIdentityMismatch)
            } else if snapshot.state != SnapshotState::Available {
                Some(ActionReason::SnapshotUnavailable)
            } else if boundary.kind == BoundaryKind::Handoff {
                Some(ActionReason::HandoffRequiresBatch)
            } else if !ledger_snapshot_matches(ledger, snapshot) {
                Some(ActionReason::LedgerIdentityMismatch)
            } else {
                None
            }
        }
        BoundaryInput::Batch {
            key,
            batch,
            snapshot,
        } => {
            if boundary.identity.batch_key.as_ref() != Some(key) {
                Some(ActionReason::BoundaryIdentityMismatch)
            } else if boundary.identity.batch.as_ref() != Some(batch) {
                Some(ActionReason::BatchContentMismatch)
            } else if boundary.identity.snapshot.as_ref() != Some(&SnapshotIdentity::from(snapshot))
            {
                Some(ActionReason::SnapshotMismatch)
            } else if snapshot.state != SnapshotState::Available {
                Some(ActionReason::SnapshotUnavailable)
            } else if key.generation != snapshot.generation {
                Some(ActionReason::SnapshotMismatch)
            } else if !ledger_snapshot_matches(ledger, snapshot)
                || !ledger_batch_matches(ledger, key)
            {
                Some(ActionReason::LedgerIdentityMismatch)
            } else {
                None
            }
        }
    }
}

fn ledger_snapshot_matches(ledger: &ObligationLedger, snapshot: &Snapshot) -> bool {
    let Some(head) = ledger.identity.head.as_ref() else {
        return false;
    };
    ledger.identity.repository.is_some()
        && ledger.identity.worktree.is_some()
        && ledger.identity.view.is_some()
        && snapshot.head_oid.as_deref() == Some(head.value.0.as_str())
}

fn ledger_batch_matches(ledger: &ObligationLedger, key: &BatchKey) -> bool {
    let Some(worktree) = ledger.identity.worktree.as_ref() else {
        return false;
    };
    ledger.identity.repository.is_some()
        && ledger.identity.view.is_some()
        && key.worktree_id == worktree.value.0
}

fn wake_is_registered(
    registrations: &[WakeRegistration],
    boundary: &BoundaryId,
    owner: &str,
    consumer: &str,
) -> bool {
    registrations.iter().any(|registration| {
        registration.boundary == *boundary
            && registration.owner.trim() == owner
            && registration.consumer.trim() == consumer
    })
}

fn unique_timing(timings: &[ObligationTiming], index: usize) -> Option<&ObligationTiming> {
    let mut matches = timings
        .iter()
        .filter(|timing| timing.obligation_index == index);
    let timing = matches.next()?;
    matches.next().is_none().then_some(timing)
}

fn exact_impact<'a>(
    plan: &'a ImpactPlan<'a>,
    obligation: &Obligation,
    index: usize,
    ledger_identity_matches: bool,
) -> Option<&'a ObligationImpact<'a>> {
    if !ledger_identity_matches {
        return None;
    }
    let mut matches = plan.obligations.iter().filter(|impact| {
        impact.obligation_index == index && std::ptr::eq(impact.obligation, obligation)
    });
    let impact = matches.next()?;
    matches.next().is_none().then_some(impact)
}

fn action_target(obligation: &Obligation, impact: Option<&ObligationImpact<'_>>) -> ActionTarget {
    match impact.map(|impact| &impact.selection) {
        Some(ScopeSelection::Targets(targets)) => ActionTarget::Selected(targets.clone()),
        Some(ScopeSelection::Original) | None => ActionTarget::Obligation(obligation.scope.clone()),
    }
}

fn cost_tier(impact: Option<&ObligationImpact<'_>>) -> CostTier {
    use super::impact::ScopeGranularity;
    match impact.and_then(|impact| impact.granularity) {
        Some(ScopeGranularity::ChangedLines | ScopeGranularity::FileLocal) => CostTier::Feedback,
        Some(ScopeGranularity::DependencyClosure | ScopeGranularity::TypeRoot) => CostTier::Verify,
        Some(
            ScopeGranularity::WholeTree
            | ScopeGranularity::Stage
            | ScopeGranularity::History
            | ScopeGranularity::CandidateReview,
        ) => CostTier::Assure,
        None => CostTier::Verify,
    }
}

fn established_consumer(obligation: &Obligation) -> Option<String> {
    obligation
        .consumer
        .delegated_to
        .as_deref()
        .or(obligation.consumer.gate.as_deref())
        .map(str::trim)
        .filter(|consumer| !consumer.is_empty())
        .map(str::to_owned)
}

fn advisory_action(
    index: usize,
    obligation: &Obligation,
    target: ActionTarget,
    cost_tier: CostTier,
    consumer: Option<String>,
) -> ScheduleAction {
    let Some(owner) = consumer else {
        return gap_action(
            index,
            obligation,
            target,
            cost_tier,
            ActionReason::MissingConsumer,
            vec![Prerequisite::EstablishedConsumer],
            None,
        );
    };
    let (kind, reason, description) = if obligation.source.kind == SourceKind::HeadProposal {
        (
            ActionKind::RequestReview,
            ActionReason::BaseAuthorityReview,
            format!(
                "Review proposal at {}: {}",
                obligation.source.locator, obligation.explanation
            ),
        )
    } else {
        (
            ActionKind::Guide,
            ActionReason::AdvisoryGuidance,
            format!("{}: {}", obligation.source.locator, obligation.explanation),
        )
    };
    ScheduleAction {
        obligation_index: index,
        kind,
        reason,
        target,
        owner: Some(owner),
        wake_boundary: None,
        cost_tier,
        prerequisites: vec![Prerequisite::EstablishedConsumer],
        execute_eligibility: ExecuteEligibility::NotAnExecution,
        description: Some(description),
    }
}

#[allow(clippy::too_many_arguments)]
fn required_action(
    index: usize,
    obligation: &Obligation,
    target: ActionTarget,
    cost_tier: CostTier,
    impact: Option<&ObligationImpact<'_>>,
    ledger_unresolved: bool,
    boundary_issue: Option<ActionReason>,
    boundary: &ScheduleBoundary<'_>,
    grant: Option<&ExecutionGrant>,
    consumer: Option<String>,
) -> ScheduleAction {
    let (reason, prerequisites) = if obligation.applicability == Applicability::Unknown {
        (
            ActionReason::UnknownApplicability,
            vec![Prerequisite::KnownApplicability],
        )
    } else if impact.is_none() {
        (
            ActionReason::ImpactUnavailable,
            vec![Prerequisite::CompleteImpact],
        )
    } else if impact.is_some_and(|impact| {
        impact.disposition == ImpactDisposition::Gap
            || impact.disposition == ImpactDisposition::NotApplicable
    }) {
        (ActionReason::ImpactGap, vec![Prerequisite::CompleteImpact])
    } else if ledger_unresolved {
        (
            ActionReason::LedgerUnresolved,
            vec![Prerequisite::ResolvedLedger],
        )
    } else if let Some(reason) = boundary_issue {
        (
            reason,
            vec![
                Prerequisite::CurrentSnapshot,
                Prerequisite::BatchSnapshotMatch,
            ],
        )
    } else if boundary.kind == BoundaryKind::ReadOnly {
        (
            ActionReason::ReadOnlyBoundary,
            vec![Prerequisite::NonReadOnlyBoundary],
        )
    } else if grant.is_none() {
        (
            ActionReason::MissingExecutionGrant,
            vec![Prerequisite::CurrentExecutionGrant],
        )
    } else {
        let grant = grant.expect("checked above");
        if grant.owner.trim().is_empty()
            || grant.policy_revision != boundary.policy_revision
            || grant.toolchain_revision != boundary.toolchain_revision
            || boundary.policy_revision.trim().is_empty()
            || boundary.toolchain_revision.trim().is_empty()
        {
            (
                ActionReason::StaleExecutionGrant,
                vec![Prerequisite::CurrentExecutionGrant],
            )
        } else {
            return ScheduleAction {
                obligation_index: index,
                kind: ActionKind::Run,
                reason: ActionReason::RequiredDue,
                target,
                owner: Some(grant.owner.clone()),
                wake_boundary: None,
                cost_tier,
                prerequisites: vec![
                    Prerequisite::DueAtBoundary,
                    Prerequisite::KnownApplicability,
                    Prerequisite::CompleteImpact,
                    Prerequisite::ResolvedLedger,
                    Prerequisite::CurrentSnapshot,
                    Prerequisite::CurrentExecutionGrant,
                ],
                execute_eligibility: ExecuteEligibility::Eligible,
                description: None,
            };
        }
    };
    gap_action(
        index,
        obligation,
        target,
        cost_tier,
        reason,
        prerequisites,
        consumer,
    )
}

fn gap_action(
    index: usize,
    obligation: &Obligation,
    target: ActionTarget,
    cost_tier: CostTier,
    reason: ActionReason,
    prerequisites: Vec<Prerequisite>,
    owner: Option<String>,
) -> ScheduleAction {
    let execute_eligibility = if obligation.class == ObligationClass::Required {
        ExecuteEligibility::Ineligible(reason.clone())
    } else {
        ExecuteEligibility::NotAnExecution
    };
    ScheduleAction {
        obligation_index: index,
        kind: ActionKind::ReportGap,
        reason,
        target,
        owner,
        wake_boundary: None,
        cost_tier,
        prerequisites,
        execute_eligibility,
        description: None,
    }
}
#[cfg(test)]
mod tests;
