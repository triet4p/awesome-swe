//! Check orchestration: collect the changed set, run the built-in
//! suppression predicate and the required native lint over the head
//! snapshot, and merge everything into a single report.
//!
//! The native lint always runs once a lintable snapshot exists, even
//! when the predicate found blockers or failed on a file; whatever
//! each branch produced is recorded in the one report. Input that
//! cannot be resolved yields a report carrying the reason and no
//! runs at all, never a pass and never a fabricated run.

use std::path::{Path, PathBuf};

use swe_adapter::ruff::{self, RuffRun, RuffRunStatus};
use swe_check::suppression::{self, ChangedLineRange};
use swe_context::git::{self, ChangedPythonFile};
use swe_model::{Finding, Report, Run, RunStatus};

/// Severity assigned to native diagnostics: every native diagnostic
/// in the pilot run blocks, whether it carries a rule code or not.
const NATIVE_SEVERITY: &str = "error";
/// Rule identifier for native diagnostics that carry no rule code
/// (syntax errors). They block like any other native diagnostic.
const NATIVE_SYNTAX_RULE_ID: &str = "syntax";

/// Check the tree-to-tree change `base`..`head` in the repository
/// containing `cwd`. `head` defaults to `HEAD`.
///
/// Always returns a report: unresolvable input produces an
/// incomplete verdict with the reason recorded and no runs, rather
/// than an error the caller could mistake for a completed check.
pub fn check(cwd: &Path, base: &str, head: Option<&str>) -> Report {
    run_with(cwd, base, head, ruff::run)
}

/// [`check`] from the repository containing the current directory.
pub fn check_current(base: &str, head: Option<&str>) -> Report {
    match std::env::current_dir() {
        Ok(cwd) => check(&cwd, base, head),
        Err(err) => Report::new(
            None,
            None,
            Vec::new(),
            Vec::new(),
            Some(format!("cannot determine current directory: {err}")),
        ),
    }
}

fn run_with<F>(cwd: &Path, base: &str, head: Option<&str>, run_ruff: F) -> Report
where
    F: FnOnce(&Path, &[PathBuf]) -> RuffRun,
{
    match git::collect(cwd, base, head) {
        Err(err) => Report::new(None, None, Vec::new(), Vec::new(), Some(err.to_string())),
        Ok(changeset) => orchestrate(
            &changeset.base_oid,
            &changeset.head_oid,
            &changeset.files,
            changeset.snapshot.root(),
            run_ruff,
        ),
    }
}

/// Run the predicate over every changed file, then the required
/// native lint over the snapshot, and merge both into one report.
/// The snapshot stays alive until the report is built; the caller
/// owns it and drops it (removing the scratch files) afterwards.
fn orchestrate<F>(
    base_oid: &str,
    head_oid: &str,
    files: &[ChangedPythonFile],
    snapshot_root: &Path,
    run_ruff: F,
) -> Report
where
    F: FnOnce(&Path, &[PathBuf]) -> RuffRun,
{
    let base = Some(base_oid.to_string());
    let head = Some(head_oid.to_string());
    if files.is_empty() {
        return Report::new(
            base,
            head,
            Vec::new(),
            Vec::new(),
            Some("no changed Python files to check".to_string()),
        );
    }

    let mut findings: Vec<Finding> = Vec::new();
    let mut predicate_errors: Vec<String> = Vec::new();
    for file in files {
        let ranges: Vec<ChangedLineRange> = file
            .head_ranges
            .iter()
            .map(|range| ChangedLineRange::new(range.start, range.count))
            .collect();
        match suppression::check(&file.path, &file.content, &ranges) {
            Ok(found) => findings.extend(found.into_iter().map(|finding| Finding {
                rule_id: finding.rule_id,
                severity: finding.severity,
                path: finding.path,
                line: finding.line,
                column: finding.column,
                message: finding.message,
            })),
            Err(err) => predicate_errors.push(err.to_string()),
        }
    }

    let targets: Vec<PathBuf> = files.iter().map(|file| PathBuf::from(&file.path)).collect();
    let ruff_run = run_ruff(snapshot_root, &targets);
    let (run, native_findings) = map_ruff_run(&ruff_run);
    findings.extend(native_findings);

    let reason = if predicate_errors.is_empty() {
        None
    } else {
        Some(format!(
            "built-in suppression check did not complete: {}",
            predicate_errors.join("; ")
        ))
    };
    Report::new(base, head, findings, vec![run], reason)
}

