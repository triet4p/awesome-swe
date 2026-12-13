//! Java floor parts merged into the protected-inputs verdict.
//!
//! Declaration, pin, workflow text, and catalog bindings are
//! bound from the base tree only (see `swe_policy::java_floor`);
//! a head-side policy, pin, workflow, or catalog change can
//! neither enable the floor nor relax a binding. Legs run over
//! the head snapshot and merge into the one protected report,
//! so one verdict derivation decides `2 > 1 > 0` and measured
//! blockers survive an incomplete leg. The workflow is matched
//! as data (declared job/step identity only); its shell is
//! never executed — measured stage evidence comes from a direct
//! Surefire collection run under the probed toolchain.
//!
//! Catalog bindings are resolved per language: the Java legs
//! reuse the existing rule records (`DEP-001`, `TST-006`,
//! `SUP-001`, `CFG-002`) as the `(<rule_id>, java)` binding of
//! each axis, taking id, severity, and version from the record
//! at the base. No record or fixture is altered for this.
//!
//! Multi-module stages run per affected module. A per-module
//! `-f` collection cannot resolve a sibling reactor artifact
//! that was never installed, so when the declared project is a
//! multi-module reactor the affected projects are first
//! installed (tests skipped) into the probed local repository
//! from the aggregator; a failed install leaves every module
//! run incomplete rather than credited.

use std::path::Path;
use std::time::Duration;

use swe_adapter::java_graph::{
    JavaGraphEvaluation, JavaGraphStatus, JavaGraphTopology, JavaSliceDecl, evaluate_graphs,
    extract_graph,
};
use swe_adapter::java_scope::{JavaScopeResolution, load_project_model, resolve_project_scope};
use swe_adapter::java_test::{
    JavaTestRequest, JavaTestRun, run_reactor_install, run_surefire_collection,
};
use swe_adapter::java_toolchain::{
    JavaProbeStatus, JavaToolchain, JavaToolchainError, JavaToolchainPin, parse_java_pin_lock,
};
use swe_check::import_cycles::ImportCycleBinding;
use swe_check::java_suppression::{JavaSuppressionBinding, check as check_java_suppression};
use swe_check::suppression::ChangedLineRange;
use swe_context::change_content::{self, ChangeContentEntry};
use swe_context::git::Changeset;
use swe_context::scope_diff::ScopeDiff;
use swe_model::{Finding, Report, Run, RunStatus};
use swe_policy::java_floor::{JavaFloor, evaluate_mapping, parse_policy};

mod head_tree;
mod mapping;

use crate::BindingInfo;
use crate::base_bindings::{read_regular_text, read_regular_text_optional};
use crate::rust_floor::load_language_binding;
use crate::scope::snapshot_scratch_dir;
use crate::tree_materialize::materialize_tree_at_oid;
use mapping::{mapping_parts, reactor_selector};

const PIN_TOOL: &str = "cfg-002:java-toolchain";
const BINDING_TOOL: &str = "java-floor:binding";
const CYCLE_TOOL: &str = "dep-001:java-import-cycles";
const SUPPRESSION_TOOL: &str = "sup-001:java-suppression";
const INSTALL_TOOL: &str = "maven-install";
const COLLECTION_TOOL: &str = "maven-surefire";
const COLLECTION_TIMEOUT: Duration = Duration::from_secs(120);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);

/// Catalog bindings for the Java axes, resolved at the base:
/// one existing rule record per axis under the `java` language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JavaBindings {
    pub(crate) cycle: BindingInfo,
    pub(crate) stage: BindingInfo,
    pub(crate) suppression: BindingInfo,
    pub(crate) pin: BindingInfo,
}

/// Declaration, toolchain pin, workflow text, and catalog
/// bindings resolved from the base tree.
#[derive(Debug, Clone)]
pub(crate) struct PreparedFloor {
    pub floor: JavaFloor,
    pub pin: JavaToolchainPin,
    pub workflow: Option<String>,
    pub bindings: JavaBindings,
}

