//! Rust floor parts merged into the protected-inputs verdict.
//!
//! Declaration, toolchain pin, catalog bindings, and workflow
//! text are bound from the base tree only (see
//! `swe_policy::rust_floor`); a head-side policy, pin, workflow,
//! or catalog change can neither enable the floor nor relax a
//! binding. Legs run over the head side and merge into the one
//! protected report, so one verdict derivation decides
//! `2 > 1 > 0` and measured blockers survive an incomplete leg.
//! Native Cargo runs execute only on this protected path, with
//! the base-pinned toolchain, over a head snapshot materialized
//! from git objects into scratch — never the worktree, and never
//! from the plain `check` entry points.
//!
//! Catalog bindings are resolved per language: the Rust legs
//! reuse the existing rule records (`DEP-001`, `TST-006`,
//! `SUP-001`, `CFG-002`) as the `(<rule_id>, rust)` binding of
//! each axis, taking id, severity, and version from the record
//! at the base. No record or fixture is altered for this.

use std::path::Path;
use std::time::Duration;

use swe_adapter::cargo_test::{CargoTestRequest, CargoTestRun, run_cargo_test_collection};
use swe_adapter::rust_metadata::{RustMetadataRun, RustMetadataScope};
use swe_adapter::rust_native::{
    RustClippyRun, RustFormatRun, run_clippy, run_format_check, run_metadata_with_toolchain,
};
use swe_adapter::rust_toolchain::{
    RustNativeRunStatus, RustToolchain, RustToolchainError, RustToolchainPin, parse_toolchain_pin,
};
use swe_check::import_cycles::{ImportCycleBinding, ImportEdge};
use swe_check::rust_suppression::{RustSuppressionBinding, check as check_rust_suppression};
use swe_check::suppression::ChangedLineRange;
use swe_context::change_content::{self, ChangeContentEntry};
use swe_context::git::{self, Changeset};
use swe_context::rust_imports::{self as rust_graph, ModuleEdge as RustModuleEdge};
use swe_context::scope_diff::ScopeDiff;
use swe_model::{Finding, Report, Run, RunStatus};
use swe_policy::rust_floor::{self as rust_policy, RustFloor};
use swe_registry::{Status, parse_record};

use crate::BindingInfo;
use crate::base_bindings::{read_regular_text, read_regular_text_optional};
use crate::scope::snapshot_scratch_dir;

mod mapping;

use crate::tree_materialize::materialize_tree_at_oid;
use mapping::{evaluate_mapping, mapping_parts};

const ERROR: &str = "error";
const PIN_TOOL: &str = "cfg-002:rust-toolchain";
const METADATA_TOOL: &str = "cargo-metadata";
const FORMAT_TOOL: &str = "cargo-fmt";
const FORMAT_RULE_ID: &str = "rustfmt";
const CLIPPY_TOOL: &str = "cargo-clippy";
const COLLECTION_TOOL: &str = "cargo-test";
const CYCLE_TOOL: &str = "dep-001:rust-import-cycles";
const SUPPRESSION_TOOL: &str = "sup-001:rust-suppression";
const BINDING_TOOL: &str = "rust-floor:binding";
const COLLECTION_TIMEOUT: Duration = Duration::from_secs(120);

/// Catalog bindings for the Rust axes, resolved at the base:
/// one existing rule record per axis under the `rust` language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RustBindings {
    pub(crate) cycle: BindingInfo,
    pub(crate) stage: BindingInfo,
    pub(crate) suppression: BindingInfo,
    pub(crate) pin: BindingInfo,
}

/// Declaration, toolchain pin, workflow text, and catalog
/// bindings resolved from the base tree.
#[derive(Debug, Clone)]
pub(crate) struct PreparedFloor {
    pub floor: RustFloor,
    pub pin: RustToolchainPin,
    pub workflow: Option<String>,
    pub bindings: RustBindings,
}

/// Outcome of loading the Rust floor gate at the base.
#[derive(Debug, Clone)]
pub(crate) enum FloorGate {
    /// No `[rust_floor]` declaration at the base: unchanged check.
    Disabled,
    /// Declaration, pin, workflow, and bindings loaded at base.
    Bound(Box<PreparedFloor>),
    /// Declared but unloadable: required incomplete, with reason.
    Failed(String),
}

