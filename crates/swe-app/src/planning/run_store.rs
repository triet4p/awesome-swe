//! Disk-backed store for completed immutable native measurement records.
//!
//! Scope and ownership: the caller explicitly chooses `StoreRoots::state_root`
//! outside the candidate worktree and separate from receipt and artifacts
//! roots. There is no implicit `.swe/cache` discovery, no `.gitignore` edit,
//! and no auto-migration of foreign schemas. [`cleanup`] deletes only this
//! store's own files (`<state_root>/tmp/.run-store-*.tmp` and
//! `<state_root>/records/v1/<64-hex>.json`); it never removes foreign files,
//! receipt records, artifacts, or candidate content.
//!
//! Backend: one immutable JSON record file per typed identity lookup hash under
//! `records/v1`, published with temp-file + `sync_all` + atomic rename. A
//! corrupt, foreign, locked, read-only, or over-quota store always degrades to
//! a miss so cold verification can proceed; no failure here is propagated as
//! an error that blocks the cold path. Every lookup re-verifies the
//! canonical typed identity and the caller's trusted producer/policy binding;
//! a matching file or record digest alone never proves producer or discharge.
//!
//! Wire schema version 1 stores only allowlisted metadata (schema version,
//! typed identity canonical encoding and lookup hash, original-run reference,
//! producer/policy binding, and outcome counters). Raw argv, stdout/stderr,
//! config, env, output, absolute user paths, and secrets have no field.

mod record;
mod roots;
#[cfg(test)]
mod tests;

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::planning::native::{
    CoverageState, NativeObservation, NativeStatus, NativeTool, PolicySource,
};
use crate::planning::run_identity::{RUN_IDENTITY_VERSION, RunIdentity};

use record::{
    RecordEnvelope, build_envelope, encode_envelope, is_hex_digest, is_safe_relative,
    is_safe_token, parse_and_verify, validate_producer, verify_binding,
};
use roots::{canonical_root, is_direct_child_of, validate_roots};

/// Wire schema version of one committed store record.
pub const RUN_STORE_SCHEMA_VERSION: u32 = 2;

const MAX_SAFE_FINDINGS: usize = 128;

/// Redacted finding descriptor: rule, severity, relative path, and location
/// only. Never carries raw diagnostic text, argv, env, or absolute paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeFinding {
    pub rule_id: Option<String>,
    pub severity: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
}

const RECORDS_DIR: &str = "records/v1";
const TEMP_DIR: &str = "tmp";
const TEMP_PREFIX: &str = ".run-store-";
const TEMP_SUFFIX: &str = ".tmp";

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Caller-owned roots that must be disjoint. The state root is never inferred.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreRoots {
    pub state_root: PathBuf,
    pub candidate_root: PathBuf,
    pub receipt_root: PathBuf,
    pub artifacts_root: PathBuf,
}

/// Scoped budgets for this state root; exceeded stores degrade to miss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreLimits {
    pub max_records: usize,
    pub max_record_bytes: usize,
    pub max_state_bytes: u64,
}

