use std::collections::BTreeSet;

use swe_model::observer::{
    Actor, CallerBinding, Capabilities, Completeness, Delivery, EventKind, ObservationContext,
    ObservationEnvelope, ObserverEvent, ReadScope, ReadScopeCompleteness, ReadScopeKind, Readiness,
    Session, Snapshot, SnapshotState, SnapshotView, Worktree,
};

use super::{
    ApplyDisposition, BatchKey, CallerBindingIdentity, ObserverReducer, ReconciliationReason,
};

fn envelope(
    producer_id: &str,
    event_id: &str,
    sequence: u64,
    generation: u64,
    path: &str,
) -> ObservationEnvelope {
    ObservationEnvelope {
        protocol: "aw-swe-observer/1".to_string(),
        message_type: "observation".to_string(),
        request_id: format!("request-{event_id}"),
        producer_id: producer_id.to_string(),
        capabilities: Capabilities {
            required: vec!["observer.events.v1".to_string()],
            optional: Vec::new(),
            readiness: Readiness::Ready,
            limitations: Vec::new(),
        },
        context: ObservationContext {
            context_id: "context-a".to_string(),
            worktree: Worktree {
                worktree_id: "worktree-main".to_string(),
                view: SnapshotView::Worktree,
            },
        },
        session: Session {
            session_id: format!("session-{producer_id}"),
            actor: Actor {
                actor_id: format!("actor-{producer_id}"),
                role: "worker".to_string(),
            },
        },
        caller_binding: Some(CallerBinding {
            work_id: "work-42".to_string(),
            attempt_id: "attempt-1".to_string(),
        }),
        delivery: Delivery {
            delivery_id: format!("delivery-{event_id}"),
            attempt: 1,
        },
        event: ObserverEvent {
            event_id: event_id.to_string(),
            sequence,
            generation,
            kind: EventKind::FilesChanged,
            path_hints: vec![path.to_string()],
            completeness: Completeness::Complete,
        },
        snapshot: Snapshot {
            generation,
            state: SnapshotState::Available,
            head_ref: Some("refs/heads/main".to_string()),
            head_oid: Some("a".repeat(40)),
            index_oid: Some("b".repeat(40)),
            digest: Some(format!("sha256:{}", "c".repeat(64))),
            read_scope: Some(ReadScope {
                kind: ReadScopeKind::WholeView,
                paths: Vec::new(),
                completeness: ReadScopeCompleteness::Complete,
            }),
            unavailable_reason: None,
        },
        extensions: Default::default(),
    }
}

fn batch_key(context_id: &str, generation: u64) -> BatchKey {
    BatchKey {
        context_id: context_id.to_string(),
        worktree_id: "worktree-main".to_string(),
        view: SnapshotView::Worktree,
        generation,
    }
}

fn paths(values: &[&str]) -> BTreeSet<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

#[test]
fn same_checkout_batch_unions_producers_without_cross_producer_ordering_or_duplicate_binding() {
    let mut reducer = ObserverReducer::default();
    let producer_a = envelope("producer-a", "event-a", 12, 4, "src/a.rs");
    let mut producer_b = envelope("producer-b", "event-b", 1, 4, "src/b.rs");
    producer_b.caller_binding = producer_a.caller_binding.clone();

    assert_eq!(
        reducer.apply_batch(&[producer_a, producer_b]),
        [ApplyDisposition::Applied, ApplyDisposition::Applied]
    );

    let batch = &reducer.batches()[&batch_key("context-a", 4)];
    assert_eq!(batch.dirty_paths, paths(&["src/a.rs", "src/b.rs"]));
    assert_eq!(batch.source_boundaries.len(), 2);
    assert_eq!(batch.caller_bindings.len(), 1);
    assert!(
        !batch
            .reconciliation_reasons
            .contains(&ReconciliationReason::SequenceGap)
    );
}

