//! Adversarial regressions for review findings across rounds.

use std::thread;

use super::fixture::{Fixture, sha256};
use super::leg;
use swe_app::planning::external::{
    ContractGranularity, Decision, DelegateProfile, ExternalCoverage, ExternalGapReason,
    ExternalKind, ExternalSource, ExternalStatus, RunReason, RunnerIsolation, admit, run,
};
use swe_app::planning::obligations::{
    KnowledgeDomain, Obligation, ObligationClass, ObligationScope,
};
use swe_context::scope_diff::ScopeStatus;

#[test]
fn gate_base_bound_script_and_argv_never_execute_head_code() {
    let fixture = Fixture::new("gate-head-script");
    let base_gate = fixture.gate_contract();
    let base_legs = [leg(0, base_gate.clone())];
    let clean_digest = fixture
        .admit_and_run(
            &fixture.docs_only,
            &base_legs,
            RunnerIsolation::HostBounded,
            &[],
        )
        .1
        .observations[0]
        .output_digest
        .clone();

    // H rewrites the gate script at head; the base script must still be used.
    let (plan, result) = fixture.admit_and_run(
        &fixture.gate_script_payload,
        &base_legs,
        RunnerIsolation::HostBounded,
        &[],
    );
    assert_eq!(
        plan.decisions[0].decision,
        Decision::Run(RunReason::EmptyRunRequired)
    );
    assert_eq!(
        result.required_incomplete,
        Vec::<usize>::new(),
        "{:?}",
        result.observations
    );
    let observation = &result.observations[0];
    assert_eq!(observation.status, ExternalStatus::ObservedClean);
    assert_eq!(observation.gate_results[0].status, "pass");
    assert_eq!(observation.output_digest, clean_digest);
    assert!(!fixture.repo.join("H_RAN").exists());

    // A base gate whose argv resolves a bare script in head cwd is refused at
    // admission even if the caller labels it HostBoundTrusted, with zero reads.
    let candidate = fixture.candidate(&fixture.gate_script_payload);
    let ledger = fixture.ledger(&candidate);
    let schedule = fixture.schedule(&candidate);
    let diff = fixture.diff(&fixture.gate_script_payload);
    let cwd_legs = [leg(0, fixture.cwd_gate_contract())];
    let grant = fixture.grant(&candidate, &cwd_legs, RunnerIsolation::HostBounded);
    let cwd_plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
        ledger: &ledger,
        candidate: candidate.clone(),
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        legs: &cwd_legs,
        other_incomplete: &[],
    });
    assert_eq!(
        cwd_plan.gaps[0].reason,
        ExternalGapReason::MandatoryIsolationRequired
    );
    assert_eq!(cwd_plan.input_git_processes, 0);
    let cwd_result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &cwd_plan,
        ledger: &ledger,
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        other_findings: &[],
    });
    assert_eq!(cwd_result.total_invoke_processes, 0);
    assert_eq!(cwd_result.total_materialize_calls, 0);
    assert_eq!(cwd_result.total_input_git_processes, 0);
    assert!(!fixture.repo.join("H_RAN").exists());
}

#[test]
fn unauthenticated_skip_clause_never_skips() {
    let fixture = Fixture::new("clause-auth");
    let good = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    let valid_digest = good.empty_skip.as_ref().unwrap().contract_digest.clone();

    let mut cases = Vec::new();
    let mut wrong_digest = good.clone();
    wrong_digest.empty_skip.as_mut().unwrap().contract_digest = sha256(b"unrelated bytes");
    cases.push(wrong_digest);
    let mut missing_locator = good.clone();
    missing_locator.empty_skip.as_mut().unwrap().locator =
        ".swe/contracts/does-not-exist.toml".into();
    cases.push(missing_locator);
    let mut wrong_applies = good.clone();
    wrong_applies.applies = vec!["docs/**".into()];
    cases.push(wrong_applies);
    assert_eq!(
        valid_digest,
        sha256(
            &std::fs::read(fixture.repo.join(".swe/contracts/diagram.toml")).expect("base clause")
        )
    );

    for contract in cases {
        let legs = [leg(0, contract)];
        let (plan, result) =
            fixture.admit_and_run(&fixture.docs_only, &legs, RunnerIsolation::HostBounded, &[]);
        assert_eq!(
            plan.gaps[0].reason,
            ExternalGapReason::UnauthenticatedSkipClause,
            "{:?}",
            plan.decisions
        );
        assert!(!matches!(plan.decisions[0].decision, Decision::Skip(_)));
        assert_eq!(result.required_incomplete, vec![0]);
        assert_eq!(result.total_materialize_calls, 0);
        assert_eq!(result.total_invoke_processes, 0);
    }
    assert!(!fixture.scratch.exists());
}

