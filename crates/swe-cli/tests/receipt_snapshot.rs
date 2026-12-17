//! Fixture tests for `aw-swe receipt capture|verify` (candidate
//! phase). Every fixture is an isolated temporary repository with a
//! committed base, an approved scope commit on top, and the context
//! and receipt files kept outside the worktree. Each mutation branch
//! runs in its own fixture and must be caught with its distinct
//! reason code, never exit 0.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    outside: PathBuf,
    base: String,
    scope_oid: String,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git_env(command: &mut Command) {
    command.env("GIT_CONFIG_NOSYSTEM", "1");
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z");
    command.env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z");
}

fn run_git(dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    git_env(&mut command);
    command.output().expect("git must run")
}

fn git_text(dir: &Path, args: &[&str]) -> String {
    let output = run_git(dir, args);
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn git_bytes(dir: &Path, args: &[&str]) -> Vec<u8> {
    let output = run_git(dir, args);
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

impl Fixture {
    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.repo.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("fixture dirs");
        }
        std::fs::write(&path, bytes).expect("fixture write");
    }

    fn git(&self, args: &[&str]) -> String {
        git_text(&self.repo, args).trim().to_string()
    }

    fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn context(&self, foreign_paths: &[&str]) -> Value {
        json!({
            "version": "aw-swe-receipt-context-v1",
            "work_id": "work-1",
            "attempt_id": "attempt-1",
            "repo_id": "repo-test",
            "base_oid": self.base,
            "target_ref": "refs/heads/main",
            "expected_head_oid": self.scope_oid,
            "scope": { "task": "receipttask", "oid": self.scope_oid },
            "foreign_paths": foreign_paths,
        })
    }

    fn write_context(&self, name: &str, value: &Value) -> PathBuf {
        let path = self.outside.join(name);
        std::fs::write(
            &path,
            serde_json::to_string_pretty(value).expect("context json"),
        )
        .expect("write context");
        path
    }

    fn run_bin(&self, args: &[&str]) -> (i32, Value) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aw-swe"));
        command.current_dir(&self.repo).args(args);
        git_env(&mut command);
        let output = command.output().expect("aw-swe must run");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let value = serde_json::from_str(&stdout).unwrap_or_else(|err| {
            panic!(
                "aw-swe {args:?} stdout is not JSON ({err}): {stdout} stderr: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
        (output.status.code().unwrap_or(-1), value)
    }

    fn capture(&self, receipt_name: &str, view: &str, head: Option<&str>) -> Value {
        let context = self.write_context("context.json", &self.context(&[]));
        let mut args = vec![
            "receipt",
            "capture",
            "--context",
            context.to_str().expect("utf8 path"),
            "--view",
            view,
        ];
        if let Some(head) = head {
            args.push("--head");
            args.push(head);
        }
        let (code, value) = self.run_bin(&args);
        assert_eq!(code, 0, "capture failed: {value}");
        let path = self.outside.join(receipt_name);
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&value).expect("receipt json"),
        )
        .expect("write receipt");
        value
    }

    fn capture_with_context(&self, receipt_name: &str, context_path: &Path, view: &str) -> Value {
        let (code, value) = self.run_bin(&[
            "receipt",
            "capture",
            "--context",
            context_path.to_str().expect("utf8 path"),
            "--view",
            view,
        ]);
        assert_eq!(code, 0, "capture failed: {value}");
        let path = self.outside.join(receipt_name);
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&value).expect("receipt json"),
        )
        .expect("write receipt");
        value
    }

    fn verify(&self, receipt_name: &str, context_path: &Path) -> (i32, Value) {
        self.run_bin(&[
            "receipt",
            "verify",
            "--context",
            context_path.to_str().expect("utf8 path"),
            "--receipt",
            self.outside.join(receipt_name).to_str().expect("utf8 path"),
            "--phase",
            "candidate",
        ])
    }

    fn verify_ok(&self, receipt_name: &str) {
        let context = self.write_context("context.json", &self.context(&[]));
        let (code, value) = self.verify(receipt_name, &context);
        assert_eq!(code, 0, "verify must pass: {value}");
        assert_eq!(value["verdict"], "pass", "{value}");
    }
}

