//! F-plugin external admission and bounded execution against a real host
//! Python plugin and declared gate. No fake exit codes or simulated tools.

#[path = "planner_external/adversarial.rs"]
mod adversarial;
#[path = "planner_external/fixture.rs"]
mod fixture;

use fixture::{Fixture, other_finding, sha256};
use swe_app::planning::external::{
    ContractGranularity, Decision, DelegateProfile, ExternalContract, ExternalCoverage,
    ExternalGapReason, ExternalKind, ExternalLeg, ExternalSource, ExternalStatus, FullDiffEntry,
    PermittedExternal, RunReason, RunnerIsolation, admit, run,
};
use swe_app::planning::obligations::{ObligationClass, ObligationScope};
use swe_context::scope_diff::ScopeStatus;

fn leg(index: usize, contract: ExternalContract) -> ExternalLeg {
    ExternalLeg {
        obligation_index: index,
        contract,
    }
}

#[test]
fn empty_with_file_local_proof_has_zero_materialize_probe_and_spawn() {
    let fixture = Fixture::new("empty-proof");
    let contract = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    let legs = [leg(0, contract)];
    let (plan, result) =
        fixture.admit_and_run(&fixture.docs_only, &legs, RunnerIsolation::HostBounded, &[]);

    assert_eq!(plan.gaps, Vec::new());
    let Decision::Skip(proof) = &plan.decisions[0].decision else {
        panic!(
            "proven file-local empty turn must skip: {:?}",
            plan.decisions
        )
    };
    assert_eq!(proof.clause.locator, ".swe/contracts/diagram.toml");
    assert!(proof.offered.is_empty() && proof.expected.is_empty());
    assert_eq!(proof.base, fixture.base);
    assert_eq!(proof.head, fixture.docs_only);
    assert_eq!(plan.probe_processes, 0);
    assert!(
        plan.input_git_processes > 0,
        "clause authentication must inspect trusted base bytes"
    );
    assert_eq!(plan.materialize_calls, 0);
    assert_eq!(plan.invoke_processes, 0);

    assert_eq!(result.observations.len(), 1);
    assert_eq!(result.observations[0].status, ExternalStatus::Skipped);
    assert!(!result.observations[0].coverage.discharges_execution());
    assert_eq!(result.total_probe_processes, 0);
    assert_eq!(result.total_materialize_calls, 0);
    assert_eq!(result.total_materialize_processes, 0);
    assert_eq!(result.total_invoke_processes, 0);
    assert!(!fixture.scratch.exists());
}

