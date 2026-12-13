//! Check orchestration: collect the changed set, run the built-in
//! suppression predicate and the required native lint over the head
//! snapshot, optionally judge the changed paths against an approved
//! scope manifest, and merge everything into a single report with
//! per-rule counters.
//!
//! The native lint always runs once a lintable snapshot exists, even
//! when the predicate found blockers or failed on a file; whatever
//! each branch produced is recorded in the one report. An incomplete
//! scope evaluation outranks blockers but never hides them: the
//! suppression findings and the Ruff run are still recorded. Input
//! that cannot be resolved yields a report carrying the reason and
//! no runs at all, never a pass and never a fabricated run.

pub mod base_bindings;
pub mod change_hygiene;
pub mod coverage;
pub mod edge_policy;
pub mod file_budget;
pub mod protected_inputs;
pub mod protected_review;
pub mod python_coverage;
pub mod python_floor;
pub mod registry;
pub mod rust_floor;
pub mod schema_description;
pub mod scope;

use std::path::{Path, PathBuf};

use swe_adapter::ruff::{self, RuffRun, RuffRunStatus};
use swe_check::suppression::{self, ChangedLineRange, SuppressionBinding};
use swe_context::git::{self, ChangedPythonFile};
use swe_model::counters::RuleCounters;
use swe_model::{Finding, Report, Run, RunStatus};
use swe_policy::scope::FindingKind;
use swe_registry::{
    RuleRecord, Status, VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION,
    embedded_catalog, parse_record,
};

/// Severity assigned to native diagnostics: every native diagnostic
/// in the pilot run blocks, whether it carries a rule code or not.
const NATIVE_SEVERITY: &str = "error";
/// Rule identifier for native diagnostics that carry no rule code
/// (syntax errors). They block like any other native diagnostic.
const NATIVE_SYNTAX_RULE_ID: &str = "syntax";
/// Project dimension stamped on every counter row this binary emits.
pub(crate) const COUNTER_PROJECT: &str = "aw-swe";

/// The merged result of one check: the report plus one counter row
/// per evaluated catalog rule. Disposition counters stay absent:
/// this binary observes applicable/executed/fired only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutcome {
    pub report: Report,
    pub counters: Vec<RuleCounters>,
    pub warnings: Vec<String>,
}

/// Typed catalog binding resolved for one verifier: the rule id,
/// severity, and version findings and counters are stamped with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BindingInfo {
    pub(crate) rule_id: String,
    pub(crate) severity: String,
    pub(crate) version: String,
}

fn binding_info(record: &RuleRecord) -> BindingInfo {
    BindingInfo {
        rule_id: record.id.clone(),
        severity: record.binding.severity.clone(),
        version: record.version.to_string(),
    }
}

/// Resolve the active embedded-catalog record bound to `verifier`.
/// This is the runtime catalog shipped inside the binary; explicit
/// doctor snapshots never replace it for `check`.
fn embedded_binding(verifier: &str) -> Option<BindingInfo> {
    embedded_catalog()
        .iter()
        .filter_map(|(name, text)| parse_record(*name, text).record)
        .find(|record| record.verifier == verifier && record.status == Status::Active)
        .map(|record| binding_info(&record))
}

fn counter_row(binding: &BindingInfo, applicable: u64, executed: u64, fired: u64) -> RuleCounters {
    let mut row = RuleCounters::new(
        binding.rule_id.clone(),
        COUNTER_PROJECT,
        binding.version.clone(),
    );
    row.applicable = applicable;
    row.executed = executed;
    row.fired = fired;
    row
}

/// One scope evaluation mapped into report vocabulary.
#[derive(Debug, Clone)]
struct ScopeParts {
    findings: Vec<Finding>,
    run: Run,
    reason: Option<String>,
    counter: Option<RuleCounters>,
    warnings: Vec<String>,
}

fn scope_parts(eval: &scope::ScopeRunOutcome, binding: Option<&BindingInfo>) -> ScopeParts {
    let unbound = binding.is_none();
    let incomplete = unbound || eval.incomplete_code.is_some();
    let code: &str = if unbound {
        "unbound"
    } else {
        eval.incomplete_code.as_deref().unwrap_or_default()
    };
    let detail: String = if unbound {
        format!("no active catalog binding for {VERIFIER_SCOPE} resolves")
    } else {
        eval.detail.clone()
    };
    let fired = if incomplete {
        0
    } else {
        eval.findings.len() as u64
    };
    let findings: Vec<Finding> = if incomplete {
        Vec::new()
    } else {
        let info = binding.expect("bound when complete");
        eval.findings
            .iter()
            .map(|finding| Finding {
                rule_id: info.rule_id.clone(),
                severity: info.severity.clone(),
                path: finding.path.clone(),
                line: 1,
                column: 1,
                message: match finding.kind {
                    FindingKind::OutsideScope => format!(
                        "outside-scope: path {:?} is not covered by the approved scope \
                         for task {}; revert it or extend the approved manifest",
                        finding.path, eval.task
                    ),
                    FindingKind::ForbiddenPath => format!(
                        "forbidden-path: path {:?} is forbidden by the approved scope \
                         for task {}",
                        finding.path, eval.task
                    ),
                },
            })
            .collect()
    };
    let run = Run {
        tool: format!("scope:{}", eval.task),
        required: true,
        status: if incomplete {
            RunStatus::Failed
        } else {
            RunStatus::Completed
        },
        rules: binding
            .map(|info| vec![info.rule_id.clone()])
            .unwrap_or_default(),
        targets: eval.changed_paths.clone(),
        requested: Vec::new(),
        unsupported: Vec::new(),
        version: None,
        native_exit: None,
        reason: incomplete.then(|| format!("{code}: {detail}")),
    };
    ScopeParts {
        findings,
        run,
        reason: incomplete.then(|| format!("scope:{} incomplete ({code}): {detail}", eval.task)),
        counter: binding.map(|info| counter_row(info, 1, if incomplete { 0 } else { 1 }, fired)),
        warnings: eval.warnings.clone(),
    }
}

