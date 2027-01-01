//! State-transition ownership for one shared native measurement run.
//!
//! This module owns leases, fencing tokens, and atomic publish gating on top
//! of [`super::run_store`]. It does not spawn processes, choose runs, or wire
//! CLI delivery. Every mutation happens under a short-lived exclusive OS file
//! lock on the lease state; no transaction is held while a native subprocess
//! executes. Ownership is therefore file/state-level, not lock-held-while-
//! running: the owner records its intent, runs cold outside any lock, and
//! publishes later with its fencing token.
//!
//! # Backend, timebase, and process-death protocol
//! - **Liveness locks** (`leases/v1/locks/<key>.<consumer>.lock`): each
//!   registered consumer holds an OS exclusive handle (`dwShareMode = 0`)
//!   on its own file for the lifetime of its `LeaseGuard`. Windows closes
//!   that handle when the owning process exits, including crash or kill.
//! - **State transition lock** (`leases/v1/.<key>.state.lock`): exclusive
//!   handle acquired only for short state reads/writes; never across
//!   subprocesses. Waiters spin on `yield_now`, never on a wall-clock timer.
//! - **TTL stance**: wall-clock deadlines are measurement equivalence rights,
//!   never proof of death. Takeover is allowed only when an exclusive handle
//!   can be opened on *every* registered consumer's liveness file; any open
//!   error or missing file fails closed as `OwnerAlive`. TTL expiry alone
//!   cannot trigger takeover, publish, or deletion.
//! - **Fencing**: each successful acquire/takeover increments `generation` and
//!   issues `FencingToken { generation, owner_id }`. Token verification and
//!   record publication occur inside the same state-lock boundary, so a late
//!   publish or release from a previous generation cannot touch the current
//!   owner's lease state or stored record.
//! - **Trust boundary**: caller-owned `StoreRoots` must be disjoint from
//!   candidate, receipt, and artifacts roots both lexically and after OS
//!   canonicalization (reparse points/symlinks resolved). This proves local
//!   host process liveness, not protection against a compromised host or
//!   network/reparse filesystems that do not honor local lock semantics.
//! - **Cleanup**: only this module's temp files under `leases/v1/tmp` are
//!   pruned; lease state is removed only by the last authorized consumer on
//!   `release`, and committed records are never deleted by lease operations.

mod storage;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::external::RunnerIsolation;
use super::run_identity::{RUN_IDENTITY_VERSION, RunIdentity};
use super::run_store::{
    self, PublishOutcome as RecordPublishOutcome, PublishRequest as RecordPublishRequest,
    StoreLimits, StoreRoots,
};

use storage::{
    LivenessLock, OWNER_SEQUENCE, Scope, StateLock, all_locks_free, hex, is_hex_digest,
    is_safe_token, open_liveness, read_state, write_state,
};

/// Version of the committed lease state document.
pub const LEASE_SCHEMA_VERSION: u32 = 1;

const TEMP_PREFIX: &str = ".lease-";
const TEMP_SUFFIX: &str = ".tmp";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseError {
    UntrustedRoot,
    InvalidKey,
    InvalidRights,
    InvalidConsumer,
    StateLockFailed,
    StateCorrupt,
    QuotaExceeded,
    WriteFailed,
    LockUnavailable,
}

/// Cooperative cancellation for a waiting acquirer. Checked only under the
/// state lock, before any file or right is created.
#[derive(Debug, Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_canceled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Equivalence rights that must match before two consumers join one lease.
/// `deadline_ms` is a measurement bound, not a liveness TTL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaseRights {
    pub deadline_ms: u64,
    pub isolation: String,
    pub shared_rights_digest: String,
}

impl LeaseRights {
    pub fn new(
        deadline_ms: u64,
        isolation: RunnerIsolation,
        shared_rights_digest: &str,
    ) -> Option<Self> {
        (deadline_ms > 0 && is_hex_digest(shared_rights_digest)).then(|| Self {
            deadline_ms,
            isolation: format!("{isolation:?}"),
            shared_rights_digest: shared_rights_digest.to_string(),
        })
    }

    pub fn canonical(&self) -> String {
        format!(
            "deadline={} isolation={} rights={}",
            self.deadline_ms, self.isolation, self.shared_rights_digest
        )
    }

    pub fn digest(&self) -> String {
        hex(Sha256::digest(self.canonical().as_bytes()))
    }
}

/// Versioned lookup key binding the typed identity to its shared rights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaseKey {
    pub identity_hash: String,
    pub rights_digest: String,
}

