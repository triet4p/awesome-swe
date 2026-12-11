//! Python floor parts merged into the protected-inputs verdict.
//!
//! Declaration and pins are bound from the base tree (see
//! `base_bindings`); legs run over the head side and merge into
//! the one protected report, so one verdict derivation decides
//! `2 > 1 > 0` and measured blockers survive an incomplete leg.
//! The Ruff lint run is reused, never repeated: the stale binding
//! only re-stamps its native diagnostic. No `noqa` text is parsed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use swe_adapter::python::{PyrightRun, PytestRun, PythonRun};
use swe_adapter::ruff::RuffRunStatus;
use swe_adapter::ruff_format::RuffFormatRun;
use swe_check::import_cycles::{ImportCycleBinding, ImportEdge};
use swe_context::git::{Changeset, HeadLineRange};
use swe_context::python::{self as python_graph, ModuleEdge};
use swe_model::{Finding, Report, Run, RunStatus};
use swe_policy::python_floor::{
    MappingOutcome, MappingVerdict, PythonFloor, PythonFloorPins, evaluate_mapping,
};

use crate::base_bindings;
use crate::scope::{materialize_stage_paths, materialize_type_root, snapshot_scratch_dir};

/// Rule identifier for new-import-cycle findings.
pub(crate) const CYCLE_RULE_ID: &str = "DEP-001";
/// Rule identifier for stage mapping and empty-collection findings.
pub(crate) const STAGE_RULE_ID: &str = "TST-006";
/// Rule identifier bound to a stale inline suppression diagnostic.
pub(crate) const STALE_RULE_ID: &str = "SUP-003";
const FORMAT_RULE_ID: &str = "ruff-format";
const ERROR: &str = "error";
/// The one native form the stale binding covers: an inline
/// `# noqa: F401` suppressing nothing, from the pinned Ruff run.
const BOUND_STALE_MESSAGE: &str = "Unused `noqa` directive (unused: `F401`)";

/// One floor evaluation mapped into report vocabulary.
#[derive(Debug, Clone, Default)]
pub(crate) struct FloorParts {
    pub findings: Vec<Finding>,
    pub runs: Vec<Run>,
    pub reason: Option<String>,
}

/// Declaration, pins, and base workflow text resolved from base.
#[derive(Debug, Clone)]
pub(crate) struct PreparedFloor {
    pub floor: PythonFloor,
    pub pins: PythonFloorPins,
    pub workflow: Option<String>,
}

/// Outcome of loading the floor binding at the base.
#[derive(Debug, Clone)]
pub(crate) enum FloorGate {
    /// No declaration at the base: plain protected check, unchanged.
    Disabled,
    /// Declaration, pins, and workflow loaded from the base.
    Bound(Box<PreparedFloor>),
    /// Declared but unloadable: required incomplete, with reason.
    Failed(String),
}

/// Resolve the floor gate at `base_oid` from base-tree bytes only.
pub(crate) fn load_gate(dir: &Path, base_oid: &str) -> FloorGate {
    let failed = |what: &str, err: String| {
        FloorGate::Failed(format!("cannot load the {what} at base {base_oid}: {err}"))
    };
    let floor = match base_bindings::load_floor_declaration(dir, base_oid) {
        Ok(Some(floor)) => floor,
        Ok(None) => return FloorGate::Disabled,
        Err(err) => return failed("Python floor declaration", err.to_string()),
    };
    let pins = match base_bindings::load_floor_pins(dir, base_oid) {
        Ok(pins) => pins,
        Err(err) => return failed("Python floor pins", err.to_string()),
    };
    match base_bindings::load_floor_workflow(dir, base_oid, &floor.workflow) {
        Ok(workflow) => FloorGate::Bound(Box::new(PreparedFloor {
            floor,
            pins,
            workflow,
        })),
        Err(err) => failed("declared workflow", err.to_string()),
    }
}

