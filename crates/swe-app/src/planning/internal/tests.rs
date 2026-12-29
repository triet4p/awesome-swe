use super::*;
use crate::planning::obligations::{
    Consumer, ContextSource, Deadline, KnowledgeDomain, LedgerChangedSet, LedgerPhase, Obligation,
    ObligationLedger, ObligationSource, Provenanced, RepositoryId, RevisionId, SourceKind, ViewId,
    WorktreeId,
};
use swe_check::import_cycles::ImportEdge;
use swe_check::suppression::ChangedLineRange;
use swe_model::RunStatus;

const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const HEAD: &str = "hhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhh";
const VIEW: &str = "view-bound";

fn candidate(base: &str, head: &str, view: &str) -> BoundCandidate {
    BoundCandidate {
        base: RevisionId::from(base),
        head: RevisionId::from(head),
        view: ViewId::from(view),
    }
}

fn bound() -> BoundCandidate {
    candidate(BASE, HEAD, VIEW)
}

fn rule_binding(rule_id: &str, version: u64) -> RuleBinding {
    RuleBinding {
        rule_id: rule_id.into(),
        version,
        severity: "error".into(),
    }
}

fn sup_obligation() -> Obligation {
    let bound = bound();
    Obligation {
        rule_id: Some(SUPPRESSION_RULE_ID.into()),
        version: Some(7),
        rule_kind: Some("changed-line".into()),
        axis: None,
        source: ObligationSource {
            kind: SourceKind::BaseAuthority,
            locator: "rules/SUP-001.toml".into(),
            revision: Some(bound.base.clone()),
            scope_ref: None,
        },
        view: Some(bound.view.clone()),
        candidate: Some(bound.head.clone()),
        scope: ObligationScope::Targets(vec!["src/app.py".into()]),
        applicability: Applicability::Applicable,
        class: ObligationClass::Required,
        consumer: Consumer {
            gate: Some("aw-swe-gate".into()),
            delegated_to: None,
        },
        deadline: Deadline::BeforeExecution,
        explanation: "broad suppression on changed lines".into(),
    }
}

fn cycle_obligation() -> Obligation {
    let mut obligation = sup_obligation();
    obligation.rule_id = Some("DEP-001".into());
    obligation.version = Some(3);
    obligation.rule_kind = Some("hard".into());
    obligation.source.locator = "rules/DEP-001.toml".into();
    obligation.scope = ObligationScope::Targets(vec!["src/app.py".into()]);
    obligation
}

fn ledger(obligations: Vec<Obligation>) -> ObligationLedger {
    let bound = bound();
    ObligationLedger {
        phase: LedgerPhase::BeforeExecution,
        identity: LedgerIdentity {
            repository: Some(Provenanced {
                value: RepositoryId::from("repo"),
                source: ContextSource::GitMetadata,
            }),
            worktree: Some(Provenanced {
                value: WorktreeId::from("wt"),
                source: ContextSource::GitWorktree,
            }),
            view: Some(Provenanced {
                value: bound.view.clone(),
                source: ContextSource::Caller,
            }),
            base: Some(Provenanced {
                value: bound.base.clone(),
                source: ContextSource::GitMetadata,
            }),
            head: Some(Provenanced {
                value: bound.head.clone(),
                source: ContextSource::GitMetadata,
            }),
            scope_ref: None,
            work_id: None,
            attempt_id: None,
        },
        changed_set: LedgerChangedSet::Missing,
        obligations,
        unresolved: Vec::new(),
        contract_facts: Vec::new(),
    }
}

fn suppression_leg(index: usize, files: Vec<BoundPythonFile>) -> PredicateLeg {
    PredicateLeg {
        obligation_index: index,
        predicate: PredicateKind::Suppression,
        binding: rule_binding(SUPPRESSION_RULE_ID, 7),
        proof: PredicateProof::BuiltInSuppression,
        input: LegInput::Suppression {
            candidate: bound(),
            files,
            missing_targets: Vec::new(),
            domain_targets: Vec::new(),
            domain_coverage: DomainCoverageProof::CompleteForDomain,
        },
    }
}

fn complete_graph() -> GraphCompleteness {
    GraphCompleteness {
        base: GraphSideCompleteness {
            state: GraphSideState::Complete,
            detail: None,
        },
        head: GraphSideCompleteness {
            state: GraphSideState::Complete,
            detail: None,
        },
    }
}

fn edge(from: &str, to: &str, path: &str, line: u32) -> ImportEdge {
    ImportEdge {
        from: from.into(),
        to: to.into(),
        path: path.into(),
        line,
        column: 1,
        end_line: line,
        end_column: 20,
    }
}

