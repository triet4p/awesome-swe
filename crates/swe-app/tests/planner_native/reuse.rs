//! Real-tool reuse seam tests: cold seed -> verified hit, and drift/miss cases.

use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use swe_app::planning::native::{
    NativeAdmissionRequest, NativeGrant, NativeLeg, NativeObservation, NativePlan, NativeStatus,
    VersionContract, admit,
};
use swe_app::planning::run_identity::{FreshnessProof, ResolvedToolFacts};
use swe_app::planning::run_reuse::{
    self, LegProvenanceKind, ReuseContext, ReuseRunRequest, ReuseRunResult, producer_binding,
    trusted_digest, trusted_ruff_facts,
};
use swe_app::planning::run_store::{ProducerBinding, StoreLimits, StoreRoots};
use swe_app::planning::schedule::SchedulePlan;

use super::fixture::{Fixture, RealTools, real_tools};

struct Harness {
    fixture: Fixture,
    tools: RealTools,
    roots: StoreRoots,
    limits: StoreLimits,
    facts: ResolvedToolFacts,
    producer: ProducerBinding,
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read executable");
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

impl Harness {
    fn new(label: &str) -> Self {
        let fixture = Fixture::new(label);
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
        let executable_digest = sha256_file(Path::new(&executable));
        let mut ruff_leg = fixture.leg(
            &tools,
            swe_app::planning::native::NativeTool::RuffLintFormat,
        );
        ruff_leg.policy.version = VersionContract::Exact(tools.ruff_version.clone());
        let facts = trusted_ruff_facts(
            &ruff_leg.policy,
            &executable,
            &executable_digest,
            &tools.ruff_version,
        )
        .expect("trusted facts");
        let policy_digest = trusted_digest(&["caller-policy", swe_adapter::ruff::RUFF_VERSION]);
        let original_run_digest = trusted_digest(&["original-real-ruff-run", &executable_digest]);
        let producer = producer_binding(
            "shadow-native-ruff",
            swe_app::planning::native::PolicySource::TrustedPolicy,
            &policy_digest,
            &original_run_digest,
            "run:real-ruff-1",
        );
        Self {
            fixture,
            tools,
            roots,
            limits: StoreLimits::default(),
            facts,
            producer,
        }
    }

    fn ruff_leg(&self) -> NativeLeg {
        let mut leg = self.fixture.leg(
            &self.tools,
            swe_app::planning::native::NativeTool::RuffLintFormat,
        );
        leg.policy.version = VersionContract::Exact(self.tools.ruff_version.clone());
        leg
    }

    fn admit(
        &self,
        candidate: &swe_app::planning::internal::BoundCandidate,
        grant: &NativeGrant,
        legs: &[NativeLeg],
    ) -> (
        NativePlan,
        swe_app::planning::obligations::ObligationLedger,
        SchedulePlan,
    ) {
        let ledger = self.fixture.ledger(candidate);
        let schedule = self.fixture.schedule(candidate);
        let plan = admit(NativeAdmissionRequest {
            ledger: &ledger,
            candidate: candidate.clone(),
            grant,
            schedule: Some(&schedule),
            legs,
            other_incomplete: &[],
        });
        (plan, ledger, schedule)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_seam(
        &self,
        candidate: &swe_app::planning::internal::BoundCandidate,
        grant: &NativeGrant,
        legs: &[NativeLeg],
        facts: &ResolvedToolFacts,
        producer: &ProducerBinding,
        enabled: bool,
    ) -> ReuseRunResult {
        let (plan, ledger, schedule) = self.admit(candidate, grant, legs);
        let ctx = ReuseContext {
            roots: &self.roots,
            limits: self.limits,
            producer,
            facts,
            freshness: &FreshnessProof::Boundary(Box::new(schedule.boundary.clone())),
            not_applicable: &[],
        };
        run_reuse::run(ReuseRunRequest {
            plan: &plan,
            ledger: &ledger,
            grant,
            schedule: Some(&schedule),
            reuse: enabled.then_some(ctx),
        })
    }

    fn stored_record_path(&self) -> PathBuf {
        let dir = self.roots.state_root.join("records/v1");
        let paths: Vec<PathBuf> = fs::read_dir(&dir)
            .expect("records dir")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
            .collect();
        assert_eq!(paths.len(), 1, "expected exactly one committed record");
        paths[0].clone()
    }
}

fn assert_observation_equivalent(cold: &NativeObservation, reused: &NativeObservation) {
    assert_eq!(cold.status, reused.status);
    assert_eq!(cold.native_coverage, reused.native_coverage);
    assert_eq!(cold.observed_version, reused.observed_version);
    assert_eq!(
        cold.requested_actual.requested,
        reused.requested_actual.requested
    );
    assert_eq!(
        cold.requested_actual.accepted,
        reused.requested_actual.accepted
    );
    assert_eq!(cold.requested_actual.actual, reused.requested_actual.actual);
    assert_eq!(
        cold.requested_actual.unsupported,
        reused.requested_actual.unsupported
    );
    assert_eq!(cold.findings.len(), reused.findings.len());
    for (a, b) in cold.findings.iter().zip(reused.findings.iter()) {
        assert_eq!(a.rule_id, b.rule_id);
        assert_eq!(a.severity, b.severity);
        assert_eq!(a.path, b.path);
        assert_eq!(a.line, b.line);
        assert_eq!(a.column, b.column);
    }
}

fn assert_blocker_equality(cold: &ReuseRunResult, other: &ReuseRunResult) {
    assert_eq!(
        cold.result.required_incomplete,
        other.result.required_incomplete
    );
    assert_eq!(cold.result.gaps, other.result.gaps);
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
}

#[test]
fn run_reuse_cold_seed_hit_and_opt_out() {
    let harness = Harness::new("reuse-seed-hit");
    let candidate = harness.fixture.candidate(&harness.fixture.broken);
    let grant = harness.fixture.grant(&harness.tools, &candidate);
    let leg = harness.ruff_leg();

    // Default OFF: cold behavior and no store writes.
    let off = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        false,
    );
    assert_eq!(off.counters.invoked_legs, 1);
    assert_eq!(off.counters.reused_legs, 0);
    assert_eq!(off.counters.published_records, 0);
    assert_eq!(off.counters.invoked_processes, 2);
    assert_eq!(off.provenance[0].kind, LegProvenanceKind::Ran);
    assert_eq!(
        off.result.observations[0].status,
        NativeStatus::ObservedFinding
    );
    assert!(!off.result.observations[0].findings.is_empty());
    assert!(!harness.roots.state_root.join("records/v1").exists());

