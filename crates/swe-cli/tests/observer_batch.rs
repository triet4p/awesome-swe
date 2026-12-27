use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);
const CANARY: &str = "SYNTHETIC-CANARY-DO-NOT-EMIT";

struct Fixture {
    scratch: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self::empty();
        std::fs::create_dir_all(fixture.root.join("src")).expect("fixture source directory");
        std::fs::write(
            fixture.root.join("src/lib.rs"),
            b"pub const VALUE: u8 = 1;\n",
        )
        .expect("fixture tracked file");
        git(&fixture.root, &["add", "--all"]);
        git(&fixture.root, &["commit", "--quiet", "-m", "fixture base"]);
        fixture
    }

    fn empty() -> Self {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let scratch_parent = workspace.join("target/observer-endpoint-tests");
        std::fs::create_dir_all(&scratch_parent).expect("fixture scratch parent");
        let scratch = scratch_parent.join(format!(
            "{}-{}",
            std::process::id(),
            FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&scratch).expect("unique fixture scratch directory");
        let root = scratch.join("repo");
        std::fs::create_dir(&root).expect("fixture repository directory");
        git(&root, &["init", "--quiet"]);
        git(&root, &["config", "user.name", "Observer Fixture"]);
        git(
            &root,
            &["config", "user.email", "observer-fixture@example.invalid"],
        );
        git(&root, &["config", "commit.gpgsign", "false"]);
        Self { scratch, root }
    }

    fn run_batch(&self, events: &[Value]) -> Output {
        self.run_batch_at(&self.root, events)
    }

    fn run_batch_at(&self, root: &Path, events: &[Value]) -> Output {
        let mut input =
            br#"{"protocol":"aw-swe-observer-batch/1","message_type":"batch","flush":true}"#
                .to_vec();
        input.push(b'\n');
        for event in events {
            input.extend(serde_json::to_vec(event).expect("event JSON serializes"));
            input.push(b'\n');
        }
        self.run_input_at(root, &input)
    }

    fn run_input(&self, input: &[u8]) -> Output {
        self.run_input_at(&self.root, input)
    }

    fn run_input_at(&self, root: &Path, input: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aw-swe"))
            .args(["observer", "batch", "--root"])
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("aw-swe binary starts");
        child
            .stdin
            .take()
            .expect("child stdin exists")
            .write_all(input)
            .expect("batch input is written");
        child.wait_with_output().expect("aw-swe batch finishes")
    }

    fn git_text(&self, args: &[&str]) -> String {
        git_text(&self.root, args)
    }

    fn event(&self, event_id: &str, sequence: u64, path: &str, canary: bool) -> Value {
        json!({
            "protocol": "aw-swe-observer/1",
            "message_type": "observation",
            "request_id": format!("request-{event_id}"),
            "producer_id": "fixture-producer",
            "capabilities": {
                "required": ["observer.events.v1"],
                "optional": [],
                "readiness": "ready",
                "limitations": []
            },
            "context": {
                "context_id": "fixture-context",
                "worktree": {"worktree_id": "fixture-worktree", "view": "worktree"}
            },
            "session": {
                "session_id": "fixture-session",
                "actor": {"actor_id": "fixture-actor", "role": "worker"}
            },
            "caller_binding": {"work_id": "fixture-work", "attempt_id": "attempt-1"},
            "delivery": {"delivery_id": format!("delivery-{event_id}"), "attempt": 1},
            "event": {
                "event_id": event_id,
                "sequence": sequence,
                "generation": 1,
                "kind": "files_changed",
                "path_hints": [path],
                "completeness": "complete"
            },
            "snapshot": {
                "generation": 1,
                "state": "available",
                "head_ref": self.git_text(&["symbolic-ref", "HEAD"]),
                "head_oid": self.git_text(&["rev-parse", "HEAD"]),
                "index_oid": self.index_oid(),
                "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "read_scope": {"kind": "path_set", "paths": [path], "completeness": "complete"}
            },
            "extensions": if canary { json!({"example.sensitive_note": CANARY}) } else { json!({}) }
        })
    }

    fn index_oid(&self) -> String {
        let index_path = self.git_text(&["rev-parse", "--git-path", "index"]);
        let path = self.root.join(index_path);
        let bytes = std::fs::read(path).expect("fixture index bytes");
        let mut child = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["hash-object", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("git hash-object starts");
        child
            .stdin
            .take()
            .expect("git hash-object stdin exists")
            .write_all(&bytes)
            .expect("index bytes are hashed");
        let output = child.wait_with_output().expect("git hash-object finishes");
        assert!(output.status.success(), "git hash-object failed");
        String::from_utf8(output.stdout)
            .expect("index object id is utf8")
            .trim()
            .to_string()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

#[test]
fn real_binary_reconciles_bursts_and_fresh_git_across_process_restarts() {
    let fixture = Fixture::new();
    let first = fixture.run_batch(&[
        fixture.event("one", 1, "src/lib.rs", true),
        fixture.event("one", 1, "src/lib.rs", true),
        fixture.event("one", 1, "src/conflict.rs", false),
        fixture.event("two", 2, "src/other.rs", false),
    ]);
    assert_eq!(
        first.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first_text = String::from_utf8(first.stdout).expect("observer output is utf8");
    let first_report: Value = serde_json::from_str(&first_text).expect("observer result is JSON");
    assert_eq!(first_report["protocol"], "aw-swe-observer-batch/1");
    assert_eq!(first_report["flush"], true);
    assert_eq!(first_report["git_observation_status"], "freshly_reconciled");
    assert_eq!(first_report["continuity_status"], "unknown");
    assert_eq!(first_report["gap_reason"], "history_unavailable");
    assert_eq!(first_report["events"][0]["source"], "observer_event");
    assert_eq!(first_report["events"][0]["view"], "worktree");
    assert_eq!(first_report["events"][0]["intent"], "files_changed");
    assert_eq!(first_report["events"][0]["delivery_result"], "recorded");
    assert_eq!(
        first_report["events"][0]["reported_git_identity"],
        "matches"
    );
    assert_eq!(first_report["events"][1]["delivery_result"], "duplicate");
    assert_eq!(
        first_report["events"][2]["delivery_result"],
        "conflict_requires_reconciliation"
    );
    assert_eq!(first_report["events"][3]["delivery_result"], "recorded");
    assert!(
        first_report["reconciliation_reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason == "conflicting_duplicate")
    );
    assert_eq!(first_report["dirty_hint_count"], 2);
    assert_eq!(
        first_report["git"]["head_oid"],
        fixture.git_text(&["rev-parse", "HEAD"])
    );
    assert_eq!(first_report["git"]["index_oid"], fixture.index_oid());
    assert_eq!(view_entry_count(&first_report, "worktree"), 1);
    assert_eq!(
        fixture.git_text(&["ls-files", "--stage"]).lines().count(),
        1
    );
    assert!(!first_text.contains(CANARY));
    assert!(!first_text.contains("src/lib.rs"));
    assert!(!first_text.contains("src/other.rs"));
    assert!(!first_text.contains("src/conflict.rs"));
    assert!(!first_text.contains("fixture-producer"));
    assert!(!first_text.contains("completion"));
    assert_eq!(first_report["events"][0]["wait_state"], "not_reported");

    let first_worktree_digest = view_digest(&first_report, "worktree");
    let first_root_fingerprint = first_report["git"]["root_fingerprint"].as_str().unwrap();
    let linked_root = fixture.scratch.join("linked");
    git(
        &fixture.root,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "observer-linked",
            linked_root.to_str().expect("fixture path is utf8"),
        ],
    );
    let linked_result = fixture.run_batch_at(&linked_root, &[]);
    assert_eq!(linked_result.status.code(), Some(0));
    let linked_report: Value =
        serde_json::from_slice(&linked_result.stdout).expect("linked result is JSON");
    assert_ne!(
        linked_report["git"]["root_fingerprint"].as_str(),
        Some(first_root_fingerprint)
    );
    assert_ne!(
        linked_report["git"]["head_ref_fingerprint"],
        first_report["git"]["head_ref_fingerprint"]
    );
    assert_eq!(linked_report["events"].as_array().unwrap().len(), 0);
    assert_eq!(linked_report["continuity_status"], "unknown");

    std::fs::write(
        fixture.root.join("src/lib.rs"),
        b"pub const VALUE: u8 = 2;\\n",
    )
    .expect("external shell edit changes worktree only");
    let no_event_restart = fixture.run_batch(&[]);
    assert_eq!(no_event_restart.status.code(), Some(0));
    assert!(no_event_restart.stderr.is_empty());
    let restart_text = String::from_utf8(no_event_restart.stdout).expect("observer output is utf8");
    let restart_report: Value =
        serde_json::from_str(&restart_text).expect("restart result is JSON");
    assert_eq!(restart_report["events"].as_array().unwrap().len(), 0);
    assert_eq!(
        restart_report["git"]["head_oid"],
        fixture.git_text(&["rev-parse", "HEAD"])
    );
    assert_eq!(restart_report["git"]["index_oid"], fixture.index_oid());
    assert_eq!(
        restart_report["git"]["root_fingerprint"],
        first_root_fingerprint
    );
    assert_ne!(
        view_digest(&restart_report, "worktree"),
        first_worktree_digest
    );
    assert!(
        restart_report["reconciliation_reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason == "history_unavailable")
    );
    assert!(!restart_text.contains(CANARY));

    let stale_events = [
        fixture.event("four", 4, "src/lib.rs", false),
        fixture.event("six", 6, "src/missing.rs", false),
        fixture.event("five", 5, "src/late.rs", false),
    ];
    git(
        &fixture.root,
        &["checkout", "--quiet", "-b", "observer-next"],
    );
    let late_batch = fixture.run_batch(&stale_events);
    assert_eq!(late_batch.status.code(), Some(0));
    let late_text = String::from_utf8(late_batch.stdout).expect("observer output is utf8");
    let late_report: Value = serde_json::from_str(&late_text).expect("late result is JSON");
    let reasons = late_report["reconciliation_reasons"].as_array().unwrap();
    assert!(reasons.iter().any(|reason| reason == "sequence_gap"));
    assert!(reasons.iter().any(|reason| reason == "late_event"));
    assert!(reasons.iter().any(|reason| reason == "history_unavailable"));
    assert!(
        reasons
            .iter()
            .any(|reason| reason == "reported_snapshot_drift")
    );
    assert_eq!(late_report["events"][0]["reported_git_identity"], "drift");
    assert_eq!(late_report["events"][2]["delivery_result"], "recorded");
    assert!(!late_text.contains("src/missing.rs"));
    assert!(!late_text.contains("completion"));
    assert!(!fixture.root.join(".aw-swe-observer-state").exists());
}

#[test]
fn invalid_or_oversized_batch_diagnostics_do_not_echo_input() {
    let fixture = Fixture::new();
    let invalid = format!(
        "{{\"protocol\":\"aw-swe-observer-batch/1\",\"message_type\":\"batch\",\"flush\":true}}\n{{\"protocol\":\"{CANARY}\"}}\n"
    );
    let invalid_result = fixture.run_input(invalid.as_bytes());
    assert_eq!(invalid_result.status.code(), Some(2));
    assert!(invalid_result.stdout.is_empty());
    let invalid_stderr = String::from_utf8(invalid_result.stderr).expect("diagnostic is utf8");
    assert!(invalid_stderr.contains("invalid observer batch input"));
    assert!(!invalid_stderr.contains(CANARY));

    let oversized = vec![b'x'; 4 * 1_024 * 1_024 + 1];
    let oversized_result = fixture.run_input(&oversized);
    assert_eq!(oversized_result.status.code(), Some(2));
    assert!(oversized_result.stdout.is_empty());
    let oversized_stderr = String::from_utf8(oversized_result.stderr).expect("diagnostic is utf8");
    assert!(oversized_stderr.contains("input byte limit"));
    assert!(!oversized_stderr.contains(CANARY));

    let boundary_event = fixture.event("bounded", 1, "src/lib.rs", false);
    let max_batch = vec![boundary_event.clone(); 128];
    let max_result = fixture.run_batch(&max_batch);
    assert_eq!(max_result.status.code(), Some(0));
    assert!(max_result.stdout.len() < 128 * 1_024);
    let excessive_batch = vec![boundary_event; 129];
    let excessive_result = fixture.run_batch(&excessive_batch);
    assert_eq!(excessive_result.status.code(), Some(2));
    assert!(excessive_result.stdout.is_empty());
}

#[test]
fn legacy_audit_undefined_fixture_keeps_v1_report_and_exit() {
    let fixture = Fixture::empty();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let base_sample =
        manifest.join("../../fixtures/baseline-replay/audit-undefined/base/sample.py");
    let head_sample =
        manifest.join("../../fixtures/baseline-replay/audit-undefined/head/sample.py");
    let base_bytes = std::fs::read(base_sample).expect("base fixture bytes");
    let head_bytes = std::fs::read(head_sample).expect("head fixture bytes");
    assert_ne!(
        base_bytes, head_bytes,
        "baseline audit fixture must change the source file"
    );
    std::fs::write(fixture.root.join("sample.py"), &base_bytes).expect("base fixture copied");
    let catalog = Command::new(env!("CARGO_BIN_EXE_aw-swe"))
        .args(["catalog", "init", "--root"])
        .arg(&fixture.root)
        .args(["--only", "SUP-001,SUP-003,CFG-002", "--json"])
        .output()
        .expect("catalog init starts");
    assert_eq!(
        catalog.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&catalog.stderr)
    );
    git(&fixture.root, &["add", "--all"]);
    git(&fixture.root, &["commit", "--quiet", "-m", "fixture base"]);
    let base = fixture.git_text(&["rev-parse", "HEAD"]);
    std::fs::write(fixture.root.join("sample.py"), &head_bytes).expect("head fixture copied");
    git(&fixture.root, &["add", "--all"]);
    git(&fixture.root, &["commit", "--quiet", "-m", "fixture head"]);
    let head = fixture.git_text(&["rev-parse", "HEAD"]);

    let output = Command::new(env!("CARGO_BIN_EXE_aw-swe"))
        .args([
            "audit",
            "--metrics",
            "--changed",
            &base,
            "--head",
            &head,
            "--json",
        ])
        .current_dir(&fixture.root)
        .output()
        .expect("legacy audit starts");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("legacy audit JSON");
    assert_eq!(report["report_only"], true);
    assert_eq!(report["change_surface"]["state"], "undefined");
    assert!(
        report["change_surface"]["reason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty())
    );
    let undefined_coupling = report["coupling"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["state"] == "undefined" && row["reason"].as_str().is_some())
        .count();
    assert_eq!(undefined_coupling, 2);
}

fn view_entry_count(report: &Value, view: &str) -> usize {
    report["git"]["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["view"] == view)
        .unwrap()["entry_count"]
        .as_u64()
        .unwrap() as usize
}

fn view_digest<'a>(report: &'a Value, view: &str) -> &'a str {
    report["git"]["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["view"] == view)
        .unwrap()["entries_sha256"]
        .as_str()
        .unwrap()
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("git command starts");
    assert!(
        output.status.success(),
        "git {:?} exited {:?}\\nstdout: {}\\nstderr: {}",
        args,
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git_text(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("git oracle command starts");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("Git oracle output is UTF-8")
        .trim()
        .to_string()
}
