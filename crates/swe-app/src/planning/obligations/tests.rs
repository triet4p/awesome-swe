use super::*;
use crate::applicability::BindingsApplicability;
use crate::coverage::AxisBinding;
use crate::preview::authority::{
    AuthorityResolution, HeadDiff, Lane, LaneKind, LaneStatus, RecordProvenance, RuleContract,
};
use crate::preview::selection::{FactGrounding, FloorFacts, PredicateSignal, SelectionFacts};
use std::collections::BTreeMap;
use swe_context::scope_diff::ScopeStatus;

fn identity<T>(value: T, source: ContextSource) -> Option<Provenanced<T>> {
    Some(Provenanced { value, source })
}

fn context(paths: &[&str]) -> (GitContext, SelectionProvenance, SelectionFacts) {
    let base = RevisionId::from("base");
    let head = RevisionId::from("head");
    let view = ViewId::from("view-1");
    let paths = paths
        .iter()
        .map(|path| (*path).to_string())
        .collect::<Vec<_>>();
    let python_targets = paths
        .iter()
        .filter(|path| path.ends_with(".py"))
        .cloned()
        .collect::<Vec<_>>();
    let git = GitContext {
        repository: identity(RepositoryId::from("repo-1"), ContextSource::GitMetadata),
        worktree: identity(WorktreeId::from("worktree-1"), ContextSource::GitWorktree),
        view: identity(view.clone(), ContextSource::Caller),
        base: identity(base.clone(), ContextSource::PreviewAuthority),
        head: identity(head.clone(), ContextSource::PreviewAuthority),
        scope_ref: None,
        changed_set: ChangedSetEvidence::Complete {
            paths: paths.clone(),
            path_statuses: paths
                .iter()
                .cloned()
                .map(|path| (path, ScopeStatus::Modified))
                .collect(),
            source: ChangeSetSource::GitTreeDiff,
            base: base.clone(),
            head: head.clone(),
            view: Some(view.clone()),
        },
    };
    let provenance = SelectionProvenance {
        view: Some(view),
        base: Some(base),
        head: Some(head),
    };
    let selection = SelectionFacts {
        grounding: FactGrounding::RealEmpty,
        changed_paths: paths,
        python_targets: python_targets.clone(),
        applicability: BindingsApplicability::new(!python_targets.is_empty(), false),
        catalog_effective: true,
        pin_effective: true,
        predicate_signal: PredicateSignal::NoSignal,
        ..SelectionFacts::default()
    };
    (git, provenance, selection)
}

fn rule(
    id: &str,
    kind: &str,
    trigger: &[&str],
    include: &[&str],
    required: bool,
    severity: &str,
) -> RecordProvenance {
    RecordProvenance {
        locator: format!("rules/{id}.toml"),
        rule_id: id.to_string(),
        verifier: format!("verify-{id}"),
        precedence: "project".to_string(),
        version: 2,
        severity: severity.to_string(),
        contract: RuleContract {
            kind: kind.to_string(),
            status: "active".to_string(),
            trigger: trigger.iter().map(|value| (*value).to_string()).collect(),
            applies_include: include.iter().map(|value| (*value).to_string()).collect(),
            applies_exclude: Vec::new(),
            gate: Some("pre-commit".into()),
            required,
            consumer: Some("check-runner".into()),
        },
    }
}

fn embedded_rule(name: &str) -> RecordProvenance {
    let (locator, source) = swe_registry::embedded_catalog()
        .iter()
        .find(|(locator, _)| *locator == name)
        .expect("embedded rule exists");
    let record = swe_registry::parse_record((*locator).to_string(), source)
        .record
        .expect("embedded rule parses");
    RecordProvenance {
        locator: format!("rules/{locator}"),
        rule_id: record.id.clone(),
        verifier: record.verifier.clone(),
        precedence: record.precedence.as_str().to_string(),
        version: record.version,
        severity: record.binding.severity.clone(),
        contract: RuleContract {
            kind: record.kind.as_str().to_string(),
            status: record.status.as_str().to_string(),
            trigger: record.trigger.clone(),
            applies_include: record.applies.include.clone(),
            applies_exclude: record.applies.exclude.clone(),
            gate: record.binding.gate.clone(),
            required: record.binding.required,
            consumer: record.consumer.clone(),
        },
    }
}

