//! Deterministic lease transition tests using real OS file locks and explicit
//! fencing tokens; no wall-clock waiting or sleep-to-pass.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};

use sha2::{Digest, Sha256};

use super::*;
use crate::planning::internal::{BoundCandidate, NativeCoverageState};
use crate::planning::native::{
    CoverageState, NativeObservation, NativeSide, NativeStatus, NativeTool, PolicySource,
    RequestedActual,
};
use crate::planning::run_identity::{IdentityAxis, IdentityHash, RUN_IDENTITY_VERSION, RunnerAxis};
use crate::planning::run_store::ProducerBinding;

fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in bytes.as_ref() {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Minimal identity with a valid version and 64-hex lookup key. Identity
/// derivation is covered by `run_identity`; these tests target lease state.
fn test_identity(label: &str) -> RunIdentity {
    let canonical = format!("v{RUN_IDENTITY_VERSION}\tlease-test\t{label}\n");
    RunIdentity {
        version: RUN_IDENTITY_VERSION,
        axes: BTreeMap::from([(
            IdentityAxis::Runner,
            crate::planning::run_identity::AxisValue::Runner(RunnerAxis {
                runner_version: label.to_string(),
                toolchain_revision: String::new(),
                policy_revision: String::new(),
            }),
        )]),
        lookup_hash: IdentityHash::from_bytes(Sha256::digest(canonical.as_bytes()).into()),
        canonical,
    }
}

/// Same 15 pre-invocation axes, different outcome-dependent canonical/hash.
fn outcome_identity(identity: &RunIdentity, label: &str) -> RunIdentity {
    let canonical = format!(
        "{}{}\t{label}\n",
        identity.canonical,
        identity.lookup_hash.to_hex()
    );
    RunIdentity {
        version: identity.version,
        axes: identity.axes.clone(),
        lookup_hash: IdentityHash::from_bytes(Sha256::digest(canonical.as_bytes()).into()),
        canonical,
    }
}

fn observation() -> NativeObservation {
    NativeObservation {
        obligation_index: 0,
        tool: NativeTool::RuffLintFormat,
        side: NativeSide::Head,
        candidate: BoundCandidate {
            base: crate::planning::obligations::RevisionId("a".repeat(40)),
            head: crate::planning::obligations::RevisionId("b".repeat(40)),
            view: crate::planning::obligations::ViewId("worktree".into()),
        },
        status: NativeStatus::ObservedClean,
        native_coverage: CoverageState::ExecutionDischarged,
        internal_coverage: NativeCoverageState::NotDischarged,
        findings: Vec::new(),
        collected_nodes: Vec::new(),
        requested_actual: RequestedActual {
            requested: vec!["pkg/provider.py".into()],
            accepted: vec!["pkg/provider.py".into()],
            actual: Vec::new(),
            unsupported: Vec::new(),
        },
        phases: crate::planning::native::PhaseTimings {
            probe_processes: 1,
            invoke_processes: 2,
            ..Default::default()
        },
        tool_executable: None,
        observed_version: Some("0.11.13".into()),
        native_exit: None,
        files_analyzed: None,
        failure: None,
    }
}

struct Env {
    roots: StoreRoots,
    limits: StoreLimits,
    identity: RunIdentity,
    rights: LeaseRights,
    producer: ProducerBinding,
    obs: NativeObservation,
    lookup_index: String,
}

impl Env {
    fn new(label: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.tmp")
            .join(format!("run-lease-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for name in ["state", "candidate", "receipt", "artifacts"] {
            fs::create_dir_all(dir.join(name)).unwrap();
        }
        let roots = StoreRoots {
            state_root: dir.join("state"),
            candidate_root: dir.join("candidate"),
            receipt_root: dir.join("receipt"),
            artifacts_root: dir.join("artifacts"),
        };
        let identity = test_identity(label);
        let rights =
            LeaseRights::new(30_000, RunnerIsolation::HostBounded, &hex([1u8; 32])).unwrap();
        let producer = ProducerBinding {
            producer_id: "lease-producer".into(),
            trust_source: PolicySource::TrustedPolicy,
            policy_revision: "policy-1".into(),
            policy_digest: hex([2u8; 32]),
            original_run_digest: hex([3u8; 32]),
            original_run_ref: "run:original-1".into(),
        };
        let lookup_index = identity.pre_invocation_index();
        Self {
            roots,
            limits: StoreLimits::default(),
            identity,
            rights,
            producer,
            obs: observation(),
            lookup_index,
        }
    }

    fn req<'a>(
        &'a self,
        consumer_id: &'a str,
        cancellation: Option<&'a Cancellation>,
    ) -> AcquireRequest<'a> {
        AcquireRequest {
            roots: &self.roots,
            limits: self.limits,
            identity: &self.identity,
            rights: &self.rights,
            consumer_id,
            cancellation,
        }
    }

    fn publish(&self, guard: &LeaseGuard) -> GuardPublishOutcome {
        guard.publish(GuardPublishRequest {
            identity: &self.identity,
            lookup_index: &self.lookup_index,
            producer: &self.producer,
            observation: &self.obs,
            limits: self.limits,
        })
    }

    fn state_path(&self) -> PathBuf {
        let stem = self.identity.lookup_key().to_hex();
        self.roots
            .state_root
            .join(storage::LEASES_DIR)
            .join(format!("{stem}.json"))
    }

    fn lock_path(&self, consumer_id: &str) -> PathBuf {
        let stem = self.identity.lookup_key().to_hex();
        self.roots
            .state_root
            .join(storage::LEASES_DIR)
            .join("locks")
            .join(format!("{stem}.{consumer_id}.lock"))
    }

    fn record_count(&self) -> usize {
        fs::read_dir(self.roots.state_root.join("records/v1"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
                    .count()
            })
            .unwrap_or(0)
    }
}

