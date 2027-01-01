//! F-api native admission and measurement against REAL Ruff/Pyright/pytest on
//! the host. No CLI dependency, no fake exit codes, no simulated tools.
//!
//! When a required real tool is absent, the test reports `INSUFFICIENT` with
//! an explicit panic instead of skipping or passing via a fake result.

#[path = "planner_native/fixture.rs"]
mod fixture;
#[path = "planner_native/join.rs"]
mod join;
#[path = "planner_native/reuse.rs"]
mod reuse;

use fixture::{Fixture, observation, real_tools};
use swe_app::planning::impact::{
    ConsumerCoverageProof, GraphSideState, ImpactRequest, NarrowingProof, RootDisposition,
    ScopeGranularity, ScopeTarget, VerifierScope, WideningPermission,
};
use swe_app::planning::native::{
    AdmissionGapReason, ConfigBinding, CoverageState, FailurePhase, NativeAdmissionRequest,
    NativeInvocationPermit, NativeStatus, NativeTool, PolicySource, ToolSelection, VersionContract,
    admit, run,
};
use swe_app::planning::obligations::{ChangeSetSource, LedgerChangedSet};
use swe_context::scope_diff;

#[test]
fn fapi_real_ruff_and_pyright_surface_unchanged_consumer_and_fix() {
    let tools = real_tools();
    let fixture = Fixture::new("fapi-consumer");
    let candidate = fixture.candidate(&fixture.broken);
    let grant = fixture.grant(&tools, &candidate);
    let legs = vec![
        fixture.leg(&tools, NativeTool::RuffLintFormat),
        fixture.leg(&tools, NativeTool::PyrightTyped),
    ];
    let (plan, result) = fixture.admit_and_run(&tools, &candidate, &grant, &legs);
    assert_eq!(plan.admitted.len(), 2);
    assert!(plan.gaps.is_empty());
    assert_eq!(result.required_incomplete, Vec::<usize>::new());

    let pyright = observation(&result, NativeTool::PyrightTyped);
    assert_eq!(pyright.status, NativeStatus::ObservedFinding, "{pyright:?}");
    assert_eq!(pyright.native_coverage, CoverageState::ExecutionDischarged);
    assert!(pyright.native_coverage.discharges_execution());
    assert_eq!(
        pyright.observed_version.as_deref(),
        Some(tools.pyright_version.as_str())
    );
    assert_eq!(pyright.requested_actual.accepted, vec!["pkg".to_string()]);
    assert!(
        pyright.findings.iter().any(|finding| {
            finding.path == "pkg/consumer.py"
                && finding.rule_id.as_deref() == Some("reportAssignmentType")
        }),
        "Pyright must report the error in the unchanged consumer: {:?}",
        pyright.findings
    );
    assert!(pyright.phases.probe_micros > 0 && pyright.phases.materialize_micros > 0);
    assert!(pyright.phases.invoke_micros > 0 && pyright.phases.parse_micros > 0);
    assert_eq!(pyright.phases.probe_processes, 1);
    assert_eq!(pyright.phases.invoke_processes, 1);
    assert!(pyright.phases.materialized_files >= 3);
    assert!(pyright.files_analyzed.unwrap_or(0) > 0);
    assert_eq!(pyright.requested_actual.accepted, vec!["pkg"]);
    assert!(
        pyright
            .requested_actual
            .actual
            .contains(&"pkg/consumer.py".to_string()),
        "actual must contain only paths observed in native output: {:?}",
        pyright.requested_actual.actual
    );

    let ruff = observation(&result, NativeTool::RuffLintFormat);
    assert_eq!(ruff.status, NativeStatus::ObservedFinding, "{ruff:?}");
    assert_eq!(ruff.native_coverage, CoverageState::ExecutionDischarged);
    assert!(ruff.findings.iter().any(|finding| {
        finding.path == "pkg/provider.py" && finding.rule_id.as_deref() == Some("F401")
    }));
    assert_eq!(ruff.phases.probe_processes, 1);
    assert_eq!(ruff.phases.invoke_processes, 2);
    assert_eq!(
        ruff.observed_version.as_deref(),
        Some(tools.ruff_version.as_str())
    );
    assert_eq!(
        ruff.requested_actual.requested,
        vec!["pkg/provider.py".to_string(), "pkg/consumer.py".to_string()]
    );
    assert_eq!(
        ruff.requested_actual.accepted,
        ruff.requested_actual.requested
    );
    assert_eq!(
        ruff.requested_actual.actual,
        vec!["pkg/provider.py".to_string()]
    );
    assert!(ruff.phases.parse_micros > 0);
    assert!(ruff.phases.materialize_processes > 0);
    assert!(ruff.phases.materialized_files >= 3);
    assert_eq!(result.total_probe_processes, 2);
    assert_eq!(result.total_invoke_processes, 3);
    assert!(result.total_materialize_processes > 0);

    let fixed = fixture.candidate(&fixture.fixed);
    let grant = fixture.grant(&tools, &fixed);
    let (fixed_plan, fixed_result) = fixture.admit_and_run(&tools, &fixed, &grant, &legs);
    assert_eq!(fixed_plan.admitted.len(), 2);
    for observation in &fixed_result.observations {
        assert_eq!(
            observation.status,
            NativeStatus::ObservedClean,
            "{:?}",
            observation
        );
        assert!(observation.findings.is_empty());
        assert!(observation.native_coverage.discharges_execution());
    }
}