fn lane(kind: LaneKind, status: LaneStatus) -> Lane {
    Lane {
        kind,
        status,
        effective: Some("resolved".into()),
        locator: Some(format!("source/{kind:?}")),
        revision: Some("base".into()),
        digest: None,
        rejected_proposals: Vec::new(),
        reasons: Vec::new(),
    }
}

fn authority(records: Vec<RecordProvenance>) -> AuthorityResolution {
    AuthorityResolution {
        mode: "base_head",
        base_oid: Some("base".into()),
        head_oid: Some("head".into()),
        scope_ref: None,
        lanes: BTreeMap::from([
            (
                LaneKind::Catalog,
                lane(LaneKind::Catalog, LaneStatus::Effective),
            ),
            (LaneKind::Pin, lane(LaneKind::Pin, LaneStatus::Effective)),
            (
                LaneKind::Policy,
                lane(LaneKind::Policy, LaneStatus::Effective),
            ),
            (
                LaneKind::Scope,
                lane(LaneKind::Scope, LaneStatus::NotSelected),
            ),
        ]),
        records,
        proposal_records: Vec::new(),
        catalog_locators: Vec::new(),
        precedence: None,
        expected_ruff_version: Some("1.0".into()),
        lock_status: Some("matched".into()),
        floor: None,
        floor_pins: None,
        floor_summary: None,
        floor_pin_summary: None,
        expected_bindings: Vec::new(),
        head_diff: None,
        conflicts: Vec::new(),
        rejected_proposals: Vec::new(),
        grants_protected_gate: false,
    }
}

fn derive_for<'a>(
    authority: &'a AuthorityResolution,
    selection: &'a SelectionFacts,
    provenance: &'a SelectionProvenance,
    git: &'a GitContext,
    caller_due: &'a [CallerDueObligation],
) -> ObligationLedger {
    derive(LedgerRequest {
        authority,
        selection,
        selection_provenance: provenance,
        git,
        caller: CallerIdentity::default(),
        caller_due,
    })
}

#[test]
fn base_rules_stay_required_when_head_proposes_a_downgrade() {
    let (git, provenance, mut selection) = context(&["rules/SUP-001.toml", "sample.py"]);
    selection.predicate_signal = PredicateSignal::BroadSuppressionToken;
    let mut authority = authority(vec![rule(
        "SUP-001",
        "hard",
        &["python"],
        &["**/*.py"],
        true,
        "error",
    )]);
    authority.head_diff = Some(HeadDiff {
        base_oid: "base".into(),
        head_oid: "head".into(),
        changed_paths: vec!["rules/SUP-001.toml".into(), "sample.py".into()],
        protected_proposals: vec!["rules/SUP-001.toml".into()],
        profile_proposals: Vec::new(),
        non_drop_reason: "head is proposal only".into(),
        rejected_proposals: Vec::new(),
    });

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[]);
    let base_rule = ledger
        .obligations
        .iter()
        .find(|item| item.rule_id.as_deref() == Some("SUP-001"))
        .expect("base rule remains present");
    assert_eq!(base_rule.source.kind, SourceKind::BaseAuthority);
    assert_eq!(base_rule.source.revision, Some(RevisionId::from("base")));
    assert_eq!(base_rule.class, ObligationClass::Required);
    assert_eq!(base_rule.applicability, Applicability::Applicable);
    let head_proposal = ledger
        .obligations
        .iter()
        .find(|item| item.source.kind == SourceKind::HeadProposal)
        .expect("head proposal is listed separately");
    assert_eq!(head_proposal.class, ObligationClass::Advisory);
    assert_eq!(head_proposal.rule_id, None);
    assert_eq!(
        head_proposal.source.revision,
        Some(RevisionId::from("head"))
    );
    assert_eq!(
        ledger.contract_facts[0].predicate_signal,
        PredicateSignal::BroadSuppressionToken
    );
}