fn cyclic_edges() -> (Vec<ImportEdge>, Vec<ImportEdge>) {
    let base = vec![edge("b", "c", "src/b.py", 2), edge("c", "a", "src/c.py", 3)];
    let mut head = base.clone();
    head.push(edge("a", "b", "src/a.py", 5));
    (base, head)
}

fn cycle_leg(
    index: usize,
    obligation: &Obligation,
    base_edges: Vec<ImportEdge>,
    head_edges: Vec<ImportEdge>,
    completeness: GraphCompleteness,
) -> PredicateLeg {
    PredicateLeg {
        obligation_index: index,
        predicate: PredicateKind::ImportCycle,
        binding: rule_binding(
            obligation.rule_id.as_deref().unwrap(),
            obligation.version.unwrap(),
        ),
        proof: PredicateProof::ImportCycleCatalog {
            locator: obligation.source.locator.clone(),
            verifier: VERIFIER_IMPORT_CYCLES.into(),
        },
        input: LegInput::ImportCycle(BoundImportGraph {
            candidate: bound(),
            base_edges,
            head_edges,
            completeness,
        }),
    }
}

#[test]
fn suppression_finds_noqa_only_on_changed_head_lines() {
    let base = "import os  # noqa\nimport sys\n";
    let head = "import os  # noqa\nimport sys\nimport pathlib  # noqa\n";
    let files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: head.into(),
        head_ranges: vec![ChangedLineRange::new(3, 1)],
    }];
    let ledger = ledger(vec![sup_obligation()]);
    let legs = vec![suppression_leg(0, files)];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.required_incomplete, Vec::<usize>::new());
    assert!(!actual.is_incomplete());
    assert_eq!(actual.native_coverage, NativeCoverageState::NotDischarged);
    assert_eq!(actual.entries.len(), 1);
    let entry = &actual.entries[0];
    assert_eq!(entry.status, ActualStatus::ObservedFinding);
    assert_eq!(entry.obligation_index, 0);
    assert_eq!(entry.candidate, bound());
    assert_eq!(
        entry.measured_region,
        MeasuredRegion::ChangedHeadLines(vec![MeasuredFileRegion {
            path: "src/app.py".into(),
            ranges: vec![ChangedLineRange::new(3, 1)],
        }])
    );
    assert_eq!(entry.native_coverage, NativeCoverageState::NotDischarged);
    let run = entry.run.as_ref().expect("suppression_run evidence");
    assert_eq!(run.tool, crate::suppression_run::SUPPRESSION_TOOL);
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.targets, vec!["src/app.py".to_string()]);
    assert_eq!(run.rules, vec![SUPPRESSION_RULE_ID.to_string()]);

    assert_eq!(entry.findings.len(), 1);
    let finding = &entry.findings[0];
    assert_eq!(finding.obligation_index, 0);
    assert_eq!(finding.predicate, PredicateKind::Suppression);
    assert_eq!(finding.rule_id, SUPPRESSION_RULE_ID);
    assert_eq!(finding.version, 7);
    assert_eq!(finding.severity, "error");
    assert_eq!(finding.path, "src/app.py");
    assert_eq!(finding.line, 3);
    assert_eq!(finding.column, 17);
    assert_eq!(finding.candidate, bound());
    assert_eq!(
        base.matches("# noqa").count(),
        1,
        "base fixture keeps one broad suppression"
    );
}

#[test]
fn suppression_near_miss_specific_code_and_string_are_clean() {
    let head = "import os  # noqa\nimport sys  # noqa: F401\nNOTE = \"# noqa\"\n";
    let files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: head.into(),
        head_ranges: vec![ChangedLineRange::new(2, 2)],
    }];
    let ledger = ledger(vec![sup_obligation()]);
    let legs = vec![suppression_leg(0, files)];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::ObservedClean);
    assert!(actual.findings().is_empty());
    assert_eq!(actual.native_coverage, NativeCoverageState::NotDischarged);
    assert_eq!(actual.required_incomplete, Vec::<usize>::new());
    assert_eq!(
        actual.entries[0].run.as_ref().unwrap().status,
        RunStatus::Completed
    );
}

#[test]
fn missing_required_leg_elsewhere_preserves_measured_finding() {
    let files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: "import os  # noqa\n".into(),
        head_ranges: vec![ChangedLineRange::new(1, 1)],
    }];
    let ledger = ledger(vec![sup_obligation(), cycle_obligation()]);
    let legs = vec![suppression_leg(0, files)];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert!(actual.is_incomplete());
    assert_eq!(actual.required_incomplete, vec![1]);
    assert_eq!(actual.entries.len(), 2);
    assert_eq!(actual.entries[0].status, ActualStatus::ObservedFinding);
    assert_eq!(actual.findings().len(), 1);
    assert_eq!(actual.findings()[0].obligation_index, 0);
    assert_eq!(actual.entries[1].status, ActualStatus::Incomplete);
    assert_eq!(
        actual.entries[1].incomplete_reason,
        Some(IncompleteReason::MissingBoundInput(
            "no internal predicate leg bound".into()
        ))
    );
    assert!(actual.entries[1].findings.is_empty());
}

