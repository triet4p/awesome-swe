//! Broad-suppression predicate execution and its run evidence.
//!
//! The check runs the built-in predicate over every changed
//! Python file and stamps the outcome as its own run, so the
//! legibility axis is covered by this evidence alone — never
//! by a finding, its absence, or a companion native run.

use swe_check::suppression::{self, ChangedLineRange, SuppressionBinding};
use swe_context::git::ChangedPythonFile;
use swe_model::{Finding, Run, RunStatus};
use swe_registry::VERIFIER_SUPPRESSION;

use crate::BindingInfo;

/// Tool name stamped on the built-in suppression predicate run.
pub(crate) const SUPPRESSION_TOOL: &str = "sup-001:python-suppression";
/// Rule identifier bound to a broad-suppression diagnostic.
pub(crate) const SUPPRESSION_RULE_ID: &str = "SUP-001";

/// The run evidence for the legibility axis: the built-in
/// broad-suppression predicate over the changed Python files.
/// Completed only when every requested file was checked
/// without error; a finding (broad, named, or absent) never
/// substitutes for this run, and neither does the companion
/// Ruff run.
pub(crate) fn suppression_run(
    requested: Vec<String>,
    checked: Vec<String>,
    errors: &[String],
    rule_id: Option<&str>,
) -> Run {
    let (status, reason) = if errors.is_empty() {
        (RunStatus::Completed, None)
    } else {
        (RunStatus::Failed, Some(errors.join("; ")))
    };
    Run {
        tool: SUPPRESSION_TOOL.to_string(),
        required: true,
        status,
        rules: rule_id.map(str::to_string).into_iter().collect(),
        targets: checked,
        requested,
        unsupported: Vec::new(),
        version: None,
        native_exit: None,
        reason,
    }
}

/// Run the broad-suppression predicate over every changed
/// Python file and stamp its run: the findings it produced,
/// the run evidence (completed only when every file checked
/// without error), the per-file errors, and the fired count.
/// Without a binding the predicate does not run and the run
/// evidence records that failure instead of a pass.
pub(crate) fn run_suppression_predicate(
    files: &[ChangedPythonFile],
    sup_binding: &Option<BindingInfo>,
) -> (Vec<Finding>, Run, Vec<String>, u64) {
    let mut findings: Vec<Finding> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut checked: Vec<String> = Vec::new();
    let mut fired: u64 = 0;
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
                        checked.push(file.path.clone());
                        fired += found.len() as u64;
                        findings.extend(found.into_iter().map(|finding| Finding {
                            rule_id: finding.rule_id,
                            severity: finding.severity,
                            path: finding.path,
                            line: finding.line,
                            column: finding.column,
                            message: finding.message,
                        }));
                    }
                    Err(err) => errors.push(err.to_string()),
                }
            }
        }
        None => errors.push(format!(
            "no active catalog binding for {VERIFIER_SUPPRESSION} resolves; \
             suppression predicate did not run"
        )),
    }
    let requested = files.iter().map(|file| file.path.clone()).collect();
    let run = suppression_run(
        requested,
        checked,
        &errors,
        sup_binding.as_ref().map(|info| info.rule_id.as_str()),
    );
    (findings, run, errors, fired)
}
