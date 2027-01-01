//! In-process coordinator for one shared in-flight native measurement.
//!
//! Holds only short state transitions (never a subprocess); consumers wait on
//! the condvar and revalidate the published T01/T04 state after waking.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex};

use super::super::native::NativeObservation;
use super::super::run_lease::{FencingToken, LeaseGuard, LeaseKey, LeaseRights};

/// Terminal or active phase of one shared in-flight measurement slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SlotPhase {
    InFlight,
    Completed,
    OwnerLost,
    Failed,
    CommunicationTimeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WaiterState {
    Active,
    Canceled,
    Revoked,
}

#[derive(Debug)]
pub(super) struct Slot {
    pub(super) key: LeaseKey,
    pub(super) rights: LeaseRights,
    pub(super) token: FencingToken,
    pub(super) phase: SlotPhase,
    pub(super) observation: Option<NativeObservation>,
    pub(super) mapped: bool,
    pub(super) owner_guard: Arc<Mutex<Option<LeaseGuard>>>,
    pub(super) waiters: BTreeMap<String, WaiterState>,
}

#[derive(Default)]
pub(super) struct CoordinatorInner {
    pub(super) slots: BTreeMap<String, Slot>,
    pub(super) revoked: BTreeSet<String>,
    pub(super) canceled: BTreeSet<String>,
}

/// In-process synchronization for consumers sharing one T04 lease.
#[derive(Default)]
pub struct JoinCoordinator {
    pub(super) inner: Mutex<CoordinatorInner>,
    pub(super) ready: Condvar,
}

impl std::fmt::Debug for JoinCoordinator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JoinCoordinator")
            .finish_non_exhaustive()
    }
}

impl JoinCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Deterministic consumer cancellation used by tests and by callers that
    /// withdraw a participant without affecting the owner or other waiters.
    pub fn cancel_consumer(&self, identity_hash: &str, consumer_id: &str) {
        let mut inner = self.inner.lock().expect("coordinator mutex");
        inner
            .canceled
            .insert(format!("{identity_hash}:{consumer_id}"));
        if let Some(slot) = inner.slots.get_mut(identity_hash)
            && slot.phase == SlotPhase::InFlight
            && let Some(state) = slot.waiters.get_mut(consumer_id)
        {
            *state = WaiterState::Canceled;
        }
        self.ready.notify_all();
    }

    /// Revoke a consumer's right to receive the shared result.
    pub fn revoke_consumer(&self, identity_hash: &str, consumer_id: &str) {
        let mut inner = self.inner.lock().expect("coordinator mutex");
        inner
            .revoked
            .insert(format!("{identity_hash}:{consumer_id}"));
        if let Some(slot) = inner.slots.get_mut(identity_hash)
            && slot.phase == SlotPhase::InFlight
            && let Some(state) = slot.waiters.get_mut(consumer_id)
        {
            *state = WaiterState::Revoked;
        }
        self.ready.notify_all();
    }

    /// Signal communication timeout without asserting tool completion.
    pub fn signal_communication_timeout(&self, identity_hash: &str) {
        let mut inner = self.inner.lock().expect("coordinator mutex");
        if let Some(slot) = inner.slots.get_mut(identity_hash)
            && slot.phase == SlotPhase::InFlight
        {
            slot.phase = SlotPhase::CommunicationTimeout;
        }
        self.ready.notify_all();
    }

    /// Terminal failure for one generation: unblocks every waiter with a gap
    /// without asserting tool completion. Never affects a newer token.
    pub fn fail_slot(&self, identity_hash: &str, token: &FencingToken) {
        let mut inner = self.inner.lock().expect("coordinator mutex");
        if let Some(slot) = inner.slots.get_mut(identity_hash)
            && slot.phase == SlotPhase::InFlight
            && slot.token == *token
        {
            slot.phase = SlotPhase::Failed;
            slot.owner_guard.lock().expect("owner handle").take();
        }
        self.ready.notify_all();
    }

    /// Signal owner loss for one generation; never affects a newer token.
    pub fn signal_owner_loss(&self, identity_hash: &str, token: &FencingToken) {
        let mut inner = self.inner.lock().expect("coordinator mutex");
        if let Some(slot) = inner.slots.get_mut(identity_hash)
            && slot.phase == SlotPhase::InFlight
            && slot.token == *token
        {
            slot.phase = SlotPhase::OwnerLost;
            slot.owner_guard.lock().expect("owner handle").take();
        }
        self.ready.notify_all();
    }

    /// Block until a slot exists for this identity, without polling or sleep.
    pub fn wait_for_slot(&self, identity_hash: &str) {
        let mut inner = self.inner.lock().expect("coordinator mutex");
        while !inner.slots.contains_key(identity_hash) {
            inner = self.ready.wait(inner).expect("coordinator mutex");
        }
    }

    /// Deterministic abrupt-loss simulation: drop only the engine-owned
    /// liveness handle without running cleanup, so T04 takeover can prove
    /// liveness from the OS handle alone. Never kills user-owned processes.
    pub fn force_owner_loss(&self, identity_hash: &str) -> Option<FencingToken> {
        let mut inner = self.inner.lock().expect("coordinator mutex");
        let slot = inner.slots.get_mut(identity_hash)?;
        if slot.phase != SlotPhase::InFlight {
            return None;
        }
        slot.phase = SlotPhase::OwnerLost;
        slot.owner_guard.lock().expect("owner handle").take();
        let token = slot.token.clone();
        drop(inner);
        self.ready.notify_all();
        Some(token)
    }
}
