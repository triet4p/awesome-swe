//! Native format and compile legs of the protected Java check.
//!
//! Targets are the changed `.java` files under the base-declared
//! graph source roots, read from the head tree materialized from
//! git. Runs use the toolchain resolved from the base pin lock:
//! a check-only formatter, plain `javac`, and the pinned Error
//! Prone plugin. The workflow is never executed and the raw
//! native exit is never the whole verdict.
//!
//! Findings keep the native code as their rule id, with the
//! path, line, column, and message the tool reported. A
//! completed run with drift or error diagnostics is a blocking
//! finding; an incomplete run is an incomplete required run
//! that claims no clean result. Native outcomes never stand in
//! for the graph, stage, or suppression legs: those keep their
//! own evidence and their own bindings.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_adapter::java_native::{
    JavaCompileRun, JavaFormatRun, JavaNativeRunStatus, run_error_prone, run_format_check,
    run_javac,
};
use swe_adapter::java_toolchain::JavaToolchain;
use swe_context::change_content::ChangeContentEntry;
use swe_model::{Finding, Run, RunStatus};
use swe_policy::java_floor::JavaFloor;

use super::{FloorParts, finding, leg};

const FORMAT_TOOL: &str = "java-format";
const FORMAT_RULE: &str = "google-java-format";
/// A diagnostic without a native check name is a plain compiler
/// error, whichever compiler configuration observed it.
const JAVAC_RULE: &str = "javac";

static CLASS_COUNTER: AtomicU64 = AtomicU64::new(0);

fn map_status(status: JavaNativeRunStatus) -> RunStatus {
    match status {
        JavaNativeRunStatus::Completed => RunStatus::Completed,
        JavaNativeRunStatus::MissingTool => RunStatus::MissingTool,
        JavaNativeRunStatus::MissingComponent | JavaNativeRunStatus::Failed => RunStatus::Failed,
    }
}

/// Two runs can observe the same plain compiler error (Error
/// Prone is a `javac` run). Keep one finding per native
/// diagnostic, then record both runs as evidence.
fn same_diagnostic(left: &Finding, right: &Finding) -> bool {
    left.rule_id == right.rule_id
        && left.path == right.path
        && (left.line, left.column) == (right.line, right.column)
        && left.message == right.message
}

fn push(parts: &mut FloorParts, found: Vec<Finding>, run: Run, why: Option<String>) {
    for item in found {
        if !parts
            .findings
            .iter()
            .any(|seen| same_diagnostic(seen, &item))
        {
            parts.findings.push(item);
        }
    }
    parts.runs.push(run);
    if let Some(why) = why {
        parts.reason = Some(match parts.reason.take() {
            Some(previous) => format!("{previous}; {why}"),
            None => why,
        });
    }
}

fn incomplete(status: RunStatus, kind: &str, reason: Option<&str>) -> Option<String> {
    if status == RunStatus::Completed {
        return None;
    }
    let label = match status {
        RunStatus::MissingTool => "missing_tool",
        RunStatus::VersionMismatch => "version_mismatch",
        RunStatus::Failed => "failed",
        RunStatus::Completed => unreachable!(),
    };
    Some(format!(
        "java {kind} incomplete ({label}): {}",
        reason.unwrap_or("run did not complete")
    ))
}

