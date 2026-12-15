//! Bound C++ floor legs over one protected-check evaluation.
//!
//! A bound declaration (see the parent module) runs every
//! required leg exactly once and merges the parts into the
//! one protected report, so one verdict derivation decides
//! `2 > 1 > 0` and measured blockers survive an incomplete
//! leg. The legs are:
//!
//! - `CFG-002`: the pinned toolchain is resolved and probed;
//!   the executables it verifies are the ones every later run
//!   spawns. A mismatch or a missing tool is a finding at the
//!   pin lock plus failed required runs, never a fallback.
//! - `SUP-001`: the broad-suppression predicate over changed
//!   C++ lines. It needs no toolchain, so its measured
//!   findings are recorded even when the pin leg fails.
//! - `DEP-001`: the direct include graph over fresh
//!   per-snapshot compilation databases, judged by the shared
//!   cycle ratchet per configuration.
//! - Native `clang-format`, `clang++`, and `clang-tidy` runs
//!   over the resolved scope under the base-pinned style and
//!   tidy configuration. Their diagnostics keep the native
//!   code as rule id; warnings stay advisory.
//! - `TST-006`: the declared stage/job/step mapping matched
//!   against the base workflow as data, plus a fresh CTest
//!   collection (listing only, never test bodies) of the
//!   head build tree per affected unit/configuration pair.
//!   A completed zero is a finding; an unobservable listing
//!   is incomplete, never a zero.
//!
//! Fresh databases come from configuring each materialized
//! snapshot with the probed CMake and the declared recipe
//! directory into scratch build trees. The configure argv is
//! built here from the probed executables and the pinned
//! generator; no database entry, response file, or workflow
//! shell chooses a command. A snapshot whose recipe cannot
//! be configured, or whose database cannot be validated,
//! leaves the dependent legs incomplete with the reason —
//! never a silently smaller or cleaner scope.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use swe_adapter::cpp_compile_db::CppCompileDatabase;
use swe_adapter::cpp_compiler_diagnostics::check_compiler;
use swe_adapter::cpp_format::check_format;
use swe_adapter::cpp_include_graph::{CppIncludeStatus, evaluate_include_graphs};
use swe_adapter::cpp_scope::{
    CppScopeDeclaration, CppScopeResolution, CppScopeStatus, CppUnitDeclaration,
};
use swe_adapter::cpp_test_collection::{
    CppTestCollection, CppTestCollectionRequest, collect_tests,
};
use swe_adapter::cpp_tidy_diagnostics::check_tidy;
use swe_adapter::cpp_toolchain::{CppProbeStatus, CppToolchain, CppToolchainError};
use swe_check::import_cycles::ImportCycleBinding;
use swe_context::change_content;
use swe_model::{Finding, Report, Run, RunStatus};
use swe_policy::cpp_floor::CppFloor;

use super::{BINDING_TOOL, CppBindings, CppFloorContext, FloorGate, PreparedFloor};
use crate::BindingInfo;

mod collection;
mod configure;
mod native;

use collection::{collection_parts, config_label, mapping_parts};
use configure::{prepare_side, recipe_source_dir, unique_scratch};
use native::{compiler_parts, format_parts, push_native, suppression_leg, tidy_parts};

#[cfg(test)]
use native::suppression_parts;

const PIN_TOOL: &str = "cfg-002:cpp-toolchain";
const CYCLE_TOOL: &str = "dep-001:cpp-include-graph";
const SUPPRESSION_TOOL: &str = "sup-001:cpp-suppression";
const COLLECTION_TOOL: &str = "ctest";
const FORMAT_TOOL: &str = "clang-format";
const FORMAT_RULE: &str = "clang-format";
const COMPILER_TOOL: &str = "clang++";
const COMPILER_RULE: &str = "clang++";
const TIDY_TOOL: &str = "clang-tidy";
const ERROR: &str = "error";
const CONFIGURE_TIMEOUT: Duration = Duration::from_secs(120);
const COLLECTION_TIMEOUT: Duration = Duration::from_secs(120);

/// One floor evaluation mapped into report vocabulary.
#[derive(Debug, Clone, Default)]
pub(super) struct FloorParts {
    findings: Vec<Finding>,
    runs: Vec<Run>,
    reasons: Vec<String>,
}

impl FloorParts {
    fn push(&mut self, found: Vec<Finding>, run: Run, why: Option<String>) {
        self.findings.extend(found);
        self.runs.push(run);
        self.reasons.extend(why);
    }

    fn failed(&mut self, tool: &str, rules: Vec<String>, requested: Vec<String>, why: String) {
        let (run, _) = failed_leg(tool, rules, requested, why.clone());
        self.runs.push(run);
        self.reasons.push(why);
    }
}

