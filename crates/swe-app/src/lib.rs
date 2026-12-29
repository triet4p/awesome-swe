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

pub mod applicability;
pub mod audit;
pub mod base_bindings;
pub mod catalog_init;
pub mod catalog_lock;
pub mod change_hygiene;
pub mod coverage;
pub mod edge_policy;
pub mod file_budget;
pub(crate) mod gate_spawn;
pub mod gates;
pub mod java_floor;
pub mod observer;
pub mod observer_endpoint;
pub mod planning;
pub mod preview;
pub mod protected_inputs;
pub mod protected_review;
pub mod python_coverage;
pub mod python_floor;
pub mod receipt;
pub mod registry;
pub mod rust_floor;
pub mod schema_description;
pub mod scope;
pub mod seam_check;
pub mod seam_derive;
pub mod skills;
pub(crate) mod suppression_run;
pub(crate) mod tree_materialize;
pub(crate) use scope::{ScopeParts, scope_parts};
use std::path::{Path, PathBuf};
use swe_adapter::ruff::{self, RuffRun, RuffRunStatus};
use swe_context::git::{self, ChangedPythonFile};
use swe_model::counters::RuleCounters;
use swe_model::{Finding, Report, Run, RunStatus};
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
            parts.runs(),
            parts.reason.clone(),
        ),
        counters: parts.counters(),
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
                        parts.runs(),
                        Some(reason),
                    ),
                    counters: parts.counters(),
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
                    parts.runs(),
                    parts.reason.clone(),
                ),
                counters: parts.counters(),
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
    let (sup_findings, sup_run, predicate_errors, sup_fired) =
        crate::suppression_run::run_suppression_predicate(files, sup_binding);
    findings.extend(sup_findings);

    if let Some(parts) = &scope_parts {
        findings.extend(parts.findings.iter().cloned());
    }

    let targets: Vec<PathBuf> = files.iter().map(|file| PathBuf::from(&file.path)).collect();
    let ruff_run = run_ruff(snapshot_root, &targets);
    let (run, native_findings) = map_ruff_run(&ruff_run, pin_binding, expected_ruff_version);
    findings.extend(native_findings);

    let mut runs = vec![run, sup_run];
    let mut reason_parts: Vec<String> = Vec::new();
    if !predicate_errors.is_empty() {
        reason_parts.push(format!(
            "built-in suppression check did not complete: {}",
            predicate_errors.join("; ")
        ));
    }
    if let Some(parts) = &scope_parts {
        runs.extend(parts.runs());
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
        counters.extend(parts.counters());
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
    // An observed below-minimum version is a pin finding; a missing
    // tool or an unobserved probe failure never claims a mismatch,
    // and a newer-than-minimum version satisfies the pin. The run
    // itself stays required and not completed either way, so the
    // verdict remains incomplete without any native finding.
    if let Some(info) = pin_binding
        && run.status == RuffRunStatus::VersionMismatch
        && let Some(observed) = &run.version
        && !ruff::version_at_least(observed, expected_ruff_version)
    {
        findings.push(Finding {
            rule_id: info.rule_id.clone(),
            severity: info.severity.clone(),
            path: run.targets.first().cloned().unwrap_or_default(),
            line: 1,
            column: 1,
            message: format!(
                "Ruff version mismatch: expected minimum version {} (>= {}), \
                 observed {}; install Ruff >= {} and put it first on PATH",
                expected_ruff_version, expected_ruff_version, observed, expected_ruff_version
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
                .is_some_and(|version| !ruff::version_at_least(version, expected_ruff_version)) =>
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
#[path = "lock_tests.rs"]
mod lock_tests;
#[cfg(test)]
mod schema_docs_report_tests;
#[cfg(test)]
mod schema_docs_tests;
#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
