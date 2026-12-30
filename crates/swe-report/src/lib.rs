//! Formatting of check reports: JSON for machines, plain text for
//! people, and generated Markdown for the active rule catalog.
//!
//! Formatting only. The verdict, findings, and runs are taken from
//! the [`Report`] exactly as recorded; nothing is re-derived,
//! dropped, or invented here. A report with no runs formats as a
//! report with no runs, never as a completed one. Catalog
//! rendering takes caller-mapped [`rules_markdown::RuleDocView`]s
//! and no counter snapshot, so absent counters stay absent.

pub mod plan;
pub mod preview;
pub mod rules_markdown;

use swe_model::{Report, RunStatus, Verdict};

pub use rules_markdown::{RuleDocView, render_rules_markdown};

/// Serialize a report as one JSON object.
pub fn to_json(report: &Report) -> Result<String, String> {
    report.to_json_string().map_err(|err| err.to_string())
}

/// Render a report as a human-readable summary of the same verdict,
/// findings, and runs.
pub fn to_text(report: &Report) -> String {
    let verdict = report.verdict();
    let mut out = format!(
        "verdict: {} (exit {})\n",
        verdict_label(verdict),
        verdict.code()
    );
    if let Some(base) = report.base() {
        out.push_str(&format!("base: {base}\n"));
    }
    if let Some(head) = report.head() {
        out.push_str(&format!("head: {head}\n"));
    }
    if let Some(reason) = report.reason() {
        out.push_str(&format!("reason: {reason}\n"));
    }

    if report.findings().is_empty() {
        out.push_str("findings: none\n");
    } else {
        out.push_str("findings:\n");
        for finding in report.findings() {
            out.push_str(&format!(
                "  {}:{}:{}: {} {}: {}\n",
                finding.path,
                finding.line,
                finding.column,
                finding.severity,
                finding.rule_id,
                finding.message
            ));
        }
    }

    if report.runs().is_empty() {
        out.push_str("runs: none\n");
    } else {
        out.push_str("runs:\n");
        for run in report.runs() {
            out.push_str(&format!(
                "  {}: status={} required={} rules={} targets={}",
                run.tool,
                run_status_label(run.status),
                run.required,
                run.rules.join(","),
                run.targets.join(",")
            ));
            if !run.requested.is_empty() {
                out.push_str(&format!(" requested={}", run.requested.join(",")));
            }
            if !run.unsupported.is_empty() {
                out.push_str(&format!(" unsupported={}", run.unsupported.join(",")));
            }
            if let Some(version) = &run.version {
                out.push_str(&format!(" version={version}"));
            }
            if let Some(native_exit) = run.native_exit {
                out.push_str(&format!(" native_exit={native_exit}"));
            }
            if let Some(reason) = &run.reason {
                out.push_str(&format!(" reason={reason}"));
            }
            out.push('\n');
        }
    }
    out
}

fn verdict_label(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Pass => "pass",
        Verdict::Blocked => "blocked",
        Verdict::Incomplete => "incomplete",
    }
}

fn run_status_label(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Completed => "completed",
        RunStatus::MissingTool => "missing_tool",
        RunStatus::VersionMismatch => "version_mismatch",
        RunStatus::Failed => "failed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swe_model::{Finding, Run};

    fn completed_run() -> Run {
        Run {
            tool: "ruff".to_string(),
            required: true,
            status: RunStatus::Completed,
            rules: vec!["F401".to_string(), "RUF100".to_string()],
            targets: vec!["sample.py".to_string()],
            requested: Vec::new(),
            unsupported: Vec::new(),
            version: Some("0.11.13".to_string()),
            native_exit: Some(0),
            reason: None,
        }
    }

    #[test]
    fn incomplete_report_without_runs_never_formats_as_completed() {
        let report = Report::new(
            None,
            None,
            Vec::new(),
            Vec::new(),
            Some("invalid ref: nope".to_string()),
        );

        let text = to_text(&report);
        assert!(text.contains("verdict: incomplete (exit 2)"), "{text}");
        assert!(text.contains("reason: invalid ref: nope"), "{text}");
        assert!(text.contains("runs: none"), "{text}");
        assert!(!text.contains("completed"), "{text}");

        let json = to_json(&report).expect("report serializes");
        assert!(json.contains("\"verdict\": 2"), "{json}");
        assert!(json.contains("\"runs\": []"), "{json}");
        assert!(json.contains("invalid ref: nope"), "{json}");
        assert!(!json.contains("completed"), "{json}");
    }

    #[test]
    fn text_renders_findings_and_run_details_verbatim() {
        let finding = Finding {
            rule_id: "SUP-001".to_string(),
            severity: "error".to_string(),
            path: "sample.py".to_string(),
            line: 1,
            column: 11,
            message: "bare suppression".to_string(),
        };
        let report = Report::new(
            Some("base-oid".to_string()),
            Some("head-oid".to_string()),
            vec![finding],
            vec![completed_run()],
            None,
        );

        let text = to_text(&report);
        assert!(text.contains("verdict: blocked (exit 1)"), "{text}");
        assert!(text.contains("base: base-oid"), "{text}");
        assert!(text.contains("head: head-oid"), "{text}");
        assert!(
            text.contains("sample.py:1:11: error SUP-001: bare suppression"),
            "{text}"
        );
        assert!(text.contains("status=completed"), "{text}");
        assert!(text.contains("rules=F401,RUF100"), "{text}");
        assert!(text.contains("targets=sample.py"), "{text}");
        assert!(text.contains("version=0.11.13"), "{text}");
        assert!(text.contains("native_exit=0"), "{text}");
    }
}
