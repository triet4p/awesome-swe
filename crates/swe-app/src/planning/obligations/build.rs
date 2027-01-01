use std::collections::BTreeSet;

use swe_context::scope_diff::ScopeStatus;

use crate::applicability;
use crate::preview::authority::{
    AuthorityResolution, LaneKind, LaneStatus, RecordProvenance, RuleContract,
};
use crate::preview::selection::{FactGrounding, SelectionFacts};

use super::axes::add_floor_axis_obligations;
use super::carry::{add_caller_due, add_head_proposals, add_missing_bindings, lane_source};
use super::types::*;

/// Build the obligation ledger from already-resolved typed facts.
/// This function does not call Git, adapters, consumers, or serializers.
pub fn derive(request: LedgerRequest<'_>) -> ObligationLedger {
    let mut unresolved = Vec::new();
    let authority_matches = authority_matches_context(
        request.authority,
        request.selection_provenance,
        request.git,
        &mut unresolved,
    );
    let complete_paths = verified_complete_paths(
        request.selection,
        request.selection_provenance,
        request.git,
        authority_matches,
        &mut unresolved,
    );
    let known_selection = complete_paths.is_some();
    unresolved.extend(
        request
            .selection
            .authority_gaps
            .iter()
            .map(|detail| UnresolvedPart {
                domain: KnowledgeDomain::CatalogAuthority,
                source: None,
                reason: UnresolvedReason::AuthorityGap,
                detail: detail.clone(),
            }),
    );
    let changed_set = changed_set_state(request.git, request.selection, known_selection);
    let candidate = request
        .git
        .head
        .as_ref()
        .map(|identity| identity.value.clone());
    let view = request
        .git
        .view
        .as_ref()
        .map(|identity| identity.value.clone());
    let mut obligations = Vec::new();

    for record in &request.authority.records {
        obligations.push(record_obligation(
            record,
            request.authority,
            request.selection,
            known_selection,
            view.clone(),
            candidate.clone(),
            SourceKind::BaseAuthority,
            &mut unresolved,
        ));
    }
    for record in &request.authority.proposal_records {
        obligations.push(record_obligation(
            record,
            request.authority,
            request.selection,
            false,
            view.clone(),
            candidate.clone(),
            SourceKind::LocalProposal,
            &mut unresolved,
        ));
    }

    add_lane_obligations(
        request.authority,
        request.selection,
        known_selection,
        view.clone(),
        candidate.clone(),
        &mut obligations,
        &mut unresolved,
    );
    add_floor_axis_obligations(
        request.authority,
        request.selection,
        known_selection,
        view.clone(),
        candidate.clone(),
        &mut obligations,
        &mut unresolved,
    );
    add_head_proposals(
        request.authority,
        known_selection,
        view.clone(),
        candidate.clone(),
        &mut obligations,
    );
    add_missing_bindings(
        request.authority,
        request.selection,
        view.clone(),
        candidate.clone(),
        &mut obligations,
        &mut unresolved,
    );
    add_caller_due(request.caller_due, &mut obligations);

    obligations.sort_by(|a, b| {
        (&a.source.kind, &a.source.locator, &a.rule_id, &a.version).cmp(&(
            &b.source.kind,
            &b.source.locator,
            &b.rule_id,
            &b.version,
        ))
    });
    unresolved
        .sort_by(|a, b| (&a.domain, &a.reason, &a.detail).cmp(&(&b.domain, &b.reason, &b.detail)));
    unresolved.dedup();

    ObligationLedger {
        phase: LedgerPhase::BeforeExecution,
        identity: LedgerIdentity {
            repository: request.git.repository.clone(),
            worktree: request.git.worktree.clone(),
            view: request.git.view.clone(),
            base: request.git.base.clone(),
            head: request.git.head.clone(),
            scope_ref: request.git.scope_ref.clone(),
            work_id: request.caller.work_id,
            attempt_id: request.caller.attempt_id,
        },
        changed_set,
        obligations,
        unresolved,
        contract_facts: vec![PreviewContractFact {
            predicate_signal: request.selection.predicate_signal,
        }],
    }
}