#[test]
fn rename_both_sides_are_checked_before_empty_skip() {
    let fixture = Fixture::new("rename-sides");
    let candidate = fixture.candidate(&fixture.renamed);
    let ledger = fixture.ledger(&candidate);
    let schedule = fixture.schedule(&candidate);
    let diff = fixture.diff(&fixture.renamed);
    assert!(
        diff.entries
            .iter()
            .any(|entry| entry.status == ScopeStatus::Renamed),
        "fixture must include a real rename"
    );
    // A rename whose old side matches applies must offer the renamed head
    // path; both endpoints are recorded and no empty skip is claimed.
    let mut old_side_contract =
        fixture.plugin_contract(ContractGranularity::FileLocal, false, false);
    old_side_contract.applies = vec!["docs/diagrams/alpha.txt".into()];
    old_side_contract.declared[0].include = vec!["docs/diagrams/alpha.txt".into()];
    let legs = [leg(0, old_side_contract)];
    let grant = fixture.grant(&candidate, &legs, RunnerIsolation::HostBounded);
    let plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    assert_eq!(
        plan.decisions[0].applicability.offered,
        vec!["docs/diagrams/renamed.txt"]
    );
    assert!(
        plan.decisions[0]
            .applicability
            .rename_sides_checked
            .contains(&"docs/diagrams/alpha.txt".to_string())
            && plan.decisions[0]
                .applicability
                .rename_sides_checked
                .contains(&"docs/diagrams/renamed.txt".to_string()),
        "both rename sides must be checked: {:?}",
        plan.decisions[0].applicability.rename_sides_checked
    );
    assert!(matches!(plan.decisions[0].decision, Decision::Run(_)));

    // A rename entirely outside applies is proven empty: the skip proof still
    // records both rename sides and no process is spawned.
    let docs_candidate = fixture.candidate(&fixture.docs_renamed);
    let docs_ledger = fixture.ledger(&docs_candidate);
    let docs_schedule = fixture.schedule(&docs_candidate);
    let docs_diff = fixture.diff(&fixture.docs_renamed);
    let docs_contract = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    let docs_legs = [leg(0, docs_contract)];
    let docs_grant = fixture.grant(&docs_candidate, &docs_legs, RunnerIsolation::HostBounded);
    let docs_plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &docs_ledger,
        candidate: docs_candidate.clone(),
        diff: &docs_diff,
        grant: &docs_grant,
        schedule: Some(&docs_schedule),
        legs: &docs_legs,
        other_incomplete: &[],
    });
    let Decision::Skip(proof) = &docs_plan.decisions[0].decision else {
        panic!(
            "rename outside applies with file-local clause must skip: {:?}",
            docs_plan.decisions
        )
    };
    assert!(
        proof
            .rename_sides_checked
            .contains(&"docs/README.md".to_string())
            && proof
                .rename_sides_checked
                .contains(&"docs/README-renamed.md".to_string()),
        "both rename sides must be in the proof: {:?}",
        proof.rename_sides_checked
    );
    let docs_result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &docs_plan,
        ledger: &docs_ledger,
        diff: &docs_diff,
        grant: &docs_grant,
        schedule: Some(&docs_schedule),
        other_findings: &[],
    });
    assert_eq!(docs_result.total_materialize_calls, 0);
    assert_eq!(docs_result.total_invoke_processes, 0);

    // With both sides under applies, the renamed head file is offered and the
    // plugin actually runs.
    let full_contract = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    let full_legs = [leg(0, full_contract)];
    let (full_plan, full_result) = fixture.admit_and_run(
        &fixture.renamed,
        &full_legs,
        RunnerIsolation::HostBounded,
        &[],
    );
    assert!(matches!(full_plan.decisions[0].decision, Decision::Run(_)));
    assert_eq!(full_result.total_invoke_processes, 1);
    assert_eq!(
        full_result.observations[0].status,
        ExternalStatus::ObservedClean,
        "{:?}",
        full_result.observations[0]
    );
}

#[test]
fn whole_tree_and_empty_run_required_execute_despite_empty_offer() {
    let fixture = Fixture::new("whole-tree");
    for (granularity, empty_skip, empty_run_required, expected_reason) in [
        (
            ContractGranularity::FileLocal,
            false,
            true,
            RunReason::EmptyRunRequired,
        ),
        (
            ContractGranularity::WholeTree,
            false,
            false,
            RunReason::WholeTreeRequired,
        ),
    ] {
        let contract = fixture.plugin_contract(granularity, empty_skip, empty_run_required);
        let legs = [leg(0, contract)];
        let (plan, result) =
            fixture.admit_and_run(&fixture.docs_only, &legs, RunnerIsolation::HostBounded, &[]);
        assert_eq!(
            plan.decisions[0].applicability.offered,
            Vec::<String>::new()
        );
        assert_eq!(plan.decisions[0].decision, Decision::Run(expected_reason));
        let observation = &result.observations[0];
        assert_eq!(
            observation.status,
            ExternalStatus::ObservedClean,
            "{observation:?}"
        );
        assert_eq!(observation.coverage, ExternalCoverage::ExecutionDischarged);
        assert_eq!(result.total_invoke_processes, 1);
        assert!(result.total_materialize_calls >= 1);
        assert!(observation.phases.materialized_files > 0);
        assert_eq!(
            observation.runs[0].targets,
            vec![
                "docs/diagrams/alpha.txt".to_string(),
                "docs/diagrams/beta.txt".to_string()
            ]
        );
        assert!(observation.phases.invoke_micros > 0);
    }
}