#[test]
fn fapi_missing_import_graph_falls_back_to_caller_declared_full_root() {
    let tools = real_tools();
    let fixture = Fixture::new("fapi-full-root");
    let candidate = fixture.candidate(&fixture.graph_broken);
    let diff = scope_diff::collect_trees(&fixture.repo, &fixture.base, &fixture.graph_broken)
        .expect("collect fixture scope diff");
    let mut ledger = fixture.ledger(&candidate);
    ledger.changed_set = LedgerChangedSet::Complete {
        paths: diff.paths().map(ToString::to_string).collect(),
        python_targets: diff
            .paths()
            .filter(|path| path.ends_with(".py"))
            .map(ToString::to_string)
            .collect(),
        path_statuses: Default::default(),
        source: ChangeSetSource::GitTreeDiff,
        base: candidate.base.clone(),
        head: candidate.head.clone(),
        view: Some(candidate.view.clone()),
    };
    let verifier_scopes = [VerifierScope {
        obligation_index: 0,
        verifier: "pyright".into(),
        granularity: ScopeGranularity::DependencyClosure,
        language: Some("python".into()),
        roots: vec!["pkg".into()],
        narrowing_proof: NarrowingProof::VerifierContract,
        consumer_coverage_proof: ConsumerCoverageProof::CompleteForDeclaredRoots,
        widening: WideningPermission::DeclaredRoot,
    }];
    let impact = swe_app::planning::impact::derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &fixture.repo,
        verifier_scopes: &verifier_scopes,
    });
    let root_impact = &impact.obligations[0].roots[0];
    assert!(
        matches!(
            root_impact.graph.head,
            GraphSideState::Failed { .. } | GraphSideState::Unavailable { .. }
        ),
        "syntax error must make the static import graph genuinely unavailable: {:?}",
        root_impact.graph
    );
    let widened_root = match &root_impact.disposition {
        RootDisposition::Widened {
            to: ScopeTarget::Root(root),
            ..
        } => root.clone(),
        other => panic!("graph failure must widen to declared root, got {other:?}"),
    };
    assert_eq!(widened_root, "pkg");

    let grant = fixture.grant(&tools, &candidate);
    let schedule = fixture.schedule(&candidate);
    let mut typed = fixture.leg(&tools, NativeTool::PyrightTyped);
    typed.type_root = Some(widened_root);
    let plan = admit(NativeAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        grant: &grant,
        schedule: Some(&schedule),
        legs: &[typed],
        other_incomplete: &[],
    });
    assert_eq!(plan.admitted.len(), 1);
    let result = run(swe_app::planning::native::NativeRunRequest {
        plan: &plan,
        ledger: &ledger,
        grant: &grant,
        schedule: Some(&schedule),
    });
    let pyright = observation(&result, NativeTool::PyrightTyped);
    assert_eq!(pyright.status, NativeStatus::ObservedFinding, "{pyright:?}");
    assert_eq!(pyright.requested_actual.accepted, vec!["pkg"]);
    assert!(
        pyright
            .requested_actual
            .actual
            .contains(&"pkg/consumer.py".to_string()),
        "unchanged consumer must appear in observed output: {:?}",
        pyright.requested_actual.actual
    );
    assert!(pyright.findings.iter().any(|f| f.path == "pkg/consumer.py"));
    assert!(pyright.native_coverage.discharges_execution());
}

