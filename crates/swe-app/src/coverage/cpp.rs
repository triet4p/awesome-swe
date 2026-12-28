//! C++ coverage over one real protected check run.
//!
//! The evaluator reads the runs a protected check actually
//! produced for one base/head pair and reports one row per C++
//! floor axis: the requested targets, the targets the observed
//! run covered, and every reason the axis stays a gap. An axis
//! is covered only when its catalog binding resolves at the
//! base, its extraction succeeded, and an observed run
//! completed over every requested target with nothing
//! unsupported. The collection leg requests the declared
//! unit/configuration scope tokens and credits them per
//! completed unit/configuration pair, so a run covering fewer
//! units than requested gaps naming the missing token; the
//! include-graph leg states the same tokens as requested
//! while its covered targets are translation-unit paths, so
//! each requested unit is credited only when a covered TU
//! lies under one of its declared directories. Configuration
//! coverage on that leg rests on the completed run itself,
//! which completes only over the full requested scope. A
//! native tool passing on its own — a toolchain pin probe, a
//! format, compiler, or tidy run — never covers an axis, and
//! evidence from a run of another language under the same
//! rule id never covers a C++ row. Zero-collection
//! attribution uses the C++ leg's own per-unit finding shape
//! tied to the declared workflow and stage id, never another
//! language's shape, so a shared workflow path alone never
//! gaps this axis. Rows are built only when the base declares
//! the C++ floor; the shared report shape lives in
//! `crate::coverage`.

use std::path::Path;

use swe_model::Report;
use swe_registry::{VERIFIER_IMPORT_CYCLES, VERIFIER_STAGE_MAPPING, VERIFIER_SUPPRESSION};

use crate::coverage::{
    AxisBinding, CoverageLanguage, ExpectedAxis, MappingFact, RunShape, axis_row, floor_gap,
    load_axis_binding,
};

/// Tool name stamped on the C++ include-graph leg.
const CYCLES_TOOL: &str = "dep-001:cpp-include-graph";
/// Tool name stamped on the C++ test-collection leg.
const COLLECTION_TOOL: &str = "ctest";
/// Tool name stamped on the C++ suppression leg.
const SUPPRESSION_TOOL: &str = "sup-001:cpp-suppression";

pub(crate) const CYCLES_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Cpp,
    path: "rules/DEP-001.toml",
    id: "DEP-001",
    verifier: VERIFIER_IMPORT_CYCLES,
};
pub(crate) const STAGE_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Cpp,
    path: "rules/TST-006.toml",
    id: "TST-006",
    verifier: VERIFIER_STAGE_MAPPING,
};
pub(crate) const SUPPRESSION_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Cpp,
    path: "rules/SUP-001.toml",
    id: "SUP-001",
    verifier: VERIFIER_SUPPRESSION,
};

/// One declared build unit from the base declaration: the id
/// scope tokens name and the repo-relative directories whose
/// translation units credit it.
#[derive(Debug, Clone, Default)]
pub struct CppUnitFact {
    pub id: String,
    pub directories: Vec<String>,
}

/// C++ facts read from the base tree, beside the observed
/// runs in the report. Absent means the base declares no C++
/// floor; declared-but-unbound means it declares one that did
/// not load. Requested unit/configuration tokens arrive
/// through each run's own requested list; no scope is
/// restated here beyond the declared units.
#[derive(Debug, Clone, Default)]
pub struct CppCoverageFacts {
    pub declared: bool,
    pub floor_bound: bool,
    pub floor_detail: Option<String>,
    pub cycles_binding: AxisBinding,
    pub stage_binding: AxisBinding,
    pub suppression_binding: AxisBinding,
    pub stage_mapping: Option<MappingFact>,
    pub stage_id: Option<String>,
    pub workflow: Option<String>,
    pub units: Vec<CppUnitFact>,
}

/// Coverage rows for the C++ axes over a real check report.
pub(crate) fn rows(report: &Report, facts: &CppCoverageFacts) -> Vec<crate::coverage::CoverageRow> {
    let gap = || {
        floor_gap(
            facts.floor_bound,
            &facts.floor_detail,
            "no C++ floor binding at the base",
        )
    };
    vec![
        axis_row(
            report,
            &CYCLES_AXIS,
            CYCLES_TOOL,
            RunShape::CollectionTokens,
            &facts.cycles_binding,
            gap(),
            dep_unit_gaps(report, facts),
        ),
        axis_row(
            report,
            &STAGE_AXIS,
            COLLECTION_TOOL,
            RunShape::Paths,
            &facts.stage_binding,
            gap(),
            stage_gaps(report, facts),
        ),
        axis_row(
            report,
            &SUPPRESSION_AXIS,
            SUPPRESSION_TOOL,
            RunShape::Paths,
            &facts.suppression_binding,
            gap(),
            Vec::new(),
        ),
    ]
}