impl Default for StoreLimits {
    fn default() -> Self {
        Self {
            max_records: 256,
            max_record_bytes: 64 * 1024,
            max_state_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Caller/trusted binding of the original measurement and its policy.
/// A digest in this binding is bound to the record, but never by itself
/// proves producer identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProducerBinding {
    pub producer_id: String,
    pub trust_source: PolicySource,
    pub policy_revision: String,
    pub policy_digest: String,
    pub original_run_digest: String,
    pub original_run_ref: String,
}

/// Allowlisted outcome metadata; never raw diagnostic text, argv, env, or output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedOutcome {
    pub tool: NativeTool,
    pub status: NativeStatus,
    pub native_coverage: CoverageState,
    pub finding_count: usize,
    pub blocker_count: usize,
    pub covered_targets: Vec<String>,
    pub observed_version: String,
    pub findings: Vec<SafeFinding>,
}

impl AllowedOutcome {
    /// Extract only allowlisted fields from one completed native observation.
    pub fn from_observation(observation: &NativeObservation) -> Option<Self> {
        let observed_version = observation.observed_version.as_deref()?;
        if !is_safe_token(observed_version)
            || observation.requested_actual.accepted.len() > 64
            || !observation
                .requested_actual
                .accepted
                .iter()
                .all(|target| is_safe_relative(target))
        {
            return None;
        }
        if observation.findings.len() > MAX_SAFE_FINDINGS {
            return None;
        }
        let findings: Vec<SafeFinding> = observation
            .findings
            .iter()
            .map(|finding| SafeFinding {
                rule_id: finding.rule_id.clone(),
                severity: finding.severity.clone(),
                path: finding.path.clone(),
                line: finding.line,
                column: finding.column,
            })
            .collect();
        if !findings.iter().all(|finding| {
            finding.rule_id.as_deref().is_none_or(is_safe_token)
                && is_safe_token(&finding.severity)
                && is_safe_relative(&finding.path)
        }) {
            return None;
        }
        let blocker_count = findings
            .iter()
            .filter(|finding| finding.severity.eq_ignore_ascii_case("error"))
            .count();
        Some(Self {
            tool: observation.tool,
            status: observation.status,
            native_coverage: observation.native_coverage,
            finding_count: findings.len(),
            blocker_count,
            covered_targets: observation.requested_actual.accepted.clone(),
            observed_version: observed_version.to_string(),
            findings,
        })
    }
}

/// Immutable completed record returned by a verified lookup or publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRunRecord {
    pub schema_version: u32,
    pub identity_version: u32,
    pub identity_canonical: String,
    pub identity_lookup_hash: String,
    pub lookup_index: String,
    pub producer: ProducerBinding,
    pub outcome: AllowedOutcome,
    pub record_digest: String,
    pub binding_digest: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishSkipReason {
    UntrustedRoot,
    InvalidIdentity,
    InvalidProducer,
    InvalidOutcome,
    QuotaExceeded,
    AlreadyPresent,
    WriteFailed,
    LockContention,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishOutcome {
    Stored(Box<StoredRunRecord>),
    Skipped(PublishSkipReason),
}

impl PublishOutcome {
    pub fn record(&self) -> Option<&StoredRunRecord> {
        match self {
            Self::Stored(record) => Some(record),
            Self::Skipped(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PublishRequest<'a> {
    pub roots: &'a StoreRoots,
    pub identity: &'a RunIdentity,
    pub lookup_index: &'a str,
    pub producer: &'a ProducerBinding,
    pub observation: &'a NativeObservation,
    pub limits: StoreLimits,
}

#[derive(Debug, Clone)]
pub struct LookupRequest<'a> {
    pub roots: &'a StoreRoots,
    pub identity: &'a RunIdentity,
    pub producer: &'a ProducerBinding,
    pub limits: StoreLimits,
}

/// Result of one scoped cleanup pass over the assigned state root.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanupReport {
    pub deleted_records: usize,
    pub deleted_temp_files: usize,
    pub remaining_records: usize,
    pub scope_rejected: bool,
}

fn records_dir(state_root: &Path) -> PathBuf {
    state_root.join(RECORDS_DIR)
}

fn temp_dir(state_root: &Path) -> PathBuf {
    state_root.join(TEMP_DIR)
}

fn is_own_record_name(name: &str) -> bool {
    name.len() == 69
        && name.ends_with(".json")
        && name.strip_suffix(".json").is_some_and(is_hex_digest)
}

fn is_own_temp_name(name: &str) -> bool {
    name.starts_with(TEMP_PREFIX) && name.ends_with(TEMP_SUFFIX)
}

fn record_path(state_root: &Path, identity: &RunIdentity) -> Option<PathBuf> {
    let hash = identity.lookup_key().to_hex();
    is_hex_digest(&hash).then(|| records_dir(state_root).join(format!("{hash}.json")))
}

/// Inventory only files owned by this store layout.
fn inventory(state_root: &Path) -> (usize, u64) {
    let mut count = 0usize;
    let mut bytes = 0u64;
    for (dir, own) in [
        (
            records_dir(state_root),
            is_own_record_name as fn(&str) -> bool,
        ),
        (temp_dir(state_root), is_own_temp_name as fn(&str) -> bool),
    ] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !own(&name) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_file() {
                count += 1;
                bytes = bytes.saturating_add(metadata.len());
            }
        }
    }
    (count, bytes)
}

fn append_bounded(state_root: &Path, limits: StoreLimits, added_bytes: usize) -> bool {
    let (count, bytes) = inventory(state_root);
    count.saturating_add(1) <= limits.max_records
        && bytes.saturating_add(added_bytes as u64) <= limits.max_state_bytes
}

fn record_from_envelope(envelope: &RecordEnvelope, bytes: &[u8]) -> Option<StoredRunRecord> {
    let mut record = parse_and_verify(bytes)?;
    debug_assert_eq!(record.schema_version, envelope.schema_version);
    record.record_digest = envelope.record_digest.clone();
    record.binding_digest = envelope.binding_digest.clone();
    Some(record)
}

/// Atomically publish a completed measurement record. Any failure degrades to
/// a skip; no pending or half-written file can ever be returned by [`lookup`].
pub fn publish(request: PublishRequest<'_>) -> PublishOutcome {
    let Ok(canonical_state_root) = validate_roots(request.roots) else {
        return PublishOutcome::Skipped(PublishSkipReason::UntrustedRoot);
    };
    if request.identity.version != RUN_IDENTITY_VERSION
        || !request
            .identity
            .canonical
            .starts_with(&format!("v{RUN_IDENTITY_VERSION}\t"))
    {
        return PublishOutcome::Skipped(PublishSkipReason::InvalidIdentity);
    }
    if !validate_producer(request.producer) {
        return PublishOutcome::Skipped(PublishSkipReason::InvalidProducer);
    }
    let Some(outcome) = AllowedOutcome::from_observation(request.observation) else {
        return PublishOutcome::Skipped(PublishSkipReason::InvalidOutcome);
    };
    let Some(envelope) = build_envelope(
        request.identity,
        request.lookup_index,
        request.producer,
        &outcome,
    ) else {
        return PublishOutcome::Skipped(PublishSkipReason::InvalidOutcome);
    };
    let Some(bytes) = encode_envelope(&envelope) else {
        return PublishOutcome::Skipped(PublishSkipReason::InvalidOutcome);
    };
    if bytes.len() > request.limits.max_record_bytes
        || record_from_envelope(&envelope, &bytes).is_none()
    {
        return PublishOutcome::Skipped(PublishSkipReason::InvalidOutcome);
    }
    let Some(target) = record_path(&canonical_state_root, request.identity) else {
        return PublishOutcome::Skipped(PublishSkipReason::InvalidIdentity);
    };
    if target.exists() {
        return PublishOutcome::Skipped(PublishSkipReason::AlreadyPresent);
    }
    if !append_bounded(&canonical_state_root, request.limits, bytes.len()) {
        return PublishOutcome::Skipped(PublishSkipReason::QuotaExceeded);
    }
    let dir_records = records_dir(&canonical_state_root);
    let dir_temp = temp_dir(&canonical_state_root);
    if fs::create_dir_all(&dir_records).is_err() || fs::create_dir_all(&dir_temp).is_err() {
        return PublishOutcome::Skipped(PublishSkipReason::WriteFailed);
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let hash = request.identity.lookup_key().to_hex();
    let temp = dir_temp.join(format!("{TEMP_PREFIX}{hash}.{sequence}{TEMP_SUFFIX}"));
    let write_result = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()
        });
    if let Err(err) = write_result {
        let _ = fs::remove_file(&temp);
        return PublishOutcome::Skipped(match err.kind() {
            ErrorKind::PermissionDenied | ErrorKind::WouldBlock => {
                PublishSkipReason::LockContention
            }
            _ => PublishSkipReason::WriteFailed,
        });
    }
    if let Err(err) = fs::rename(&temp, &target) {
        let _ = fs::remove_file(&temp);
        return PublishOutcome::Skipped(match err.kind() {
            ErrorKind::AlreadyExists => PublishSkipReason::AlreadyPresent,
            ErrorKind::PermissionDenied => PublishSkipReason::LockContention,
            _ => PublishSkipReason::WriteFailed,
        });
    }
    match record_from_envelope(&envelope, &bytes) {
        Some(record) => PublishOutcome::Stored(Box::new(record)),
        None => PublishOutcome::Skipped(PublishSkipReason::InvalidOutcome),
    }
}