/// Build a fixture: base commit P, then an approved scope commit S
/// adding the manifest whose `base` is P. HEAD is S at return.
fn new_fixture(attributes: Option<&str>) -> Fixture {
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "aw-swe-receipt-test-{}-{unique}-{stamp}",
        std::process::id()
    ));
    let repo = root.join("repo");
    let outside = root.join("outside");
    std::fs::create_dir_all(&repo).expect("repo dir");
    std::fs::create_dir_all(&outside).expect("outside dir");
    let mut fixture = Fixture {
        root,
        repo,
        outside,
        base: String::new(),
        scope_oid: String::new(),
    };
    fixture.git(&["init", "-q", "-b", "main"]);
    fixture.git(&["config", "user.email", "receipt@test.invalid"]);
    fixture.git(&["config", "user.name", "Receipt Test"]);
    fixture.git(&["config", "commit.gpgsign", "false"]);
    fixture.git(&["config", "core.autocrlf", "false"]);
    fixture.write("plan.md", b"# Plan\n\n## Task\n\nbody\n");
    fixture.write("src/owned.txt", b"one\r\ntwo\r\n");
    fixture.write("src/other.txt", b"other\n");
    fixture.write("src/remove.txt", b"remove\n");
    fixture.write("foreign.txt", b"foreign\n");
    fixture.write("secrets/keep.txt", b"keep\n");
    fixture.write(".gitignore", b"*.log\nsrc/ignored-new.txt\n");
    if let Some(text) = attributes {
        fixture.write(".gitattributes", text.as_bytes());
    }
    let base = fixture.commit_all("base");
    let manifest = format!(
        "task = \"receipttask\"\nbase = \"{base}\"\ncreated_at = \"2026-01-01T00:00:00Z\"\n\
         plan = \"plan.md\"\nsection = \"Task\"\nplan_hash = \"{hash}\"\n\
         allow = [\"src/**\", \".swe/scope/receipttask.toml\"]\nforbid = [\"secrets/**\"]\n",
        hash = "0".repeat(64)
    );
    fixture.write(".swe/scope/receipttask.toml", manifest.as_bytes());
    let scope_oid = fixture.commit_all("scope");
    fixture.base = base;
    fixture.scope_oid = scope_oid;
    fixture
}

fn entry<'a>(receipt: &'a Value, section: &str, path: &str) -> &'a Value {
    receipt[section]
        .as_array()
        .expect("section array")
        .iter()
        .find(|e| e["path"] == path)
        .unwrap_or_else(|| panic!("no {section} entry for {path}: {receipt}"))
}

fn codes(value: &Value) -> Vec<String> {
    value["findings"]
        .as_array()
        .expect("findings array")
        .iter()
        .map(|f| f["code"].as_str().expect("code").to_string())
        .collect()
}

