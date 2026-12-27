//! Pure reduction of observer events into conservative dirty-hint batches.
//!
//! This module records event identity and reconciliation boundaries only. It never
//! reads Git, clears a dirty set, or treats an event or caller binding as completion.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use swe_model::observer::{
    CallerBinding, Completeness, EventKind, ObservationEnvelope, ObserverEvent, Snapshot,
    SnapshotState, SnapshotView,
};

/// Identity of a dirty-hint bucket. Hints from different generations stay separate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchKey {
    pub context_id: String,
    pub worktree_id: String,
    pub view: SnapshotView,
    pub generation: u64,
}

impl BatchKey {
    fn from_envelope(envelope: &ObservationEnvelope) -> Self {
        Self {
            context_id: envelope.context.context_id.clone(),
            worktree_id: envelope.context.worktree.worktree_id.clone(),
            view: envelope.context.worktree.view,
            generation: envelope.event.generation,
        }
    }
}

impl Ord for BatchKey {
    fn cmp(&self, other: &Self) -> Ordering {
        (
            &self.context_id,
            &self.worktree_id,
            view_order(self.view),
            self.generation,
        )
            .cmp(&(
                &other.context_id,
                &other.worktree_id,
                view_order(other.view),
                other.generation,
            ))
    }
}

impl PartialOrd for BatchKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Caller-confirmed work and attempt identity, not a completion claim.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CallerBindingIdentity {
    pub work_id: String,
    pub attempt_id: String,
}

impl From<&CallerBinding> for CallerBindingIdentity {
    fn from(binding: &CallerBinding) -> Self {
        Self {
            work_id: binding.work_id.clone(),
            attempt_id: binding.attempt_id.clone(),
        }
    }
}

/// Producer and caller boundary retained independently inside a batch.
/// `delivery.attempt` is intentionally excluded: retries are deliveries of the same event.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceBoundary {
    pub producer_id: String,
    pub session_id: String,
    pub actor_id: String,
    pub caller_binding: Option<CallerBindingIdentity>,
}

impl From<&ObservationEnvelope> for SourceBoundary {
    fn from(envelope: &ObservationEnvelope) -> Self {
        Self {
            producer_id: envelope.producer_id.clone(),
            session_id: envelope.session.session_id.clone(),
            actor_id: envelope.session.actor.actor_id.clone(),
            caller_binding: envelope
                .caller_binding
                .as_ref()
                .map(CallerBindingIdentity::from),
        }
    }
}

/// Why accumulated hints cannot be treated as a complete current view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReconciliationReason {
    SequenceGap,
    LateEvent,
    StaleGeneration,
    StaleContext,
    ContextChanged,
    ConflictingDuplicate,
    HintsOnly,
    TruncatedHints,
    MissingHints,
    WorktreeChanged,
    ProducerRequestedReconciliation,
    SnapshotMissing,
    SnapshotStale,
}

/// One immutable view/generation's dirty hints and producer boundaries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirtyBatch {
    /// Union of path hints; this set is never cleared by event replay or a stale event.
    pub dirty_paths: BTreeSet<String>,
    /// Distinct producer/session/actor/assignment sources seen for this bucket.
    pub source_boundaries: BTreeSet<SourceBoundary>,
    /// Unique caller bindings; this does not indicate execution or handoff success.
    pub caller_bindings: BTreeSet<CallerBindingIdentity>,
    pub reconciliation_reasons: BTreeSet<ReconciliationReason>,
}

impl DirtyBatch {
    /// Whether this batch carries an explicit reason to reconcile its hints.
    pub fn requires_reconciliation(&self) -> bool {
        !self.reconciliation_reasons.is_empty()
    }
}

/// Result for one event submitted to the reducer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyDisposition {
    Applied,
    Duplicate,
    Conflict,
}

/// In-memory observer reducer. A caller owns its lifetime and decides when a fresh
/// reconciliation establishes a new accumulator; this type has no reset or I/O path.
#[derive(Debug, Default)]
pub struct ObserverReducer {
    batches: BTreeMap<BatchKey, DirtyBatch>,
    seen_events: BTreeMap<EventIdentity, SeenEvent>,
    streams: BTreeMap<SourceBoundary, SourceState>,
}