impl LeaseKey {
    pub fn new(identity: &RunIdentity, rights: &LeaseRights) -> Option<Self> {
        let identity_hash = identity.lookup_key().to_hex();
        (identity.version == RUN_IDENTITY_VERSION && is_hex_digest(&identity_hash)).then(|| Self {
            identity_hash,
            rights_digest: rights.digest(),
        })
    }

    /// Files are keyed by typed identity alone; rights are compared inside the
    /// state document so mismatched rights are rejected rather than creating
    /// a second lease for the same measurement.
    fn file_stem(&self) -> String {
        self.identity_hash.clone()
    }
}

/// Monotonic fencing stamp for one owner generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FencingToken {
    pub generation: u64,
    pub owner_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LeaseStatus {
    Active,
    Published,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaseState {
    pub schema_version: u32,
    pub key: LeaseKey,
    pub generation: u64,
    pub token: FencingToken,
    pub rights: LeaseRights,
    pub consumers: BTreeSet<String>,
    pub status: LeaseStatus,
    pub record_hash: Option<String>,
}

impl LeaseState {
    fn validate(&self) -> bool {
        self.schema_version == LEASE_SCHEMA_VERSION
            && self.generation > 0
            && self.token.generation == self.generation
            && is_safe_token(&self.token.owner_id)
            && self.key.rights_digest == self.rights.digest()
            && is_hex_digest(&self.key.identity_hash)
            && !self.consumers.is_empty()
            && self.consumers.iter().all(|id| is_safe_token(id))
            && self.record_hash.as_deref().is_none_or(is_hex_digest)
    }
}

#[derive(Debug, Clone)]
pub struct AcquireRequest<'a> {
    pub roots: &'a StoreRoots,
    pub limits: StoreLimits,
    pub identity: &'a RunIdentity,
    pub rights: &'a LeaseRights,
    pub consumer_id: &'a str,
    pub cancellation: Option<&'a Cancellation>,
}

#[derive(Debug)]
pub enum AcquireOutcome {
    Acquired(Box<LeaseGuard>),
    Joined(Box<LeaseGuard>),
    Contended,
    Canceled,
    Failed(LeaseError),
}

#[derive(Debug)]
pub enum JoinOutcome {
    Joined(Box<LeaseGuard>),
    RightsMismatch,
    Contended,
    NoLease,
    Canceled,
    Failed(LeaseError),
}

#[derive(Debug)]
pub enum TakeoverOutcome {
    TakenOver(Box<LeaseGuard>),
    OwnerAlive,
    NoLease,
    Failed(LeaseError),
}

#[derive(Debug, Clone)]
pub struct GuardPublishRequest<'a> {
    pub identity: &'a RunIdentity,
    pub lookup_index: &'a str,
    pub producer: &'a super::run_store::ProducerBinding,
    pub observation: &'a super::native::NativeObservation,
    pub limits: StoreLimits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardPublishOutcome {
    Published(Box<run_store::StoredRunRecord>),
    StaleOwner,
    Skipped(run_store::PublishSkipReason),
    Failed(LeaseError),
}

/// Result of scoped lease temp cleanup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeaseCleanupReport {
    pub deleted_temp_files: usize,
    pub scope_rejected: bool,
}

/// Holds one consumer's liveness lock and its fencing token. Dropping without
/// an explicit `release` leaves the committed state intact so a takeover can
/// prove liveness from the OS lock alone.
#[derive(Debug)]
pub struct LeaseGuard {
    roots: StoreRoots,
    canonical_state: PathBuf,
    key: LeaseKey,
    token: FencingToken,
    consumer_id: String,
    expected_index: String,
    liveness: LivenessLock,
}

impl LeaseGuard {
    pub fn token(&self) -> &FencingToken {
        &self.token
    }

    pub fn key(&self) -> &LeaseKey {
        &self.key
    }

    pub fn consumer_id(&self) -> &str {
        &self.consumer_id
    }

    /// Read the current committed lease state under the state lock.
    pub fn status(&self) -> Result<LeaseState, LeaseError> {
        let scope = Scope::new(&self.canonical_state, &self.roots)?;
        let _state_lock = StateLock::acquire(&scope.state_lock_path(&self.key.file_stem()))
            .ok_or(LeaseError::StateLockFailed)?;
        read_state(&scope.state_path(&self.key.file_stem())).ok_or(LeaseError::StateCorrupt)
    }

    /// Verify this token and publish the completed record inside the same
    /// atomic state-lock boundary. A stale token never touches disk.
    pub fn publish(&self, request: GuardPublishRequest<'_>) -> GuardPublishOutcome {
        match self.publish_inner(request) {
            Ok(outcome) => outcome,
            Err(err) => GuardPublishOutcome::Failed(err),
        }
    }