fn assert_mismatch(value: &Value, code: &str, path: &str) {
    assert_eq!(value["verdict"], "mismatch", "{value}");
    let pairs: Vec<(String, String)> = value["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| {
            (
                f["code"].as_str().expect("code").to_string(),
                f["path"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert!(
        pairs.iter().any(|(c, p)| c == code && p == path),
        "expected finding {code}@{path}, got {pairs:?} in {value}"
    );
}

#[test]
fn worktree_capture_verifies_without_drift_and_is_read_only() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"one changed\r\ntwo\r\n");
    fx.write("src/new.txt", b"brand new\n");

    let index_path = fx.repo.join(fx.git(&["rev-parse", "--git-path", "index"]));
    let before_head = fx.git(&["rev-parse", "HEAD"]);
    let before_ref = fx.git(&["symbolic-ref", "HEAD"]);
    let before_index = std::fs::read(&index_path).expect("index bytes");
    let before_owned = std::fs::read(fx.repo.join("src/owned.txt")).expect("owned bytes");
    let before_worktree = snapshot_worktree(&fx.repo);

    let receipt = fx.capture("receipt.json", "worktree", None);
    assert_eq!(receipt["schema"], "aw-swe-receipt-v1");
    assert_eq!(
        entry(&receipt, "inventory", "src/owned.txt")["status"],
        "modify"
    );
    assert_eq!(entry(&receipt, "inventory", "src/new.txt")["status"], "add");
    assert!(receipt["foreign"].as_array().expect("foreign").is_empty());

    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["verdict"], "pass", "{value}");
    assert!(value["findings"].as_array().expect("findings").is_empty());

    assert_eq!(fx.git(&["rev-parse", "HEAD"]), before_head);
    assert_eq!(fx.git(&["symbolic-ref", "HEAD"]), before_ref);
    assert_eq!(
        std::fs::read(&index_path).expect("index bytes after"),
        before_index,
        "receipt calls must not rewrite the index file"
    );
    assert_eq!(
        std::fs::read(fx.repo.join("src/owned.txt")).expect("owned bytes after"),
        before_owned
    );
    assert_eq!(
        snapshot_worktree(&fx.repo),
        before_worktree,
        "receipt calls must not modify any worktree file"
    );
}

#[test]
fn bytes_changed_after_freeze_is_caught() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\r\n");
    fx.capture("receipt.json", "worktree", None);
    fx.verify_ok("receipt.json");
    fx.write("src/owned.txt", b"v3\r\n");
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "bytes-changed", "src/owned.txt");
}

#[test]
fn mode_changed_in_index_view_is_caught() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.write("src/new.txt", b"new\n");
    fx.git(&["add", "--", "src/owned.txt", "src/new.txt"]);
    fx.capture("receipt.json", "index", None);
    fx.verify_ok("receipt.json");
    fx.git(&["update-index", "--chmod=+x", "--", "src/owned.txt"]);
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "mode-changed", "src/owned.txt");
}

#[test]
fn new_file_dropped_from_view_is_caught() {
    let fx = new_fixture(None);
    fx.write("src/new.txt", b"new\n");
    fx.capture("receipt.json", "worktree", None);
    fx.verify_ok("receipt.json");
    std::fs::remove_file(fx.repo.join("src/new.txt")).expect("remove new file");
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "missing-from-view", "src/new.txt");
}

#[test]
fn deletion_is_frozen_as_tombstone_and_verifies() {
    let fx = new_fixture(None);
    std::fs::remove_file(fx.repo.join("src/remove.txt")).expect("remove tracked file");
    let receipt = fx.capture("receipt.json", "worktree", None);
    let tombstone = entry(&receipt, "inventory", "src/remove.txt");
    assert_eq!(tombstone["status"], "delete");
    assert!(tombstone["mode"].is_null(), "{tombstone}");
    assert!(tombstone["sha256"].is_null(), "{tombstone}");
    assert_eq!(tombstone["base_mode"], "100644");
    fx.verify_ok("receipt.json");
}

#[test]
fn ignored_in_scope_new_file_is_captured_and_change_detected() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.write("src/ignored-new.txt", b"ignored but in scope\n");
    let receipt = fx.capture("receipt.json", "worktree", None);
    assert_eq!(
        entry(&receipt, "inventory", "src/ignored-new.txt")["status"],
        "add",
        "{receipt}"
    );
    fx.verify_ok("receipt.json");
    fx.write("src/ignored-new.txt", b"changed after freeze\n");
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "bytes-changed", "src/ignored-new.txt");
}

