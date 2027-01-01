use std::collections::BTreeSet;

use crate::preview::authority::{AuthorityResolution, LaneKind};

use super::types::*;

pub(super) fn add_head_proposals(
    authority: &AuthorityResolution,
    known_selection: bool,
    view: Option<ViewId>,
    candidate: Option<RevisionId>,
    obligations: &mut Vec<Obligation>,
) {
    let Some(diff) = &authority.head_diff else {
        return;
    };
    let mut proposals = BTreeSet::new();
    for path in &diff.protected_proposals {
        proposals.insert(("", path));
    }
    for path in &diff.profile_proposals {
        proposals.insert(("", path));
    }
    for (rule_id, path) in proposals {
        obligations.push(Obligation {
            rule_id: (!rule_id.is_empty()).then(|| rule_id.to_string()),
            version: None,
            rule_kind: Some("proposal".into()),
            axis: None,
            source: ObligationSource {
                kind: SourceKind::HeadProposal,
                locator: path.clone(),
                revision: Some(RevisionId(diff.head_oid.clone())),
                scope_ref: None,
            },
            view: view.clone(),
            candidate: candidate.clone(),
            scope: ObligationScope::Targets(vec![path.clone()]),
            applicability: if known_selection {
                Applicability::Applicable
            } else {
                Applicability::Unknown
            },
            class: ObligationClass::Advisory,
            consumer: Consumer {
                gate: None,
                delegated_to: Some("base-authority review".into()),
            },
            deadline: Deadline::BeforeExecution,
            explanation: "head is a proposal source only and cannot lower base obligations".into(),
        });
    }
}

pub(super) fn add_missing_bindings(
    authority: &AuthorityResolution,
    selection: &crate::preview::selection::SelectionFacts,
    view: Option<ViewId>,
    candidate: Option<RevisionId>,
    obligations: &mut Vec<Obligation>,
    unresolved: &mut Vec<UnresolvedPart>,
) {
    for verifier in &selection.required_binding_missing {
        let domain = KnowledgeDomain::CatalogBinding(verifier.clone());
        let source = lane_source(authority, LaneKind::Catalog, &format!("binding:{verifier}"));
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
            class: ObligationClass::Required,
            consumer: Consumer {
                gate: None,
                delegated_to: Some(verifier.clone()),
            },
            deadline: Deadline::BeforeExecution,
            explanation: "required base binding is missing or invalid".into(),
        });
        unresolved.push(UnresolvedPart {
            domain,
            source: Some(source),
            reason: UnresolvedReason::MissingBinding,
            detail: format!("required binding for {verifier} is missing or invalid at base"),
        });
    }
}

pub(super) fn add_caller_due(due: &[CallerDueObligation], obligations: &mut Vec<Obligation>) {
    for item in due.iter().filter(|item| item.due) {
        obligations.push(Obligation {
            rule_id: item.rule_id.clone(),
            version: item.version,
            rule_kind: None,
            axis: None,
            source: ObligationSource {
                kind: SourceKind::CallerSupplied,
                locator: item.locator.clone(),
                revision: item.candidate.clone(),
                scope_ref: None,
            },
            view: item.view.clone(),
            candidate: item.candidate.clone(),
            scope: item.scope.clone(),
            applicability: item.applicability,
            class: item.class,
            consumer: item.consumer.clone(),
            deadline: Deadline::CallerDefined(item.deadline.clone()),
            explanation: "caller supplied this obligation as still due".into(),
        });
    }
}

pub(super) fn lane_source(
    authority: &AuthorityResolution,
    kind: LaneKind,
    locator: &str,
) -> ObligationSource {
    let lane = authority.lanes.get(&kind);
    let source_kind = match kind {
        LaneKind::Scope => SourceKind::ScopeReference,
        LaneKind::Catalog | LaneKind::Pin | LaneKind::Policy if authority.mode == "base_head" => {
            SourceKind::BaseAuthority
        }
        _ => SourceKind::LocalReference,
    };
    ObligationSource {
        kind: source_kind,
        locator: locator.to_string(),
        revision: lane
            .and_then(|lane| lane.revision.clone())
            .or_else(|| authority.base_oid.clone())
            .map(RevisionId),
        scope_ref: if kind == LaneKind::Scope {
            authority.scope_ref.clone().map(ScopeRefId)
        } else {
            None
        },
    }
}
