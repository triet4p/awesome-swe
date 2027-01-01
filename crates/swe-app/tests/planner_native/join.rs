//! Real-tool in-flight join seam tests: one spawn shared by equivalent
//! consumers, cancellation, drift, revocation, timeout, and owner loss.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier, mpsc};
use std::time::Duration;

use sha2::{Digest, Sha256};
use swe_app::planning::external::RunnerIsolation;
use swe_app::planning::native::{
    self, NativeAdmissionRequest, NativeGrant, NativeLeg, NativeObservation, NativePlan,
    NativeStatus, NativeTool, VersionContract, admit,
};
use swe_app::planning::run_identity::{FreshnessProof, ResolvedToolFacts};
use swe_app::planning::run_join::{self, JoinContext, JoinCoordinator, JoinRunRequest};
use swe_app::planning::run_lease::{Cancellation, LeaseKey, LeaseRights};
use swe_app::planning::run_reuse::{
    self, LegProvenanceKind, ReuseContext, ReuseRunRequest, producer_binding, trusted_digest,
    trusted_ruff_facts,
};
use swe_app::planning::run_store::{ProducerBinding, StoreLimits, StoreRoots};
use swe_app::planning::schedule::SchedulePlan;

use super::fixture::{Fixture, real_tools};

static CASE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn sha256_file(path: &Path) -> String {
    let digest = Sha256::digest(fs::read(path).expect("read executable"));
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

struct JoinEnv {
    _fixture: Fixture,
    roots: StoreRoots,
    facts: ResolvedToolFacts,
    producer: ProducerBinding,
    rights: LeaseRights,
    coordinator: Arc<JoinCoordinator>,
    plan: NativePlan,
    ledger: swe_app::planning::obligations::ObligationLedger,
    grant: NativeGrant,
    schedule: SchedulePlan,
    leg: NativeLeg,
    freshness: FreshnessProof,
    key: LeaseKey,
}

impl JoinEnv {
    fn new(label: &str) -> Self {
        let fixture = Fixture::new(&format!(
            "{label}-{}",
            CASE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let tools = real_tools();
        for name in ["state", "receipt", "artifacts"] {
            fs::create_dir_all(fixture.root.join(name)).expect("scoped root");
        }
        let roots = StoreRoots {
            state_root: fixture.root.join("state"),
            candidate_root: fixture.repo.clone(),
            receipt_root: fixture.root.join("receipt"),
            artifacts_root: fixture.root.join("artifacts"),
        };
        let selected = swe_adapter::ruff::resolve_in(std::slice::from_ref(&tools.ruff_dir))
            .expect("real Ruff executable");
        let executable = fs::canonicalize(&selected)
            .unwrap_or(selected)
            .to_string_lossy()
            .to_string();
        let digest = sha256_file(Path::new(&executable));
        let mut leg = fixture.leg(&tools, native::NativeTool::RuffLintFormat);
        leg.policy.version = VersionContract::Exact(tools.ruff_version.clone());
        let facts = trusted_ruff_facts(&leg.policy, &executable, &digest, &tools.ruff_version)
            .expect("trusted facts");
        let producer = producer_binding(
            "shadow-native-ruff",
            native::PolicySource::TrustedPolicy,
            &trusted_digest(&["caller-policy", swe_adapter::ruff::RUFF_VERSION]),
            &trusted_digest(&["original-real-ruff-run", &digest]),
            "run:real-ruff-1",
        );
        let rights = LeaseRights::new(
            30_000,
            RunnerIsolation::HostBounded,
            &trusted_digest(&["shared-rights", swe_adapter::ruff::RUFF_VERSION]),
        )
        .expect("rights");
        let candidate = fixture.candidate(&fixture.broken);
        let grant = fixture.grant(&tools, &candidate);
        let ledger = fixture.ledger(&candidate);
        let schedule = fixture.schedule(&candidate);
        let plan = admit(NativeAdmissionRequest {
            ledger: &ledger,
            candidate: candidate.clone(),
            grant: &grant,
            schedule: Some(&schedule),
            legs: std::slice::from_ref(&leg),
            other_incomplete: &[],
        });
        assert_eq!(plan.admitted.len(), 1);
        let freshness = FreshnessProof::Boundary(Box::new(schedule.boundary.clone()));
        let key = run_join::lease_key_for(
            &JoinRunRequest {
                plan: &plan,
                ledger: &ledger,
                grant: &grant,
                schedule: Some(&schedule),
                join: Some(JoinContext {
                    roots: &roots,
                    limits: StoreLimits::default(),
                    producer: &producer,
                    facts: &facts,
                    freshness: &freshness,
                    not_applicable: &[],
                    rights: &rights,
                    consumer_id: "key-probe",
                    coordinator: &Arc::new(JoinCoordinator::new()),
                    cancellation: None,
                    communication_timeout: None,
                }),
            },
            &rights,
        )
        .expect("join lease key");
        Self {
            _fixture: fixture,
            roots,
            facts,
            producer,
            rights,
            coordinator: Arc::new(JoinCoordinator::new()),
            plan,
            ledger,
            grant,
            schedule,
            leg,
            freshness,
            key,
        }
    }

    fn request<'a>(
        &'a self,
        consumer_id: &'a str,
        cancellation: Option<&'a Cancellation>,
    ) -> JoinRunRequest<'a> {
        self.request_with_limits(consumer_id, cancellation, StoreLimits::default())
    }

    fn request_with_limits<'a>(
        &'a self,
        consumer_id: &'a str,
        cancellation: Option<&'a Cancellation>,
        limits: StoreLimits,
    ) -> JoinRunRequest<'a> {
        JoinRunRequest {
            plan: &self.plan,
            ledger: &self.ledger,
            grant: &self.grant,
            schedule: Some(&self.schedule),
            join: Some(JoinContext {
                roots: &self.roots,
                limits,
                producer: &self.producer,
                facts: &self.facts,
                freshness: &self.freshness,
                not_applicable: &[],
                rights: &self.rights,
                consumer_id,
                coordinator: &self.coordinator,
                cancellation,
                communication_timeout: None,
            }),
        }
    }

    fn seed_store(&self) {
        let result = run_reuse::run(ReuseRunRequest {
            plan: &self.plan,
            ledger: &self.ledger,
            grant: &self.grant,
            schedule: Some(&self.schedule),
            reuse: Some(ReuseContext {
                roots: &self.roots,
                limits: StoreLimits::default(),
                producer: &self.producer,
                facts: &self.facts,
                freshness: &self.freshness,
                not_applicable: &[],
            }),
        });
        assert_eq!(result.counters.published_records, 1);
        assert_eq!(self.record_bytes().len(), 1);
    }

    fn cold(&self) -> run_reuse::ReuseRunResult {
        run_reuse::run(ReuseRunRequest {
            plan: &self.plan,
            ledger: &self.ledger,
            grant: &self.grant,
            schedule: Some(&self.schedule),
            reuse: None,
        })
    }

    fn identity_hash(&self) -> String {
        self.key.identity_hash.clone()
    }

    fn record_bytes(&self) -> Vec<Vec<u8>> {
        fs::read_dir(self.roots.state_root.join("records/v1"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
                    .map(|e| fs::read(e.path()).unwrap())
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn assert_observation_equivalent(cold: &NativeObservation, observed: &NativeObservation) {
    assert_eq!(cold.status, observed.status);
    assert_eq!(cold.native_coverage, observed.native_coverage);
    assert_eq!(cold.observed_version, observed.observed_version);
    assert_eq!(
        cold.requested_actual.accepted,
        observed.requested_actual.accepted
    );
    assert_eq!(
        cold.requested_actual.actual,
        observed.requested_actual.actual
    );
    assert_eq!(cold.findings.len(), observed.findings.len());
    for (a, b) in cold.findings.iter().zip(observed.findings.iter()) {
        assert_eq!(
            (a.rule_id.as_deref(), &a.severity, &a.path, a.line, a.column),
            (b.rule_id.as_deref(), &b.severity, &b.path, b.line, b.column)
        );
    }
}

fn assert_blocker_equality(cold: &run_reuse::ReuseRunResult, other: &run_join::JoinRunResult) {
    let cold_blockers: Vec<_> = cold
        .result
        .findings()
        .into_iter()
        .map(|f| (f.rule_id.clone(), f.severity.clone(), f.path.clone()))
        .collect();
    let other_blockers: Vec<_> = other
        .result
        .findings()
        .into_iter()
        .map(|f| (f.rule_id.clone(), f.severity.clone(), f.path.clone()))
        .collect();
    assert_eq!(cold_blockers, other_blockers);
    assert_eq!(
        cold.result.required_incomplete,
        other.result.required_incomplete
    );
    assert_eq!(cold.result.gaps, other.result.gaps);
}

#[test]
fn run_join_two_barrier_clients_share_one_spawn() {
    let env = Arc::new(JoinEnv::new("join-two-clients"));
    let cold = env.cold();
    assert_eq!(
        cold.result.observations[0].status,
        NativeStatus::ObservedFinding
    );
    let barrier = Arc::new(Barrier::new(2));
    let run_client = |consumer: &'static str, barrier: Arc<Barrier>, env: Arc<JoinEnv>| {
        std::thread::spawn(move || {
            barrier.wait();
            run_join::run(env.request(consumer, None))
        })
    };
    let a = run_client("consumer-a", Arc::clone(&barrier), Arc::clone(&env));
    let b = run_client("consumer-b", barrier, Arc::clone(&env));
    let result_a = a.join().unwrap();
    let result_b = b.join().unwrap();
    let kinds = [result_a.provenance[0].kind, result_b.provenance[0].kind];
    assert!(kinds.contains(&LegProvenanceKind::Ran));
    assert!(kinds.contains(&LegProvenanceKind::Joined));
    assert_eq!(
        result_a.counters.invoked_processes + result_b.counters.invoked_processes,
        2,
        "exactly one Ruff check+format spawn for two equivalent consumers"
    );
    for result in [&result_a, &result_b] {
        assert_eq!(result.result.observations.len(), 1);
        assert_observation_equivalent(&cold.result.observations[0], &result.result.observations[0]);
        assert_blocker_equality(&cold, result);
    }
    let joined = if result_a.provenance[0].kind == LegProvenanceKind::Joined {
        &result_a
    } else {
        &result_b
    };
    assert_eq!(
        joined.provenance[0].original_run_ref.as_deref(),
        Some("run:real-ruff-1")
    );
    assert_eq!(joined.counters.invoked_processes, 0);

    // A late equivalent consumer on the same coordinator also joins without spawn.
    let late = run_join::run(env.request("consumer-late", None));
    assert_eq!(late.provenance[0].kind, LegProvenanceKind::Joined);
    assert_eq!(late.counters.invoked_processes, 0);
    assert_observation_equivalent(&cold.result.observations[0], &late.result.observations[0]);
}

#[test]
fn run_join_one_cancels_other_still_receives_correct_result() {
    let env = Arc::new(JoinEnv::new("join-cancel"));
    let cold = env.cold();
    let cancel = Cancellation::new();
    let barrier = Arc::new(Barrier::new(2));
    let run_client = |consumer: &'static str,
                      cancel: Option<Cancellation>,
                      barrier: Arc<Barrier>,
                      env: Arc<JoinEnv>| {
        std::thread::spawn(move || {
            barrier.wait();
            run_join::run(env.request(consumer, cancel.as_ref()))
        })
    };
    let survivor = run_client("consumer-a", None, Arc::clone(&barrier), Arc::clone(&env));
    let canceled = run_client(
        "consumer-b",
        Some(cancel.clone()),
        barrier,
        Arc::clone(&env),
    );
    env.coordinator
        .cancel_consumer(&env.identity_hash(), "consumer-b");
    cancel.cancel();
    let result_a = survivor.join().unwrap();
    let result_b = canceled.join().unwrap();

    assert_eq!(result_a.result.observations.len(), 1);
    assert_observation_equivalent(
        &cold.result.observations[0],
        &result_a.result.observations[0],
    );
    assert_blocker_equality(&cold, &result_a);
    assert!(result_b.result.observations.is_empty());
    assert!(!result_b.result.gaps.is_empty());
    assert_eq!(result_b.counters.invoked_processes, 0);
    assert_eq!(result_a.counters.invoked_processes, 2);
    assert_eq!(env.record_bytes().len(), 1);
}

#[test]
fn run_join_drift_consumer_runs_cold_and_bypass() {
    let env = JoinEnv::new("join-drift");
    let owner = run_join::run(env.request("owner-a", None));
    assert_eq!(owner.provenance[0].kind, LegProvenanceKind::Ran);
    let state_before = fs::read(
        env.roots
            .state_root
            .join("leases/v1")
            .join(format!("{}.json", env.identity_hash())),
    )
    .unwrap();
    let records_before = env.record_bytes();
    assert_eq!(records_before.len(), 1);

    let mut drifted = JoinEnv::new("join-drift-consumer");
    drifted.roots = env.roots.clone();
    drifted.facts.config_contract_digest = Some(trusted_digest(&["changed-config-contract"]));
    let drift_cold = drifted.cold();
    let drift_result = run_join::run(drifted.request("drift-b", None));
    assert_eq!(drift_result.provenance[0].kind, LegProvenanceKind::Ran);
    assert_eq!(
        drift_result.counters.invoked_processes,
        drift_cold.counters.invoked_processes
    );
    assert_observation_equivalent(
        &drift_cold.result.observations[0],
        &drift_result.result.observations[0],
    );
    assert_blocker_equality(&drift_cold, &drift_result);
    assert_eq!(
        fs::read(
            env.roots
                .state_root
                .join("leases/v1")
                .join(format!("{}.json", env.identity_hash()))
        )
        .unwrap(),
        state_before
    );
    assert_eq!(env.record_bytes().len(), 2);
}

#[test]
fn run_join_revoked_and_foreign_consumers_get_nothing() {
    let env = Arc::new(JoinEnv::new("join-revoked"));
    let cold = env.cold();
    let owner = std::thread::spawn({
        let env = Arc::clone(&env);
        move || run_join::run(env.request("owner-a", None))
    });
    env.coordinator.wait_for_slot(&env.identity_hash());
    env.coordinator
        .revoke_consumer(&env.identity_hash(), "consumer-b");
    let revoked = run_join::run(env.request("consumer-b", None));
    let owner = owner.join().unwrap();

    assert!(revoked.result.observations.is_empty());
    assert_eq!(revoked.counters.invoked_processes, 0);
    assert!(!revoked.result.gaps.is_empty());
    assert_observation_equivalent(&cold.result.observations[0], &owner.result.observations[0]);
    assert_blocker_equality(&cold, &owner);

    let mut foreign_env = JoinEnv::new("join-foreign");
    foreign_env.roots = env.roots.clone();
    foreign_env.facts = env.facts.clone();
    foreign_env.producer = env.producer.clone();
    foreign_env.freshness = env.freshness.clone();
    foreign_env.leg = env.leg.clone();
    foreign_env.ledger = env.ledger.clone();
    foreign_env.grant = env.grant.clone();
    foreign_env.schedule = env.schedule.clone();
    foreign_env.plan = env.plan.clone();
    foreign_env.rights = LeaseRights::new(
        60_000,
        RunnerIsolation::HostBounded,
        &trusted_digest(&["shared-rights", swe_adapter::ruff::RUFF_VERSION]),
    )
    .unwrap();
    let foreign = run_join::run(foreign_env.request("foreign-c", None));
    assert!(foreign.result.observations.is_empty());
    assert_eq!(foreign.counters.invoked_processes, 0);
    assert_eq!(foreign.provenance.len(), 0);
}

#[test]
fn run_join_timeout_and_late_result_after_owner_loss_are_fenced() {
    let env = Arc::new(JoinEnv::new("join-timeout"));
    let cold = env.cold();
    let owner = std::thread::spawn({
        let env = Arc::clone(&env);
        move || run_join::run(env.request("owner-a", None))
    });
    env.coordinator.wait_for_slot(&env.identity_hash());
    env.coordinator
        .signal_communication_timeout(&env.identity_hash());
    let timed_out = run_join::run(env.request("waiter-b", None));
    let owner_result = owner.join().unwrap();

    assert!(timed_out.result.observations.is_empty());
    assert_eq!(timed_out.counters.invoked_processes, 0);
    assert!(!timed_out.result.gaps.is_empty());
    assert_observation_equivalent(
        &cold.result.observations[0],
        &owner_result.result.observations[0],
    );
    assert_eq!(owner_result.counters.invoked_processes, 2);

    // Owner loss: drop the engine-owned liveness handle without cleanup, then
    // a new equivalent coordinator legitimately takes over via T04 conditions.
    let loss_env = Arc::new(JoinEnv::new("join-owner-loss"));
    let stale_owner = std::thread::spawn({
        let env = Arc::clone(&loss_env);
        move || run_join::run(env.request("stale-owner", None))
    });
    loss_env
        .coordinator
        .wait_for_slot(&loss_env.identity_hash());
    let lost_token = loss_env
        .coordinator
        .force_owner_loss(&loss_env.identity_hash())
        .expect("in-flight owner lost");
    assert_eq!(lost_token.generation, 1);

    let takeover_coordinator = Arc::new(JoinCoordinator::new());
    let mut takeover_env = JoinEnv::new("join-takeover");
    takeover_env.roots = loss_env.roots.clone();
    takeover_env.facts = loss_env.facts.clone();
    takeover_env.producer = loss_env.producer.clone();
    takeover_env.freshness = loss_env.freshness.clone();
    takeover_env.leg = loss_env.leg.clone();
    takeover_env.ledger = loss_env.ledger.clone();
    takeover_env.grant = loss_env.grant.clone();
    takeover_env.schedule = loss_env.schedule.clone();
    takeover_env.plan = loss_env.plan.clone();
    takeover_env.rights = loss_env.rights.clone();
    takeover_env.coordinator = Arc::clone(&takeover_coordinator);
    let takeover_result = run_join::run(takeover_env.request("new-owner", None));
    let stale_result = stale_owner.join().unwrap();

    let final_state = swe_app::planning::run_lease::lease_status(&loss_env.roots, &loss_env.key)
        .expect("current lease state");
    assert_eq!(final_state.generation, 2);
    assert_eq!(loss_env.record_bytes().len(), 1);
    assert_eq!(takeover_result.counters.invoked_processes, 2);
    assert_eq!(stale_result.counters.published_records, 0);
}

#[test]
fn run_join_store_hit_completes_slot_and_wakes_waiter_without_spawn() {
    let env = Arc::new(JoinEnv::new("join-store-hit"));
    env.seed_store();
    let (tx, rx) = mpsc::channel();
    let owner_env = Arc::clone(&env);
    let owner_tx = tx.clone();
    let owner_handle = std::thread::spawn(move || {
        let _ = owner_tx.send(run_join::run(owner_env.request("owner-a", None)));
    });
    env.coordinator.wait_for_slot(&env.identity_hash());
    let waiter_env = Arc::clone(&env);
    let waiter_tx = tx.clone();
    let waiter_handle = std::thread::spawn(move || {
        let _ = waiter_tx.send(run_join::run(waiter_env.request("waiter-b", None)));
    });
    let owner = rx
        .recv_timeout(Duration::from_secs(180))
        .expect("store-hit owner completed without hanging");
    let waiter = rx
        .recv_timeout(Duration::from_secs(180))
        .expect("store-hit waiter unblocked without hanging");
    owner_handle.join().unwrap();
    waiter_handle.join().unwrap();

    assert_eq!(owner.provenance[0].kind, LegProvenanceKind::Reused);
    assert_eq!(owner.counters.reused_legs, 1);
    assert_eq!(owner.counters.invoked_processes, 0);
    assert_eq!(owner.counters.published_records, 0);
    assert_eq!(waiter.provenance[0].kind, LegProvenanceKind::Joined);
    assert_eq!(waiter.counters.joined_legs, 1);
    assert_eq!(waiter.counters.invoked_processes, 0);
    assert_eq!(waiter.result.observations.len(), 1);
    assert_eq!(env.record_bytes().len(), 1);
}

#[test]
fn run_join_publish_skipped_fails_slot_and_unblocks_waiter() {
    let env = Arc::new(JoinEnv::new("join-publish-skipped"));
    let blocked = StoreLimits {
        max_records: 0,
        ..StoreLimits::default()
    };
    let (tx, rx) = mpsc::channel();
    let owner_env = Arc::clone(&env);
    let owner_tx = tx.clone();
    let owner_handle = std::thread::spawn(move || {
        let _ = owner_tx.send(run_join::run(
            owner_env.request_with_limits("owner-a", None, blocked),
        ));
    });
    env.coordinator.wait_for_slot(&env.identity_hash());
    let waiter_env = Arc::clone(&env);
    let waiter_tx = tx.clone();
    let waiter_handle = std::thread::spawn(move || {
        let _ = waiter_tx.send(run_join::run(
            waiter_env.request_with_limits("waiter-b", None, blocked),
        ));
    });
    let owner = rx
        .recv_timeout(Duration::from_secs(180))
        .expect("publish-skipped owner completed");
    let waiter = rx
        .recv_timeout(Duration::from_secs(180))
        .expect("publish-skipped waiter unblocked with a gap");
    owner_handle.join().unwrap();
    waiter_handle.join().unwrap();

    assert_eq!(owner.counters.published_records, 0);
    assert!(waiter.result.observations.is_empty());
    assert!(!waiter.result.gaps.is_empty());
    assert_eq!(waiter.counters.invoked_processes, 0);
    assert_eq!(env.record_bytes().len(), 0);
}

#[test]
fn run_join_revoked_or_canceled_after_completion_gets_nothing() {
    let env = JoinEnv::new("join-revoke-late");
    let owner = run_join::run(env.request("owner-a", None));
    assert_eq!(owner.provenance[0].kind, LegProvenanceKind::Ran);
    env.coordinator
        .revoke_consumer(&env.identity_hash(), "revoked-late");
    env.coordinator
        .cancel_consumer(&env.identity_hash(), "canceled-late");

    let revoked = run_join::run(env.request("revoked-late", None));
    let canceled = run_join::run(env.request("canceled-late", None));
    let peer = run_join::run(env.request("peer-late", None));

    for outcome in [&revoked, &canceled] {
        assert!(outcome.result.observations.is_empty());
        assert!(!outcome.result.gaps.is_empty());
        assert_eq!(outcome.counters.invoked_processes, 0);
        assert!(outcome.provenance.is_empty());
    }
    assert_eq!(peer.provenance[0].kind, LegProvenanceKind::Joined);
    assert_eq!(peer.counters.joined_legs, 1);
    assert_eq!(peer.result.observations.len(), 1);
    assert_eq!(env.record_bytes().len(), 1);
}

#[test]
fn run_join_mixed_leg_plan_joins_positive_and_colds_remaining() {
    let env = JoinEnv::new("join-mixed-legs");
    let tools = real_tools();
    let pytest_leg = env._fixture.leg(&tools, NativeTool::PytestTextCollection);
    let legs = vec![env.leg.clone(), pytest_leg];
    let candidate = env._fixture.candidate(&env._fixture.broken);
    let plan = admit(NativeAdmissionRequest {
        ledger: &env.ledger,
        candidate,
        grant: &env.grant,
        schedule: Some(&env.schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    let request = |consumer: &'static str, opt_in: bool| JoinRunRequest {
        plan: &plan,
        ledger: &env.ledger,
        grant: &env.grant,
        schedule: Some(&env.schedule),
        join: opt_in.then(|| JoinContext {
            roots: &env.roots,
            limits: StoreLimits::default(),
            producer: &env.producer,
            facts: &env.facts,
            freshness: &env.freshness,
            not_applicable: &[],
            rights: &env.rights,
            consumer_id: consumer,
            coordinator: &env.coordinator,
            cancellation: None,
            communication_timeout: None,
        }),
    };

    let baseline = run_join::run(request("baseline", false));
    let owner = run_join::run(request("owner-a", true));
    let waiter = run_join::run(request("waiter-b", true));

    let base_pytest = baseline
        .result
        .observations
        .iter()
        .find(|obs| obs.tool == NativeTool::PytestTextCollection)
        .expect("baseline pytest leg");
    for outcome in [&owner, &waiter] {
        assert_eq!(outcome.result.observations.len(), 2);
        assert_eq!(outcome.provenance.len(), 2);
        let pytest = outcome
            .result
            .observations
            .iter()
            .find(|obs| obs.tool == NativeTool::PytestTextCollection)
            .expect("pytest leg preserved");
        assert_eq!(pytest.status, base_pytest.status);
        assert_eq!(pytest.native_coverage, base_pytest.native_coverage);
        assert_eq!(pytest.failure, base_pytest.failure);
        assert_eq!(
            pytest.requested_actual.accepted,
            base_pytest.requested_actual.accepted
        );
        assert_eq!(outcome.result.gaps, baseline.result.gaps);
        assert_eq!(
            outcome.result.required_incomplete,
            baseline.result.required_incomplete
        );
    }
    let kinds: Vec<_> = waiter
        .provenance
        .iter()
        .map(|entry| (entry.tool, entry.kind))
        .collect();
    assert!(kinds.contains(&(NativeTool::RuffLintFormat, LegProvenanceKind::Joined)));
    assert!(kinds.contains(&(NativeTool::PytestTextCollection, LegProvenanceKind::Ran)));
    assert!(waiter.counters.invoked_processes >= 1);
    assert_eq!(env.record_bytes().len(), 1);
}
