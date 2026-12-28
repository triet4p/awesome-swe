//! Multi-language coverage over one real protected check run.
//!
//! One report carries one row per floor axis per declared
//! language: under a shared rule id the language field is what
//! distinguishes one language leg from another (Python, Rust,
//! Java, or C++). A language the base does not declare
//! contributes no rows; a declared language whose binding,
//! extraction, or observed run is missing contributes gap
//! rows with the reason on each row, and any required gap
//! makes the exit code `2`. Evidence is never borrowed across
//! languages: a Rust row is covered only by its own leg's
//! completed run over every requested target, a Python row
//! only by its own, a Java row only by its own, and a C++ row
//! only by its own.

use std::path::Path;

use serde::Serialize;
use swe_context::git::{self, SnapshotBlobKind};
use swe_model::{Report, Run, Verdict};
use swe_registry::{
    Diagnostic, DoctorProfile, Status, VERIFIER_IMPORT_CYCLES, VERIFIER_STAGE_MAPPING,
    VERIFIER_SUPPRESSION, embedded_sources, lint_catalog_sources, parse_record,
};

use self::cpp::{self as cpp_coverage, CppCoverageFacts};
use self::java::{self as java_coverage, JavaCoverageFacts};
use crate::python_coverage::{self, PythonCoverageFacts};

/// Tool name stamped on the Rust import-graph leg.
const RUST_CYCLES_TOOL: &str = "dep-001:rust-import-cycles";
/// Tool name stamped on the Rust test-collection leg.
const RUST_COLLECTION_TOOL: &str = "cargo-test";
/// Tool name stamped on the Rust suppression leg.
const RUST_SUPPRESSION_TOOL: &str = "sup-001:rust-suppression";

/// One expected catalog binding for a coverage axis: its tree
/// path, rule id, language, and verifier routing key.
pub(crate) struct ExpectedAxis {
    pub language: CoverageLanguage,
    pub path: &'static str,
    pub id: &'static str,
    pub verifier: &'static str,
}

pub(crate) const RUST_CYCLES_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Rust,
    path: "rules/DEP-001.toml",
    id: "DEP-001",
    verifier: VERIFIER_IMPORT_CYCLES,
};
pub(crate) const RUST_STAGE_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Rust,
    path: "rules/TST-006.toml",
    id: "TST-006",
    verifier: VERIFIER_STAGE_MAPPING,
};
pub(crate) const RUST_SUPPRESSION_AXIS: ExpectedAxis = ExpectedAxis {
    language: CoverageLanguage::Rust,
    path: "rules/SUP-001.toml",
    id: "SUP-001",
    verifier: VERIFIER_SUPPRESSION,
};

/// Every declared-language axis descriptor in deterministic order.
/// Preview uses these names and meanings for its planned axes without
/// ever calling [`evaluate_coverage`] or claiming covered evidence.
pub(crate) fn axis_specs() -> Vec<&'static ExpectedAxis> {
    vec![
        &python_coverage::CYCLES_AXIS,
        &python_coverage::STAGE_AXIS,
        &python_coverage::STALE_AXIS,
        &python_coverage::SUPPRESSION_AXIS,
        &RUST_CYCLES_AXIS,
        &RUST_STAGE_AXIS,
        &RUST_SUPPRESSION_AXIS,
        &cpp::CYCLES_AXIS,
        &cpp::STAGE_AXIS,
        &cpp::SUPPRESSION_AXIS,
        &java::CYCLES_AXIS,
        &java::STAGE_AXIS,
        &java::SUPPRESSION_AXIS,
    ]
}

/// The floor language one coverage row measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CoverageLanguage {
    Python,
    Rust,
    Java,
    Cpp,
}

impl CoverageLanguage {
    /// Lowercase language name used in text output.
    pub fn as_str(self) -> &'static str {
        match self {
            CoverageLanguage::Python => "python",
            CoverageLanguage::Rust => "rust",
            CoverageLanguage::Java => "java",
            CoverageLanguage::Cpp => "cpp",
        }
    }
}

/// Coverage outcome for one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CoverageStatus {
    /// Binding, extraction, and observed run all completed.
    Covered,
    /// At least one required piece of evidence is missing.
    Gap,
}

/// Evidence for one axis of one language: what was requested,
/// what the observed run covered, and why any remainder is a gap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CoverageRow {
    pub language: CoverageLanguage,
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxisBinding {
    pub valid: bool,
    pub detail: Option<String>,
}

