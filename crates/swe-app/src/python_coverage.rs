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
//! covers an axis whose binding or extraction is missing.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;
use swe_context::git::{self, SnapshotBlobKind};
use swe_model::{Report, Run, Verdict};
use swe_policy::python_floor::{MappingVerdict, evaluate_mapping};
use swe_registry::{
    Diagnostic, DoctorProfile, Status, VERIFIER_IMPORT_CYCLES, VERIFIER_STAGE_MAPPING,
    VERIFIER_STALE_NOQA, embedded_sources, lint_catalog_sources, parse_record,
};

use crate::protected_inputs::ReviewInput;
use crate::{base_bindings, protected_inputs, python_floor};

/// Tool name stamped on the import-graph leg.
const CYCLES_TOOL: &str = "dep-001:import-cycles";
/// Tool name stamped on the text-collection leg.
const STAGE_TOOL: &str = "pytest";
/// Tool name stamped on the shared lint run.
const LINT_TOOL: &str = "ruff";

/// One expected catalog binding for a coverage axis: its tree
/// path, rule id, and verifier routing key.
struct ExpectedAxis {
    path: &'static str,
    id: &'static str,
    verifier: &'static str,
}

const CYCLES_AXIS: ExpectedAxis = ExpectedAxis {
    path: "rules/DEP-001.toml",
    id: python_floor::CYCLE_RULE_ID,
    verifier: VERIFIER_IMPORT_CYCLES,
};
const STAGE_AXIS: ExpectedAxis = ExpectedAxis {
    path: "rules/TST-006.toml",
    id: python_floor::STAGE_RULE_ID,
    verifier: VERIFIER_STAGE_MAPPING,
};
const STALE_AXIS: ExpectedAxis = ExpectedAxis {
    path: "rules/SUP-003.toml",
    id: python_floor::STALE_RULE_ID,
    verifier: VERIFIER_STALE_NOQA,
};

/// Coverage outcome for one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CoverageStatus {
    /// Binding, extraction, and observed run all completed.
    Covered,
    /// At least one required piece of evidence is missing.
    Gap,
}

/// Evidence for one axis: what was requested, what the observed
/// run covered, and why any remainder is a gap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CoverageRow {
    pub rule_id: String,
    pub verifier: String,
    pub status: CoverageStatus,
    pub requested: Vec<String>,
    pub covered: Vec<String>,
    pub gaps: Vec<String>,
}

/// Coverage report for one base/head pair, with the full-profile
/// catalog lint diagnostics and the derived exit code: `2` when
/// any row is a gap or the mandatory check session did not
/// complete, else `1` when the catalog lint has errors, else `0`.
#[derive(Debug, Clone, Serialize)]
pub struct CoverageReport {
    pub base: Option<String>,
    pub head: Option<String>,
    pub rows: Vec<CoverageRow>,
    pub diagnostics: Vec<Diagnostic>,
    pub exit_code: i32,
}

/// Whether one axis catalog binding resolves at the base.
#[derive(Debug, Clone, Default)]
pub struct AxisBinding {
    pub valid: bool,
    pub detail: Option<String>,
}

impl AxisBinding {
    fn invalid(detail: String) -> Self {
        Self {
            valid: false,
            detail: Some(detail),
        }
    }
}

/// Stage mapping extraction outcome, as observed from base bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingFact {
    Matched,
    Violation(String),
    Incomplete(String),
}

/// Binding and extraction facts read from the base tree, beside
/// the observed runs in the report.
#[derive(Debug, Clone, Default)]
pub struct CoverageFacts {
    pub floor_bound: bool,
    pub floor_detail: Option<String>,
    pub cycles_binding: AxisBinding,
    pub stage_binding: AxisBinding,
    pub stale_binding: AxisBinding,
    pub stage_mapping: Option<MappingFact>,
    pub ruff_pin: Option<String>,
}