impl ObserverReducer {
    /// Applies one already-decoded observer envelope without side effects.
    pub fn apply(&mut self, envelope: &ObservationEnvelope) -> ApplyDisposition {
        let source = SourceBoundary::from(envelope);
        let batch_key = BatchKey::from_envelope(envelope);
        let event_identity = EventIdentity {
            source: source.clone(),
            event_id: envelope.event.event_id.clone(),
        };
        let payload = EventPayload::from_envelope(envelope);

        let previous = self
            .seen_events
            .get(&event_identity)
            .map(|seen| (seen.payload == payload, seen.batch_key.clone()));
        if let Some((is_duplicate, previous_batch_key)) = previous {
            if is_duplicate {
                return ApplyDisposition::Duplicate;
            }

            self.record_reason(
                &previous_batch_key,
                &source,
                ReconciliationReason::ConflictingDuplicate,
            );
            self.record_reason(
                &batch_key,
                &source,
                ReconciliationReason::ConflictingDuplicate,
            );
            return ApplyDisposition::Conflict;
        }

        let (mut reasons, context_to_stale) = self.classify_order(&source, &batch_key, envelope);
        if let Some(previous_context) = context_to_stale {
            self.mark_context_stale(
                &source,
                &previous_context,
                &batch_key.worktree_id,
                batch_key.view,
            );
        }

        match envelope.event.completeness {
            Completeness::Complete => {}
            Completeness::HintsOnly => {
                reasons.insert(ReconciliationReason::HintsOnly);
            }
            Completeness::Truncated => {
                reasons.insert(ReconciliationReason::TruncatedHints);
            }
            Completeness::Missing => {
                reasons.insert(ReconciliationReason::MissingHints);
            }
        }
        match envelope.event.kind {
            EventKind::FilesChanged => {}
            EventKind::WorktreeChanged => {
                reasons.insert(ReconciliationReason::WorktreeChanged);
            }
            EventKind::ReconcileRequired => {
                reasons.insert(ReconciliationReason::ProducerRequestedReconciliation);
            }
        }
        match envelope.snapshot.state {
            SnapshotState::Available => {}
            SnapshotState::Missing => {
                reasons.insert(ReconciliationReason::SnapshotMissing);
            }
            SnapshotState::Stale => {
                reasons.insert(ReconciliationReason::SnapshotStale);
            }
        }

        self.seen_events.insert(
            event_identity,
            SeenEvent {
                payload,
                batch_key: batch_key.clone(),
            },
        );
        let batch = self.batches.entry(batch_key).or_default();
        batch
            .dirty_paths
            .extend(envelope.event.path_hints.iter().cloned());
        batch.source_boundaries.insert(source.clone());
        if let Some(binding) = source.caller_binding {
            batch.caller_bindings.insert(binding);
        }
        batch.reconciliation_reasons.append(&mut reasons);
        ApplyDisposition::Applied
    }

    /// Applies a batch in its supplied order and returns one disposition per event.
    pub fn apply_batch(&mut self, envelopes: &[ObservationEnvelope]) -> Vec<ApplyDisposition> {
        envelopes
            .iter()
            .map(|envelope| self.apply(envelope))
            .collect()
    }

    /// Read-only access to accumulated dirty batches.
    pub fn batches(&self) -> &BTreeMap<BatchKey, DirtyBatch> {
        &self.batches
    }

