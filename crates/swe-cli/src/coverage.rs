//! `doctor --coverage` surface: evaluate coverage over one
//! base/head pair through the same protected check the
//! `check --protected-inputs` command runs, and print the rows
//! one per declared language and floor axis.

use std::process::ExitCode;

use swe_app::coverage::{CoverageReport, CoverageStatus};

/// Run coverage evaluation for `base`..`head` and print it.
pub(crate) fn run(base: &str, head: &str, json: bool) -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(err) => {
            eprintln!("error: cannot determine current directory: {err}");
            return ExitCode::from(2);
        }
    };
    let report = swe_app::coverage::run_coverage(&cwd, base, head);
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(output) => println!("{output}"),
            Err(err) => {
                eprintln!("error: failed to format coverage output as JSON: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", coverage_text(&report));
    }
    ExitCode::from(u8::try_from(report.exit_code).unwrap_or(2))
}

fn coverage_text(report: &CoverageReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "coverage: {}..{}\n",
        report.base.as_deref().unwrap_or("?"),
        report.head.as_deref().unwrap_or("?")
    ));
    for row in &report.rows {
        let status = match row.status {
            CoverageStatus::Covered => "covered",
            CoverageStatus::Gap => "gap",
        };
        out.push_str(&format!(
            "  {} {} {} ({}): requested={} covered={}\n",
            status,
            row.language.as_str(),
            row.rule_id,
            row.verifier,
            row.requested.join(","),
            row.covered.join(",")
        ));
        for gap in &row.gaps {
            out.push_str(&format!("    gap: {gap}\n"));
        }
    }
    if report.diagnostics.is_empty() {
        out.push_str("diagnostics: none\n");
    } else {
        out.push_str("diagnostics:\n");
        for diagnostic in &report.diagnostics {
            let severity = format!("{:?}", diagnostic.severity).to_lowercase();
            out.push_str(&format!("  {severity} {}", diagnostic.code));
            if let Some(rule_id) = &diagnostic.rule_id {
                out.push_str(&format!(" {rule_id}"));
            }
            if let Some(path) = &diagnostic.path {
                out.push_str(&format!(" {path}"));
            }
            out.push_str(&format!(": {}\n", diagnostic.message));
        }
    }
    out
}
