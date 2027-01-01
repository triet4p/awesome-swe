use super::*;
use crate::planning::impact::{ImpactDisposition, ImpactPlan, ObligationImpact, ScopeGranularity};
use crate::planning::obligations::{
    Consumer, ContextSource, Deadline, KnowledgeDomain, LedgerChangedSet, LedgerIdentity,
    LedgerPhase, ObligationSource, Provenanced, RepositoryId, RevisionId, UnresolvedPart,
    UnresolvedReason, ViewId, WorktreeId,
};
use swe_model::observer::{ReadScope, ReadScopeCompleteness, ReadScopeKind, SnapshotView};

fn obligation(
    class: ObligationClass,
    applicability: Applicability,
    source_kind: SourceKind,
    consumer: Consumer,
) -> Obligation {
    Obligation {
        rule_id: Some("rule-x".into()),
        version: Some(1),
        rule_kind: Some("check".into()),
        axis: None,
        source: ObligationSource {
            kind: source_kind,
            locator: "rules/rule-x.toml".into(),
            revision: None,
            scope_ref: None,
        },
        view: None,
        candidate: None,
        scope: ObligationScope::Targets(vec!["src/lib.rs".into()]),
        applicability,
        class,
        consumer,
        deadline: Deadline::CallerDefined("contract boundary".into()),
        explanation: "verify the declared contract".into(),
    }
}

fn ledger(obligations: Vec<Obligation>) -> ObligationLedger {
    ObligationLedger {
        phase: LedgerPhase::BeforeExecution,
        identity: LedgerIdentity {
            repository: Some(Provenanced {
                value: RepositoryId::from("repo-1"),
                source: ContextSource::GitMetadata,
            }),
            worktree: Some(Provenanced {
                value: WorktreeId::from("wt"),
                source: ContextSource::GitWorktree,
            }),
            view: Some(Provenanced {
                value: ViewId::from("view-1"),
                source: ContextSource::Caller,
            }),
            base: None,
            head: Some(Provenanced {
                value: RevisionId::from("a".repeat(40)),
                source: ContextSource::GitMetadata,
            }),
            scope_ref: None,
            work_id: None,
            attempt_id: None,
        },
        changed_set: LedgerChangedSet::Missing,
        obligations,
        unresolved: Vec::new(),
        contract_facts: Vec::new(),
    }
}

fn impact_for<'a>(ledger: &'a ObligationLedger) -> ImpactPlan<'a> {
    ImpactPlan {
        obligations: ledger
            .obligations
            .iter()
            .enumerate()
            .map(|(index, obligation)| ObligationImpact {
                obligation_index: index,
                obligation,
                granularity: Some(ScopeGranularity::FileLocal),
                selection: ScopeSelection::Targets(vec![ScopeTarget::File("src/lib.rs".into())]),
                roots: Vec::new(),
                disposition: ImpactDisposition::Preserved,
            })
            .collect(),
        gaps: Vec::new(),
        ledger_unresolved: &ledger.unresolved,
    }
}

fn snapshot(generation: u64, state: SnapshotState) -> Snapshot {
    Snapshot {
        generation,
        state,
        head_ref: (state == SnapshotState::Available).then(|| "HEAD".into()),
        head_oid: (state == SnapshotState::Available).then(|| "a".repeat(40)),
        index_oid: (state == SnapshotState::Available).then(|| "b".repeat(40)),
        digest: (state == SnapshotState::Available).then(|| "c".repeat(64)),
        read_scope: (state == SnapshotState::Available).then_some(ReadScope {
            kind: ReadScopeKind::WholeView,
            paths: Vec::new(),
            completeness: ReadScopeCompleteness::Complete,
        }),
        unavailable_reason: (state != SnapshotState::Available)
            .then(|| "snapshot unavailable".into()),
    }
}

fn boundary<'a>(
    ledger: &ObligationLedger,
    sequence: u64,
    kind: BoundaryKind,
    new_trigger: bool,
    input: BoundaryInput<'a>,
) -> ScheduleBoundary<'a> {
    let (batch_key, batch, snapshot) = match input {
        BoundaryInput::Missing => (None, None, None),
        BoundaryInput::Snapshot(snapshot) => (None, None, Some(SnapshotIdentity::from(snapshot))),
        BoundaryInput::Batch {
            key,
            batch,
            snapshot,
        } => (
            Some(key.clone()),
            Some(batch.clone()),
            Some(SnapshotIdentity::from(snapshot)),
        ),
    };
    ScheduleBoundary {
        id: BoundaryId {
            sequence,
            label: format!("boundary-{sequence}"),
        },
        kind,
        new_trigger,
        identity: BoundaryIdentity {
            ledger: ledger.identity.clone(),
            batch_key,
            batch,
            snapshot,
        },
        input,
        policy_revision: "policy-v1",
        toolchain_revision: "tool-v1",
    }
}

