use crate::coverage;
use crate::preview::authority::AuthorityResolution;
use crate::preview::selection::{FactGrounding, SelectionFacts};
use swe_registry::VERIFIER_STAGE_MAPPING;

use super::types::*;

pub(super) fn add_floor_axis_obligations(
    authority: &AuthorityResolution,
    selection: &SelectionFacts,
    known_selection: bool,
    view: Option<ViewId>,
    candidate: Option<RevisionId>,
    obligations: &mut Vec<Obligation>,
    unresolved: &mut Vec<UnresolvedPart>,
) {
    for spec in coverage::axis_specs() {
        let language = spec.language.as_str();
        if !selection.declared_languages.contains(language) {
            continue;
        }

        let record = authority
            .records
            .iter()
            .find(|record| record.rule_id == spec.id && record.verifier == spec.verifier);
        let source = ObligationSource {
            kind: if authority.mode == "base_head" {
                SourceKind::BaseAuthority
            } else {
                SourceKind::LocalReference
            },
            locator: record.map_or_else(|| spec.path.to_string(), |record| record.locator.clone()),
            revision: authority.base_oid.clone().map(RevisionId),
            scope_ref: None,
        };
        let domain = KnowledgeDomain::FloorAxis {
            language: language.to_string(),
            rule_id: spec.id.to_string(),
            verifier: spec.verifier.to_string(),
        };
        let applicability = if !known_selection {
            Applicability::Unknown
        } else if selection.grounding == FactGrounding::RealEmpty && selection.docs_only() {
            Applicability::NotApplicable
        } else {
            Applicability::Applicable
        };
        let targets = if language == "python" && spec.verifier != VERIFIER_STAGE_MAPPING {
            &selection.python_targets
        } else {
            &selection.changed_paths
        };
        let scope = if applicability == Applicability::Applicable && !targets.is_empty() {
            ObligationScope::Targets(targets.clone())
        } else {
            ObligationScope::Domain(domain.clone())
        };
        let (gate, delegated_to) = record.map_or_else(
            || (None, Some(spec.verifier.to_string())),
            |record| {
                (
                    record.contract.gate.clone(),
                    record
                        .contract
                        .consumer
                        .clone()
                        .or_else(|| Some(spec.verifier.to_string())),
                )
            },
        );
        obligations.push(Obligation {
            rule_id: Some(spec.id.to_string()),
            version: record.map(|record| record.version),
            rule_kind: record.map(|record| record.contract.kind.clone()),
            axis: Some(AxisIdentity {
                language: language.to_string(),
                rule_id: spec.id.to_string(),
                verifier: spec.verifier.to_string(),
            }),
            source: source.clone(),
            view: view.clone(),
            candidate: candidate.clone(),
            scope,
            applicability,
            class: if authority.mode == "base_head" {
                ObligationClass::Required
            } else {
                ObligationClass::Advisory
            },
            consumer: Consumer { gate, delegated_to },
            deadline: Deadline::BeforeExecution,
            explanation: format!(
                "declared {language} floor axis {} remains an independent obligation",
                spec.id
            ),
        });

        let axis_key = format!("{language}:{}", spec.id);
        match selection.axis_bindings.get(&axis_key) {
            Some(binding) if binding.valid => {}
            Some(binding) => unresolved.push(UnresolvedPart {
                domain: domain.clone(),
                source: Some(source.clone()),
                reason: UnresolvedReason::MissingBinding,
                detail: binding
                    .detail
                    .clone()
                    .unwrap_or_else(|| format!("{language} axis {} binding is invalid", spec.id)),
            }),
            None => unresolved.push(UnresolvedPart {
                domain: domain.clone(),
                source: Some(source.clone()),
                reason: UnresolvedReason::MissingBinding,
                detail: format!("{language} axis {} binding fact is missing", spec.id),
            }),
        }

        match selection.floors.get(language) {
            Some(floor) if floor.declared && floor.floor_bound => {}
            Some(floor) => unresolved.push(UnresolvedPart {
                domain: domain.clone(),
                source: Some(source.clone()),
                reason: UnresolvedReason::AuthorityGap,
                detail: floor
                    .floor_detail
                    .clone()
                    .unwrap_or_else(|| format!("{language} declared floor is not bound at base")),
            }),
            None => unresolved.push(UnresolvedPart {
                domain: domain.clone(),
                source: Some(source.clone()),
                reason: UnresolvedReason::AuthorityGap,
                detail: format!("{language} is declared but its floor facts are missing"),
            }),
        }
        if spec.verifier == VERIFIER_STAGE_MAPPING
            && let Some(mapping) = selection
                .floors
                .get(language)
                .and_then(|floor| floor.stage_mapping.as_deref())
            && mapping != "matched"
        {
            unresolved.push(UnresolvedPart {
                domain: domain.clone(),
                source: Some(source.clone()),
                reason: UnresolvedReason::AuthorityGap,
                detail: format!("{language} stage mapping {mapping}"),
            });
        }
        if !selection.catalog_effective {
            unresolved.push(UnresolvedPart {
                domain,
                source: Some(source),
                reason: UnresolvedReason::AuthorityGap,
                detail: "no effective single catalog authority for this floor axis".into(),
            });
        }
    }
}