#[test]
fn quick_edits_accumulate_in_one_generation_without_reconciliation() {
    let mut reducer = ObserverReducer::default();
    let first = envelope("producer-a", "event-1", 1, 7, "src/one.rs");
    let second = envelope("producer-a", "event-2", 2, 7, "src/two.rs");

    assert_eq!(
        reducer.apply_batch(&[first, second]),
        [ApplyDisposition::Applied, ApplyDisposition::Applied]
    );

    assert_eq!(reducer.batches().len(), 1);
    let batch = &reducer.batches()[&batch_key("context-a", 7)];
    assert_eq!(batch.dirty_paths, paths(&["src/one.rs", "src/two.rs"]));
    assert!(!batch.requires_reconciliation());
}

#[test]
fn exact_delivery_retry_applies_once_even_when_delivery_attempt_changes() {
    let mut reducer = ObserverReducer::default();
    let original = envelope("producer-a", "event-1", 1, 2, "src/one.rs");
    let mut retry = original.clone();
    retry.request_id = "request-retry".to_string();
    retry.delivery.delivery_id = "delivery-retry".to_string();
    retry.delivery.attempt = 2;

    assert_eq!(reducer.apply(&original), ApplyDisposition::Applied);
    assert_eq!(reducer.apply(&retry), ApplyDisposition::Duplicate);

    let batch = &reducer.batches()[&batch_key("context-a", 2)];
    assert_eq!(batch.dirty_paths, paths(&["src/one.rs"]));
    assert_eq!(batch.source_boundaries.len(), 1);
    assert_eq!(batch.caller_bindings.len(), 1);
    assert!(batch.reconciliation_reasons.is_empty());
}

#[test]
fn conflicting_replay_marks_reconciliation_without_applying_its_changed_payload() {
    let mut reducer = ObserverReducer::default();
    let original = envelope("producer-a", "event-1", 1, 2, "src/original.rs");
    let mut conflict = original.clone();
    conflict.event.path_hints = vec!["src/conflicting.rs".to_string()];

    assert_eq!(reducer.apply(&original), ApplyDisposition::Applied);
    assert_eq!(reducer.apply(&conflict), ApplyDisposition::Conflict);

    let batch = &reducer.batches()[&batch_key("context-a", 2)];
    assert_eq!(batch.dirty_paths, paths(&["src/original.rs"]));
    assert!(
        batch
            .reconciliation_reasons
            .contains(&ReconciliationReason::ConflictingDuplicate)
    );
}

#[test]
fn sequence_gap_keeps_hints_from_both_sides_and_requires_reconciliation() {
    let mut reducer = ObserverReducer::default();
    let first = envelope("producer-a", "event-1", 1, 2, "src/before-gap.rs");
    let after_gap = envelope("producer-a", "event-3", 3, 2, "src/after-gap.rs");

    assert_eq!(reducer.apply(&first), ApplyDisposition::Applied);
    assert_eq!(reducer.apply(&after_gap), ApplyDisposition::Applied);

    let batch = &reducer.batches()[&batch_key("context-a", 2)];
    assert_eq!(
        batch.dirty_paths,
        paths(&["src/before-gap.rs", "src/after-gap.rs"])
    );
    assert!(
        batch
            .reconciliation_reasons
            .contains(&ReconciliationReason::SequenceGap)
    );
    assert!(batch.requires_reconciliation());
}

#[test]
fn attempt_change_keeps_streams_and_logical_bindings_distinct() {
    let mut reducer = ObserverReducer::default();
    let mut first_attempt = envelope("producer-a", "event-1", 8, 3, "src/attempt-one.rs");
    first_attempt.caller_binding.as_mut().unwrap().attempt_id = "attempt-1".to_string();
    let mut next_attempt = envelope("producer-a", "event-1", 1, 3, "src/attempt-two.rs");
    next_attempt.caller_binding.as_mut().unwrap().attempt_id = "attempt-2".to_string();

    assert_eq!(reducer.apply(&first_attempt), ApplyDisposition::Applied);
    assert_eq!(reducer.apply(&next_attempt), ApplyDisposition::Applied);

    let batch = &reducer.batches()[&batch_key("context-a", 3)];
    assert_eq!(
        batch.dirty_paths,
        paths(&["src/attempt-one.rs", "src/attempt-two.rs"])
    );
    assert_eq!(batch.source_boundaries.len(), 2);
    assert_eq!(
        batch.caller_bindings,
        BTreeSet::from([
            CallerBindingIdentity {
                work_id: "work-42".to_string(),
                attempt_id: "attempt-1".to_string(),
            },
            CallerBindingIdentity {
                work_id: "work-42".to_string(),
                attempt_id: "attempt-2".to_string(),
            },
        ])
    );
    assert!(batch.reconciliation_reasons.is_empty());
}