/// One floor evaluation mapped into report vocabulary.
#[derive(Debug, Clone, Default)]
pub(crate) struct FloorParts {
    pub findings: Vec<Finding>,
    pub runs: Vec<Run>,
    pub reason: Option<String>,
}

pub(crate) fn load_language_binding(
    dir: &Path,
    base_oid: &str,
    path: &str,
    id: &str,
) -> Result<BindingInfo, String> {
    let text = read_regular_text(dir, base_oid, path).map_err(|err| err.to_string())?;
    let parsed = parse_record(path, &text);
    if let Some(diag) = parsed.diagnostics.iter().find(|d| d.is_error()) {
        return Err(format!(
            "invalid catalog record at base: {}: {}",
            diag.code, diag.message
        ));
    }
    let Some(record) = parsed.record else {
        return Err("invalid catalog record at base: no record parsed".to_string());
    };
    if record.id != id {
        return Err(format!(
            "catalog record at base has id {:?}, expected {:?}",
            record.id, id
        ));
    }
    if record.status != Status::Active {
        return Err(format!(
            "catalog record at base is not active (status {:?})",
            record.status.as_str()
        ));
    }
    if !record.binding.resolves() {
        return Err("catalog binding at base has no gate".to_string());
    }
    Ok(BindingInfo {
        rule_id: record.id,
        severity: record.binding.severity,
        version: record.version.to_string(),
    })
}

fn load_bindings(dir: &Path, base_oid: &str) -> Result<RustBindings, String> {
    // The `(rule_id, language)` resolver for this floor: each
    // axis takes its existing catalog record at the base. The
    // record's verifier routing and Python trigger are left as
    // shipped; only id, severity, and version are bound here.
    let one = |path: &str, id: &str| load_language_binding(dir, base_oid, path, id);
    Ok(RustBindings {
        cycle: one("rules/DEP-001.toml", "DEP-001")?,
        stage: one("rules/TST-006.toml", "TST-006")?,
        suppression: one("rules/SUP-001.toml", "SUP-001")?,
        pin: one("rules/CFG-002.toml", "CFG-002")?,
    })
}

/// Resolve the floor gate at `base_oid` from base-tree bytes
/// only. Absence of the declaration is `Disabled`; head bytes
/// never contribute to any part of the binding.
pub(crate) fn load_gate(dir: &Path, base_oid: &str) -> FloorGate {
    let failed = |what: &str, err: String| {
        FloorGate::Failed(format!("cannot load the {what} at base {base_oid}: {err}"))
    };
    let policy = match read_regular_text_optional(dir, base_oid, rust_policy::POLICY_PATH) {
        Ok(text) => text,
        Err(err) => return failed("Rust floor declaration", err.to_string()),
    };
    let Some(text) = policy else {
        return FloorGate::Disabled;
    };
    let floor = match rust_policy::parse_policy(&text) {
        Ok(Some(floor)) => floor,
        Ok(None) => return FloorGate::Disabled,
        Err(err) => return failed("Rust floor declaration", err.to_string()),
    };
    let pin_text = match read_regular_text(dir, base_oid, rust_policy::TOOLCHAIN_PATH) {
        Ok(text) => text,
        Err(err) => return failed("Rust toolchain pin", err.to_string()),
    };
    let pin = match parse_toolchain_pin(&pin_text) {
        Ok(pin) => pin,
        Err(err) => return failed("Rust toolchain pin", err.to_string()),
    };
    let workflow = match read_regular_text_optional(dir, base_oid, &floor.workflow) {
        Ok(workflow) => workflow,
        Err(err) => return failed("declared workflow", err.to_string()),
    };
    match load_bindings(dir, base_oid) {
        Ok(bindings) => FloorGate::Bound(Box::new(PreparedFloor {
            floor,
            pin,
            workflow,
            bindings,
        })),
        Err(err) => failed("Rust floor catalog bindings", err),
    }
}

/// Parts for an unloadable binding: one failed required run.
pub(crate) fn binding_failure_parts(reason: &str) -> FloorParts {
    let (run, _) = failed_leg(BINDING_TOOL, Vec::new(), Vec::new(), reason.to_string());
    FloorParts {
        findings: Vec::new(),
        runs: vec![run],
        reason: Some(reason.to_string()),
    }
}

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

