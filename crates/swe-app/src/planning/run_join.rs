//! Internal in-flight join seam for one admitted native measurement.
//!
//! This module connects the T04 lease state machine to the same admitted
//! native seam used by [`super::run_reuse`]. It has no CLI flag, no scheduler,
//! and no CAS/extension dependency. When a caller opts in, equivalent
//! consumers share ONE in-flight measurement instead of duplicate spawns:
//!
//! 1. **Revalidate first** (`native::revalidation_issue`, T01 identity
//!    derivation, rights): a stale binding/grant/permit never enters a lease.
//! 2. **Acquire-before-run / join-window**: an in-process coordinator holds a
//!    short mutex only for state transitions; the owner acquires a T04 lease
//!    before spawning and marks its slot `InFlight`. No lock is held across
//!    subprocess execution. Concurrent equivalent consumers register as
//!    waiters on the same `LeaseKey` and block on a condvar.
//! 3. **Owner result distribution**: the owner first checks the T03 exact
//!    record store (zero spawns on hit); on miss it runs cold exactly once,
//!    revalidates before publish, and publishes through the T04 fenced
//!    `LeaseGuard::publish` inside the lease state-lock boundary. Only after
//!    a valid publish (or exact store hit) does the coordinator become
//!    `Completed` and wake waiters.
//! 4. **Revalidate before use**: each waiter re-derives T01 identity on the
//!    received observation, checks `LeaseRights` (deadline, isolation, shared
//!    rights digest), checks candidate/grant/coverage, and confirms the lease
//!    token and its consumer membership are still current. Only then does it
//!    receive the observation with `Joined` provenance and the original-run
//!    link; its invocation counter stays zero.
//!
//! A coordinator timeout is a communication failure, never proof that the
//! tool finished, and never a reason to duplicate-launch: waiters receive a
//! gap. Cancellation or revocation removes only that consumer's rights via
//! T04 and never disturbs the remaining owner/consumers. Owner loss is proven
//! solely by T04 liveness handles; a late publish from a departed generation
//! is fenced and cannot overwrite the current owner's record. This seam does
//! not own child process handles and never kills user-owned processes;
//! stopping engine-managed runs is a later runner concern.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::native::{
    self, AdmissionGap, AdmissionGapReason, NativeGrant, NativeLeg, NativeObservation, NativePlan,
    NativeResult, NativeRunRequest, NativeStatus,
};
use super::obligations::ObligationLedger;
use super::run_identity::{
    self, AxisReason, FreshnessProof, IdentityAxis, IdentityOutcome, ResolvedToolFacts, RunIdentity,
};
use super::run_lease::{
    self, AcquireOutcome, AcquireRequest, Cancellation, FencingToken, JoinOutcome, LeaseGuard,
    LeaseKey, LeaseRights, LeaseStatus,
};
use super::run_reuse::{self, LegProvenance, ReuseContext, ReuseRunRequest};
use super::run_store::{ProducerBinding, StoreLimits, StoreRoots};
use super::schedule::SchedulePlan;

pub(super) mod coordinator;

pub use coordinator::JoinCoordinator;
use coordinator::{Slot, SlotPhase, WaiterState};
use merge::merge_positive_leg;

pub(super) mod merge;

/// Distinguishes a real cold observation from a mapped stored record whose
/// `PhaseTimings` are zero because the reuse happened in another run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObservationOrigin {
    Cold,
    Mapped,
}