    // Opt-in with empty store: real cold execution publishes one completed record.
    let seed = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(seed.counters.published_records, 1);
    assert_eq!(seed.counters.reused_legs, 0);
    assert_eq!(seed.counters.invoked_processes, 2);
    assert_eq!(seed.provenance[0].kind, LegProvenanceKind::Ran);
    assert!(harness.stored_record_path().exists());

    // Equivalent current input: verified hit replaces ONLY that leg's invocation.
    let hit = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(hit.counters.reused_legs, 1);
    assert_eq!(hit.counters.invoked_legs, 0);
    assert_eq!(
        hit.counters.invoked_processes, 0,
        "no real Ruff invocation on hit"
    );
    assert_eq!(hit.counters.published_records, 0);
    assert_eq!(hit.provenance[0].kind, LegProvenanceKind::Reused);
    assert_eq!(
        hit.provenance[0].original_run_ref.as_deref(),
        Some("run:real-ruff-1")
    );
    assert_observation_equivalent(&seed.result.observations[0], &hit.result.observations[0]);
    assert_eq!(hit.result.observations[0].phases.invoke_processes, 0);
    assert_eq!(hit.result.observations[0].native_exit, None);
    assert_blocker_equality(&seed, &hit);
}

#[test]
fn run_reuse_misses_on_changed_base_runner_dependency_coverage_and_permission() {
    let harness = Harness::new("reuse-drift");
    let candidate = harness.fixture.candidate(&harness.fixture.broken);
    let grant = harness.fixture.grant(&harness.tools, &candidate);
    let leg = harness.ruff_leg();
    let seed = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(seed.counters.published_records, 1);

    // Changed base (base=broken, head=fixed), with full ledger/boundary coherence.
    let mut changed_base = harness.fixture.candidate(&harness.fixture.fixed);
    changed_base.base =
        swe_app::planning::obligations::RevisionId::from(harness.fixture.broken.clone());
    let base_grant = harness.fixture.grant(&harness.tools, &changed_base);
    let base_cold = harness.run_seam(
        &changed_base,
        &base_grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        false,
    );
    let base_hit = harness.run_seam(
        &changed_base,
        &base_grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(base_hit.counters.reused_legs, 0);
    assert_eq!(base_hit.provenance[0].kind, LegProvenanceKind::Ran);
    assert_eq!(
        base_hit.counters.invoked_processes,
        base_cold.counters.invoked_processes
    );
    assert_blocker_equality(&base_cold, &base_hit);
    assert_observation_equivalent(
        &base_cold.result.observations[0],
        &base_hit.result.observations[0],
    );

    // Changed runner digest and toolchain revision.
    let mut runner_facts = harness.facts.clone();
    runner_facts.executable_digest = Some(trusted_digest(&["different-ruff-binary"]));
    runner_facts.runtime_digest = Some(trusted_digest(&["different-runtime"]));
    let mut runner_grant = grant.clone();
    runner_grant.execution.as_mut().unwrap().toolchain_revision = "runner-2".into();
    runner_grant.invocation.as_mut().unwrap().toolchain_revision = "runner-2".into();
    runner_grant.boundary.as_mut().unwrap().toolchain_revision = "runner-2".into();
    let runner_facts_for_cold = runner_facts.clone();
    let runner_cold = harness.run_seam(
        &candidate,
        &runner_grant,
        std::slice::from_ref(&leg),
        &runner_facts_for_cold,
        &harness.producer,
        false,
    );
    let runner_hit = harness.run_seam(
        &candidate,
        &runner_grant,
        std::slice::from_ref(&leg),
        &runner_facts,
        &harness.producer,
        true,
    );
    assert_eq!(runner_hit.counters.reused_legs, 0);
    assert_blocker_equality(&runner_cold, &runner_hit);

    // Changed dependency/config digest.
    let mut dep_facts = harness.facts.clone();
    dep_facts.config_contract_digest = Some(trusted_digest(&["config-contract-v2"]));
    let dep_cold = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &dep_facts,
        &harness.producer,
        false,
    );
    let dep_hit = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &dep_facts,
        &harness.producer,
        true,
    );
    assert_eq!(dep_hit.counters.reused_legs, 0);
    assert_blocker_equality(&dep_cold, &dep_hit);

