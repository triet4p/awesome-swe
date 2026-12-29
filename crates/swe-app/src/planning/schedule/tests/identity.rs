use super::*;
use crate::observer::{CallerBindingIdentity, ReconciliationReason, SourceBoundary};

#[test]
fn same_generation_snapshot_with_different_full_identity_is_a_gap() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(6, SnapshotState::Available);
    let mut expected = snapshot.clone();
    expected.index_oid = Some("d".repeat(40));
    expected.digest = Some("e".repeat(64));
    let timings = [timing(0, 1, Some("policy owner"))];
    let mut boundary = boundary(
        &ledger,
        6,
        BoundaryKind::Deadline,
        false,
        BoundaryInput::Snapshot(&snapshot),
    );
    boundary.identity.snapshot = Some(SnapshotIdentity::from(&expected));

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary,
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(
        plan.actions[0].reason,
        ActionReason::BoundaryIdentityMismatch
    );
    assert!(plan.is_incomplete());
}

#[test]
fn available_snapshot_head_must_match_ledger_identity() {
    let mut ledger = required_ledger();
    ledger.identity.head.as_mut().unwrap().value = RevisionId::from("d".repeat(40));
    let impact = impact_for(&ledger);
    let snapshot = snapshot(6, SnapshotState::Available);
    let timings = [timing(0, 1, Some("policy owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            6,
            BoundaryKind::Deadline,
            false,
            BoundaryInput::Snapshot(&snapshot),
        ),
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::LedgerIdentityMismatch);
    assert!(plan.is_incomplete());
}

#[test]
fn batch_context_identity_must_match_the_caller_binding() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(6, SnapshotState::Available);
    let key = BatchKey {
        context_id: "ctx".into(),
        worktree_id: "wt".into(),
        view: SnapshotView::Worktree,
        generation: 6,
    };
    let batch = DirtyBatch::default();
    let timings = [timing(0, 1, Some("policy owner"))];
    let mut boundary = boundary(
        &ledger,
        6,
        BoundaryKind::Handoff,
        false,
        BoundaryInput::Batch {
            key: &key,
            batch: &batch,
            snapshot: &snapshot,
        },
    );
    boundary.identity.batch_key.as_mut().unwrap().context_id = "other-context".into();

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary,
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(
        plan.actions[0].reason,
        ActionReason::BoundaryIdentityMismatch
    );
    assert!(plan.is_incomplete());
}

#[test]
fn same_batch_key_with_different_dirty_contents_is_a_gap() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(6, SnapshotState::Available);
    let key = BatchKey {
        context_id: "ctx".into(),
        worktree_id: "wt".into(),
        view: SnapshotView::Worktree,
        generation: 6,
    };
    let mut batch = DirtyBatch::default();
    batch.dirty_paths.insert("src/actual.rs".into());
    let timings = [timing(0, 1, Some("policy owner"))];
    let mut boundary = boundary(
        &ledger,
        6,
        BoundaryKind::Handoff,
        false,
        BoundaryInput::Batch {
            key: &key,
            batch: &batch,
            snapshot: &snapshot,
        },
    );
    boundary
        .identity
        .batch
        .as_mut()
        .unwrap()
        .dirty_paths
        .clear();

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary,
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::ReportGap);
    assert_eq!(plan.actions[0].reason, ActionReason::BatchContentMismatch);
    assert_eq!(
        plan.boundary
            .snapshot
            .as_ref()
            .unwrap()
            .batch
            .as_ref()
            .unwrap()
            .batch,
        batch
    );
    assert!(plan.is_incomplete());
}

#[test]
fn matching_handoff_batch_stamps_full_dirty_and_consumer_identity() {
    let ledger = required_ledger();
    let impact = impact_for(&ledger);
    let snapshot = snapshot(12, SnapshotState::Available);
    let key = BatchKey {
        context_id: "ctx".into(),
        worktree_id: "wt".into(),
        view: SnapshotView::Worktree,
        generation: 12,
    };
    let caller = CallerBindingIdentity {
        work_id: "task-1".into(),
        attempt_id: "attempt-1".into(),
    };
    let mut batch = DirtyBatch::default();
    batch.dirty_paths.insert("src/lib.rs".into());
    batch.caller_bindings.insert(caller.clone());
    batch.source_boundaries.insert(SourceBoundary {
        producer_id: "producer-1".into(),
        session_id: "session-1".into(),
        actor_id: "actor-1".into(),
        caller_binding: Some(caller),
    });
    batch
        .reconciliation_reasons
        .insert(ReconciliationReason::ProducerRequestedReconciliation);
    let timings = [timing(0, 7, Some("policy owner"))];

    let plan = derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: boundary(
            &ledger,
            12,
            BoundaryKind::Handoff,
            false,
            BoundaryInput::Batch {
                key: &key,
                batch: &batch,
                snapshot: &snapshot,
            },
        ),
        grant: Some(grant()),
    });

    assert_eq!(plan.actions[0].kind, ActionKind::Run);
    assert_eq!(plan.boundary.identity.batch_key.as_ref(), Some(&key));
    assert_eq!(plan.boundary.identity.batch.as_ref(), Some(&batch));
    let batch_stamp = plan
        .boundary
        .snapshot
        .as_ref()
        .unwrap()
        .batch
        .as_ref()
        .unwrap();
    assert_eq!(batch_stamp.key, key);
    assert_eq!(batch_stamp.batch, batch);
}