/// Check the tree-to-tree change `base`..`head` in the repository
/// containing `cwd`. `head` defaults to `HEAD`.
///
/// Always returns a report: unresolvable input produces an
/// incomplete verdict with the reason recorded and no runs, rather
/// than an error the caller could mistake for a completed check.
pub fn check(cwd: &Path, base: &str, head: Option<&str>) -> Report {
    check_with_scope(cwd, base, head, None).report
}

/// [`check`] with an optional approved-scope requirement. When a
/// scope is requested, its evaluation joins the same report: an
/// incomplete scope forces verdict 2 while keeping suppression
/// findings and the Ruff run.
pub fn check_with_scope(
    cwd: &Path,
    base: &str,
    head: Option<&str>,
    scope_request: Option<scope::ScopeRequest<'_>>,
) -> CheckOutcome {
    run_check(
        cwd,
        base,
        head,
        scope_request,
        embedded_binding(VERIFIER_SUPPRESSION),
        embedded_binding(VERIFIER_PIN),
        embedded_binding(VERIFIER_BUDGET),
        ruff::run,
    )
}

/// [`check`] from the repository containing the current directory.
pub fn check_current(base: &str, head: Option<&str>) -> Report {
    check_current_with_scope(base, head, None).report
}

/// [`check_current`] with an optional approved-scope requirement.
pub fn check_current_with_scope(
    base: &str,
    head: Option<&str>,
    scope_request: Option<scope::ScopeRequest<'_>>,
) -> CheckOutcome {
    match std::env::current_dir() {
        Ok(cwd) => check_with_scope(&cwd, base, head, scope_request),
        Err(err) => CheckOutcome {
            report: Report::new(
                None,
                None,
                Vec::new(),
                Vec::new(),
                Some(format!("cannot determine current directory: {err}")),
            ),
            counters: Vec::new(),
            warnings: Vec::new(),
        },
    }
}

/// Standalone approved-scope check: no suppression predicate and no
/// Ruff run, only the required `scope:<task>` run read from the
/// caller-supplied approved ref.
pub fn scope_check(cwd: &Path, task: &str, scope_ref: &str, head: Option<&str>) -> CheckOutcome {
    let eval = scope::evaluate_scope(
        cwd,
        &scope::ScopeRequest { task, scope_ref },
        head.unwrap_or("HEAD"),
        None,
    );
    let parts = scope_parts(&eval, embedded_binding(VERIFIER_SCOPE).as_ref());
    CheckOutcome {
        report: Report::new(
            eval.base_oid.clone(),
            eval.head_oid.clone(),
            parts.findings.clone(),
            vec![parts.run.clone()],
            parts.reason.clone(),
        ),
        counters: parts.counter.iter().cloned().collect(),
        warnings: parts.warnings.clone(),
    }
}

/// [`scope_check`] from the repository containing the current directory.
pub fn scope_check_current(task: &str, scope_ref: &str, head: Option<&str>) -> CheckOutcome {
    match std::env::current_dir() {
        Ok(cwd) => scope_check(&cwd, task, scope_ref, head),
        Err(err) => CheckOutcome {
            report: Report::new(
                None,
                None,
                Vec::new(),
                Vec::new(),
                Some(format!("cannot determine current directory: {err}")),
            ),
            counters: Vec::new(),
            warnings: Vec::new(),
        },
    }
}

/// Replay one catalog record's suppression binding over a real
/// repository, through the same orchestration as [`check`]. Used by
/// the registry doctor so fixture replay and production checks share
/// one execution path; only the binding source differs (the snapshot
/// record being replayed instead of the embedded catalog).
pub(crate) fn check_with_record(
    cwd: &Path,
    base: &str,
    head: Option<&str>,
    record: &RuleRecord,
) -> CheckOutcome {
    run_check(
        cwd,
        base,
        head,
        None,
        Some(binding_info(record)),
        embedded_binding(VERIFIER_PIN),
        None,
        ruff::run,
    )
}

