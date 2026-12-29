//! Read-only fact gathering for preview selection.
//!
//! Every input comes from the caller's single authority, read-only Git
//! diff/blobs, the shared pure applicability selectors, or per-floor
//! fact loaders. Nothing in this module calls `check_protected`,
//! `run_coverage`, a native tool, or a consumer.

use std::collections::BTreeSet;
use std::path::Path;

use swe_context::discovery::discover_mixed;
use swe_context::{git, inventory, scope_diff};
use swe_policy::protected_inputs as path_selector;
use swe_registry::{
    RuleRecord, VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_STAGE_MAPPING,
    VERIFIER_SUPPRESSION,
};

use crate::applicability::{self, BindingsApplicability};
use crate::coverage::{self, AxisBinding, MappingFact};
use crate::preview::authority::{self, AuthorityResolution, LaneKind, LaneStatus};
use crate::python_coverage;

use super::{
    FactGrounding, PlannedAxis, PreviewRuleMeta, SelectionFacts, SelectionState, predicate_signal,
};

/// Filtered uncertainty when mixed inventory cannot be read from `--root`.
/// Raw OS/Git errors may carry absolute paths and are never echoed.
pub(super) const MIXED_INVENTORY_UNAVAILABLE: &str = "mixed package inventory could not be discovered for `--root` (a readable Git worktree root is required); detected package count is unknown, not zero";

/// Gather all facts needed to classify one resolved authority.
pub(super) fn gather(
    root: &Path,
    authority: &AuthorityResolution,
    scope_requested: bool,
) -> (SelectionFacts, Option<String>) {
    let mut facts = SelectionFacts {
        catalog_effective: authority.lanes[&LaneKind::Catalog].status == LaneStatus::Effective,
        pin_effective: authority.lanes[&LaneKind::Pin].status == LaneStatus::Effective,
        expected_ruff_version: authority.expected_ruff_version.clone(),
        ..SelectionFacts::default()
    };
    for kind in [LaneKind::Catalog, LaneKind::Pin, LaneKind::Policy] {
        let lane = &authority.lanes[&kind];
        facts.authority_gaps.extend(
            lane.reasons.iter().cloned().chain(
                lane.rejected_proposals
                    .iter()
                    .map(|r| format!("{}: {}", r.locator, r.reason)),
            ),
        );
    }
    facts.authority_gaps.sort();
    facts.authority_gaps.dedup();

    let base_oid = authority.base_oid.as_deref();
    let head_oid = authority.head_oid.as_deref();
    let diff = match (base_oid, head_oid) {
        (Some(base), Some(head)) => match scope_diff::collect_trees(root, base, head) {
            Ok(diff) => Some(diff),
            Err(err) => {
                facts
                    .authority_gaps
                    .push(format!("cannot diff base..head: {err}"));
                None
            }
        },
        _ => None,
    };
    if let Some(diff) = &diff {
        facts.changed_paths = diff
            .paths()
            .map(ToOwned::to_owned)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        facts.python_targets = applicability::python_targets_from_diff(diff);
        facts.protected_proposals =
            path_selector::protected_paths(facts.changed_paths.iter().map(String::as_str))
                .into_iter()
                .map(ToOwned::to_owned)
                .collect();
        facts.profile_proposals = facts
            .changed_paths
            .iter()
            .filter(|path| path.as_str() == ".swe/config.toml")
            .cloned()
            .collect();
        facts.applicability =
            BindingsApplicability::new(!facts.python_targets.is_empty(), scope_requested);
        facts.scope_requested = scope_requested;
        if let (Some(base), Some(head)) = (base_oid, head_oid) {
            match git::collect_resolved(root, base, head) {
                Ok(changeset) => {
                    facts.predicate_signal = predicate_signal(&changeset.files);
                    facts.grounding = FactGrounding::RealEmpty;
                }
                Err(err) => {
                    facts.grounding = FactGrounding::MissingData;
                    facts
                        .authority_gaps
                        .push(format!("cannot read changed Python head content: {err}"));
                }
            }
        } else {
            facts.grounding = FactGrounding::RealEmpty;
        }
    } else if base_oid.is_none() || head_oid.is_none() {
        facts.grounding = FactGrounding::MissingData;
        facts
            .authority_gaps
            .push("base and head full OIDs are required to classify changed targets".to_string());
    }
    if authority.mode == "local" || facts.grounding == FactGrounding::RealEmpty {
        match discover_mixed(root, root) {
            Ok(discovery) => {
                facts.mixed_status = Some(discovery.status);
                facts.mixed_packages = discovery
                    .packages
                    .iter()
                    .map(|pkg| format!("{} ({:?})", pkg.root, pkg.kind))
                    .collect();
            }
            Err(_) => {
                facts.mixed_inventory_unavailable = true;
                facts
                    .authority_gaps
                    .push(MIXED_INVENTORY_UNAVAILABLE.to_string());
            }
        }
    }
    if let Some(base) = base_oid {
        collect_floor_facts(root, base, &mut facts);
    }
    for expected in authority::EXPECTED_BINDINGS {
        if !authority
            .expected_bindings
            .iter()
            .any(|provenance| provenance.verifier == expected.verifier)
        {
            facts
                .required_binding_missing
                .insert(expected.verifier.to_string());
        }
    }
    (facts, base_oid.map(ToOwned::to_owned))
}

