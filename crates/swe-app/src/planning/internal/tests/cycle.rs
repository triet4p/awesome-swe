use super::*;
use swe_registry::VERIFIER_IMPORT_CYCLES;

#[test]
fn cycle_through_unchanged_module_when_cycle_leg_selected() {
    let (base_edges, head_edges) = cyclic_edges();
    let obligation = cycle_obligation();
    let ledger = ledger(vec![obligation.clone()]);
    let legs = vec![cycle_leg(
        0,
        &obligation,
        base_edges,
        head_edges,
        complete_graph(),
    )];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.required_incomplete, Vec::<usize>::new());
    assert_eq!(actual.entries[0].status, ActualStatus::ObservedFinding);
    assert_eq!(
        actual.entries[0].native_coverage,
        NativeCoverageState::NotDischarged
    );
    match &actual.entries[0].measured_region {
        MeasuredRegion::ImportGraph {
            base_edges,
            head_edges,
        } => {
            assert_eq!(base_edges.len(), 2);
            assert_eq!(head_edges.len(), 3);
        }
        other => panic!("expected import graph region, got {other:?}"),
    }
    assert_eq!(actual.findings().len(), 1);
    let finding = actual.findings()[0];
    assert_eq!(finding.obligation_index, 0);
    assert_eq!(finding.predicate, PredicateKind::ImportCycle);
    assert_eq!(finding.rule_id, "DEP-001");
    assert_eq!(finding.version, 3);
    assert_eq!(finding.severity, "error");
    assert_eq!(finding.path, "src/a.py");
    assert_eq!(finding.line, 5);
    assert_eq!(finding.end_column, Some(20));
    assert_eq!(finding.cycle, vec!["a", "b", "c", "a"]);
    assert_eq!(finding.candidate, bound());
}

#[test]
fn cycle_leg_uses_catalog_applicability_without_fixed_rule_id() {
    let mut obligation = cycle_obligation();
    obligation.rule_id = Some("DEP-777".into());
    obligation.source.locator = "rules/DEP-777.toml".into();
    let ledger = ledger(vec![obligation.clone()]);
    let (base_edges, head_edges) = cyclic_edges();
    let legs = vec![cycle_leg(
        0,
        &obligation,
        base_edges,
        head_edges,
        complete_graph(),
    )];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::ObservedFinding);
    assert_eq!(actual.findings()[0].rule_id, "DEP-777");
    assert_eq!(actual.findings()[0].version, 3);
}

fn unsupported_cycle_proof(proof: PredicateProof) {
    let obligation = cycle_obligation();
    let ledger = ledger(vec![obligation.clone()]);
    let (base_edges, head_edges) = cyclic_edges();
    let mut leg = cycle_leg(0, &obligation, base_edges, head_edges, complete_graph());
    leg.proof = proof;
    let legs = vec![leg];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::Unsupported);
    assert!(matches!(
        actual.entries[0].unsupported_reason,
        Some(UnsupportedReason::PredicateNotApplicable(_))
    ));
    assert!(actual.findings().is_empty());
    assert_eq!(actual.required_incomplete, vec![0]);
}

#[test]
fn cycle_leg_without_applicability_proof_is_unsupported() {
    unsupported_cycle_proof(PredicateProof::Unproven);
}

#[test]
fn cycle_leg_with_mismatched_catalog_locator_is_unsupported() {
    unsupported_cycle_proof(PredicateProof::ImportCycleCatalog {
        locator: "rules/OTHER.toml".into(),
        verifier: VERIFIER_IMPORT_CYCLES.into(),
    });
}

#[test]
fn cycle_leg_with_wrong_catalog_verifier_is_unsupported() {
    unsupported_cycle_proof(PredicateProof::ImportCycleCatalog {
        locator: "rules/DEP-001.toml".into(),
        verifier: "check:python/other".into(),
    });
}

#[test]
fn old_edge_omitted_by_incomplete_base_produces_no_new_cycle_finding() {
    let obligation = cycle_obligation();
    let ledger = ledger(vec![obligation.clone()]);
    let (base_edges, head_edges) = cyclic_edges();
    let mut incomplete_base = complete_graph();
    incomplete_base.base = GraphSideCompleteness {
        state: GraphSideState::Incomplete,
        detail: Some("one import root omitted at base".into()),
    };
    let legs = vec![cycle_leg(
        0,
        &obligation,
        base_edges,
        head_edges,
        incomplete_base,
    )];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::Incomplete);
    match &actual.entries[0].incomplete_reason {
        Some(IncompleteReason::UnknownCoverage(detail)) => {
            assert!(detail.contains("base graph Incomplete"));
        }
        other => panic!("expected unknown coverage, got {other:?}"),
    }
    // The old `a -> b` edge is absent from the partial base only; no new-edge
    // cycle finding may be published for it.
    assert!(actual.findings().is_empty());
    assert!(actual.entries[0].findings.is_empty());
    assert_eq!(actual.entries[0].unconfirmed_findings.len(), 1);
    assert_eq!(actual.entries[0].unconfirmed_findings[0].path, "src/a.py");
    assert!(
        !actual.entries[0].unconfirmed_findings[0]
            .message
            .contains("new import")
    );
    assert_eq!(actual.native_coverage, NativeCoverageState::NotMeasured);
    assert_eq!(actual.required_incomplete, vec![0]);
}

#[test]
fn partial_graph_completeness_never_clean_and_preserves_findings() {
    let obligation = cycle_obligation();
    let ledger = ledger(vec![obligation.clone()]);
    let mut incomplete = complete_graph();
    incomplete.head = GraphSideCompleteness {
        state: GraphSideState::Incomplete,
        detail: Some("only one import root indexed".into()),
    };
    let (base_edges, head_edges) = cyclic_edges();
    let legs = vec![cycle_leg(
        0,
        &obligation,
        base_edges,
        head_edges,
        incomplete,
    )];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::Incomplete);
    assert!(matches!(
        actual.entries[0].incomplete_reason,
        Some(IncompleteReason::UnknownCoverage(_))
    ));
    assert_eq!(actual.findings().len(), 1);
    assert_eq!(actual.findings()[0].path, "src/a.py");
    assert_eq!(actual.native_coverage, NativeCoverageState::NotMeasured);
    assert_eq!(actual.required_incomplete, vec![0]);
}

#[test]
fn cycle_without_bound_graph_is_incomplete_not_clean() {
    let ledger = ledger(vec![cycle_obligation()]);
    let legs = vec![PredicateLeg {
        obligation_index: 0,
        predicate: PredicateKind::ImportCycle,
        binding: rule_binding("DEP-001", 3),
        proof: PredicateProof::ImportCycleCatalog {
            locator: "rules/DEP-001.toml".into(),
            verifier: VERIFIER_IMPORT_CYCLES.into(),
        },
        input: LegInput::Missing {
            detail: "no resolved base/head edges bound".into(),
        },
    }];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::Incomplete);
    assert_eq!(
        actual.entries[0].incomplete_reason,
        Some(IncompleteReason::MissingBoundInput(
            "no resolved base/head edges bound".into()
        ))
    );
    assert_eq!(actual.entries[0].measured_region, MeasuredRegion::None);
    assert_eq!(actual.native_coverage, NativeCoverageState::NotMeasured);
    assert_eq!(actual.required_incomplete, vec![0]);
}
