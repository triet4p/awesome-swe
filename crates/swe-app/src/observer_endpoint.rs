//! Read-only batch reconciliation for versioned observer events.
//!
//! Every invocation opens a fresh Git context under the caller-authorized root.
//! The reducer is scoped to this batch only; missing cross-invocation history is
//! reported as a gap rather than inferred from event sequence numbers.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use swe_context::snapshot::{GitSnapshot, SnapshotView};
use swe_model::observer::{
    EventKind, ObservationEnvelope, SnapshotState, SnapshotView as ObserverView,
};

use crate::observer::{ApplyDisposition, ObserverReducer, ReconciliationReason};

pub const BATCH_PROTOCOL: &str = "aw-swe-observer-batch/1";
pub const MAX_BATCH_BYTES: usize = 4 * 1_024 * 1_024;
pub const MAX_BATCH_EVENTS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointError {
    InputTooLarge,
    InvalidEnvelope,
    GitUnavailable,
}

impl std::fmt::Display for EndpointError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InputTooLarge => {
                formatter.write_str("observer batch exceeds the input byte limit")
            }
            Self::InvalidEnvelope => formatter.write_str("invalid observer envelope"),
            Self::GitUnavailable => formatter.write_str("current Git snapshot unavailable"),
        }
    }
}

impl std::error::Error for EndpointError {}

#[derive(Debug, Serialize)]
pub struct ObserverBatchResult {
    pub protocol: &'static str,
    pub message_type: &'static str,
    pub flush: bool,
    pub git_observation_status: &'static str,
    pub continuity_status: &'static str,
    pub gap_reason: &'static str,
    pub git: GitObservation,
    pub events: Vec<EventResult>,
    pub reconciliation_reasons: Vec<&'static str>,
    pub dirty_hint_count: usize,
    pub source_boundary_count: usize,
}

#[derive(Debug, Serialize)]
pub struct GitObservation {
    pub root_fingerprint: String,
    pub head_ref_fingerprint: String,
    pub head_oid: String,
    pub index_oid: String,
    pub views: Vec<ViewObservation>,
}

#[derive(Debug, Serialize)]
pub struct ViewObservation {
    pub view: &'static str,
    pub entry_count: usize,
    pub entries_sha256: String,
}

#[derive(Debug, Serialize)]
pub struct EventResult {
    pub source: &'static str,
    pub view: &'static str,
    pub intent: &'static str,
    pub sequence: u64,
    pub generation: u64,
    pub delivery_result: &'static str,
    pub reported_snapshot_state: SnapshotState,
    pub reported_git_identity: &'static str,
    pub wait_state: &'static str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchHeader {
    protocol: String,
    message_type: String,
    flush: bool,
}

/// Decode one bounded JSON Lines observer request. The first line is its batch
/// header; every later line is exactly one v1 observation envelope.
pub fn decode_batch(input: &[u8]) -> Result<Vec<ObservationEnvelope>, EndpointError> {
    if input.len() > MAX_BATCH_BYTES {
        return Err(EndpointError::InputTooLarge);
    }
    let mut lines: Vec<&[u8]> = input.split(|byte| *byte == b'\n').collect();
    if lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let Some(first_line) = lines.first() else {
        return Err(EndpointError::InvalidEnvelope);
    };
    let header_line = first_line.strip_suffix(b"\r").unwrap_or(first_line);
    let header: BatchHeader =
        serde_json::from_slice(header_line).map_err(|_| EndpointError::InvalidEnvelope)?;
    if header.protocol != BATCH_PROTOCOL
        || header.message_type != "batch"
        || !header.flush
        || lines.len().saturating_sub(1) > MAX_BATCH_EVENTS
    {
        return Err(EndpointError::InvalidEnvelope);
    }

    let mut envelopes = Vec::with_capacity(lines.len().saturating_sub(1));
    for line in lines.into_iter().skip(1) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            return Err(EndpointError::InvalidEnvelope);
        }
        envelopes
            .push(ObservationEnvelope::decode(line).map_err(|_| EndpointError::InvalidEnvelope)?);
    }
    Ok(envelopes)
}