#[test]
fn trusted_plugin_and_declared_gate_measure_host_severity_and_gate_status() {
    let fixture = Fixture::new("real-measure");
    let candidate = fixture.candidate(&fixture.diagram_bad);
    let plugin_leg = leg(
        0,
        fixture.plugin_contract(ContractGranularity::FileLocal, true, false),
    );
    let gate_leg = leg(1, fixture.gate_contract());
    let mut ledger = fixture.ledger(&candidate);
    let gate_obligation = ledger.obligations[0].clone();
    ledger
        .obligations
        .push(swe_app::planning::obligations::Obligation {
            rule_id: Some("diagram-gate".into()),
            scope: ObligationScope::Domain(
                swe_app::planning::obligations::KnowledgeDomain::RepositoryWide,
            ),
            class: ObligationClass::Required,
            ..gate_obligation
        });
    let schedule = fixture.schedule(&candidate);
    let diff = fixture.diff(&fixture.diagram_bad);
    let legs = [plugin_leg, gate_leg];
    let grant = fixture.grant(&candidate, &legs, RunnerIsolation::HostBounded);
    let plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    assert_eq!(plan.decisions.len(), 2);
    let result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &plan,
        ledger: &ledger,
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        other_findings: &[],
    });
    assert_eq!(
        result.required_incomplete,
        Vec::<usize>::new(),
        "{:?}",
        result.observations
    );
    let plugin = result
        .observations
        .iter()
        .find(|entry| entry.kind == ExternalKind::Plugin)
        .expect("plugin observation");
    assert_eq!(plugin.status, ExternalStatus::ObservedFinding);
    assert_eq!(plugin.coverage, ExternalCoverage::ExecutionDischarged);
    assert_eq!(plugin.findings.len(), 1);
    assert_eq!(plugin.findings[0].rule_id, "local/diagram/DIAGRAM-001");
    assert_eq!(
        plugin.findings[0].severity, "error",
        "host rule severity overrides the plugin's advisory proposal"
    );
    assert_eq!(plugin.findings[0].path, "docs/diagrams/alpha.txt");
    assert!(plugin.findings[0].message.contains("BAD_DIAGRAM"));

    let gate = result
        .observations
        .iter()
        .find(|entry| entry.kind == ExternalKind::DeclaredGate)
        .expect("gate observation");
    assert_eq!(gate.status, ExternalStatus::ObservedClean);
    assert_eq!(gate.coverage, ExternalCoverage::ExecutionDischarged);
    assert_eq!(gate.gate_results[0].status, "pass");
    assert!(gate.output_digest.is_some());
    assert_eq!(result.total_invoke_processes, 2);

    let clean_legs = [leg(
        0,
        fixture.plugin_contract(ContractGranularity::FileLocal, true, false),
    )];
    let (_, clean_result) = fixture.admit_and_run(
        &fixture.diagram_clean,
        &clean_legs,
        RunnerIsolation::HostBounded,
        &[],
    );
    assert_eq!(
        clean_result.observations[0].status,
        ExternalStatus::ObservedClean
    );
    assert!(clean_result.findings.is_empty());

    let failing_gate = [leg(0, fixture.gate_contract())];
    let (_, failed_result) = fixture.admit_and_run(
        &fixture.gate_fail,
        &failing_gate,
        RunnerIsolation::HostBounded,
        &[],
    );
    assert_eq!(
        failed_result.observations[0].status,
        ExternalStatus::Blocked
    );
    assert_eq!(
        failed_result.observations[0].gate_results[0].status,
        "failed"
    );
    assert_eq!(failed_result.total_invoke_processes, 1);
}

#[test]
fn extraction_gap_never_skips_and_never_spawns() {
    let fixture = Fixture::new("extraction-gap");
    let candidate = fixture.candidate(&fixture.docs_only);
    let contract = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    let legs = [leg(0, contract)];
    let ledger = fixture.ledger(&candidate);
    let schedule = fixture.schedule(&candidate);
    let grant = fixture.grant(&candidate, &legs, RunnerIsolation::HostBounded);
    let mut diff = fixture.diff(&fixture.docs_only);
    diff.complete = false;
    diff.extraction_error = Some("diff extraction interrupted".into());

    let plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    assert_eq!(plan.gaps[0].reason, ExternalGapReason::ExtractionGap);
    assert_eq!(
        plan.decisions[0].decision,
        Decision::Gap(ExternalGapReason::ExtractionGap)
    );
    let result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &plan,
        ledger: &ledger,
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        other_findings: &[],
    });
    assert_eq!(result.required_incomplete, vec![0]);
    assert_eq!(result.total_materialize_calls, 0);
    assert_eq!(result.total_invoke_processes, 0);
    assert!(!fixture.scratch.exists());

    // A matched head blob that cannot be extracted is also a gap, never an
    // empty offer.
    let mut missing_blob = fixture.diff(&fixture.docs_only);
    missing_blob.entries.push(FullDiffEntry {
        old_path: None,
        path: "docs/diagrams/ghost.txt".into(),
        status: ScopeStatus::Added,
    });
    let plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &missing_blob,
        grant: &grant,
        schedule: Some(&schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    assert_eq!(
        plan.gaps[0].reason,
        ExternalGapReason::OfferingExtractionGap
    );
    let result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &plan,
        ledger: &ledger,
        diff: &missing_blob,
        grant: &grant,
        schedule: Some(&schedule),
        other_findings: &[],
    });
    assert_eq!(result.total_materialize_calls, 0);
    assert_eq!(result.total_invoke_processes, 0);
    assert!(!fixture.scratch.exists());
}