/// Everything the in-flight join seam needs from the caller/trusted context.
#[derive(Debug, Clone)]
pub struct JoinContext<'a> {
    pub roots: &'a StoreRoots,
    pub limits: StoreLimits,
    pub producer: &'a ProducerBinding,
    pub facts: &'a ResolvedToolFacts,
    pub freshness: &'a FreshnessProof,
    pub not_applicable: &'a [(IdentityAxis, AxisReason)],
    pub rights: &'a LeaseRights,
    pub consumer_id: &'a str,
    pub coordinator: &'a Arc<JoinCoordinator>,
    pub cancellation: Option<&'a Cancellation>,
    pub communication_timeout: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct JoinRunRequest<'a> {
    pub plan: &'a NativePlan,
    pub ledger: &'a ObligationLedger,
    pub grant: &'a NativeGrant,
    pub schedule: Option<&'a SchedulePlan>,
    /// `None` keeps exact cold behavior (default OFF).
    pub join: Option<JoinContext<'a>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JoinCounters {
    pub invoked_legs: usize,
    pub joined_legs: usize,
    pub reused_legs: usize,
    pub invoked_processes: u32,
    pub published_records: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRunResult {
    pub result: NativeResult,
    pub provenance: Vec<LegProvenance>,
    pub counters: JoinCounters,
}

fn reuse_context<'a>(ctx: &'a JoinContext<'a>) -> ReuseContext<'a> {
    ReuseContext {
        roots: ctx.roots,
        limits: ctx.limits,
        producer: ctx.producer,
        facts: ctx.facts,
        freshness: ctx.freshness,
        not_applicable: ctx.not_applicable,
    }
}

fn native_request<'a>(request: &JoinRunRequest<'a>) -> NativeRunRequest<'a> {
    NativeRunRequest {
        plan: request.plan,
        ledger: request.ledger,
        grant: request.grant,
        schedule: request.schedule,
    }
}

fn cold_result(request: &JoinRunRequest<'_>) -> JoinRunResult {
    let result = native::run(native_request(request));
    let provenance = request
        .plan
        .admitted
        .iter()
        .map(|admitted| LegProvenance::ran(&admitted.leg))
        .collect();
    JoinRunResult {
        counters: JoinCounters {
            invoked_legs: request.plan.admitted.len(),
            invoked_processes: result.total_invoke_processes,
            ..JoinCounters::default()
        },
        result,
        provenance,
    }
}

/// A truthful gap with zero spawns; never turns into a pass.
fn gap_result(request: &JoinRunRequest<'_>, detail: &str) -> JoinRunResult {
    let gaps = request
        .plan
        .admitted
        .iter()
        .map(|admitted| AdmissionGap {
            obligation_index: admitted.leg.obligation_index,
            tool: Some(admitted.leg.tool),
            reason: AdmissionGapReason::StaleExecutionGrant,
            detail: detail.to_string(),
        })
        .collect();
    JoinRunResult {
        result: NativeResult {
            binding: request.plan.binding.clone(),
            observations: Vec::new(),
            gaps,
            required_incomplete: request.plan.required_incomplete.clone(),
            total_probe_processes: 0,
            total_invoke_processes: 0,
            total_materialize_calls: 0,
            total_materialize_processes: 0,
        },
        provenance: Vec::new(),
        counters: JoinCounters::default(),
    }
}

fn expected_identity(
    request: &JoinRunRequest<'_>,
    ctx: &JoinContext<'_>,
    leg: &NativeLeg,
) -> Option<RunIdentity> {
    let expected = run_reuse::expected_observation(request.plan, leg, ctx.facts);
    let reuse_req = ReuseRunRequest {
        plan: request.plan,
        ledger: request.ledger,
        grant: request.grant,
        schedule: request.schedule,
        reuse: Some(reuse_context(ctx)),
    };
    match run_reuse::derive_for(&reuse_req, &reuse_context(ctx), &expected) {
        IdentityOutcome::Eligible(identity) => Some(identity),
        IdentityOutcome::Ineligible(_) => None,
    }
}