#[test]
fn stale_view_and_dirty_hints_do_not_prove_applicability() {
    let (mut git, mut provenance, mut selection) = context(&["sample.py"]);
    let authority = authority(vec![rule(
        "SUP-001",
        "hard",
        &["python"],
        &["**/*.py"],
        true,
        "error",
    )]);
    git.view = identity(ViewId::from("view-current"), ContextSource::Caller);
    git.changed_set = ChangedSetEvidence::Hint {
        paths: vec!["sample.py".into()],
        source: ChangeHintSource::DirtyWorktree,
        view: Some(ViewId::from("view-old")),
    };
    provenance.view = Some(ViewId::from("view-old"));
    selection.changed_paths = vec!["sample.py".into()];

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[]);
    let rule = ledger
        .obligations
        .iter()
        .find(|item| item.rule_id.as_deref() == Some("SUP-001"))
        .expect("base rule remains listed");
    assert_eq!(rule.applicability, Applicability::Unknown);
    assert_eq!(rule.class, ObligationClass::Required);
    assert!(matches!(
        ledger.changed_set,
        LedgerChangedSet::HintIgnored { .. }
    ));
    assert!(
        ledger
            .unresolved
            .iter()
            .any(|part| part.reason == UnresolvedReason::StaleSelection)
    );
    assert!(
        ledger
            .unresolved
            .iter()
            .any(|part| part.reason == UnresolvedReason::HintIsNotComplete)
    );
}

#[test]
fn docs_only_marks_only_proven_file_scoped_rules_not_applicable() {
    let (git, provenance, selection) = context(&["README.md"]);
    let authority = authority(vec![
        rule("PY-001", "hard", &["python"], &["**/*.py"], true, "error"),
        rule("RS-001", "hard", &["rust"], &["**/*.rs"], true, "error"),
        rule("ALL-001", "hard", &["repository"], &["**"], true, "error"),
    ]);

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[]);
    let applicability = |id| {
        ledger
            .obligations
            .iter()
            .find(|item| item.rule_id.as_deref() == Some(id))
            .map(|item| (item.applicability, item.class))
            .expect("rule is retained in ledger")
    };
    assert_eq!(
        applicability("PY-001"),
        (Applicability::NotApplicable, ObligationClass::Required)
    );
    assert_eq!(
        applicability("RS-001"),
        (Applicability::NotApplicable, ObligationClass::Required)
    );
    assert_eq!(
        applicability("ALL-001"),
        (Applicability::Applicable, ObligationClass::Required)
    );
}

#[test]
fn caller_supplied_due_obligation_survives_a_real_empty_change_set() {
    let (git, provenance, selection) = context(&[]);
    let authority = authority(Vec::new());
    let due = CallerDueObligation {
        due: true,
        rule_id: Some("OLD-001".into()),
        version: Some(3),
        locator: "caller/previous-ledger".into(),
        view: Some(ViewId::from("prior-view")),
        candidate: Some(RevisionId::from("prior-head")),
        scope: ObligationScope::Targets(vec!["sample.py".into()]),
        applicability: Applicability::Applicable,
        class: ObligationClass::Required,
        consumer: Consumer {
            gate: Some("release".into()),
            delegated_to: Some("prior-consumer".into()),
        },
        deadline: "before-merge".into(),
    };

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[due]);
    let carried = ledger
        .obligations
        .iter()
        .find(|item| item.rule_id.as_deref() == Some("OLD-001"))
        .expect("still-due caller obligation is retained");
    assert_eq!(carried.source.kind, SourceKind::CallerSupplied);
    assert_eq!(carried.view, Some(ViewId::from("prior-view")));
    assert_eq!(carried.candidate, Some(RevisionId::from("prior-head")));
    assert_eq!(
        carried.deadline,
        Deadline::CallerDefined("before-merge".into())
    );
    assert!(matches!(
        ledger.changed_set,
        LedgerChangedSet::Complete { ref paths, .. } if paths.is_empty()
    ));
}