#[test]
fn ignored_out_of_scope_file_never_enters_candidate_or_foreign() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.write("noise.log", b"ignored noise\n");
    let receipt = fx.capture("receipt.json", "worktree", None);
    assert!(
        receipt["inventory"]
            .as_array()
            .expect("inventory")
            .iter()
            .all(|e| e["path"] != "noise.log"),
        "{receipt}"
    );
    assert!(
        receipt["foreign"]
            .as_array()
            .expect("foreign")
            .iter()
            .all(|e| e["path"] != "noise.log"),
        "{receipt}"
    );
    fx.verify_ok("receipt.json");
    fx.write("noise.log", b"noise changed\n");
    fx.verify_ok("receipt.json");
}

#[test]
fn out_of_scope_tracked_modification_is_foreign_delta() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.capture("receipt.json", "worktree", None);
    fx.verify_ok("receipt.json");
    fx.write("foreign.txt", b"tampered\n");
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "foreign-delta", "foreign.txt");
}

#[test]
fn undeclared_foreign_frozen_at_capture_still_fails_verify() {
    let fx = new_fixture(None);
    fx.write("foreign.txt", b"pre-existing foreign work\n");
    fx.capture("receipt.json", "worktree", None);
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "foreign-delta", "foreign.txt");
}

#[test]
fn out_of_scope_untracked_file_is_foreign_delta() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.capture("receipt.json", "worktree", None);
    fx.verify_ok("receipt.json");
    fx.write("stray.txt", b"stray\n");
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "foreign-delta", "stray.txt");
}

#[test]
fn unrelated_staged_diff_without_grant_is_foreign_delta() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.git(&["add", "--", "src/owned.txt"]);
    fx.capture("receipt.json", "index", None);
    fx.verify_ok("receipt.json");
    fx.write("foreign.txt", b"staged foreign\n");
    fx.git(&["add", "--", "foreign.txt"]);
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "foreign-delta", "foreign.txt");
}

#[test]
fn new_in_scope_file_after_freeze_is_unexpected() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.capture("receipt.json", "worktree", None);
    fx.verify_ok("receipt.json");
    fx.write("src/later.txt", b"later\n");
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "unexpected-in-view", "src/later.txt");
}

#[test]
fn forbidden_path_delta_is_caught_distinctly() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.capture("receipt.json", "worktree", None);
    fx.verify_ok("receipt.json");
    fx.write("secrets/new.txt", b"evil\n");
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "forbidden-delta", "secrets/new.txt");
}

#[test]
fn stale_receipt_replayed_into_new_context_is_context_mismatch() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.capture("receipt.json", "worktree", None);
    fx.verify_ok("receipt.json");

    let mut by_attempt = fx.context(&[]);
    by_attempt["attempt_id"] = json!("attempt-2");
    let mut by_base = fx.context(&[]);
    by_base["base_oid"] = json!(fx.scope_oid);
    let mut by_tip = fx.context(&[]);
    by_tip["expected_head_oid"] = json!(fx.base);
    let mut by_scope = fx.context(&[]);
    by_scope["scope"]["oid"] = json!(fx.base);

    for (name, mutated) in [
        ("attempt.json", by_attempt),
        ("base.json", by_base),
        ("tip.json", by_tip),
        ("scope.json", by_scope),
    ] {
        let context = fx.write_context(name, &mutated);
        let (code, value) = fx.verify("receipt.json", &context);
        assert_eq!(code, 1, "{name}: {value}");
        assert!(
            codes(&value).iter().any(|c| c == "context-mismatch"),
            "{name}: {value}"
        );
    }
}

#[test]
fn declared_foreign_allowance_stays_out_of_candidate_and_passes() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.write("foreign.txt", b"declared foreign work\n");
    let context = fx.write_context("context.json", &fx.context(&["foreign.txt"]));
    let receipt = fx.capture_with_context("receipt.json", &context, "worktree");
    assert!(
        receipt["inventory"]
            .as_array()
            .expect("inventory")
            .iter()
            .all(|e| e["path"] != "foreign.txt"),
        "declared foreign delta must not enter the candidate: {receipt}"
    );
    let foreign = entry(&receipt, "foreign", "foreign.txt");
    assert_eq!(foreign["allowed"], true);
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["verdict"], "pass", "{value}");
}

