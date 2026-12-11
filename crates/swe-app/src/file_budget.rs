//! File-budget evaluation for `check`: count the changed regular
//! text blobs between the resolved commits, judge them with the
//! `swe-check` ratchet, and merge the outcome as an optional run.
//! The budget run is never required, so an unreadable snapshot or
//! blob is reported as a failed optional run plus a warning and
//! never changes the verdict the required runs produce.

use std::path::Path;

use swe_adapter::ruff;
use swe_check::file_budget::{self, BudgetBinding, BudgetFileInput};
use swe_model::counters::RuleCounters;
use swe_model::{Finding, Run, RunStatus};
use swe_registry::{RuleRecord, VERIFIER_PIN, VERIFIER_SUPPRESSION};

use crate::{BindingInfo, CheckOutcome, counter_row};

/// Tool name stamped on the optional budget run.
pub(crate) const BUDGET_TOOL: &str = "file-budget";

/// One budget evaluation mapped into report vocabulary.
#[derive(Debug, Clone)]
pub(crate) struct BudgetParts {
    pub(crate) findings: Vec<Finding>,
    pub(crate) run: Run,
    pub(crate) counter: Option<RuleCounters>,
    pub(crate) warnings: Vec<String>,
}

/// Merge one budget evaluation into a report under construction:
/// its (advisory) findings, its optional run, and its counter row.
pub(crate) fn merge_into(
    parts: &BudgetParts,
    findings: &mut Vec<Finding>,
    runs: &mut Vec<Run>,
    counters: &mut Vec<RuleCounters>,
) {
    findings.extend(parts.findings.iter().cloned());
    runs.push(parts.run.clone());
    counters.extend(parts.counter.iter().cloned());
}

fn failed_parts(binding: &BindingInfo, reason: String, warnings: Vec<String>) -> BudgetParts {
    BudgetParts {
        findings: Vec::new(),
        run: Run {
            tool: BUDGET_TOOL.to_string(),
            required: false,
            status: RunStatus::Failed,
            rules: vec![binding.rule_id.clone()],
            targets: Vec::new(),
            requested: Vec::new(),
            unsupported: Vec::new(),
            version: None,
            native_exit: None,
            reason: Some(reason),
        },
        counter: Some(counter_row(binding, 1, 0, 0)),
        warnings,
    }
}

/// Evaluate the budget ratchet between two resolved commits in the
/// repository containing `dir`, stamping findings and counters
/// with `binding`.
pub(crate) fn evaluate(
    dir: &Path,
    base_oid: &str,
    head_oid: &str,
    binding: &BindingInfo,
) -> BudgetParts {
    let snapshot = match swe_context::budget::collect(dir, base_oid, head_oid) {
        Ok(snapshot) => snapshot,
        Err(err) => {
            let reason = format!("file-budget incomplete: {err}");
            return failed_parts(binding, reason.clone(), vec![reason]);
        }
    };
    let mut inputs: Vec<BudgetFileInput> = Vec::new();
    for file in &snapshot.files {
        if !file_budget::is_text_blob(&file.head_content) {
            continue;
        }
        let previous_lines = file
            .previous_content
            .as_deref()
            .filter(|content| file_budget::is_text_blob(content))
            .map(file_budget::count_lines);
        inputs.push(BudgetFileInput {
            path: file.path.clone(),
            previous_path: file.previous_path.clone(),
            is_new: file.is_new,
            previous_lines,
            head_lines: file_budget::count_lines(&file.head_content),
        });
    }
    let budget_binding = BudgetBinding {
        rule_id: &binding.rule_id,
        severity: &binding.severity,
    };
    let findings: Vec<Finding> = file_budget::check_files(&inputs, &budget_binding)
        .into_iter()
        .map(|finding| Finding {
            rule_id: finding.rule_id,
            severity: finding.severity,
            path: finding.path,
            line: finding.line,
            column: finding.column,
            message: finding.message,
        })
        .collect();
    let warnings: Vec<String> = snapshot
        .diagnostics
        .iter()
        .map(|diag| format!("file-budget: cannot read {:?}: {}", diag.path, diag.message))
        .collect();
    let complete = warnings.is_empty();
    let reason = if complete {
        None
    } else {
        Some(format!("file-budget incomplete: {}", warnings.join("; ")))
    };
    let fired = findings.len() as u64;
    BudgetParts {
        findings,
        run: Run {
            tool: BUDGET_TOOL.to_string(),
            required: false,
            status: if complete {
                RunStatus::Completed
            } else {
                RunStatus::Failed
            },
            rules: vec![binding.rule_id.clone()],
            targets: inputs.iter().map(|input| input.path.clone()).collect(),
            version: None,
            native_exit: None,
            requested: Vec::new(),
            unsupported: Vec::new(),
            reason,
        },
        counter: Some(counter_row(binding, 1, if complete { 1 } else { 0 }, fired)),
        warnings,
    }
}