/// Outcome of loading the Java floor gate at the base.
#[derive(Debug, Clone)]
pub(crate) enum FloorGate {
    /// No `[java_floor]` declaration at the base: unchanged check.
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

fn load_bindings(dir: &Path, base_oid: &str) -> Result<JavaBindings, String> {
    // The `(rule_id, language)` resolver for this floor: each
    // axis takes its existing catalog record at the base. Only
    // id, severity, and version are bound here.
    let one = |path: &str, id: &str| load_language_binding(dir, base_oid, path, id);
    Ok(JavaBindings {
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
    let policy =
        match read_regular_text_optional(dir, base_oid, swe_policy::java_floor::POLICY_PATH) {
            Ok(text) => text,
            Err(err) => return failed("Java floor declaration", err.to_string()),
        };
    let Some(text) = policy else {
        return FloorGate::Disabled;
    };
    let floor = match parse_policy(&text) {
        Ok(Some(floor)) => floor,
        Ok(None) => return FloorGate::Disabled,
        Err(err) => return failed("Java floor declaration", err.to_string()),
    };
    let pin_text = match read_regular_text(dir, base_oid, &floor.pin_lock) {
        Ok(text) => text,
        Err(err) => return failed("Java toolchain pin", err.to_string()),
    };
    let pin = match parse_java_pin_lock(&pin_text) {
        Ok(pin) => pin,
        Err(err) => return failed("Java toolchain pin", err.to_string()),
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
        Err(err) => failed("Java floor catalog bindings", err),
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

fn map_probe(status: JavaProbeStatus) -> RunStatus {
    match status {
        JavaProbeStatus::MissingTool => RunStatus::MissingTool,
        JavaProbeStatus::VersionMismatch => RunStatus::VersionMismatch,
        JavaProbeStatus::MissingComponent | JavaProbeStatus::Failed => RunStatus::Failed,
    }
}

/// Toolchain resolution failure: one `CFG-002` finding at the
/// pin path plus a failed required run, so the verdict is
/// incomplete (2) while other measured findings stay recorded.
/// Missing-tool and version-mismatch keep their distinct run
/// statuses; only the binding failure is shared.
fn pin_failure_parts(
    err: &JavaToolchainError,
    pin: &BindingInfo,
    pin_lock_path: &str,
) -> (Finding, Run, String) {
    let reason = format!(
        "java toolchain pin incomplete ({}): {}",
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

fn topology(floor: &JavaFloor) -> JavaGraphTopology {
    JavaGraphTopology {
        source_roots: floor.graph.source_roots.clone(),
        slices: floor
            .graph
            .slices
            .iter()
            .map(|slice| JavaSliceDecl {
                name: slice.name.clone(),
                packages: slice.packages.clone(),
            })
            .collect(),
    }
}

/// Graph outcome: a completed evaluation maps its cycle findings
/// with spans kept; an incomplete one claims no findings and
/// fails the required run, never a silently clean graph.
fn cycle_parts(
    evaluation: &JavaGraphEvaluation,
    binding: &BindingInfo,
    covered: &[String],
) -> (Vec<Finding>, Run, Option<String>) {
    let rules = vec![binding.rule_id.clone()];
    if evaluation.status == JavaGraphStatus::Complete {
        let findings = evaluation
            .findings
            .iter()
            .map(|cycle| {
                finding(
                    &cycle.rule_id,
                    &cycle.severity,
                    &cycle.path,
                    cycle.line,
                    cycle.column,
                    cycle.message.clone(),
                )
            })
            .collect();
        let mut run = leg(CYCLE_TOOL, RunStatus::Completed, rules);
        run.requested = covered.to_vec();
        run.targets = covered.to_vec();
        (findings, run, None)
    } else {
        let why = format!(
            "java import graph incomplete: {}",
            evaluation
                .reason
                .as_deref()
                .unwrap_or("run did not complete")
        );
        let (run, _) = failed_leg(CYCLE_TOOL, rules, covered.to_vec(), why.clone());
        (Vec::new(), run, Some(why))
    }
}

/// Import-cycle leg over both resolved commits. The base tree
/// is materialized into scratch beside the head snapshot and
/// removed afterwards; extraction failures on either side are
/// incomplete, never a clean graph.
fn cycle_leg(
    cwd: &Path,
    base_oid: &str,
    head_root: &Path,
    floor: &JavaFloor,
    binding: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>) {
    let covered_roots: Vec<String> = floor.graph.source_roots.clone();
    let fail = |detail: String| {
        let (run, why) = failed_leg(
            CYCLE_TOOL,
            vec![binding.rule_id.clone()],
            covered_roots.clone(),
            detail,
        );
        (Vec::new(), run, Some(why))
    };
    let base_scratch = snapshot_scratch_dir(head_root, "java-base");
    if let Err(message) = materialize_tree_at_oid(cwd, base_oid, &base_scratch) {
        return fail(format!(
            "base graph incomplete: cannot materialize the base tree: {message}"
        ));
    }
    let topology = topology(floor);
    let base = extract_graph(&base_scratch, &topology);
    let head = extract_graph(head_root, &topology);
    let _ = std::fs::remove_dir_all(&base_scratch);
    let base = match base {
        Ok(graph) => graph,
        Err(err) => return fail(format!("base graph incomplete: {err}")),
    };
    let head = match head {
        Ok(graph) => graph,
        Err(err) => return fail(format!("head graph incomplete: {err}")),
    };
    let mut covered: Vec<String> = head.edges.iter().map(|edge| edge.path.clone()).collect();
    covered.sort();
    covered.dedup();
    let span_binding = ImportCycleBinding {
        rule_id: &binding.rule_id,
        severity: &binding.severity,
    };
    let evaluation = evaluate_graphs(&base, &head, &span_binding);
    cycle_parts(&evaluation, binding, &covered)
}

/// Suppression outcome over supplied head files. One bad file
/// makes the leg incomplete without discarding findings
/// measured in the files that did check: a predicate error is
/// incompleteness, never a silent clean.
fn suppression_parts(
    files: &[(String, Vec<u8>, Vec<ChangedLineRange>)],
    binding: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>) {
    let binding_ref = JavaSuppressionBinding {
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
        match check_java_suppression(path, text, ranges, &binding_ref) {
            Ok(found) => {
                checked.push(path.clone());
                findings.extend(found.into_iter().map(|found| Finding {
                    rule_id: found.rule_id,
                    severity: found.severity,
                    path: found.path,
                    line: found.line,
                    column: found.column,
                    message: found.message,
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
        let why = format!("java suppression check incomplete: {}", errors.join("; "));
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
        .filter(|entry| entry.is_regular() && entry.path.ends_with(".java"))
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

fn display_module(module: &str) -> &str {
    if module.is_empty() { "." } else { module }
}

/// One module's collection outcome. A completed run that
/// executed zero tests (none reported, or every reported test
/// skipped) is a measured empty stage; a completed run whose
/// tests failed is a measured stage blocker. A failed run is
/// incompleteness, never a zero.
fn module_outcome(
    run: &JavaTestRun,
    floor: &JavaFloor,
    stage: &BindingInfo,
) -> (Vec<Finding>, bool) {
    if !run.is_completed() {
        return (Vec::new(), false);
    }
    let total = run.total_tests.unwrap_or(0);
    let skipped = run.skipped.unwrap_or(0);
    let executed = total.saturating_sub(skipped);
    let failures = run.failures.unwrap_or(0);
    let errors = run.errors.unwrap_or(0);
    let mut findings = Vec::new();
    if executed == 0 {
        let detail = if total == 0 {
            "collected zero tests".to_string()
        } else {
            format!("collected zero executed tests ({skipped} skipped)")
        };
        findings.push(finding(
            &stage.rule_id,
            &stage.severity,
            &floor.workflow,
            1,
            1,
            format!(
                "declared stage {:?} in module '{}' {detail}",
                floor.stage.id,
                display_module(&run.module)
            ),
        ));
    } else if failures + errors > 0 {
        findings.push(finding(
            &stage.rule_id,
            &stage.severity,
            &floor.workflow,
            1,
            1,
            format!(
                "declared stage {:?} in module '{}' ran failing tests \
                 (failures={failures}, errors={errors})",
                floor.stage.id,
                display_module(&run.module)
            ),
        ));
    }
    (findings, true)
}

/// Aggregate per-module collection runs into the one stage run:
/// completed only when every affected module completed, with
/// targets credited per completed unit while the requested
/// scope keeps stating the full ask.
fn collection_parts(
    runs: &[JavaTestRun],
    resolution: &JavaScopeResolution,
    floor: &JavaFloor,
    stage: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>, bool) {
    let mut findings = Vec::new();
    let mut completed_modules: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for run in runs {
        let (found, completed) = module_outcome(run, floor, stage);
        findings.extend(found);
        if completed {
            completed_modules.push(run.module.clone());
        } else {
            failures.push(format!(
                "module '{}': {}",
                display_module(&run.module),
                run.reason.as_deref().unwrap_or("run did not complete")
            ));
        }
    }
    let all_completed = failures.is_empty();
    let completed_refs: Vec<&str> = completed_modules.iter().map(String::as_str).collect();
    let mut mapped = leg(
        COLLECTION_TOOL,
        if all_completed {
            RunStatus::Completed
        } else {
            RunStatus::Failed
        },
        vec![stage.rule_id.clone()],
    );
    mapped.requested = resolution.requested.clone();
    mapped.targets = resolution.covered_tokens(&completed_refs);
    mapped.version = runs.first().and_then(|run| run.version.clone());
    if runs.len() == 1 {
        mapped.native_exit = runs.first().and_then(|run| run.native_exit);
    }
    let reason = if all_completed {
        None
    } else {
        let why = format!("java test collection incomplete: {}", failures.join("; "));
        mapped.reason = Some(why.clone());
        Some(why)
    };
    (findings, mapped, reason, all_completed)
}

/// Inputs of one Java floor evaluation, grouped so the caller
/// site stays one binding.
pub(crate) struct JavaFloorContext<'a> {
    cwd: &'a Path,
    base_oid: &'a str,
    changeset: &'a Changeset,
    diff: &'a ScopeDiff,
}

/// Group the protected-check inputs for [`apply_java_floor`].
pub(crate) fn context<'a>(
    cwd: &'a Path,
    base_oid: &'a str,
    changeset: &'a Changeset,
    diff: &'a ScopeDiff,
) -> JavaFloorContext<'a> {
    JavaFloorContext {
        cwd,
        base_oid,
        changeset,
        diff,
    }
}

/// Run every floor leg once over the prepared binding. This is
/// the only path that spawns native Java tools, and it is
/// reached only from the protected-inputs check.
pub(crate) fn run_prepared(ctx: &JavaFloorContext<'_>, prepared: &PreparedFloor) -> FloorParts {
    let floor = &prepared.floor;
    let bindings = &prepared.bindings;
    let (head_root, head_scratch) = head_tree::materialized_head(ctx.cwd, ctx.changeset);
    let head_root = head_root.as_path();
    let mut findings: Vec<Finding> = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();

    let (found, run, why) = cycle_leg(ctx.cwd, ctx.base_oid, head_root, floor, &bindings.cycle);
    findings.extend(found);
    runs.push(run);
    reasons.extend(why);

    match change_content::collect(ctx.cwd, ctx.diff) {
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
                format!("java suppression check incomplete: {err}"),
            );
            runs.push(run);
            reasons.push(why);
        }
    }

    let changed_paths: Vec<String> = ctx.diff.paths().map(str::to_string).collect();
    let model = load_project_model(head_root, &floor.project);
    let resolution = match &model {
        Ok(loaded) => loaded.resolve(&changed_paths, &floor.profiles),
        Err(_) => resolve_project_scope(head_root, &floor.project, &changed_paths, &floor.profiles),
    };

    let mut collection_runs: Vec<JavaTestRun> = Vec::new();
    let mut collection_completed = false;
    match JavaToolchain::resolve(&prepared.pin) {
        Err(err) => {
            let (found, run, why) = pin_failure_parts(&err, &bindings.pin, &floor.pin_lock);
            findings.push(found);
            runs.push(run);
            reasons.push(why);
            let detail = format!(
                "java collection incomplete ({}): {}",
                err.status.as_str(),
                err.reason
            );
            let (run, why) = failed_leg(
                COLLECTION_TOOL,
                vec![bindings.stage.rule_id.clone()],
                resolution.requested.clone(),
                detail,
            );
            runs.push(run);
            reasons.push(why);
        }
        Ok(toolchain) => {
            let mut pin_run = leg(
                PIN_TOOL,
                RunStatus::Completed,
                vec![bindings.pin.rule_id.clone()],
            );
            pin_run.version = Some(toolchain.jdk_version().to_string());
            runs.push(pin_run);

            if !resolution.is_completed() {
                let detail = format!(
                    "java test collection incomplete: {}",
                    resolution
                        .reason
                        .as_deref()
                        .unwrap_or("scope resolution did not complete")
                );
                let (run, why) = failed_leg(
                    COLLECTION_TOOL,
                    vec![bindings.stage.rule_id.clone()],
                    resolution.requested.clone(),
                    detail,
                );
                runs.push(run);
                reasons.push(why);
            } else {
                let install_failed = install_upstream(
                    &toolchain,
                    &model,
                    &resolution,
                    floor,
                    head_root,
                    &mut runs,
                    &mut reasons,
                );
                if !install_failed {
                    for module in &resolution.affected_modules {
                        let request = JavaTestRequest {
                            stage_id: floor.stage.id.clone(),
                            job: floor.job.clone(),
                            step: floor.step.clone(),
                            module: module.clone(),
                            selection: None,
                            profiles: floor.profiles.clone(),
                        };
                        collection_runs.push(run_surefire_collection(
                            &toolchain,
                            head_root,
                            &request,
                            COLLECTION_TIMEOUT,
                        ));
                    }
                }
                let (found, run, why, completed) = if install_failed {
                    let detail =
                        "java test collection incomplete: reactor install did not complete"
                            .to_string();
                    let (run, why) = failed_leg(
                        COLLECTION_TOOL,
                        vec![bindings.stage.rule_id.clone()],
                        resolution.requested.clone(),
                        detail,
                    );
                    (Vec::new(), run, Some(why), false)
                } else {
                    collection_parts(&collection_runs, &resolution, floor, &bindings.stage)
                };
                findings.extend(found);
                runs.push(run);
                reasons.extend(why);
                collection_completed = completed;
            }
        }
    }

    let outcome = evaluate_mapping(floor, prepared.workflow.as_deref());
    let (found, why) = mapping_parts(&outcome, floor, &bindings.stage, collection_completed);
    findings.extend(found);
    reasons.extend(why);

    if let Some(scratch) = &head_scratch {
        let _ = std::fs::remove_dir_all(scratch);
    }
    FloorParts {
        findings,
        runs,
        reason: (!reasons.is_empty()).then(|| reasons.join("; ")),
    }
}

/// Install the affected reactor projects when the declared
/// project has more than one included module; a single-module
/// project needs no sibling resolution step. Returns whether
/// the install failed, after recording its run.
fn install_upstream(
    toolchain: &JavaToolchain,
    model: &Result<swe_adapter::java_scope::JavaProjectModel, String>,
    resolution: &JavaScopeResolution,
    floor: &JavaFloor,
    head_root: &Path,
    runs: &mut Vec<Run>,
    reasons: &mut Vec<String>,
) -> bool {
    let Ok(model) = model else {
        return false;
    };
    let profile_refs: Vec<&str> = floor.profiles.iter().map(String::as_str).collect();
    if model.included_modules(&profile_refs).len() <= 1 {
        return false;
    }
    let selectors: Vec<String> = resolution
        .affected_modules
        .iter()
        .filter_map(|module| reactor_selector(&floor.project, module))
        .collect();
    if selectors.is_empty() {
        return false;
    }
    let install = run_reactor_install(
        toolchain,
        head_root,
        &floor.project,
        &selectors,
        &floor.profiles,
        INSTALL_TIMEOUT,
    );
    let mut mapped = leg(
        INSTALL_TOOL,
        if install.is_completed() {
            RunStatus::Completed
        } else {
            RunStatus::Failed
        },
        Vec::new(),
    );
    mapped.requested = resolution.requested.clone();
    mapped.version = install.version.clone();
    mapped.native_exit = install.native_exit;
    if !install.is_completed() {
        let why = format!(
            "java reactor install incomplete ({}): {}",
            install.status.as_str(),
            install.reason.as_deref().unwrap_or("run did not complete")
        );
        mapped.reason = Some(why.clone());
        runs.push(mapped);
        reasons.push(why);
        return true;
    }
    runs.push(mapped);
    false
}

/// Merge the gated Java floor parts into one protected report.
pub(crate) fn apply_java_floor(
    report: Report,
    gate: &FloorGate,
    ctx: &JavaFloorContext<'_>,
) -> Report {
    let parts = match gate {
        FloorGate::Disabled => return report,
        FloorGate::Failed(reason) => binding_failure_parts(reason),
        FloorGate::Bound(prepared) => run_prepared(ctx, prepared),
    };
    let reasons: Vec<String> = parts.reason.iter().cloned().collect();
    report.merge_parts(parts.findings, parts.runs, &reasons)
}

#[cfg(test)]
mod tests;