#[test]
fn concurrent_acquire_has_exactly_one_owner_epoch() {
    let env = Env::new("concurrent");
    let threads = 8;
    let barrier = Arc::new(Barrier::new(threads));
    let handles: Vec<_> = (0..threads)
        .map(|index| {
            let barrier = Arc::clone(&barrier);
            let roots = env.roots.clone();
            let limits = env.limits;
            let identity = env.identity.clone();
            let rights = env.rights.clone();
            std::thread::spawn(move || {
                let consumer = format!("consumer-{index}");
                let request = AcquireRequest {
                    roots: &roots,
                    limits,
                    identity: &identity,
                    rights: &rights,
                    consumer_id: &consumer,
                    cancellation: None,
                };
                barrier.wait();
                match acquire(request) {
                    AcquireOutcome::Acquired(guard) | AcquireOutcome::Joined(guard) => *guard,
                    other => panic!("unexpected acquire outcome: {other:?}"),
                }
            })
        })
        .collect();
    let guards: Vec<LeaseGuard> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let generation = guards[0].token().generation;
    assert_eq!(generation, 1);
    assert!(guards.iter().all(|g| g.token().generation == generation));
    assert!(guards.iter().all(|g| g.token() == guards[0].token()));
    let state = guards[0].status().unwrap();
    assert_eq!(state.generation, 1);
    assert_eq!(state.consumers.len(), threads);
    for guard in guards {
        guard.release().unwrap();
    }
    assert!(!env.state_path().exists());
}