fn finding(
    rule_id: &str,
    severity: &str,
    path: &str,
    line: u32,
    column: u32,
    message: String,
) -> Finding {
    Finding {
        rule_id: rule_id.to_string(),
        severity: severity.to_string(),
        path: path.to_string(),
        line,
        column,
        message,
    }
}

/// Adapter failure detail with its status kept verbatim, so a
/// mapped model failure still names the measurement that failed.
fn adapter_reason(status: &str, reason: Option<&str>) -> String {
    format!("{status}: {}", reason.unwrap_or("run did not complete"))
}

fn map_native(status: RustNativeRunStatus) -> RunStatus {
    match status {
        RustNativeRunStatus::Completed => RunStatus::Completed,
        RustNativeRunStatus::MissingTool => RunStatus::MissingTool,
        RustNativeRunStatus::VersionMismatch => RunStatus::VersionMismatch,
        RustNativeRunStatus::MissingComponent | RustNativeRunStatus::Failed => RunStatus::Failed,
    }
}

/// Metadata outcome: every adapter failure status maps to model
/// `Failed` (never a small workspace), with the adapter status
/// kept in the reason. Covered manifests are targets only on a
/// completed run.
fn metadata_parts(run: &RustMetadataRun) -> (Run, Option<String>) {
    let completed = run.is_completed();
    let mut mapped = leg(
        METADATA_TOOL,
        if completed {
            RunStatus::Completed
        } else {
            RunStatus::Failed
        },
        Vec::new(),
    );
    if completed {
        mapped.targets = run.covered.clone();
    }
    mapped.requested = run.requested.clone();
    mapped.version = run.version.clone();
    mapped.native_exit = completed.then_some(run.native_exit).flatten();
    if completed {
        (mapped, None)
    } else {
        let why = adapter_reason(run.status.as_str(), run.reason.as_deref());
        mapped.reason = Some(why.clone());
        (mapped, Some(why))
    }
}

/// Toolchain resolution failure: one `CFG-002` finding at the
/// pin path plus a failed required run, so the verdict is
/// incomplete (2) while other measured findings stay recorded.
fn pin_failure_parts(err: &RustToolchainError, pin: &BindingInfo) -> (Finding, Run, String) {
    let reason = format!(
        "rust toolchain pin incomplete ({}): {}",
        err.status.as_str(),
        err.reason
    );
    let found = finding(
        &pin.rule_id,
        &pin.severity,
        rust_policy::TOOLCHAIN_PATH,
        1,
        1,
        reason.clone(),
    );
    let mut run = leg(PIN_TOOL, RunStatus::Failed, vec![pin.rule_id.clone()]);
    run.version = err.observed.clone();
    run.reason = Some(reason.clone());
    (found, run, reason)
}