/// Build the full inventory metadata: effective base-catalog records
/// when the catalog authority is effective, embedded proposals
/// otherwise, plus explicit gap rows for missing expected bindings.
pub(super) fn collect_metas(
    root: &Path,
    base_oid: Option<&str>,
    authority: &AuthorityResolution,
    facts: &SelectionFacts,
) -> Vec<PreviewRuleMeta> {
    let mut metas: Vec<PreviewRuleMeta> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut parsed_records: Vec<(String, RuleRecord)> = Vec::new();
    if facts.catalog_effective
        && let Some(base) = base_oid
        && let Ok(files) = inventory::committed_inventory_at_oid(root, base)
    {
        for file in files {
            let Ok(text) = String::from_utf8(file.content) else {
                continue;
            };
            if let Some(record) = parse_record(&file.path, &text) {
                parsed_records.push((file.path, record));
            }
        }
    } else if !facts.catalog_effective {
        for source in swe_registry::embedded_sources() {
            if let Some(record) = parse_record(&source.name, &source.text) {
                parsed_records.push((source.name, record));
            }
        }
    }
    let authorized: BTreeSet<(&str, &str)> = if facts.catalog_effective {
        authority
            .records
            .iter()
            .map(|r| (r.locator.as_str(), r.rule_id.as_str()))
            .collect()
    } else {
        authority
            .proposal_records
            .iter()
            .map(|r| (r.locator.as_str(), r.rule_id.as_str()))
            .collect()
    };
    for (locator, record) in parsed_records {
        if !authorized.contains(&(locator.as_str(), record.id.as_str())) {
            continue;
        }
        if seen.insert(record.id.clone()) {
            metas.push(PreviewRuleMeta::from_record(&locator, &record));
        }
    }
    for expected in authority::EXPECTED_BINDINGS {
        if seen.contains(expected.id) || !facts.required_binding_missing.contains(expected.verifier)
        {
            continue;
        }
        let native = expected.verifier.starts_with("native:");
        metas.push(PreviewRuleMeta {
            rule_id: expected.id.to_string(),
            version: 0,
            status: swe_registry::Status::Active,
            owner: "aw-swe".to_string(),
            superseded_by: None,
            logical_role: if native {
                super::LogicalRole::Native
            } else {
                super::LogicalRole::Deterministic
            },
            detector: if native {
                super::DetectorKind::NativeAdapter
            } else {
                super::DetectorKind::BuiltIn
            },
            verifier: expected.verifier.to_string(),
            trigger: vec!["git".to_string()],
            applies_include: if matches!(
                expected.verifier,
                VERIFIER_SUPPRESSION | VERIFIER_PIN | VERIFIER_BUDGET
            ) {
                vec!["**/*.py".to_string()]
            } else {
                vec!["**".to_string()]
            },
            applies_exclude: Vec::new(),
            gate: Some("base-catalog".to_string()),
            required: true,
            severity: "error".to_string(),
            language: if expected.verifier == VERIFIER_SCOPE {
                "all".to_string()
            } else {
                "python".to_string()
            },
            locator: expected.path.to_string(),
            evidence_version: None,
            semantic_signals: super::SemanticSignals::default(),
        });
    }
    metas.sort_by(|a, b| a.rule_id.cmp(&b.rule_id).then(a.locator.cmp(&b.locator)));
    metas
}