    /// Bind an already committed equivalent record to this lease generation
    /// without writing a second record. Used on exact store hits so joined
    /// consumers can verify the published record hash under the lease token.
    pub fn confirm_published(&self, record_hash: &str) -> bool {
        let Ok(scope) = Scope::new(&self.canonical_state, &self.roots) else {
            return false;
        };
        let stem = self.key.file_stem();
        let Some(_state_lock) = StateLock::acquire(&scope.state_lock_path(&stem)) else {
            return false;
        };
        let Some(mut state) = read_state(&scope.state_path(&stem)) else {
            return false;
        };
        if state.key != self.key
            || state.token != self.token
            || state.generation != self.token.generation
            || !state.consumers.contains(&self.consumer_id)
        {
            return false;
        }
        state.status = LeaseStatus::Published;
        state.record_hash = Some(record_hash.to_string());
        write_state(&scope, &stem, &state).is_ok()
    }

    fn publish_inner(
        &self,
        request: GuardPublishRequest<'_>,
    ) -> Result<GuardPublishOutcome, LeaseError> {
        let scope = Scope::new(&self.canonical_state, &self.roots)?;
        let stem = self.key.file_stem();
        let _state_lock =
            StateLock::acquire(&scope.state_lock_path(&stem)).ok_or(LeaseError::StateLockFailed)?;
        let mut state = read_state(&scope.state_path(&stem)).ok_or(LeaseError::StateCorrupt)?;
        // Fencing, key binding, consumer membership, and the expected
        // pre-invocation index are checked under the same state lock as the
        // record publication. A genuine observed identity shares those 15
        // axes even though outcome-dependent Target/Coverage axes change its
        // full lookup hash; a foreign index is fenced out.
        if state.key != self.key
            || state.token != self.token
            || state.generation != self.token.generation
            || !state.consumers.contains(&self.consumer_id)
            || request.identity.pre_invocation_index() != self.expected_index
            || request.lookup_index != self.expected_index
        {
            return Ok(GuardPublishOutcome::StaleOwner);
        }
        let record = match run_store::publish(RecordPublishRequest {
            roots: &self.roots,
            identity: request.identity,
            lookup_index: request.lookup_index,
            producer: request.producer,
            observation: request.observation,
            limits: request.limits,
        }) {
            RecordPublishOutcome::Stored(record) => record,
            RecordPublishOutcome::Skipped(reason) => {
                return Ok(GuardPublishOutcome::Skipped(reason));
            }
        };
        state.status = LeaseStatus::Published;
        state.record_hash = Some(record.identity_lookup_hash.clone());
        write_state(&scope, &stem, &state)?;
        Ok(GuardPublishOutcome::Published(record))
    }

    /// Remove only this consumer's rights and liveness lock. When the last
    /// consumer leaves, the lease state is removed; committed records remain.
    pub fn release_consumer(&mut self) -> Result<(), LeaseError> {
        let scope = Scope::new(&self.canonical_state, &self.roots)?;
        let stem = self.key.file_stem();
        let _state_lock =
            StateLock::acquire(&scope.state_lock_path(&stem)).ok_or(LeaseError::StateLockFailed)?;
        let Some(mut state) = read_state(&scope.state_path(&stem)) else {
            self.liveness.unlock();
            return Ok(());
        };
        if state.token != self.token {
            // Fenced out: never delete the current owner's rights or state.
            self.liveness.unlock();
            return Ok(());
        }
        state.consumers.remove(&self.consumer_id);
        if state.consumers.is_empty() {
            fs::remove_file(scope.state_path(&stem)).map_err(|err| match err.kind() {
                ErrorKind::NotFound => LeaseError::StateCorrupt,
                _ => LeaseError::WriteFailed,
            })?;
        } else {
            write_state(&scope, &stem, &state)?;
        }
        self.liveness.unlock();
        Ok(())
    }

    pub fn release(mut self) -> Result<(), LeaseError> {
        self.release_consumer()
    }

    /// Model abrupt process loss deterministically: release the OS liveness
    /// lock without running cleanup, leaving committed state for takeover.
    /// The guard remains usable as a stale owner for regression checks.
    pub fn abort_without_release(&mut self) {
        self.liveness.unlock();
    }
}

