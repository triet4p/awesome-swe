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
            "Ruff >= {RUFF_VERSION} not found on PATH; install it"
        )),
    }
}

/// An observed wrong-version native run: version read, no
/// native exit, no diagnostics.
fn mismatch_run(observed: &str) -> RuffRun {
    RuffRun {
        status: RuffRunStatus::VersionMismatch,
        version: Some(observed.to_string()),
        native_exit: None,
        targets: vec!["sample.py".to_string()],
        diagnostics: Vec::new(),
        reason: Some(format!(
            "Ruff version mismatch: expected minimum version {RUFF_VERSION} (>= {RUFF_VERSION}), observed {observed}"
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
    assert_eq!(report.runs().len(), 2);
    assert_eq!(report.runs()[0].status, RunStatus::MissingTool);
    assert_eq!(report.runs()[0].native_exit, None);
    assert_eq!(report.runs()[1].tool, "sup-001:python-suppression");
    assert_eq!(report.runs()[1].status, RunStatus::Completed);
    let json = report.to_json_string().expect("report serializes");
    assert!(json.contains("\"verdict\": 2"), "{json}");
    assert!(json.contains("\"status\": \"missing_tool\""), "{json}");
    assert!(!json.contains("native_exit"), "{json}");
}

#[test]
fn observed_version_mismatch_adds_pin_finding_and_keeps_suppression() {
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
        capture.runner(mismatch_run("0.11.12")),
    );
    assert_eq!(report.verdict(), Verdict::Incomplete);
    assert_eq!(report.verdict().code(), 2);
    assert_eq!(report.findings().len(), 2);
    assert!(report.findings().iter().any(|f| f.rule_id == "SUP-001"));
    let pin = report
        .findings()
        .iter()
        .find(|f| f.rule_id == "CFG-002")
        .expect("pin finding fires on observed mismatch");
    assert_eq!(pin.severity, "error");
    assert_eq!(pin.path, "sample.py");
    assert!(pin.message.contains(RUFF_VERSION), "{}", pin.message);
    assert!(pin.message.contains("0.11.12"), "{}", pin.message);
    assert_eq!(report.runs().len(), 2);
    let run = &report.runs()[0];
    assert!(run.required);
    assert_eq!(run.status, RunStatus::VersionMismatch);
    assert_eq!(run.version.as_deref(), Some("0.11.12"));
    assert_eq!(run.native_exit, None);
}

#[test]
fn missing_tool_never_claims_a_version_mismatch() {
    let files = vec![python_file("sample.py", "VALUE = 2\n", &[(1, 1)])];
    let capture = RunCapture::default();
    let report = orchestrate(
        BASE_OID,
        HEAD_OID,
        &files,
        Path::new("snapshot"),
        capture.runner(missing_tool_run()),
    );
    assert_eq!(report.verdict(), Verdict::Incomplete);
    assert!(
        report.findings().iter().all(|f| f.rule_id != "CFG-002"),
        "{:?}",
        report.findings()
    );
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
    assert_eq!(report.runs().len(), 2);
    assert_eq!(report.runs()[0].status, RunStatus::Completed);
    assert_eq!(report.runs()[0].native_exit, Some(0));
    assert_eq!(report.runs()[1].tool, "sup-001:python-suppression");
    assert_eq!(report.runs()[1].status, RunStatus::Failed);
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

fn scope_binding() -> BindingInfo {
    BindingInfo {
        rule_id: "SCP-001".to_string(),
        severity: "error".to_string(),
        version: "1".to_string(),
    }
}

#[test]
fn incomplete_scope_keeps_suppression_finding_and_native_run() {
    let files = vec![python_file(
        "sample.py",
        "import os  # noqa\nVALUE = 2\n",
        &[(1, 1)],
    )];
    let eval = scope::ScopeRunOutcome {
        task: "task-parser".to_string(),
        verdict: swe_policy::scope::ScopeVerdict::Incomplete,
        findings: Vec::new(),
        warnings: Vec::new(),
        incomplete_code: Some("stale".to_string()),
        detail: "plan section changed since approval".to_string(),
        base_oid: Some(BASE_OID.to_string()),
        head_oid: Some(HEAD_OID.to_string()),
        changed_paths: vec!["sample.py".to_string()],
        seam_uc: None,
        seam_findings: Vec::new(),
        seam_widened: false,
    };
    let parts = scope_parts(&eval, Some(&scope_binding()));
    let capture = RunCapture::default();
    let outcome = orchestrate_full(
        BASE_OID,
        HEAD_OID,
        &files,
        Path::new("snapshot"),
        &embedded_binding(VERIFIER_SUPPRESSION),
        &embedded_binding(VERIFIER_PIN),
        Some(parts),
        None,
        RUFF_VERSION,
        capture.runner(completed_run(0, Vec::new())),
    );
    let report = &outcome.report;
    assert_eq!(capture.call_count(), 1);
    assert_eq!(report.verdict(), Verdict::Incomplete);
    assert_eq!(report.verdict().code(), 2);
    assert_eq!(report.findings().len(), 1);
    assert_eq!(report.findings()[0].rule_id, "SUP-001");
    assert_eq!(report.runs().len(), 3);
    assert_eq!(report.runs()[0].status, RunStatus::Completed);
    assert_eq!(report.runs()[1].tool, "sup-001:python-suppression");
    assert_eq!(report.runs()[1].status, RunStatus::Completed);
    assert_eq!(report.runs()[2].tool, "scope:task-parser");
    assert_eq!(report.runs()[2].status, RunStatus::Failed);
    let reason = report.reason().expect("scope reason recorded");
    assert!(reason.contains("stale"), "{reason}");
    assert_eq!(outcome.counters.len(), 3);
    let sup = &outcome.counters[0];
    assert_eq!(
        (
            sup.rule_id.as_str(),
            sup.applicable,
            sup.executed,
            sup.fired
        ),
        ("SUP-001", 1, 1, 1)
    );
    assert!(sup.suppressed.is_none() && sup.fixed.is_none());
    let pin = &outcome.counters[1];
    assert_eq!(
        (
            pin.rule_id.as_str(),
            pin.applicable,
            pin.executed,
            pin.fired
        ),
        ("CFG-002", 1, 1, 0)
    );
    let scp = &outcome.counters[2];
    assert_eq!(
        (
            scp.rule_id.as_str(),
            scp.applicable,
            scp.executed,
            scp.fired
        ),
        ("SCP-001", 1, 0, 0)
    );
}

#[test]
fn completed_scope_alone_passes_without_python_files() {
    let eval = scope::ScopeRunOutcome {
        task: "task-parser".to_string(),
        verdict: swe_policy::scope::ScopeVerdict::Pass,
        findings: Vec::new(),
        warnings: Vec::new(),
        incomplete_code: None,
        detail: String::new(),
        base_oid: Some(BASE_OID.to_string()),
        head_oid: Some(HEAD_OID.to_string()),
        changed_paths: vec!["notes.md".to_string()],
        seam_uc: None,
        seam_findings: Vec::new(),
        seam_widened: false,
    };
    let parts = scope_parts(&eval, Some(&scope_binding()));
    let capture = RunCapture::default();
    let outcome = orchestrate_full(
        BASE_OID,
        HEAD_OID,
        &[],
        Path::new("snapshot"),
        &embedded_binding(VERIFIER_SUPPRESSION),
        &embedded_binding(VERIFIER_PIN),
        Some(parts),
        None,
        RUFF_VERSION,
        capture.runner(completed_run(0, Vec::new())),
    );
    assert_eq!(capture.call_count(), 0);
    assert_eq!(outcome.report.verdict(), Verdict::Pass);
    assert_eq!(outcome.report.runs().len(), 1);
    assert_eq!(outcome.report.runs()[0].tool, "scope:task-parser");
    assert_eq!(outcome.report.runs()[0].status, RunStatus::Completed);
    assert_eq!(outcome.counters.len(), 1);
    assert_eq!(
        (
            outcome.counters[0].applicable,
            outcome.counters[0].executed,
            outcome.counters[0].fired
        ),
        (1, 1, 0)
    );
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
    assert_eq!(report.runs().len(), 3);
    let sup_run = report
        .runs()
        .iter()
        .find(|run| run.tool == "sup-001:python-suppression")
        .expect("suppression run recorded");
    assert_eq!(sup_run.status, RunStatus::Completed);
    let run = report
        .runs()
        .iter()
        .find(|run| run.tool == "ruff")
        .expect("required Ruff run recorded");
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.version.as_deref(), Some(RUFF_VERSION));
    assert_eq!(run.native_exit, Some(0));
    assert_eq!(run.targets, vec!["sample.py".to_string()]);
    assert_eq!(run.rules, vec!["F401".to_string(), "RUF100".to_string()]);
    let budget = report
        .runs()
        .iter()
        .find(|run| run.tool == "file-budget")
        .expect("optional budget run recorded");
    assert!(!budget.required);
    assert_eq!(budget.status, RunStatus::Completed);
    assert_eq!(report.findings().len(), 1);
    assert_eq!(report.findings()[0].rule_id, "SUP-001");
}