#[test]
fn unpermitted_head_executable_and_declared_command_never_run() {
    let fixture = Fixture::new("unpermitted-h");
    let candidate = fixture.candidate(&fixture.h_payload);
    let base_plugin = fixture.plugin_contract(ContractGranularity::FileLocal, false, true);
    let base_gate = fixture.gate_contract();
    let plugin_leg = leg(0, base_plugin.clone());
    let gate_leg = leg(1, base_gate.clone());
    let mut ledger = fixture.ledger(&candidate);
    let sibling = ledger.obligations[0].clone();
    ledger
        .obligations
        .push(swe_app::planning::obligations::Obligation {
            rule_id: Some("diagram-gate".into()),
            ..sibling
        });
    let schedule = fixture.schedule(&candidate);
    let diff = fixture.diff(&fixture.h_payload);
    let legs = [plugin_leg, gate_leg];
    let grant = fixture.grant(&candidate, &legs, RunnerIsolation::HostBounded);
    let plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    assert_eq!(
        plan.decisions[0].decision,
        Decision::Run(RunReason::EmptyRunRequired)
    );
    let result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &plan,
        ledger: &ledger,
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        other_findings: &[],
    });
    assert_eq!(result.total_invoke_processes, 2);
    let plugin = &result.observations[0];
    assert_eq!(
        plugin.executable.as_deref(),
        Some(fixture.interpreter.to_string_lossy().as_ref())
    );
    assert_eq!(plugin.status, ExternalStatus::ObservedClean);
    // The base gate ran from base gates.toml; the head-declared H commands
    // (including `.swe/gates.toml` in H) never ran.
    assert_eq!(result.observations[1].status, ExternalStatus::ObservedClean);
    assert_eq!(result.observations[1].gate_results[0].id, "diagram-gate");
    assert!(!fixture.repo.join("H_RAN").exists());
    assert!(result.observations.iter().all(|observation| {
        observation
            .gate_results
            .iter()
            .all(|gate| gate.id != "h-gate")
    }));

    // An H-proposed contract and an H executable in the permit are both
    // refused with zero processes.
    let head_digest = sha256(
        &std::fs::read(fixture.repo.join(".swe/plugins/diagram/plugin.toml"))
            .expect("head manifest"),
    );
    let mut h_contract = base_plugin.clone();
    h_contract.source = ExternalSource::HeadProposal;
    h_contract.contract_digest = head_digest.clone();
    let h_legs = [leg(0, h_contract)];
    let h_grant = fixture.grant(&candidate, &h_legs, RunnerIsolation::HostBounded);
    let h_plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &h_grant,
        schedule: Some(&schedule),
        legs: &h_legs,
        other_incomplete: &[],
    });
    assert_eq!(h_plan.gaps[0].reason, ExternalGapReason::UntrustedContract);
    let h_result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &h_plan,
        ledger: &ledger,
        diff: &diff,
        grant: &h_grant,
        schedule: Some(&schedule),
        other_findings: &[],
    });
    assert_eq!(h_result.total_invoke_processes, 0);
    assert!(!fixture.repo.join("H_RAN").exists());

    let mut h_exec_grant = fixture.grant(&candidate, &legs, RunnerIsolation::HostBounded);
    h_exec_grant.invocation.as_mut().unwrap().permitted[0] = PermittedExternal {
        name: "diagram".into(),
        kind: ExternalKind::Plugin,
        executable: fixture.repo.join("h_payload.py"),
        contract_digest: base_plugin.contract_digest.clone(),
        base_oid: candidate.base.0.clone(),
        delegate: DelegateProfile::HostBoundTrusted,
    };
    let exec_plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &h_exec_grant,
        schedule: Some(&schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    assert_eq!(
        exec_plan.gaps[0].reason,
        ExternalGapReason::UnpermittedExecutable
    );

    let mut delegate_contract = base_plugin.clone();
    delegate_contract.delegate = DelegateProfile::MayExecuteHeadCode;
    let delegate_legs = [leg(0, delegate_contract)];
    let delegate_grant = fixture.grant(
        &candidate,
        &delegate_legs,
        RunnerIsolation::MandatoryIsolated,
    );
    let delegate_plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &delegate_grant,
        schedule: Some(&schedule),
        legs: &delegate_legs,
        other_incomplete: &[],
    });
    assert_eq!(
        delegate_plan.gaps[0].reason,
        ExternalGapReason::MandatoryIsolationRequired
    );
    assert!(
        std::fs::read_dir(&fixture.scratch)
            .expect("scratch root")
            .next()
            .is_none(),
        "no scratch bundle or head view may remain after runs"
    );
}