/// Evaluate coverage rows over a real check report. Pure: every
/// fact about bindings and extraction arrives in `facts`, every
/// observed run in `report`.
pub fn evaluate_coverage(
    report: &Report,
    facts: &CoverageFacts,
    diagnostics: Vec<Diagnostic>,
) -> CoverageReport {
    let rows = vec![
        axis_row(
            report,
            facts,
            &CYCLES_AXIS,
            CYCLES_TOOL,
            &facts.cycles_binding,
            AxisExtra::Cycles,
        ),
        axis_row(
            report,
            facts,
            &STAGE_AXIS,
            STAGE_TOOL,
            &facts.stage_binding,
            AxisExtra::Stage,
        ),
        axis_row(
            report,
            facts,
            &STALE_AXIS,
            LINT_TOOL,
            &facts.stale_binding,
            AxisExtra::Stale,
        ),
    ];
    let exit_code = if rows.iter().any(|row| row.status == CoverageStatus::Gap)
        || report.verdict() == Verdict::Incomplete
    {
        2
    } else if diagnostics.iter().any(Diagnostic::is_error) {
        1
    } else {
        0
    };
    CoverageReport {
        base: report.base().map(str::to_string),
        head: report.head().map(str::to_string),
        rows,
        diagnostics,
        exit_code,
    }
}

/// Axis-specific extraction checks beyond the shared run shape.
enum AxisExtra {
    Cycles,
    Stage,
    Stale,
}

fn axis_row(
    report: &Report,
    facts: &CoverageFacts,
    axis: &ExpectedAxis,
    tool: &str,
    binding: &AxisBinding,
    extra: AxisExtra,
) -> CoverageRow {
    let mut gaps: Vec<String> = Vec::new();
    if !facts.floor_bound {
        gaps.push(
            facts
                .floor_detail
                .clone()
                .unwrap_or_else(|| "no Python floor binding at the base".to_string()),
        );
    }
    if !binding.valid {
        gaps.push(
            binding
                .detail
                .clone()
                .unwrap_or_else(|| "catalog binding missing or invalid at the base".to_string()),
        );
    }
    let (requested, covered) = match report.runs().iter().find(|run| run.tool == tool) {
        None => {
            gaps.push(format!("no observed {tool} run in the check report"));
            (Vec::new(), Vec::new())
        }
        Some(run) => run_gaps(run, tool, &mut gaps),
    };
    match extra {
        AxisExtra::Cycles => {}
        AxisExtra::Stage => stage_gaps(report, facts, &mut gaps),
        AxisExtra::Stale => stale_gaps(report, facts, &mut gaps),
    }
    let status = if gaps.is_empty() {
        CoverageStatus::Covered
    } else {
        CoverageStatus::Gap
    };
    CoverageRow {
        rule_id: axis.id.to_string(),
        verifier: axis.verifier.to_string(),
        status,
        requested,
        covered,
        gaps,
    }
}

/// Run-shape gaps shared by every axis; returns requested and
/// actually covered targets as evidence.
fn run_gaps(run: &Run, tool: &str, gaps: &mut Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut requested = run.requested.clone();
    if requested.is_empty() && run.is_completed() {
        requested = run.targets.clone();
    }
    let covered: Vec<String> = if run.is_completed() {
        run.targets.clone()
    } else {
        gaps.push(match &run.reason {
            Some(reason) => format!("{tool} run did not complete: {reason}"),
            None => format!("{tool} run did not complete ({:?})", run.status),
        });
        Vec::new()
    };
    if requested.is_empty() {
        gaps.push(format!("no requested target for the {tool} axis"));
    }
    if run.is_completed() {
        let covered_set: BTreeSet<&str> = covered.iter().map(String::as_str).collect();
        let missing: Vec<&str> = requested
            .iter()
            .map(String::as_str)
            .filter(|path| !covered_set.contains(path))
            .collect();
        if !missing.is_empty() {
            gaps.push(format!(
                "requested targets not covered by the {tool} run: {}",
                missing.join(", ")
            ));
        }
    }
    if !run.unsupported.is_empty() {
        gaps.push(format!(
            "unsupported targets in the {tool} run: {}",
            run.unsupported.join(", ")
        ));
    }
    (requested, covered)
}

fn stage_gaps(report: &Report, facts: &CoverageFacts, gaps: &mut Vec<String>) {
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
    if report
        .findings()
        .iter()
        .any(|f| f.rule_id == python_floor::STAGE_RULE_ID && f.message.contains("collected zero"))
    {
        gaps.push("declared stage collected zero test nodes".to_string());
    }
}

fn stale_gaps(report: &Report, facts: &CoverageFacts, gaps: &mut Vec<String>) {
    let Some(pin) = &facts.ruff_pin else {
        gaps.push("the pinned Ruff version was not loaded from the base".to_string());
        return;
    };
    let Some(run) = report.runs().iter().find(|run| run.tool == LINT_TOOL) else {
        return;
    };
    if run.version.as_deref() != Some(pin.as_str()) {
        gaps.push(format!(
            "Ruff run version {:?} does not match the base pin {pin}",
            run.version
        ));
    }
}

