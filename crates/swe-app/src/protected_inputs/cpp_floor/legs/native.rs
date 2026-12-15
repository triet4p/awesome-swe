//! Native C++ legs: suppression predicate mapping and the
//! clang-format, compiler, and clang-tidy diagnostic legs.

use std::collections::BTreeSet;

use swe_adapter::cpp_compiler_diagnostics::CppCompilerEvaluation;
use swe_adapter::cpp_format::CppFormatEvaluation;
use swe_adapter::cpp_scope::CppScopeResolution;
use swe_adapter::cpp_tidy_diagnostics::CppTidyEvaluation;
use swe_check::cpp_suppression::{CppSuppressionBinding, check as check_cpp_suppression};
use swe_check::suppression::ChangedLineRange;
use swe_context::change_content::ChangeContentEntry;
use swe_model::{Finding, Run, RunStatus};

use super::{
    COMPILER_RULE, COMPILER_TOOL, ERROR, FORMAT_RULE, FORMAT_TOOL, FloorParts, SUPPRESSION_TOOL,
    TIDY_TOOL, failed_leg, finding, leg,
};
use crate::BindingInfo;

/// Source/header extensions the suppression predicate reads,
/// mirroring the scope module's C++ path classification.
fn is_cpp_path(path: &str) -> bool {
    let Some(base) = path.rsplit('/').next() else {
        return false;
    };
    let Some((stem, ext)) = base.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() {
        return false;
    }
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "c" | "cc"
            | "cpp"
            | "cxx"
            | "c++"
            | "i"
            | "ii"
            | "s"
            | "h"
            | "hh"
            | "hpp"
            | "hxx"
            | "h++"
            | "inl"
    )
}

/// Suppression outcome over supplied head files. One bad file
/// makes the leg incomplete without discarding findings
/// measured in the files that did check: a predicate error is
/// incompleteness, never a silent clean.
pub(super) fn suppression_parts(
    files: &[(String, Vec<u8>, Vec<ChangedLineRange>)],
    binding: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>) {
    let binding_ref = CppSuppressionBinding {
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
        match check_cpp_suppression(path, text, ranges, &binding_ref) {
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
        let why = format!("cpp suppression check incomplete: {}", errors.join("; "));
        let (run, _) = failed_leg(SUPPRESSION_TOOL, rules, requested, why.clone());
        (findings, run, Some(why))
    }
}

pub(super) fn suppression_leg(
    entries: &[ChangeContentEntry],
    binding: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>) {
    let files: Vec<(String, Vec<u8>, Vec<ChangedLineRange>)> = entries
        .iter()
        .filter(|entry| entry.is_regular() && is_cpp_path(&entry.path))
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

/// Native evaluation outcome shared by the format, compiler,
/// and tidy legs: a completed run carries its diagnostics
/// (drift and errors block; warnings stay advisory) with
/// targets credited only then; an incomplete run claims no
/// clean result but keeps the diagnostics already measured.
#[allow(clippy::too_many_arguments)]
fn native_run(
    tool: &str,
    rules: Vec<String>,
    requested: &[String],
    version: &str,
    complete: bool,
    checked: Vec<String>,
    kind: &str,
    reason: Option<&str>,
) -> (Run, Option<String>) {
    let status = if complete {
        RunStatus::Completed
    } else {
        RunStatus::Failed
    };
    let mut run = leg(tool, status, rules);
    run.requested = requested.to_vec();
    if complete {
        run.targets = checked;
    }
    run.version = Some(version.to_string());
    if complete {
        (run, None)
    } else {
        let why = format!(
            "{kind} incomplete: {}",
            reason.unwrap_or("run did not complete")
        );
        run.reason = Some(why.clone());
        (run, Some(why))
    }
}

fn same_native_diagnostic(left: &Finding, right: &Finding) -> bool {
    left.rule_id == right.rule_id
        && left.severity == right.severity
        && left.path == right.path
        && left.line == right.line
        && left.column == right.column
        && left.message == right.message
}

pub(super) fn push_native(
    parts: &mut FloorParts,
    found: Vec<Finding>,
    run: Run,
    why: Option<String>,
) {
    // The same diagnostic can be measured under several
    // configurations or units; keep one finding per span.
    for item in found {
        if !parts
            .findings
            .iter()
            .any(|seen| same_native_diagnostic(seen, &item))
        {
            parts.findings.push(item);
        }
    }
    parts.runs.push(run);
    parts.reasons.extend(why);
}

pub(super) fn format_parts(
    evaluation: &CppFormatEvaluation,
    version: &str,
    scope: &CppScopeResolution,
) -> (Vec<Finding>, Run, Option<String>) {
    let complete = evaluation.is_complete();
    let findings = evaluation
        .diagnostics
        .iter()
        .map(|diagnostic| {
            finding(
                FORMAT_RULE,
                ERROR,
                &diagnostic.path,
                diagnostic.line,
                diagnostic.column,
                "clang-format would reformat this file".to_string(),
            )
        })
        .collect();
    let rules = vec![FORMAT_RULE.to_string()];
    let (run, why) = native_run(
        FORMAT_TOOL,
        rules,
        &scope.requested,
        version,
        complete,
        evaluation.checked_paths.clone(),
        "cpp format",
        evaluation.reason.as_deref(),
    );
    (findings, run, why)
}

pub(super) fn compiler_parts(
    evaluation: &CppCompilerEvaluation,
    version: &str,
    scope: &CppScopeResolution,
) -> (Vec<Finding>, Run, Option<String>) {
    let complete = evaluation.is_complete();
    let mut rules: Vec<String> = Vec::new();
    let findings = evaluation
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let rule = diagnostic
                .code
                .clone()
                .unwrap_or_else(|| COMPILER_RULE.to_string());
            if let Some(code) = &diagnostic.code
                && !rules.contains(code)
            {
                rules.push(code.clone());
            }
            let severity = if matches!(diagnostic.severity.as_str(), "error" | "fatal error") {
                ERROR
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
    let checked = evaluation
        .checked_tus
        .iter()
        .map(|tu| tu.source.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (run, why) = native_run(
        COMPILER_TOOL,
        rules,
        &scope.requested,
        version,
        complete,
        checked,
        "cpp compiler",
        evaluation.reason.as_deref(),
    );
    (findings, run, why)
}

pub(super) fn tidy_parts(
    evaluation: &CppTidyEvaluation,
    version: &str,
    scope: &CppScopeResolution,
) -> (Vec<Finding>, Run, Option<String>) {
    let complete = evaluation.is_complete();
    let mut rules: Vec<String> = Vec::new();
    let findings = evaluation
        .diagnostics
        .iter()
        .map(|diagnostic| {
            if !rules.contains(&diagnostic.check) {
                rules.push(diagnostic.check.clone());
            }
            let severity = if diagnostic.severity == ERROR {
                ERROR
            } else {
                "advisory"
            };
            finding(
                &diagnostic.check,
                severity,
                &diagnostic.path,
                diagnostic.line,
                diagnostic.column,
                diagnostic.message.clone(),
            )
        })
        .collect();
    let checked = evaluation
        .checked_tus
        .iter()
        .map(|tu| tu.source.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (run, why) = native_run(
        TIDY_TOOL,
        rules,
        &scope.requested,
        version,
        complete,
        checked,
        "cpp tidy",
        evaluation.reason.as_deref(),
    );
    (findings, run, why)
}
