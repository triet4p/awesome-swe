//! Lock consumption: the base lock as the only Ruff pin source,
//! committed-blob catalog verification in protected checks, and
//! the structured doctor lock result over a directory snapshot.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_adapter::ruff::RUFF_VERSION;
use swe_model::{Report, Run, RunStatus, Verdict};
use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

use crate::base_bindings::load_expected_ruff_version;
use crate::catalog_lock::{
    LockVerification, attach_lock_verification, digest, parse_lock, render, verify_at_base,
    verify_directory,
};
use crate::protected_inputs::{ReviewInput, check_protected};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn new() -> Self {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-lock-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create test repo dir");
        let repo = TempRepo { root };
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
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.stdin(Stdio::null());
        cmd.args(args);
        let mut child = cmd.spawn().expect("spawn git");
        child.stdin.take();
        let output = child.wait_with_output().expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn write(&self, relative: &str, content: &str) {
        self.write_bytes(relative, content.as_bytes());
    }

    fn write_bytes(&self, relative: &str, content: &[u8]) {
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

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn lock_text(digest_value: &str, ruff_version: &str) -> String {
    format!(
        "schema = 1\naw_swe = \"1.0.4\"\n\n[catalog]\ndigest = \"{digest_value}\"\nfiles = 4\n\n[tools.ruff]\nversion = \"{ruff_version}\"\n"
    )
}

fn rule_text(id: &str, verifier: &str) -> String {
    let (kind, required, precedence) = if id == "DEP-004" {
        ("advisory", false, "default")
    } else {
        ("hard", true, "floor")
    };
    format!(
        "id = \"{id}\"\n\
         version = 1\n\
         kind = \"{kind}\"\n\
         claim = \"{id} claim\"\n\
         trigger = [\"git\"]\n\
         applies = {{ include = [\"**\"], exclude = [] }}\n\
         verifier = \"{verifier}\"\n\
         predicate = \"{id} predicate\"\n\
         binding = {{ gate = \"gate\", required = {required}, severity = \"error\" }}\n\
         precedence = \"{precedence}\"\n\
         verdict = \"code\"\n\
         bypass = []\n\
         fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
         evidence = []\n\
         status = \"active\"\n\
         owner = \"aw-swe\"\n"
    )
}

fn rule_files() -> Vec<(&'static str, String)> {
    [
        ("SUP-001", VERIFIER_SUPPRESSION),
        ("CFG-002", VERIFIER_PIN),
        ("DEP-004", VERIFIER_BUDGET),
        ("SCP-001", VERIFIER_SCOPE),
    ]
    .iter()
    .map(|(id, verifier)| (*id, rule_text(id, verifier)))
    .collect()
}

fn correct_digest() -> String {
    let inventory: Vec<crate::catalog_lock::InventoryFile> = rule_files()
        .iter()
        .map(|(id, text)| (format!("rules/{id}.toml"), text.as_bytes().to_vec()))
        .collect();
    digest(&inventory)
}

/// Two-commit repo whose base binds the four records a Python
/// change needs, plus the legacy pin and an optional lock.
fn protected_repo(lock_digest: Option<&str>) -> (TempRepo, String, String) {
    let repo = TempRepo::new();
    repo.write("sample.py", "VALUE = 1\n");
    for (id, text) in rule_files() {
        repo.write(&format!("rules/{id}.toml"), &text);
    }
    repo.write("tools/ruff.lock", &format!("ruff = \"{RUFF_VERSION}\"\n"));
    if let Some(digest_value) = lock_digest {
        repo.write("aw-swe.lock", &lock_text(digest_value, RUFF_VERSION));
    }
    let base = repo.commit("base");
    repo.write("sample.py", "VALUE = 2\n");
    let head = repo.commit("head");
    (repo, base, head)
}

#[test]
fn parse_lock_reads_the_rendered_layout_and_rejects_broken_text() {
    let parsed = parse_lock(&render("1.2.3", "abc123", 7)).expect("rendered lock parses");
    assert_eq!(parsed.catalog_digest.as_deref(), Some("abc123"));
    assert_eq!(parsed.ruff_version.as_deref(), Some(RUFF_VERSION));
    assert!(parse_lock("[broken\n").is_err(), "malformed TOML must fail");
    let wrong_schema = lock_text("abc123", "1.0.0").replace("schema = 1", "schema = 2");
    let err = parse_lock(&wrong_schema).expect_err("schema 2 must fail");
    assert!(err.contains("schema"), "{err}");
    let no_catalog = "schema = 1\naw_swe = \"1.0.4\"\n";
    let parsed = parse_lock(no_catalog).expect("missing sections parse as absent");
    assert_eq!(parsed.catalog_digest, None);
    assert_eq!(parsed.ruff_version, None);
}

#[test]
fn lock_at_base_is_the_only_ruff_pin_source() {
    // A present lock wins over a different legacy pin.
    let repo = TempRepo::new();
    repo.write("tools/ruff.lock", "ruff = \"9.9.9\"\n");
    repo.write("aw-swe.lock", &lock_text("abc123", "5.5.5"));
    let base = repo.commit("base");
    assert_eq!(
        load_expected_ruff_version(&repo.root, &base).expect("lock pin loads"),
        "5.5.5"
    );

    // Without a lock, the legacy pin is read unchanged.
    let repo = TempRepo::new();
    repo.write("tools/ruff.lock", "ruff = \"9.9.9\"\n");
    let base = repo.commit("base");
    assert_eq!(
        load_expected_ruff_version(&repo.root, &base).expect("legacy pin loads"),
        "9.9.9"
    );
}

#[test]
fn broken_lock_never_falls_back_to_tools_ruff_lock() {
    for broken in [
        "[broken\n".to_string(),
        "schema = 1\naw_swe = \"1.0.4\"\n\n[catalog]\ndigest = \"abc123\"\n".to_string(),
    ] {
        let repo = TempRepo::new();
        repo.write("tools/ruff.lock", "ruff = \"9.9.9\"\n");
        repo.write("aw-swe.lock", &broken);
        let base = repo.commit("base");
        let err = load_expected_ruff_version(&repo.root, &base)
            .expect_err("broken lock must not fall back to tools/ruff.lock");
        assert_eq!(err.path, "aw-swe.lock", "{err}");
    }
    // A lock without [tools.ruff] version names the lock too.
    let repo = TempRepo::new();
    repo.write("tools/ruff.lock", "ruff = \"9.9.9\"\n");
    repo.write(
        "aw-swe.lock",
        "schema = 1\naw_swe = \"1.0.4\"\n\n[catalog]\ndigest = \"abc123\"\nfiles = 4\n",
    );
    let base = repo.commit("base");
    let err =
        load_expected_ruff_version(&repo.root, &base).expect_err("missing lock version must fail");
    assert_eq!(err.path, "aw-swe.lock");
    assert!(err.message.contains("[tools.ruff]"), "{err}");
}

#[test]
fn verify_at_base_reads_committed_blobs_not_the_worktree() {
    let repo = TempRepo::new();
    let crlf = b"id = \"X\"\r\nvalue = 1\r\n";
    repo.write_bytes("rules/X.toml", crlf);
    let expected = digest(&[("rules/X.toml".to_string(), crlf.to_vec())]);
    repo.write("aw-swe.lock", &lock_text(&expected, RUFF_VERSION));
    let base = repo.commit("base");
    // Dirty worktree bytes an autocrlf checkout could produce must
    // not change the verdict: only the committed blob counts.
    repo.write_bytes("rules/X.toml", b"id = \"X\"\nvalue = 1\n");
    let verification = verify_at_base(&repo.root, &base, true).expect("lock present");
    assert_eq!(verification.status, "matched");
    assert_eq!(
        verification.catalog_expected.as_deref(),
        Some(expected.as_str())
    );
    assert_eq!(
        verification.catalog_actual.as_deref(),
        Some(expected.as_str())
    );
    assert!(
        verification.reasons.is_empty(),
        "{:?}",
        verification.reasons
    );
}

#[test]
fn protected_check_records_a_matched_lock_from_the_base() {
    let expected = correct_digest();
    let (repo, base, head) = protected_repo(Some(&expected));
    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    let lock = outcome.report.lock().expect("lock section present");
    assert_eq!(lock.status, "matched");
    assert_eq!(lock.catalog_expected.as_deref(), Some(expected.as_str()));
    assert_eq!(lock.catalog_actual.as_deref(), Some(expected.as_str()));
    assert_eq!(lock.ruff_expected.as_deref(), Some(RUFF_VERSION));
    // Observed only when a Ruff actually ran on PATH here.
    assert!(
        lock.ruff_observed.is_none() || lock.ruff_observed.as_deref() == Some(RUFF_VERSION),
        "{:?}",
        lock.ruff_observed
    );
    let reason = outcome.report.reason().unwrap_or_default();
    assert!(!reason.contains("aw-swe.lock"), "{reason}");
}

#[test]
fn protected_check_without_a_lock_keeps_the_legacy_report() {
    let (repo, base, head) = protected_repo(None);
    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    assert!(outcome.report.lock().is_none());
    let json = outcome.report.to_json_string().expect("serialize");
    assert!(!json.contains("\"lock\""), "{json}");
}

#[test]
fn protected_check_catalog_mismatch_is_incomplete_naming_both_digests() {
    let wrong = "0".repeat(64);
    let (repo, base, head) = protected_repo(Some(&wrong));
    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
    let lock = outcome.report.lock().expect("lock section present");
    assert_eq!(lock.status, "mismatch");
    assert_eq!(lock.catalog_expected.as_deref(), Some(wrong.as_str()));
    let actual = lock.catalog_actual.clone().expect("actual digest recorded");
    assert_ne!(actual, wrong);
    let reason = outcome.report.reason().expect("incomplete reason");
    assert!(reason.contains("aw-swe.lock"), "{reason}");
    assert!(reason.contains(&wrong), "{reason}");
    assert!(reason.contains(&actual), "{reason}");
}

#[test]
fn protected_check_lock_edit_at_head_is_protected_drift() {
    let expected = correct_digest();
    let repo = TempRepo::new();
    repo.write("sample.py", "VALUE = 1\n");
    for (id, text) in rule_files() {
        repo.write(&format!("rules/{id}.toml"), &text);
    }
    repo.write("tools/ruff.lock", &format!("ruff = \"{RUFF_VERSION}\"\n"));
    repo.write("aw-swe.lock", &lock_text(&expected, RUFF_VERSION));
    let base = repo.commit("base");
    repo.write("sample.py", "VALUE = 2\n");
    repo.write("aw-swe.lock", &lock_text(&expected, "0.0.1"));
    let head = repo.commit("head edits the lock");
    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    assert!(
        outcome
            .report
            .findings()
            .iter()
            .any(|f| f.rule_id == "CFG-001" && f.path == "aw-swe.lock"),
        "{:?}",
        outcome.report.findings()
    );
}

#[test]
fn attach_uses_the_observed_ruff_version_from_the_run() {
    let run = Run {
        tool: "ruff".to_string(),
        required: true,
        status: RunStatus::VersionMismatch,
        rules: vec!["F401".to_string()],
        targets: vec!["sample.py".to_string()],
        requested: Vec::new(),
        unsupported: Vec::new(),
        version: Some("0.0.0".to_string()),
        native_exit: None,
        reason: Some("probe failed".to_string()),
    };
    let outcome = crate::CheckOutcome {
        report: Report::new(
            Some("a".repeat(40)),
            Some("b".repeat(40)),
            Vec::new(),
            vec![run],
            None,
        ),
        counters: Vec::new(),
        warnings: Vec::new(),
    };
    let verification = LockVerification {
        status: "matched".to_string(),
        catalog_expected: Some("digest".to_string()),
        catalog_actual: Some("digest".to_string()),
        ruff_expected: Some("9.9.9".to_string()),
        reasons: Vec::new(),
    };
    let outcome = attach_lock_verification(outcome, Some(&verification));
    let lock = outcome.report.lock().expect("lock section present");
    assert_eq!(lock.status, "mismatch");
    assert_eq!(lock.ruff_observed.as_deref(), Some("0.0.0"));
    assert_eq!(lock.ruff_expected.as_deref(), Some("9.9.9"));
}

#[test]
fn doctor_directory_lock_statuses_drive_named_findings() {
    let repo = TempRepo::new();
    repo.write("rules/A.toml", "a = 1\n");
    repo.write("rules/B.toml", "b = 2\n");
    let inventory: Vec<crate::catalog_lock::InventoryFile> = vec![
        ("rules/A.toml".to_string(), b"a = 1\n".to_vec()),
        ("rules/B.toml".to_string(), b"b = 2\n".to_vec()),
    ];
    let expected = digest(&inventory);

    // No lock: a structured note, no finding, no new failure.
    let (result, reason) = verify_directory(&repo.root);
    assert_eq!(result.status, "not_pinned");
    assert_eq!(result.expected_digest, None);
    assert_eq!(result.snapshot_source, "directory");
    assert!(reason.is_none());

    // Correct lock: matched with both digests recorded.
    repo.write("aw-swe.lock", &lock_text(&expected, RUFF_VERSION));
    let outcome = crate::registry::doctor(&repo.root, None, None, None);
    assert_eq!(outcome.lock.status, "matched");
    assert_eq!(
        outcome.lock.expected_digest.as_deref(),
        Some(expected.as_str())
    );
    assert_eq!(
        outcome.lock.actual_digest.as_deref(),
        Some(expected.as_str())
    );
    assert!(
        !outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "lock-mismatch" || d.code == "lock-invalid"),
        "{:?}",
        outcome.diagnostics
    );

    // Tamper one inventory file: mismatch finding naming digests.
    repo.write("rules/B.toml", "b = 3\n");
    let outcome = crate::registry::doctor(&repo.root, None, None, None);
    assert_eq!(outcome.lock.status, "mismatch");
    let finding = outcome
        .diagnostics
        .iter()
        .find(|d| d.code == "lock-mismatch")
        .expect("named lock-mismatch finding");
    assert!(finding.message.contains(&expected), "{}", finding.message);
    let actual = outcome.lock.actual_digest.clone().expect("actual digest");
    assert!(finding.message.contains(&actual), "{}", finding.message);
    assert_ne!(outcome.exit_code, 0);

    // Restore: matched again. Removing a file mismatches too.
    repo.write("rules/B.toml", "b = 2\n");
    fs::remove_file(repo.root.join("rules/B.toml")).expect("remove inventory file");
    let (result, _) = verify_directory(&repo.root);
    assert_eq!(result.status, "mismatch");

    // Malformed lock: invalid finding.
    repo.write("aw-swe.lock", "[broken\n");
    let outcome = crate::registry::doctor(&repo.root, None, None, None);
    assert_eq!(outcome.lock.status, "invalid");
    assert!(
        outcome.diagnostics.iter().any(|d| d.code == "lock-invalid"),
        "{:?}",
        outcome.diagnostics
    );
}