#[test]
fn missing_changed_set_is_unknown_while_real_empty_is_not_applicable() {
    let (mut git, provenance, mut selection) = context(&[]);
    let authority = authority(vec![rule(
        "PY-001",
        "hard",
        &["python"],
        &["**/*.py"],
        true,
        "error",
    )]);
    let empty = derive_for(&authority, &selection, &provenance, &git, &[]);
    assert_eq!(
        empty
            .obligations
            .iter()
            .find(|item| item.rule_id.as_deref() == Some("PY-001"))
            .unwrap()
            .applicability,
        Applicability::NotApplicable
    );

    git.changed_set = ChangedSetEvidence::Missing;
    selection.grounding = FactGrounding::MissingData;
    let missing = derive_for(&authority, &selection, &provenance, &git, &[]);
    assert_eq!(
        missing
            .obligations
            .iter()
            .find(|item| item.rule_id.as_deref() == Some("PY-001"))
            .unwrap()
            .applicability,
        Applicability::Unknown
    );
    assert!(matches!(missing.changed_set, LedgerChangedSet::Missing));
}

#[test]
fn work_and_attempt_ids_are_copied_only_from_caller_context() {
    let (git, provenance, selection) = context(&[]);
    let authority = authority(Vec::new());
    let base = derive_for(&authority, &selection, &provenance, &git, &[]);
    assert_eq!(base.identity.work_id, None);
    assert_eq!(base.identity.attempt_id, None);

    let bound = derive(LedgerRequest {
        authority: &authority,
        selection: &selection,
        selection_provenance: &provenance,
        git: &git,
        caller: CallerIdentity {
            work_id: Some(WorkId::from("work-7")),
            attempt_id: Some(AttemptId::from("attempt-2")),
        },
        caller_due: &[],
    });
    assert_eq!(bound.identity.work_id, Some(WorkId::from("work-7")));
    assert_eq!(
        bound.identity.attempt_id,
        Some(AttemptId::from("attempt-2"))
    );
}

#[test]
fn actual_dep002_keeps_cargo_targets_in_cargo_only_and_mixed_changes() {
    let dependency_rule = embedded_rule("DEP-002.toml");
    assert_eq!(dependency_rule.contract.trigger, vec!["python", "cargo"]);

    let (git, provenance, selection) = context(&["Cargo.toml"]);
    let authority = authority(vec![dependency_rule.clone()]);
    let cargo_only = derive_for(&authority, &selection, &provenance, &git, &[]);
    let cargo_obligation = cargo_only
        .obligations
        .iter()
        .find(|item| item.rule_id.as_deref() == Some("DEP-002"))
        .expect("required mixed-language rule remains present");
    assert_eq!(cargo_obligation.class, ObligationClass::Required);
    assert_eq!(cargo_obligation.applicability, Applicability::Applicable);
    assert!(matches!(
        &cargo_obligation.scope,
        ObligationScope::Targets(paths) if paths == &["Cargo.toml"]
    ));

    let (git, provenance, selection) = context(&["Cargo.toml", "sample.py"]);
    let mixed = derive_for(&authority, &selection, &provenance, &git, &[]);
    let mixed_obligation = mixed
        .obligations
        .iter()
        .find(|item| item.rule_id.as_deref() == Some("DEP-002"))
        .expect("mixed-language rule remains present");
    assert_eq!(mixed_obligation.applicability, Applicability::Applicable);
    assert!(matches!(
        &mixed_obligation.scope,
        ObligationScope::Targets(paths)
            if paths.contains(&"Cargo.toml".to_string())
                && paths.contains(&"sample.py".to_string())
    ));
}

