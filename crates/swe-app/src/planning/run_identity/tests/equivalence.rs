use super::super::*;
use super::fixture::*;

type Mutation = Box<dyn Fn(&mut Fixture)>;
type AxisCase = (&'static str, IdentityAxis, Mutation);

use crate::planning::external::RunnerIsolation;
use crate::planning::native::{NativeStatus, PolicySource, ToolSelection, VersionContract};
use crate::planning::obligations::{RevisionId, ViewId, WorktreeId};
use crate::planning::schedule::BoundaryKind;

#[test]
fn equivalent_same_input_yields_identical_canonical_key() {
    let baseline = Fixture::new().identity();
    let repeat = Fixture::new().identity();
    assert_eq!(baseline.version, RUN_IDENTITY_VERSION);
    assert_eq!(baseline.axes.len(), IdentityAxis::ALL.len());
    assert_eq!(baseline.canonical, repeat.canonical);
    assert_eq!(baseline.lookup_key(), repeat.lookup_key());
    assert!(baseline.equivalent(&repeat));
    assert!(baseline.differs_on(&repeat).is_empty());
    assert!(baseline.canonical.starts_with("v1\tcandidate\t"));
    assert_eq!(
        baseline.lookup_key().to_hex().len(),
        64,
        "lookup hash must be a sha-256 hex token"
    );
}

#[test]
fn hash_alone_is_lookup_not_acceptance() {
    let baseline = Fixture::new().identity();
    let mut collided = baseline.clone();
    let mut tool = match baseline.axis(IdentityAxis::Tool).unwrap() {
        AxisValue::Tool(value) => value.clone(),
        other => panic!("expected tool axis, got {other:?}"),
    };
    tool.executable_digest = digest("different-ruff-executable");
    collided
        .axes
        .insert(IdentityAxis::Tool, AxisValue::Tool(tool));
    collided.canonical = baseline.canonical.clone();
    collided.lookup_hash = baseline.lookup_key();
    assert_eq!(baseline.lookup_key(), collided.lookup_key());
    assert_eq!(baseline.canonical, collided.canonical);
    assert!(!baseline.equivalent(&collided));
    assert_eq!(baseline.differs_on(&collided), vec![IdentityAxis::Tool]);
}

#[test]
fn each_meaningful_axis_change_does_not_match() {
    let baseline = Fixture::new().identity();
    let mut cases: Vec<AxisCase> = Vec::new();
    fn push(cases: &mut Vec<AxisCase>, name: &'static str, axis: IdentityAxis, mutate: Mutation) {
        cases.push((name, axis, mutate));
    }

    push(
        &mut cases,
        "base oid",
        IdentityAxis::Candidate,
        Box::new(|f| {
            f.candidate.base = RevisionId("d".repeat(40));
            f.ledger.identity.base.as_mut().unwrap().value = RevisionId("d".repeat(40));
            f.observation.candidate.base = RevisionId("d".repeat(40));
        }),
    );
    push(
        &mut cases,
        "head oid",
        IdentityAxis::Candidate,
        Box::new(|f| {
            let oid = "e".repeat(40);
            f.candidate.head = RevisionId(oid.clone());
            f.ledger.identity.head.as_mut().unwrap().value = RevisionId(oid);
            f.observation.candidate.head = RevisionId("e".repeat(40));
            let mut snapshot = snapshot_identity("snapshot-v1");
            snapshot.head_oid = Some("e".repeat(40));
            let stamp = f.grant.boundary.as_mut().unwrap();
            stamp.snapshot.as_mut().unwrap().identity = snapshot.clone();
            stamp.identity.snapshot = Some(snapshot.clone());
            if let FreshnessProof::Boundary(proof) = &mut f.freshness {
                proof.snapshot.as_mut().unwrap().identity = snapshot.clone();
                proof.identity.snapshot = Some(snapshot);
            }
        }),
    );
    push(
        &mut cases,
        "view",
        IdentityAxis::Candidate,
        Box::new(|f| {
            f.candidate.view = ViewId("index".into());
            f.ledger.identity.view.as_mut().unwrap().value = ViewId("index".into());
            f.observation.candidate.view = ViewId("index".into());
        }),
    );
    push(
        &mut cases,
        "repo/worktree",
        IdentityAxis::RepoWorktree,
        Box::new(|f| {
            f.ledger.identity.worktree.as_mut().unwrap().value = WorktreeId("wt-2".into());
        }),
    );
    push(
        &mut cases,
        "trust source",
        IdentityAxis::RepoWorktree,
        Box::new(|f| {
            f.leg.policy.source = PolicySource::TrustedPolicy;
        }),
    );
    push(
        &mut cases,
        "boundary sequence",
        IdentityAxis::Boundary,
        Box::new(|f| {
            let stamp = f.grant.boundary.as_mut().unwrap();
            stamp.id.sequence = 8;
            if let FreshnessProof::Boundary(proof) = &mut f.freshness {
                proof.id.sequence = 8;
            }
        }),
    );
    push(
        &mut cases,
        "boundary kind",
        IdentityAxis::Boundary,
        Box::new(|f| {
            f.grant.boundary.as_mut().unwrap().kind = BoundaryKind::Deadline;
            if let FreshnessProof::Boundary(proof) = &mut f.freshness {
                proof.kind = BoundaryKind::Deadline;
            }
        }),
    );
    push(
        &mut cases,
        "config contract digest",
        IdentityAxis::Dependencies,
        Box::new(|f| {
            f.facts.config_contract_digest = Some(digest("trusted-adapter-config-v2"));
        }),
    );
    push(
        &mut cases,
        "trusted tool root path",
        IdentityAxis::Paths,
        Box::new(|f| {
            let root = std::env::temp_dir().join("aw-swe-run-identity-other-tools");
            let exe = root.join("ruff.exe").to_string_lossy().to_string();
            f.grant.tool_root = root.clone();
            f.leg.policy.selection = ToolSelection::OrderedPath(vec![root]);
            f.facts.executable = Some(exe.clone());
            f.observation.tool_executable = Some(exe);
        }),
    );
    push(
        &mut cases,
        "tool executable digest",
        IdentityAxis::Tool,
        Box::new(|f| {
            f.facts.executable_digest = Some(digest("ruff-executable-v2"));
        }),
    );
    push(
        &mut cases,
        "runtime version",
        IdentityAxis::Runtime,
        Box::new(|f| {
            f.leg.policy.version = VersionContract::Exact("0.11.14".into());
            f.facts.observed_version = Some("0.11.14".into());
            f.observation.observed_version = Some("0.11.14".into());
        }),
    );
    push(
        &mut cases,
        "runtime digest",
        IdentityAxis::Runtime,
        Box::new(|f| {
            f.facts.runtime_digest = Some(digest("runtime-v2"));
        }),
    );
    push(
        &mut cases,
        "environment contract",
        IdentityAxis::Environment,
        Box::new(|f| {
            f.facts.env_contract_digest = Some(digest("scrubbed-env-v2"));
        }),
    );
    push(
        &mut cases,
        "runner toolchain revision",
        IdentityAxis::Runner,
        Box::new(|f| {
            f.grant.execution.as_mut().unwrap().toolchain_revision = "toolchain-rev-2".into();
            f.grant.invocation.as_mut().unwrap().toolchain_revision = "toolchain-rev-2".into();
            f.grant.boundary.as_mut().unwrap().toolchain_revision = "toolchain-rev-2".into();
            if let FreshnessProof::Boundary(proof) = &mut f.freshness {
                proof.toolchain_revision = "toolchain-rev-2".into();
            }
        }),
    );
    push(
        &mut cases,
        "policy output bound",
        IdentityAxis::Policy,
        Box::new(|f| {
            f.leg.policy.output_bound.timeout_millis = 30_000;
        }),
    );
    push(
        &mut cases,
        "permit owner",
        IdentityAxis::Permit,
        Box::new(|f| {
            f.grant.execution.as_mut().unwrap().owner = "caller-2".into();
        }),
    );
    push(
        &mut cases,
        "isolation",
        IdentityAxis::Isolation,
        Box::new(|f| {
            f.facts.isolation = Some(RunnerIsolation::MandatoryIsolated);
        }),
    );
    push(
        &mut cases,
        "target scope",
        IdentityAxis::Target,
        Box::new(|f| {
            f.leg.requested = vec!["src".into(), "tests".into()];
            f.observation.requested_actual.requested = f.leg.requested.clone();
            f.observation.requested_actual.accepted = f.leg.requested.clone();
        }),
    );
    push(
        &mut cases,
        "findings vs clean",
        IdentityAxis::Coverage,
        Box::new(|f| {
            f.observation.status = NativeStatus::ObservedFinding;
        }),
    );
    push(
        &mut cases,
        "freshness snapshot digest",
        IdentityAxis::Freshness,
        Box::new(|f| {
            let stamp = f.grant.boundary.as_mut().unwrap();
            stamp.snapshot.as_mut().unwrap().identity = snapshot_identity("snapshot-v2");
            stamp.identity.snapshot = Some(snapshot_identity("snapshot-v2"));
            if let FreshnessProof::Boundary(proof) = &mut f.freshness {
                proof.snapshot.as_mut().unwrap().identity = snapshot_identity("snapshot-v2");
                proof.identity.snapshot = Some(snapshot_identity("snapshot-v2"));
            }
        }),
    );

    assert_eq!(
        cases.len(),
        20,
        "all meaningful axis families must be covered"
    );
    for (name, axis, mutate) in cases {
        let mut changed = Fixture::new();
        changed.case = name;
        mutate(&mut changed);
        let key = changed.identity();
        assert!(
            !baseline.equivalent(&key),
            "axis {name} changed but key matched"
        );
        assert_ne!(
            baseline.canonical, key.canonical,
            "axis {name} changed canonical"
        );
        assert!(
            baseline.differs_on(&key).contains(&axis),
            "axis {name} should report {axis:?}, got {:?}",
            baseline.differs_on(&key)
        );
    }
}

#[test]
fn non_applicable_axis_requires_contractual_reason() {
    let mut valid = Fixture::new();
    valid.grant.boundary = None;
    valid.freshness = FreshnessProof::NotApplicable(AxisReason::ExactImmutableTree);
    valid.not_applicable = vec![(IdentityAxis::Boundary, AxisReason::ExactImmutableTree)];
    let identity = valid.identity();
    assert_eq!(
        identity.axis(IdentityAxis::Freshness),
        Some(&AxisValue::NotApplicable(AxisReason::ExactImmutableTree))
    );
    assert_eq!(
        identity.axis(IdentityAxis::Boundary),
        Some(&AxisValue::NotApplicable(AxisReason::ExactImmutableTree))
    );
    assert!(matches!(
        identity.axis(IdentityAxis::Dependencies),
        Some(AxisValue::Dependencies(_))
    ));
    assert!(matches!(
        identity.axis(IdentityAxis::Target),
        Some(AxisValue::Target(_))
    ));

    let conflicting: Vec<(IdentityAxis, AxisReason)> = vec![
        (IdentityAxis::Target, AxisReason::WholeTreeBinding),
        (IdentityAxis::Dependencies, AxisReason::PinnedToolchainOnly),
        (IdentityAxis::Isolation, AxisReason::DirectBoundedProcess),
        (IdentityAxis::Runner, AxisReason::NativeOnlyLeg),
        (IdentityAxis::Boundary, AxisReason::ExactImmutableTree),
        (IdentityAxis::Freshness, AxisReason::ExactImmutableTree),
    ];
    for (axis, reason) in conflicting {
        let mut fixture = Fixture::new();
        fixture.not_applicable = vec![(axis, reason)];
        assert!(
            has_reason(
                &fixture.derive(),
                IneligibilityReason::ConflictingNotApplicable(axis, reason)
            ),
            "bound axis {axis:?} must reject NA declaration {reason:?}"
        );
    }

    let mut wrong_reason = Fixture::new();
    wrong_reason.not_applicable = vec![(IdentityAxis::Freshness, AxisReason::NoBatchInput)];
    assert!(has_reason(
        &wrong_reason.derive(),
        IneligibilityReason::InvalidApplicabilityReason(
            IdentityAxis::Freshness,
            AxisReason::NoBatchInput
        )
    ));

    let mut mandatory_axis = Fixture::new();
    mandatory_axis.not_applicable = vec![(IdentityAxis::Tool, AxisReason::ExactImmutableTree)];
    assert!(has_reason(
        &mandatory_axis.derive(),
        IneligibilityReason::InvalidApplicabilityReason(
            IdentityAxis::Tool,
            AxisReason::ExactImmutableTree
        )
    ));
}

#[test]
fn both_declare_not_applicable_target_change_has_no_equivalent_identity() {
    let declaration = (IdentityAxis::Target, AxisReason::WholeTreeBinding);
    let mut left = Fixture::new();
    left.not_applicable = vec![declaration];
    let mut right = Fixture::new();
    right.not_applicable = vec![declaration];
    right.leg.requested = vec!["src".into(), "tests".into()];
    right.observation.requested_actual.requested = right.leg.requested.clone();
    right.observation.requested_actual.accepted = right.leg.requested.clone();

    let expected = IneligibilityReason::ConflictingNotApplicable(declaration.0, declaration.1);
    assert!(has_reason(&left.derive(), expected.clone()));
    assert!(has_reason(&right.derive(), expected));
    assert!(left.derive().identity().is_none());
    assert!(right.derive().identity().is_none());
}

#[test]
fn changed_config_digest_under_not_applicable_claim_is_ineligible() {
    let declaration = (IdentityAxis::Dependencies, AxisReason::PinnedToolchainOnly);
    let mut left = Fixture::new();
    left.not_applicable = vec![declaration];
    let mut right = Fixture::new();
    right.not_applicable = vec![declaration];
    right.facts.config_contract_digest = Some(digest("trusted-adapter-config-v2"));

    let expected = IneligibilityReason::ConflictingNotApplicable(declaration.0, declaration.1);
    assert!(has_reason(&left.derive(), expected.clone()));
    assert!(has_reason(&right.derive(), expected));
    assert!(left.derive().identity().is_none());
    assert!(right.derive().identity().is_none());
}