#[test]
fn fapi_permission_missing_produces_zero_probe_materialize_spawn() {
    let tools = real_tools();
    let fixture = Fixture::new("fapi-permission");
    let candidate = fixture.candidate(&fixture.broken);
    let mut grant = fixture.grant(&tools, &candidate);
    grant.invocation = None;
    let legs = vec![
        fixture.leg(&tools, NativeTool::RuffLintFormat),
        fixture.leg(&tools, NativeTool::PyrightTyped),
    ];
    let (plan, result) = fixture.admit_and_run(&tools, &candidate, &grant, &legs);
    assert!(plan.admitted.is_empty());
    assert_eq!(
        plan.gaps[0].reason,
        AdmissionGapReason::MissingInvocationPermit
    );
    assert_eq!(plan.probe_processes, 0);
    assert_eq!(plan.invoke_processes, 0);
    assert_eq!(plan.materialize_calls, 0);
    assert!(result.observations.is_empty());
    assert_eq!(result.total_probe_processes, 0);
    assert_eq!(result.total_invoke_processes, 0);
    assert_eq!(result.total_materialize_calls, 0);
    assert_eq!(result.required_incomplete, vec![0]);
    assert!(!fixture.scratch.exists());

    let mut h_policy = grant;
    h_policy.source = PolicySource::HeadProposal;
    h_policy.invocation = Some(NativeInvocationPermit {
        owner: "H".into(),
        policy_revision: "f-api-policy-1".into(),
        toolchain_revision: "f-api-tools-1".into(),
        permitted_tools: vec![NativeTool::PyrightTyped],
    });
    let (plan, result) = fixture.admit_and_run(&tools, &candidate, &h_policy, &legs);
    assert!(plan.admitted.is_empty());
    assert_eq!(plan.gaps[0].reason, AdmissionGapReason::UntrustedPolicy);
    assert_eq!(result.total_probe_processes, 0);
    assert_eq!(result.total_invoke_processes, 0);
    assert!(!fixture.scratch.exists());
}

#[test]
fn fapi_version_config_and_ordered_path_mismatches_are_not_equivalent() {
    let tools = real_tools();
    let fixture = Fixture::new("fapi-mismatch");
    let candidate = fixture.candidate(&fixture.broken);
    let grant = fixture.grant(&tools, &candidate);

    let mut wrong_version = fixture.leg(&tools, NativeTool::RuffLintFormat);
    wrong_version.policy.version = VersionContract::Exact("0.0.1".into());
    let (plan, result) = fixture.admit_and_run(&tools, &candidate, &grant, &[wrong_version]);
    assert_eq!(plan.admitted.len(), 1);
    let ruff = observation(&result, NativeTool::RuffLintFormat);
    assert_eq!(ruff.status, NativeStatus::Incomplete, "{ruff:?}");
    assert_eq!(
        ruff.failure.as_ref().unwrap().phase,
        FailurePhase::VersionMismatch,
        "{ruff:?}"
    );
    assert_eq!(ruff.phases.probe_processes, 1);
    assert_eq!(ruff.phases.invoke_processes, 0);
    assert_eq!(ruff.phases.materialize_processes, 0);
    assert_eq!(result.total_materialize_calls, 0);
    assert!(!ruff.native_coverage.discharges_execution());

    let mut candidate_config = fixture.leg(&tools, NativeTool::PyrightTyped);
    candidate_config.policy.config = ConfigBinding::CandidateConfig;
    let (plan, result) = fixture.admit_and_run(&tools, &candidate, &grant, &[candidate_config]);
    assert!(plan.admitted.is_empty());
    assert_eq!(
        plan.gaps[0].reason,
        AdmissionGapReason::CandidateInfluencedConfig
    );
    assert_eq!(result.total_probe_processes, 0);
    assert_eq!(result.total_invoke_processes, 0);

    // Ordered-PATH first-tool rule: an unreadable first candidate named exactly
    // like the expected executable must stop the probe; the satisfying Ruff
    // later in the ordered list is never searched to turn the run green.
    let exe_name = if cfg!(windows) { "ruff.exe" } else { "ruff" };
    let fake_first = fixture.root.join("ordered-first");
    let real_second = fixture.root.join("ordered-second");
    std::fs::create_dir_all(&fake_first).unwrap();
    std::fs::create_dir_all(&real_second).unwrap();
    std::fs::write(fake_first.join(exe_name), "not a real executable\n").unwrap();
    std::fs::copy(tools.ruff_dir.join(exe_name), real_second.join(exe_name)).unwrap();
    let mut ordered = fixture.leg(&tools, NativeTool::RuffLintFormat);
    ordered.policy.selection =
        ToolSelection::OrderedPath(vec![fake_first.clone(), real_second.clone()]);
    let mut ordered_grant = grant.clone();
    ordered_grant.tool_root = fixture.root.clone();
    let (plan, result) = fixture.admit_and_run(&tools, &candidate, &ordered_grant, &[ordered]);
    assert_eq!(plan.admitted.len(), 1);
    let ruff = observation(&result, NativeTool::RuffLintFormat);
    assert_eq!(ruff.status, NativeStatus::Incomplete);
    assert_eq!(ruff.phases.probe_processes, 1);
    assert_eq!(ruff.phases.invoke_processes, 0);
    assert_eq!(ruff.phases.materialize_processes, 0);
    assert_eq!(result.total_materialize_calls, 0);
    assert!(
        ruff.tool_executable
            .as_deref()
            .unwrap_or_default()
            .starts_with(&fake_first.display().to_string()),
        "probe must stay on the first ordered candidate: {:?}",
        ruff.tool_executable
    );
    assert!(!ruff.native_coverage.discharges_execution());
}