#[test]
fn declared_foreign_change_after_freeze_is_caught() {
    let fx = new_fixture(None);
    fx.write("foreign.txt", b"declared v1\n");
    let context = fx.write_context("context.json", &fx.context(&["foreign.txt"]));
    fx.capture_with_context("receipt.json", &context, "worktree");
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 0, "{value}");
    fx.write("foreign.txt", b"declared v2\n");
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert_mismatch(&value, "bytes-changed", "foreign.txt");
}

#[test]
fn staging_normalization_is_detected_despite_same_path() {
    let fx = new_fixture(Some("*.txt text\n"));
    fx.write("src/owned.txt", b"one changed\r\ntwo\r\n");
    fx.write("src/new.txt", b"new\r\nlines\r\n");

    let worktree_receipt = fx.capture("receipt-worktree.json", "worktree", None);
    let raw_sha = entry(&worktree_receipt, "inventory", "src/owned.txt")["sha256"]
        .as_str()
        .expect("raw sha")
        .to_string();

    // Controlled attrs (*.txt text) plus autocrlf=true normalize
    // CRLF to LF in the staged blobs.
    fx.git(&[
        "-c",
        "core.autocrlf=true",
        "add",
        "--",
        "src/owned.txt",
        "src/new.txt",
    ]);
    let staged = git_bytes(&fx.repo, &["cat-file", "blob", ":src/owned.txt"]);
    assert_eq!(
        staged, b"one changed\ntwo\n",
        "fixture premise: staged blob is LF"
    );

    let index_receipt = fx.capture("receipt-index.json", "index", None);
    let staged_sha = entry(&index_receipt, "inventory", "src/owned.txt")["sha256"]
        .as_str()
        .expect("staged sha")
        .to_string();
    assert_ne!(
        staged_sha, raw_sha,
        "normalized staged bytes must not hash as the raw worktree bytes"
    );

    // Each view verifies against its own frozen bytes; the two views
    // are never conflated.
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt-index.json", &context);
    assert_eq!(code, 0, "{value}");
    let (code, value) = fx.verify("receipt-worktree.json", &context);
    assert_eq!(code, 0, "{value}");
}

#[test]
fn staging_that_preserves_bytes_compares_equal() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"one changed\r\ntwo\r\n");
    fx.write("src/new.txt", b"new\r\nlines\r\n");
    fx.git(&[
        "-c",
        "core.autocrlf=false",
        "add",
        "--",
        "src/owned.txt",
        "src/new.txt",
    ]);
    let staged = git_bytes(&fx.repo, &["cat-file", "blob", ":src/owned.txt"]);
    assert_eq!(
        staged, b"one changed\r\ntwo\r\n",
        "fixture premise: bytes preserved"
    );

    let worktree_receipt = fx.capture("receipt-worktree.json", "worktree", None);
    let index_receipt = fx.capture("receipt-index.json", "index", None);
    for path in ["src/owned.txt", "src/new.txt"] {
        assert_eq!(
            entry(&index_receipt, "inventory", path)["sha256"],
            entry(&worktree_receipt, "inventory", path)["sha256"],
            "{path} must hash identically when staging preserves bytes"
        );
    }
    fx.verify_ok("receipt-index.json");
}