fn authority_matches_context(
    authority: &AuthorityResolution,
    selection: &SelectionProvenance,
    git: &GitContext,
    unresolved: &mut Vec<UnresolvedPart>,
) -> bool {
    let base = git.base.as_ref().map(|identity| identity.value.0.as_str());
    let head = git.head.as_ref().map(|identity| identity.value.0.as_str());
    let scope_ref = git
        .scope_ref
        .as_ref()
        .map(|identity| identity.value.0.as_str());
    let mut matches = true;
    for (name, expected, actual) in [
        ("base", authority.base_oid.as_deref(), base),
        ("head", authority.head_oid.as_deref(), head),
        ("scope_ref", authority.scope_ref.as_deref(), scope_ref),
    ] {
        if expected != actual {
            matches = false;
            unresolved.push(UnresolvedPart {
                domain: if name == "scope_ref" {
                    KnowledgeDomain::ApprovedScope
                } else {
                    KnowledgeDomain::CatalogAuthority
                },
                source: None,
                reason: UnresolvedReason::IdentityMismatch,
                detail: format!("authority and Git {name} identities differ"),
            });
        }
    }
    let selection_matches = selection.base.as_ref().map(|id| id.0.as_str()) == base
        && selection.head.as_ref().map(|id| id.0.as_str()) == head
        && selection.view.as_ref() == git.view.as_ref().map(|identity| &identity.value);
    if !selection_matches {
        matches = false;
        unresolved.push(UnresolvedPart {
            domain: KnowledgeDomain::ChangedPaths,
            source: None,
            reason: UnresolvedReason::StaleSelection,
            detail: "selection facts are not bound to the current view and base/head pair".into(),
        });
    }
    for (name, present) in [
        ("repository", git.repository.is_some()),
        ("worktree", git.worktree.is_some()),
        ("view", git.view.is_some()),
    ] {
        if !present {
            unresolved.push(UnresolvedPart {
                domain: KnowledgeDomain::RepositoryWide,
                source: None,
                reason: UnresolvedReason::MissingContext,
                detail: format!("Git {name} identity was not supplied"),
            });
        }
    }
    matches
}

fn verified_complete_paths<'a>(
    selection: &SelectionFacts,
    provenance: &SelectionProvenance,
    git: &'a GitContext,
    authority_matches: bool,
    unresolved: &mut Vec<UnresolvedPart>,
) -> Option<&'a [String]> {
    let ChangedSetEvidence::Complete {
        paths,
        path_statuses,
        base,
        head,
        view,
        ..
    } = &git.changed_set
    else {
        match &git.changed_set {
            ChangedSetEvidence::Missing => unresolved.push(UnresolvedPart {
                domain: KnowledgeDomain::ChangedPaths,
                source: None,
                reason: UnresolvedReason::MissingChangedSet,
                detail: "changed-set evidence is missing; empty is not proven".into(),
            }),
            ChangedSetEvidence::Hint { source, .. } => unresolved.push(UnresolvedPart {
                domain: KnowledgeDomain::ChangedPaths,
                source: None,
                reason: UnresolvedReason::HintIsNotComplete,
                detail: format!("{source:?} paths are a hint, not a complete changed set"),
            }),
            ChangedSetEvidence::Complete { .. } => unreachable!(),
        }
        return None;
    };
    let git_base = git.base.as_ref().map(|id| &id.value);
    let git_head = git.head.as_ref().map(|id| &id.value);
    let git_view = git.view.as_ref().map(|id| &id.value);
    if !authority_matches
        || Some(base) != git_base
        || Some(head) != git_head
        || view.as_ref() != git_view
    {
        unresolved.push(UnresolvedPart {
            domain: KnowledgeDomain::ChangedPaths,
            source: None,
            reason: UnresolvedReason::IdentityMismatch,
            detail: "complete changed-set provenance does not match the current base/head/view"
                .into(),
        });
        return None;
    }
    let changed_path_set = paths.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let status_path_set = path_statuses
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let expected_python_targets = paths
        .iter()
        .filter_map(|path| {
            let status = path_statuses.get(path)?;
            (path.ends_with(".py")
                && swe_policy::scope::validate_posix_path(path).is_ok()
                && matches!(
                    *status,
                    ScopeStatus::Added | ScopeStatus::Modified | ScopeStatus::TypeChanged
                ))
            .then_some(path.as_str())
        })
        .collect::<BTreeSet<_>>();
    let actual_python_targets = selection
        .python_targets
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let status_and_target_facts_match = changed_path_set.len() == paths.len()
        && changed_path_set == status_path_set
        && expected_python_targets == actual_python_targets
        && actual_python_targets.len() == selection.python_targets.len()
        && selection.applicability.python_targets == !selection.python_targets.is_empty()
        && selection.applicability.scope_requested == selection.scope_requested;
    if selection.grounding != FactGrounding::RealEmpty
        || selection.changed_paths.as_slice() != paths.as_slice()
        || !status_and_target_facts_match
    {
        unresolved.push(UnresolvedPart {
            domain: KnowledgeDomain::ChangedPaths,
            source: None,
            reason: UnresolvedReason::SelectionMismatch,
            detail: "selection facts do not match the complete Git changed set".into(),
        });
        return None;
    }
    if provenance.base.as_ref() != Some(base)
        || provenance.head.as_ref() != Some(head)
        || provenance.view.as_ref() != view.as_ref()
    {
        unresolved.push(UnresolvedPart {
            domain: KnowledgeDomain::ChangedPaths,
            source: None,
            reason: UnresolvedReason::StaleSelection,
            detail: "selection provenance differs from changed-set provenance".into(),
        });
        return None;
    }
    Some(paths)
}