/// Parts for an unloadable binding: one failed required run.
fn binding_failure_parts(reason: &str) -> FloorParts {
    let (run, _) = failed_leg(BINDING_TOOL, Vec::new(), Vec::new(), reason.to_string());
    FloorParts {
        findings: Vec::new(),
        runs: vec![run],
        reasons: vec![reason.to_string()],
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

fn map_probe(status: CppProbeStatus) -> RunStatus {
    match status {
        CppProbeStatus::MissingTool => RunStatus::MissingTool,
        CppProbeStatus::VersionMismatch => RunStatus::VersionMismatch,
        CppProbeStatus::Failed => RunStatus::Failed,
    }
}

/// Toolchain resolution failure: one `CFG-002` finding at the
/// pin path plus a failed required run, so the verdict is
/// incomplete (2) while other measured findings stay recorded.
/// Missing-tool and version-mismatch keep their distinct run
/// statuses; no other toolchain is ever substituted.
fn pin_failure_parts(
    err: &CppToolchainError,
    pin: &BindingInfo,
    pin_lock_path: &str,
) -> (Finding, Run, String) {
    let reason = format!(
        "cpp toolchain pin incomplete ({}): {}",
        err.status.as_str(),
        err.reason
    );
    let found = finding(
        &pin.rule_id,
        &pin.severity,
        pin_lock_path,
        1,
        1,
        reason.clone(),
    );
    let mut run = leg(PIN_TOOL, map_probe(err.status), vec![pin.rule_id.clone()]);
    run.version = err.observed.clone();
    run.reason = Some(reason.clone());
    (found, run, reason)
}

/// Requested tokens when no database could be resolved: the
/// full declared unit ask, stated without inventing a
/// configuration the run never measured.
fn declaration_tokens(floor: &CppFloor) -> Vec<String> {
    floor
        .units
        .iter()
        .map(|unit| format!("unit:{}", unit.id))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Failed runs for the database-dependent legs, each with its
/// own reason so no leg reads as measured when it was not.
fn failed_db_legs(
    parts: &mut FloorParts,
    bindings: &CppBindings,
    requested: &[String],
    detail: &str,
) {
    for (tool, rules) in [
        (CYCLE_TOOL, vec![bindings.cycle.rule_id.clone()]),
        (FORMAT_TOOL, Vec::new()),
        (COMPILER_TOOL, Vec::new()),
        (TIDY_TOOL, Vec::new()),
        (COLLECTION_TOOL, vec![bindings.stage.rule_id.clone()]),
    ] {
        parts.failed(
            tool,
            rules,
            requested.to_vec(),
            format!("{tool} incomplete: {detail}"),
        );
    }
}

/// Include-graph outcome: a completed evaluation maps its
/// cycle findings with spans kept; an incomplete one claims
/// no findings and fails the required run.
fn cycle_parts(
    evaluation: &swe_adapter::cpp_include_graph::CppIncludeEvaluation,
    binding: &BindingInfo,
    scope: &CppScopeResolution,
) -> (Vec<Finding>, Run, Option<String>) {
    let rules = vec![binding.rule_id.clone()];
    if evaluation.status == CppIncludeStatus::Complete {
        let findings = evaluation
            .findings
            .iter()
            .map(|found| {
                finding(
                    &found.finding.rule_id,
                    &found.finding.severity,
                    &found.finding.path,
                    found.finding.line,
                    found.finding.column,
                    found.finding.message.clone(),
                )
            })
            .collect();
        let mut run = leg(CYCLE_TOOL, RunStatus::Completed, rules);
        run.requested = scope.requested.clone();
        run.targets = scope
            .affected_tus
            .iter()
            .map(|tu| tu.source.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        (findings, run, None)
    } else {
        let why = format!(
            "cpp include graph incomplete: {}",
            evaluation
                .reason
                .as_deref()
                .unwrap_or("run did not complete")
        );
        let (run, _) = failed_leg(CYCLE_TOOL, rules, scope.requested.clone(), why.clone());
        (Vec::new(), run, Some(why))
    }
}

fn declaration_scope(floor: &CppFloor) -> CppScopeDeclaration {
    CppScopeDeclaration {
        units: floor
            .units
            .iter()
            .map(|unit| CppUnitDeclaration {
                id: unit.id.clone(),
                directories: unit.directories.clone(),
            })
            .collect(),
    }
}

/// Run every floor leg once over the prepared binding. This
/// is the only path that spawns native C++ tools or configures
/// build trees, and it is reached only from the
/// protected-inputs check. Scratch trees and build dirs are
/// removed before returning, on every outcome.
fn run_prepared(ctx: &CppFloorContext<'_>, prepared: &PreparedFloor) -> FloorParts {
    let floor = &prepared.floor;
    let bindings = &prepared.bindings;
    let mut parts = FloorParts::default();

    // Suppression needs no toolchain: measured findings are
    // kept even when every native leg is incomplete.
    match change_content::collect(ctx.cwd, ctx.diff) {
        Ok(content) => {
            let (found, run, why) = suppression_leg(content.entries(), &bindings.suppression);
            parts.push(found, run, why);
        }
        Err(err) => {
            parts.failed(
                SUPPRESSION_TOOL,
                vec![bindings.suppression.rule_id.clone()],
                Vec::new(),
                format!("cpp suppression check incomplete: {err}"),
            );
        }
    }

    let toolchain = match CppToolchain::resolve(&prepared.pin) {
        Err(err) => {
            let (found, run, why) = pin_failure_parts(&err, &bindings.pin, &floor.pin_lock);
            parts.findings.push(found);
            parts.runs.push(run);
            parts.reasons.push(why);
            let detail = format!("{}: {}", err.status.as_str(), err.reason);
            failed_db_legs(&mut parts, bindings, &declaration_tokens(floor), &detail);
            let (found, why) =
                mapping_parts(floor, prepared.workflow.as_deref(), &bindings.stage, false);
            parts.findings.extend(found);
            parts.reasons.extend(why);
            return parts;
        }
        Ok(toolchain) => toolchain,
    };
    let mut pin_run = leg(
        PIN_TOOL,
        RunStatus::Completed,
        vec![bindings.pin.rule_id.clone()],
    );
    pin_run.version = Some(toolchain.clang_version().to_string());
    parts.runs.push(pin_run);

    let head_oid = ctx.changeset.head_oid.clone();
    let build_dir = unique_scratch(ctx.changeset.snapshot.root(), "cpp-build");
    let base_side = prepare_side(
        ctx,
        &toolchain,
        prepared,
        ctx.base_oid,
        "cpp-base",
        &build_dir,
    );
    // The base database is loaded; its build tree can go so
    // the head side configures into the same path.
    if base_side.is_ok() {
        let _ = std::fs::remove_dir_all(&build_dir);
    }
    let head_side = prepare_side(ctx, &toolchain, prepared, &head_oid, "cpp-head", &build_dir);
    let base_root: Option<&Path> = base_side.as_ref().ok().map(|(root, _, _)| root.as_path());
    let base_error: Option<&str> = base_side.as_ref().err().map(String::as_str);
    let mut collection_completed = false;
    match &head_side {
        Err(detail) => {
            failed_db_legs(&mut parts, bindings, &declaration_tokens(floor), detail);
        }
        Ok((head_root, head_build, head_database)) => {
            let scope = resolve_scope(ctx, floor, head_database);
            if scope.affected_tus.is_empty() && scope.status != CppScopeStatus::Incomplete {
                // Nothing in the diff touches the declared
                // scope (an empty delta): no database leg has
                // anything to measure, mirroring the other
                // floors' empty native-leg behavior.
            } else {
                match &base_side {
                    Ok((_, _, base_database)) => {
                        let span_binding = ImportCycleBinding {
                            rule_id: &bindings.cycle.rule_id,
                            severity: &bindings.cycle.severity,
                        };
                        let evaluation = evaluate_include_graphs(
                            base_database,
                            head_database,
                            &scope,
                            &span_binding,
                        );
                        let (found, run, why) = cycle_parts(&evaluation, &bindings.cycle, &scope);
                        parts.push(found, run, why);
                    }
                    Err(detail) => {
                        // The head database still measures the
                        // native, scope, and collection legs;
                        // only the cycle comparison needs the
                        // base side too.
                        parts.failed(
                            CYCLE_TOOL,
                            vec![bindings.cycle.rule_id.clone()],
                            scope.requested.clone(),
                            format!("cpp include graph incomplete: {detail}"),
                        );
                    }
                }
                run_head_database_legs(
                    &mut parts,
                    &toolchain,
                    base_root,
                    base_error,
                    head_root,
                    head_build,
                    head_database,
                    &scope,
                    floor,
                    bindings,
                    &mut collection_completed,
                );
            }
        }
    }

    let (found, why) = mapping_parts(
        floor,
        prepared.workflow.as_deref(),
        &bindings.stage,
        collection_completed,
    );
    parts.findings.extend(found);
    parts.reasons.extend(why);

    cleanup_side(&base_side);
    cleanup_side(&head_side);
    cleanup_build(&build_dir);
    parts
}

fn cleanup_side(side: &Result<(PathBuf, PathBuf, CppCompileDatabase), String>) {
    if let Ok((root, _, _)) = side {
        let _ = std::fs::remove_dir_all(root);
    }
}

fn cleanup_build(build_dir: &Path) {
    let _ = std::fs::remove_dir_all(build_dir);
}

fn resolve_scope(
    ctx: &CppFloorContext<'_>,
    floor: &CppFloor,
    head_database: &CppCompileDatabase,
) -> CppScopeResolution {
    let configs: Vec<String> = head_database
        .entries()
        .iter()
        .map(|entry| entry.config_signature.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let changed: Vec<String> = ctx.diff.paths().map(str::to_string).collect();
    declaration_scope(floor).resolve(head_database, &changed, &configs)
}

/// Format, compiler, tidy, and collection legs over the head
/// database and resolved scope. An incomplete scope makes
/// every substrate evaluation incomplete with the scope
/// reason: a partial database is never a clean or zero
/// result, and no collection pair is credited.
#[allow(clippy::too_many_arguments)]
fn run_head_database_legs(
    parts: &mut FloorParts,
    toolchain: &CppToolchain,
    base_root: Option<&Path>,
    base_error: Option<&str>,
    head_root: &Path,
    head_build: &Path,
    head_database: &CppCompileDatabase,
    scope: &CppScopeResolution,
    floor: &CppFloor,
    bindings: &CppBindings,
    collection_completed: &mut bool,
) {
    // The trusted style and tidy configuration are base
    // authority: when the base snapshot could not be
    // prepared, those legs are incomplete rather than read
    // from the head side.
    match base_root {
        Some(root) => {
            let style = root.join(&floor.style_file);
            let evaluation = check_format(toolchain, head_database, scope, &style);
            let (found, run, why) =
                format_parts(&evaluation, toolchain.clang_format_version(), scope);
            push_native(parts, found, run, why);
        }
        None => {
            parts.failed(
                FORMAT_TOOL,
                Vec::new(),
                scope.requested.clone(),
                format!(
                    "cpp format incomplete: {}",
                    base_error.unwrap_or("base snapshot unavailable")
                ),
            );
        }
    }

    let evaluation = check_compiler(toolchain, head_database, scope);
    let (found, run, why) = compiler_parts(&evaluation, toolchain.clang_version(), scope);
    push_native(parts, found, run, why);

    match base_root {
        Some(root) => {
            let tidy_config = root.join(&floor.tidy_config);
            let evaluation = check_tidy(toolchain, head_database, scope, &tidy_config);
            let (found, run, why) = tidy_parts(&evaluation, toolchain.clang_tidy_version(), scope);
            push_native(parts, found, run, why);
        }
        None => {
            parts.failed(
                TIDY_TOOL,
                Vec::new(),
                scope.requested.clone(),
                format!(
                    "cpp tidy incomplete: {}",
                    base_error.unwrap_or("base snapshot unavailable")
                ),
            );
        }
    }

    if scope.status == CppScopeStatus::Incomplete {
        parts.failed(
            COLLECTION_TOOL,
            vec![bindings.stage.rule_id.clone()],
            scope.requested.clone(),
            format!(
                "cpp test collection incomplete: {}",
                scope
                    .reason
                    .clone()
                    .unwrap_or_else(|| "scope resolution did not complete".to_string())
            ),
        );
        return;
    }
    let pairs: Vec<(String, String)> = scope
        .affected_tus
        .iter()
        .map(|tu| (tu.unit.clone(), tu.config_signature.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut collection_runs: Vec<CppTestCollection> = Vec::new();
    for (unit, config_signature) in &pairs {
        let request = CppTestCollectionRequest {
            stage_id: floor.stage.id.clone(),
            job: floor.job.clone(),
            step: floor.step.clone(),
            unit: unit.clone(),
            config_signature: config_label(config_signature),
            build_tree: head_build.to_path_buf(),
            expected_source_root: recipe_source_dir(head_root, floor),
            build_config: None,
            test_regex: None,
            label_regex: None,
        };
        collection_runs.push(collect_tests(toolchain, &request, COLLECTION_TIMEOUT));
    }
    let (found, run, why, completed) =
        collection_parts(&collection_runs, &pairs, scope, floor, &bindings.stage);
    parts.findings.extend(found);
    parts.runs.push(run);
    parts.reasons.extend(why);
    *collection_completed = completed;
}

/// Merge the gated C++ floor parts into one protected report.
pub(super) fn apply_cpp_floor(
    report: Report,
    gate: &FloorGate,
    ctx: &CppFloorContext<'_>,
) -> Report {
    let parts = match gate {
        FloorGate::Disabled => return report,
        FloorGate::Failed(reason) => binding_failure_parts(reason),
        FloorGate::Bound(prepared) => run_prepared(ctx, prepared),
    };
    report.merge_parts(parts.findings, parts.runs, &parts.reasons)
}

#[cfg(test)]
#[path = "legs_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "legs/integration_tests.rs"]
mod integration_tests;