#[test]
fn other_surface_incomplete_keeps_finding_and_marks_coverage_incomplete() {
    let files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: "import os  # noqa\n".into(),
        head_ranges: vec![ChangedLineRange::new(1, 1)],
    }];
    let ledger = ledger(vec![sup_obligation(), cycle_obligation()]);
    let legs = vec![suppression_leg(0, files)];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[0, 1],
    });

    assert!(actual.is_incomplete());
    assert_eq!(actual.required_incomplete, vec![0, 1]);
    assert_eq!(actual.entries[0].status, ActualStatus::ObservedFinding);
    assert_eq!(actual.findings().len(), 1);
    assert_eq!(actual.findings()[0].obligation_index, 0);
}

#[test]
fn no_finding_attached_to_other_oid_or_view() {
    let other = candidate(BASE, "other-head-oid", "other-view");
    let mut second = sup_obligation();
    second.candidate = Some(RevisionId::from("other-head-oid"));
    second.view = Some(ViewId::from("other-view"));
    let ledger = ledger(vec![sup_obligation(), second]);
    let bound_files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: "import os  # noqa\n".into(),
        head_ranges: vec![ChangedLineRange::new(1, 1)],
    }];
    let legs = vec![
        suppression_leg(0, bound_files.clone()),
        suppression_leg(1, bound_files),
    ];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.required_incomplete, vec![1]);
    assert_eq!(actual.entries[0].status, ActualStatus::ObservedFinding);
    assert_eq!(actual.entries[1].status, ActualStatus::Incomplete);
    assert!(matches!(
        actual.entries[1].incomplete_reason,
        Some(IncompleteReason::IdentityMismatch(_))
    ));
    assert!(actual.entries[1].findings.is_empty());
    assert!(actual.entries[1].run.is_none());
    assert_eq!(actual.findings().len(), 1);
    assert_eq!(actual.findings()[0].obligation_index, 0);
    assert_eq!(actual.findings()[0].candidate, bound());
    assert_ne!(actual.findings()[0].candidate.head, other.head);
}

#[test]
fn ledger_identity_mismatch_blocks_every_predicate() {
    let ledger = ledger(vec![sup_obligation()]);
    let files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: "import os  # noqa\n".into(),
        head_ranges: vec![ChangedLineRange::new(1, 1)],
    }];
    let legs = vec![suppression_leg(0, files)];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: candidate(BASE, "different-head", VIEW),
        legs: &legs,
        other_incomplete: &[],
    });

    assert!(actual.findings().is_empty());
    assert_eq!(actual.entries[0].status, ActualStatus::Incomplete);
    assert!(matches!(
        actual.entries[0].incomplete_reason,
        Some(IncompleteReason::IdentityMismatch(_))
    ));
    assert_eq!(actual.required_incomplete, vec![0]);
    assert_eq!(actual.native_coverage, NativeCoverageState::NotMeasured);
}

#[test]
fn input_from_another_candidate_cannot_be_relabeled_to_match_ledger() {
    let ledger = ledger(vec![sup_obligation(), cycle_obligation()]);
    let mut sup_leg = suppression_leg(
        0,
        vec![BoundPythonFile {
            path: "src/app.py".into(),
            content: "import os  # noqa\n".into(),
            head_ranges: vec![ChangedLineRange::new(1, 1)],
        }],
    );
    let LegInput::Suppression {
        candidate: sup_candidate,
        ..
    } = &mut sup_leg.input
    else {
        panic!("suppression input");
    };
    *sup_candidate = candidate(BASE, "other-head", VIEW);

    let (base, head) = cyclic_edges();
    let mut cycle_leg = cycle_leg(1, &ledger.obligations[1], base, head, complete_graph());
    let LegInput::ImportCycle(graph) = &mut cycle_leg.input else {
        panic!("cycle input");
    };
    graph.candidate = candidate(BASE, HEAD, "other-view");

    let legs = vec![sup_leg, cycle_leg];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert!(actual.findings().is_empty());
    assert_eq!(actual.required_incomplete, vec![0, 1]);
    for entry in &actual.entries {
        assert_eq!(entry.status, ActualStatus::Incomplete);
        assert!(matches!(
            entry.incomplete_reason,
            Some(IncompleteReason::IdentityMismatch(_))
        ));
        assert!(entry.run.is_none());
    }
}