#[test]
fn output_missing_target_creates_no_coverage_and_keeps_other_findings() {
    let fixture = Fixture::new("missing-target");
    let candidate = fixture.candidate(&fixture.omit_coverage);
    let contract = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    let legs = [leg(0, contract)];
    let external = other_finding(&candidate);
    let (plan, result) = fixture.admit_and_run(
        &fixture.omit_coverage,
        &legs,
        RunnerIsolation::HostBounded,
        std::slice::from_ref(&external),
    );
    assert_eq!(
        plan.decisions[0].decision,
        Decision::Run(RunReason::NonEmptyOffer)
    );
    let observation = &result.observations[0];
    assert_eq!(
        observation.status,
        ExternalStatus::Incomplete,
        "{observation:?}"
    );
    assert_eq!(observation.coverage, ExternalCoverage::NotDischarged);
    assert_eq!(result.total_invoke_processes, 1);
    assert_eq!(result.required_incomplete, vec![0]);
    assert!(
        observation
            .reasons
            .iter()
            .any(|reason| reason.contains("plugin-coverage-invalid")),
        "missing target must be a coverage failure: {:?}",
        observation.reasons
    );
    assert!(
        observation
            .runs
            .iter()
            .all(|run| run.status != swe_model::RunStatus::Completed),
        "missing target must not record a completed run"
    );
    assert_eq!(
        result.findings,
        vec![external],
        "findings measured by other actions must survive an incomplete external leg"
    );
}

#[test]
fn grant_change_before_run_revalidates_to_zero_processes() {
    let fixture = Fixture::new("stale-grant");
    let candidate = fixture.candidate(&fixture.diagram_bad);
    let contract = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    let legs = [leg(0, contract)];
    let ledger = fixture.ledger(&candidate);
    let schedule = fixture.schedule(&candidate);
    let diff = fixture.diff(&fixture.diagram_bad);
    let grant = fixture.grant(&candidate, &legs, RunnerIsolation::HostBounded);
    let plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        legs: &legs,
        other_incomplete: &[],
    });
    assert_eq!(
        plan.decisions[0].decision,
        Decision::Run(RunReason::NonEmptyOffer)
    );

    let mut stale = grant;
    stale.invocation.as_mut().unwrap().permitted.clear();
    let result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &plan,
        ledger: &ledger,
        diff: &diff,
        grant: &stale,
        schedule: Some(&schedule),
        other_findings: &[],
    });
    assert_eq!(result.total_materialize_calls, 0);
    assert_eq!(result.total_invoke_processes, 0);
    assert_eq!(
        result.observations[0].failure.as_ref().unwrap().phase,
        swe_app::planning::external::ExternalFailurePhase::Admission
    );
    assert!(!fixture.scratch.exists());
}

#[test]
fn applies_patterns_never_grant_empty_skip() {
    let fixture = Fixture::new("applies-not-skip");
    let mut contract = fixture.plugin_contract(ContractGranularity::FileLocal, false, false);
    contract.applies = vec!["docs/diagrams/**".into()];
    let legs = [leg(0, contract)];
    let (plan, result) =
        fixture.admit_and_run(&fixture.docs_only, &legs, RunnerIsolation::HostBounded, &[]);
    assert!(!matches!(plan.decisions[0].decision, Decision::Skip(_)));
    assert!(matches!(plan.decisions[0].decision, Decision::Run(_)));
    assert_eq!(result.total_invoke_processes, 1);
}
