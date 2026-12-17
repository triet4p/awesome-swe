//! Fixture tests for `aw-swe receipt verify` checkpoint phases.
//! Each fixture is an isolated repository: the operator role is
//! played by the fixture itself (staging and committing outside
//! the verifier) after a reviewer pass binds the frozen
//! candidate. The verifier must reconcile the staged view and,
//! after the commits, the tip/ref, parent chain, per-commit
//! partitions, cumulative delta, and leftover staged delta.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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

impl Fixture {
    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.repo.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("fixture dirs");
        }
        std::fs::write(&path, bytes).expect("fixture write");
    }

    fn git(&self, args: &[&str]) -> String {
        let output = run_git(&self.repo, args);
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn commit_paths(&self, message: &str, paths: &[&str]) {
        let mut args: Vec<&str> = vec!["commit", "-qm", message, "--"];
        args.extend_from_slice(paths);
        self.git(&args);
    }

    fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn context(&self) -> Value {
        json!({
            "version": "aw-swe-receipt-context-v1",
            "work_id": "work-1",
            "attempt_id": "attempt-1",
            "repo_id": "repo-test",
            "base_oid": self.base,
            "target_ref": "refs/heads/main",
            "expected_head_oid": self.scope_oid,
            "scope": { "task": "receipttask", "oid": self.scope_oid },
            "foreign_paths": ["foreign.txt"],
        })
    }

    fn write_json(&self, name: &str, value: &Value) -> PathBuf {
        let path = self.outside.join(name);
        std::fs::write(
            &path,
            serde_json::to_string_pretty(value).expect("fixture json"),
        )
        .expect("write fixture json");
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

    fn capture(&self) -> Value {
        self.capture_with(&self.context(), "worktree", None)
    }

    fn capture_with(&self, context_value: &Value, view: &str, head: Option<&str>) -> Value {
        let context = self.write_json("capture-context.json", context_value);
        let mut args: Vec<&str> = vec![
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
        self.write_json("receipt.json", &value);
        value
    }

    fn stage_candidate(&self) {
        self.git(&[
            "add",
            "-A",
            "--",
            "src/owned.txt",
            "src/new.txt",
            "src/remove.txt",
        ]);
    }

    fn index_bytes(&self) -> Vec<u8> {
        let index_path = self
            .repo
            .join(self.git(&["rev-parse", "--git-path", "index"]));
        std::fs::read(index_path).expect("index bytes")
    }
}

fn new_fixture() -> Fixture {
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "aw-swe-receipt-checkpoint-test-{}-{unique}-{stamp}",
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
    fixture.write("src/owned.txt", b"one\n");
    fixture.write("src/other.txt", b"other\n");
    fixture.write("src/remove.txt", b"remove\n");
    fixture.write("foreign.txt", b"foreign\n");
    fixture.write("secrets/keep.txt", b"keep\n");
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

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn js(value: &str) -> String {
    serde_json::to_string(value).expect("json string")
}

fn domain_digest(domain: &[u8], payload: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(payload.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

struct Setup {
    review_path: PathBuf,
    review_digest: String,
}

/// Reviewer pass bound to a frozen receipt.
fn build_review(fixture: &Fixture, receipt: &Value) -> Setup {
    let candidate_digest = receipt["candidate_digest"].as_str().expect("digest");
    let evidence_digest = "e".repeat(64);
    let payload = format!(
        "{{\"schema\":\"aw-swe-receipt-review-v1\",\"kind\":\"review\",\
         \"work_id\":\"work-1\",\"attempt_id\":\"attempt-1\",\"assessment_id\":\"assessment-1\",\
         \"reviewer_id\":\"reviewer-1\",\"criterion_set\":[\"crit-1\"],\"candidate_digest\":{},\
         \"evidence_digest\":{},\"disposition\":\"pass\",\"report\":null}}",
        js(candidate_digest),
        js(&evidence_digest)
    );
    let review_digest = domain_digest(b"aw-swe-receipt-review-v1\0", &payload);
    let record = json!({
        "schema": "aw-swe-receipt-review-v1",
        "kind": "review",
        "work_id": "work-1",
        "attempt_id": "attempt-1",
        "assessment_id": "assessment-1",
        "reviewer_id": "reviewer-1",
        "criterion_set": ["crit-1"],
        "candidate_digest": candidate_digest,
        "evidence_digest": evidence_digest,
        "disposition": "pass",
        "report": null,
        "review_digest": review_digest,
    });
    let review_path = fixture.write_json("review.json", &record);
    Setup {
        review_path,
        review_digest,
    }
}

/// Frozen candidate plus a reviewer pass bound to it. With
/// `stage_foreign`, the declared foreign change is staged in the
/// index before capture (so capture freezes a staged record);
/// without it, the foreign change is worktree-only.
fn setup_with(fixture: &Fixture, stage_foreign: bool) -> Setup {
    fixture.write("src/owned.txt", b"candidate owned\n");
    fixture.write("src/new.txt", b"brand new\n");
    std::fs::remove_file(fixture.repo.join("src/remove.txt")).expect("remove candidate file");
    fixture.write("foreign.txt", b"foreign changed\n");
    if stage_foreign {
        fixture.git(&["add", "--", "foreign.txt"]);
    }
    let receipt = fixture.capture();
    build_review(fixture, &receipt)
}

fn setup(fixture: &Fixture) -> Setup {
    setup_with(fixture, true)
}

fn checkpoint_context(fixture: &Fixture, setup: &Setup, partitions: Value) -> Value {
    checkpoint_context_from(fixture.context(), setup, partitions)
}

fn checkpoint_context_from(mut ctx: Value, setup: &Setup, partitions: Value) -> Value {
    let obj = ctx.as_object_mut().expect("context object");
    obj.insert("operator_id".into(), json!("operator-1"));
    obj.insert("reviewer_id".into(), json!("reviewer-1"));
    obj.insert("assessment_id".into(), json!("assessment-1"));
    obj.insert("criteria".into(), json!(["crit-1"]));
    obj.insert("expected_review_digest".into(), json!(setup.review_digest));
    obj.insert("checkpoint_partitions".into(), partitions);
    ctx
}

fn verify_checkpoint(
    fixture: &Fixture,
    setup: &Setup,
    context: &Value,
    phase: &str,
    protected: Option<&Path>,
) -> (i32, Value) {
    let context_path = fixture.write_json("checkpoint-context.json", context);
    let receipt_path = fixture.outside.join("receipt.json");
    let mut args: Vec<&str> = vec![
        "receipt",
        "verify",
        "--context",
        context_path.to_str().expect("utf8 path"),
        "--receipt",
        receipt_path.to_str().expect("utf8 path"),
        "--phase",
        phase,
        "--review",
        setup.review_path.to_str().expect("utf8 path"),
        "--artifact-root",
        fixture.outside.to_str().expect("utf8 path"),
    ];
    if let Some(path) = protected {
        args.push("--protected-report");
        args.push(path.to_str().expect("utf8 path"));
    }
    fixture.run_bin(&args)
}

fn codes_with_paths(value: &Value) -> Vec<(String, String)> {
    value["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| {
            (
                f["code"].as_str().expect("code").to_string(),
                f["path"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

fn assert_finding(value: &Value, code: &str, path: &str) {
    assert_eq!(value["verdict"], "mismatch", "{value}");
    let pairs = codes_with_paths(value);
    assert!(
        pairs.iter().any(|(c, p)| c == code && p == path),
        "expected {code}@{path}, got {pairs:?} in {value}"
    );
}

fn assert_pass(code: i32, value: &Value) {
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["verdict"], "pass", "{value}");
    assert!(
        value["findings"].as_array().expect("findings").is_empty(),
        "{value}"
    );
}

fn protected_report(fixture: &Fixture, base: &str, head: &str, name: &str) -> (PathBuf, String) {
    let value = json!({
        "base": base,
        "head": head,
        "verdict": 0,
        "findings": [],
        "runs": [],
    });
    let bytes = serde_json::to_string_pretty(&value).expect("report json");
    let path = fixture.outside.join(name);
    std::fs::write(&path, &bytes).expect("write protected report");
    (path, sha256_hex(bytes.as_bytes()))
}

const SINGLE_PARTS: [&str; 3] = ["src/owned.txt", "src/new.txt", "src/remove.txt"];

#[test]
fn single_commit_pre_and_post_pass_and_are_read_only() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    let ctx = checkpoint_context(&fx, &setup, json!([]));

    let before_head = fx.git(&["rev-parse", "HEAD"]);
    let before_index = fx.index_bytes();
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "pre-checkpoint", None);
    assert_pass(code, &value);
    assert_eq!(value["phase"], "pre-checkpoint", "{value}");
    assert_eq!(value["operator_id"], "operator-1", "{value}");
    assert_eq!(value["review_digest"], setup.review_digest, "{value}");
    assert!(value["tip_oid"].is_null(), "{value}");
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), before_head);
    assert_eq!(
        fx.index_bytes(),
        before_index,
        "pre verify must not rewrite the index"
    );

    fx.commit_paths("candidate", &SINGLE_PARTS);
    let tip = fx.git(&["rev-parse", "HEAD"]);
    let mut ctx = ctx.clone();
    ctx.as_object_mut()
        .expect("context")
        .insert("expected_tip_oid".into(), json!(tip));
    let before_index = fx.index_bytes();
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_pass(code, &value);
    assert_eq!(value["phase"], "post-checkpoint", "{value}");
    assert_eq!(value["tip_oid"], tip, "{value}");
    assert_eq!(
        fx.index_bytes(),
        before_index,
        "post verify must not rewrite the index"
    );
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), tip);
}

#[test]
fn stack_partitions_pass() {
    let fx = new_fixture();
    let setup = setup(&fx);
    let ctx = checkpoint_context(
        &fx,
        &setup,
        json!([["src/new.txt"], ["src/owned.txt", "src/remove.txt"]]),
    );
    fx.stage_candidate();
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "pre-checkpoint", None);
    assert_pass(code, &value);
    fx.commit_paths("part one", &["src/new.txt"]);
    fx.commit_paths("part two", &["src/owned.txt", "src/remove.txt"]);
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_pass(code, &value);
    assert_eq!(value["tip_oid"], fx.git(&["rev-parse", "HEAD"]), "{value}");
}

#[test]
fn staged_wrong_bytes_caught_at_pre() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.write("src/owned.txt", b"wrong staged\n");
    fx.git(&["add", "--", "src/owned.txt"]);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "pre-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "bytes-changed", "src/owned.txt");
}