#[test]
fn canceled_waiter_leaves_no_residue_or_rights() {
    let env = Env::new("canceled");
    let cancel = Cancellation::new();
    cancel.cancel();
    assert!(matches!(
        acquire(env.req("canceled-owner", Some(&cancel))),
        AcquireOutcome::Canceled
    ));
    assert!(!env.state_path().exists());
    assert!(!env.lock_path("canceled-owner").exists());
    assert_eq!(env.record_count(), 0);

    let owner = match acquire(env.req("live-owner", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    assert!(matches!(
        join(env.req("canceled-joiner", Some(&cancel))),
        JoinOutcome::Canceled
    ));
    let before = owner.status().unwrap();
    assert_eq!(before.consumers, BTreeSet::from(["live-owner".to_string()]));
    assert!(!env.lock_path("canceled-joiner").exists());
    owner.release().unwrap();
}

#[test]
fn owner_loss_requires_live_owner_and_allows_legitimate_takeover() {
    let env = Env::new("takeover");
    let mut owner_a = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    // TTL is large and unexpired; live OS lock alone blocks takeover.
    assert!(matches!(
        takeover(env.req("owner-b", None)),
        TakeoverOutcome::OwnerAlive
    ));
    owner_a.abort_without_release();
    let mut owner_b = match takeover(env.req("owner-b", None)) {
        TakeoverOutcome::TakenOver(guard) => *guard,
        other => panic!("expected takeover: {other:?}"),
    };
    assert_eq!(owner_b.token().generation, 2);
    let state = owner_b.status().unwrap();
    assert_eq!(state.generation, 2);
    assert_eq!(state.consumers, BTreeSet::from(["owner-b".to_string()]));
    // Joining B while alive shares generation 2; no new generation issued.
    let joiner = match join(env.req("consumer-c", None)) {
        JoinOutcome::Joined(guard) => *guard,
        other => panic!("expected join: {other:?}"),
    };
    assert_eq!(joiner.token(), owner_b.token());
    assert!(matches!(
        takeover(env.req("owner-d", None)),
        TakeoverOutcome::OwnerAlive
    ));
    owner_b.release_consumer().unwrap();
    // B departed but C still holds its liveness lock, so no takeover.
    assert!(matches!(
        takeover(env.req("owner-d", None)),
        TakeoverOutcome::OwnerAlive
    ));
    joiner.release().unwrap();
    assert!(!env.state_path().exists());
}

#[test]
fn stale_owner_late_publish_is_rejected_and_current_record_untouched() {
    let env = Env::new("stale-publish");
    let mut stale = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    stale.abort_without_release();
    let current = match takeover(env.req("owner-b", None)) {
        TakeoverOutcome::TakenOver(guard) => *guard,
        other => panic!("expected takeover: {other:?}"),
    };
    let published = env.publish(&current);
    assert!(
        matches!(published, GuardPublishOutcome::Published(_)),
        "{published:?}"
    );
    let state_before = current.status().unwrap();
    let before_bytes = fs::read(env.state_path()).unwrap();
    assert_eq!(env.record_count(), 1);
    assert_eq!(env.publish(&stale), GuardPublishOutcome::StaleOwner);
    assert_eq!(fs::read(env.state_path()).unwrap(), before_bytes);
    assert_eq!(current.status().unwrap(), state_before);
    assert_eq!(env.record_count(), 1);
    current.release().unwrap();
}

#[test]
fn stale_release_cannot_delete_new_owner_lease_or_record() {
    let env = Env::new("stale-release");
    let mut stale = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    stale.abort_without_release();
    let current = match takeover(env.req("owner-b", None)) {
        TakeoverOutcome::TakenOver(guard) => *guard,
        other => panic!("expected takeover: {other:?}"),
    };
    assert!(matches!(
        env.publish(&current),
        GuardPublishOutcome::Published(_)
    ));
    let before_bytes = fs::read(env.state_path()).unwrap();

    stale.release().unwrap();
    assert_eq!(fs::read(env.state_path()).unwrap(), before_bytes);
    assert_eq!(env.record_count(), 1);
    assert_eq!(
        current.status().unwrap().consumers,
        BTreeSet::from(["owner-b".to_string()])
    );

    // Departing last consumer removes only lease state, never the record.
    current.release().unwrap();
    assert!(!env.state_path().exists());
    assert_eq!(env.record_count(), 1);
}

#[test]
fn partial_publish_is_invisible_and_cleanup_is_scoped() {
    let env = Env::new("partial");
    let guard = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    let canonical_state = fs::canonicalize(&env.roots.state_root).unwrap();
    let record_dir = canonical_state.join("records/v1");
    fs::create_dir_all(&record_dir).unwrap();
    fs::create_dir_all(canonical_state.join("tmp")).unwrap();
    let record_name = format!("{}.json", env.identity.lookup_key().to_hex());
    fs::create_dir(record_dir.join(&record_name)).unwrap();
    fs::write(
        canonical_state.join("tmp/.run-store-partial.tmp"),
        b"{\"schema_version\":2,\"body\":",
    )
    .unwrap();
    let lease_tmp = canonical_state.join(storage::LEASES_DIR).join("tmp");
    fs::write(lease_tmp.join(".lease-partial.tmp"), b"{\"generation\":").unwrap();
    fs::write(lease_tmp.join("foreign.tmp"), b"keep").unwrap();

    assert!(matches!(
        env.publish(&guard),
        GuardPublishOutcome::Skipped(run_store::PublishSkipReason::AlreadyPresent)
    ));
    assert_eq!(
        run_store::lookup_by_index(
            &env.roots,
            &env.lookup_index,
            &env.producer,
            env.limits,
            |_| true,
        ),
        None
    );
    let state = guard.status().unwrap();
    assert_eq!(state.status, LeaseStatus::Active);
    assert_eq!(state.record_hash, None);

    let report = cleanup_leases(&env.roots, env.limits);
    assert_eq!(report.deleted_temp_files, 1);
    assert!(!report.scope_rejected);
    assert!(lease_tmp.join("foreign.tmp").exists());
    assert!(record_dir.join(&record_name).is_dir());
    assert!(env.state_path().exists());
    guard.release().unwrap();
}

#[test]
fn join_rejects_mismatched_deadline_or_isolation() {
    let env = Env::new("rights-mismatch");
    let owner = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };

    let other_deadline =
        LeaseRights::new(60_000, RunnerIsolation::HostBounded, &hex([1u8; 32])).unwrap();
    let other_isolation =
        LeaseRights::new(30_000, RunnerIsolation::MandatoryIsolated, &hex([1u8; 32])).unwrap();
    for (consumer, rights) in [
        ("deadline-b", &other_deadline),
        ("isolation-b", &other_isolation),
    ] {
        let request = AcquireRequest {
            roots: &env.roots,
            limits: env.limits,
            identity: &env.identity,
            rights,
            consumer_id: consumer,
            cancellation: None,
        };
        assert!(matches!(join(request.clone()), JoinOutcome::RightsMismatch));
        assert!(matches!(
            acquire(request),
            AcquireOutcome::Failed(LeaseError::InvalidRights)
        ));
        assert!(!env.lock_path(consumer).exists());
    }
    assert_eq!(
        owner.status().unwrap().consumers,
        BTreeSet::from(["owner-a".to_string()])
    );
    owner.release().unwrap();
}

#[test]
fn same_index_different_outcome_publish_is_allowed() {
    let env = Env::new("same-index-outcome");
    let guard = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    let observed = outcome_identity(&env.identity, "observed-outcome");
    assert_eq!(
        observed.pre_invocation_index(),
        env.identity.pre_invocation_index()
    );
    assert_ne!(observed.lookup_key(), env.identity.lookup_key());
    let outcome = guard.publish(GuardPublishRequest {
        identity: &observed,
        lookup_index: &observed.pre_invocation_index(),
        producer: &env.producer,
        observation: &env.obs,
        limits: env.limits,
    });
    assert!(matches!(outcome, GuardPublishOutcome::Published(_)));
    assert_eq!(env.record_count(), 1);
    assert_eq!(
        guard.status().unwrap().record_hash,
        Some(observed.lookup_key().to_hex())
    );
    guard.release().unwrap();
}

#[test]
fn cross_identity_publish_is_rejected_and_state_untouched() {
    let env = Env::new("cross-identity");
    let guard = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    let before = fs::read(env.state_path()).unwrap();
    let foreign = test_identity("foreign-measurement");
    let outcome = guard.publish(GuardPublishRequest {
        identity: &foreign,
        lookup_index: &foreign.pre_invocation_index(),
        producer: &env.producer,
        observation: &env.obs,
        limits: env.limits,
    });
    assert_eq!(outcome, GuardPublishOutcome::StaleOwner);
    assert_eq!(fs::read(env.state_path()).unwrap(), before);
    assert_eq!(env.record_count(), 0);
    assert_eq!(guard.status().unwrap().record_hash, None);
    guard.release().unwrap();
}

#[test]
fn publish_after_release_is_rejected_and_current_occupant_untouched() {
    let env = Env::new("departed-publish");
    let mut departed = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    let current = match join(env.req("owner-b", None)) {
        JoinOutcome::Joined(guard) => *guard,
        other => panic!("expected join: {other:?}"),
    };
    departed.release_consumer().unwrap();
    assert_eq!(env.publish(&departed), GuardPublishOutcome::StaleOwner);
    let state_after_departure = fs::read(env.state_path()).unwrap();
    assert_eq!(env.record_count(), 0);
    assert_eq!(
        current.status().unwrap().consumers,
        BTreeSet::from(["owner-b".to_string()])
    );

    assert!(matches!(
        env.publish(&current),
        GuardPublishOutcome::Published(_)
    ));
    let state_after_publish = fs::read(env.state_path()).unwrap();
    let records: Vec<Vec<u8>> = fs::read_dir(env.roots.state_root.join("records/v1"))
        .unwrap()
        .flatten()
        .map(|entry| fs::read(entry.path()).unwrap())
        .collect();
    assert_eq!(records.len(), 1);
    assert_eq!(env.publish(&departed), GuardPublishOutcome::StaleOwner);
    assert_eq!(fs::read(env.state_path()).unwrap(), state_after_publish);
    assert_ne!(state_after_publish, state_after_departure);
    assert_eq!(
        fs::read_dir(env.roots.state_root.join("records/v1"))
            .unwrap()
            .flatten()
            .map(|entry| fs::read(entry.path()).unwrap())
            .collect::<Vec<_>>(),
        records
    );
    current.release().unwrap();
    assert_eq!(
        env.publish(&departed),
        GuardPublishOutcome::Failed(LeaseError::StateCorrupt)
    );
    assert_eq!(env.record_count(), 1);
}

#[test]
fn oversize_state_is_rejected_before_full_read() {
    let env = Env::new("oversize-state");
    let guard = match acquire(env.req("owner-a", None)) {
        AcquireOutcome::Acquired(guard) => *guard,
        other => panic!("expected acquire: {other:?}"),
    };
    fs::write(env.state_path(), vec![b'x'; 64 * 1024 + 1]).unwrap();
    assert_eq!(guard.status(), Err(LeaseError::StateCorrupt));
    assert_eq!(
        env.publish(&guard),
        GuardPublishOutcome::Failed(LeaseError::StateCorrupt)
    );
    assert_eq!(env.record_count(), 0);
    guard.release().unwrap();
}