/// Map one formatter check-only run. Drift is a finding at the
/// reported path with `native_exit = 1`; an uncompleted run
/// reports nothing clean.
pub(crate) fn format_parts(run: &JavaFormatRun) -> (Vec<Finding>, Run, Option<String>) {
    let findings = if run.needs_format() {
        run.reformatted
            .iter()
            .map(|path| {
                finding(
                    FORMAT_RULE,
                    "error",
                    path,
                    1,
                    1,
                    "google-java-format would reformat this file".to_string(),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let status = map_status(run.status);
    let why = incomplete(status, "format", run.reason.as_deref());
    let mut mapped = leg(FORMAT_TOOL, status, vec![FORMAT_RULE.to_string()]);
    mapped.requested = run.targets.clone();
    if run.is_completed() {
        mapped.targets = run.targets.clone();
    }
    mapped.version = run.version.clone();
    mapped.native_exit = if run.is_completed() {
        run.native_exit
    } else {
        None
    };
    mapped.reason = why.clone();
    (findings, mapped, why)
}

/// Map one `javac` or Error Prone run. Native codes become rule
/// ids; diagnostics without a code carry the run mode. Warnings
/// and notes stay as advisory evidence, never blocking findings.
pub(crate) fn compile_parts(run: &JavaCompileRun) -> (Vec<Finding>, Run, Option<String>) {
    let mode = run.mode.as_str();
    let findings = run
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let rule = diagnostic
                .code
                .clone()
                .unwrap_or_else(|| JAVAC_RULE.to_string());
            let severity = if diagnostic.severity == "error" {
                "error"
            } else {
                "advisory"
            };
            finding(
                &rule,
                severity,
                &diagnostic.path,
                diagnostic.line,
                diagnostic.column,
                diagnostic.message.clone(),
            )
        })
        .collect();
    let status = map_status(run.status);
    let why = incomplete(status, mode, run.reason.as_deref());
    let mut codes: Vec<String> = Vec::new();
    for code in run.diagnostics.iter().filter_map(|item| item.code.as_ref()) {
        if !codes.contains(code) {
            codes.push(code.clone());
        }
    }
    let mut mapped = leg(mode, status, codes);
    mapped.requested = run.targets.clone();
    if run.is_completed() {
        mapped.targets = run.targets.clone();
    }
    mapped.version = if mode == "error_prone" {
        run.error_prone_version
            .clone()
            .or_else(|| run.version.clone())
    } else {
        run.version.clone()
    };
    mapped.native_exit = if run.is_completed() {
        run.native_exit
    } else {
        None
    };
    mapped.reason = why.clone();
    (findings, mapped, why)
}

/// Changed regular `.java` files under the base-declared source
/// roots. An empty root means the whole repository; a root is a
/// directory prefix, so `src/main/java2` is not under
/// `src/main/java`. Order follows the change list and duplicates
/// collapse, keeping requested evidence deterministic.
pub(crate) fn selected_targets(floor: &JavaFloor, entries: &[ChangeContentEntry]) -> Vec<PathBuf> {
    let mut targets: Vec<PathBuf> = Vec::new();
    for entry in entries {
        if !entry.is_regular() || entry.head_mode.is_none() {
            continue;
        }
        let path = entry.path.as_str();
        if !path.ends_with(".java") || !under_roots(path, &floor.graph.source_roots) {
            continue;
        }
        let target = PathBuf::from(path);
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

fn under_roots(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| {
        let root = root.trim_end_matches('/');
        if root.is_empty() {
            !path.starts_with('/')
        } else {
            path.strip_prefix(root)
                .is_some_and(|rest| rest.starts_with('/'))
        }
    })
}

/// Compilation has no source-path argument, so every declared
/// Java source is passed to `javac`; compiling only the changed
/// files would report missing imports for their unchanged
/// dependencies. Formatting stays change-scoped.
fn compile_targets(head_root: &Path, floor: &JavaFloor, changed: &[PathBuf]) -> Vec<PathBuf> {
    let mut targets = changed.to_vec();
    for root in &floor.graph.source_roots {
        collect_java(
            &head_root.join(root.trim_end_matches('/')),
            head_root,
            &mut targets,
        );
    }
    targets.sort();
    targets.dedup();
    targets
}

fn collect_java(dir: &Path, head_root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(head_root) else {
            continue;
        };
        if relative.components().any(|part| part.as_os_str() == "..") {
            continue;
        }
        if path.is_dir() {
            collect_java(&path, head_root, out);
        } else if path.extension() == Some(OsStr::new("java")) {
            out.push(relative.to_path_buf());
        }
    }
}

/// Class files go beside the head scratch tree, never inside it.
fn class_dir(head_root: &Path) -> PathBuf {
    let parent = head_root.parent().unwrap_or_else(|| Path::new("."));
    let counter = CLASS_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|when| when.as_nanos())
        .unwrap_or(0);
    parent.join(format!(
        ".aw-swe-java-classes-{}-{counter}-{nanos}",
        std::process::id()
    ))
}

/// Run all three native legs once over the changed declared
/// sources. No Java changes means no native requirement is
/// created; the floor's other required runs still decide the
/// verdict.
pub(crate) fn run_legs(
    toolchain: &JavaToolchain,
    head_root: &Path,
    floor: &JavaFloor,
    entries: &[ChangeContentEntry],
) -> FloorParts {
    let targets = selected_targets(floor, entries);
    let mut parts = FloorParts::default();
    if targets.is_empty() {
        return parts;
    }
    let classes = class_dir(head_root);
    let sources = compile_targets(head_root, floor, &targets);
    let format = run_format_check(toolchain, head_root, &targets);
    let (found, run, why) = format_parts(&format);
    push(&mut parts, found, run, why);
    let javac = run_javac(toolchain, head_root, &sources, &classes.join("javac"));
    let (found, run, why) = compile_parts(&javac);
    push(&mut parts, found, run, why);
    let error_prone = run_error_prone(toolchain, head_root, &sources, &classes.join("error_prone"));
    let (found, run, why) = compile_parts(&error_prone);
    push(&mut parts, found, run, why);
    let _ = fs::remove_dir_all(&classes);
    parts
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