#[test]
fn head_view_capture_verifies() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.write("src/new.txt", b"new\n");
    let head = fx.commit_all("candidate");
    // The context must expect the committed tip at capture time.
    let mut ctx = fx.context(&[]);
    ctx["expected_head_oid"] = json!(head);
    let context = fx.write_context("context-head.json", &ctx);
    let (code_cap, receipt) = {
        let path = context.to_str().expect("utf8 path");
        fx.run_bin(&[
            "receipt",
            "capture",
            "--context",
            path,
            "--view",
            "head",
            "--head",
            &head,
        ])
    };
    assert_eq!(code_cap, 0, "{receipt}");
    std::fs::write(
        fx.outside.join("receipt.json"),
        serde_json::to_string_pretty(&receipt).expect("receipt json"),
    )
    .expect("write receipt");
    assert_eq!(receipt["head_oid"], head);
    assert_eq!(receipt["view"], "head");
    assert_eq!(
        entry(&receipt, "inventory", "src/owned.txt")["status"],
        "modify"
    );
    assert_eq!(entry(&receipt, "inventory", "src/new.txt")["status"], "add");

    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["verdict"], "pass", "{value}");
}

#[test]
fn tampered_receipt_fails_its_own_digest() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    let receipt = fx.capture("receipt.json", "worktree", None);
    let mut text = serde_json::to_string(&receipt).expect("receipt json");
    let owned_sha = entry(&receipt, "inventory", "src/owned.txt")["sha256"]
        .as_str()
        .expect("sha")
        .to_string();
    let flipped = format!(
        "{}{}",
        if owned_sha.starts_with('0') { "1" } else { "0" },
        &owned_sha[1..]
    );
    text = text.replacen(&owned_sha, &flipped, 1);
    std::fs::write(fx.outside.join("receipt.json"), text).expect("write tampered receipt");
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.verify("receipt.json", &context);
    assert_eq!(code, 1, "{value}");
    assert!(
        codes(&value).iter().any(|c| c == "receipt-digest-mismatch"),
        "{value}"
    );
}

#[test]
fn checkpoint_phase_without_operator_context_is_incomplete() {
    let fx = new_fixture(None);
    fx.write("src/owned.txt", b"v2\n");
    fx.capture("receipt.json", "worktree", None);
    let context = fx.write_context("context.json", &fx.context(&[]));
    let (code, value) = fx.run_bin(&[
        "receipt",
        "verify",
        "--context",
        context.to_str().expect("utf8 path"),
        "--receipt",
        fx.outside.join("receipt.json").to_str().expect("utf8 path"),
        "--phase",
        "pre-checkpoint",
    ]);
    assert_eq!(code, 2, "{value}");
    assert_eq!(value["verdict"], "incomplete", "{value}");
    assert_eq!(value["incomplete_reason"], "missing-operator", "{value}");
}

#[test]
fn invalid_context_is_incomplete() {
    let fx = new_fixture(None);
    let mut bad = fx.context(&[]);
    bad.as_object_mut().expect("object").remove("attempt_id");
    let context = fx.write_context("bad.json", &bad);
    let (code, value) = fx.run_bin(&[
        "receipt",
        "capture",
        "--context",
        context.to_str().expect("utf8 path"),
        "--view",
        "worktree",
    ]);
    assert_eq!(code, 2, "{value}");
    assert_eq!(value["verdict"], "incomplete", "{value}");

    let mut wrong_version = fx.context(&[]);
    wrong_version["version"] = json!("aw-swe-receipt-context-v99");
    let context = fx.write_context("bad2.json", &wrong_version);
    let (code, value) = fx.run_bin(&[
        "receipt",
        "capture",
        "--context",
        context.to_str().expect("utf8 path"),
        "--view",
        "worktree",
    ]);
    assert_eq!(code, 2, "{value}");
    assert_eq!(value["reason"], "unsupported-context-version", "{value}");
}

fn snapshot_worktree(repo: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, prefix: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("dir entry"))
            .collect();
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let path = entry.path();
            let relative = path.strip_prefix(prefix).expect("relative").to_path_buf();
            if relative.starts_with(".git") {
                continue;
            }
            let key = relative.display().to_string().replace('\\', "/");
            if path.is_dir() {
                out.insert(format!("{key}/"), Vec::new());
                walk(&path, prefix, out);
            } else {
                out.insert(key, std::fs::read(&path).expect("read file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(repo, repo, &mut out);
    out
}