#[test]
fn declared_rust_and_cpp_floor_axes_remain_distinct_required_obligations() {
    let (git, provenance, mut selection) = context(&["Cargo.toml", "src/lib.rs"]);
    let mut suppression = rule("SUP-001", "hard", &["python"], &["**/*.py"], true, "error");
    suppression.verifier = swe_registry::VERIFIER_SUPPRESSION.into();
    selection.declared_languages =
        std::collections::BTreeSet::from(["rust".to_string(), "cpp".to_string()]);
    selection.floors.insert(
        "rust".into(),
        FloorFacts {
            declared: true,
            floor_bound: false,
            floor_detail: Some("rust floor binding absent".into()),
            stage_mapping: None,
        },
    );
    selection.floors.insert(
        "cpp".into(),
        FloorFacts {
            declared: true,
            floor_bound: true,
            floor_detail: None,
            stage_mapping: None,
        },
    );
    selection.axis_bindings.insert(
        "rust:SUP-001".into(),
        AxisBinding {
            valid: false,
            detail: Some("rust suppression binding invalid".into()),
        },
    );
    selection.axis_bindings.insert(
        "cpp:SUP-001".into(),
        AxisBinding {
            valid: true,
            detail: None,
        },
    );
    let authority = authority(vec![suppression]);

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[]);
    let suppression_axes = ledger
        .obligations
        .iter()
        .filter(|item| {
            item.axis
                .as_ref()
                .is_some_and(|axis| axis.rule_id == "SUP-001")
        })
        .collect::<Vec<_>>();
    assert_eq!(suppression_axes.len(), 2);
    assert!(suppression_axes.iter().all(|item| {
        item.class == ObligationClass::Required
            && item.source.kind == SourceKind::BaseAuthority
            && item.axis.is_some()
    }));
    assert!(suppression_axes.iter().any(|item| {
        item.axis
            .as_ref()
            .is_some_and(|axis| axis.language == "rust")
    }));
    assert!(suppression_axes.iter().any(|item| {
        item.axis
            .as_ref()
            .is_some_and(|axis| axis.language == "cpp")
    }));
    let rust_suppression_axis = KnowledgeDomain::FloorAxis {
        language: "rust".into(),
        rule_id: "SUP-001".into(),
        verifier: swe_registry::VERIFIER_SUPPRESSION.into(),
    };
    assert!(ledger.unresolved.iter().any(|part| {
        part.domain == rust_suppression_axis
            && part.reason == UnresolvedReason::MissingBinding
            && part.detail == "rust suppression binding invalid"
    }));
}

#[test]
fn missing_python_target_from_changed_file_is_unknown_not_not_applicable() {
    let (git, provenance, mut selection) = context(&["sample.py"]);
    selection.python_targets.clear();
    selection.applicability.python_targets = false;
    let authority = authority(vec![rule(
        "SUP-001",
        "hard",
        &["python"],
        &["**/*.py"],
        true,
        "error",
    )]);

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[]);
    let rule = ledger
        .obligations
        .iter()
        .find(|item| item.rule_id.as_deref() == Some("SUP-001"))
        .expect("required Python rule remains present");
    assert_eq!(rule.class, ObligationClass::Required);
    assert_eq!(rule.applicability, Applicability::Unknown);
    assert!(matches!(
        ledger.changed_set,
        LedgerChangedSet::UntrustedComplete {
            ref python_targets,
            ..
        } if python_targets.is_empty()
    ));
    assert!(
        ledger
            .unresolved
            .iter()
            .any(|part| part.reason == UnresolvedReason::SelectionMismatch)
    );
}

#[test]
fn deleted_python_path_is_not_a_status_sensitive_target() {
    let (mut git, provenance, mut selection) = context(&["removed.py"]);
    selection.python_targets.clear();
    selection.applicability.python_targets = false;
    if let ChangedSetEvidence::Complete { path_statuses, .. } = &mut git.changed_set {
        path_statuses.insert("removed.py".into(), ScopeStatus::Deleted);
    }
    let authority = authority(vec![rule(
        "SUP-001",
        "hard",
        &["python"],
        &["**/*.py"],
        true,
        "error",
    )]);

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[]);
    let rule = ledger
        .obligations
        .iter()
        .find(|item| item.rule_id.as_deref() == Some("SUP-001"))
        .expect("required Python rule remains in the ledger");
    assert_eq!(rule.applicability, Applicability::NotApplicable);
    assert!(matches!(
        ledger.changed_set,
        LedgerChangedSet::Complete {
            ref python_targets,
            ref path_statuses,
            ..
        } if python_targets.is_empty()
            && path_statuses["removed.py"] == ScopeStatus::Deleted
    ));
}