/// Replay one catalog record's pin binding over a real repository
/// with an explicit `PATH` entry list, through the same
/// orchestration and resolve/probe/execute path as [`check`]. The
/// suppression predicate keeps its embedded binding; only the pin
/// binding comes from the record being replayed. The caller's
/// process `PATH` is never mutated.
pub(crate) fn check_with_record_and_path_entries(
    cwd: &Path,
    base: &str,
    head: Option<&str>,
    record: &RuleRecord,
    path_entries: &[PathBuf],
) -> CheckOutcome {
    let owned_entries: Vec<PathBuf> = path_entries.to_vec();
    run_check(
        cwd,
        base,
        head,
        None,
        embedded_binding(VERIFIER_SUPPRESSION),
        Some(binding_info(record)),
        None,
        move |root, targets| ruff::run_with_path_entries(&owned_entries, root, targets),
    )
}

#[allow(clippy::too_many_arguments)]
fn run_check<F>(
    cwd: &Path,
    base: &str,
    head: Option<&str>,
    scope_request: Option<scope::ScopeRequest<'_>>,
    sup_binding: Option<BindingInfo>,
    pin_binding: Option<BindingInfo>,
    budget_binding: Option<BindingInfo>,
    run_ruff: F,
) -> CheckOutcome
where
    F: FnOnce(&Path, &[PathBuf]) -> RuffRun,
{
    run_check_with_expected_version(
        cwd,
        base,
        head,
        scope_request,
        sup_binding,
        pin_binding,
        budget_binding,
        ruff::RUFF_VERSION,
        run_ruff,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_check_with_expected_version<F>(
    cwd: &Path,
    base: &str,
    head: Option<&str>,
    scope_request: Option<scope::ScopeRequest<'_>>,
    sup_binding: Option<BindingInfo>,
    pin_binding: Option<BindingInfo>,
    budget_binding: Option<BindingInfo>,
    expected_ruff_version: &str,
    run_ruff: F,
) -> CheckOutcome
where
    F: FnOnce(&Path, &[PathBuf]) -> RuffRun,
{
    let scope_eval = scope_request
        .map(|request| scope::evaluate_scope(cwd, &request, head.unwrap_or("HEAD"), Some(base)));
    let parts = scope_eval
        .as_ref()
        .map(|eval| scope_parts(eval, embedded_binding(VERIFIER_SCOPE).as_ref()));
    match git::collect(cwd, base, head) {
        Err(err) => {
            let reason = parts
                .as_ref()
                .and_then(|p| p.reason.clone())
                .map(|scope_reason| format!("{err}; {scope_reason}"))
                .unwrap_or_else(|| err.to_string());
            match (&parts, &scope_eval) {
                (Some(parts), Some(eval)) => CheckOutcome {
                    report: Report::new(
                        eval.base_oid.clone(),
                        eval.head_oid.clone(),
                        parts.findings.clone(),
                        vec![parts.run.clone()],
                        Some(reason),
                    ),
                    counters: parts.counter.iter().cloned().collect(),
                    warnings: parts.warnings.clone(),
                },
                _ => CheckOutcome {
                    report: Report::new(None, None, Vec::new(), Vec::new(), Some(reason)),
                    counters: Vec::new(),
                    warnings: Vec::new(),
                },
            }
        }
        Ok(changeset) => {
            let budget_parts = if changeset.files.is_empty() {
                None
            } else {
                budget_binding.as_ref().map(|info| {
                    file_budget::evaluate(cwd, &changeset.base_oid, &changeset.head_oid, info)
                })
            };
            orchestrate_full(
                &changeset.base_oid,
                &changeset.head_oid,
                &changeset.files,
                changeset.snapshot.root(),
                &sup_binding,
                &pin_binding,
                parts,
                budget_parts,
                expected_ruff_version,
                run_ruff,
            )
        }
    }
}

/// Run the predicate over every changed file, then the required
/// native lint over the snapshot, merge any scope evaluation, and
/// emit counters for the rules that were evaluated. The snapshot
/// stays alive until the report is built; the caller owns it and
/// drops it (removing the scratch files) afterwards.
#[allow(clippy::too_many_arguments)]
fn orchestrate_full<F>(
    base_oid: &str,
    head_oid: &str,
    files: &[ChangedPythonFile],
    snapshot_root: &Path,
    sup_binding: &Option<BindingInfo>,
    pin_binding: &Option<BindingInfo>,
    scope_parts: Option<ScopeParts>,
    budget_parts: Option<file_budget::BudgetParts>,
    expected_ruff_version: &str,
    run_ruff: F,
) -> CheckOutcome
where
    F: FnOnce(&Path, &[PathBuf]) -> RuffRun,
{
    let base = Some(base_oid.to_string());
    let head = Some(head_oid.to_string());
    if files.is_empty() {
        if let Some(parts) = &scope_parts {
            return CheckOutcome {
                report: Report::new(
                    base,
                    head,
                    parts.findings.clone(),
                    vec![parts.run.clone()],
                    parts.reason.clone(),
                ),
                counters: parts.counter.iter().cloned().collect(),
                warnings: parts.warnings.clone(),
            };
        }
        return CheckOutcome {
            report: Report::new(
                base,
                head,
                Vec::new(),
                Vec::new(),
                Some("no changed Python files to check".to_string()),
            ),
            counters: Vec::new(),
            warnings: Vec::new(),
        };
    }

    let mut findings: Vec<Finding> = Vec::new();
    let mut predicate_errors: Vec<String> = Vec::new();
    let mut sup_fired: u64 = 0;
    match sup_binding {
        Some(info) => {
            let binding = SuppressionBinding {
                rule_id: &info.rule_id,
                severity: &info.severity,
            };
            for file in files {
                let ranges: Vec<ChangedLineRange> = file
                    .head_ranges
                    .iter()
                    .map(|range| ChangedLineRange::new(range.start, range.count))
                    .collect();
                match suppression::check(&file.path, &file.content, &ranges, &binding) {
                    Ok(found) => {
                        sup_fired += found.len() as u64;
                        findings.extend(found.into_iter().map(|finding| Finding {
                            rule_id: finding.rule_id,
                            severity: finding.severity,
                            path: finding.path,
                            line: finding.line,
                            column: finding.column,
                            message: finding.message,
                        }));
                    }
                    Err(err) => predicate_errors.push(err.to_string()),
                }
            }
        }
        None => predicate_errors.push(format!(
            "no active catalog binding for {VERIFIER_SUPPRESSION} resolves; \
             suppression predicate did not run"
        )),
    }

    if let Some(parts) = &scope_parts {
        findings.extend(parts.findings.iter().cloned());
    }

    let targets: Vec<PathBuf> = files.iter().map(|file| PathBuf::from(&file.path)).collect();
    let ruff_run = run_ruff(snapshot_root, &targets);
    let (run, native_findings) = map_ruff_run(&ruff_run, pin_binding, expected_ruff_version);
    findings.extend(native_findings);

    let mut runs = vec![run];
    let mut reason_parts: Vec<String> = Vec::new();
    if !predicate_errors.is_empty() {
        reason_parts.push(format!(
            "built-in suppression check did not complete: {}",
            predicate_errors.join("; ")
        ));
    }
    if let Some(parts) = &scope_parts {
        runs.push(parts.run.clone());
        if let Some(reason) = &parts.reason {
            reason_parts.push(reason.clone());
        }
    }

    let mut counters = Vec::new();
    if let Some(info) = sup_binding {
        counters.push(counter_row(
            info,
            1,
            if predicate_errors.is_empty() { 1 } else { 0 },
            sup_fired,
        ));
    }
    if let Some(info) = pin_binding {
        let (executed, fired) = pin_evaluation(&ruff_run, expected_ruff_version);
        counters.push(counter_row(info, 1, executed, fired));
    }
    if let Some(parts) = &scope_parts {
        counters.extend(parts.counter.iter().cloned());
    }
    let mut warnings: Vec<String> = scope_parts
        .as_ref()
        .map(|parts| parts.warnings.clone())
        .unwrap_or_default();
    if let Some(parts) = &budget_parts {
        warnings.extend(parts.warnings.iter().cloned());
        file_budget::merge_into(parts, &mut findings, &mut runs, &mut counters);
    }

    CheckOutcome {
        report: Report::new(
            base,
            head,
            findings,
            runs,
            (!reason_parts.is_empty()).then(|| reason_parts.join("; ")),
        ),
        counters,
        warnings,
    }
}

fn map_ruff_run(
    run: &RuffRun,
    pin_binding: &Option<BindingInfo>,
    expected_ruff_version: &str,
) -> (Run, Vec<Finding>) {
    let status = match run.status {
        RuffRunStatus::Completed => RunStatus::Completed,
        RuffRunStatus::MissingTool => RunStatus::MissingTool,
        RuffRunStatus::VersionMismatch => RunStatus::VersionMismatch,
        RuffRunStatus::Failed => RunStatus::Failed,
    };
    let mut findings: Vec<Finding> = run
        .diagnostics
        .iter()
        .map(|diagnostic| Finding {
            rule_id: diagnostic
                .code
                .clone()
                .unwrap_or_else(|| NATIVE_SYNTAX_RULE_ID.to_string()),
            severity: NATIVE_SEVERITY.to_string(),
            path: diagnostic.path.clone(),
            line: diagnostic.line,
            column: diagnostic.column,
            message: diagnostic.message.clone(),
        })
        .collect();
    // An observed wrong version is a pin finding; a missing tool or
    // an unobserved probe failure never claims a mismatch. The run
    // itself stays required and not completed either way, so the
    // verdict remains incomplete without any native finding.
    if let Some(info) = pin_binding
        && run.status == RuffRunStatus::VersionMismatch
        && let Some(observed) = &run.version
        && observed != expected_ruff_version
    {
        findings.push(Finding {
            rule_id: info.rule_id.clone(),
            severity: info.severity.clone(),
            path: run.targets.first().cloned().unwrap_or_default(),
            line: 1,
            column: 1,
            message: format!(
                "Ruff version mismatch: expected pinned version {}, observed {}; \
                 install Ruff {} and put it first on PATH",
                expected_ruff_version, observed, expected_ruff_version
            ),
        });
    }
    let mapped = Run {
        tool: "ruff".to_string(),
        required: true,
        status,
        rules: ruff::RUFF_RULES
            .iter()
            .map(|rule| rule.to_string())
            .collect(),
        targets: run.targets.clone(),
        requested: Vec::new(),
        unsupported: Vec::new(),
        version: run.version.clone(),
        native_exit: run.native_exit,
        reason: run.reason.clone(),
    };
    (mapped, findings)
}

/// Pin predicate evaluation for counters: completed clean, an
/// observed mismatch, or not executed (missing/unobserved/failed).
fn pin_evaluation(run: &RuffRun, expected_ruff_version: &str) -> (u64, u64) {
    match run.status {
        RuffRunStatus::Completed => (1, 0),
        RuffRunStatus::VersionMismatch
            if run
                .version
                .as_deref()
                .is_some_and(|version| version != expected_ruff_version) =>
        {
            (1, 1)
        }
        _ => (0, 0),
    }
}

/// Test-facing pilot orchestration: embedded suppression binding, no
/// scope requirement, report only.
#[cfg(test)]
fn orchestrate<F>(
    base_oid: &str,
    head_oid: &str,
    files: &[ChangedPythonFile],
    snapshot_root: &Path,
    run_ruff: F,
) -> Report
where
    F: FnOnce(&Path, &[PathBuf]) -> RuffRun,
{
    orchestrate_full(
        base_oid,
        head_oid,
        files,
        snapshot_root,
        &embedded_binding(VERIFIER_SUPPRESSION),
        &embedded_binding(VERIFIER_PIN),
        None,
        None,
        ruff::RUFF_VERSION,
        run_ruff,
    )
    .report
}

/// Test-facing pilot runner: embedded suppression binding, no scope
/// requirement, report only.
#[cfg(test)]
fn run_with<F>(cwd: &Path, base: &str, head: Option<&str>, run_ruff: F) -> Report
where
    F: FnOnce(&Path, &[PathBuf]) -> RuffRun,
{
    run_check(
        cwd,
        base,
        head,
        None,
        embedded_binding(VERIFIER_SUPPRESSION),
        embedded_binding(VERIFIER_PIN),
        None,
        run_ruff,
    )
    .report
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::env;
    use std::fs;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use swe_adapter::ruff::{RUFF_VERSION, RuffDiagnostic};
    use swe_context::git::HeadLineRange;
    use swe_model::Verdict;

    const BASE_OID: &str = "1111111111111111111111111111111111111111";
    const HEAD_OID: &str = "2222222222222222222222222222222222222222";

    fn python_file(path: &str, content: &str, ranges: &[(u32, u32)]) -> ChangedPythonFile {
        ChangedPythonFile {
            path: path.to_string(),
            content: content.to_string(),
            head_ranges: ranges
                .iter()
                .map(|&(start, count)| HeadLineRange { start, count })
                .collect(),
        }
    }

    fn diagnostic(code: &str, path: &str, line: u32) -> RuffDiagnostic {
        RuffDiagnostic {
            code: Some(code.to_string()),
            path: path.to_string(),
            line,
            column: 1,
            message: format!("`{code}` diagnostic"),
        }
    }

    /// A completed-shaped native run delivering `diagnostics`.
    fn completed_run(native_exit: i32, diagnostics: Vec<RuffDiagnostic>) -> RuffRun {
        RuffRun {
            status: RuffRunStatus::Completed,
            version: Some(RUFF_VERSION.to_string()),
            native_exit: Some(native_exit),
            targets: vec!["sample.py".to_string()],
            diagnostics,
            reason: None,
        }
    }

    /// A missing-tool-shaped native run: no version, no native exit.
    fn missing_tool_run() -> RuffRun {
        RuffRun {
            status: RuffRunStatus::MissingTool,
            version: None,
            native_exit: None,
            targets: vec!["sample.py".to_string()],
            diagnostics: Vec::new(),
            reason: Some(format!(
                "pinned Ruff {RUFF_VERSION} not found on PATH; install it"
            )),
        }
    }

    /// An observed wrong-version native run: version read, no
    /// native exit, no diagnostics.
    fn mismatch_run(observed: &str) -> RuffRun {
        RuffRun {
            status: RuffRunStatus::VersionMismatch,
            version: Some(observed.to_string()),
            native_exit: None,
            targets: vec!["sample.py".to_string()],
            diagnostics: Vec::new(),
            reason: Some(format!(
                "Ruff version {observed} on PATH does not match pinned version {RUFF_VERSION}"
            )),
        }
    }

    #[derive(Default)]
    struct RunCapture {
        calls: RefCell<Vec<(PathBuf, Vec<PathBuf>)>>,
    }

    impl RunCapture {
        fn runner(&self, result: RuffRun) -> impl FnOnce(&Path, &[PathBuf]) -> RuffRun + '_ {
            move |root, targets| {
                self.calls
                    .borrow_mut()
                    .push((root.to_path_buf(), targets.to_vec()));
                result
            }
        }

        fn call_count(&self) -> usize {
            self.calls.borrow().len()
        }
    }

    #[test]
    fn missing_tool_keeps_suppression_findings_and_stays_incomplete() {
        let files = vec![python_file(
            "sample.py",
            "import os  # noqa\nVALUE = 2\n",
            &[(1, 1)],
        )];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(missing_tool_run()),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert_eq!(report.verdict().code(), 2);
        assert_eq!(report.base(), Some(BASE_OID));
        assert_eq!(report.head(), Some(HEAD_OID));
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.findings()[0].line, 1);
        assert_eq!(report.runs().len(), 1);
        assert_eq!(report.runs()[0].status, RunStatus::MissingTool);
        assert_eq!(report.runs()[0].native_exit, None);
        let json = report.to_json_string().expect("report serializes");
        assert!(json.contains("\"verdict\": 2"), "{json}");
        assert!(json.contains("\"status\": \"missing_tool\""), "{json}");
        assert!(!json.contains("native_exit"), "{json}");
    }

    #[test]
    fn observed_version_mismatch_adds_pin_finding_and_keeps_suppression() {
        let files = vec![python_file(
            "sample.py",
            "import os  # noqa\nVALUE = 2\n",
            &[(1, 1)],
        )];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(mismatch_run("9.9.9")),
        );
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert_eq!(report.verdict().code(), 2);
        assert_eq!(report.findings().len(), 2);
        assert!(report.findings().iter().any(|f| f.rule_id == "SUP-001"));
        let pin = report
            .findings()
            .iter()
            .find(|f| f.rule_id == "CFG-002")
            .expect("pin finding fires on observed mismatch");
        assert_eq!(pin.severity, "error");
        assert_eq!(pin.path, "sample.py");
        assert!(pin.message.contains(RUFF_VERSION), "{}", pin.message);
        assert!(pin.message.contains("9.9.9"), "{}", pin.message);
        assert_eq!(report.runs().len(), 1);
        let run = &report.runs()[0];
        assert!(run.required);
        assert_eq!(run.status, RunStatus::VersionMismatch);
        assert_eq!(run.version.as_deref(), Some("9.9.9"));
        assert_eq!(run.native_exit, None);
    }

    #[test]
    fn missing_tool_never_claims_a_version_mismatch() {
        let files = vec![python_file("sample.py", "VALUE = 2\n", &[(1, 1)])];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(missing_tool_run()),
        );
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert!(
            report.findings().iter().all(|f| f.rule_id != "CFG-002"),
            "{:?}",
            report.findings()
        );
    }

    #[test]
    fn suppression_blocker_does_not_short_circuit_native_run() {
        let files = vec![python_file(
            "sample.py",
            "import os  # noqa\nVALUE = 2\n",
            &[(1, 1)],
        )];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(
            capture.calls.borrow()[0].1,
            vec![PathBuf::from("sample.py")]
        );
        assert_eq!(report.verdict(), Verdict::Blocked);
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.runs()[0].status, RunStatus::Completed);
        assert_eq!(report.runs()[0].native_exit, Some(0));
        assert_eq!(report.runs()[0].version.as_deref(), Some(RUFF_VERSION));
    }

    #[test]
    fn completed_native_exit_one_blocks_without_suppression_finding() {
        let files = vec![python_file(
            "sample.py",
            "VALUE = 2  # noqa: F401\n",
            &[(1, 1)],
        )];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(completed_run(1, vec![diagnostic("RUF100", "sample.py", 1)])),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(report.verdict(), Verdict::Blocked);
        assert_eq!(report.verdict().code(), 1);
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "RUF100");
        assert_eq!(report.findings()[0].severity, "error");
        assert_eq!(report.runs()[0].native_exit, Some(1));
    }

    #[test]
    fn predicate_error_does_not_short_circuit_native_run() {
        // The first file's changed range is uninterpretable, so the
        // predicate fails on it; the second file is still checked
        // and the native run still happens over both targets.
        let files = vec![
            python_file("broken.py", "import os  # noqa\n", &[(0, 1)]),
            python_file("sample.py", "import os  # noqa\nVALUE = 2\n", &[(1, 1)]),
        ];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(
            capture.calls.borrow()[0].1,
            vec![PathBuf::from("broken.py"), PathBuf::from("sample.py")]
        );
        assert_eq!(report.verdict(), Verdict::Incomplete);
        let reason = report.reason().expect("incomplete reason recorded");
        assert!(reason.contains("broken.py"), "{reason}");
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].path, "sample.py");
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.runs().len(), 1);
        assert_eq!(report.runs()[0].status, RunStatus::Completed);
        assert_eq!(report.runs()[0].native_exit, Some(0));
    }

    #[test]
    fn clean_completed_run_passes() {
        let files = vec![python_file("sample.py", "VALUE = 2\n", &[(1, 1)])];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(report.verdict(), Verdict::Pass);
        assert_eq!(report.verdict().code(), 0);
        assert!(report.findings().is_empty());
        assert!(report.reason().is_none());
        let json = report.to_json_string().expect("report serializes");
        assert!(json.contains("\"verdict\": 0"), "{json}");
    }

    #[test]
    fn empty_runs_and_no_files_are_never_a_pass() {
        // A report with no runs at all cannot pass, even with no
        // findings and no recorded reason.
        let bare = Report::new(
            Some(BASE_OID.to_string()),
            Some(HEAD_OID.to_string()),
            Vec::new(),
            Vec::new(),
            None,
        );
        assert_eq!(bare.verdict(), Verdict::Incomplete);

        // No changed Python files: incomplete with a reason, and
        // the native runner is never invoked.
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &[],
            Path::new("snapshot"),
            capture.runner(completed_run(0, Vec::new())),
        );
        assert_eq!(capture.call_count(), 0);
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert!(report.runs().is_empty());
        assert!(report.findings().is_empty());
        let reason = report.reason().expect("reason recorded");
        assert!(reason.contains("Python"), "{reason}");
    }

    fn scope_binding() -> BindingInfo {
        BindingInfo {
            rule_id: "SCP-001".to_string(),
            severity: "error".to_string(),
            version: "1".to_string(),
        }
    }

    #[test]
    fn incomplete_scope_keeps_suppression_finding_and_native_run() {
        let files = vec![python_file(
            "sample.py",
            "import os  # noqa\nVALUE = 2\n",
            &[(1, 1)],
        )];
        let eval = scope::ScopeRunOutcome {
            task: "task-parser".to_string(),
            verdict: swe_policy::scope::ScopeVerdict::Incomplete,
            findings: Vec::new(),
            warnings: Vec::new(),
            incomplete_code: Some("stale".to_string()),
            detail: "plan section changed since approval".to_string(),
            base_oid: Some(BASE_OID.to_string()),
            head_oid: Some(HEAD_OID.to_string()),
            changed_paths: vec!["sample.py".to_string()],
        };
        let parts = scope_parts(&eval, Some(&scope_binding()));
        let capture = RunCapture::default();
        let outcome = orchestrate_full(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            &embedded_binding(VERIFIER_SUPPRESSION),
            &embedded_binding(VERIFIER_PIN),
            Some(parts),
            None,
            RUFF_VERSION,
            capture.runner(completed_run(0, Vec::new())),
        );
        let report = &outcome.report;
        assert_eq!(capture.call_count(), 1);
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert_eq!(report.verdict().code(), 2);
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.runs().len(), 2);
        assert_eq!(report.runs()[0].status, RunStatus::Completed);
        assert_eq!(report.runs()[1].tool, "scope:task-parser");
        assert_eq!(report.runs()[1].status, RunStatus::Failed);
        let reason = report.reason().expect("scope reason recorded");
        assert!(reason.contains("stale"), "{reason}");
        assert_eq!(outcome.counters.len(), 3);
        let sup = &outcome.counters[0];
        assert_eq!(
            (
                sup.rule_id.as_str(),
                sup.applicable,
                sup.executed,
                sup.fired
            ),
            ("SUP-001", 1, 1, 1)
        );
        assert!(sup.suppressed.is_none() && sup.fixed.is_none());
        let pin = &outcome.counters[1];
        assert_eq!(
            (
                pin.rule_id.as_str(),
                pin.applicable,
                pin.executed,
                pin.fired
            ),
            ("CFG-002", 1, 1, 0)
        );
        let scp = &outcome.counters[2];
        assert_eq!(
            (
                scp.rule_id.as_str(),
                scp.applicable,
                scp.executed,
                scp.fired
            ),
            ("SCP-001", 1, 0, 0)
        );
    }

    #[test]
    fn completed_scope_alone_passes_without_python_files() {
        let eval = scope::ScopeRunOutcome {
            task: "task-parser".to_string(),
            verdict: swe_policy::scope::ScopeVerdict::Pass,
            findings: Vec::new(),
            warnings: Vec::new(),
            incomplete_code: None,
            detail: String::new(),
            base_oid: Some(BASE_OID.to_string()),
            head_oid: Some(HEAD_OID.to_string()),
            changed_paths: vec!["notes.md".to_string()],
        };
        let parts = scope_parts(&eval, Some(&scope_binding()));
        let capture = RunCapture::default();
        let outcome = orchestrate_full(
            BASE_OID,
            HEAD_OID,
            &[],
            Path::new("snapshot"),
            &embedded_binding(VERIFIER_SUPPRESSION),
            &embedded_binding(VERIFIER_PIN),
            Some(parts),
            None,
            RUFF_VERSION,
            capture.runner(completed_run(0, Vec::new())),
        );
        assert_eq!(capture.call_count(), 0);
        assert_eq!(outcome.report.verdict(), Verdict::Pass);
        assert_eq!(outcome.report.runs().len(), 1);
        assert_eq!(outcome.report.runs()[0].tool, "scope:task-parser");
        assert_eq!(outcome.report.runs()[0].status, RunStatus::Completed);
        assert_eq!(outcome.counters.len(), 1);
        assert_eq!(
            (
                outcome.counters[0].applicable,
                outcome.counters[0].executed,
                outcome.counters[0].fired
            ),
            (1, 1, 0)
        );
    }

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = env::temp_dir().join(format!(
                "aw-swe-app-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test repo dir");
            let repo = TestRepo { root };
            repo.git(&["init", "-q", "--initial-branch=main", "."]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) -> Vec<u8> {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            cmd.env("GIT_TERMINAL_PROMPT", "0");
            cmd.args(args);
            cmd.stdin(Stdio::null());
            let output = cmd.output().expect("spawn git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        }

        fn write(&self, relative: &str, content: &str) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(dest, content).expect("write test file");
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            let out = self.git(&["rev-parse", "HEAD"]);
            String::from_utf8_lossy(&out).trim().to_string()
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// Two-commit repo: base has `VALUE = 1`; head adds a bare
    /// suppression import above `VALUE = 2`.
    fn repo_with_bare_suppression() -> (TestRepo, String, String) {
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        let base = repo.commit("base");
        repo.write("sample.py", "import os  # noqa\nVALUE = 2\n");
        let head = repo.commit("head");
        (repo, base, head)
    }

    #[test]
    fn end_to_end_collects_real_repo_and_runs_native_once() {
        let (repo, base, head) = repo_with_bare_suppression();
        let capture = RunCapture::default();
        let report = run_with(
            &repo.root,
            &base,
            Some(&head),
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 1);
        let (snapshot_root, targets) = &capture.calls.borrow()[0];
        assert_ne!(*snapshot_root, repo.root);
        assert_eq!(*targets, vec![PathBuf::from("sample.py")]);
        assert_eq!(report.base(), Some(base.as_str()));
        assert_eq!(report.head(), Some(head.as_str()));
        assert_eq!(report.verdict(), Verdict::Blocked);
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.findings()[0].path, "sample.py");
        assert_eq!(report.findings()[0].line, 1);
    }

    #[test]
    fn unresolvable_ref_reports_reason_without_fabricated_runs() {
        let (repo, _base, _head) = repo_with_bare_suppression();
        let capture = RunCapture::default();
        let report = run_with(
            &repo.root,
            "no-such-ref",
            None,
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 0);
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert_eq!(report.base(), None);
        assert_eq!(report.head(), None);
        assert!(report.runs().is_empty());
        assert!(report.findings().is_empty());
        let reason = report.reason().expect("reason recorded");
        assert!(reason.contains("no-such-ref"), "{reason}");
        let json = report.to_json_string().expect("report serializes");
        assert!(json.contains("\"verdict\": 2"), "{json}");
        assert!(!json.contains("\"runs\": [\n"), "{json}");
    }

    fn pinned_ruff_on_path() -> bool {
        let name = if cfg!(windows) { "ruff.exe" } else { "ruff" };
        env::var_os("PATH")
            .map(|value| env::split_paths(&value).any(|entry| entry.join(name).is_file()))
            .unwrap_or(false)
    }

    #[test]
    fn real_native_run_on_bare_suppression_blocks_only_via_built_in() {
        if !pinned_ruff_on_path() {
            eprintln!("skipping real Ruff check: pinned Ruff {RUFF_VERSION} not on PATH");
            return;
        }
        let (repo, base, head) = repo_with_bare_suppression();
        let report = check(&repo.root, &base, Some(&head));

        assert_eq!(report.verdict(), Verdict::Blocked, "{report:?}");
        assert_eq!(report.runs().len(), 2);
        let run = report
            .runs()
            .iter()
            .find(|run| run.tool == "ruff")
            .expect("required Ruff run recorded");
        assert_eq!(run.status, RunStatus::Completed);
        assert_eq!(run.version.as_deref(), Some(RUFF_VERSION));
        assert_eq!(run.native_exit, Some(0));
        assert_eq!(run.targets, vec!["sample.py".to_string()]);
        assert_eq!(run.rules, vec!["F401".to_string(), "RUF100".to_string()]);
        let budget = report
            .runs()
            .iter()
            .find(|run| run.tool == "file-budget")
            .expect("optional budget run recorded");
        assert!(!budget.required);
        assert_eq!(budget.status, RunStatus::Completed);
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
    }
}