#[test]
fn late_generation_and_context_events_never_erase_newer_dirty_hints() {
    let mut reducer = ObserverReducer::default();
    let first_context = envelope("producer-a", "event-1", 1, 1, "src/old-first.rs");
    let newer_generation = envelope("producer-a", "event-2", 2, 2, "src/current.rs");
    let mut switched_context = envelope("producer-a", "event-3", 3, 1, "src/new-context.rs");
    switched_context.context.context_id = "context-b".to_string();
    let late_old_context = envelope("producer-a", "event-late", 1, 1, "src/late-old.rs");
    let forward_stale_context = envelope("producer-a", "event-return", 4, 1, "src/returned-old.rs");

    assert_eq!(reducer.apply(&first_context), ApplyDisposition::Applied);
    assert_eq!(reducer.apply(&newer_generation), ApplyDisposition::Applied);
    assert_eq!(reducer.apply(&switched_context), ApplyDisposition::Applied);
    assert_eq!(reducer.apply(&late_old_context), ApplyDisposition::Applied);
    assert_eq!(
        reducer.apply(&forward_stale_context),
        ApplyDisposition::Applied
    );

    let old_context = &reducer.batches()[&batch_key("context-a", 1)];
    assert_eq!(
        old_context.dirty_paths,
        paths(&["src/late-old.rs", "src/old-first.rs", "src/returned-old.rs",])
    );
    assert!(
        old_context
            .reconciliation_reasons
            .contains(&ReconciliationReason::LateEvent)
    );
    assert!(
        old_context
            .reconciliation_reasons
            .contains(&ReconciliationReason::StaleGeneration)
    );
    assert!(
        old_context
            .reconciliation_reasons
            .contains(&ReconciliationReason::StaleContext)
    );

    let newer = &reducer.batches()[&batch_key("context-a", 2)];
    assert_eq!(newer.dirty_paths, paths(&["src/current.rs"]));
    assert!(
        newer
            .reconciliation_reasons
            .contains(&ReconciliationReason::StaleContext)
    );
    let current_context = &reducer.batches()[&batch_key("context-b", 1)];
    assert_eq!(current_context.dirty_paths, paths(&["src/new-context.rs"]));
    assert!(
        current_context
            .reconciliation_reasons
            .contains(&ReconciliationReason::ContextChanged)
    );
}

#[test]
fn truncated_hints_and_stale_snapshot_preserve_dirty_paths_and_require_reconciliation() {
    let mut reducer = ObserverReducer::default();
    let mut event = envelope("producer-a", "event-1", 1, 2, "src/truncated.rs");
    event.event.completeness = Completeness::Truncated;
    event.snapshot.state = SnapshotState::Stale;
    event.snapshot.head_ref = None;
    event.snapshot.head_oid = None;
    event.snapshot.index_oid = None;
    event.snapshot.digest = None;
    event.snapshot.read_scope = None;
    event.snapshot.unavailable_reason = Some("capture_drift".to_string());

    assert_eq!(reducer.apply(&event), ApplyDisposition::Applied);

    let batch = &reducer.batches()[&batch_key("context-a", 2)];
    assert_eq!(batch.dirty_paths, paths(&["src/truncated.rs"]));
    assert!(
        batch
            .reconciliation_reasons
            .contains(&ReconciliationReason::TruncatedHints)
    );
    assert!(
        batch
            .reconciliation_reasons
            .contains(&ReconciliationReason::SnapshotStale)
    );
    assert!(batch.requires_reconciliation());
}
