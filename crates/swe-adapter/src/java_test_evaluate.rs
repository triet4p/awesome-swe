//! Deciding a Surefire collection run from its console
//! payload and fresh XML reports.
//!
//! Pure, so exit/payload/report agreement is testable without
//! spawning. Only agreeing evidence completes; every
//! disagreement, absence, or blocked stage fails with no
//! counters, never as a zero.

use std::collections::{BTreeMap, BTreeSet};

use crate::java_native::JavaNativeRunStatus;
use crate::java_test::{JavaTestClass, JavaTestRun, failed};
use crate::java_test_report::parse_surefire_report;

/// One `Tests run:` console line: the final module summary
/// (`class: None`) or a per-class line (`-- in <class>`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ConsoleSummary {
    tests: usize,
    failures: usize,
    errors: usize,
    skipped: usize,
    class: Option<String>,
}

/// Decide a run from one finished process and its fresh
/// reports. Pure, so exit/payload/report agreement is testable
/// without spawning. Only agreeing evidence completes; every
/// disagreement, absence, or blocked stage fails with no
/// counters, never as a zero.
pub(crate) fn evaluate_surefire_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    reports: &[(String, String, String)],
    mut run: JavaTestRun,
) -> JavaTestRun {
    run.native_exit = exit_code;
    let text = String::from_utf8_lossy(stdout).into_owned();
    let summaries = match parse_console_summaries(&text) {
        Ok(summaries) => summaries,
        Err(reason) => {
            failed(&mut run, reason);
            return run;
        }
    };
    let mut classes = Vec::new();
    let mut seen = BTreeSet::new();
    for (file_name, content, report_path) in reports {
        match parse_surefire_report(file_name, content) {
            Ok(parsed) => {
                if !seen.insert(parsed.name.clone()) {
                    failed(
                        &mut run,
                        format!(
                            "duplicate surefire suite '{}' in fresh reports",
                            parsed.name
                        ),
                    );
                    return run;
                }
                classes.push(JavaTestClass {
                    name: parsed.name,
                    report: report_path.clone(),
                    tests: parsed.tests,
                    failures: parsed.failures,
                    errors: parsed.errors,
                    skipped: parsed.skipped,
                });
            }
            Err(reason) => {
                failed(&mut run, reason);
                return run;
            }
        }
    }
    if text.contains("Tests are skipped.") {
        failed(
            &mut run,
            "surefire tests were skipped; a skipped stage is never a measured zero".to_string(),
        );
        return run;
    }
    let finals: Vec<&ConsoleSummary> = summaries
        .iter()
        .filter(|summary| summary.class.is_none())
        .collect();
    if finals.len() > 1 {
        failed(
            &mut run,
            format!(
                "surefire printed {} module summaries for one module; the count is ambiguous",
                finals.len()
            ),
        );
        return run;
    }
    if let Some(total) = finals.first() {
        return complete_from_summary(&mut run, exit_code, total, &summaries, classes);
    }
    if exit_code == Some(0)
        && text.contains("No tests to run.")
        && reports.is_empty()
        && summaries.is_empty()
    {
        run.status = JavaNativeRunStatus::Completed;
        run.total_tests = Some(0);
        run.failures = Some(0);
        run.errors = Some(0);
        run.skipped = Some(0);
        return run;
    }
    let detail = failure_detail(&text, stderr);
    if exit_code != Some(0) {
        failed(
            &mut run,
            format!(
                "surefire run ended with native exit {exit_code:?} and no agreeing \
                 summary; the stage was blocked or failed before a count: {detail}"
            ),
        );
    } else if text.contains("No tests to run.") {
        failed(
            &mut run,
            format!(
                "surefire reported no tests to run but fresh reports exist; \
                 the evidence disagrees: {detail}"
            ),
        );
    } else {
        failed(
            &mut run,
            format!(
                "no surefire summary or no-tests marker for the declared \
                 module/selection; absence of evidence is never a measured zero: {detail}"
            ),
        );
    }
    run
}