#[test]
fn wrong_parent_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.git(&["reset", "--soft", &fx.base]);
    fx.commit_paths("off base", &SINGLE_PARTS);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert!(
        codes_with_paths(&value)
            .iter()
            .any(|(c, _)| c == "wrong-parent"),
        "{value}"
    );
}

#[test]
fn wrong_tip_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.commit_paths("candidate", &SINGLE_PARTS);
    let mut ctx = checkpoint_context(&fx, &setup, json!([]));
    ctx.as_object_mut()
        .expect("context")
        .insert("expected_tip_oid".into(), json!(fx.base));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "wrong-tip", "");
}

#[test]
fn extra_commit_caught_despite_identical_tip_tree() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.commit_paths("candidate", &SINGLE_PARTS);
    fx.git(&["commit", "-q", "--allow-empty", "-m", "empty"]);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert!(
        codes_with_paths(&value)
            .iter()
            .any(|(c, _)| c == "extra-commit"),
        "{value}"
    );
}

#[test]
fn wrong_bytes_in_commit_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.write("src/owned.txt", b"wrong bytes\n");
    fx.commit_paths("candidate", &SINGLE_PARTS);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "bytes-changed", "src/owned.txt");
}

#[test]
fn wrong_mode_in_commit_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.git(&["restore", "--staged", "--", "foreign.txt"]);
    fx.git(&["update-index", "--chmod=+x", "--", "src/owned.txt"]);
    fx.git(&["commit", "-qm", "mode"]);
    fx.git(&["add", "--", "foreign.txt"]);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "mode-changed", "src/owned.txt");
}

