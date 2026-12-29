//! Python coverage over one real protected check run.
//!
//! The evaluator reads the runs a protected check actually
//! produced for one base/head pair and reports one row per Python
//! floor axis: the requested targets, the targets the observed
//! run covered, and every reason the axis stays a gap. An axis is
//! covered only when its catalog binding resolves at the base,
//! its extraction succeeded, and an observed run completed over
//! every requested target with nothing unsupported. A native tool
//! passing on its own — a probe, a format or type run — never
//! covers an axis whose binding or extraction is missing. Rows
//! are built only when the base declares the Python floor; the
//! shared report shape lives in `crate::coverage`.

use swe_model::Report;
use swe_policy::python_floor::{MappingVerdict, evaluate_mapping};
use swe_registry::{
    VERIFIER_IMPORT_CYCLES, VERIFIER_STAGE_MAPPING, VERIFIER_STALE_NOQA, VERIFIER_SUPPRESSION,
};

use swe_adapter::ruff::version_at_least;

use crate::base_bindings;
use crate::coverage::{
    AxisBinding, CoverageLanguage, ExpectedAxis, MappingFact, RunShape, axis_row,
};
use crate::python_floor;
use crate::suppression_run::{SUPPRESSION_RULE_ID, SUPPRESSION_TOOL};

pub use crate::coverage::{CoverageReport, CoverageRow, CoverageStatus};

/// Tool name stamped on the import-graph leg.
const CYCLES_TOOL: &str = "dep-001:import-cycles";
/// Tool name stamped on the text-collection leg.
const STAGE_TOOL: &str = "pytest";
/// Tool name stamped on the shared lint run.
const LINT_TOOL: &str = "ruff";
pub(crate) const CYCLES_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Python,
    path: "rules/DEP-001.toml",
    id: python_floor::CYCLE_RULE_ID,
    verifier: VERIFIER_IMPORT_CYCLES,
};
pub(crate) const STAGE_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Python,
    path: "rules/TST-006.toml",
    id: python_floor::STAGE_RULE_ID,
    verifier: VERIFIER_STAGE_MAPPING,
};
pub(crate) const STALE_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Python,
    path: "rules/SUP-003.toml",
    id: python_floor::STALE_RULE_ID,
    verifier: VERIFIER_STALE_NOQA,
};
pub(crate) const SUPPRESSION_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Python,
    path: "rules/SUP-001.toml",
    id: SUPPRESSION_RULE_ID,
    verifier: VERIFIER_SUPPRESSION,
};

/// Binding and extraction facts read from the base tree, beside
/// the observed runs in the report. Absent means the base
/// declares no Python floor; declared-but-unbound means it
/// declares one that did not load.
#[derive(Debug, Clone, Default)]
pub struct PythonCoverageFacts {
    pub declared: bool,
    pub floor_bound: bool,
    pub floor_detail: Option<String>,
    pub cycles_binding: AxisBinding,
    pub stage_binding: AxisBinding,
    pub stale_binding: AxisBinding,
    pub suppression_binding: AxisBinding,
    pub stage_mapping: Option<MappingFact>,
    pub ruff_pin: Option<String>,
    pub stage_id: Option<String>,
    pub workflow: Option<String>,
    pub stage_paths: Vec<String>,
}

