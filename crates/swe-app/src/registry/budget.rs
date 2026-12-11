//! File-budget replay for doctor: commit the budget fixtures as
//! real commits and run each side through the same check
//! orchestration as production. Fixture trees carry `budget.lines`
//! (a decimal line count) instead of the oversize file itself;
//! replay materializes exactly that many `budget row` lines into
//! `oversize.txt` and drops `budget.lines` before committing, and
//! the budget file is never committed into a scratch repository.
//! Red is proved only by the exact oracle shape — verdict pass
//! with the single advisory budget finding naming both sides'
//! counts, the optional budget run completed, the required Ruff
//! run completed clean, and the fired budget counter row. Green
//! is proved only by a clean pass with a completed, non-firing
//! budget evaluation. A Ruff run that cannot execute (missing or
//! wrong version) is a replay precondition failure (doctor exit
//! `2`), never a red proof.

use std::fs;
use std::path::Path;

use swe_model::counters::RuleCounters;
use swe_model::{Finding, Report, Run, RunStatus, Verdict};
use swe_registry::{FixtureReceipt, RuleRecord};

use super::{PinFailure, ReplayOutcome, TempRepo, clear_tree, commit_all, copy_tree, fixture_dir};
use crate::file_budget::BUDGET_TOOL;

/// Physical line count named by a fixture tree's `budget.lines`.
fn fixture_lines(dir: &Path) -> Option<u64> {
    fs::read_to_string(dir.join("budget.lines"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Replace `budget.lines` in a scratch tree with the materialized
/// `oversize.txt` it names.
fn materialize(root: &Path) -> Option<()> {
    let count = fixture_lines(root)?;
    let mut bytes = Vec::with_capacity((count as usize).saturating_mul(11));
    for _ in 0..count {
        bytes.extend_from_slice(b"budget row\n");
    }
    fs::write(root.join("oversize.txt"), bytes).ok()?;
    fs::remove_file(root.join("budget.lines")).ok()?;
    Some(())
}

/// Commit a materialized fixture tree. Rewriting a same-size file
/// in place within one timestamp tick can look unchanged to the
/// index stat cache, so the index is dropped and rebuilt from the
/// worktree before committing.
fn commit_fixture(repo: &TempRepo, message: &str) -> Option<String> {
    let _ = fs::remove_file(repo.root.join(".git").join("index"));
    commit_all(repo, message)
}

fn budget_run(report: &Report) -> Option<&Run> {
    report.runs().iter().find(|run| run.tool == BUDGET_TOOL)
}

fn ruff_run(report: &Report) -> Option<&Run> {
    report.runs().iter().find(|run| run.tool == "ruff")
}

fn budget_findings<'a>(report: &'a Report, rule_id: &str) -> Vec<&'a Finding> {
    report
        .findings()
        .iter()
        .filter(|finding| finding.rule_id == rule_id)
        .collect()
}

fn budget_counter_is(
    counters: &[RuleCounters],
    record: &RuleRecord,
    executed: u64,
    fired: u64,
) -> bool {
    counters
        .iter()
        .find(|row| row.rule_id == record.id)
        .is_some_and(|row| {
            row.project == crate::COUNTER_PROJECT
                && row.rule_version == record.version.to_string()
                && row.applicable == 1
                && row.executed == executed
                && row.fired == fired
        })
}

fn ruff_completed_clean(report: &Report) -> bool {
    ruff_run(report).is_some_and(|run| {
        run.required
            && run.status == RunStatus::Completed
            && run.native_exit == Some(0)
            && run.targets == ["sample.py".to_string()]
    })
}

fn budget_completed_optional(report: &Report) -> bool {
    budget_run(report).is_some_and(|run| !run.required && run.status == RunStatus::Completed)
}

/// The exact red oracle: the advisory finding is visible, both
/// counts are named, and nothing blocked or went incomplete.
fn red_proves(
    report: &Report,
    counters: &[RuleCounters],
    record: &RuleRecord,
    base_lines: u64,
    red_lines: u64,
) -> bool {
    if report.verdict() != Verdict::Pass {
        return false;
    }
    let fired = budget_findings(report, &record.id);
    if fired.len() != 1 || report.findings().len() != 1 {
        return false;
    }
    let finding = fired[0];
    finding.severity == record.binding.severity
        && finding.path == "oversize.txt"
        && finding.message.contains(&base_lines.to_string())
        && finding.message.contains(&red_lines.to_string())
        && ruff_completed_clean(report)
        && budget_completed_optional(report)
        && budget_counter_is(counters, record, 1, 1)
}

/// The exact green oracle: a clean pass whose budget evaluation
/// completed without firing.
fn green_proves(report: &Report, counters: &[RuleCounters], record: &RuleRecord) -> bool {
    report.verdict() == Verdict::Pass
        && report.findings().is_empty()
        && ruff_completed_clean(report)
        && budget_completed_optional(report)
        && budget_counter_is(counters, record, 1, 0)
}

/// Replay a budget binding: commit the base tree, then judge the
/// red and green heads, each with its materialized oversize file,
/// through the production check path.
pub(super) fn replay_budget(root: &Path, record: &RuleRecord) -> ReplayOutcome {
    let incomplete = || ReplayOutcome::incomplete(&record.id);
    let (Some(red_dir), Some(green_dir)) = (
        fixture_dir(root, record, true),
        fixture_dir(root, record, false),
    ) else {
        return incomplete();
    };
    let base_dir = root.join("fixtures").join(&record.id).join("base");
    let (Some(base_lines), Some(red_lines), Some(_green_lines)) = (
        fixture_lines(&base_dir),
        fixture_lines(&red_dir),
        fixture_lines(&green_dir),
    ) else {
        return incomplete();
    };

    let run = |base_dir: &Path, red_dir: &Path, green_dir: &Path| -> Option<ReplayOutcome> {
        let repo = TempRepo::create()?;
        copy_tree(base_dir, &repo.root)?;
        materialize(&repo.root)?;
        let base_oid = commit_fixture(&repo, "fixture base")?;
        clear_tree(&repo.root)?;
        copy_tree(red_dir, &repo.root)?;
        materialize(&repo.root)?;
        let red_oid = commit_fixture(&repo, "fixture candidate")?;
        repo.git(&["reset", "-q", "--hard", &base_oid]).ok()?;
        clear_tree(&repo.root)?;
        copy_tree(green_dir, &repo.root)?;
        materialize(&repo.root)?;
        let green_oid = commit_fixture(&repo, "fixture candidate")?;

        let side = |head: &str| {
            crate::file_budget::check_with_budget_record(&repo.root, &base_oid, Some(head), record)
        };
        let red_outcome = side(&red_oid);
        let green_outcome = side(&green_oid);
        let red_report = &red_outcome.report;
        let green_report = &green_outcome.report;
        let red_complete = red_proves(
            red_report,
            &red_outcome.counters,
            record,
            base_lines,
            red_lines,
        );
        let red_fired = !budget_findings(red_report, &record.id).is_empty();
        let green_complete = green_proves(green_report, &green_outcome.counters, record);
        let green_fired = !budget_findings(green_report, &record.id).is_empty();

        // A Ruff side that could not execute the pinned tool is a
        // doctor precondition failure (exit 2), never fixture
        // evidence; anything else is judged by the oracle shapes.
        let mut pin = None;
        for report in [red_report, green_report] {
            match ruff_run(report) {
                Some(run) if run.status == RunStatus::MissingTool => {
                    pin = Some(PinFailure::MissingTool);
                }
                Some(run) if run.status == RunStatus::VersionMismatch => {
                    pin = Some(PinFailure::VersionMismatch);
                }
                _ => {}
            }
        }
        Some(ReplayOutcome {
            receipt: FixtureReceipt {
                rule_id: record.id.clone(),
                red_complete,
                red_fired,
                green_complete,
                green_fired,
            },
            pin,
        })
    };
    run(&base_dir, &red_dir, &green_dir).unwrap_or_else(incomplete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use swe_registry::parse_record;

    const RECORD: &str = r#"
id = "DEP-004"
version = 1
kind = "advisory"
claim = "budget"
trigger = ["git"]
applies = { include = ["**"], exclude = [] }
verifier = "check:file-budget/lines"
predicate = "budget"
binding = { gate = "fast", required = false, severity = "advisory" }
precedence = "default"
verdict = "code"
bypass = []
fixtures = { red = "fixtures/DEP-004/red", green = "fixtures/DEP-004/green" }
evidence = []
status = "active"
owner = "aw-swe"
"#;

    fn record() -> RuleRecord {
        parse_record("DEP-004.toml", RECORD)
            .record
            .expect("valid budget record")
    }

    fn run(tool: &str, required: bool, status: RunStatus, native_exit: Option<i32>) -> Run {
        Run {
            tool: tool.to_string(),
            required,
            status,
            rules: vec!["DEP-004".to_string()],
            targets: if tool == BUDGET_TOOL {
                vec!["oversize.txt".to_string(), "sample.py".to_string()]
            } else {
                vec!["sample.py".to_string()]
            },
            requested: Vec::new(),
            unsupported: Vec::new(),
            version: None,
            native_exit,
            reason: None,
        }
    }

    fn budget_finding(message: String) -> Finding {
        Finding {
            rule_id: "DEP-004".to_string(),
            severity: "advisory".to_string(),
            path: "oversize.txt".to_string(),
            line: 1,
            column: 1,
            message,
        }
    }

    fn counters(executed: u64, fired: u64) -> Vec<RuleCounters> {
        let mut row = RuleCounters::new("DEP-004", crate::COUNTER_PROJECT, "1");
        row.applicable = 1;
        row.executed = executed;
        row.fired = fired;
        vec![row]
    }

    fn clean_runs() -> Vec<Run> {
        vec![
            run("ruff", true, RunStatus::Completed, Some(0)),
            run(BUDGET_TOOL, false, RunStatus::Completed, None),
        ]
    }

    #[test]
    fn red_proves_only_the_exact_advisory_oracle() {
        let record = record();
        let message =
            "file-budget: file \"oversize.txt\" grew from 1501 to 1502 physical lines".to_string();
        let exact = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            vec![budget_finding(message.clone())],
            clean_runs(),
            None,
        );
        assert_eq!(exact.verdict(), Verdict::Pass);
        assert!(red_proves(&exact, &counters(1, 1), &record, 1501, 1502));
        assert!(!red_proves(&exact, &counters(1, 0), &record, 1501, 1502));
        assert!(!red_proves(&exact, &counters(1, 1), &record, 1501, 1503));

        // A blocking severity, a missing count, an extra finding,
        // or a required budget run each break the oracle.
        let mut blocking = budget_finding(message.clone());
        blocking.severity = "error".to_string();
        let blocked = Report::new(None, None, vec![blocking], clean_runs(), None);
        assert_eq!(blocked.verdict(), Verdict::Blocked);
        assert!(!red_proves(&blocked, &counters(1, 1), &record, 1501, 1502));

        let mut extra = budget_finding(message.clone());
        extra.rule_id = "F401".to_string();
        let with_extra = Report::new(
            None,
            None,
            vec![budget_finding(message.clone()), extra],
            clean_runs(),
            None,
        );
        assert!(!red_proves(
            &with_extra,
            &counters(1, 1),
            &record,
            1501,
            1502
        ));

        let mut required_runs = clean_runs();
        required_runs[1].required = true;
        required_runs[1].status = RunStatus::Failed;
        let required_budget = Report::new(
            None,
            None,
            vec![budget_finding("grew from 1501 to 1502".to_string())],
            required_runs,
            None,
        );
        assert!(!red_proves(
            &required_budget,
            &counters(1, 1),
            &record,
            1501,
            1502
        ));
    }

    #[test]
    fn green_proves_only_a_completed_non_firing_pass() {
        let record = record();
        let exact = Report::new(None, None, Vec::new(), clean_runs(), None);
        assert_eq!(exact.verdict(), Verdict::Pass);
        assert!(green_proves(&exact, &counters(1, 0), &record));
        assert!(!green_proves(&exact, &counters(1, 1), &record));

        let fired = Report::new(
            None,
            None,
            vec![budget_finding("grew from 1501 to 1502".to_string())],
            clean_runs(),
            None,
        );
        assert!(!green_proves(&fired, &counters(1, 0), &record));

        let mut failed_runs = clean_runs();
        failed_runs[1].status = RunStatus::Failed;
        let failed = Report::new(None, None, Vec::new(), failed_runs, None);
        assert!(!green_proves(&failed, &counters(1, 0), &record));
    }

    #[test]
    fn materialize_writes_exact_rows_and_drops_count_file() {
        let dir =
            std::env::temp_dir().join(format!("aw-swe-budget-materialize-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        fs::write(dir.join("budget.lines"), "3\n").expect("write count");
        materialize(&dir).expect("materializes");
        assert_eq!(
            fs::read(dir.join("oversize.txt")).expect("rows written"),
            b"budget row\nbudget row\nbudget row\n"
        );
        assert!(!dir.join("budget.lines").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