/// Parts for an unloadable binding: one failed required run.
pub(crate) fn binding_failure_parts(reason: &str) -> FloorParts {
    let (run, _) = failed_leg(
        "python-floor:binding",
        Vec::new(),
        Vec::new(),
        reason.to_string(),
    );
    FloorParts {
        findings: Vec::new(),
        runs: vec![run],
        reason: Some(reason.to_string()),
    }
}

/// A required run skeleton; callers fill coverage fields.
fn leg(tool: &str, status: RunStatus, rules: Vec<String>) -> Run {
    Run {
        tool: tool.to_string(),
        required: true,
        status,
        rules,
        ..Default::default()
    }
}

fn failed_leg(
    tool: &str,
    rules: Vec<String>,
    requested: Vec<String>,
    reason: String,
) -> (Run, String) {
    let mut run = leg(tool, RunStatus::Failed, rules);
    run.requested = requested;
    run.reason = Some(reason.clone());
    (run, reason)
}

fn map_status(status: RuffRunStatus) -> RunStatus {
    match status {
        RuffRunStatus::Completed => RunStatus::Completed,
        RuffRunStatus::MissingTool => RunStatus::MissingTool,
        RuffRunStatus::VersionMismatch => RunStatus::VersionMismatch,
        RuffRunStatus::Failed => RunStatus::Failed,
    }
}

fn finding(rule_id: &str, path: &str, line: u32, column: u32, message: String) -> Finding {
    Finding {
        rule_id: rule_id.to_string(),
        severity: ERROR.to_string(),
        path: path.to_string(),
        line,
        column,
        message,
    }
}

/// Judge new head edges against the base graph.
fn cycle_findings(
    base_edges: &[ModuleEdge],
    head_edges: &[ModuleEdge],
) -> Result<Vec<Finding>, String> {
    let convert = |edges: &[ModuleEdge]| -> Vec<ImportEdge> {
        edges
            .iter()
            .map(|edge| ImportEdge {
                from: edge.from.clone(),
                to: edge.to.clone(),
                path: edge.path.clone(),
                line: edge.span.start_line,
                column: edge.span.start_column,
                end_line: edge.span.end_line,
                end_column: edge.span.end_column,
            })
            .collect()
    };
    let binding = ImportCycleBinding {
        rule_id: CYCLE_RULE_ID,
        severity: ERROR,
    };
    swe_check::import_cycles::check(&convert(base_edges), &convert(head_edges), &binding)
        .map(|found| {
            found
                .into_iter()
                .map(|cycle| {
                    finding(
                        &cycle.rule_id,
                        &cycle.path,
                        cycle.line,
                        cycle.column,
                        cycle.message,
                    )
                })
                .collect()
        })
        .map_err(|err| err.to_string())
}

/// Import-cycle leg over both resolved commits. A graph that cannot
/// be built is a failed required run plus a reason, never clean.
fn cycle_leg(
    cwd: &Path,
    base_oid: &str,
    head_oid: &str,
    floor: &PythonFloor,
    shared_head: Option<&Result<python_graph::ImportGraph, python_graph::ImportGraphError>>,
) -> (Vec<Finding>, Run, Option<String>) {
    let rules = vec![CYCLE_RULE_ID.to_string()];
    let fail = |detail: String| {
        let (run, why) = failed_leg("dep-001:import-cycles", rules.clone(), Vec::new(), detail);
        (Vec::new(), run, Some(why))
    };
    let base = match python_graph::build_graph_at_oid(cwd, base_oid, &floor.import_root) {
        Ok(graph) => graph,
        Err(err) => return fail(format!("import graph incomplete: {err}")),
    };
    let built;
    let head = match shared_head {
        Some(Ok(graph)) => graph,
        Some(Err(err)) => return fail(format!("import graph incomplete: {err}")),
        None => {
            built = python_graph::build_graph_at_oid(cwd, head_oid, &floor.import_root);
            match &built {
                Ok(graph) => graph,
                Err(err) => return fail(format!("import graph incomplete: {err}")),
            }
        }
    };
    match cycle_findings(&base.edges, &head.edges) {
        Ok(findings) => {
            let paths: Vec<String> = head.modules.values().cloned().collect();
            let mut run = leg("dep-001:import-cycles", RunStatus::Completed, rules);
            run.targets = paths.clone();
            run.requested = paths;
            (findings, run, None)
        }
        Err(message) => fail(format!("import cycle check incomplete: {message}")),
    }
}