#[test]
fn doc005_preserves_registered_schema_domain_and_unchanged_due_target() {
    let (git, provenance, selection) = context(&["schemas/changed.json"]);
    let authority = authority(vec![embedded_rule("DOC-005.toml")]);
    let due = CallerDueObligation {
        due: true,
        rule_id: Some("DOC-005".into()),
        version: Some(1),
        locator: "caller/base-schema-registration".into(),
        view: Some(ViewId::from("prior-view")),
        candidate: Some(RevisionId::from("prior-head")),
        scope: ObligationScope::Targets(vec!["schemas/registered-unchanged.json".into()]),
        applicability: Applicability::Applicable,
        class: ObligationClass::Required,
        consumer: Consumer {
            gate: Some("CI".into()),
            delegated_to: Some("schema-description".into()),
        },
        deadline: "before-execution".into(),
    };

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[due]);
    let rule = ledger
        .obligations
        .iter()
        .find(|item| {
            item.rule_id.as_deref() == Some("DOC-005")
                && item.source.kind == SourceKind::BaseAuthority
        })
        .expect("base schema rule remains required");
    assert_eq!(rule.class, ObligationClass::Required);
    assert_eq!(rule.applicability, Applicability::Unknown);
    assert_eq!(
        rule.scope,
        ObligationScope::Domain(KnowledgeDomain::BaseRegisteredSchemas)
    );
    assert!(ledger.unresolved.iter().any(|part| {
        part.domain == KnowledgeDomain::BaseRegisteredSchemas
            && part.reason == UnresolvedReason::RegisteredTargetsUnavailable
            && part.detail.contains("including unchanged artifacts")
    }));
    assert!(ledger.obligations.iter().any(|item| {
        item.source.kind == SourceKind::CallerSupplied
            && matches!(
                &item.scope,
                ObligationScope::Targets(paths)
                    if paths == &["schemas/registered-unchanged.json"]
            )
    }));
}

#[test]
fn tst006_includes_text_targets_despite_python_trigger() {
    let (git, provenance, selection) = context(&["tests/test_stage.txt"]);
    let authority = authority(vec![embedded_rule("TST-006.toml")]);

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[]);
    let stage = ledger
        .obligations
        .iter()
        .find(|item| item.rule_id.as_deref() == Some("TST-006"))
        .expect("required stage-mapping rule remains present");
    assert_eq!(stage.class, ObligationClass::Required);
    assert_eq!(stage.applicability, Applicability::Applicable);
    assert!(matches!(
        &stage.scope,
        ObligationScope::Targets(paths) if paths == &["tests/test_stage.txt"]
    ));
}

#[test]
fn scope_ref_is_kept_independent_from_head_candidate() {
    let (mut git, provenance, mut selection) = context(&["sample.py"]);
    let scope_ref = ScopeRefId::from("refs/scopes/task");
    git.scope_ref = identity(scope_ref.clone(), ContextSource::Caller);
    let mut authority = authority(vec![rule(
        "SUP-001",
        "hard",
        &["python"],
        &["**/*.py"],
        true,
        "error",
    )]);
    authority.scope_ref = Some("refs/scopes/task".into());
    authority.lanes.insert(
        LaneKind::Scope,
        Lane {
            kind: LaneKind::Scope,
            status: LaneStatus::Effective,
            effective: Some("approved scope".into()),
            locator: Some(".swe/scope.toml".into()),
            revision: Some("scope-commit".into()),
            digest: None,
            rejected_proposals: Vec::new(),
            reasons: Vec::new(),
        },
    );
    selection.scope_requested = true;
    selection.applicability.scope_requested = true;

    let ledger = derive_for(&authority, &selection, &provenance, &git, &[]);
    let scope = ledger
        .obligations
        .iter()
        .find(|item| item.source.kind == SourceKind::ScopeReference)
        .expect("scope reference obligation is separate");
    assert_eq!(scope.source.scope_ref, Some(scope_ref));
    assert_eq!(
        scope.source.revision,
        Some(RevisionId::from("scope-commit"))
    );
    assert_eq!(scope.candidate, Some(RevisionId::from("head")));
    assert_eq!(
        ledger.identity.base.as_ref().unwrap().value,
        RevisionId::from("base")
    );
    assert_eq!(
        ledger.identity.scope_ref.as_ref().unwrap().value,
        ScopeRefId::from("refs/scopes/task")
    );
}