#[test]
fn fapi_collection_stage_is_not_execution() {
    let tools = real_tools();
    let fixture = Fixture::new("fapi-collection");
    let candidate = fixture.candidate(&fixture.broken);
    let grant = fixture.grant(&tools, &candidate);
    let leg = fixture.leg(&tools, NativeTool::PytestTextCollection);
    let (plan, result) = fixture.admit_and_run(&tools, &candidate, &grant, &[leg]);
    assert_eq!(plan.admitted.len(), 1);
    let collection = observation(&result, NativeTool::PytestTextCollection);
    assert_eq!(
        collection.status,
        NativeStatus::Incomplete,
        "{collection:?}"
    );
    assert_eq!(collection.native_coverage, CoverageState::CollectionOnly);
    assert!(!collection.native_coverage.discharges_execution());
    assert_eq!(
        collection.observed_version.as_deref(),
        Some(tools.pytest_version.as_str())
    );
    assert_eq!(
        collection.requested_actual.accepted,
        vec!["docs/doctest.txt".to_string()]
    );
    assert_eq!(
        collection.requested_actual.actual,
        vec!["docs/doctest.txt".to_string()]
    );
    assert_eq!(
        collection.requested_actual.unsupported,
        vec!["pkg/provider.py".to_string()]
    );
    assert!(!collection.collected_nodes.is_empty());
    assert_eq!(
        collection.failure.as_ref().unwrap().phase,
        FailurePhase::Coverage
    );
    assert_eq!(collection.phases.invoke_processes, 1);
}

#[test]
fn fapi_changed_grant_before_run_revalidates_to_zero_processes() {
    let tools = real_tools();
    let fixture = Fixture::new("fapi-revalidate");
    let candidate = fixture.candidate(&fixture.broken);
    let grant = fixture.grant(&tools, &candidate);
    let ledger = fixture.ledger(&candidate);
    let schedule = fixture.schedule(&candidate);
    let legs = vec![fixture.leg(&tools, NativeTool::PyrightTyped)];
    let plan = admit(NativeAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        grant: &grant,
        schedule: Some(&schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    assert_eq!(plan.admitted.len(), 1);

    let mut stale = grant.clone();
    stale.execution.as_mut().unwrap().toolchain_revision = "tools-changed".into();
    let result = run(swe_app::planning::native::NativeRunRequest {
        plan: &plan,
        ledger: &ledger,
        grant: &stale,
        schedule: Some(&schedule),
    });
    assert_eq!(result.total_probe_processes, 0);
    assert_eq!(result.total_invoke_processes, 0);
    assert_eq!(result.total_materialize_calls, 0);
    assert_eq!(
        result.observations[0].failure.as_ref().unwrap().phase,
        FailurePhase::Admission
    );
    assert!(!fixture.scratch.exists());
}