/// Format drift findings under the completed format run.
fn format_parts(run: &RuffFormatRun) -> (Vec<Finding>, Run) {
    let findings = run
        .reformatted
        .iter()
        .map(|path| {
            finding(
                FORMAT_RULE_ID,
                path,
                1,
                1,
                "Ruff format would reformat this file".to_string(),
            )
        })
        .collect();
    let done = run.is_completed();
    let mut mapped = leg("ruff-format", map_status(run.status), Vec::new());
    if done {
        mapped.targets = run.targets.clone();
    }
    mapped.requested = run.targets.clone();
    mapped.version = run.version.clone();
    mapped.native_exit = done.then_some(run.native_exit).flatten();
    mapped.reason = run.reason.clone();
    (findings, mapped)
}

/// Typed findings: native codes kept; only error severity blocks.
fn typed_parts(run: &PyrightRun) -> (Vec<Finding>, Run) {
    let findings = run
        .diagnostics
        .iter()
        .map(|d| Finding {
            rule_id: d.code.clone().unwrap_or_else(|| "pyright".to_string()),
            severity: if d.severity == "error" {
                ERROR.to_string()
            } else {
                "advisory".to_string()
            },
            path: d.path.clone(),
            line: d.line,
            column: d.column,
            message: d.message.clone(),
        })
        .collect();
    let done = run.is_completed();
    let mut mapped = leg("pyright", map_status(run.status), Vec::new());
    if done {
        mapped.targets = run.targets.clone();
    }
    mapped.requested = run.targets.clone();
    mapped.version = run.version.clone();
    mapped.native_exit = done.then_some(run.native_exit).flatten();
    mapped.reason = run.reason.clone();
    (findings, mapped)
}

/// Collection outcome: requested stays visible while only collected
/// text is covered; any unsupported path is a required gap, so the
/// leg is incomplete beside measured blockers elsewhere. A clean
/// completion over zero nodes is a measured empty stage.
fn collection_parts(
    run: &PytestRun,
    floor: &PythonFloor,
) -> (Vec<Finding>, Run, Option<String>, bool) {
    let clean = run.is_completed() && run.unsupported.is_empty();
    let mut findings = Vec::new();
    if clean && run.node_ids.is_empty() {
        let path = run
            .collectible
            .first()
            .or_else(|| run.targets.first())
            .cloned()
            .unwrap_or_else(|| floor.stage.paths.join(","));
        findings.push(finding(
            STAGE_RULE_ID,
            &path,
            1,
            1,
            format!(
                "declared stage {:?} collected zero test nodes",
                floor.stage.id
            ),
        ));
    }
    let reason = if !run.unsupported.is_empty() {
        Some(format!(
            "pytest collection incomplete: unsupported paths need candidate import: {}",
            run.unsupported.join(", ")
        ))
    } else if !clean {
        run.reason
            .as_ref()
            .map(|d| format!("pytest collection incomplete: {d}"))
    } else {
        None
    };
    let status = if clean {
        RunStatus::Completed
    } else {
        RunStatus::Failed
    };
    let mut mapped = leg("pytest", status, vec![STAGE_RULE_ID.to_string()]);
    if run.is_completed() {
        mapped.targets = run.collectible.clone();
    }
    mapped.requested = run.targets.clone();
    mapped.unsupported = run.unsupported.clone();
    mapped.version = run.version.clone();
    mapped.native_exit = clean.then_some(run.native_exit).flatten();
    mapped.reason = if clean {
        None
    } else {
        reason.clone().or_else(|| run.reason.clone())
    };
    (findings, mapped, reason, clean)
}