#[test]
fn wrong_path_in_commit_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.write("src/other.txt", b"other tampered\n");
    fx.commit_paths(
        "candidate",
        &[
            "src/owned.txt",
            "src/new.txt",
            "src/remove.txt",
            "src/other.txt",
        ],
    );
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "partition-violation", "src/other.txt");
}

#[test]
fn unrelated_staging_lost_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.commit_paths("candidate", &SINGLE_PARTS);
    fx.git(&["restore", "--staged", "--", "foreign.txt"]);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "staged-preservation-lost", "foreign.txt");
}

#[test]
fn unrelated_staging_altered_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.commit_paths("candidate", &SINGLE_PARTS);
    fx.write("foreign.txt", b"foreign altered\n");
    fx.git(&["add", "--", "foreign.txt"]);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "foreign-changed", "foreign.txt");
}

#[test]
fn partition_violation_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    let ctx = checkpoint_context(
        &fx,
        &setup,
        json!([["src/new.txt"], ["src/owned.txt", "src/remove.txt"]]),
    );
    fx.stage_candidate();
    fx.commit_paths("part one", &["src/new.txt", "src/owned.txt"]);
    fx.commit_paths("part two", &["src/remove.txt"]);
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "partition-violation", "src/owned.txt");
}

#[test]
fn post_without_commit_is_not_committed() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert!(
        codes_with_paths(&value)
            .iter()
            .any(|(c, _)| c == "checkpoint-not-committed"),
        "{value}"
    );
}

#[test]
fn protected_report_correct_passes() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.commit_paths("candidate", &SINGLE_PARTS);
    let tip = fx.git(&["rev-parse", "HEAD"]);
    let (path, sha) = protected_report(&fx, &fx.base.clone(), &tip, "protected.json");
    let mut ctx = checkpoint_context(&fx, &setup, json!([]));
    let obj = ctx.as_object_mut().expect("context");
    obj.insert("protected_required".into(), json!(true));
    obj.insert("protected_report_sha256".into(), json!(sha));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", Some(&path));
    assert_pass(code, &value);
}