fn grant() -> ExecutionGrant {
    ExecutionGrant {
        owner: "trusted-runner".into(),
        policy_revision: "policy-v1".into(),
        toolchain_revision: "tool-v1".into(),
    }
}

fn timing(index: usize, due_sequence: u64, owner: Option<&str>) -> ObligationTiming {
    ObligationTiming {
        obligation_index: index,
        due_at: BoundaryId {
            sequence: due_sequence,
            label: format!("due-{due_sequence}"),
        },
        owner: owner.map(str::to_owned),
    }
}

fn required_ledger() -> ObligationLedger {
    ledger(vec![obligation(
        ObligationClass::Required,
        Applicability::Applicable,
        SourceKind::BaseAuthority,
        Consumer {
            gate: Some("integration gate".into()),
            delegated_to: None,
        },
    )])
}

#[test]
fn read_only_due_check_does_not_auto_run_but_remains_incomplete() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(4, SnapshotState::Available);
    let timings = [timing(0, 2, Some("policy owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            4,
            BoundaryKind::ReadOnly,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::ReadOnlyBoundary);
    assert_eq!(
        plan.actions[0].execute_eligibility,
        ExecuteEligibility::Ineligible(ActionReason::ReadOnlyBoundary)
    );
    assert!(plan.is_incomplete());
    assert_eq!(plan.required_incomplete, vec![0]);
}

#[test]
fn due_obligation_is_evaluated_without_a_new_trigger() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(8, SnapshotState::Available);
    let timings = [timing(0, 3, Some("policy owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            8,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: Some(grant()),
    });

    assert!(!plan.boundary.new_trigger);
    assert_eq!(plan.actions[0].kind, ActionKind::Run);
    assert_eq!(
        plan.actions[0].execute_eligibility,
        ExecuteEligibility::Eligible
    );
    assert!(
        plan.is_incomplete(),
        "a planned run is not an observed measurement"
    );
}

#[test]
fn before_execution_deadline_cannot_be_deferred() {
    let mut ledger = required_ledger();
    ledger.obligations[0].deadline = Deadline::BeforeExecution;
    let impact = impact_for(&ledger);
    let snapshot = snapshot(2, SnapshotState::Available);
    let timings = [timing(0, 5, Some("assigned worker"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            2,
            BoundaryKind::Trigger,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::Run);
    assert_eq!(plan.actions[0].reason, ActionReason::RequiredDue);
    assert!(plan.is_incomplete());
}

#[test]
fn deferred_action_has_a_future_wake_boundary_and_owner() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(2, SnapshotState::Available);
    let timings = [timing(0, 5, Some("assigned worker"))];
    let wake_registrations = [WakeRegistration {
        boundary: timings[0].due_at.clone(),
        owner: "assigned worker".into(),
        consumer: "integration gate".into(),
    }];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &wake_registrations,
        boundary: boundary(
            &ledger,
            2,
            BoundaryKind::Trigger,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: None,
    });

    let action = &plan.actions[0];
    assert_eq!(action.kind, ActionKind::Defer);
    assert_eq!(action.owner.as_deref(), Some("assigned worker"));
    assert_eq!(
        action.wake_boundary.as_ref().map(|wake| wake.sequence),
        Some(5)
    );
    assert!(!plan.is_incomplete());
}

#[test]
fn defer_without_an_owner_becomes_a_gap() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(2, SnapshotState::Available);
    let timings = [timing(0, 5, None)];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            2,
            BoundaryKind::Trigger,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: None,
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::MissingWakeOwner);
    assert!(plan.actions[0].wake_boundary.is_none());
    assert!(
        plan.is_incomplete(),
        "an unsupported wake leaves required work unresolved"
    );
}