fn parse_record(locator: &str, text: &str) -> Option<RuleRecord> {
    swe_registry::parse_record(locator.to_string(), text).record
}

fn mapping_text(mapping: Option<&MappingFact>) -> Option<String> {
    mapping.map(|mapping| match mapping {
        MappingFact::Matched => "matched".to_string(),
        MappingFact::Violation(detail) => format!("violation: {detail}"),
        MappingFact::Incomplete(detail) => format!("incomplete: {detail}"),
    })
}

fn collect_floor_facts(root: &Path, base_oid: &str, facts: &mut SelectionFacts) {
    let py = python_coverage::load_facts(root, base_oid);
    let rust = coverage::load_rust_facts(root, base_oid);
    let java = coverage::java::load_facts(root, base_oid);
    let cpp = coverage::cpp::load_facts(root, base_oid);
    let floor_facts = |declared: bool,
                       floor_bound: bool,
                       floor_detail: Option<String>,
                       mapping: Option<&MappingFact>| {
        if declared {
            super::FloorFacts {
                declared,
                floor_bound,
                floor_detail,
                stage_mapping: mapping_text(mapping),
            }
        } else {
            super::FloorFacts::default()
        }
    };
    for (language, floor) in [
        (
            "python",
            floor_facts(
                py.declared,
                py.floor_bound,
                py.floor_detail.clone(),
                py.stage_mapping.as_ref(),
            ),
        ),
        (
            "rust",
            floor_facts(
                rust.declared,
                rust.floor_bound,
                rust.floor_detail.clone(),
                rust.stage_mapping.as_ref(),
            ),
        ),
        (
            "java",
            floor_facts(
                java.declared,
                java.floor_bound,
                java.floor_detail.clone(),
                java.stage_mapping.as_ref(),
            ),
        ),
        (
            "cpp",
            floor_facts(
                cpp.declared,
                cpp.floor_bound,
                cpp.floor_detail.clone(),
                cpp.stage_mapping.as_ref(),
            ),
        ),
    ] {
        if floor.declared {
            facts.declared_languages.insert(language.to_string());
            facts.floors.insert(language.to_string(), floor);
        }
    }
    facts.stage_mapping = facts
        .floors
        .get("python")
        .and_then(|floor| floor.stage_mapping.clone());
    if let Some(floor) = facts.floors.get("python")
        && !floor.floor_bound
    {
        facts.authority_gaps.push(
            floor
                .floor_detail
                .clone()
                .unwrap_or_else(|| "Python floor declared but not bound at base".to_string()),
        );
    }
    insert_bindings(
        facts,
        "python",
        &[
            (&python_coverage::CYCLES_AXIS, &py.cycles_binding),
            (&python_coverage::STAGE_AXIS, &py.stage_binding),
            (&python_coverage::STALE_AXIS, &py.stale_binding),
            (&python_coverage::SUPPRESSION_AXIS, &py.suppression_binding),
        ],
    );
    insert_bindings(
        facts,
        "rust",
        &[
            (&coverage::RUST_CYCLES_AXIS, &rust.cycles_binding),
            (&coverage::RUST_STAGE_AXIS, &rust.stage_binding),
            (&coverage::RUST_SUPPRESSION_AXIS, &rust.suppression_binding),
        ],
    );
    insert_bindings(
        facts,
        "java",
        &[
            (&coverage::java::CYCLES_AXIS, &java.cycles_binding),
            (&coverage::java::STAGE_AXIS, &java.stage_binding),
            (&coverage::java::SUPPRESSION_AXIS, &java.suppression_binding),
        ],
    );
    insert_bindings(
        facts,
        "cpp",
        &[
            (&coverage::cpp::CYCLES_AXIS, &cpp.cycles_binding),
            (&coverage::cpp::STAGE_AXIS, &cpp.stage_binding),
            (&coverage::cpp::SUPPRESSION_AXIS, &cpp.suppression_binding),
        ],
    );
    facts.authority_gaps.sort();
    facts.authority_gaps.dedup();
}