/// Acquire a new lease, join a compatible live owner, or take over only when
/// OS liveness locks prove the previous generation is gone.
pub fn acquire(request: AcquireRequest<'_>) -> AcquireOutcome {
    let expected_index = request.identity.pre_invocation_index();
    let (scope, key) = match prepare(
        request.roots,
        request.identity,
        request.rights,
        request.consumer_id,
    ) {
        Ok(prepared) => prepared,
        Err(err) => return AcquireOutcome::Failed(err),
    };
    let stem = key.file_stem();
    let _state_lock = match StateLock::acquire(&scope.state_lock_path(&stem)) {
        Some(lock) => lock,
        None => return AcquireOutcome::Failed(LeaseError::StateLockFailed),
    };
    if request.cancellation.is_some_and(Cancellation::is_canceled) {
        return AcquireOutcome::Canceled;
    }
    match read_state(&scope.state_path(&stem)) {
        None => match create_generation(
            &scope,
            &key,
            request.rights,
            request.consumer_id,
            1,
            &expected_index,
        ) {
            Ok(guard) => AcquireOutcome::Acquired(Box::new(guard)),
            Err(err) => AcquireOutcome::Failed(err),
        },
        Some(state) => {
            if state.key != key || state.rights != *request.rights {
                return AcquireOutcome::Failed(LeaseError::InvalidRights);
            }
            if all_locks_free(&scope, &state) {
                match create_generation(
                    &scope,
                    &key,
                    request.rights,
                    request.consumer_id,
                    state.generation + 1,
                    &expected_index,
                ) {
                    Ok(guard) => AcquireOutcome::Acquired(Box::new(guard)),
                    Err(err) => AcquireOutcome::Failed(err),
                }
            } else {
                match join_existing(
                    &scope,
                    &stem,
                    &state,
                    request.consumer_id,
                    request.cancellation,
                ) {
                    Ok(Some(liveness)) => AcquireOutcome::Joined(Box::new(LeaseGuard {
                        roots: scope.roots.clone(),
                        canonical_state: scope.canonical_state.clone(),
                        key,
                        token: state.token,
                        consumer_id: request.consumer_id.to_string(),
                        expected_index: expected_index.clone(),
                        liveness,
                    })),
                    Ok(None) => AcquireOutcome::Canceled,
                    Err(err) => AcquireOutcome::Failed(err),
                }
            }
        }
    }
}

/// Join an existing compatible live owner without taking over.
pub fn join(request: AcquireRequest<'_>) -> JoinOutcome {
    let expected_index = request.identity.pre_invocation_index();
    let (scope, key) = match prepare(
        request.roots,
        request.identity,
        request.rights,
        request.consumer_id,
    ) {
        Ok(prepared) => prepared,
        Err(err) => return JoinOutcome::Failed(err),
    };
    let stem = key.file_stem();
    let _state_lock = match StateLock::acquire(&scope.state_lock_path(&stem)) {
        Some(lock) => lock,
        None => return JoinOutcome::Failed(LeaseError::StateLockFailed),
    };
    if request.cancellation.is_some_and(Cancellation::is_canceled) {
        return JoinOutcome::Canceled;
    }
    let Some(state) = read_state(&scope.state_path(&stem)) else {
        return JoinOutcome::NoLease;
    };
    if state.key != key || state.rights != *request.rights {
        return JoinOutcome::RightsMismatch;
    }
    if !all_locks_free(&scope, &state) {
        return match join_existing(
            &scope,
            &stem,
            &state,
            request.consumer_id,
            request.cancellation,
        ) {
            Ok(Some(liveness)) => JoinOutcome::Joined(Box::new(LeaseGuard {
                roots: scope.roots.clone(),
                canonical_state: scope.canonical_state.clone(),
                key,
                token: state.token,
                consumer_id: request.consumer_id.to_string(),
                expected_index,
                liveness,
            })),
            Ok(None) => JoinOutcome::Canceled,
            Err(err) => JoinOutcome::Failed(err),
        };
    }
    JoinOutcome::Contended
}

/// Take over an existing lease only after every registered consumer's OS
/// liveness lock is proven free. Never relies on TTL or wall-clock time.
pub fn takeover(request: AcquireRequest<'_>) -> TakeoverOutcome {
    let expected_index = request.identity.pre_invocation_index();
    let (scope, key) = match prepare(
        request.roots,
        request.identity,
        request.rights,
        request.consumer_id,
    ) {
        Ok(prepared) => prepared,
        Err(err) => return TakeoverOutcome::Failed(err),
    };
    let stem = key.file_stem();
    let _state_lock = match StateLock::acquire(&scope.state_lock_path(&stem)) {
        Some(lock) => lock,
        None => return TakeoverOutcome::Failed(LeaseError::StateLockFailed),
    };
    if request.cancellation.is_some_and(Cancellation::is_canceled) {
        return TakeoverOutcome::Failed(LeaseError::InvalidConsumer);
    }
    let Some(state) = read_state(&scope.state_path(&stem)) else {
        return TakeoverOutcome::NoLease;
    };
    if state.key != key || state.rights != *request.rights {
        return TakeoverOutcome::Failed(LeaseError::InvalidRights);
    }
    if !all_locks_free(&scope, &state) {
        return TakeoverOutcome::OwnerAlive;
    }
    match create_generation(
        &scope,
        &key,
        request.rights,
        request.consumer_id,
        state.generation + 1,
        &expected_index,
    ) {
        Ok(guard) => TakeoverOutcome::TakenOver(Box::new(guard)),
        Err(err) => TakeoverOutcome::Failed(err),
    }
}