/// Format drift findings under the completed format run.
fn format_parts(
    run: &RustFormatRun,
    covered: &[String],
    scope: &RustMetadataScope,
) -> (Vec<Finding>, Run, Option<String>) {
    let completed = run.is_completed();
    let findings = if completed {
        run.diffs
            .iter()
            .map(|path| {
                finding(
                    FORMAT_RULE_ID,
                    ERROR,
                    path,
                    1,
                    1,
                    "cargo fmt would reformat this file".to_string(),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut mapped = leg(FORMAT_TOOL, map_native(run.status), Vec::new());
    if completed {
        mapped.targets = covered.to_vec();
    }
    mapped.requested = scope.requested_tokens();
    mapped.version = run.version.clone();
    mapped.native_exit = completed.then_some(run.native_exit).flatten();
    let reason = if completed {
        None
    } else {
        let why = adapter_reason(run.status.as_str(), run.reason.as_deref());
        mapped.reason = Some(why.clone());
        Some(why)
    };
    (findings, mapped, reason)
}

/// Clippy/rustc diagnostics: native codes kept; only error
/// level blocks, warnings stay advisory.
fn clippy_parts(run: &RustClippyRun, covered: &[String]) -> (Vec<Finding>, Run, Option<String>) {
    let completed = run.is_completed();
    let findings = if completed {
        run.diagnostics
            .iter()
            .map(|d| Finding {
                rule_id: d.code.clone().unwrap_or_else(|| CLIPPY_TOOL.to_string()),
                severity: if d.level == ERROR {
                    ERROR.to_string()
                } else {
                    "advisory".to_string()
                },
                path: d.path.clone(),
                line: d.line,
                column: d.column,
                message: d.message.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut mapped = leg(CLIPPY_TOOL, map_native(run.status), Vec::new());
    if completed {
        mapped.targets = covered.to_vec();
    }
    mapped.requested = run.requested.clone();
    mapped.version = run.version.clone();
    mapped.native_exit = completed.then_some(run.native_exit).flatten();
    let reason = if completed {
        None
    } else {
        let why = adapter_reason(run.status.as_str(), run.reason.as_deref());
        mapped.reason = Some(why.clone());
        Some(why)
    };
    (findings, mapped, reason)
}

/// Collection outcome: a completed measured zero is a `TST-006`
/// finding; a failed run is incompleteness, never a zero.
fn collection_parts(
    run: &CargoTestRun,
    floor: &RustFloor,
    stage: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>) {
    let completed = run.is_completed();
    let mut findings = Vec::new();
    if completed && run.total_tests == Some(0) {
        findings.push(finding(
            &stage.rule_id,
            &stage.severity,
            &floor.workflow,
            1,
            1,
            format!(
                "declared stage {:?} collected zero test nodes",
                floor.stage.id
            ),
        ));
    }
    let mut mapped = leg(
        COLLECTION_TOOL,
        if completed {
            RunStatus::Completed
        } else {
            RunStatus::Failed
        },
        vec![stage.rule_id.clone()],
    );
    if completed {
        mapped.targets = run
            .targets
            .iter()
            .map(|target| target.source.clone())
            .collect();
    }
    mapped.requested = run.requested.clone();
    mapped.version = run.version.clone();
    mapped.native_exit = completed.then_some(run.native_exit).flatten();
    let reason = if completed {
        None
    } else {
        let why = adapter_reason(run.status.as_str(), run.reason.as_deref());
        mapped.reason = Some(why.clone());
        Some(why)
    };
    (findings, mapped, reason)
}

/// Judge new head edges against the base graph, spans kept.
fn cycle_findings(
    base_edges: &[RustModuleEdge],
    head_edges: &[RustModuleEdge],
    binding: &BindingInfo,
) -> Result<Vec<Finding>, String> {
    let convert = |edges: &[RustModuleEdge]| -> Vec<ImportEdge> {
        edges
            .iter()
            .map(|edge| ImportEdge {
                from: edge.from.clone(),
                to: edge.to.clone(),
                path: edge.path.clone(),
                line: edge.line,
                column: edge.column,
                end_line: edge.end_line,
                end_column: edge.end_column,
            })
            .collect()
    };
    let span_binding = ImportCycleBinding {
        rule_id: &binding.rule_id,
        severity: &binding.severity,
    };
    swe_check::import_cycles::check(&convert(base_edges), &convert(head_edges), &span_binding)
        .map(|found| {
            found
                .into_iter()
                .map(|cycle| {
                    finding(
                        &cycle.rule_id,
                        &cycle.severity,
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

/// Import-cycle leg over both resolved commits. A graph that
/// cannot be built is a failed required run plus a reason,
/// never a silently clean graph.
fn cycle_leg(
    cwd: &Path,
    base_oid: &str,
    head_oid: &str,
    floor: &RustFloor,
    binding: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>) {
    let rules = vec![binding.rule_id.clone()];
    let fail = |detail: String| {
        let (run, why) = failed_leg(CYCLE_TOOL, rules.clone(), Vec::new(), detail);
        (Vec::new(), run, Some(why))
    };
    let roots: Vec<&str> = floor.graph_roots.iter().map(String::as_str).collect();
    let base = match rust_graph::build_graph_at_oid(cwd, base_oid, &roots) {
        Ok(graph) => graph,
        Err(err) => return fail(format!("import graph incomplete: {err}")),
    };
    let head = match rust_graph::build_graph_at_oid(cwd, head_oid, &roots) {
        Ok(graph) => graph,
        Err(err) => return fail(format!("import graph incomplete: {err}")),
    };
    match cycle_findings(&base.edges, &head.edges, binding) {
        Ok(findings) => {
            let paths: Vec<String> = head.modules.values().cloned().collect();
            let mut run = leg(CYCLE_TOOL, RunStatus::Completed, rules);
            run.requested = paths.clone();
            run.targets = paths;
            (findings, run, None)
        }
        Err(message) => fail(format!("import cycle check incomplete: {message}")),
    }
}

/// Suppression outcome over supplied head files. One bad file
/// makes the leg incomplete without discarding findings
/// measured in the files that did check.
fn suppression_parts(
    files: &[(String, Vec<u8>, Vec<ChangedLineRange>)],
    binding: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>) {
    let binding_ref = RustSuppressionBinding {
        rule_id: &binding.rule_id,
        severity: &binding.severity,
    };
    let mut findings = Vec::new();
    let mut checked: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for (path, content, ranges) in files {
        let Ok(text) = std::str::from_utf8(content) else {
            errors.push(format!("{path}: head content is not valid UTF-8"));
            continue;
        };
        match check_rust_suppression(path, text, ranges, &binding_ref) {
            Ok(found) => {
                checked.push(path.clone());
                findings.extend(found.into_iter().map(|f| Finding {
                    rule_id: f.rule_id,
                    severity: f.severity,
                    path: f.path,
                    line: f.line,
                    column: f.column,
                    message: f.message,
                }));
            }
            Err(err) => errors.push(err.to_string()),
        }
    }
    let requested: Vec<String> = files.iter().map(|(path, _, _)| path.clone()).collect();
    let rules = vec![binding.rule_id.clone()];
    if errors.is_empty() {
        let mut run = leg(SUPPRESSION_TOOL, RunStatus::Completed, rules);
        run.requested = requested;
        run.targets = checked;
        (findings, run, None)
    } else {
        let why = format!("rust suppression check incomplete: {}", errors.join("; "));
        let (run, _) = failed_leg(SUPPRESSION_TOOL, rules, requested, why.clone());
        (findings, run, Some(why))
    }
}

fn suppression_leg(
    entries: &[ChangeContentEntry],
    binding: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>) {
    let files: Vec<(String, Vec<u8>, Vec<ChangedLineRange>)> = entries
        .iter()
        .filter(|entry| entry.is_regular() && entry.path.ends_with(".rs"))
        .map(|entry| {
            (
                entry.path.clone(),
                entry.content.clone(),
                entry
                    .new_ranges
                    .iter()
                    .map(|range| ChangedLineRange::new(range.start, range.count))
                    .collect(),
            )
        })
        .collect();
    suppression_parts(&files, binding)
}

fn failed_native_legs(
    reason: &str,
    scope: &RustMetadataScope,
    request: &CargoTestRequest,
    stage: &BindingInfo,
    runs: &mut Vec<Run>,
    reasons: &mut Vec<String>,
) {
    for (tool, rules, requested) in [
        (METADATA_TOOL, Vec::new(), scope.requested_tokens()),
        (FORMAT_TOOL, Vec::new(), scope.requested_tokens()),
        (CLIPPY_TOOL, Vec::new(), scope.requested_tokens()),
        (
            COLLECTION_TOOL,
            vec![stage.rule_id.clone()],
            request.requested_tokens(),
        ),
    ] {
        let why = format!("{tool} incomplete: {reason}");
        let (run, _) = failed_leg(tool, rules, requested, why.clone());
        runs.push(run);
        reasons.push(why);
    }
}

/// Run every floor leg once over the prepared binding. This is
/// the only path that spawns native Rust tools, and it is
/// reached only from the protected-inputs check.
pub(crate) fn run_prepared(
    cwd: &Path,
    base_oid: &str,
    head_oid: &str,
    changeset: &Changeset,
    prepared: &PreparedFloor,
    diff: &ScopeDiff,
) -> FloorParts {
    let floor = &prepared.floor;
    let bindings = &prepared.bindings;
    let mut findings: Vec<Finding> = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();

    let (found, run, why) = cycle_leg(cwd, base_oid, head_oid, floor, &bindings.cycle);
    findings.extend(found);
    runs.push(run);
    reasons.extend(why);

    match change_content::collect(cwd, diff) {
        Ok(content) => {
            let (found, run, why) = suppression_leg(content.entries(), &bindings.suppression);
            findings.extend(found);
            runs.push(run);
            reasons.extend(why);
        }
        Err(err) => {
            let (run, why) = failed_leg(
                SUPPRESSION_TOOL,
                vec![bindings.suppression.rule_id.clone()],
                Vec::new(),
                format!("rust suppression check incomplete: {err}"),
            );
            runs.push(run);
            reasons.push(why);
        }
    }

    let scope = RustMetadataScope::from_floor_parts(&floor.features, floor.target.as_deref());
    let request = CargoTestRequest {
        stage_id: floor.stage.id.clone(),
        job: floor.job.clone(),
        step: floor.step.clone(),
        scope: scope.clone(),
        required_targets: Vec::new(),
    };
    let mut collection_completed = false;
    match RustToolchain::resolve(&prepared.pin) {
        Err(err) => {
            let (found, run, why) = pin_failure_parts(&err, &bindings.pin);
            findings.push(found);
            runs.push(run);
            reasons.push(why);
            let detail = adapter_reason(err.status.as_str(), Some(&err.reason));
            failed_native_legs(
                &detail,
                &scope,
                &request,
                &bindings.stage,
                &mut runs,
                &mut reasons,
            );
        }
        Ok(toolchain) => {
            let mut pin_run = leg(
                PIN_TOOL,
                RunStatus::Completed,
                vec![bindings.pin.rule_id.clone()],
            );
            pin_run.version = Some(toolchain.version().to_string());
            runs.push(pin_run);
            let scratch = snapshot_scratch_dir(changeset.snapshot.root(), "rust-head");
            match materialize_tree_at_oid(cwd, head_oid, &scratch) {
                Err(message) => {
                    let detail = format!("cannot materialize the head snapshot: {message}");
                    failed_native_legs(
                        &detail,
                        &scope,
                        &request,
                        &bindings.stage,
                        &mut runs,
                        &mut reasons,
                    );
                }
                Ok(()) => {
                    let metadata = run_metadata_with_toolchain(&toolchain, &scratch, &scope);
                    let covered: Vec<String> = if metadata.is_completed() {
                        metadata.covered.clone()
                    } else {
                        Vec::new()
                    };
                    let (mapped, why) = metadata_parts(&metadata);
                    runs.push(mapped);
                    reasons.extend(why);

                    let format_run = run_format_check(&toolchain, &scratch);
                    let (found, mapped, why) = format_parts(&format_run, &covered, &scope);
                    findings.extend(found);
                    runs.push(mapped);
                    reasons.extend(why);

                    let clippy_run = run_clippy(&toolchain, &scratch, &scope);
                    let (found, mapped, why) = clippy_parts(&clippy_run, &covered);
                    findings.extend(found);
                    runs.push(mapped);
                    reasons.extend(why);

                    let test_run = run_cargo_test_collection(
                        &toolchain,
                        &scratch,
                        &request,
                        COLLECTION_TIMEOUT,
                    );
                    collection_completed = test_run.is_completed();
                    let (found, mapped, why) = collection_parts(&test_run, floor, &bindings.stage);
                    findings.extend(found);
                    runs.push(mapped);
                    reasons.extend(why);
                }
            }
            let _ = std::fs::remove_dir_all(&scratch);
        }
    }

    let outcome = evaluate_mapping(floor, prepared.workflow.as_deref());
    let (found, why) = mapping_parts(&outcome, floor, &bindings.stage, collection_completed);
    findings.extend(found);
    reasons.extend(why);

    FloorParts {
        findings,
        runs,
        reason: (!reasons.is_empty()).then(|| reasons.join("; ")),
    }
}

/// Merge the gated Rust floor parts into one protected report.
pub(crate) fn apply_rust_floor(
    report: Report,
    gate: &FloorGate,
    cwd: &Path,
    base_oid: &str,
    head_oid: &str,
    changeset: &Changeset,
    diff: &ScopeDiff,
) -> Report {
    let parts = match gate {
        FloorGate::Disabled => return report,
        FloorGate::Failed(reason) => binding_failure_parts(reason),
        FloorGate::Bound(prepared) => {
            run_prepared(cwd, base_oid, head_oid, changeset, prepared, diff)
        }
    };
    let reasons: Vec<String> = parts.reason.iter().cloned().collect();
    report.merge_parts(parts.findings, parts.runs, &reasons)
}

#[cfg(test)]
mod tests;