/// Coverage rows for the Python axes over a real check report.
pub(crate) fn rows(
    report: &Report,
    facts: &PythonCoverageFacts,
) -> Vec<crate::coverage::CoverageRow> {
    let gap = || {
        if facts.floor_bound {
            None
        } else {
            Some(
                facts
                    .floor_detail
                    .clone()
                    .unwrap_or_else(|| "no Python floor binding at the base".to_string()),
            )
        }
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
            STAGE_TOOL,
            RunShape::Paths,
            &facts.stage_binding,
            gap(),
            stage_gaps(report, facts),
        ),
        axis_row(
            report,
            &STALE_AXIS,
            LINT_TOOL,
            RunShape::Paths,
            &facts.stale_binding,
            gap(),
            stale_gaps(report, facts),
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

fn stage_gaps(report: &Report, facts: &PythonCoverageFacts) -> Vec<String> {
    let mut gaps: Vec<String> = Vec::new();
    match &facts.stage_mapping {
        None => gaps.push("stage mapping was not extracted from the base".to_string()),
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
    // The empty-collection finding is stamped at a collected
    // stage path; scope the match to this floor's stage paths so
    // another language's empty stage never gaps this axis. The
    // Java leg stamps its empty stage at the workflow path with
    // a per-module message, the Rust leg stamps its own at
    // the workflow path with this leg's message shape, and
    // the C++ leg stamps its own with a per-unit message, so
    // exclude those producers' shapes explicitly: a shared
    // workflow path (or an empty stage path list here) must not
    // let another language's zero gap this axis. The stage
    // token ties the finding to the declared stage id.
    let stage_token = facts.stage_id.as_ref().map(|id| format!("{id:?}"));
    let zero = report.findings().iter().any(|f| {
        f.rule_id == python_floor::STAGE_RULE_ID
            && f.message.contains("collected zero")
            && !f.message.contains("in module '")
            && !f.message.contains("in unit '")
            && facts.workflow.as_deref() != Some(f.path.as_str())
            && stage_token
                .as_deref()
                .is_none_or(|token| f.message.contains(token))
            && (facts.stage_paths.is_empty()
                || facts.stage_paths.iter().any(|path| path == &f.path))
    });
    if zero {
        gaps.push("declared stage collected zero test nodes".to_string());
    }
    gaps
}

fn stale_gaps(report: &Report, facts: &PythonCoverageFacts) -> Vec<String> {
    let mut gaps: Vec<String> = Vec::new();
    let Some(pin) = &facts.ruff_pin else {
        gaps.push("the minimum Ruff version was not loaded from the base".to_string());
        return gaps;
    };
    let Some(run) = report.runs().iter().find(|run| run.tool == LINT_TOOL) else {
        return gaps;
    };
    if !run
        .version
        .as_deref()
        .is_some_and(|version| version_at_least(version, pin))
    {
        gaps.push(format!(
            "Ruff run version {:?} is below the base minimum {pin} (>= {pin})",
            run.version
        ));
    }
    gaps
}

/// Load the Python facts at the base: catalog bindings, the
/// floor declaration, the stage mapping, and the Ruff pin.
pub(crate) fn load_facts(dir: &std::path::Path, base_oid: &str) -> PythonCoverageFacts {
    let mut facts = PythonCoverageFacts {
        cycles_binding: crate::coverage::load_axis_binding(
            dir,
            base_oid,
            CYCLES_AXIS.path,
            CYCLES_AXIS.id,
            Some(CYCLES_AXIS.verifier),
        ),
        stage_binding: crate::coverage::load_axis_binding(
            dir,
            base_oid,
            STAGE_AXIS.path,
            STAGE_AXIS.id,
            Some(STAGE_AXIS.verifier),
        ),
        suppression_binding: crate::coverage::load_axis_binding(
            dir,
            base_oid,
            SUPPRESSION_AXIS.path,
            SUPPRESSION_AXIS.id,
            Some(SUPPRESSION_AXIS.verifier),
        ),
        stale_binding: crate::coverage::load_axis_binding(
            dir,
            base_oid,
            STALE_AXIS.path,
            STALE_AXIS.id,
            Some(STALE_AXIS.verifier),
        ),
        ruff_pin: base_bindings::load_expected_ruff_version(dir, base_oid).ok(),
        ..PythonCoverageFacts::default()
    };
    match python_floor::load_gate(dir, base_oid) {
        python_floor::FloorGate::Disabled => {}
        python_floor::FloorGate::Failed(reason) => {
            facts.declared = true;
            facts.floor_detail = Some(reason);
        }
        python_floor::FloorGate::Bound(prepared) => {
            facts.declared = true;
            facts.floor_bound = true;
            facts.stage_id = Some(prepared.floor.stage.id.clone());
            facts.workflow = Some(prepared.floor.workflow.clone());
            facts.stage_paths = prepared.floor.stage.paths.clone();
            let outcome = evaluate_mapping(&prepared.floor, prepared.workflow.as_deref());
            facts.stage_mapping = Some(match outcome.verdict {
                MappingVerdict::Matched => MappingFact::Matched,
                MappingVerdict::Violation => MappingFact::Violation(
                    outcome
                        .detail
                        .unwrap_or_else(|| "mapping mismatch".to_string()),
                ),
                MappingVerdict::Incomplete => MappingFact::Incomplete(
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
mod tests {
    use super::*;
    use crate::coverage::cpp::CppCoverageFacts;
    use crate::coverage::java::JavaCoverageFacts;
    use crate::coverage::{RustCoverageFacts, evaluate_coverage};
    use swe_model::{Finding, Run, RunStatus};
    use swe_registry::Diagnostic;

    const PIN: &str = "0.11.13";

    fn run(tool: &str, requested: &[&str], targets: &[&str]) -> Run {
        Run {
            tool: tool.to_string(),
            required: true,
            status: RunStatus::Completed,
            rules: Vec::new(),
            targets: targets.iter().map(|p| (*p).to_string()).collect(),
            requested: requested.iter().map(|p| (*p).to_string()).collect(),
            unsupported: Vec::new(),
            version: None,
            native_exit: Some(0),
            reason: None,
        }
    }

    fn failed_run(tool: &str, requested: &[&str], reason: &str) -> Run {
        Run {
            status: RunStatus::Failed,
            reason: Some(reason.to_string()),
            ..run(tool, requested, &[])
        }
    }

    fn finding(rule_id: &str, path: &str, message: &str) -> Finding {
        Finding {
            rule_id: rule_id.to_string(),
            severity: "error".to_string(),
            path: path.to_string(),
            line: 1,
            column: 1,
            message: message.to_string(),
        }
    }

    fn facts_ok() -> PythonCoverageFacts {
        let bound = || AxisBinding {
            valid: true,
            detail: None,
        };
        PythonCoverageFacts {
            declared: true,
            floor_bound: true,
            floor_detail: None,
            cycles_binding: bound(),
            stage_binding: bound(),
            stale_binding: bound(),
            suppression_binding: bound(),
            stage_mapping: Some(MappingFact::Matched),
            ruff_pin: Some(PIN.to_string()),
            stage_id: Some("unit".to_string()),
            workflow: Some(".github/workflows/fixture-stage.yml".to_string()),
            stage_paths: vec!["tests/test_stage.txt".to_string()],
        }
    }

    fn covered_report() -> Report {
        let mut lint = run("ruff", &["sample.py"], &["sample.py"]);
        lint.version = Some(PIN.to_string());
        Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            Vec::new(),
            vec![
                run(
                    CYCLES_TOOL,
                    &["src/a.py", "src/b.py"],
                    &["src/a.py", "src/b.py"],
                ),
                run(
                    STAGE_TOOL,
                    &["tests/test_stage.txt"],
                    &["tests/test_stage.txt"],
                ),
                lint,
                run(SUPPRESSION_TOOL, &["sample.py"], &["sample.py"]),
            ],
            None,
        )
    }

    fn evaluate(report: &Report, facts: &PythonCoverageFacts) -> CoverageReport {
        evaluate_coverage(
            report,
            facts,
            &RustCoverageFacts::default(),
            &JavaCoverageFacts::default(),
            &CppCoverageFacts::default(),
            Vec::new(),
        )
    }

    fn row<'a>(report: &'a CoverageReport, rule_id: &str) -> &'a CoverageRow {
        report
            .rows
            .iter()
            .find(|row| row.rule_id == rule_id && row.language == CoverageLanguage::Python)
            .expect("axis row present")
    }

    #[test]
    fn full_set_is_covered() {
        let report = evaluate(&covered_report(), &facts_ok());
        assert_eq!(report.exit_code, 0, "{report:?}");
        assert_eq!(report.rows.len(), 4, "{report:?}");
        for rule_id in [
            CYCLES_AXIS.id,
            STAGE_AXIS.id,
            STALE_AXIS.id,
            SUPPRESSION_AXIS.id,
        ] {
            let row = row(&report, rule_id);
            assert_eq!(row.status, CoverageStatus::Covered, "{row:?}");
            assert_eq!(row.language, CoverageLanguage::Python, "{row:?}");
            assert_eq!(row.requested, row.covered, "{row:?}");
            assert!(row.gaps.is_empty(), "{row:?}");
        }
    }

    #[test]
    fn missing_binding_is_a_gap_even_when_the_native_run_passes() {
        let mut facts = facts_ok();
        facts.stage_binding = AxisBinding::invalid("rules/TST-006.toml missing at base".into());
        let report = evaluate(&covered_report(), &facts);
        let stage = row(&report, STAGE_AXIS.id);
        assert_eq!(stage.status, CoverageStatus::Gap);
        assert!(
            stage.gaps.iter().any(|g| g.contains("missing at base")),
            "{stage:?}"
        );
        assert_eq!(report.exit_code, 2);
        assert_eq!(row(&report, CYCLES_AXIS.id).status, CoverageStatus::Covered);
    }

    #[test]
    fn ruff_green_without_suppression_run_gaps_sup_001_only() {
        // The stale axis is fully evidenced (bound Ruff run at
        // the pin, no findings either way), but the report
        // carries no broad-suppression run: SUP-001 gaps on
        // the missing evidence alone, never inferred from the
        // Ruff run, a zero finding count, or finding text.
        let base = covered_report();
        let runs: Vec<Run> = base
            .runs()
            .iter()
            .filter(|run| run.tool != SUPPRESSION_TOOL)
            .cloned()
            .collect();
        let report = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            vec![finding(
                STALE_AXIS.id,
                "sample.py",
                "bound: Ruff 0.11.13 reports RUF100 for the inline form",
            )],
            runs,
            None,
        );
        let evaluated = evaluate(&report, &facts_ok());
        let suppression = row(&evaluated, SUPPRESSION_AXIS.id);
        assert_eq!(suppression.status, CoverageStatus::Gap, "{suppression:?}");
        assert!(
            suppression
                .gaps
                .iter()
                .any(|g| g.contains(SUPPRESSION_TOOL)),
            "{suppression:?}"
        );
        assert_eq!(
            row(&evaluated, STALE_AXIS.id).status,
            CoverageStatus::Covered,
            "{evaluated:?}"
        );
        assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
    }

    #[test]
    fn missing_suppression_binding_gaps_even_when_its_run_completes() {
        let mut facts = facts_ok();
        facts.suppression_binding =
            AxisBinding::invalid("rules/SUP-001.toml missing at base".into());
        let report = evaluate(&covered_report(), &facts);
        let suppression = row(&report, SUPPRESSION_AXIS.id);
        assert_eq!(suppression.status, CoverageStatus::Gap, "{suppression:?}");
        assert!(
            suppression
                .gaps
                .iter()
                .any(|g| g.contains("missing at base")),
            "{suppression:?}"
        );
        assert_eq!(
            row(&report, STALE_AXIS.id).status,
            CoverageStatus::Covered,
            "{report:?}"
        );
        assert_eq!(report.exit_code, 2, "{report:?}");
    }

    #[test]
    fn missing_extraction_is_a_gap_even_when_collection_completes() {
        let mut facts = facts_ok();
        facts.stage_mapping = Some(MappingFact::Incomplete("workflow unreadable".into()));
        let report = evaluate(&covered_report(), &facts);
        let stage = row(&report, STAGE_AXIS.id);
        assert_eq!(stage.status, CoverageStatus::Gap);
        assert!(
            stage.gaps.iter().any(|g| g.contains("mapping incomplete")),
            "{stage:?}"
        );

        let mut broken = covered_report();
        let runs: Vec<Run> = broken
            .runs()
            .to_vec()
            .into_iter()
            .map(|run| {
                if run.tool == CYCLES_TOOL {
                    failed_run(CYCLES_TOOL, &["src/a.py"], "import graph incomplete")
                } else {
                    run
                }
            })
            .collect();
        broken = Report::new(
            broken.base().map(str::to_string),
            broken.head().map(str::to_string),
            Vec::new(),
            runs,
            broken.reason().map(str::to_string),
        );
        let report = evaluate(&broken, &facts_ok());
        let cycles = row(&report, CYCLES_AXIS.id);
        assert_eq!(cycles.status, CoverageStatus::Gap);
        assert!(
            cycles.gaps.iter().any(|g| g.contains("did not complete")),
            "{cycles:?}"
        );
    }

    #[test]
    fn unsupported_and_zero_collection_are_gaps() {
        let mut unsupported = run(STAGE_TOOL, &["tests/test_stage.py"], &[]);
        unsupported.status = RunStatus::Failed;
        unsupported.unsupported = vec!["tests/test_stage.py".to_string()];
        unsupported.reason = Some("unsupported paths need candidate import".to_string());
        let base = covered_report();
        let runs: Vec<Run> = base
            .runs()
            .iter()
            .filter(|run| run.tool != STAGE_TOOL)
            .cloned()
            .chain([unsupported])
            .collect();
        let report = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            Vec::new(),
            runs,
            None,
        );
        let evaluated = evaluate(&report, &facts_ok());
        let stage = row(&evaluated, STAGE_AXIS.id);
        assert_eq!(stage.status, CoverageStatus::Gap);
        assert!(
            stage.gaps.iter().any(|g| g.contains("unsupported")),
            "{stage:?}"
        );

        let zero = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            vec![finding(
                STAGE_AXIS.id,
                "tests/test_stage.txt",
                "declared stage \"unit\" collected zero test nodes",
            )],
            covered_report().runs().to_vec(),
            None,
        );
        let evaluated = evaluate(&zero, &facts_ok());
        let stage = row(&evaluated, STAGE_AXIS.id);
        assert_eq!(stage.status, CoverageStatus::Gap);
        assert!(stage.gaps.iter().any(|g| g.contains("zero")), "{stage:?}");
    }

    #[test]
    fn java_zero_finding_never_gaps_the_python_stage() {
        // The Java leg stamps its empty stage at the workflow
        // path with a per-module message. Neither listing that
        // workflow among the Python stage paths nor an empty
        // Python stage path list may attribute it to Python.
        let workflow = ".github/workflows/fixture-stage.yml";
        for paths in [vec![workflow.to_string()], Vec::new()] {
            let mut facts = facts_ok();
            facts.stage_paths = paths;
            let report = Report::new(
                Some("base".to_string()),
                Some("head".to_string()),
                vec![finding(
                    STAGE_AXIS.id,
                    workflow,
                    "declared stage \"unit\" in module 'services/api' collected zero tests",
                )],
                covered_report().runs().to_vec(),
                None,
            );
            let evaluated = evaluate(&report, &facts);
            assert_eq!(
                row(&evaluated, STAGE_AXIS.id).status,
                CoverageStatus::Covered,
                "{evaluated:?}"
            );
        }

        // The Python leg's own zero shape still gaps on an
        // empty stage path list.
        let mut facts = facts_ok();
        facts.stage_paths = Vec::new();
        let report = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            vec![finding(
                STAGE_AXIS.id,
                "tests/test_stage.txt",
                "declared stage \"unit\" collected zero test nodes",
            )],
            covered_report().runs().to_vec(),
            None,
        );
        let evaluated = evaluate(&report, &facts);
        assert_eq!(
            row(&evaluated, STAGE_AXIS.id).status,
            CoverageStatus::Gap,
            "{evaluated:?}"
        );
    }

    #[test]
    fn rust_zero_finding_never_gaps_the_python_stage() {
        // The Rust leg stamps its empty stage at the workflow
        // path with the same message shape as Python's own
        // zero. Neither listing that workflow among the Python
        // stage paths nor an empty Python stage path list may
        // attribute it to Python.
        let workflow = ".github/workflows/fixture-stage.yml";
        for paths in [vec![workflow.to_string()], Vec::new()] {
            let mut facts = facts_ok();
            facts.stage_paths = paths;
            let report = Report::new(
                Some("base".to_string()),
                Some("head".to_string()),
                vec![finding(
                    STAGE_AXIS.id,
                    workflow,
                    "declared stage \"unit\" collected zero test nodes",
                )],
                covered_report().runs().to_vec(),
                None,
            );
            let evaluated = evaluate(&report, &facts);
            assert_eq!(
                row(&evaluated, STAGE_AXIS.id).status,
                CoverageStatus::Covered,
                "{evaluated:?}"
            );
        }

        // Python's own zero at a stage path still gaps.
        let report = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            vec![finding(
                STAGE_AXIS.id,
                "tests/test_stage.txt",
                "declared stage \"unit\" collected zero test nodes",
            )],
            covered_report().runs().to_vec(),
            None,
        );
        let evaluated = evaluate(&report, &facts_ok());
        assert_eq!(
            row(&evaluated, STAGE_AXIS.id).status,
            CoverageStatus::Gap,
            "{evaluated:?}"
        );
    }

    #[test]
    fn stale_axis_needs_the_base_ruff_pin() {
        let mut facts = facts_ok();
        facts.ruff_pin = Some("0.11.14".to_string());
        let report = evaluate(&covered_report(), &facts);
        let stale = row(&report, STALE_AXIS.id);
        assert_eq!(stale.status, CoverageStatus::Gap);
        assert!(
            stale
                .gaps
                .iter()
                .any(|g| g.contains("below the base minimum")),
            "{stale:?}"
        );
        assert_eq!(row(&report, CYCLES_AXIS.id).status, CoverageStatus::Covered);
    }

    #[test]
    fn unbound_floor_and_missing_target_are_gaps() {
        let mut facts = facts_ok();
        facts.floor_bound = false;
        facts.floor_detail = Some("no Python floor declaration at base".into());
        let report = evaluate(&covered_report(), &facts);
        assert!(
            report.rows.iter().all(|r| r.status == CoverageStatus::Gap),
            "{report:?}"
        );
        assert_eq!(report.exit_code, 2);

        let no_target = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            Vec::new(),
            vec![
                run(CYCLES_TOOL, &["src/a.py"], &["src/a.py"]),
                run(STAGE_TOOL, &[], &[]),
                run("ruff", &["sample.py"], &["sample.py"]),
            ],
            None,
        );
        let mut facts = facts_ok();
        facts.ruff_pin = None;
        let report = evaluate(&no_target, &facts);
        let stage = row(&report, STAGE_AXIS.id);
        assert_eq!(stage.status, CoverageStatus::Gap);
        assert!(
            stage.gaps.iter().any(|g| g.contains("no requested target")),
            "{stage:?}"
        );
    }

    #[test]
    fn catalog_errors_fail_coverage_when_rows_are_covered() {
        let diagnostics = vec![Diagnostic::error("orphan-rule", "unbound".to_string())];
        let report = evaluate_coverage(
            &covered_report(),
            &facts_ok(),
            &RustCoverageFacts::default(),
            &JavaCoverageFacts::default(),
            &CppCoverageFacts::default(),
            diagnostics,
        );
        assert!(
            report
                .rows
                .iter()
                .all(|r| r.status == CoverageStatus::Covered)
        );
        assert_eq!(report.exit_code, 1);
    }

    #[test]
    fn undeclared_python_floor_contributes_no_rows() {
        let report = evaluate(&covered_report(), &PythonCoverageFacts::default());
        assert!(report.rows.is_empty(), "{report:?}");
        assert_eq!(report.exit_code, 0, "{report:?}");
    }
}