/// Requested units with no covered translation unit on the
/// include-graph leg. That run states scope tokens as
/// requested and TU paths as covered, so a requested unit is
/// credited only when one of its declared directories
/// contains a covered TU. A run that did not complete is
/// already gapped by the shared run shape, and an unbound
/// floor by its binding gap, so neither adds unit gaps here.
fn dep_unit_gaps(report: &Report, facts: &CppCoverageFacts) -> Vec<String> {
    if !facts.floor_bound {
        return Vec::new();
    }
    let Some(run) = report.runs().iter().find(|run| run.tool == CYCLES_TOOL) else {
        return Vec::new();
    };
    if !run.is_completed() {
        return Vec::new();
    }
    let requested: &[String] = if run.requested.is_empty() {
        &run.targets
    } else {
        &run.requested
    };
    let mut gaps: Vec<String> = Vec::new();
    for token in requested.iter().filter(|token| token.starts_with("unit:")) {
        let id = &token["unit:".len()..];
        let Some(unit) = facts.units.iter().find(|unit| unit.id == id) else {
            gaps.push(format!(
                "requested unit {token:?} is not a declared C++ unit"
            ));
            continue;
        };
        let credited = run.targets.iter().any(|path| {
            unit.directories.iter().any(|dir| {
                dir.is_empty()
                    || path == dir
                    || path
                        .strip_prefix(dir.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        });
        if !credited {
            gaps.push(format!(
                "requested unit {token:?} has no covered translation unit in the {CYCLES_TOOL} run"
            ));
        }
    }
    gaps
}

/// C++ stage gaps beyond the collection run shape. The
/// mapping outcome is the base fact the check itself
/// evaluated, carried here verbatim. The empty-collection
/// finding is attributed by the C++ leg's own shape — the
/// declared workflow path, the stage id, and a per-unit
/// message — so another language's empty stage at a shared
/// workflow never gaps this axis, and this leg's zero never
/// gaps another's.
fn stage_gaps(report: &Report, facts: &CppCoverageFacts) -> Vec<String> {
    let mut gaps: Vec<String> = Vec::new();
    match &facts.stage_mapping {
        None => {
            if facts.floor_bound {
                gaps.push("stage mapping was not extracted from the base".to_string());
            }
        }
        Some(MappingFact::Matched) => {}
        Some(MappingFact::Violation(detail)) => {
            gaps.push(format!(
                "stage mapping does not match the declared stage: {detail}"
            ));
        }
        Some(MappingFact::Incomplete(detail)) => {
            gaps.push(format!("stage mapping incomplete: {detail}"));
        }
    }
    if let (Some(stage_id), Some(workflow)) = (&facts.stage_id, &facts.workflow) {
        let stage_token = format!("{stage_id:?}");
        for finding in report.findings() {
            if finding.rule_id != STAGE_AXIS.id
                || finding.path != *workflow
                || !finding.message.contains(&stage_token)
                || !finding.message.contains("in unit '")
                || !finding.message.contains("collected zero tests")
            {
                continue;
            }
            gaps.push(format!(
                "declared stage collected zero test nodes: {}",
                finding.message
            ));
        }
    }
    gaps
}

/// Load the C++ facts at the base: catalog bindings, the
/// floor declaration, and the stage mapping outcome over the
/// base workflow text. The C++ legs reuse the shared catalog
/// records under the `cpp` language, so no verifier routing
/// is adopted here, mirroring the Rust and Java legs.
pub(crate) fn load_facts(dir: &Path, base_oid: &str) -> CppCoverageFacts {
    let mut facts = CppCoverageFacts {
        cycles_binding: load_axis_binding(dir, base_oid, CYCLES_AXIS.path, CYCLES_AXIS.id, None),
        stage_binding: load_axis_binding(dir, base_oid, STAGE_AXIS.path, STAGE_AXIS.id, None),
        suppression_binding: load_axis_binding(
            dir,
            base_oid,
            SUPPRESSION_AXIS.path,
            SUPPRESSION_AXIS.id,
            None,
        ),
        ..CppCoverageFacts::default()
    };
    match crate::protected_inputs::cpp_floor::load_gate(dir, base_oid) {
        crate::protected_inputs::cpp_floor::FloorGate::Disabled => {}
        crate::protected_inputs::cpp_floor::FloorGate::Failed(reason) => {
            facts.declared = true;
            facts.floor_detail = Some(reason);
        }
        crate::protected_inputs::cpp_floor::FloorGate::Bound(prepared) => {
            facts.declared = true;
            facts.floor_bound = true;
            facts.stage_id = Some(prepared.floor.stage.id.clone());
            facts.workflow = Some(prepared.floor.workflow.clone());
            facts.units = prepared
                .floor
                .units
                .iter()
                .map(|unit| CppUnitFact {
                    id: unit.id.clone(),
                    directories: unit.directories.clone(),
                })
                .collect();
            let outcome = swe_policy::cpp_floor::evaluate_mapping(
                &prepared.floor,
                prepared.workflow.as_deref(),
            );
            facts.stage_mapping = Some(match outcome.verdict {
                swe_policy::cpp_floor::MappingVerdict::Matched => MappingFact::Matched,
                swe_policy::cpp_floor::MappingVerdict::Violation => MappingFact::Violation(
                    outcome
                        .detail
                        .unwrap_or_else(|| "mapping mismatch".to_string()),
                ),
                swe_policy::cpp_floor::MappingVerdict::Incomplete => MappingFact::Incomplete(
                    outcome
                        .detail
                        .unwrap_or_else(|| "mapping unreadable".to_string()),
                ),
            });
        }
    }
    facts
}

#[cfg(test)]
#[path = "cpp_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "cpp_doctor_tests.rs"]
mod doctor_tests;