#[test]
fn truncated_plugin_and_gate_output_are_required_incomplete() {
    let fixture = Fixture::new("truncated-output");
    let mut plugin = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    plugin.output_cap_bytes = 32;
    let plugin_legs = [leg(0, plugin)];
    let (_, plugin_result) = fixture.admit_and_run(
        &fixture.diagram_bad,
        &plugin_legs,
        RunnerIsolation::HostBounded,
        &[],
    );
    let plugin_obs = &plugin_result.observations[0];
    assert!(plugin_obs.output_truncated, "{plugin_obs:?}");
    assert_eq!(plugin_obs.status, ExternalStatus::Incomplete);
    assert_eq!(plugin_obs.coverage, ExternalCoverage::NotDischarged);
    assert_eq!(plugin_result.required_incomplete, vec![0]);

    let mut gate = fixture.gate_contract();
    gate.output_cap_bytes = 4;
    let gate_legs = [leg(0, gate)];
    let (_, gate_result) = fixture.admit_and_run(
        &fixture.docs_only,
        &gate_legs,
        RunnerIsolation::HostBounded,
        &[],
    );
    let gate_obs = &gate_result.observations[0];
    assert!(gate_obs.output_truncated, "{gate_obs:?}");
    assert_eq!(gate_obs.status, ExternalStatus::Incomplete);
    assert_eq!(gate_obs.gate_results[0].status, "incomplete");
    assert_eq!(gate_obs.gate_results[0].reason_code, "output_truncated");
    assert_eq!(gate_obs.coverage, ExternalCoverage::NotDischarged);
    assert_eq!(gate_result.required_incomplete, vec![0]);
}

#[test]
fn denied_actions_start_zero_git_and_verifier_processes() {
    let fixture = Fixture::new("denied-zero-reads");
    let candidate = fixture.candidate(&fixture.diagram_bad);
    let ledger = fixture.ledger(&candidate);
    let schedule = fixture.schedule(&candidate);
    let diff = fixture.diff(&fixture.diagram_bad);
    let plugin = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);

    let mut untrusted = plugin.clone();
    untrusted.source = ExternalSource::HeadProposal;
    let mut delegate = plugin.clone();
    delegate.delegate = DelegateProfile::MayExecuteHeadCode;
    let mut missing_permit_grant = fixture.grant(
        &candidate,
        &[leg(0, plugin.clone())],
        RunnerIsolation::HostBounded,
    );
    missing_permit_grant.invocation = None;

    for (contract, grant) in [
        (
            untrusted,
            fixture.grant(
                &candidate,
                &[leg(0, plugin.clone())],
                RunnerIsolation::HostBounded,
            ),
        ),
        (
            delegate,
            fixture.grant(
                &candidate,
                &[leg(0, plugin.clone())],
                RunnerIsolation::MandatoryIsolated,
            ),
        ),
        (plugin, missing_permit_grant),
    ] {
        let legs = [leg(0, contract)];
        let plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
            ledger: &ledger,
            candidate: candidate.clone(),
            diff: &diff,
            grant: &grant,
            schedule: Some(&schedule),
            legs: &legs,
            other_incomplete: &[],
        });
        assert!(
            !plan
                .decisions
                .iter()
                .any(|decision| matches!(decision.decision, Decision::Run(_)))
        );
        assert_eq!(
            plan.input_git_processes, 0,
            "denied action must start zero git reads"
        );
        let result = run(swe_app::planning::external::ExternalRunRequest {
            plan: &plan,
            ledger: &ledger,
            diff: &diff,
            grant: &grant,
            schedule: Some(&schedule),
            other_findings: &[],
        });
        assert_eq!(result.total_input_git_processes, 0);
        assert_eq!(result.total_probe_processes, 0);
        assert_eq!(result.total_materialize_calls, 0);
        assert_eq!(result.total_invoke_processes, 0);
    }
    assert!(!fixture.scratch.exists());
}

#[test]
fn declared_pythonpath_env_and_head_module_cannot_shadow_base_gate_imports() {
    let fixture = Fixture::new("gate-env-shadow");
    let candidate = fixture.candidate(&fixture.shadow_module);
    let mut ledger = fixture.ledger(&candidate);
    let obligation = ledger.obligations[0].clone();
    ledger.obligations.push(Obligation {
        rule_id: Some("diagram-gate".into()),
        scope: ObligationScope::Domain(KnowledgeDomain::RepositoryWide),
        class: ObligationClass::Required,
        ..obligation
    });
    let schedule = fixture.schedule(&candidate);
    let diff = fixture.diff(&fixture.shadow_module);
    let legs = [
        leg(
            0,
            fixture.plugin_contract(ContractGranularity::FileLocal, true, false),
        ),
        leg(1, fixture.gate_contract()),
    ];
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
    let result = run(swe_app::planning::external::ExternalRunRequest {
        plan: &plan,
        ledger: &ledger,
        diff: &diff,
        grant: &grant,
        schedule: Some(&schedule),
        other_findings: &[],
    });

    assert_eq!(result.required_incomplete, Vec::<usize>::new());
    let gate = result
        .observations
        .iter()
        .find(|entry| entry.kind == ExternalKind::DeclaredGate)
        .expect("gate observation");
    assert_eq!(
        gate.status,
        ExternalStatus::ObservedClean,
        "head json.py plus a declared PYTHONPATH must not shadow stdlib in the base gate"
    );
    assert_eq!(gate.gate_results[0].status, "pass");
    assert!(!fixture.repo.join("H_RAN").exists());
    assert_eq!(result.total_invoke_processes, 2);
}