/// Stage mapping: a readable-workflow violation is a measured
/// finding once collection completed; unreadable data is incomplete.
fn mapping_parts(
    outcome: &MappingOutcome,
    floor: &PythonFloor,
    collection_completed: bool,
) -> (Vec<Finding>, Option<String>) {
    match outcome.verdict {
        MappingVerdict::Matched => (Vec::new(), None),
        MappingVerdict::Violation => {
            if !collection_completed {
                return (Vec::new(), None);
            }
            let detail = outcome.detail.clone().unwrap_or_default();
            let message = format!(
                "stage {:?} is not mapped in workflow {:?}: {detail}",
                floor.stage.id, floor.workflow
            );
            (
                vec![finding(STAGE_RULE_ID, &floor.workflow, 1, 1, message)],
                None,
            )
        }
        MappingVerdict::Incomplete => {
            let detail = outcome.detail.clone().unwrap_or_default();
            (
                Vec::new(),
                Some(format!("stage mapping incomplete: {detail}")),
            )
        }
    }
}

/// Re-stamp bound stale diagnostics in place; return paths whose
/// stale form stays unbound. Only the exact pinned form on a
/// changed line binds: blanket, non-selected-code, mixed, and
/// off-region forms, or a run not completed at the base pin, keep
/// their native finding and are unsupported, never credited. Each
/// diagnostic stays exactly one finding.
fn bind_stale_suppressions(
    findings: &mut [Finding],
    changed: &[(String, Vec<HeadLineRange>)],
    pin: Option<&str>,
) -> Vec<String> {
    let mut unsupported: BTreeSet<String> = BTreeSet::new();
    for finding in findings.iter_mut() {
        if finding.rule_id != "RUF100" {
            continue;
        }
        let on_changed = changed.iter().any(|(path, ranges)| {
            path == &finding.path && ranges.iter().any(|r| r.contains(finding.line))
        });
        match pin {
            Some(pin) if finding.message == BOUND_STALE_MESSAGE && on_changed => {
                finding.rule_id = STALE_RULE_ID.to_string();
                finding.message = format!(
                    "{} (bound: Ruff {pin} inline `# noqa: F401`)",
                    finding.message
                );
            }
            _ => {
                unsupported.insert(finding.path.clone());
            }
        }
    }
    unsupported.into_iter().collect()
}

/// Merge floor parts into one protected report, binding the reused
/// lint run's stale diagnostics first when that run is handed in.
pub(crate) fn apply_floor(
    report: Report,
    parts: FloorParts,
    python_run: Option<&PythonRun>,
    changed: &[(String, Vec<HeadLineRange>)],
) -> Report {
    let mut findings = report.findings().to_vec();
    let mut runs = report.runs().to_vec();
    if let Some(run) = python_run {
        let pin = run
            .lint
            .is_completed()
            .then_some(run.lint.version.as_deref())
            .flatten();
        let unsupported = bind_stale_suppressions(&mut findings, changed, pin);
        if let Some(lint) = runs.iter_mut().find(|run| run.tool == "ruff") {
            lint.requested = lint.targets.clone();
            if !lint.is_completed() {
                lint.targets.clear();
            }
            lint.unsupported = unsupported;
        }
    }
    let staged = Report::new(
        report.base().map(str::to_string),
        report.head().map(str::to_string),
        findings,
        runs,
        report.reason().map(str::to_string),
    );
    let reasons: Vec<String> = parts.reason.into_iter().collect();
    staged.merge_parts(parts.findings, parts.runs, &reasons)
}