/// Run the protected check over one base/head pair and evaluate
/// Python coverage over its real runs. Catalog bindings, the
/// floor declaration, the stage mapping, and the Ruff pin are
/// read at the base; the head supplies only checked code and
/// data. The shipped catalog is linted under the full profile.
pub fn run_coverage(cwd: &Path, base: &str, head: &str) -> CoverageReport {
    let diagnostics =
        lint_catalog_sources(&embedded_sources(), &DoctorProfile::Full.doctor_options())
            .diagnostics;
    let pair = (|| -> Result<(String, String), String> {
        let base_oid = git::resolve_commit(cwd, base).map_err(|err| err.to_string())?;
        let head_oid = git::resolve_commit(cwd, head).map_err(|err| err.to_string())?;
        Ok((base_oid, head_oid))
    })();
    let (base_oid, head_oid) = match pair {
        Ok(pair) => pair,
        Err(reason) => {
            let report = Report::new(None, None, Vec::new(), Vec::new(), Some(reason.clone()));
            let facts = CoverageFacts {
                floor_detail: Some(format!("cannot resolve the coverage pair: {reason}")),
                ..CoverageFacts::default()
            };
            return evaluate_coverage(&report, &facts, diagnostics);
        }
    };
    let outcome =
        protected_inputs::check_protected(cwd, &base_oid, &head_oid, None, ReviewInput::Absent);
    let facts = load_facts(cwd, &base_oid);
    evaluate_coverage(&outcome.report, &facts, diagnostics)
}