impl AxisBinding {
    pub(crate) fn invalid(detail: String) -> Self {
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

/// Rust facts read from the base tree, beside the observed runs
/// in the report. Absent means the base declares no Rust floor;
/// declared-but-unbound means it declares one that did not load.
#[derive(Debug, Clone, Default)]
pub struct RustCoverageFacts {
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

/// Evaluate coverage rows over a real check report. Pure: every
/// fact about bindings and extraction arrives in the per-language
/// facts, every observed run in `report`. Only declared languages
/// contribute rows.
pub fn evaluate_coverage(
    report: &Report,
    python: &PythonCoverageFacts,
    rust: &RustCoverageFacts,
    java: &JavaCoverageFacts,
    cpp: &CppCoverageFacts,
    diagnostics: Vec<Diagnostic>,
) -> CoverageReport {
    let mut rows: Vec<CoverageRow> = Vec::new();
    if python.declared {
        rows.extend(python_coverage::rows(report, python));
    }
    if rust.declared {
        rows.extend(rust_rows(report, python, rust, java, cpp));
    }
    if java.declared {
        rows.extend(java_coverage::rows(report, java));
    }
    if cpp.declared {
        rows.extend(cpp_coverage::rows(report, cpp));
    }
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

/// How one leg's requested targets relate to its covered
/// targets: path legs request the paths they cover, while the
/// collection leg requests stage/job/step and profile tokens
/// and covers test source paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunShape {
    Paths,
    CollectionTokens,
}

/// Build one axis row from its binding fact, the shared
/// run-shape gaps of its own leg's tool, and axis-specific
/// extra gaps computed by the owning language.
pub(crate) fn axis_row(
    report: &Report,
    axis: &ExpectedAxis,
    tool: &str,
    shape: RunShape,
    binding: &AxisBinding,
    floor_gap: Option<String>,
    extra_gaps: Vec<String>,
) -> CoverageRow {
    let mut gaps: Vec<String> = Vec::new();
    if let Some(gap) = floor_gap {
        gaps.push(gap);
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
        Some(run) => run_gaps(run, tool, shape, &mut gaps),
    };
    gaps.extend(extra_gaps);
    let status = if gaps.is_empty() {
        CoverageStatus::Covered
    } else {
        CoverageStatus::Gap
    };
    CoverageRow {
        language: axis.language,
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
pub(crate) fn run_gaps(
    run: &Run,
    tool: &str,
    shape: RunShape,
    gaps: &mut Vec<String>,
) -> (Vec<String>, Vec<String>) {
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
        match shape {
            RunShape::Paths => {
                let covered_set: std::collections::BTreeSet<&str> =
                    covered.iter().map(String::as_str).collect();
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
            RunShape::CollectionTokens => {
                if covered.is_empty() {
                    gaps.push(format!("{tool} run completed over no targets"));
                }
            }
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

pub(crate) fn floor_gap(
    facts_bound: bool,
    detail: &Option<String>,
    fallback: &str,
) -> Option<String> {
    if facts_bound {
        None
    } else {
        Some(detail.clone().unwrap_or_else(|| fallback.to_string()))
    }
}

fn rust_rows(
    report: &Report,
    python: &PythonCoverageFacts,
    rust: &RustCoverageFacts,
    java: &JavaCoverageFacts,
    cpp: &CppCoverageFacts,
) -> Vec<CoverageRow> {
    let gap = || {
        floor_gap(
            rust.floor_bound,
            &rust.floor_detail,
            "no Rust floor binding at the base",
        )
    };
    vec![
        axis_row(
            report,
            &RUST_CYCLES_AXIS,
            RUST_CYCLES_TOOL,
            RunShape::Paths,
            &rust.cycles_binding,
            gap(),
            Vec::new(),
        ),
        axis_row(
            report,
            &RUST_STAGE_AXIS,
            RUST_COLLECTION_TOOL,
            RunShape::CollectionTokens,
            &rust.stage_binding,
            gap(),
            rust_stage_gaps(report, python, rust, java, cpp),
        ),
        axis_row(
            report,
            &RUST_SUPPRESSION_AXIS,
            RUST_SUPPRESSION_TOOL,
            RunShape::Paths,
            &rust.suppression_binding,
            gap(),
            Vec::new(),
        ),
    ]
}

/// Rust stage gaps beyond the collection run shape. The mapping
/// and empty-collection findings the check merged into the
/// report carry no language, so they are attributed by the
/// declared workflow path and stage id, excluding the findings
/// the Python, Java, and C++ mapping facts already account
/// for and the Java and C++ legs' per-module/per-unit
/// empty-collection findings; an unreadable-workflow reason
/// segment is attributed the same way, by subtracting the
/// Python and C++ segments the facts name.
fn rust_stage_gaps(
    report: &Report,
    python: &PythonCoverageFacts,
    rust: &RustCoverageFacts,
    java: &JavaCoverageFacts,
    cpp: &CppCoverageFacts,
) -> Vec<String> {
    let mut gaps: Vec<String> = Vec::new();
    match &rust.stage_mapping {
        Some(MappingFact::Matched) | None => {}
        Some(MappingFact::Violation(detail)) => {
            gaps.push(format!(
                "stage mapping does not match the declared stage: {detail}"
            ));
        }
        Some(MappingFact::Incomplete(detail)) => {
            gaps.push(format!("stage mapping incomplete: {detail}"));
        }
    }
    if let (Some(stage_id), Some(workflow)) = (&rust.stage_id, &rust.workflow) {
        let stage_token = format!("{stage_id:?}");
        let python_violation = match &python.stage_mapping {
            Some(MappingFact::Violation(detail))
                if python.stage_id.as_deref() == Some(stage_id.as_str())
                    && python.workflow.as_deref() == Some(workflow.as_str()) =>
            {
                Some(format!(
                    "stage {stage_id:?} is not mapped in workflow {workflow:?}: {detail}"
                ))
            }
            _ => None,
        };
        let java_violation = match &java.stage_mapping {
            Some(MappingFact::Violation(detail))
                if java.stage_id.as_deref() == Some(stage_id.as_str())
                    && java.workflow.as_deref() == Some(workflow.as_str()) =>
            {
                Some(format!(
                    "stage {stage_id:?} is not mapped in workflow {workflow:?}: {detail}"
                ))
            }
            _ => None,
        };
        let cpp_violation = match &cpp.stage_mapping {
            Some(MappingFact::Violation(detail))
                if cpp.stage_id.as_deref() == Some(stage_id.as_str())
                    && cpp.workflow.as_deref() == Some(workflow.as_str()) =>
            {
                Some(format!(
                    "stage {stage_id:?} is not mapped in workflow {workflow:?}: {detail}"
                ))
            }
            _ => None,
        };
        let mut python_claimed = false;
        let mut java_claimed = false;
        let mut cpp_claimed = false;
        for finding in report.findings() {
            if finding.rule_id != RUST_STAGE_AXIS.id
                || finding.path != *workflow
                || !finding.message.contains(&stage_token)
            {
                continue;
            }
            if !python_claimed && python_violation.as_deref() == Some(finding.message.as_str()) {
                python_claimed = true;
                continue;
            }
            if !java_claimed && java_violation.as_deref() == Some(finding.message.as_str()) {
                java_claimed = true;
                continue;
            }
            if !cpp_claimed && cpp_violation.as_deref() == Some(finding.message.as_str()) {
                cpp_claimed = true;
                continue;
            }
            if finding.message.contains("collected zero")
                && !finding.message.contains("in module '")
                && !finding.message.contains("in unit '")
            {
                gaps.push("declared stage collected zero test nodes".to_string());
            } else if finding.message.contains("is not mapped in workflow") {
                gaps.push(format!(
                    "stage mapping does not match the declared stage: {}",
                    finding.message
                ));
            }
        }
    }
    if !matches!(rust.stage_mapping, Some(MappingFact::Incomplete(_)))
        && let Some(reason) = report.reason()
    {
        let mut remaining = reason.to_string();
        if let Some(MappingFact::Incomplete(detail)) = &python.stage_mapping {
            let segment = format!("stage mapping incomplete: {detail}");
            if let Some(at) = remaining.find(&segment) {
                remaining.replace_range(at..at + segment.len(), "");
            }
        }
        if let Some(MappingFact::Incomplete(detail)) = &cpp.stage_mapping {
            let segment = format!("stage mapping incomplete: {detail}");
            if let Some(at) = remaining.find(&segment) {
                remaining.replace_range(at..at + segment.len(), "");
            }
        }
        if let Some(at) = remaining.find("stage mapping incomplete:") {
            let tail = &remaining[at..];
            let detail = tail
                .split(';')
                .next()
                .unwrap_or(tail)
                .trim()
                .trim_start_matches("stage mapping incomplete:")
                .trim();
            gaps.push(format!("stage mapping incomplete: {detail}"));
        }
    }
    gaps
}

/// Run the protected check over one base/head pair and evaluate
/// coverage over its real runs for every language the base
/// declares. Catalog bindings, floor declarations, stage
/// mappings, and pins are read at the base; the head supplies
/// only checked code and data. The shipped catalog is linted
/// under the full profile.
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
            let python = PythonCoverageFacts {
                declared: true,
                floor_detail: Some(format!("cannot resolve the coverage pair: {reason}")),
                ..PythonCoverageFacts::default()
            };
            return evaluate_coverage(
                &report,
                &python,
                &RustCoverageFacts::default(),
                &JavaCoverageFacts::default(),
                &CppCoverageFacts::default(),
                diagnostics,
            );
        }
    };
    let outcome = crate::protected_inputs::check_protected(
        cwd,
        &base_oid,
        &head_oid,
        None,
        crate::protected_inputs::ReviewInput::Absent,
    );
    let python = python_coverage::load_facts(cwd, &base_oid);
    let rust = load_rust_facts(cwd, &base_oid);
    let java = java_coverage::load_facts(cwd, &base_oid);
    let cpp = cpp_coverage::load_facts(cwd, &base_oid);
    evaluate_coverage(&outcome.report, &python, &rust, &java, &cpp, diagnostics)
}

pub(crate) fn load_rust_facts(dir: &Path, base_oid: &str) -> RustCoverageFacts {
    let mut facts = RustCoverageFacts {
        cycles_binding: load_axis_binding(
            dir,
            base_oid,
            RUST_CYCLES_AXIS.path,
            RUST_CYCLES_AXIS.id,
            None,
        ),
        stage_binding: load_axis_binding(
            dir,
            base_oid,
            RUST_STAGE_AXIS.path,
            RUST_STAGE_AXIS.id,
            None,
        ),
        suppression_binding: load_axis_binding(
            dir,
            base_oid,
            RUST_SUPPRESSION_AXIS.path,
            RUST_SUPPRESSION_AXIS.id,
            None,
        ),
        ..RustCoverageFacts::default()
    };
    match crate::rust_floor::load_gate(dir, base_oid) {
        crate::rust_floor::FloorGate::Disabled => {}
        crate::rust_floor::FloorGate::Failed(reason) => {
            facts.declared = true;
            facts.floor_detail = Some(reason);
        }
        crate::rust_floor::FloorGate::Bound(prepared) => {
            facts.declared = true;
            facts.floor_bound = true;
            facts.stage_id = Some(prepared.floor.stage.id.clone());
            facts.workflow = Some(prepared.floor.workflow.clone());
            facts.stage_mapping =
                rust_workflow_readability(prepared.workflow.as_deref(), &prepared.floor.workflow);
        }
    }
    facts
}

/// Workflow readability the merged check report cannot attribute
/// per language: a missing workflow is a mapping violation and
/// unreadable YAML is incomplete. A readable workflow yields no
/// fact here; the observed findings carry that outcome.
fn rust_workflow_readability(workflow: Option<&str>, path: &str) -> Option<MappingFact> {
    let Some(text) = workflow else {
        return Some(MappingFact::Violation(format!("missing workflow {path:?}")));
    };
    match serde_yaml_ng::from_str::<serde_yaml_ng::Value>(text) {
        Ok(value) => {
            let root = untagged(&value);
            if matches!(root, serde_yaml_ng::Value::Mapping(_)) {
                None
            } else {
                Some(MappingFact::Incomplete(
                    "workflow root is not a mapping".to_string(),
                ))
            }
        }
        Err(err) => Some(MappingFact::Incomplete(format!(
            "invalid workflow YAML: {err}"
        ))),
    }
}

fn untagged(value: &serde_yaml_ng::Value) -> &serde_yaml_ng::Value {
    match value {
        serde_yaml_ng::Value::Tagged(tagged) => untagged(&tagged.value),
        other => other,
    }
}

/// Validate one axis catalog record read as a regular blob at the
/// base: id, active status, and a resolving binding. When
/// `verifier` is given the record must also route to it; the
/// Rust legs reuse the shared records' ids without adopting
/// their language-specific routing.
pub(crate) fn load_axis_binding(
    dir: &Path,
    base_oid: &str,
    path: &str,
    id: &str,
    verifier: Option<&str>,
) -> AxisBinding {
    let invalid = |detail: String| AxisBinding::invalid(detail);
    let blob = match git::read_snapshot_blob_at_oid(dir, base_oid, path) {
        Ok(Some(blob)) => blob,
        Ok(None) => return invalid(format!("{path} missing at base {base_oid}")),
        Err(err) => {
            return invalid(format!("cannot read {path} at base {base_oid}: {err}"));
        }
    };
    if blob.kind != SnapshotBlobKind::Regular {
        return invalid(format!("{path} is not a regular file at base {base_oid}"));
    }
    let text = match String::from_utf8(blob.content) {
        Ok(text) => text,
        Err(_) => {
            return invalid(format!("{path} is not valid UTF-8 at base {base_oid}"));
        }
    };
    let parsed = parse_record(path.to_string(), &text);
    if let Some(diag) = parsed.diagnostics.iter().find(|d| d.is_error()) {
        return invalid(format!(
            "invalid catalog record at base: {}: {}",
            diag.code, diag.message
        ));
    }
    let Some(record) = parsed.record else {
        return invalid("invalid catalog record at base: no record parsed".to_string());
    };
    if record.id != id {
        return invalid(format!(
            "catalog record at base has id {:?}, expected {id:?}",
            record.id
        ));
    }
    if let Some(expected) = verifier
        && record.verifier != expected
    {
        return invalid(format!(
            "catalog record at base has verifier {:?}, expected {expected:?}",
            record.verifier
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

pub(crate) mod cpp;
pub(crate) mod java;

#[cfg(test)]
mod tests;
