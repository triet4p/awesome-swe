//! Java coverage over one real protected check run.
//!
//! The evaluator reads the runs a protected check actually
//! produced for one base/head pair and reports one row per Java
//! floor axis: the requested targets, the targets the observed
//! run covered, and every reason the axis stays a gap. An axis
//! is covered only when its catalog binding resolves at the
//! base, its extraction succeeded, and an observed run
//! completed over every requested target with nothing
//! unsupported. The collection leg's requested targets are the
//! declared build/project scope tokens (`module:<dir>` and
//! `profile:<name>`), credited per completed unit, so a run
//! over fewer units than requested gaps naming the missing
//! tokens. A native tool passing on its own — a toolchain pin
//! probe or a reactor install — never covers an axis. Rows are
//! built only when the base declares the Java floor; the
//! shared report shape lives in `crate::coverage`.

use std::path::Path;

use swe_model::Report;
use swe_registry::{VERIFIER_IMPORT_CYCLES, VERIFIER_STAGE_MAPPING, VERIFIER_SUPPRESSION};

use crate::coverage::{
    AxisBinding, CoverageLanguage, ExpectedAxis, MappingFact, RunShape, axis_row, floor_gap,
    load_axis_binding,
};

/// Tool name stamped on the Java import-graph leg.
const CYCLES_TOOL: &str = "dep-001:java-import-cycles";
/// Tool name stamped on the Java Surefire collection leg.
const COLLECTION_TOOL: &str = "maven-surefire";
/// Tool name stamped on the Java suppression leg.
const SUPPRESSION_TOOL: &str = "sup-001:java-suppression";

pub(crate) const CYCLES_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Java,
    path: "rules/DEP-001.toml",
    id: "DEP-001",
    verifier: VERIFIER_IMPORT_CYCLES,
};
pub(crate) const STAGE_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Java,
    path: "rules/TST-006.toml",
    id: "TST-006",
    verifier: VERIFIER_STAGE_MAPPING,
};
pub(crate) const SUPPRESSION_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Java,
    path: "rules/SUP-001.toml",
    id: "SUP-001",
    verifier: VERIFIER_SUPPRESSION,
};

/// Java facts read from the base tree, beside the observed
/// runs in the report. Absent means the base declares no Java
/// floor; declared-but-unbound means it declares one that did
/// not load. The build/project scope a stage run must cover
/// arrives through that run's own requested tokens; no module
/// list is restated here.
#[derive(Debug, Clone, Default)]
pub struct JavaCoverageFacts {
    pub declared: bool,
    pub floor_bound: bool,
    pub floor_detail: Option<String>,
    pub cycles_binding: AxisBinding,
    pub stage_binding: AxisBinding,
    pub suppression_binding: AxisBinding,
    pub stage_mapping: Option<MappingFact>,
    pub stage_id: Option<String>,
    pub workflow: Option<String>,
}

/// Coverage rows for the Java axes over a real check report.
pub(crate) fn rows(
    report: &Report,
    facts: &JavaCoverageFacts,
) -> Vec<crate::coverage::CoverageRow> {
    let gap = || {
        floor_gap(
            facts.floor_bound,
            &facts.floor_detail,
            "no Java floor binding at the base",
        )
    };
    vec![
        axis_row(
            report,
            &CYCLES_AXIS,
            CYCLES_TOOL,
            RunShape::Paths,
            &facts.cycles_binding,
            gap(),
            Vec::new(),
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

/// Java stage gaps beyond the collection run shape. The
/// mapping outcome is the base fact the check itself
/// evaluated, carried here verbatim. The empty-collection
/// finding is attributed by the Java leg's own shape — the
/// declared workflow path, the stage id, and a per-module
/// message — so another language's empty stage never gaps
/// this axis, and this leg's zero never gaps another's.
fn stage_gaps(report: &Report, facts: &JavaCoverageFacts) -> Vec<String> {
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
                || !finding.message.contains("in module '")
                || !finding.message.contains("collected zero")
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

/// Load the Java facts at the base: catalog bindings, the
/// floor declaration, and the stage mapping outcome over the
/// base workflow text. The Java legs reuse the shared catalog
/// records under the `java` language, so no verifier routing
/// is adopted here, mirroring the Rust legs.
pub(crate) fn load_facts(dir: &Path, base_oid: &str) -> JavaCoverageFacts {
    let mut facts = JavaCoverageFacts {
        cycles_binding: load_axis_binding(dir, base_oid, CYCLES_AXIS.path, CYCLES_AXIS.id, None),
        stage_binding: load_axis_binding(dir, base_oid, STAGE_AXIS.path, STAGE_AXIS.id, None),
        suppression_binding: load_axis_binding(
            dir,
            base_oid,
            SUPPRESSION_AXIS.path,
            SUPPRESSION_AXIS.id,
            None,
        ),
        ..JavaCoverageFacts::default()
    };
    match crate::java_floor::load_gate(dir, base_oid) {
        crate::java_floor::FloorGate::Disabled => {}
        crate::java_floor::FloorGate::Failed(reason) => {
            facts.declared = true;
            facts.floor_detail = Some(reason);
        }
        crate::java_floor::FloorGate::Bound(prepared) => {
            facts.declared = true;
            facts.floor_bound = true;
            facts.stage_id = Some(prepared.floor.stage.id.clone());
            facts.workflow = Some(prepared.floor.workflow.clone());
            let outcome = swe_policy::java_floor::evaluate_mapping(
                &prepared.floor,
                prepared.workflow.as_deref(),
            );
            facts.stage_mapping = Some(match outcome.verdict {
                swe_policy::java_floor::MappingVerdict::Matched => MappingFact::Matched,
                swe_policy::java_floor::MappingVerdict::Violation => MappingFact::Violation(
                    outcome
                        .detail
                        .unwrap_or_else(|| "mapping mismatch".to_string()),
                ),
                swe_policy::java_floor::MappingVerdict::Incomplete => MappingFact::Incomplete(
                    outcome
                        .detail
                        .unwrap_or_else(|| "mapping unreadable".to_string()),
                ),
            });
        }
    }
    facts
}