#[test]
fn concurrent_admissions_keep_operation_scoped_git_accounting() {
    let fixture = Fixture::new("concurrent-git-accounting");
    let candidate = fixture.candidate(&fixture.diagram_bad);
    let valid_contract = fixture.plugin_contract(ContractGranularity::FileLocal, true, false);
    let mut denied_contract = valid_contract.clone();
    denied_contract.delegate = DelegateProfile::MayExecuteHeadCode;
    let denied_legs = [leg(0, denied_contract)];
    let admitted_legs = [leg(0, valid_contract)];
    let denied_grant = fixture.grant(&candidate, &denied_legs, RunnerIsolation::MandatoryIsolated);
    let mut unpermitted_grant =
        fixture.grant(&candidate, &admitted_legs, RunnerIsolation::HostBounded);
    unpermitted_grant.invocation.as_mut().unwrap().permitted[0].executable =
        fixture.repo.join("h_payload.py");
    let admitted_grant = fixture.grant(&candidate, &admitted_legs, RunnerIsolation::HostBounded);

    let fixture = &fixture;
    thread::scope(|scope| {
        for worker in 0..6 {
            let candidate = candidate.clone();
            let denied_legs = denied_legs.clone();
            let admitted_legs = admitted_legs.clone();
            let denied_grant = denied_grant.clone();
            let unpermitted_grant = unpermitted_grant.clone();
            let admitted_grant = admitted_grant.clone();
            scope.spawn(move || {
                let ledger = fixture.ledger(&candidate);
                let schedule = fixture.schedule(&candidate);
                let diff = fixture.diff(&fixture.diagram_bad);
                for _ in 0..4 {
                    let denied = admit(swe_app::planning::external::ExternalAdmissionRequest {
                        ledger: &ledger,
                        candidate: candidate.clone(),
                        diff: &diff,
                        grant: &denied_grant,
                        schedule: Some(&schedule),
                        legs: &denied_legs,
                        other_incomplete: &[],
                    });
                    // Concurrent unrelated real git reads from other operations.
                    let _ = fixture.diff(&fixture.diagram_clean);
                    assert_eq!(
                        denied.decisions[0].decision,
                        Decision::Gap(ExternalGapReason::MandatoryIsolationRequired),
                        "worker {worker}: denied action must not read head inputs"
                    );
                    assert_eq!(denied.input_git_processes, 0);
                    let result = run(swe_app::planning::external::ExternalRunRequest {
                        plan: &denied,
                        ledger: &ledger,
                        diff: &diff,
                        grant: &denied_grant,
                        schedule: Some(&schedule),
                        other_findings: &[],
                    });
                    assert_eq!(result.total_input_git_processes, 0);
                    assert_eq!(result.total_invoke_processes, 0);

                    let unpermitted =
                        admit(swe_app::planning::external::ExternalAdmissionRequest {
                            ledger: &ledger,
                            candidate: candidate.clone(),
                            diff: &diff,
                            grant: &unpermitted_grant,
                            schedule: Some(&schedule),
                            legs: &admitted_legs,
                            other_incomplete: &[],
                        });
                    assert_eq!(
                        unpermitted.decisions[0].decision,
                        Decision::Gap(ExternalGapReason::UnpermittedExecutable)
                    );
                    assert_eq!(unpermitted.input_git_processes, 0);

                    let admitted = admit(swe_app::planning::external::ExternalAdmissionRequest {
                        ledger: &ledger,
                        candidate: candidate.clone(),
                        diff: &diff,
                        grant: &admitted_grant,
                        schedule: Some(&schedule),
                        legs: &admitted_legs,
                        other_incomplete: &[],
                    });
                    assert!(matches!(
                        admitted.decisions[0].decision,
                        Decision::Run(RunReason::NonEmptyOffer)
                    ));
                    // Each applicable head path costs cat-file -t, ls-tree, cat-file blob;
                    // upfront skip-clause authentication adds three more reads.
                    let applicable = diff
                        .entries
                        .iter()
                        .filter(|entry| {
                            entry.status != ScopeStatus::Deleted
                                && (entry.path.starts_with("docs/diagrams/")
                                    || entry
                                        .old_path
                                        .as_deref()
                                        .is_some_and(|old| old.starts_with("docs/diagrams/")))
                        })
                        .count() as u32;
                    assert!(applicable > 0);
                    assert_eq!(admitted.input_git_processes, 3 * applicable + 3);
                }
            });
        }
    });
}