/// Look up a completed record by its pre-invocation index, accepting only a
/// record for which `verify` confirms exact typed identity equivalence against
/// the current request and the record's own stored outcome. The index is a
/// candidate selector, never sufficient by itself.
pub fn lookup_by_index(
    roots: &StoreRoots,
    lookup_index: &str,
    producer: &ProducerBinding,
    limits: StoreLimits,
    verify: impl Fn(&StoredRunRecord) -> bool,
) -> Option<StoredRunRecord> {
    let Ok(canonical_state_root) = validate_roots(roots) else {
        return None;
    };
    if !record::is_hex_digest(lookup_index) || !validate_producer(producer) {
        return None;
    }
    let dir = records_dir(&canonical_state_root);
    let canonical_dir = canonical_root(&dir)?;
    let (count, bytes) = inventory(&canonical_state_root);
    if count > limits.max_records || bytes > limits.max_state_bytes {
        return None;
    }
    let Ok(entries) = fs::read_dir(&canonical_dir) else {
        return None;
    };
    for entry in entries.take(limits.max_records + 1).flatten() {
        let path = entry.path();
        if !is_direct_child_of(&path, &canonical_dir)
            || path.extension().and_then(|ext| ext.to_str()) != Some("json")
        {
            continue;
        }
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.len() > limits.max_record_bytes as u64 {
            continue;
        }
        let Ok(content) = fs::read(&path) else {
            continue;
        };
        let Some(record) = parse_and_verify(&content) else {
            continue;
        };
        if record.lookup_index != lookup_index
            || record.binding_digest != record::binding_digest(&record.identity_canonical, producer)
            || !verify(&record)
        {
            continue;
        }
        return Some(record);
    }
    None
}