    // Undercoverage: narrower requested target is a different scope, never a subset hit.
    let mut narrower = leg.clone();
    narrower.requested = vec!["pkg/provider.py".into()];
    let narrow_cold = harness.run_seam(
        &candidate,
        &grant,
        &[narrower.clone()],
        &harness.facts,
        &harness.producer,
        false,
    );
    let narrow_hit = harness.run_seam(
        &candidate,
        &grant,
        &[narrower.clone()],
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(narrow_hit.counters.reused_legs, 0);
    assert_blocker_equality(&narrow_cold, &narrow_hit);
    assert_observation_equivalent(
        &narrow_cold.result.observations[0],
        &narrow_hit.result.observations[0],
    );
    assert_ne!(
        narrow_hit.result.observations[0].requested_actual.accepted,
        seed.result.observations[0].requested_actual.accepted
    );

    // Permission denied: no invocation and no reuse, original gap preserved.
    let mut denied_grant = grant.clone();
    denied_grant
        .invocation
        .as_mut()
        .unwrap()
        .permitted_tools
        .clear();
    let denied = harness.run_seam(
        &candidate,
        &denied_grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(denied.counters.reused_legs, 0);
    assert_eq!(denied.counters.invoked_processes, 0);
    assert!(denied.provenance.is_empty());
    assert!(!denied.result.required_incomplete.is_empty());
    assert!(!denied.result.gaps.is_empty());

    // Unsupported / collection-only leg stays cold even with an existing Ruff record.
    let pytest_leg = harness.fixture.leg(
        &harness.tools,
        swe_app::planning::native::NativeTool::PytestTextCollection,
    );
    let collection = harness.run_seam(
        &candidate,
        &grant,
        &[pytest_leg],
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(collection.counters.reused_legs, 0);
    assert_eq!(collection.provenance[0].kind, LegProvenanceKind::Ran);
    assert!(
        !collection.result.observations[0]
            .native_coverage
            .discharges_execution()
    );

    // Forged records degrade every candidate to the cold path.
    let dir = harness.roots.state_root.join("records/v1");
    let targets: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("records dir")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
        .collect();
    assert!(!targets.is_empty());
    for target in targets {
        fs::write(&target, b"{\"schema_version\":2,\"forged\":true}").expect("forge");
    }
    let forged_cold = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        false,
    );
    let forged_hit = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(forged_hit.counters.reused_legs, 0);
    assert_eq!(
        forged_hit.counters.invoked_processes,
        forged_cold.counters.invoked_processes
    );
    assert_blocker_equality(&forged_cold, &forged_hit);
    assert_observation_equivalent(
        &forged_cold.result.observations[0],
        &forged_hit.result.observations[0],
    );
}

#[test]
fn run_reuse_only_positive_leg_substitutes_when_joined_with_cold_leg() {
    let harness = Harness::new("reuse-mixed-legs");
    let candidate = harness.fixture.candidate(&harness.fixture.broken);
    let grant = harness.fixture.grant(&harness.tools, &candidate);
    let ruff = harness.ruff_leg();
    let mut pytest = harness.fixture.leg(
        &harness.tools,
        swe_app::planning::native::NativeTool::PytestTextCollection,
    );
    pytest.obligation_index = 0;
    // Seed only the positive Ruff leg.
    let seed = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&ruff),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(seed.counters.published_records, 1);

    let schedule = harness.fixture.schedule(&candidate);
    let (plan, ledger, _) = harness.admit(&candidate, &grant, &[ruff.clone(), pytest]);
    let ctx = ReuseContext {
        roots: &harness.roots,
        limits: harness.limits,
        producer: &harness.producer,
        facts: &harness.facts,
        freshness: &FreshnessProof::Boundary(Box::new(schedule.boundary.clone())),
        not_applicable: &[],
    };
    let mixed = run_reuse::run(ReuseRunRequest {
        plan: &plan,
        ledger: &ledger,
        grant: &grant,
        schedule: Some(&schedule),
        reuse: Some(ctx),
    });
    assert_eq!(mixed.counters.reused_legs, 1);
    assert_eq!(mixed.counters.invoked_legs, 1);
    assert_eq!(mixed.provenance.len(), 2);
    assert_eq!(mixed.provenance[0].kind, LegProvenanceKind::Reused);
    assert_eq!(mixed.provenance[1].kind, LegProvenanceKind::Ran);
    assert_eq!(mixed.result.observations[0].phases.invoke_processes, 0);
    assert_eq!(
        mixed.result.observations[1].tool,
        swe_app::planning::native::NativeTool::PytestTextCollection
    );
    // No coverage union: collection-only observation stays undischarged.
    assert!(
        !mixed.result.observations[1]
            .native_coverage
            .discharges_execution()
    );
}

#[test]
fn run_reuse_format_contract_drift_is_a_cold_miss() {
    let harness = Harness::new("reuse-format-drift");
    let candidate = harness.fixture.candidate(&harness.fixture.broken);
    let grant = harness.fixture.grant(&harness.tools, &candidate);
    let leg = harness.ruff_leg();
    let seed = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(seed.counters.published_records, 1);

    // A build that changes only the format contract (here the format
    // `--target-version`) must not reuse findings published under the old
    // format argv, even though check argv, binary digest, and version match.
    let mut changed_flags: Vec<&str> =
        swe_adapter::bounded::RUFF_FORMAT_TRUSTED_ARGV_FLAGS.to_vec();
    let target_index = changed_flags
        .iter()
        .position(|flag| *flag == "--target-version")
        .expect("shared format target-version flag");
    changed_flags[target_index + 1] = "py311";
    let changed_digest = run_reuse::ruff_config_contract_digest(&leg.policy, &changed_flags);
    assert_ne!(
        changed_digest,
        harness.facts.config_contract_digest.clone().unwrap()
    );
    let mut changed_facts = harness.facts.clone();
    changed_facts.config_contract_digest = Some(changed_digest);

    let cold = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &changed_facts,
        &harness.producer,
        false,
    );
    let drift_hit = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &changed_facts,
        &harness.producer,
        true,
    );
    assert_eq!(drift_hit.counters.reused_legs, 0);
    assert_eq!(drift_hit.provenance[0].kind, LegProvenanceKind::Ran);
    assert!(drift_hit.counters.invoked_processes > 0);
    assert_eq!(
        drift_hit.counters.invoked_processes,
        cold.counters.invoked_processes
    );
    assert_observation_equivalent(
        &cold.result.observations[0],
        &drift_hit.result.observations[0],
    );
    assert_blocker_equality(&cold, &drift_hit);
}

#[test]
fn run_reuse_publication_failure_does_not_affect_cold_result() {
    let harness = Harness::new("reuse-publish-fail");
    let candidate = harness.fixture.candidate(&harness.fixture.broken);
    let grant = harness.fixture.grant(&harness.tools, &candidate);
    let leg = harness.ruff_leg();
    // Block temp creation inside the assigned state root.
    fs::write(harness.roots.state_root.join("tmp"), b"occupied").expect("block tmp");
    let cold_false = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        false,
    );
    let cold_true = harness.run_seam(
        &candidate,
        &grant,
        std::slice::from_ref(&leg),
        &harness.facts,
        &harness.producer,
        true,
    );
    assert_eq!(cold_true.counters.published_records, 0);
    assert_eq!(
        cold_true.counters.invoked_processes,
        cold_false.counters.invoked_processes
    );
    assert_observation_equivalent(
        &cold_false.result.observations[0],
        &cold_true.result.observations[0],
    );
    assert_blocker_equality(&cold_false, &cold_true);
}