fn changed_set_state(
    git: &GitContext,
    selection: &SelectionFacts,
    known: bool,
) -> LedgerChangedSet {
    match &git.changed_set {
        ChangedSetEvidence::Missing => LedgerChangedSet::Missing,
        ChangedSetEvidence::Hint {
            paths,
            source,
            view,
        } => LedgerChangedSet::HintIgnored {
            paths: paths.clone(),
            source: *source,
            view: view.clone(),
        },
        ChangedSetEvidence::Complete {
            paths,
            path_statuses,
            source,
            base,
            head,
            view,
        } if known => LedgerChangedSet::Complete {
            paths: paths.clone(),
            python_targets: selection.python_targets.clone(),
            path_statuses: path_statuses.clone(),
            source: *source,
            base: base.clone(),
            head: head.clone(),
            view: view.clone(),
        },
        ChangedSetEvidence::Complete {
            paths,
            path_statuses,
            source,
            base,
            head,
            view,
        } => LedgerChangedSet::UntrustedComplete {
            paths: paths.clone(),
            python_targets: selection.python_targets.clone(),
            path_statuses: path_statuses.clone(),
            source: *source,
            base: base.clone(),
            head: head.clone(),
            view: view.clone(),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn record_obligation(
    record: &RecordProvenance,
    authority: &AuthorityResolution,
    selection: &SelectionFacts,
    known_selection: bool,
    view: Option<ViewId>,
    candidate: Option<RevisionId>,
    source_kind: SourceKind,
    unresolved: &mut Vec<UnresolvedPart>,
) -> Obligation {
    let contract = &record.contract;
    let source_kind = if source_kind == SourceKind::BaseAuthority && authority.mode != "base_head" {
        SourceKind::LocalReference
    } else {
        source_kind
    };
    let is_authoritative = source_kind == SourceKind::BaseAuthority
        && authority.mode == "base_head"
        && authority
            .lanes
            .get(&LaneKind::Catalog)
            .is_some_and(|lane| lane.status == LaneStatus::Effective);
    let applicability = classify_rule(
        contract,
        &record.verifier,
        selection,
        known_selection && is_authoritative,
    );
    let class = if source_kind != SourceKind::BaseAuthority {
        ObligationClass::Advisory
    } else if contract.required || record.severity == "error" {
        ObligationClass::Required
    } else {
        ObligationClass::Advisory
    };
    let revision = if source_kind == SourceKind::LocalProposal {
        None
    } else if authority.mode == "base_head" {
        authority.base_oid.clone().map(RevisionId)
    } else {
        None
    };
    let source = ObligationSource {
        kind: source_kind,
        locator: record.locator.clone(),
        revision,
        scope_ref: None,
    };
    if record.verifier == swe_registry::VERIFIER_SCHEMA_DESCRIPTION
        && source_kind != SourceKind::LocalProposal
    {
        unresolved.push(UnresolvedPart {
            domain: KnowledgeDomain::BaseRegisteredSchemas,
            source: Some(source.clone()),
            reason: UnresolvedReason::RegisteredTargetsUnavailable,
            detail: "base-registered JSON schema paths, including unchanged artifacts, are not present in selection facts".into(),
        });
    }
    let scope = match applicability {
        Applicability::Applicable => {
            let paths = rule_target_paths(contract, selection);
            if paths.is_empty() {
                ObligationScope::Domain(rule_domain(contract, &record.verifier))
            } else {
                ObligationScope::Targets(paths)
            }
        }
        Applicability::NotApplicable | Applicability::Unknown => {
            ObligationScope::Domain(rule_domain(contract, &record.verifier))
        }
    };
    Obligation {
        rule_id: Some(record.rule_id.clone()),
        version: Some(record.version),
        rule_kind: Some(contract.kind.clone()),
        axis: None,
        source,
        view,
        candidate,
        scope,
        applicability,
        class,
        consumer: Consumer {
            gate: contract.gate.clone(),
            delegated_to: contract.consumer.clone(),
        },
        deadline: Deadline::BeforeExecution,
        explanation: format!(
            "catalog rule {} is retained from its supplied source",
            record.rule_id
        ),
    }
}

fn classify_rule(
    contract: &RuleContract,
    verifier: &str,
    selection: &SelectionFacts,
    known_selection: bool,
) -> Applicability {
    if contract.status != "active" {
        return Applicability::NotApplicable;
    }
    if !known_selection {
        return Applicability::Unknown;
    }
    if verifier == swe_registry::VERIFIER_SCOPE {
        return if selection.scope_requested {
            Applicability::Applicable
        } else {
            Applicability::NotApplicable
        };
    }
    if verifier == swe_registry::VERIFIER_SCHEMA_DESCRIPTION {
        return Applicability::Unknown;
    }
    if contract.applies_include.is_empty() {
        return Applicability::Unknown;
    }
    if !rule_target_paths(contract, selection).is_empty() {
        Applicability::Applicable
    } else if contract.trigger.is_empty() {
        Applicability::Unknown
    } else {
        Applicability::NotApplicable
    }
}

fn rule_target_paths(contract: &RuleContract, selection: &SelectionFacts) -> Vec<String> {
    let python_scoped = contract
        .applies_include
        .iter()
        .any(|pattern| pattern.contains(".py"));
    let non_python_scoped = contract
        .applies_include
        .iter()
        .any(|pattern| !pattern.contains(".py"));
    let mut candidates = BTreeSet::new();
    if python_scoped {
        candidates.extend(selection.python_targets.iter().cloned());
    }
    if non_python_scoped {
        candidates.extend(
            selection
                .changed_paths
                .iter()
                .filter(|path| !python_scoped || !path.ends_with(".py"))
                .cloned(),
        );
    } else if !python_scoped {
        candidates.extend(selection.changed_paths.iter().cloned());
    }
    candidates
        .into_iter()
        .filter(|path| {
            applicability::path_applies(&contract.applies_include, &contract.applies_exclude, path)
        })
        .collect()
}

fn rule_domain(contract: &RuleContract, verifier: &str) -> KnowledgeDomain {
    if verifier == swe_registry::VERIFIER_SCOPE {
        return KnowledgeDomain::ApprovedScope;
    }
    if verifier == swe_registry::VERIFIER_SCHEMA_DESCRIPTION {
        return KnowledgeDomain::BaseRegisteredSchemas;
    }
    let python_scoped = contract
        .applies_include
        .iter()
        .any(|pattern| pattern.contains(".py"));
    let non_python_scoped = contract
        .applies_include
        .iter()
        .any(|pattern| !pattern.contains(".py"));
    if python_scoped && non_python_scoped {
        KnowledgeDomain::LanguageTargets(contract.applies_include.clone())
    } else if python_scoped {
        KnowledgeDomain::PythonTargets
    } else if contract.applies_include.is_empty() {
        KnowledgeDomain::RepositoryWide
    } else {
        KnowledgeDomain::ChangedPaths
    }
}

fn add_lane_obligations(
    authority: &AuthorityResolution,
    selection: &SelectionFacts,
    known_selection: bool,
    view: Option<ViewId>,
    candidate: Option<RevisionId>,
    obligations: &mut Vec<Obligation>,
    unresolved: &mut Vec<UnresolvedPart>,
) {
    let base_mode = authority.mode == "base_head";
    for kind in [
        LaneKind::Catalog,
        LaneKind::Pin,
        LaneKind::Policy,
        LaneKind::Scope,
    ] {
        let Some(lane) = authority.lanes.get(&kind) else {
            continue;
        };
        if !matches!(lane.status, LaneStatus::Gap | LaneStatus::Conflict) {
            continue;
        }
        let (domain, consumer) = match kind {
            LaneKind::Catalog => (KnowledgeDomain::CatalogAuthority, "catalog resolver"),
            LaneKind::Pin => (KnowledgeDomain::PinnedTool, "pinned tool consumer"),
            LaneKind::Policy => (KnowledgeDomain::PolicyDeclaration, "policy consumer"),
            LaneKind::Scope => (KnowledgeDomain::ApprovedScope, "scope consumer"),
        };
        let source = lane_source(authority, kind, lane.locator.as_deref().unwrap_or(""));
        obligations.push(Obligation {
            rule_id: None,
            version: None,
            rule_kind: None,
            axis: None,
            source: source.clone(),
            view: view.clone(),
            candidate: candidate.clone(),
            scope: ObligationScope::Domain(domain.clone()),
            applicability: Applicability::Unknown,
            class: if base_mode {
                ObligationClass::Required
            } else {
                ObligationClass::Advisory
            },
            consumer: Consumer {
                gate: None,
                delegated_to: Some(consumer.to_string()),
            },
            deadline: Deadline::BeforeExecution,
            explanation: format!(
                "{} lane is unresolved",
                match kind {
                    LaneKind::Catalog => "catalog",
                    LaneKind::Pin => "pin",
                    LaneKind::Policy => "policy",
                    LaneKind::Scope => "scope",
                }
            ),
        });
        for reason in &lane.reasons {
            unresolved.push(UnresolvedPart {
                domain: domain.clone(),
                source: Some(source.clone()),
                reason: UnresolvedReason::AuthorityGap,
                detail: reason.clone(),
            });
        }
    }

    if base_mode
        && authority
            .lanes
            .get(&LaneKind::Policy)
            .is_some_and(|lane| lane.status == LaneStatus::Effective)
    {
        let lane = &authority.lanes[&LaneKind::Policy];
        obligations.push(Obligation {
            rule_id: None,
            version: None,
            rule_kind: None,
            axis: None,
            source: lane_source(
                authority,
                LaneKind::Policy,
                lane.locator.as_deref().unwrap_or("policy"),
            ),
            view: view.clone(),
            candidate: candidate.clone(),
            scope: ObligationScope::Domain(KnowledgeDomain::PolicyDeclaration),
            applicability: if known_selection {
                Applicability::Applicable
            } else {
                Applicability::Unknown
            },
            class: ObligationClass::Required,
            consumer: Consumer {
                gate: None,
                delegated_to: Some("policy consumer".into()),
            },
            deadline: Deadline::BeforeExecution,
            explanation: "base policy declaration remains authoritative for the candidate".into(),
        });
    }

    for (verifier, applicable, domain) in [
        (
            swe_registry::VERIFIER_PIN,
            selection.applicability.python_targets,
            KnowledgeDomain::PinnedTool,
        ),
        (
            swe_registry::VERIFIER_SCOPE,
            selection.scope_requested,
            KnowledgeDomain::ApprovedScope,
        ),
    ] {
        let should_include_scope =
            verifier == swe_registry::VERIFIER_SCOPE && authority.scope_ref.is_some();
        if verifier != swe_registry::VERIFIER_SCOPE && !applicable && known_selection {
            continue;
        }
        if verifier == swe_registry::VERIFIER_SCOPE && !should_include_scope {
            continue;
        }
        let lane_kind = if verifier == swe_registry::VERIFIER_PIN {
            LaneKind::Pin
        } else {
            LaneKind::Scope
        };
        let lane = authority.lanes.get(&lane_kind);
        let status = lane.map(|lane| lane.status);
        if matches!(status, Some(LaneStatus::Gap | LaneStatus::Conflict)) {
            continue;
        }
        let applicability = if verifier == swe_registry::VERIFIER_SCOPE {
            if selection.scope_requested && known_selection {
                Applicability::Applicable
            } else {
                Applicability::Unknown
            }
        } else if known_selection {
            Applicability::Applicable
        } else {
            Applicability::Unknown
        };
        let locator = lane
            .and_then(|lane| lane.locator.clone())
            .or_else(|| authority.scope_ref.clone())
            .unwrap_or_else(|| verifier.to_string());
        let mut source = lane_source(authority, lane_kind, &locator);
        if verifier == swe_registry::VERIFIER_SCOPE {
            source.kind = SourceKind::ScopeReference;
            source.scope_ref = authority.scope_ref.clone().map(ScopeRefId);
        }
        obligations.push(Obligation {
            rule_id: None,
            version: None,
            rule_kind: None,
            axis: None,
            source,
            view: view.clone(),
            candidate: candidate.clone(),
            scope: ObligationScope::Domain(domain),
            applicability,
            class: if base_mode {
                ObligationClass::Required
            } else {
                ObligationClass::Advisory
            },
            consumer: Consumer {
                gate: None,
                delegated_to: Some(verifier.to_string()),
            },
            deadline: Deadline::BeforeExecution,
            explanation: if verifier == swe_registry::VERIFIER_SCOPE {
                "scope reference is an independent obligation source".into()
            } else {
                "tool pin is independent of head proposals".into()
            },
        });
    }
}