#[test]
fn protected_report_wrong_head_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.commit_paths("candidate", &SINGLE_PARTS);
    let (path, sha) = protected_report(
        &fx,
        &fx.base.clone(),
        &fx.scope_oid.clone(),
        "protected.json",
    );
    let mut ctx = checkpoint_context(&fx, &setup, json!([]));
    let obj = ctx.as_object_mut().expect("context");
    obj.insert("protected_required".into(), json!(true));
    obj.insert("protected_report_sha256".into(), json!(sha));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", Some(&path));
    assert_eq!(code, 1, "{value}");
    assert!(
        codes_with_paths(&value)
            .iter()
            .any(|(c, _)| c == "protected-head-mismatch"),
        "{value}"
    );
}

#[test]
fn protected_report_tampered_bytes_caught() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.commit_paths("candidate", &SINGLE_PARTS);
    let tip = fx.git(&["rev-parse", "HEAD"]);
    let (path, sha) = protected_report(&fx, &fx.base.clone(), &tip, "protected.json");
    let tampered = json!({
        "base": fx.base,
        "head": tip,
        "verdict": 0,
        "findings": [{"rule_id": "X-001"}],
        "runs": [],
    });
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&tampered).expect("tampered"),
    )
    .expect("rewrite");
    let mut ctx = checkpoint_context(&fx, &setup, json!([]));
    let obj = ctx.as_object_mut().expect("context");
    obj.insert("protected_required".into(), json!(true));
    obj.insert("protected_report_sha256".into(), json!(sha));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", Some(&path));
    assert_eq!(code, 1, "{value}");
    assert!(
        codes_with_paths(&value)
            .iter()
            .any(|(c, _)| c == "protected-report-digest-mismatch"),
        "{value}"
    );
}

#[test]
fn protected_required_without_head_is_incomplete() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    let mut ctx = checkpoint_context(&fx, &setup, json!([]));
    let obj = ctx.as_object_mut().expect("context");
    obj.insert("protected_required".into(), json!(true));
    obj.insert("protected_report_sha256".into(), json!("0".repeat(64)));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_eq!(code, 2, "{value}");
    assert_eq!(value["verdict"], "incomplete", "{value}");
    assert_eq!(value["incomplete_reason"], "missing-head", "{value}");
}

#[test]
fn worktree_only_foreign_without_staging_passes_preservation() {
    let fx = new_fixture();
    let setup = setup_with(&fx, false);
    let receipt: Value = serde_json::from_slice(
        &std::fs::read(fx.outside.join("receipt.json")).expect("receipt file"),
    )
    .expect("receipt json");
    assert!(
        receipt["staged_foreign"]
            .as_array()
            .expect("staged_foreign")
            .is_empty(),
        "{receipt}"
    );
    assert!(
        receipt["foreign"]
            .as_array()
            .expect("foreign")
            .iter()
            .any(|e| e["path"] == "foreign.txt"),
        "{receipt}"
    );
    fx.stage_candidate();
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "pre-checkpoint", None);
    assert_pass(code, &value);
    fx.commit_paths("candidate", &SINGLE_PARTS);
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_pass(code, &value);
}

#[test]
fn staged_foreign_removed_after_freeze_caught_at_pre() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.git(&["restore", "--staged", "--", "foreign.txt"]);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "pre-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "staged-preservation-lost", "foreign.txt");
}

#[test]
fn staged_foreign_changed_after_freeze_caught_at_pre() {
    let fx = new_fixture();
    let setup = setup(&fx);
    fx.stage_candidate();
    fx.write("foreign.txt", b"foreign staged differently\n");
    fx.git(&["add", "--", "foreign.txt"]);
    let ctx = checkpoint_context(&fx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "pre-checkpoint", None);
    assert_eq!(code, 1, "{value}");
    assert_finding(&value, "foreign-changed", "foreign.txt");
}

#[test]
fn zero_remaining_head_receipt_post_passes_without_commit() {
    let fx = new_fixture();
    fx.write("src/owned.txt", b"candidate owned\n");
    fx.write("src/new.txt", b"brand new\n");
    std::fs::remove_file(fx.repo.join("src/remove.txt")).expect("remove candidate file");
    let tip = fx.commit_all("candidate");
    let mut capture_ctx = fx.context();
    capture_ctx
        .as_object_mut()
        .expect("context")
        .insert("expected_head_oid".into(), json!(tip));
    let receipt = fx.capture_with(&capture_ctx, "head", Some(&tip.clone()));
    let setup = build_review(&fx, &receipt);
    let ctx = checkpoint_context_from(capture_ctx, &setup, json!([]));
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "pre-checkpoint", None);
    assert_pass(code, &value);
    let (code, value) = verify_checkpoint(&fx, &setup, &ctx, "post-checkpoint", None);
    assert_pass(code, &value);
    assert_eq!(value["tip_oid"], tip, "{value}");
}