fn complete_from_summary(
    run: &mut JavaTestRun,
    exit_code: Option<i32>,
    total: &ConsoleSummary,
    summaries: &[ConsoleSummary],
    classes: Vec<JavaTestClass>,
) -> JavaTestRun {
    let sums = classes.iter().fold((0, 0, 0, 0), |acc, class| {
        (
            acc.0 + class.tests,
            acc.1 + class.failures,
            acc.2 + class.errors,
            acc.3 + class.skipped,
        )
    });
    if sums != (total.tests, total.failures, total.errors, total.skipped) {
        failed(
            run,
            format!(
                "console summary (tests={}, failures={}, errors={}, skipped={}) \
                 disagrees with fresh surefire reports (tests={}, failures={}, \
                 errors={}, skipped={}); missing or stale evidence never completes",
                total.tests,
                total.failures,
                total.errors,
                total.skipped,
                sums.0,
                sums.1,
                sums.2,
                sums.3
            ),
        );
        return run.clone();
    }
    if total.tests > 0 {
        let per_class: BTreeMap<&str, (usize, usize, usize, usize)> = summaries
            .iter()
            .filter_map(|summary| {
                summary.class.as_deref().map(|class| {
                    (
                        class,
                        (
                            summary.tests,
                            summary.failures,
                            summary.errors,
                            summary.skipped,
                        ),
                    )
                })
            })
            .collect();
        let reported: BTreeMap<&str, (usize, usize, usize, usize)> = classes
            .iter()
            .map(|class| {
                (
                    class.name.as_str(),
                    (class.tests, class.failures, class.errors, class.skipped),
                )
            })
            .collect();
        if per_class.len()
            != summaries
                .iter()
                .filter(|summary| summary.class.is_some())
                .count()
            || per_class != reported
        {
            failed(
                run,
                "per-class surefire lines disagree with the fresh reports".to_string(),
            );
            return run.clone();
        }
    } else if summaries.iter().any(|summary| summary.class.is_some()) {
        failed(
            run,
            "surefire printed per-class lines but a zero total; the evidence disagrees".to_string(),
        );
        return run.clone();
    }
    if exit_code != Some(0) && total.failures + total.errors == 0 {
        failed(
            run,
            format!(
                "surefire run ended with native exit {exit_code:?} without a \
                 recorded test failure or error; the stage did not complete cleanly"
            ),
        );
        return run.clone();
    }
    if exit_code.is_none() {
        failed(
            run,
            "surefire run ended without an exit code; no count is trusted".to_string(),
        );
        return run.clone();
    }
    run.status = JavaNativeRunStatus::Completed;
    run.classes = classes;
    run.total_tests = Some(total.tests);
    run.failures = Some(total.failures);
    run.errors = Some(total.errors);
    run.skipped = Some(total.skipped);
    run.clone()
}

/// Parse every `Tests run:` line. A line that carries the
/// marker but not four numeric counters is malformed evidence.
fn parse_console_summaries(text: &str) -> Result<Vec<ConsoleSummary>, String> {
    let mut summaries = Vec::new();
    for line in text.lines() {
        if !line.contains("Tests run:") {
            continue;
        }
        let parse = |label: &str| -> Option<usize> {
            let start = line.find(label)? + label.len();
            let rest = &line[start..];
            let token: String = rest
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if token.is_empty() {
                None
            } else {
                token.parse().ok()
            }
        };
        let (Some(tests), Some(failures), Some(errors), Some(skipped)) = (
            parse("Tests run:"),
            parse("Failures:"),
            parse("Errors:"),
            parse("Skipped:"),
        ) else {
            return Err(format!(
                "malformed surefire summary line: '{}'",
                line.trim()
            ));
        };
        let class = line
            .split(" -- in ")
            .nth(1)
            .map(|rest| {
                rest.split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
            .filter(|name| !name.is_empty());
        summaries.push(ConsoleSummary {
            tests,
            failures,
            errors,
            skipped,
            class,
        });
    }
    Ok(summaries)
}

fn failure_detail(stdout: &str, stderr: &[u8]) -> String {
    let stderr_text = String::from_utf8_lossy(stderr);
    let combined = format!("{stdout}\n{stderr_text}");
    let trimmed = combined.trim();
    let tail: String = trimmed
        .chars()
        .skip(trimmed.chars().count().saturating_sub(300))
        .collect();
    let collapsed = tail.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "no console output".to_string()
    } else {
        collapsed
    }
}