/// Replay one catalog record's budget binding over a real
/// repository, through the same orchestration as [`crate::check`].
/// Only the budget binding comes from the record being replayed;
/// suppression and pin keep their embedded bindings.
pub(crate) fn check_with_budget_record(
    cwd: &Path,
    base: &str,
    head: Option<&str>,
    record: &RuleRecord,
) -> CheckOutcome {
    crate::run_check(
        cwd,
        base,
        head,
        None,
        crate::embedded_binding(VERIFIER_SUPPRESSION),
        crate::embedded_binding(VERIFIER_PIN),
        Some(crate::binding_info(record)),
        ruff::run,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use swe_adapter::ruff::{RUFF_VERSION, RuffDiagnostic, RuffRun, RuffRunStatus};
    use swe_model::Verdict;
    use swe_registry::{Status, parse_record};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn create() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-file-budget-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test repo");
            let repo = Self { root };
            repo.git(&["init", "-q", "--initial-branch=main", "."]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["config", "user.name", "aw-swe test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) -> String {
            let output = Command::new("git")
                .arg("-C")
                .arg(&self.root)
                .args(args)
                .stdin(Stdio::null())
                .output()
                .expect("run git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }

        fn write(&self, relative: &str, content: &str) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&dest, content).expect("write fixture file");
        }

        fn commit_all(&self, message: &str) -> String {
            let _ = fs::remove_file(self.root.join(".git").join("index"));
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn rows(count: usize) -> String {
        "budget row\n".repeat(count)
    }

    fn binding() -> BindingInfo {
        BindingInfo {
            rule_id: "DEP-004".to_string(),
            severity: "advisory".to_string(),
            version: "1".to_string(),
        }
    }

    fn completed_ruff(native_exit: i32, diagnostics: Vec<RuffDiagnostic>) -> RuffRun {
        RuffRun {
            status: RuffRunStatus::Completed,
            version: Some(RUFF_VERSION.to_string()),
            native_exit: Some(native_exit),
            targets: vec!["sample.py".to_string()],
            diagnostics,
            reason: None,
        }
    }

    /// Run the production check path with a fake native run, so the
    /// budget integration is exercised over real commits.
    fn run_with_fake(repo: &TestRepo, base: &str, head: &str, run: RuffRun) -> CheckOutcome {
        crate::run_check(
            &repo.root,
            base,
            Some(head),
            None,
            crate::embedded_binding(VERIFIER_SUPPRESSION),
            crate::embedded_binding(VERIFIER_PIN),
            Some(binding()),
            move |_root, _targets| run,
        )
    }

    fn budget_findings(outcome: &CheckOutcome) -> Vec<&Finding> {
        outcome
            .report
            .findings()
            .iter()
            .filter(|f| f.rule_id == "DEP-004")
            .collect()
    }

    fn budget_run(outcome: &CheckOutcome) -> &Run {
        outcome
            .report
            .runs()
            .iter()
            .find(|run| run.tool == BUDGET_TOOL)
            .expect("budget run recorded")
    }

    fn repo_with_oversize(base_rows: usize, head_rows: usize) -> (TestRepo, String, String) {
        let repo = TestRepo::create();
        repo.write("sample.py", "VALUE = 1\n");
        repo.write("oversize.txt", &rows(base_rows));
        repo.commit_all("base");
        let base = repo.git(&["rev-parse", "HEAD"]);
        repo.write("sample.py", "VALUE = 2\n");
        repo.write("oversize.txt", &rows(head_rows));
        let head = repo.commit_all("head");
        (repo, base, head)
    }

    #[test]
    fn file_budget_line_counts_are_physical() {
        assert_eq!(file_budget::count_lines(b""), 0);
        assert_eq!(file_budget::count_lines(b"a\r\nb\r\n"), 2);
        assert_eq!(file_budget::count_lines(b"a\r\nb"), 2);
        assert_eq!(file_budget::count_lines(b"a\nb"), 2);
    }

    #[test]
    fn file_budget_over_cap_growth_is_visible_advisory_not_blocking() {
        let (repo, base, head) = repo_with_oversize(1501, 1502);
        let outcome = run_with_fake(&repo, &base, &head, completed_ruff(0, Vec::new()));
        assert_eq!(outcome.report.verdict(), Verdict::Pass);
        let fired = budget_findings(&outcome);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].severity, "advisory");
        assert_eq!(fired[0].path, "oversize.txt");
        assert!(fired[0].message.contains("1501"), "{}", fired[0].message);
        assert!(fired[0].message.contains("1502"), "{}", fired[0].message);
        let run = budget_run(&outcome);
        assert!(!run.required);
        assert_eq!(run.status, RunStatus::Completed);
        let counter = outcome
            .counters
            .iter()
            .find(|row| row.rule_id == "DEP-004")
            .expect("budget counter row");
        assert_eq!(
            (counter.applicable, counter.executed, counter.fired),
            (1, 1, 1)
        );
        assert!(counter.suppressed.is_none());
    }

    #[test]
    fn file_budget_standing_still_and_shrinking_do_not_fire() {
        for head_rows in [1501usize, 1400] {
            let (repo, base, head) = repo_with_oversize(1501, head_rows);
            let outcome = run_with_fake(&repo, &base, &head, completed_ruff(0, Vec::new()));
            assert_eq!(outcome.report.verdict(), Verdict::Pass);
            assert!(budget_findings(&outcome).is_empty(), "{outcome:?}");
        }
    }

    #[test]
    fn file_budget_new_file_boundary_and_text_coverage() {
        for (head_rows, fires) in [(799usize, false), (800, true)] {
            let repo = TestRepo::create();
            repo.write("sample.py", "VALUE = 1\n");
            repo.commit_all("base");
            let base = repo.git(&["rev-parse", "HEAD"]);
            repo.write("sample.py", "VALUE = 2\n");
            repo.write("notes.md", &rows(head_rows));
            let head = repo.commit_all("head");
            let outcome = run_with_fake(&repo, &base, &head, completed_ruff(0, Vec::new()));
            assert_eq!(
                budget_findings(&outcome).len(),
                usize::from(fires),
                "{head_rows} lines"
            );
        }
    }

    #[test]
    fn file_budget_rename_without_growth_does_not_fire() {
        let repo = TestRepo::create();
        repo.write("sample.py", "VALUE = 1\n");
        repo.write("oversize.txt", &rows(900));
        repo.commit_all("base");
        let base = repo.git(&["rev-parse", "HEAD"]);
        repo.write("sample.py", "VALUE = 2\n");
        repo.git(&["mv", "oversize.txt", "renamed.txt"]);
        let head = repo.commit_all("head");
        let outcome = run_with_fake(&repo, &base, &head, completed_ruff(0, Vec::new()));
        assert!(budget_findings(&outcome).is_empty(), "{outcome:?}");
        assert_eq!(budget_run(&outcome).status, RunStatus::Completed);
    }

    #[test]
    fn file_budget_advisory_with_native_blocker_exits_blocked() {
        let (repo, base, head) = repo_with_oversize(1501, 1502);
        let diagnostic = RuffDiagnostic {
            code: Some("F401".to_string()),
            path: "sample.py".to_string(),
            line: 1,
            column: 1,
            message: "unused import".to_string(),
        };
        let outcome = run_with_fake(&repo, &base, &head, completed_ruff(1, vec![diagnostic]));
        assert_eq!(outcome.report.verdict(), Verdict::Blocked);
        assert_eq!(budget_findings(&outcome).len(), 1);
    }

    #[test]
    fn file_budget_advisory_with_wrong_pin_stays_incomplete_and_visible() {
        let (repo, base, head) = repo_with_oversize(1501, 1502);
        let mismatch = RuffRun {
            status: RuffRunStatus::VersionMismatch,
            version: Some("9.9.9".to_string()),
            native_exit: None,
            targets: vec!["sample.py".to_string()],
            diagnostics: Vec::new(),
            reason: Some("wrong version".to_string()),
        };
        let outcome = run_with_fake(&repo, &base, &head, mismatch);
        assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
        assert_eq!(budget_findings(&outcome).len(), 1);
    }

    #[test]
    fn file_budget_optional_unavailable_never_blocks() {
        let repo = TestRepo::create();
        repo.write("sample.py", "VALUE = 1\n");
        repo.commit_all("base");
        let missing = "0".repeat(40);
        let parts = evaluate(&repo.root, &missing, &missing, &binding());
        assert_eq!(parts.run.status, RunStatus::Failed);
        assert!(!parts.run.required);
        assert!(parts.findings.is_empty());
        assert!(!parts.warnings.is_empty());
        let counter = parts.counter.expect("counter row");
        assert_eq!(
            (counter.applicable, counter.executed, counter.fired),
            (1, 0, 0)
        );
    }

    #[test]
    fn file_budget_record_drives_replay_binding() {
        let text = r#"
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
        let record: RuleRecord = parse_record("DEP-004.toml", text)
            .record
            .expect("valid budget record");
        assert_eq!(record.status, Status::Active);
        let info = crate::binding_info(&record);
        assert_eq!(info.rule_id, "DEP-004");
        assert_eq!(info.severity, "advisory");
    }
}