    fn classify_order(
        &mut self,
        source: &SourceBoundary,
        batch_key: &BatchKey,
        envelope: &ObservationEnvelope,
    ) -> (BTreeSet<ReconciliationReason>, Option<String>) {
        let mut reasons = BTreeSet::new();
        let worktree_view = WorktreeView {
            worktree_id: batch_key.worktree_id.clone(),
            view: batch_key.view,
        };
        let generation_scope = GenerationScope {
            context_id: batch_key.context_id.clone(),
            worktree_view: worktree_view.clone(),
        };
        let source_state = self.streams.entry(source.clone()).or_default();
        let sequence = envelope.event.sequence;
        let is_forward = match source_state.highest_sequence {
            Some(previous) if sequence > previous => {
                if sequence - previous > 1 {
                    reasons.insert(ReconciliationReason::SequenceGap);
                }
                true
            }
            Some(_) => {
                reasons.insert(ReconciliationReason::LateEvent);
                false
            }
            None => true,
        };

        let mut context_to_stale = None;
        let active_context = source_state.active_contexts.get(&worktree_view).cloned();
        if is_forward {
            source_state.highest_sequence = Some(sequence);
            if source_state
                .retired_contexts
                .contains(&(worktree_view.clone(), batch_key.context_id.clone()))
            {
                reasons.insert(ReconciliationReason::StaleContext);
            } else {
                if let Some(previous_context) = active_context {
                    if previous_context != batch_key.context_id {
                        reasons.insert(ReconciliationReason::ContextChanged);
                        source_state
                            .retired_contexts
                            .insert((worktree_view.clone(), previous_context.clone()));
                        context_to_stale = Some(previous_context);
                    }
                }
                source_state
                    .active_contexts
                    .insert(worktree_view, batch_key.context_id.clone());
            }

            match source_state.generations.get(&generation_scope).copied() {
                Some(previous) if batch_key.generation < previous => {
                    reasons.insert(ReconciliationReason::StaleGeneration);
                }
                Some(previous) if batch_key.generation > previous => {
                    source_state
                        .generations
                        .insert(generation_scope, batch_key.generation);
                }
                None => {
                    source_state
                        .generations
                        .insert(generation_scope, batch_key.generation);
                }
                _ => {}
            }
        } else {
            if source_state
                .retired_contexts
                .contains(&(worktree_view.clone(), batch_key.context_id.clone()))
                || active_context
                    .as_ref()
                    .is_some_and(|active| active != &batch_key.context_id)
            {
                reasons.insert(ReconciliationReason::StaleContext);
            }
            if source_state
                .generations
                .get(&generation_scope)
                .is_some_and(|previous| batch_key.generation < *previous)
            {
                reasons.insert(ReconciliationReason::StaleGeneration);
            }
        }

        (reasons, context_to_stale)
    }

    fn mark_context_stale(
        &mut self,
        source: &SourceBoundary,
        context_id: &str,
        worktree_id: &str,
        view: SnapshotView,
    ) {
        for (key, batch) in &mut self.batches {
            if key.context_id == context_id
                && key.worktree_id == worktree_id
                && key.view == view
                && batch.source_boundaries.contains(source)
            {
                batch
                    .reconciliation_reasons
                    .insert(ReconciliationReason::StaleContext);
            }
        }
    }

    fn record_reason(
        &mut self,
        key: &BatchKey,
        source: &SourceBoundary,
        reason: ReconciliationReason,
    ) {
        let batch = self.batches.entry(key.clone()).or_default();
        batch.source_boundaries.insert(source.clone());
        if let Some(binding) = source.caller_binding.clone() {
            batch.caller_bindings.insert(binding);
        }
        batch.reconciliation_reasons.insert(reason);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct EventIdentity {
    source: SourceBoundary,
    event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EventPayload {
    context_id: String,
    worktree_id: String,
    view: SnapshotView,
    event: ObserverEvent,
    snapshot: Snapshot,
}

impl EventPayload {
    fn from_envelope(envelope: &ObservationEnvelope) -> Self {
        Self {
            context_id: envelope.context.context_id.clone(),
            worktree_id: envelope.context.worktree.worktree_id.clone(),
            view: envelope.context.worktree.view,
            event: envelope.event.clone(),
            snapshot: envelope.snapshot.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct SourceState {
    highest_sequence: Option<u64>,
    active_contexts: BTreeMap<WorktreeView, String>,
    retired_contexts: BTreeSet<(WorktreeView, String)>,
    generations: BTreeMap<GenerationScope, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SeenEvent {
    payload: EventPayload,
    batch_key: BatchKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeView {
    worktree_id: String,
    view: SnapshotView,
}

impl Ord for WorktreeView {
    fn cmp(&self, other: &Self) -> Ordering {
        (&self.worktree_id, view_order(self.view))
            .cmp(&(&other.worktree_id, view_order(other.view)))
    }
}

impl PartialOrd for WorktreeView {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GenerationScope {
    context_id: String,
    worktree_view: WorktreeView,
}

impl Ord for GenerationScope {
    fn cmp(&self, other: &Self) -> Ordering {
        (&self.context_id, &self.worktree_view).cmp(&(&other.context_id, &other.worktree_view))
    }
}

impl PartialOrd for GenerationScope {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn view_order(view: SnapshotView) -> u8 {
    match view {
        SnapshotView::Head => 0,
        SnapshotView::Index => 1,
        SnapshotView::Worktree => 2,
    }
}

#[cfg(test)]
#[path = "observer_tests.rs"]
mod tests;