#[test]
fn rule_and_version_mismatch_is_unsupported_without_findings() {
    let ledger = ledger(vec![sup_obligation()]);
    let files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: "import os  # noqa\n".into(),
        head_ranges: vec![ChangedLineRange::new(1, 1)],
    }];
    let mut leg = suppression_leg(0, files);
    leg.binding.version = 6;
    let legs = vec![leg];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::Unsupported);
    assert_eq!(
        actual.entries[0].unsupported_reason,
        Some(UnsupportedReason::VersionMismatch {
            expected: Some(7),
            got: 6,
        })
    );
    assert!(actual.findings().is_empty());
    assert_eq!(actual.required_incomplete, vec![0]);
}

#[test]
fn partial_bound_input_keeps_findings_and_marks_incomplete() {
    let mut obligation = sup_obligation();
    obligation.scope = ObligationScope::Targets(vec!["src/app.py".into(), "src/unbound.py".into()]);
    let ledger = ledger(vec![obligation]);
    let files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: "import os  # noqa\n".into(),
        head_ranges: vec![ChangedLineRange::new(1, 1)],
    }];
    let mut leg = suppression_leg(0, files);
    if let LegInput::Suppression {
        missing_targets, ..
    } = &mut leg.input
    {
        missing_targets.push("src/unbound.py".into());
    }
    let legs = vec![leg];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::Incomplete);
    assert_eq!(actual.findings().len(), 1);
    assert_eq!(actual.findings()[0].path, "src/app.py");
    match &actual.entries[0].incomplete_reason {
        Some(IncompleteReason::PartialCoverage(errors)) => {
            assert!(errors.iter().any(|err| err.contains("src/unbound.py")));
        }
        other => panic!("expected partial coverage, got {other:?}"),
    }
    assert_eq!(
        actual.entries[0].run.as_ref().unwrap().status,
        RunStatus::Failed
    );
    assert_eq!(actual.required_incomplete, vec![0]);
}

#[test]
fn domain_scope_without_coverage_proof_never_clean() {
    let mut obligation = sup_obligation();
    obligation.scope = ObligationScope::Domain(KnowledgeDomain::PythonTargets);
    let ledger = ledger(vec![obligation]);
    let mut leg = suppression_leg(
        0,
        vec![BoundPythonFile {
            path: "src/app.py".into(),
            content: "import os\n".into(),
            head_ranges: vec![ChangedLineRange::new(1, 1)],
        }],
    );
    if let LegInput::Suppression {
        domain_coverage, ..
    } = &mut leg.input
    {
        *domain_coverage = DomainCoverageProof::Unproven;
    }
    let legs = vec![leg];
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
    assert!(actual.findings().is_empty());
    assert_eq!(actual.native_coverage, NativeCoverageState::NotMeasured);
    assert_eq!(actual.required_incomplete, vec![0]);
}

#[test]
fn domain_scope_with_declared_complete_targets_can_be_clean() {
    let mut obligation = sup_obligation();
    obligation.scope = ObligationScope::Domain(KnowledgeDomain::PythonTargets);
    let ledger = ledger(vec![obligation]);
    let mut leg = suppression_leg(
        0,
        vec![BoundPythonFile {
            path: "src/app.py".into(),
            content: "import os\n".into(),
            head_ranges: vec![ChangedLineRange::new(1, 1)],
        }],
    );
    if let LegInput::Suppression {
        domain_targets,
        domain_coverage,
        ..
    } = &mut leg.input
    {
        domain_targets.push("src/app.py".into());
        *domain_coverage = DomainCoverageProof::CompleteForDomain;
    }
    let legs = vec![leg];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert_eq!(actual.entries[0].status, ActualStatus::ObservedClean);
    assert_eq!(actual.required_incomplete, Vec::<usize>::new());
}

mod cycle;

#[test]
fn leg_for_not_applicable_or_out_of_range_obligation_is_not_attached() {
    let mut skipped = sup_obligation();
    skipped.applicability = Applicability::NotApplicable;
    let ledger = ledger(vec![skipped]);
    let files = vec![BoundPythonFile {
        path: "src/app.py".into(),
        content: "import os  # noqa\n".into(),
        head_ranges: vec![ChangedLineRange::new(1, 1)],
    }];
    let legs = vec![suppression_leg(0, files.clone()), suppression_leg(9, files)];
    let actual = derive(InternalRequest {
        ledger: &ledger,
        candidate: bound(),
        legs: &legs,
        other_incomplete: &[],
    });

    assert!(actual.entries.is_empty());
    assert!(actual.findings().is_empty());
    assert_eq!(
        actual.ignored_legs,
        vec![
            IgnoredLeg {
                obligation_index: 0,
                predicate: PredicateKind::Suppression,
                reason: IgnoredLegReason::ObligationNotApplicable,
            },
            IgnoredLeg {
                obligation_index: 9,
                predicate: PredicateKind::Suppression,
                reason: IgnoredLegReason::OutOfRange,
            },
        ]
    );
}