/// Apply one bounded batch and observe all Git views under `trusted_root`.
///
/// The result reports only filtered metadata. It never serializes event IDs,
/// producer/caller IDs, path hints, extensions, or raw Git diagnostics.
pub fn reconcile_batch(
    trusted_root: &Path,
    envelopes: &[ObservationEnvelope],
) -> Result<ObserverBatchResult, EndpointError> {
    if envelopes.len() > MAX_BATCH_EVENTS {
        return Err(EndpointError::InvalidEnvelope);
    }
    for envelope in envelopes {
        envelope
            .validate()
            .map_err(|_| EndpointError::InvalidEnvelope)?;
    }

    let snapshot = GitSnapshot::capture(trusted_root, trusted_root)
        .map_err(|_| EndpointError::GitUnavailable)?;
    let git = git_observation(&snapshot);

    let mut reducer = ObserverReducer::default();
    let dispositions = reducer.apply_batch(envelopes);
    let events = envelopes
        .iter()
        .zip(dispositions)
        .map(|(envelope, disposition)| EventResult {
            source: "observer_event",
            view: observer_view(envelope.context.worktree.view),
            intent: event_kind(envelope.event.kind),
            sequence: envelope.event.sequence,
            generation: envelope.event.generation,
            delivery_result: delivery_result(disposition),
            reported_snapshot_state: envelope.snapshot.state,
            reported_git_identity: reported_git_identity(envelope, &snapshot),
            wait_state: "not_reported",
        })
        .collect();

    let mut reasons = BTreeSet::from(["history_unavailable"]);
    let mut dirty_hint_count = 0;
    let mut source_boundary_count = 0;
    for batch in reducer.batches().values() {
        dirty_hint_count += batch.dirty_paths.len();
        source_boundary_count += batch.source_boundaries.len();
        reasons.extend(
            batch
                .reconciliation_reasons
                .iter()
                .copied()
                .map(reconciliation_reason),
        );
    }
    for envelope in envelopes {
        match reported_git_identity(envelope, &snapshot) {
            "drift" => {
                reasons.insert("reported_snapshot_drift");
            }
            "unavailable" => {
                reasons.insert("reported_snapshot_unavailable");
            }
            _ => {}
        }
    }

    snapshot
        .check_current()
        .map_err(|_| EndpointError::GitUnavailable)?;

    Ok(ObserverBatchResult {
        protocol: BATCH_PROTOCOL,
        message_type: "observer_batch_result",
        flush: true,
        git_observation_status: "freshly_reconciled",
        continuity_status: "unknown",
        gap_reason: "history_unavailable",
        git,
        events,
        reconciliation_reasons: reasons.into_iter().collect(),
        dirty_hint_count,
        source_boundary_count,
    })
}

fn git_observation(snapshot: &GitSnapshot) -> GitObservation {
    let identity = snapshot.identity();
    let mut root_digest = Sha256::new();
    for path in [
        &identity.root,
        &identity.common_dir,
        &identity.git_dir,
        &identity.index_path,
    ] {
        update_framed(&mut root_digest, path.to_string_lossy().as_bytes());
    }
    let root_fingerprint = digest_hex(&root_digest.finalize());
    let head_ref_fingerprint = fingerprint([snapshot.head_ref().as_bytes()]);
    GitObservation {
        root_fingerprint,
        head_ref_fingerprint,
        head_oid: snapshot.head_oid().to_string(),
        index_oid: snapshot.index_oid().to_string(),
        views: vec![
            view_observation("head", snapshot.head()),
            view_observation("index", snapshot.index()),
            view_observation("worktree", snapshot.worktree()),
        ],
    }
}

fn view_observation(name: &'static str, view: &SnapshotView) -> ViewObservation {
    let mut digest = Sha256::new();
    for (path, entry) in view.entries() {
        update_framed(&mut digest, path.as_bytes());
        update_framed(&mut digest, entry.mode.as_bytes());
        update_framed(&mut digest, entry.object_oid.as_bytes());
    }
    ViewObservation {
        view: name,
        entry_count: view.entries().len(),
        entries_sha256: digest_hex(&digest.finalize()),
    }
}

fn fingerprint<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        update_framed(&mut digest, part);
    }
    digest_hex(&digest.finalize())
}

fn update_framed(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_be_bytes());
    digest.update(bytes);
}

fn digest_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity("sha256:".len() + bytes.len() * 2);
    output.push_str("sha256:");
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

fn reported_git_identity(envelope: &ObservationEnvelope, snapshot: &GitSnapshot) -> &'static str {
    let observed = &envelope.snapshot;
    if observed.state != SnapshotState::Available {
        return "unavailable";
    }
    if observed.head_ref.as_deref() == Some(snapshot.head_ref())
        && observed.head_oid.as_deref() == Some(snapshot.head_oid())
        && observed.index_oid.as_deref() == Some(snapshot.index_oid())
    {
        "matches"
    } else {
        "drift"
    }
}

fn observer_view(view: ObserverView) -> &'static str {
    match view {
        ObserverView::Head => "head",
        ObserverView::Index => "index",
        ObserverView::Worktree => "worktree",
    }
}

fn event_kind(kind: EventKind) -> &'static str {
    match kind {
        EventKind::FilesChanged => "files_changed",
        EventKind::WorktreeChanged => "worktree_changed",
        EventKind::ReconcileRequired => "reconcile_required",
    }
}

fn delivery_result(disposition: ApplyDisposition) -> &'static str {
    match disposition {
        ApplyDisposition::Applied => "recorded",
        ApplyDisposition::Duplicate => "duplicate",
        ApplyDisposition::Conflict => "conflict_requires_reconciliation",
    }
}

fn reconciliation_reason(reason: ReconciliationReason) -> &'static str {
    match reason {
        ReconciliationReason::SequenceGap => "sequence_gap",
        ReconciliationReason::LateEvent => "late_event",
        ReconciliationReason::StaleGeneration => "stale_generation",
        ReconciliationReason::StaleContext => "stale_context",
        ReconciliationReason::ContextChanged => "context_changed",
        ReconciliationReason::ConflictingDuplicate => "conflicting_duplicate",
        ReconciliationReason::HintsOnly => "hints_only",
        ReconciliationReason::TruncatedHints => "truncated_hints",
        ReconciliationReason::MissingHints => "missing_hints",
        ReconciliationReason::WorktreeChanged => "worktree_changed",
        ReconciliationReason::ProducerRequestedReconciliation => {
            "producer_requested_reconciliation"
        }
        ReconciliationReason::SnapshotMissing => "snapshot_missing",
        ReconciliationReason::SnapshotStale => "snapshot_stale",
    }
}