/// Run every floor leg once over the prepared binding. `python_run`
/// is the caller's executed lint-plus-format outcome, when one ran;
/// format and stale legs reuse it and run no second lint.
pub(crate) fn run_prepared(
    cwd: &Path,
    base_oid: &str,
    head_oid: &str,
    changeset: &Changeset,
    prepared: &PreparedFloor,
    python_run: Option<&PythonRun>,
    shared_head: Option<&Result<python_graph::ImportGraph, python_graph::ImportGraphError>>,
) -> FloorParts {
    let floor = &prepared.floor;
    let snapshot_root = changeset.snapshot.root();
    let mut findings: Vec<Finding> = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();

    let (found, run, why) = cycle_leg(cwd, base_oid, head_oid, floor, shared_head);
    findings.extend(found);
    runs.push(run);
    reasons.extend(why);

    if let Some(run) = python_run {
        let (found, mapped) = format_parts(&run.format);
        findings.extend(found);
        runs.push(mapped);
    }

    match materialize_type_root(cwd, head_oid, snapshot_root, &floor.type_root) {
        Ok(()) => {
            let config_root = snapshot_scratch_dir(snapshot_root, "pyright-config");
            let typed = swe_adapter::python::run_typed_with_expected_version(
                &prepared.pins.pyright,
                snapshot_root,
                &PathBuf::from(&floor.type_root),
                &config_root,
            );
            let _ = std::fs::remove_dir_all(&config_root);
            let (found, mapped) = typed_parts(&typed);
            findings.extend(found);
            runs.push(mapped);
        }
        Err(message) => {
            let (run, why) = failed_leg(
                "pyright",
                Vec::new(),
                vec![floor.type_root.clone()],
                format!("typed gate incomplete: {message}"),
            );
            runs.push(run);
            reasons.push(why);
        }
    }

    let mut collection_completed = false;
    match materialize_stage_paths(cwd, head_oid, snapshot_root, &floor.stage.paths) {
        Ok(()) => {
            let staging_root = snapshot_scratch_dir(snapshot_root, "pytest-staging");
            let targets: Vec<PathBuf> = floor.stage.paths.iter().map(PathBuf::from).collect();
            let collected = swe_adapter::python::run_collection_with_expected_version(
                &prepared.pins.pytest,
                snapshot_root,
                &targets,
                &staging_root,
            );
            let _ = std::fs::remove_dir_all(&staging_root);
            let (found, mapped, why, clean) = collection_parts(&collected, floor);
            findings.extend(found);
            runs.push(mapped);
            collection_completed = clean;
            reasons.extend(why);
        }
        Err(message) => {
            let (mut run, why) = failed_leg(
                "pytest",
                vec![STAGE_RULE_ID.to_string()],
                floor.stage.paths.clone(),
                format!("pytest collection incomplete: {message}"),
            );
            run.unsupported = floor.stage.paths.clone();
            runs.push(run);
            reasons.push(why);
        }
    }

    let outcome = evaluate_mapping(floor, prepared.workflow.as_deref());
    let (found, why) = mapping_parts(&outcome, floor, collection_completed);
    findings.extend(found);
    reasons.extend(why);

    FloorParts {
        findings,
        runs,
        reason: (!reasons.is_empty()).then(|| reasons.join("; ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swe_context::python::SourceSpan;
    use swe_model::Verdict;

    const PIN: &str = "0.11.13";
    use super::bind_stale_suppressions as bind_stale;
    const TXT: &str = "tests/test_stage.txt";
    const SPY: &str = "tests/test_stage.py";

    fn f(rule_id: &str, path: &str, line: u32, message: &str) -> Finding {
        Finding {
            rule_id: rule_id.to_string(),
            severity: ERROR.to_string(),
            path: path.to_string(),
            line,
            column: 11,
            message: message.to_string(),
        }
    }

    fn changed(segments: &[(&str, &[(u32, u32)])]) -> Vec<(String, Vec<HeadLineRange>)> {
        segments
            .iter()
            .map(|(path, ranges)| {
                (
                    (*path).to_string(),
                    ranges
                        .iter()
                        .map(|&(start, count)| HeadLineRange { start, count })
                        .collect(),
                )
            })
            .collect()
    }

    fn strs(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| (*p).to_string()).collect()
    }

    fn lint_run() -> Run {
        let mut run = leg("ruff", RunStatus::Completed, strs(&["F401", "RUF100"]));
        run.targets = strs(&["sample.py"]);
        run.version = Some(PIN.to_string());
        run.native_exit = Some(0);
        run
    }

    fn report(findings: Vec<Finding>, run: Run) -> Report {
        Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            findings,
            vec![run],
            None,
        )
    }

    fn floor() -> PythonFloor {
        PythonFloor {
            import_root: "src".to_string(),
            type_root: "typed".to_string(),
            workflow: ".github/workflows/stage.yml".to_string(),
            job: "test".to_string(),
            step: "pytest".to_string(),
            stage: swe_policy::python_floor::PythonFloorStage {
                id: "unit".to_string(),
                paths: vec!["tests/test_stage.txt".to_string()],
            },
        }
    }

    #[test]
    fn stale_binding_boundaries() {
        let mut findings = vec![f("RUF100", "sample.py", 2, BOUND_STALE_MESSAGE)];
        let unsupported = bind_stale(
            &mut findings,
            &changed(&[("sample.py", &[(1, 3)])]),
            Some(PIN),
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, STALE_RULE_ID);
        assert!(findings[0].message.contains(PIN), "{}", findings[0].message);
        assert!(unsupported.is_empty(), "{unsupported:?}");
        let mut findings = vec![
            f("RUF100", "blanket.py", 1, "Unused blanket `noqa` directive"),
            f(
                "RUF100",
                "other-code.py",
                1,
                "Unused `noqa` directive (non-enabled: `E501`)",
            ),
            f("RUF100", "sample.py", 9, BOUND_STALE_MESSAGE),
        ];
        let ranges = changed(&[
            ("blanket.py", &[(1, 2)]),
            ("other-code.py", &[(1, 2)]),
            ("sample.py", &[(1, 3)]),
        ]);
        let unsupported = bind_stale(&mut findings, &ranges, Some(PIN));
        assert!(
            findings.iter().all(|x| x.rule_id == "RUF100"),
            "{findings:?}"
        );
        assert_eq!(
            unsupported,
            vec!["blanket.py", "other-code.py", "sample.py"]
        );

        // Without a completed run at the base pin even the bound
        // form stays native: pin effectiveness is part of binding.
        let mut findings = vec![f("RUF100", "sample.py", 2, BOUND_STALE_MESSAGE)];
        let unsupported = bind_stale(&mut findings, &changed(&[("sample.py", &[(1, 3)])]), None);
        assert_eq!(findings[0].rule_id, "RUF100");
        assert_eq!(unsupported, vec!["sample.py"]);
    }

    #[test]
    fn merge_keeps_one_verdict_with_two_over_one_over_zero() {
        let blocked = report(
            vec![f("SUP-001", "sample.py", 1, "broad suppression")],
            lint_run(),
        );
        let gap = FloorParts {
            findings: Vec::new(),
            runs: Vec::new(),
            reason: Some("pytest collection incomplete: unsupported".to_string()),
        };
        let merged = apply_floor(blocked.clone(), gap, None, &[]);
        assert_eq!(merged.verdict(), Verdict::Incomplete);
        assert_eq!(merged.verdict().code(), 2);
        assert!(merged.findings().iter().any(|x| x.rule_id == "SUP-001"));
        assert_eq!(
            apply_floor(
                report(Vec::new(), lint_run()),
                FloorParts::default(),
                None,
                &[]
            )
            .verdict()
            .code(),
            0
        );
        assert_eq!(
            apply_floor(blocked, FloorParts::default(), None, &[])
                .verdict()
                .code(),
            1
        );
        let mut mismatch = lint_run();
        mismatch.status = RunStatus::VersionMismatch;
        mismatch.version = Some("0.0.0".to_string());
        mismatch.native_exit = None;
        let base = report(
            vec![f("CFG-002", "sample.py", 1, "Ruff version mismatch")],
            mismatch,
        );
        let merged = apply_floor(base, FloorParts::default(), None, &[]);
        assert_eq!(merged.verdict().code(), 2);
        assert!(merged.findings().iter().any(|x| x.rule_id == "CFG-002"));
    }

    fn pytest_run(
        status: RuffRunStatus,
        collectible: &[&str],
        unsupported: &[&str],
        nodes: &[&str],
    ) -> PytestRun {
        PytestRun {
            status,
            version: Some("8.4.1".to_string()),
            native_exit: Some(0),
            targets: strs(collectible)
                .into_iter()
                .chain(strs(unsupported))
                .collect(),
            collectible: strs(collectible),
            unsupported: strs(unsupported),
            node_ids: strs(nodes),
            reason: (status != RuffRunStatus::Completed).then(|| "not found".to_string()),
        }
    }

    #[test]
    fn collection_distinguishes_requested_covered_and_unsupported() {
        let run = pytest_run(
            RuffRunStatus::Completed,
            &[TXT],
            &[SPY],
            &["tests/test_stage.txt::example"],
        );
        let (findings, mapped, reason, clean) = collection_parts(&run, &floor());
        assert!(findings.is_empty() && !clean);
        assert!(
            reason.as_ref().is_some_and(|r| r.contains(SPY)),
            "{reason:?}"
        );
        assert_eq!(mapped.status, RunStatus::Failed);
        assert_eq!(mapped.targets, vec![TXT]);
        assert_eq!(mapped.requested, run.targets);
        assert_eq!(mapped.unsupported, vec![SPY]);

        let missing = pytest_run(RuffRunStatus::MissingTool, &[TXT], &[], &[]);
        let (_, mapped, reason, _) = collection_parts(&missing, &floor());
        assert!(mapped.targets.is_empty());
        assert_eq!(mapped.requested, vec![TXT]);
        assert!(reason.is_some());
        let run = pytest_run(RuffRunStatus::Completed, &[TXT], &[], &[]);
        let (findings, mapped, reason, clean) = collection_parts(&run, &floor());
        assert!(clean && reason.is_none());
        assert_eq!(mapped.status, RunStatus::Completed);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, STAGE_RULE_ID);
        assert_eq!(findings[0].path, TXT);
        let outcome = MappingOutcome {
            verdict: MappingVerdict::Violation,
            issue: Some(swe_policy::python_floor::MappingIssue::MissingJob),
            detail: Some("declared job absent".to_string()),
        };
        let (findings, reason) = mapping_parts(&outcome, &floor(), true);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, STAGE_RULE_ID);
        assert!(reason.is_none());
        let (findings, _) = mapping_parts(&outcome, &floor(), false);
        assert!(findings.is_empty());
    }

    #[test]
    fn new_cycle_edge_maps_to_a_dep001_finding() {
        let span = SourceSpan {
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 9,
        };
        let edge = |from: &str, to: &str, path: &str| ModuleEdge {
            from: from.to_string(),
            to: to.to_string(),
            path: path.to_string(),
            span,
        };
        let base = vec![edge("a", "b", "src/a.py")];
        let head = vec![edge("a", "b", "src/a.py"), edge("b", "a", "src/b.py")];
        let findings = cycle_findings(&base, &head).expect("edges judge cleanly");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, CYCLE_RULE_ID);
        assert_eq!(findings[0].path, "src/b.py");
        assert!(
            findings[0].message.contains("b -> a -> b"),
            "{}",
            findings[0].message
        );
        assert!(
            cycle_findings(&head, &head)
                .expect("edges judge cleanly")
                .is_empty()
        );
    }
}
