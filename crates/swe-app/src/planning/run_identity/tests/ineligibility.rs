use std::time::Duration;

use swe_adapter::bounded::BoundedPolicy;
use swe_model::observer::SnapshotState;

use super::super::*;
use super::fixture::*;

type IneligibleCase = (&'static str, Box<dyn Fn(&mut Fixture)>, IneligibilityReason);

use crate::planning::native::{
    AdmittedLeg, ConfigBinding, CoverageState, FailurePhase, FailureRecord, NativeSide,
    NativeStatus, NativeTool, PolicySource, VersionContract,
};
use crate::planning::obligations::{RevisionId, ViewId};

#[test]
fn ambiguous_or_unverifiable_tool_env_contract_yields_no_identity() {
    let cases: Vec<IneligibleCase> = vec![
        (
            "missing executable digest",
            Box::new(|f| f.facts.executable_digest = None),
            IneligibilityReason::MissingToolContract("executable digest".into()),
        ),
        (
            "label as executable digest",
            Box::new(|f| f.facts.executable_digest = Some("ruff-0.11.13".into())),
            IneligibilityReason::InvalidDigestToken("non-sha256 token".into()),
        ),
        (
            "missing env contract",
            Box::new(|f| f.facts.env_contract_digest = None),
            IneligibilityReason::MissingEnvironmentContract("env contract digest".into()),
        ),
        (
            "missing config contract",
            Box::new(|f| f.facts.config_contract_digest = None),
            IneligibilityReason::MissingToolContract("config contract digest".into()),
        ),
        (
            "missing runtime digest",
            Box::new(|f| f.facts.runtime_digest = None),
            IneligibilityReason::MissingRuntimeContract("runtime digest".into()),
        ),
        (
            "missing observed probe version",
            Box::new(|f| {
                f.facts.observed_version = None;
                f.observation.observed_version = None;
            }),
            IneligibilityReason::MissingRuntimeContract("observed probe version".into()),
        ),
        (
            "missing isolation",
            Box::new(|f| f.facts.isolation = None),
            IneligibilityReason::MissingIsolationContract,
        ),
        (
            "resolved executable differs from observation",
            Box::new(|f| {
                f.facts.executable = Some(
                    tool_root()
                        .join("other-ruff.exe")
                        .to_string_lossy()
                        .to_string(),
                )
            }),
            IneligibilityReason::ResolvedToolMismatch(
                "resolved executable outside trusted root or observation".into(),
            ),
        ),
        (
            "resolved executable outside trusted root",
            Box::new(|f| {
                let rogue = cwd().join("ruff.exe").to_string_lossy().to_string();
                f.facts.executable = Some(rogue.clone());
                f.observation.tool_executable = Some(rogue);
            }),
            IneligibilityReason::ResolvedToolMismatch(
                "resolved executable outside trusted root or observation".into(),
            ),
        ),
        (
            "ambiguous admitted legs",
            Box::new(|f| {
                let mut duplicate = f.leg.clone();
                duplicate.obligation_index = 0;
                f.extra_admitted.push(AdmittedLeg {
                    leg: duplicate,
                    bounded_policy: BoundedPolicy {
                        timeout: Duration::from_millis(60_000),
                        output_cap_bytes: 256 * 1024,
                    },
                });
            }),
            IneligibilityReason::AmbiguousAdmittedLeg(
                "expected one admitted leg for observation, found 2".into(),
            ),
        ),
        (
            "unadmitted observation",
            Box::new(|f| f.no_admitted = true),
            IneligibilityReason::AmbiguousAdmittedLeg(
                "expected one admitted leg for observation, found 0".into(),
            ),
        ),
        (
            "untrusted execution grant",
            Box::new(|f| f.grant.source = PolicySource::HeadProposal),
            IneligibilityReason::UntrustedPolicy,
        ),
        (
            "missing invocation permit",
            Box::new(|f| f.grant.invocation = None),
            IneligibilityReason::MissingInvocationPermit,
        ),
        (
            "stale permit revision",
            Box::new(|f| f.grant.invocation.as_mut().unwrap().policy_revision = "other".into()),
            IneligibilityReason::MissingInvocationPermit,
        ),
        (
            "scratch root inside candidate worktree",
            Box::new(|f| f.grant.scratch_root = cwd().join("scratch")),
            IneligibilityReason::UntrustedRoot("cwd/tool_root/scratch_root separation".into()),
        ),
    ];

    for (name, mutate, expected) in cases {
        let mut fixture = Fixture::new();
        mutate(&mut fixture);
        let outcome = fixture.derive();
        assert!(!outcome.is_eligible(), "{name} must not issue an identity");
        assert!(
            has_reason(&outcome, expected.clone()),
            "{name} expected {expected:?}, got {:?}",
            outcome.reasons()
        );
    }
}

#[test]
fn label_and_timestamp_are_not_provenance() {
    let mut label = Fixture::new();
    label.freshness = FreshnessProof::Label("base_authority".into());
    assert!(has_reason(
        &label.derive(),
        IneligibilityReason::DisallowedProvenance("label/timestamp is not provenance".into())
    ));

    let mut timestamp = Fixture::new();
    timestamp.freshness = FreshnessProof::Timestamp(1_700_000_000);
    assert!(has_reason(
        &timestamp.derive(),
        IneligibilityReason::DisallowedProvenance("label/timestamp is not provenance".into())
    ));

    let mut no_digest = Fixture::new();
    let mut unverified = snapshot_identity("snapshot-v1");
    unverified.digest = None;
    no_digest.freshness = FreshnessProof::Snapshot(unverified);
    assert!(has_reason(
        &no_digest.derive(),
        IneligibilityReason::MissingFreshnessProof("snapshot_state_or_digest".into())
    ));

    let mut stale = Fixture::new();
    let mut stale_snapshot = snapshot_identity("snapshot-v1");
    stale_snapshot.state = SnapshotState::Stale;
    stale.freshness = FreshnessProof::Snapshot(stale_snapshot);
    assert!(has_reason(
        &stale.derive(),
        IneligibilityReason::MissingFreshnessProof("snapshot_state_or_digest".into())
    ));
}

#[test]
fn partial_execution_and_incomplete_coverage_yield_no_identity() {
    for stage in [
        MeasurementStage::AdmissionOnly,
        MeasurementStage::ProbeOnly,
        MeasurementStage::MaterializeOnly,
        MeasurementStage::InvokeOnly,
    ] {
        let mut fixture = Fixture::new();
        fixture.stage = stage;
        assert!(has_reason(
            &fixture.derive(),
            IneligibilityReason::IncompleteExecution(stage)
        ));
    }

    let cases: Vec<IneligibleCase> = vec![
        (
            "no native invoke process",
            Box::new(|f| f.observation.phases.invoke_processes = 0),
            IneligibilityReason::IncompleteCoverage("no native invocation".into()),
        ),
        (
            "collection only",
            Box::new(|f| f.observation.native_coverage = CoverageState::CollectionOnly),
            IneligibilityReason::IncompleteCoverage(
                "observation did not discharge execution".into(),
            ),
        ),
        (
            "not discharged",
            Box::new(|f| f.observation.native_coverage = CoverageState::NotDischarged),
            IneligibilityReason::IncompleteCoverage(
                "observation did not discharge execution".into(),
            ),
        ),
        (
            "incomplete status",
            Box::new(|f| f.observation.status = NativeStatus::Incomplete),
            IneligibilityReason::IncompleteCoverage(
                "observation did not discharge execution".into(),
            ),
        ),
        (
            "unsupported status",
            Box::new(|f| f.observation.status = NativeStatus::Unsupported),
            IneligibilityReason::IncompleteCoverage(
                "observation did not discharge execution".into(),
            ),
        ),
        (
            "recorded failure",
            Box::new(|f| {
                f.observation.failure = Some(FailureRecord {
                    phase: FailurePhase::Timeout,
                    reason: "timed out".into(),
                });
            }),
            IneligibilityReason::IncompleteCoverage(
                "observation did not discharge execution".into(),
            ),
        ),
        (
            "unaccepted requested target",
            Box::new(|f| f.observation.requested_actual.accepted = vec![]),
            IneligibilityReason::RequestedActualMismatch("unaccepted target: src".into()),
        ),
        (
            "unsupported target",
            Box::new(|f| f.observation.requested_actual.unsupported = vec!["notes.txt".into()]),
            IneligibilityReason::RequestedActualMismatch("unsupported targets present".into()),
        ),
        (
            "actual outside accepted scope",
            Box::new(|f| f.observation.requested_actual.actual = vec!["other/file.py".into()]),
            IneligibilityReason::RequestedActualMismatch(
                "actual path outside accepted scope: other/file.py".into(),
            ),
        ),
    ];
    for (name, mutate, expected) in cases {
        let mut fixture = Fixture::new();
        mutate(&mut fixture);
        let outcome = fixture.derive();
        assert!(!outcome.is_eligible(), "{name} must not issue an identity");
        assert!(
            has_reason(&outcome, expected.clone()),
            "{name} expected {expected:?}, got {:?}",
            outcome.reasons()
        );
    }
}

#[test]
fn only_ruff_head_snapshot_positive_leg_is_supported() {
    assert!(is_supported_positive_leg(&leg()));

    let mut pyright = leg();
    pyright.tool = NativeTool::PyrightTyped;
    pyright.policy.tool = NativeTool::PyrightTyped;
    assert!(!is_supported_positive_leg(&pyright));

    let mut pytest = leg();
    pytest.tool = NativeTool::PytestTextCollection;
    pytest.policy.tool = NativeTool::PytestTextCollection;
    assert!(!is_supported_positive_leg(&pytest));

    let mut base_side = leg();
    base_side.side = NativeSide::Base;
    assert!(!is_supported_positive_leg(&base_side));

    let mut candidate_config = leg();
    candidate_config.policy.config = ConfigBinding::CandidateConfig;
    assert!(!is_supported_positive_leg(&candidate_config));

    let mut minimum = leg();
    minimum.policy.version = VersionContract::Minimum("0.11.13".into());
    assert!(!is_supported_positive_leg(&minimum));

    let mut empty_targets = leg();
    empty_targets.requested.clear();
    assert!(!is_supported_positive_leg(&empty_targets));
}

#[test]
fn unsupported_positive_leg_has_no_identity() {
    let mut fixture = Fixture::new();
    fixture.leg.tool = NativeTool::PyrightTyped;
    fixture.leg.policy.tool = NativeTool::PyrightTyped;
    fixture.observation.tool = NativeTool::PyrightTyped;
    assert!(has_reason(
        &fixture.derive(),
        IneligibilityReason::UnsupportedPositiveLeg(NativeTool::PyrightTyped)
    ));
}

#[test]
fn observation_for_different_candidate_is_ineligible() {
    let mutations: [fn(&mut Fixture); 3] = [
        |f| f.observation.candidate.head = RevisionId("f".repeat(40)),
        |f| f.observation.candidate.base = RevisionId("d".repeat(40)),
        |f| f.observation.candidate.view = ViewId("index".into()),
    ];
    for mutate in mutations {
        let mut fixture = Fixture::new();
        mutate(&mut fixture);
        assert!(has_reason(
            &fixture.derive(),
            IneligibilityReason::ObservationCandidateMismatch
        ));
        assert!(fixture.derive().identity().is_none());
    }
}

#[test]
fn mismatched_plan_binding_grant_or_policies_is_ineligible() {
    let mut grant_mismatch = Fixture::new();
    let mut stale_grant = grant_mismatch.grant.clone();
    stale_grant.tool_root = std::env::temp_dir().join("aw-swe-run-identity-stale-tools");
    grant_mismatch.plan_binding_grant_override = Some(stale_grant);
    assert!(has_reason(
        &grant_mismatch.derive(),
        IneligibilityReason::PlanGrantMismatch
    ));
    assert!(grant_mismatch.derive().identity().is_none());

    let mut policy_mismatch = Fixture::new();
    let mut stale_policy = policy_mismatch.leg.policy.clone();
    stale_policy.output_bound.timeout_millis = 30_000;
    policy_mismatch.plan_binding_policies_override = Some(vec![stale_policy]);
    assert!(has_reason(
        &policy_mismatch.derive(),
        IneligibilityReason::PlanPolicyMismatch
    ));
    assert!(policy_mismatch.derive().identity().is_none());
}