/// Derive the dischargeable T01 identity of a real completed observation and
/// verify its 15 pre-invocation axes match the expected identity exactly.
/// Status, coverage, and `RequestedActual` come from the observation itself,
/// never from a hypothesis about the outcome.
fn observed_identity(
    request: &JoinRunRequest<'_>,
    ctx: &JoinContext<'_>,
    leg: &NativeLeg,
    expected: &RunIdentity,
    observation: &NativeObservation,
    origin: ObservationOrigin,
) -> Option<RunIdentity> {
    if observation.tool != leg.tool
        || observation.side != leg.side
        || !matches!(
            observation.status,
            NativeStatus::ObservedClean | NativeStatus::ObservedFinding
        )
        || !observation.native_coverage.discharges_execution()
        || observation.failure.is_some()
    {
        return None;
    }
    let reuse_req = ReuseRunRequest {
        plan: request.plan,
        ledger: request.ledger,
        grant: request.grant,
        schedule: request.schedule,
        reuse: Some(reuse_context(ctx)),
    };
    let mut observed = observation.clone();
    observed.obligation_index = leg.obligation_index;
    observed.candidate = request.plan.binding.candidate.clone();
    if origin == ObservationOrigin::Cold {
        if observed.phases.invoke_processes == 0 {
            return None;
        }
    } else {
        // The immutable record already proves the original invocation; the
        // phase guard applies to a partial observation of *this* run only.
        observed.phases.invoke_processes = 1;
    }
    match run_reuse::derive_for(&reuse_req, &reuse_context(ctx), &observed) {
        IdentityOutcome::Eligible(derived)
            if derived.pre_invocation_index() == expected.pre_invocation_index() =>
        {
            Some(derived)
        }
        _ => None,
    }
}

/// Revalidate a joined observation against the consumer's own current request,
/// rights, coordinator cancellation/revocation, lease token/membership, and
/// T01 identity before returning it.
fn revalidate_join(
    request: &JoinRunRequest<'_>,
    ctx: &JoinContext<'_>,
    leg: &NativeLeg,
    expected: &RunIdentity,
    observation: &NativeObservation,
    token: &FencingToken,
    origin: ObservationOrigin,
) -> Option<NativeObservation> {
    if native::revalidation_issue(&native_request(request)).is_some()
        || ctx.cancellation.is_some_and(Cancellation::is_canceled)
    {
        return None;
    }
    let key = LeaseKey::new(expected, ctx.rights)?;
    {
        let inner = ctx.coordinator.inner.lock().expect("coordinator mutex");
        let marker = format!("{}:{}", key.identity_hash, ctx.consumer_id);
        if inner.canceled.contains(&marker) || inner.revoked.contains(&marker) {
            return None;
        }
    }
    let state = run_lease::lease_status(ctx.roots, &key)?;
    if state.generation != token.generation
        || state.token != *token
        || !state.consumers.contains(ctx.consumer_id)
        || state.status != LeaseStatus::Published
        || state.rights != *ctx.rights
    {
        return None;
    }
    let completed = observed_identity(request, ctx, leg, expected, observation, origin)?;
    if state.record_hash.as_deref() != Some(&completed.lookup_key().to_hex()) {
        return None;
    }
    let mut result = observation.clone();
    result.obligation_index = leg.obligation_index;
    result.candidate = request.plan.binding.candidate.clone();
    Some(result)
}

fn joined_result(
    request: &JoinRunRequest<'_>,
    ctx: &JoinContext<'_>,
    leg: &NativeLeg,
    identity: &RunIdentity,
    observation: &NativeObservation,
    token: &FencingToken,
    origin: ObservationOrigin,
) -> JoinRunResult {
    let Some(observation) =
        revalidate_join(request, ctx, leg, identity, observation, token, origin)
    else {
        return gap_result(request, "joined observation failed revalidation");
    };
    merge_positive_leg(
        request,
        leg,
        observation,
        LegProvenance::joined(leg, ctx.producer, &identity.lookup_key().to_hex()),
        1,
        0,
    )
}