fn insert_bindings(
    facts: &mut SelectionFacts,
    language: &str,
    entries: &[(&crate::coverage::ExpectedAxis, &AxisBinding)],
) {
    for &(axis, binding) in entries {
        facts
            .axis_bindings
            .insert(format!("{language}:{}", axis.id), binding.clone());
    }
}

/// Planned axes reuse coverage axis names and the `requested`/`gaps`
/// meanings, with no covered claim. Axis state derives from the axis'
/// own binding and floor facts — never from whether a same-language
/// catalog row exists (the canonical SUP-001 row is Python while the
/// Rust and C++ suppression axes have their own bindings).
pub(super) fn plan_axes(facts: &SelectionFacts) -> Vec<PlannedAxis> {
    let mut axes = Vec::new();
    for spec in coverage::axis_specs() {
        let language = spec.language.as_str();
        if !facts.declared_languages.contains(language) {
            continue;
        }
        let requested = if language == "python" && spec.verifier != VERIFIER_STAGE_MAPPING {
            facts.python_targets.clone()
        } else {
            facts.changed_paths.clone()
        };
        let mut gaps = Vec::new();
        if requested.is_empty() {
            gaps.push(if facts.docs_only() {
                "docs-only change requests no file-local target".to_string()
            } else {
                "no requested target from the changed set".to_string()
            });
        }
        match facts.axis_bindings.get(&format!("{language}:{}", spec.id)) {
            None => gaps.push(format!("no axis binding fact for {language}:{}", spec.id)),
            Some(binding) if !binding.valid => gaps.push(
                binding
                    .detail
                    .clone()
                    .unwrap_or_else(|| "axis binding missing or invalid".to_string()),
            ),
            Some(_) => {}
        }
        if let Some(floor) = facts.floors.get(language)
            && !floor.floor_bound
        {
            gaps.push(
                floor
                    .floor_detail
                    .clone()
                    .unwrap_or_else(|| format!("{language} floor declared but not bound at base")),
            );
        }
        // Stage-mapping failures belong only to the stage axis, as in
        // coverage.rs, and never gap an independent suppression axis.
        if spec.verifier == VERIFIER_STAGE_MAPPING
            && let Some(mapping) = facts
                .floors
                .get(language)
                .and_then(|f| f.stage_mapping.as_ref())
            && mapping != "matched"
        {
            gaps.push(format!("stage mapping {mapping}"));
        }
        if !facts.catalog_effective {
            gaps.push("no effective single catalog authority for this axis".to_string());
        }
        let state = if facts.grounding == FactGrounding::MissingData {
            SelectionState::Undetermined
        } else if facts.docs_only() {
            SelectionState::SkippedNotApplicable
        } else if gaps.is_empty() {
            SelectionState::Selected
        } else {
            SelectionState::Gap
        };
        axes.push(PlannedAxis {
            language: language.to_string(),
            rule_id: spec.id.to_string(),
            verifier: spec.verifier.to_string(),
            requested,
            gaps,
            state,
        });
    }
    axes
}