/// Read the current committed lease state for a key without mutating it.
/// Returns `None` for untrusted roots, corrupt state, or lock contention.
pub fn lease_status(roots: &StoreRoots, key: &LeaseKey) -> Option<LeaseState> {
    let scope = Scope::for_roots(roots).ok()?;
    let _state_lock = StateLock::acquire(&scope.state_lock_path(&key.file_stem()))?;
    let state = read_state(&scope.state_path(&key.file_stem()))?;
    (state.key == *key).then_some(state)
}

/// Prune only this module's own temp files under `<state>/leases/v1/tmp`.
/// Active leases, liveness locks, and committed records are never touched.
pub fn cleanup_leases(roots: &StoreRoots, limits: StoreLimits) -> LeaseCleanupReport {
    let Ok(scope) = Scope::for_roots(roots) else {
        return LeaseCleanupReport {
            deleted_temp_files: 0,
            scope_rejected: true,
        };
    };
    let mut deleted = 0;
    if let Ok(entries) = fs::read_dir(scope.tmp_dir()) {
        for entry in entries.take(limits.max_records + 1).flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name.starts_with(TEMP_PREFIX)
                && name.ends_with(TEMP_SUFFIX)
                && entry.metadata().is_ok_and(|meta| meta.is_file())
                && fs::remove_file(entry.path()).is_ok()
            {
                deleted += 1;
            }
        }
    }
    LeaseCleanupReport {
        deleted_temp_files: deleted,
        scope_rejected: false,
    }
}

fn prepare(
    roots: &StoreRoots,
    identity: &RunIdentity,
    rights: &LeaseRights,
    consumer_id: &str,
) -> Result<(Scope, LeaseKey), LeaseError> {
    if !is_safe_token(consumer_id) {
        return Err(LeaseError::InvalidConsumer);
    }
    let key = LeaseKey::new(identity, rights).ok_or(LeaseError::InvalidKey)?;
    let scope = Scope::for_roots(roots)?;
    scope.ensure_dirs()?;
    Ok((scope, key))
}

fn create_generation(
    scope: &Scope,
    key: &LeaseKey,
    rights: &LeaseRights,
    consumer_id: &str,
    generation: u64,
    expected_index: &str,
) -> Result<LeaseGuard, LeaseError> {
    let stem = key.file_stem();
    let liveness = open_liveness(scope, &stem, consumer_id)?;
    let token = FencingToken {
        generation,
        owner_id: format!(
            "owner-{}-{}",
            std::process::id(),
            OWNER_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ),
    };
    let state = LeaseState {
        schema_version: LEASE_SCHEMA_VERSION,
        key: key.clone(),
        generation,
        token: token.clone(),
        rights: rights.clone(),
        consumers: BTreeSet::from([consumer_id.to_string()]),
        status: LeaseStatus::Active,
        record_hash: None,
    };
    write_state(scope, &stem, &state)?;
    Ok(LeaseGuard {
        roots: scope.roots.clone(),
        canonical_state: scope.canonical_state.clone(),
        key: key.clone(),
        token,
        consumer_id: consumer_id.to_string(),
        expected_index: expected_index.to_string(),
        liveness,
    })
}

fn join_existing(
    scope: &Scope,
    stem: &str,
    state: &LeaseState,
    consumer_id: &str,
    cancellation: Option<&Cancellation>,
) -> Result<Option<LivenessLock>, LeaseError> {
    if cancellation.is_some_and(Cancellation::is_canceled) {
        return Ok(None);
    }
    // Acquire the liveness lock before registering the consumer, so a failed
    // lock never leaves a registered consumer without a liveness handle.
    let liveness = open_liveness(scope, stem, consumer_id)?;
    let mut updated = state.clone();
    updated.consumers.insert(consumer_id.to_string());
    write_state(scope, stem, &updated)?;
    Ok(Some(liveness))
}