#[test]
fn defer_requires_registered_boundary_and_consumer() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(2, SnapshotState::Available);
    let timings = [timing(0, 5, Some("assigned worker"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            2,
            BoundaryKind::Trigger,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: None,
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::UnsupportedWake);
    assert!(plan.is_incomplete());
}

#[test]
fn impact_gap_keeps_due_required_obligation_incomplete() {
    let ledger = required_ledger();
    let mut impact = impact_for(&ledger);
    impact.obligations[0].disposition = ImpactDisposition::Gap;
    impact.obligations[0].selection = ScopeSelection::Original;
    let snapshot = snapshot(5, SnapshotState::Available);
    let timings = [timing(0, 1, Some("policy owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            5,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::ImpactGap);
    assert!(plan.is_incomplete());
}

#[test]
fn overdue_required_obligation_without_measurement_is_a_gap() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(9, SnapshotState::Stale);
    let timings = [timing(0, 3, Some("policy owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            9,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::SnapshotUnavailable);
    assert!(plan.is_incomplete());
}

#[test]
fn snapshot_generation_mismatch_cannot_schedule_a_run() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(10, SnapshotState::Available);
    let key = BatchKey {
        context_id: "ctx".into(),
        worktree_id: "wt".into(),
        view: SnapshotView::Worktree,
        generation: 9,
    };
    let batch = DirtyBatch::default();
    let timings = [timing(0, 1, Some("policy owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            10,
            BoundaryKind::Trigger,
            true,
            BoundaryInput::Batch {
                key: &key,
                batch: &batch,
                snapshot: &snapshot,
            },
        ),
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::SnapshotMismatch);
    assert!(plan.is_incomplete());
}

#[test]
fn policy_or_toolchain_change_invalidates_the_execution_grant() {
    for (policy_revision, toolchain_revision) in
        [("policy-v2", "tool-v1"), ("policy-v1", "tool-v2")]
    {
        let ledger = required_ledger();
        let impact = impact_for(&ledger);
        let snapshot = snapshot(6, SnapshotState::Available);
        let timings = [timing(0, 1, Some("policy owner"))];
        let mut boundary = boundary(
            &ledger,
            6,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Snapshot(&snapshot),
        );
        boundary.policy_revision = policy_revision;
        boundary.toolchain_revision = toolchain_revision;

        let plan = derive(ScheduleRequest {
            ledger: &ledger,
            impact: &impact,
            timings: &timings,
            wake_registrations: &[],
            boundary,
            grant: Some(grant()),
        });

        assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
        assert_eq!(plan.actions[0].reason, ActionReason::StaleExecutionGrant);
        assert!(plan.is_incomplete());
    }
}

#[test]
fn advisory_review_request_has_description_and_consumer_not_a_verdict() {
    let ledger = ledger(vec![obligation(
        ObligationClass::Advisory,
        Applicability::Applicable,
        SourceKind::HeadProposal,
        Consumer {
            gate: None,
            delegated_to: Some("base-authority reviewer".into()),
        },
    )]);
    let impact = impact_for(&ledger);
    let snapshot = snapshot(4, SnapshotState::Available);
    let timings = [timing(0, 1, Some("task owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            4,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: None,
    });

    let action = &plan.actions[0];
    assert_eq!(action.kind, ActionKind::RequestReview);
    assert_eq!(action.reason, ActionReason::BaseAuthorityReview);
    assert_eq!(action.owner.as_deref(), Some("base-authority reviewer"));
    assert!(
        action
            .description
            .as_deref()
            .is_some_and(|text| !text.is_empty())
    );
    assert_eq!(
        action.execute_eligibility,
        ExecuteEligibility::NotAnExecution
    );
    assert!(!plan.is_incomplete());
}

#[test]
fn advisory_guidance_does_not_create_required_incompleteness() {
    let ledger = ledger(vec![obligation(
        ObligationClass::Advisory,
        Applicability::Applicable,
        SourceKind::LocalProposal,
        Consumer {
            gate: Some("task owner".into()),
            delegated_to: None,
        },
    )]);
    let impact = impact_for(&ledger);
    let snapshot = snapshot(4, SnapshotState::Available);
    let timings = [timing(0, 1, Some("task owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            4,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: None,
    });

    assert_eq!(plan.actions[0].kind, ActionKind::Guide);
    assert!(plan.actions[0].description.is_some());
    assert_eq!(plan.actions[0].owner.as_deref(), Some("task owner"));
    assert_eq!(
        plan.actions[0].execute_eligibility,
        ExecuteEligibility::NotAnExecution
    );
    assert!(!plan.is_incomplete());
}

#[test]
fn empty_ledger_with_unresolved_required_knowledge_is_incomplete() {
    let mut ledger = ledger(Vec::new());
    ledger.unresolved.push(UnresolvedPart {
        domain: KnowledgeDomain::CatalogAuthority,
        source: None,
        reason: UnresolvedReason::MissingContext,
        detail: "required authority is unresolved".into(),
    });
    let impact = impact_for(&ledger);

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &[],
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            1,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Missing,
        ),
        grant: None,
    });

    assert!(plan.actions.is_empty());
    assert_eq!(plan.plan_gaps.len(), 1);
    assert_eq!(plan.plan_gaps[0].reason, PlanGapReason::LedgerUnresolved);
    assert_eq!(plan.plan_gaps[0].unresolved, ledger.unresolved);
    assert!(plan.is_incomplete());
}

#[test]
fn delegated_action_without_a_consumer_is_a_gap() {
    let ledger = ledger(vec![obligation(
        ObligationClass::Advisory,
        Applicability::Applicable,
        SourceKind::HeadProposal,
        Consumer::default(),
    )]);
    let impact = impact_for(&ledger);
    let timings = [timing(0, 1, Some("task owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            2,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Missing,
        ),
        grant: None,
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::MissingConsumer);
    assert!(plan.actions[0].description.is_none());
    assert!(!plan.is_incomplete());
}
mod identity;