fn load_facts(dir: &Path, base_oid: &str) -> CoverageFacts {
    let mut facts = CoverageFacts {
        cycles_binding: load_axis_binding(dir, base_oid, &CYCLES_AXIS),
        stage_binding: load_axis_binding(dir, base_oid, &STAGE_AXIS),
        stale_binding: load_axis_binding(dir, base_oid, &STALE_AXIS),
        ruff_pin: base_bindings::load_expected_ruff_version(dir, base_oid).ok(),
        ..CoverageFacts::default()
    };
    match python_floor::load_gate(dir, base_oid) {
        python_floor::FloorGate::Disabled => {
            facts.floor_detail = Some(format!("no Python floor declaration at base {base_oid}"));
        }
        python_floor::FloorGate::Failed(reason) => {
            facts.floor_detail = Some(reason);
        }
        python_floor::FloorGate::Bound(prepared) => {
            facts.floor_bound = true;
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

/// Validate one axis catalog record read as a regular blob at the
/// base: id, verifier, active status, and a resolving binding.
fn load_axis_binding(dir: &Path, base_oid: &str, axis: &ExpectedAxis) -> AxisBinding {
    let invalid = |detail: String| AxisBinding::invalid(detail);
    let blob = match git::read_snapshot_blob_at_oid(dir, base_oid, axis.path) {
        Ok(Some(blob)) => blob,
        Ok(None) => return invalid(format!("{} missing at base {base_oid}", axis.path)),
        Err(err) => {
            return invalid(format!(
                "cannot read {} at base {base_oid}: {err}",
                axis.path
            ));
        }
    };
    if blob.kind != SnapshotBlobKind::Regular {
        return invalid(format!(
            "{} is not a regular file at base {base_oid}",
            axis.path
        ));
    }
    let text = match String::from_utf8(blob.content) {
        Ok(text) => text,
        Err(_) => {
            return invalid(format!(
                "{} is not valid UTF-8 at base {base_oid}",
                axis.path
            ));
        }
    };
    let parsed = parse_record(axis.path.to_string(), &text);
    if let Some(diag) = parsed.diagnostics.iter().find(|d| d.is_error()) {
        return invalid(format!(
            "invalid catalog record at base: {}: {}",
            diag.code, diag.message
        ));
    }
    let Some(record) = parsed.record else {
        return invalid("invalid catalog record at base: no record parsed".to_string());
    };
    if record.id != axis.id {
        return invalid(format!(
            "catalog record at base has id {:?}, expected {:?}",
            record.id, axis.id
        ));
    }
    if record.verifier != axis.verifier {
        return invalid(format!(
            "catalog record at base has verifier {:?}, expected {:?}",
            record.verifier, axis.verifier
        ));
    }
    if record.status != Status::Active {
        return invalid(format!(
            "catalog record at base is not active (status {:?})",
            record.status.as_str()
        ));
    }
    if !record.binding.resolves() {
        return invalid("catalog binding at base has no gate".to_string());
    }
    AxisBinding {
        valid: true,
        detail: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swe_model::{Finding, Run, RunStatus};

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

    fn facts_ok() -> CoverageFacts {
        let bound = || AxisBinding {
            valid: true,
            detail: None,
        };
        CoverageFacts {
            floor_bound: true,
            floor_detail: None,
            cycles_binding: bound(),
            stage_binding: bound(),
            stale_binding: bound(),
            stage_mapping: Some(MappingFact::Matched),
            ruff_pin: Some(PIN.to_string()),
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
            ],
            None,
        )
    }

    fn row<'a>(report: &'a CoverageReport, rule_id: &str) -> &'a CoverageRow {
        report
            .rows
            .iter()
            .find(|row| row.rule_id == rule_id)
            .expect("axis row present")
    }

    #[test]
    fn full_triple_is_covered() {
        let report = evaluate_coverage(&covered_report(), &facts_ok(), Vec::new());
        assert_eq!(report.exit_code, 0, "{report:?}");
        for rule_id in [CYCLES_AXIS.id, STAGE_AXIS.id, STALE_AXIS.id] {
            let row = row(&report, rule_id);
            assert_eq!(row.status, CoverageStatus::Covered, "{row:?}");
            assert_eq!(row.requested, row.covered, "{row:?}");
            assert!(row.gaps.is_empty(), "{row:?}");
        }
    }

    #[test]
    fn missing_binding_is_a_gap_even_when_the_native_run_passes() {
        let mut facts = facts_ok();
        facts.stage_binding = AxisBinding::invalid("rules/TST-006.toml missing at base".into());
        let report = evaluate_coverage(&covered_report(), &facts, Vec::new());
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
    fn missing_extraction_is_a_gap_even_when_collection_completes() {
        let mut facts = facts_ok();
        facts.stage_mapping = Some(MappingFact::Incomplete("workflow unreadable".into()));
        let report = evaluate_coverage(&covered_report(), &facts, Vec::new());
        let stage = row(&report, STAGE_AXIS.id);
        assert_eq!(stage.status, CoverageStatus::Gap);
        assert!(
            stage.gaps.iter().any(|g| g.contains("mapping incomplete")),
            "{stage:?}"
        );

        let mut broken = covered_report();
        let runs = broken.runs().to_vec();
        let runs: Vec<Run> = runs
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
        let report = evaluate_coverage(&broken, &facts_ok(), Vec::new());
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
        let evaluated = evaluate_coverage(&report, &facts_ok(), Vec::new());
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
        let evaluated = evaluate_coverage(&zero, &facts_ok(), Vec::new());
        let stage = row(&evaluated, STAGE_AXIS.id);
        assert_eq!(stage.status, CoverageStatus::Gap);
        assert!(stage.gaps.iter().any(|g| g.contains("zero")), "{stage:?}");
    }

    #[test]
    fn stale_axis_needs_the_base_ruff_pin() {
        let mut facts = facts_ok();
        facts.ruff_pin = Some("0.11.12".to_string());
        let report = evaluate_coverage(&covered_report(), &facts, Vec::new());
        let stale = row(&report, STALE_AXIS.id);
        assert_eq!(stale.status, CoverageStatus::Gap);
        assert!(
            stale
                .gaps
                .iter()
                .any(|g| g.contains("does not match the base pin")),
            "{stale:?}"
        );
        assert_eq!(row(&report, CYCLES_AXIS.id).status, CoverageStatus::Covered);
    }

    #[test]
    fn unbound_floor_and_missing_target_are_gaps() {
        let mut facts = facts_ok();
        facts.floor_bound = false;
        facts.floor_detail = Some("no Python floor declaration at base".into());
        let report = evaluate_coverage(&covered_report(), &facts, Vec::new());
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
        let report = evaluate_coverage(&no_target, &facts, Vec::new());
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
        let report = evaluate_coverage(&covered_report(), &facts_ok(), diagnostics);
        assert!(
            report
                .rows
                .iter()
                .all(|r| r.status == CoverageStatus::Covered)
        );
        assert_eq!(report.exit_code, 1);
    }
}