/// Compute the T04 lease key for the supported positive leg of this request.
/// Returns `None` when the seam is not opted in or identity is ineligible.
pub fn lease_key_for(request: &JoinRunRequest<'_>, rights: &LeaseRights) -> Option<LeaseKey> {
    let leg = request
        .plan
        .admitted
        .iter()
        .find(|admitted| run_identity::is_supported_positive_leg(&admitted.leg))
        .map(|admitted| admitted.leg.clone())?;
    let ctx = request.join.as_ref()?;
    let identity = expected_identity(request, ctx, &leg)?;
    LeaseKey::new(&identity, rights)
}

/// Run the current admitted plan with an opt-in in-flight join seam.
/// Only the supported positive leg participates; all other legs stay cold.
pub fn run(request: JoinRunRequest<'_>) -> JoinRunResult {
    let Some(ctx) = request.join.clone() else {
        return cold_result(&request);
    };
    if native::revalidation_issue(&native_request(&request)).is_some() {
        return cold_result(&request);
    }
    let Some(positive) = request
        .plan
        .admitted
        .iter()
        .find(|admitted| run_identity::is_supported_positive_leg(&admitted.leg))
        .map(|admitted| admitted.leg.clone())
    else {
        return cold_result(&request);
    };
    let Some(identity) = expected_identity(&request, &ctx, &positive) else {
        return cold_result(&request);
    };
    let Some(key) = LeaseKey::new(&identity, ctx.rights) else {
        return cold_result(&request);
    };
    if ctx.cancellation.is_some_and(Cancellation::is_canceled) {
        return gap_result(&request, "consumer canceled before join");
    }

    enum Decision {
        Owner(FencingToken, Arc<Mutex<Option<LeaseGuard>>>),
        Wait,
        Gap(&'static str),
        Ready(Box<NativeObservation>, ObservationOrigin),
    }

    let decision = {
        let mut inner = ctx.coordinator.inner.lock().expect("coordinator mutex");
        let marker = format!("{}:{}", key.identity_hash, ctx.consumer_id);
        let is_canceled = inner.canceled.contains(&marker);
        let is_revoked = inner.revoked.contains(&marker);
        match inner.slots.get_mut(&key.identity_hash) {
            Some(slot) if slot.key == key && slot.rights == *ctx.rights => {
                if is_canceled {
                    Decision::Gap("consumer canceled before join")
                } else if is_revoked {
                    Decision::Gap("consumer revoked")
                } else {
                    match slot.phase {
                        SlotPhase::Completed => match slot.observation.clone() {
                            Some(observation) => Decision::Ready(
                                Box::new(observation),
                                if slot.mapped {
                                    ObservationOrigin::Mapped
                                } else {
                                    ObservationOrigin::Cold
                                },
                            ),
                            None => Decision::Gap("completed slot has no observation"),
                        },
                        SlotPhase::InFlight => {
                            slot.waiters
                                .entry(ctx.consumer_id.to_string())
                                .or_insert(WaiterState::Active);
                            Decision::Wait
                        }
                        SlotPhase::OwnerLost => Decision::Gap("owner lost before publish"),
                        SlotPhase::Failed => Decision::Gap("owner could not publish measurement"),
                        SlotPhase::CommunicationTimeout => Decision::Gap("communication timeout"),
                    }
                }
            }
            Some(_) => Decision::Gap("lease key or rights changed"),
            None => {
                // Acquire the T04 lease while the coordinator lock is still
                // held: both operations are short state transitions with no
                // subprocess, so no second equivalent client can enter
                // BecomeOwner and duplicate-launch before this slot exists.
                let lease = run_lease::acquire(AcquireRequest {
                    roots: ctx.roots,
                    limits: ctx.limits,
                    identity: &identity,
                    rights: ctx.rights,
                    consumer_id: ctx.consumer_id,
                    cancellation: ctx.cancellation,
                });
                match lease {
                    AcquireOutcome::Acquired(guard) | AcquireOutcome::Joined(guard) => {
                        let token = guard.token().clone();
                        let owner_guard = Arc::new(Mutex::new(Some(*guard)));
                        inner.slots.insert(
                            key.identity_hash.clone(),
                            Slot {
                                key: key.clone(),
                                rights: ctx.rights.clone(),
                                token: token.clone(),
                                phase: SlotPhase::InFlight,
                                observation: None,
                                mapped: false,
                                owner_guard: Arc::clone(&owner_guard),
                                waiters: BTreeMap::new(),
                            },
                        );
                        ctx.coordinator.ready.notify_all();
                        Decision::Owner(token, owner_guard)
                    }
                    AcquireOutcome::Canceled => Decision::Gap("owner canceled before run"),
                    AcquireOutcome::Contended => Decision::Gap("owner alive in another process"),
                    AcquireOutcome::Failed(_) => Decision::Gap("lease unavailable"),
                }
            }
        }
    };

    match decision {
        Decision::Ready(observation, origin) => {
            join_and_finish(&request, &ctx, &positive, &identity, &observation, origin)
        }
        Decision::Gap(reason) => gap_result(&request, reason),
        Decision::Wait => wait_for_owner(&request, &ctx, &positive, &identity, &key),
        Decision::Owner(token, owner_guard) => become_owner(
            &request,
            &ctx,
            &positive,
            &identity,
            &key,
            token,
            owner_guard,
        ),
    }
}

/// A joined consumer's lease membership and fencing token. Releasing on drop
/// removes only this consumer's liveness lock; the owner's state stays intact.
struct JoinedConsumer {
    guard: Option<LeaseGuard>,
    token: FencingToken,
}

impl Drop for JoinedConsumer {
    fn drop(&mut self) {
        if let Some(mut guard) = self.guard.take() {
            let _ = guard.release_consumer();
        }
    }
}

fn join_consumer(ctx: &JoinContext<'_>, identity: &RunIdentity) -> Option<JoinedConsumer> {
    match run_lease::join(AcquireRequest {
        roots: ctx.roots,
        limits: ctx.limits,
        identity,
        rights: ctx.rights,
        consumer_id: ctx.consumer_id,
        cancellation: ctx.cancellation,
    }) {
        JoinOutcome::Joined(guard) => Some(JoinedConsumer {
            token: guard.token().clone(),
            guard: Some(*guard),
        }),
        _ => None,
    }
}

fn join_and_finish(
    request: &JoinRunRequest<'_>,
    ctx: &JoinContext<'_>,
    leg: &NativeLeg,
    identity: &RunIdentity,
    observation: &NativeObservation,
    origin: ObservationOrigin,
) -> JoinRunResult {
    let Some(joined) = join_consumer(ctx, identity) else {
        return gap_result(request, "failed to join owner lease");
    };
    joined_result(
        request,
        ctx,
        leg,
        identity,
        observation,
        &joined.token,
        origin,
    )
}

fn wait_for_owner(
    request: &JoinRunRequest<'_>,
    ctx: &JoinContext<'_>,
    leg: &NativeLeg,
    identity: &RunIdentity,
    key: &LeaseKey,
) -> JoinRunResult {
    // Register lease membership under the state lock before taking the
    // coordinator lock, keeping lock ordering uniform.
    let Some(joined) = join_consumer(ctx, identity) else {
        return gap_result(request, "failed to join owner lease");
    };
    let mut inner = ctx.coordinator.inner.lock().expect("coordinator mutex");
    loop {
        let marker = format!("{}:{}", key.identity_hash, ctx.consumer_id);
        let is_canceled = inner.canceled.contains(&marker);
        let is_revoked = inner.revoked.contains(&marker);
        let Some(slot) = inner.slots.get_mut(&key.identity_hash) else {
            return gap_result(request, "owner slot disappeared before publish");
        };
        let waiter = slot.waiters.get(ctx.consumer_id).copied();
        if is_canceled {
            return gap_result(request, "consumer canceled while waiting");
        }
        if is_revoked || waiter != Some(WaiterState::Active) {
            return gap_result(request, "consumer canceled or revoked while waiting");
        }
        if slot.phase != SlotPhase::InFlight {
            let completed = match (slot.phase, slot.observation.clone(), slot.mapped) {
                (SlotPhase::Completed, Some(observation), mapped) => Some((
                    observation,
                    if mapped {
                        ObservationOrigin::Mapped
                    } else {
                        ObservationOrigin::Cold
                    },
                )),
                (SlotPhase::OwnerLost, ..) => {
                    return gap_result(request, "owner lost before publish");
                }
                (SlotPhase::Failed, ..) => {
                    return gap_result(request, "owner could not publish measurement");
                }
                (SlotPhase::CommunicationTimeout, ..) => {
                    return gap_result(request, "communication timeout");
                }
                _ => return gap_result(request, "in-flight slot ended without result"),
            };
            // Release the coordinator lock before revalidation reads lease
            // state under the state lock (consistent lock ordering).
            drop(inner);
            let (observation, origin) = completed.expect("completed observation");
            return joined_result(
                request,
                ctx,
                leg,
                identity,
                &observation,
                &joined.token,
                origin,
            );
        }
        if ctx.cancellation.is_some_and(Cancellation::is_canceled) {
            return gap_result(request, "consumer canceled while waiting");
        }
        inner = match ctx.communication_timeout {
            Some(timeout) => {
                ctx.coordinator
                    .ready
                    .wait_timeout(inner, timeout)
                    .expect("coordinator mutex")
                    .0
            }
            None => ctx
                .coordinator
                .ready
                .wait(inner)
                .expect("coordinator mutex"),
        };
        if let Some(slot) = inner.slots.get_mut(&key.identity_hash)
            && slot.phase == SlotPhase::InFlight
            && ctx.communication_timeout.is_some()
            && slot.waiters.get(ctx.consumer_id) == Some(&WaiterState::Active)
        {
            slot.waiters
                .insert(ctx.consumer_id.to_string(), WaiterState::Canceled);
            return gap_result(request, "communication timeout");
        }
    }
}

fn become_owner(
    request: &JoinRunRequest<'_>,
    ctx: &JoinContext<'_>,
    leg: &NativeLeg,
    identity: &RunIdentity,
    key: &LeaseKey,
    token: FencingToken,
    owner_guard: Arc<Mutex<Option<LeaseGuard>>>,
) -> JoinRunResult {
    // Exact store hit: no spawn, no publish, but broadcast the mapped
    // observation to waiting equivalent consumers.
    let lookup_ctx = reuse_context(ctx);
    let reuse_req = ReuseRunRequest {
        plan: request.plan,
        ledger: request.ledger,
        grant: request.grant,
        schedule: request.schedule,
        reuse: Some(lookup_ctx.clone()),
    };
    if let Some((observation, provenance)) =
        run_reuse::lookup_completed_for_leg(&reuse_req, &lookup_ctx, leg)
        && observed_identity(
            request,
            ctx,
            leg,
            identity,
            &observation,
            ObservationOrigin::Mapped,
        )
        .is_some()
    {
        let confirmed = provenance.identity_hash.as_deref().is_some_and(|hash| {
            owner_guard
                .lock()
                .expect("owner handle")
                .as_ref()
                .is_some_and(|guard| guard.confirm_published(hash))
        });
        if !confirmed {
            finish_owner_slot(ctx.coordinator, key, &token, &owner_guard, None);
            return gap_result(request, "store hit lease state stale");
        }
        let completed = complete_slot(ctx.coordinator, key, &token, observation.clone(), true);
        let joined = merge_positive_leg(request, leg, observation, provenance, 0, 1);
        if !completed {
            finish_owner_slot(ctx.coordinator, key, &token, &owner_guard, None);
        }
        return joined;
    }

    // Cold execution happens with no lease or coordinator lock held.
    let cold = run_reuse::run(ReuseRunRequest {
        reuse: None,
        ..reuse_req
    });
    let result = cold.result;
    let mut provenance = cold.provenance;
    let mut published = 0;
    let mut slot_completion = None;
    if let Some(observation) = result.observations.iter().find(|obs| {
        obs.obligation_index == leg.obligation_index && obs.tool == leg.tool && obs.side == leg.side
    }) && native::revalidation_issue(&native_request(request)).is_none()
        && let Some(completed) = observed_identity(
            request,
            ctx,
            leg,
            identity,
            observation,
            ObservationOrigin::Cold,
        )
    {
        let index_digest = completed.pre_invocation_index();
        let publish = owner_guard
            .lock()
            .expect("owner handle")
            .as_ref()
            .map(|guard| {
                guard.publish(super::run_lease::GuardPublishRequest {
                    identity: &completed,
                    lookup_index: &index_digest,
                    producer: ctx.producer,
                    observation,
                    limits: ctx.limits,
                })
            });
        match publish {
            Some(super::run_lease::GuardPublishOutcome::Published(_)) => {
                published = 1;
                slot_completion = Some((observation.clone(), false));
            }
            Some(super::run_lease::GuardPublishOutcome::Skipped(
                super::run_store::PublishSkipReason::AlreadyPresent,
            )) => {
                // An equivalent record raced into the store; broadcast the
                // verified mapped observation so waiters still get a result.
                if let Some((mapped, provenance)) =
                    run_reuse::lookup_completed_for_leg(&reuse_req, &lookup_ctx, leg)
                    && observed_identity(
                        request,
                        ctx,
                        leg,
                        identity,
                        &mapped,
                        ObservationOrigin::Mapped,
                    )
                    .is_some()
                    && provenance.identity_hash.as_deref().is_some_and(|hash| {
                        owner_guard
                            .lock()
                            .expect("owner handle")
                            .as_ref()
                            .is_some_and(|guard| guard.confirm_published(hash))
                    })
                {
                    slot_completion = Some((mapped, true));
                }
            }
            Some(super::run_lease::GuardPublishOutcome::StaleOwner) => {
                ctx.coordinator
                    .signal_owner_loss(&key.identity_hash, &token);
            }
            _ => {}
        }
    }
    finish_owner_slot(ctx.coordinator, key, &token, &owner_guard, slot_completion);
    if published == 0 && result.observations.is_empty() {
        provenance.clear();
    }
    JoinRunResult {
        counters: JoinCounters {
            invoked_legs: request.plan.admitted.len(),
            invoked_processes: result.total_invoke_processes,
            published_records: published,
            ..JoinCounters::default()
        },
        result,
        provenance,
    }
}

/// Every owner exit reaches either `Completed` or `Failed` before its guard is
/// released, so no waiter can block on an InFlight slot after the owner leaves.
fn finish_owner_slot(
    coordinator: &JoinCoordinator,
    key: &LeaseKey,
    token: &FencingToken,
    owner_guard: &Arc<Mutex<Option<LeaseGuard>>>,
    completion: Option<(NativeObservation, bool)>,
) {
    if let Some((observation, mapped)) = completion
        && complete_slot(coordinator, key, token, observation, mapped)
    {
        return;
    }
    coordinator.fail_slot(&key.identity_hash, token);
    if let Some(mut guard) = owner_guard.lock().expect("owner handle").take() {
        let _ = guard.release_consumer();
    }
}

fn complete_slot(
    coordinator: &JoinCoordinator,
    key: &LeaseKey,
    token: &FencingToken,
    observation: NativeObservation,
    mapped: bool,
) -> bool {
    let mut inner = coordinator.inner.lock().expect("coordinator mutex");
    if let Some(slot) = inner.slots.get_mut(&key.identity_hash)
        && slot.phase == SlotPhase::InFlight
        && slot.token == *token
    {
        slot.phase = SlotPhase::Completed;
        slot.observation = Some(observation);
        slot.mapped = mapped;
        coordinator.ready.notify_all();
        return true;
    }
    false
}