/// Look up one completed record. Returns `None` for untrusted roots, foreign
/// schemas, corruption, lock contention, quota breaches, or binding mismatch,
/// so the caller can proceed on the cold path.
pub fn lookup(request: LookupRequest<'_>) -> Option<StoredRunRecord> {
    let Ok(canonical_state_root) = validate_roots(request.roots) else {
        return None;
    };
    if request.identity.version != RUN_IDENTITY_VERSION || !validate_producer(request.producer) {
        return None;
    }
    let target = record_path(&canonical_state_root, request.identity)?;
    let dir = records_dir(&canonical_state_root);
    let canonical_dir = canonical_root(&dir)?;
    if !is_direct_child_of(&target, &canonical_dir) {
        return None;
    }
    let Ok(metadata) = fs::metadata(&target) else {
        return None;
    };
    if metadata.len() > request.limits.max_record_bytes as u64 {
        return None;
    }
    let (count, bytes) = inventory(&canonical_state_root);
    if count > request.limits.max_records || bytes > request.limits.max_state_bytes {
        return None;
    }
    let Ok(content) = fs::read(&target) else {
        return None;
    };
    let record = parse_and_verify(&content)?;
    verify_binding(&record, request.identity, request.producer).then_some(record)
}

/// Delete only this store's own temporary and committed record files under the
/// assigned `state_root`, down to the supplied scoped limits. Foreign files,
/// receipt roots, artifacts roots, and candidate content are never touched.
pub fn cleanup(roots: &StoreRoots, limits: StoreLimits) -> CleanupReport {
    let Ok(canonical_state_root) = validate_roots(roots) else {
        return CleanupReport {
            scope_rejected: true,
            ..CleanupReport::default()
        };
    };
    let mut report = CleanupReport::default();
    let temp = temp_dir(&canonical_state_root);
    if let Ok(entries) = fs::read_dir(&temp) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if is_own_temp_name(&name) && fs::remove_file(entry.path()).is_ok() {
                report.deleted_temp_files += 1;
            }
        }
    }

    let mut own_records: Vec<(PathBuf, u64)> = Vec::new();
    if let Ok(entries) = fs::read_dir(records_dir(&canonical_state_root)) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !is_own_record_name(&name) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_file() {
                own_records.push((entry.path(), metadata.len()));
            }
        }
    }
    own_records.sort_by(|a, b| a.0.cmp(&b.0));
    let mut total: u64 = own_records.iter().map(|(_, size)| *size).sum();
    let mut kept = own_records.len();
    for (path, size) in &own_records {
        if kept <= limits.max_records && total <= limits.max_state_bytes {
            break;
        }
        if fs::remove_file(path).is_ok() {
            kept -= 1;
            total = total.saturating_sub(*size);
            report.deleted_records += 1;
        }
    }
    report.remaining_records = kept;
    report
}