fn map_ruff_run(run: &RuffRun) -> (Run, Vec<Finding>) {
    let status = match run.status {
        RuffRunStatus::Completed => RunStatus::Completed,
        RuffRunStatus::MissingTool => RunStatus::MissingTool,
        RuffRunStatus::VersionMismatch => RunStatus::VersionMismatch,
        RuffRunStatus::Failed => RunStatus::Failed,
    };
    let findings = run
        .diagnostics
        .iter()
        .map(|diagnostic| Finding {
            rule_id: diagnostic
                .code
                .clone()
                .unwrap_or_else(|| NATIVE_SYNTAX_RULE_ID.to_string()),
            severity: NATIVE_SEVERITY.to_string(),
            path: diagnostic.path.clone(),
            line: diagnostic.line,
            column: diagnostic.column,
            message: diagnostic.message.clone(),
        })
        .collect();
    let mapped = Run {
        tool: "ruff".to_string(),
        required: true,
        status,
        rules: ruff::RUFF_RULES
            .iter()
            .map(|rule| rule.to_string())
            .collect(),
        targets: run.targets.clone(),
        version: run.version.clone(),
        native_exit: run.native_exit,
        reason: run.reason.clone(),
    };
    (mapped, findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::env;
    use std::fs;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use swe_adapter::ruff::{RUFF_VERSION, RuffDiagnostic};
    use swe_context::git::HeadLineRange;
    use swe_model::Verdict;

    const BASE_OID: &str = "1111111111111111111111111111111111111111";
    const HEAD_OID: &str = "2222222222222222222222222222222222222222";

    fn python_file(path: &str, content: &str, ranges: &[(u32, u32)]) -> ChangedPythonFile {
        ChangedPythonFile {
            path: path.to_string(),
            content: content.to_string(),
            head_ranges: ranges
                .iter()
                .map(|&(start, count)| HeadLineRange { start, count })
                .collect(),
        }
    }

    fn diagnostic(code: &str, path: &str, line: u32) -> RuffDiagnostic {
        RuffDiagnostic {
            code: Some(code.to_string()),
            path: path.to_string(),
            line,
            column: 1,
            message: format!("`{code}` diagnostic"),
        }
    }

    /// A completed-shaped native run delivering `diagnostics`.
    fn completed_run(native_exit: i32, diagnostics: Vec<RuffDiagnostic>) -> RuffRun {
        RuffRun {
            status: RuffRunStatus::Completed,
            version: Some(RUFF_VERSION.to_string()),
            native_exit: Some(native_exit),
            targets: vec!["sample.py".to_string()],
            diagnostics,
            reason: None,
        }
    }

    /// A missing-tool-shaped native run: no version, no native exit.
    fn missing_tool_run() -> RuffRun {
        RuffRun {
            status: RuffRunStatus::MissingTool,
            version: None,
            native_exit: None,
            targets: vec!["sample.py".to_string()],
            diagnostics: Vec::new(),
            reason: Some(format!(
                "pinned Ruff {RUFF_VERSION} not found on PATH; install it"
            )),
        }
    }

    #[derive(Default)]
    struct RunCapture {
        calls: RefCell<Vec<(PathBuf, Vec<PathBuf>)>>,
    }

    impl RunCapture {
        fn runner(&self, result: RuffRun) -> impl FnOnce(&Path, &[PathBuf]) -> RuffRun + '_ {
            move |root, targets| {
                self.calls
                    .borrow_mut()
                    .push((root.to_path_buf(), targets.to_vec()));
                result
            }
        }

        fn call_count(&self) -> usize {
            self.calls.borrow().len()
        }
    }

    #[test]
    fn missing_tool_keeps_suppression_findings_and_stays_incomplete() {
        let files = vec![python_file(
            "sample.py",
            "import os  # noqa\nVALUE = 2\n",
            &[(1, 1)],
        )];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(missing_tool_run()),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert_eq!(report.verdict().code(), 2);
        assert_eq!(report.base(), Some(BASE_OID));
        assert_eq!(report.head(), Some(HEAD_OID));
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.findings()[0].line, 1);
        assert_eq!(report.runs().len(), 1);
        assert_eq!(report.runs()[0].status, RunStatus::MissingTool);
        assert_eq!(report.runs()[0].native_exit, None);
        let json = report.to_json_string().expect("report serializes");
        assert!(json.contains("\"verdict\": 2"), "{json}");
        assert!(json.contains("\"status\": \"missing_tool\""), "{json}");
        assert!(!json.contains("native_exit"), "{json}");
    }

    #[test]
    fn suppression_blocker_does_not_short_circuit_native_run() {
        let files = vec![python_file(
            "sample.py",
            "import os  # noqa\nVALUE = 2\n",
            &[(1, 1)],
        )];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(
            capture.calls.borrow()[0].1,
            vec![PathBuf::from("sample.py")]
        );
        assert_eq!(report.verdict(), Verdict::Blocked);
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.runs()[0].status, RunStatus::Completed);
        assert_eq!(report.runs()[0].native_exit, Some(0));
        assert_eq!(report.runs()[0].version.as_deref(), Some(RUFF_VERSION));
    }

    #[test]
    fn completed_native_exit_one_blocks_without_suppression_finding() {
        let files = vec![python_file(
            "sample.py",
            "VALUE = 2  # noqa: F401\n",
            &[(1, 1)],
        )];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(completed_run(1, vec![diagnostic("RUF100", "sample.py", 1)])),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(report.verdict(), Verdict::Blocked);
        assert_eq!(report.verdict().code(), 1);
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "RUF100");
        assert_eq!(report.findings()[0].severity, "error");
        assert_eq!(report.runs()[0].native_exit, Some(1));
    }

    #[test]
    fn predicate_error_does_not_short_circuit_native_run() {
        // The first file's changed range is uninterpretable, so the
        // predicate fails on it; the second file is still checked
        // and the native run still happens over both targets.
        let files = vec![
            python_file("broken.py", "import os  # noqa\n", &[(0, 1)]),
            python_file("sample.py", "import os  # noqa\nVALUE = 2\n", &[(1, 1)]),
        ];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(
            capture.calls.borrow()[0].1,
            vec![PathBuf::from("broken.py"), PathBuf::from("sample.py")]
        );
        assert_eq!(report.verdict(), Verdict::Incomplete);
        let reason = report.reason().expect("incomplete reason recorded");
        assert!(reason.contains("broken.py"), "{reason}");
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].path, "sample.py");
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.runs().len(), 1);
        assert_eq!(report.runs()[0].status, RunStatus::Completed);
        assert_eq!(report.runs()[0].native_exit, Some(0));
    }

    #[test]
    fn clean_completed_run_passes() {
        let files = vec![python_file("sample.py", "VALUE = 2\n", &[(1, 1)])];
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &files,
            Path::new("snapshot"),
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 1);
        assert_eq!(report.verdict(), Verdict::Pass);
        assert_eq!(report.verdict().code(), 0);
        assert!(report.findings().is_empty());
        assert!(report.reason().is_none());
        let json = report.to_json_string().expect("report serializes");
        assert!(json.contains("\"verdict\": 0"), "{json}");
    }

    #[test]
    fn empty_runs_and_no_files_are_never_a_pass() {
        // A report with no runs at all cannot pass, even with no
        // findings and no recorded reason.
        let bare = Report::new(
            Some(BASE_OID.to_string()),
            Some(HEAD_OID.to_string()),
            Vec::new(),
            Vec::new(),
            None,
        );
        assert_eq!(bare.verdict(), Verdict::Incomplete);

        // No changed Python files: incomplete with a reason, and
        // the native runner is never invoked.
        let capture = RunCapture::default();
        let report = orchestrate(
            BASE_OID,
            HEAD_OID,
            &[],
            Path::new("snapshot"),
            capture.runner(completed_run(0, Vec::new())),
        );
        assert_eq!(capture.call_count(), 0);
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert!(report.runs().is_empty());
        assert!(report.findings().is_empty());
        let reason = report.reason().expect("reason recorded");
        assert!(reason.contains("Python"), "{reason}");
    }

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = env::temp_dir().join(format!(
                "aw-swe-app-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test repo dir");
            let repo = TestRepo { root };
            repo.git(&["init", "-q", "--initial-branch=main", "."]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) -> Vec<u8> {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            cmd.env("GIT_TERMINAL_PROMPT", "0");
            cmd.args(args);
            cmd.stdin(Stdio::null());
            let output = cmd.output().expect("spawn git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        }

        fn write(&self, relative: &str, content: &str) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(dest, content).expect("write test file");
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            let out = self.git(&["rev-parse", "HEAD"]);
            String::from_utf8_lossy(&out).trim().to_string()
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// Two-commit repo: base has `VALUE = 1`; head adds a bare
    /// suppression import above `VALUE = 2`.
    fn repo_with_bare_suppression() -> (TestRepo, String, String) {
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        let base = repo.commit("base");
        repo.write("sample.py", "import os  # noqa\nVALUE = 2\n");
        let head = repo.commit("head");
        (repo, base, head)
    }

    #[test]
    fn end_to_end_collects_real_repo_and_runs_native_once() {
        let (repo, base, head) = repo_with_bare_suppression();
        let capture = RunCapture::default();
        let report = run_with(
            &repo.root,
            &base,
            Some(&head),
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 1);
        let (snapshot_root, targets) = &capture.calls.borrow()[0];
        assert_ne!(*snapshot_root, repo.root);
        assert_eq!(*targets, vec![PathBuf::from("sample.py")]);
        assert_eq!(report.base(), Some(base.as_str()));
        assert_eq!(report.head(), Some(head.as_str()));
        assert_eq!(report.verdict(), Verdict::Blocked);
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
        assert_eq!(report.findings()[0].path, "sample.py");
        assert_eq!(report.findings()[0].line, 1);
    }

    #[test]
    fn unresolvable_ref_reports_reason_without_fabricated_runs() {
        let (repo, _base, _head) = repo_with_bare_suppression();
        let capture = RunCapture::default();
        let report = run_with(
            &repo.root,
            "no-such-ref",
            None,
            capture.runner(completed_run(0, Vec::new())),
        );

        assert_eq!(capture.call_count(), 0);
        assert_eq!(report.verdict(), Verdict::Incomplete);
        assert_eq!(report.base(), None);
        assert_eq!(report.head(), None);
        assert!(report.runs().is_empty());
        assert!(report.findings().is_empty());
        let reason = report.reason().expect("reason recorded");
        assert!(reason.contains("no-such-ref"), "{reason}");
        let json = report.to_json_string().expect("report serializes");
        assert!(json.contains("\"verdict\": 2"), "{json}");
        assert!(!json.contains("\"runs\": [\n"), "{json}");
    }

    fn pinned_ruff_on_path() -> bool {
        let name = if cfg!(windows) { "ruff.exe" } else { "ruff" };
        env::var_os("PATH")
            .map(|value| env::split_paths(&value).any(|entry| entry.join(name).is_file()))
            .unwrap_or(false)
    }

    #[test]
    fn real_native_run_on_bare_suppression_blocks_only_via_built_in() {
        if !pinned_ruff_on_path() {
            eprintln!("skipping real Ruff check: pinned Ruff {RUFF_VERSION} not on PATH");
            return;
        }
        let (repo, base, head) = repo_with_bare_suppression();
        let report = check(&repo.root, &base, Some(&head));

        assert_eq!(report.verdict(), Verdict::Blocked, "{report:?}");
        assert_eq!(report.runs().len(), 1);
        assert_eq!(report.runs()[0].status, RunStatus::Completed);
        assert_eq!(report.runs()[0].version.as_deref(), Some(RUFF_VERSION));
        assert_eq!(report.runs()[0].native_exit, Some(0));
        assert_eq!(report.runs()[0].targets, vec!["sample.py".to_string()]);
        assert_eq!(
            report.runs()[0].rules,
            vec!["F401".to_string(), "RUF100".to_string()]
        );
        assert_eq!(report.findings().len(), 1);
        assert_eq!(report.findings()[0].rule_id, "SUP-001");
    }
}
