//! Fixture tests for `aw-swe receipt verify --phase review`. Each
//! fixture is an isolated repository with a frozen candidate,
//! evidence records bound to its digest and to exact report
//! bytes under a caller artifact root, and a reviewer record
//! bound to the exact evidence set. Digests here are computed
//! from handwritten canonical payloads, independent of the
//! production encoder. Each tamper branch must fail non-zero
//! with its own reason code, never exit 0.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static COUNTER: AtomicU64 = AtomicU64::new(0);

const CRIT_1_REPORT: &[u8] = b"crit-1 report bytes\n";
const CRIT_2_REPORT: &[u8] = b"crit-2 report bytes\n";
const REVIEW_REPORT: &[u8] = b"review report bytes\n";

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
        assert!(output.status.success(), "git {args:?} failed");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn artifacts(&self) -> PathBuf {
        self.outside.join("artifacts")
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
            "foreign_paths": [],
            "criteria": ["crit-1", "crit-2"],
            "required_evidence": [
                { "criterion_id": "crit-1", "check": "cargo-test" },
                { "criterion_id": "crit-2", "check": "docs-check" },
            ],
            "reviewer_id": "reviewer-1",
            "assessment_id": "assessment-1",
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

    fn write_context(&self, name: &str, value: &Value) -> PathBuf {
        self.write_json(name, value)
    }

    fn run_bin_in(&self, cwd: &Path, args: &[&str]) -> (i32, Value) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aw-swe"));
        command.current_dir(cwd).args(args);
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

    fn run_bin(&self, args: &[&str]) -> (i32, Value) {
        self.run_bin_in(&self.repo, args)
    }

    fn capture(&self, receipt_name: &str, context_path: &Path) -> Value {
        let (code, value) = self.run_bin(&[
            "receipt",
            "capture",
            "--context",
            context_path.to_str().expect("utf8 path"),
            "--view",
            "worktree",
        ]);
        assert_eq!(code, 0, "capture failed: {value}");
        self.write_json(receipt_name, &value);
        value
    }
}

/// Build a fixture: base commit P, then an approved scope commit S
/// adding the manifest whose `base` is P. HEAD is S at return.
fn new_fixture() -> Fixture {
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "aw-swe-receipt-review-test-{}-{unique}-{stamp}",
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

// ---------------------------------------------------------------------------
// Independent canonical digests (handwritten payloads, fixed vectors)
// ---------------------------------------------------------------------------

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

struct EvidenceSpec {
    criterion: &'static str,
    check: &'static str,
    verdict: &'static str,
    exit_code: Option<i32>,
    command: &'static str,
    report_path: &'static str,
    report_bytes: &'static [u8],
}

/// Write the report bytes under the artifact root and one signed
/// evidence record; returns (record file, evidence_digest).
fn build_evidence(
    fixture: &Fixture,
    candidate_digest: &str,
    spec: &EvidenceSpec,
    file_name: &str,
) -> (PathBuf, String) {
    let report_path = fixture.artifacts().join(spec.report_path);
    if let Some(parent) = report_path.parent() {
        std::fs::create_dir_all(parent).expect("report dirs");
    }
    std::fs::write(&report_path, spec.report_bytes).expect("write report");
    let report_sha = sha256_hex(spec.report_bytes);
    let exit_code = match spec.exit_code {
        Some(code) => code.to_string(),
        None => "null".to_string(),
    };
    let payload = format!(
        "{{\"schema\":\"aw-swe-receipt-evidence-v1\",\"kind\":\"evidence\",\
         \"work_id\":\"work-1\",\"attempt_id\":\"attempt-1\",\"criterion_id\":{},\
         \"check\":{},\"candidate_digest\":{},\"machine_verdict\":{},\"exit_code\":{},\
         \"command\":{},\"report\":{{\"path\":{},\"sha256\":{}}}}}",
        js(spec.criterion),
        js(spec.check),
        js(candidate_digest),
        js(spec.verdict),
        exit_code,
        js(spec.command),
        js(spec.report_path),
        js(&report_sha),
    );
    let digest = domain_digest(b"aw-swe-receipt-evidence-v1\0", &payload);
    let record = json!({
        "schema": "aw-swe-receipt-evidence-v1",
        "kind": "evidence",
        "work_id": "work-1",
        "attempt_id": "attempt-1",
        "criterion_id": spec.criterion,
        "check": spec.check,
        "candidate_digest": candidate_digest,
        "machine_verdict": spec.verdict,
        "exit_code": spec.exit_code,
        "command": spec.command,
        "report": { "path": spec.report_path, "sha256": report_sha },
        "evidence_digest": digest,
    });
    (fixture.write_json(file_name, &record), digest)
}

fn evidence_set_digest(entries: &[(&str, &str, &str)]) -> String {
    let mut ordered: Vec<(&str, &str, &str)> = entries.to_vec();
    ordered.sort();
    let payload = format!(
        "[{}]",
        ordered
            .iter()
            .map(|(_, _, digest)| js(digest))
            .collect::<Vec<_>>()
            .join(",")
    );
    domain_digest(b"aw-swe-receipt-evidence-set-v1\0", &payload)
}

/// Write one signed review record; returns its file path.
fn build_review(
    fixture: &Fixture,
    candidate_digest: &str,
    set_digest: &str,
    disposition: &str,
    criteria: &[&str],
    file_name: &str,
) -> PathBuf {
    let report_path = fixture.artifacts().join("reports/review.txt");
    if let Some(parent) = report_path.parent() {
        std::fs::create_dir_all(parent).expect("report dirs");
    }
    std::fs::write(&report_path, REVIEW_REPORT).expect("write review report");
    let report_sha = sha256_hex(REVIEW_REPORT);
    let criteria_json = criteria.iter().map(|c| js(c)).collect::<Vec<_>>().join(",");
    let payload = format!(
        "{{\"schema\":\"aw-swe-receipt-review-v1\",\"kind\":\"review\",\
         \"work_id\":\"work-1\",\"attempt_id\":\"attempt-1\",\"assessment_id\":\"assessment-1\",\
         \"reviewer_id\":\"reviewer-1\",\"criterion_set\":[{}],\"candidate_digest\":{},\
         \"evidence_digest\":{},\"disposition\":{},\
         \"report\":{{\"path\":\"reports/review.txt\",\"sha256\":{}}}}}",
        criteria_json,
        js(candidate_digest),
        js(set_digest),
        js(disposition),
        js(&report_sha),
    );
    let digest = domain_digest(b"aw-swe-receipt-review-v1\0", &payload);
    let record = json!({
        "schema": "aw-swe-receipt-review-v1",
        "kind": "review",
        "work_id": "work-1",
        "attempt_id": "attempt-1",
        "assessment_id": "assessment-1",
        "reviewer_id": "reviewer-1",
        "criterion_set": criteria,
        "candidate_digest": candidate_digest,
        "evidence_digest": set_digest,
        "disposition": disposition,
        "report": { "path": "reports/review.txt", "sha256": report_sha },
        "review_digest": digest,
    });
    fixture.write_json(file_name, &record)
}

fn spec_pass() -> (EvidenceSpec, EvidenceSpec) {
    (
        EvidenceSpec {
            criterion: "crit-1",
            check: "cargo-test",
            verdict: "pass",
            exit_code: Some(0),
            command: "cargo test -p swe-cli --test receipt_review",
            report_path: "reports/crit-1.txt",
            report_bytes: CRIT_1_REPORT,
        },
        EvidenceSpec {
            criterion: "crit-2",
            check: "docs-check",
            verdict: "pass",
            exit_code: Some(0),
            command: "cargo xtask docs cli --check",
            report_path: "reports/crit-2.txt",
            report_bytes: CRIT_2_REPORT,
        },
    )
}

struct Bound {
    fixture: Fixture,
    context: PathBuf,
    receipt: PathBuf,
    evidence: Vec<PathBuf>,
    review: PathBuf,
}

/// A fixture with candidate + required evidence + review all
/// correctly bound. The candidate edit is made before capture.
fn bound_fixture() -> Bound {
    let fixture = new_fixture();
    fixture.write("src/owned.txt", b"candidate change\n");
    let context = fixture.write_context("context.json", &fixture.context());
    let receipt_value = fixture.capture("receipt.json", &context);
    let candidate_digest = receipt_value["candidate_digest"]
        .as_str()
        .expect("candidate digest")
        .to_string();
    let receipt = fixture.outside.join("receipt.json");
    let (spec1, spec2) = spec_pass();
    let (file1, digest1) = build_evidence(&fixture, &candidate_digest, &spec1, "evidence-1.json");
    let (file2, digest2) = build_evidence(&fixture, &candidate_digest, &spec2, "evidence-2.json");
    let set_digest = evidence_set_digest(&[
        (spec1.criterion, spec1.check, &digest1),
        (spec2.criterion, spec2.check, &digest2),
    ]);
    let review = build_review(
        &fixture,
        &candidate_digest,
        &set_digest,
        "pass",
        &["crit-1", "crit-2"],
        "review.json",
    );
    Bound {
        fixture,
        context,
        receipt,
        evidence: vec![file1, file2],
        review,
    }
}

impl Bound {
    fn verify_review(
        &self,
        cwd: &Path,
        context: &Path,
        receipt: &Path,
        evidence: &[PathBuf],
        review: Option<&Path>,
        artifact_root: &Path,
    ) -> (i32, Value) {
        let mut args: Vec<String> = vec![
            "receipt".to_string(),
            "verify".to_string(),
            "--context".to_string(),
            context.to_str().expect("utf8 path").to_string(),
            "--receipt".to_string(),
            receipt.to_str().expect("utf8 path").to_string(),
            "--phase".to_string(),
            "review".to_string(),
        ];
        for file in evidence {
            args.push("--evidence".to_string());
            args.push(file.to_str().expect("utf8 path").to_string());
        }
        if let Some(review) = review {
            args.push("--review".to_string());
            args.push(review.to_str().expect("utf8 path").to_string());
        }
        args.push("--artifact-root".to_string());
        args.push(artifact_root.to_str().expect("utf8 path").to_string());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        self.fixture.run_bin_in(cwd, &refs)
    }

    fn candidate_digest(&self) -> String {
        let text = std::fs::read_to_string(&self.receipt).expect("read receipt");
        let value: Value = serde_json::from_str(&text).expect("receipt json");
        value["candidate_digest"]
            .as_str()
            .expect("digest")
            .to_string()
    }

    fn verify(&self, evidence: &[PathBuf], review: Option<&Path>) -> (i32, Value) {
        self.verify_review(
            &self.fixture.repo,
            &self.context,
            &self.receipt,
            evidence,
            review,
            &self.fixture.artifacts(),
        )
    }

    fn verify_with_context(&self, context: &Path) -> (i32, Value) {
        self.verify_review(
            &self.fixture.repo,
            context,
            &self.receipt,
            &self.evidence,
            Some(&self.review),
            &self.fixture.artifacts(),
        )
    }

    fn resigned_review(&self, disposition: &str, criteria: &[&str], name: &str) -> PathBuf {
        let text = std::fs::read_to_string(&self.review).expect("read review");
        let current: Value = serde_json::from_str(&text).expect("review json");
        let set_digest = current["evidence_digest"].as_str().expect("set digest");
        let candidate_digest = self.candidate_digest();
        build_review(
            &self.fixture,
            &candidate_digest,
            set_digest,
            disposition,
            criteria,
            name,
        )
    }
}

/// Rebuild evidence 2 with a non-pass machine verdict and a fresh
/// reviewer pass over the new set; returns (evidence files, review).
fn machine_case(
    bound: &Bound,
    verdict: &'static str,
    exit_code: Option<i32>,
    evidence_name: &str,
    review_name: &str,
) -> (Vec<PathBuf>, PathBuf) {
    let candidate_digest = bound.candidate_digest();
    let mut spec = spec_pass().1;
    spec.verdict = verdict;
    spec.exit_code = exit_code;
    let (file2, digest2) = build_evidence(&bound.fixture, &candidate_digest, &spec, evidence_name);
    let text = std::fs::read_to_string(&bound.evidence[0]).expect("read evidence 1");
    let first: Value = serde_json::from_str(&text).expect("evidence json");
    let digest1 = first["evidence_digest"].as_str().expect("digest 1");
    let set_digest = evidence_set_digest(&[
        ("crit-1", "cargo-test", digest1),
        ("crit-2", "docs-check", &digest2),
    ]);
    let review = build_review(
        &bound.fixture,
        &candidate_digest,
        &set_digest,
        "pass",
        &["crit-1", "crit-2"],
        review_name,
    );
    (vec![bound.evidence[0].clone(), file2], review)
}

fn codes(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(findings) = value["findings"].as_array() {
        for finding in findings {
            if let Some(code) = finding["code"].as_str() {
                out.push(code.to_string());
            }
        }
    }
    for key in ["incomplete_reason", "reason"] {
        if let Some(reason) = value[key].as_str() {
            out.push(reason.to_string());
        }
    }
    out
}

fn assert_code(value: &Value, code: &str) {
    let found = codes(value);
    assert!(
        found.iter().any(|c| c == code),
        "expected reason {code} in {found:?}: {value}"
    );
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("copy dir");
    for entry in std::fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("dir entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

#[test]
fn bound_evidence_and_review_pass_and_verify_relocates() {
    // Golden report-bytes vector: this exact byte string is frozen.
    assert_eq!(
        sha256_hex(CRIT_1_REPORT),
        "865b54a84433e5c610a4f885cea1c8f424d8eba86ff4690bb4acab640debcad2"
    );
    let bound = bound_fixture();
    let (code, value) = bound.verify(&bound.evidence, Some(&bound.review));
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["verdict"], "pass", "{value}");
    assert_eq!(value["phase"], "review", "{value}");
    assert_eq!(value["machine_verdict"], "pass", "{value}");
    assert_eq!(value["reviewer_disposition"], "pass", "{value}");
    assert_eq!(value["assessment_id"], "assessment-1", "{value}");

    // Same bytes from a relocated checkout and artifact root pass:
    // pointers are portable and digests carry no machine path.
    let relocated_repo = bound.fixture.outside.join("relocated-repo");
    let relocated_root = bound.fixture.outside.join("relocated-artifacts");
    copy_dir(&bound.fixture.repo, &relocated_repo);
    copy_dir(&bound.fixture.artifacts(), &relocated_root);
    let (code, value) = bound.verify_review(
        &relocated_repo,
        &bound.context,
        &bound.receipt,
        &bound.evidence,
        Some(&bound.review),
        &relocated_root,
    );
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["verdict"], "pass", "{value}");
}

#[test]
fn report_bytes_altered_after_review_fails() {
    let bound = bound_fixture();
    let report = bound.fixture.artifacts().join("reports/crit-1.txt");
    let mut bytes = std::fs::read(&report).expect("read report");
    bytes.push(b'!');
    std::fs::write(&report, &bytes).expect("alter report");
    let (code, value) = bound.verify(&bound.evidence, Some(&bound.review));
    assert_eq!(code, 1, "{value}");
    assert_code(&value, "report-digest-mismatch");
}

#[test]
fn criterion_set_altered_fails() {
    let bound = bound_fixture();
    let altered = bound.resigned_review(
        "pass",
        &["crit-1", "crit-2", "crit-3"],
        "review-altered.json",
    );
    let (code, value) = bound.verify(&bound.evidence, Some(&altered));
    assert_eq!(code, 1, "{value}");
    assert_code(&value, "criterion-mismatch");
}

#[test]
fn required_evidence_run_missing_fails() {
    let bound = bound_fixture();
    let (code, value) = bound.verify(&bound.evidence[..1], Some(&bound.review));
    assert_eq!(code, 2, "{value}");
    assert_code(&value, "missing-evidence");
    assert_eq!(value["machine_verdict"], "incomplete", "{value}");
}

#[test]
fn machine_pass_without_reviewer_record_fails_and_creates_none() {
    let bound = bound_fixture();
    let mut before: Vec<String> = std::fs::read_dir(&bound.fixture.outside)
        .expect("outside listing")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    before.sort();
    let (code, value) = bound.verify(&bound.evidence, None);
    assert_eq!(code, 2, "{value}");
    assert_code(&value, "missing-review");
    assert_eq!(value["machine_verdict"], "pass", "{value}");
    assert!(value["reviewer_disposition"].is_null(), "{value}");
    let mut after: Vec<String> = std::fs::read_dir(&bound.fixture.outside)
        .expect("outside listing")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    after.sort();
    assert_eq!(
        before, after,
        "machine evidence must not create a reviewer record"
    );
}

#[test]
fn non_pass_dispositions_fail_even_when_everything_binds() {
    let bound = bound_fixture();
    for (disposition, code_name, file) in [
        ("fail", "review-disposition-fail", "review-fail.json"),
        (
            "changes_requested",
            "review-changes-requested",
            "review-changes.json",
        ),
    ] {
        let review = bound.resigned_review(disposition, &["crit-1", "crit-2"], file);
        let (code, value) = bound.verify(&bound.evidence, Some(&review));
        assert_eq!(code, 1, "{value}");
        assert_code(&value, code_name);
        assert_eq!(value["reviewer_disposition"], disposition, "{value}");
    }
}

#[test]
fn pass_reused_after_candidate_mutation_fails() {
    let bound = bound_fixture();
    bound
        .fixture
        .write("src/owned.txt", b"mutated after review\n");
    let new_receipt = bound.fixture.capture("receipt-2.json", &bound.context);
    assert_ne!(
        new_receipt["candidate_digest"].as_str().expect("digest"),
        bound.candidate_digest()
    );
    let (code, value) = bound.verify_review(
        &bound.fixture.repo,
        &bound.context,
        &bound.fixture.outside.join("receipt-2.json"),
        &bound.evidence,
        Some(&bound.review),
        &bound.fixture.artifacts(),
    );
    assert_eq!(code, 1, "{value}");
    assert_code(&value, "review-candidate-mismatch");
}

#[test]
fn pass_reused_under_different_attempt_fails() {
    let bound = bound_fixture();
    let mut context = bound.fixture.context();
    context["attempt_id"] = json!("attempt-2");
    let context2 = bound
        .fixture
        .write_context("context-attempt2.json", &context);
    let (code, value) = bound.verify_with_context(&context2);
    assert_ne!(code, 0, "{value}");
    let found = codes(&value);
    assert!(
        found
            .iter()
            .any(|c| c == "context-mismatch" || c == "review-context-mismatch"),
        "expected attempt binding reason in {found:?}: {value}"
    );
}

#[test]
fn pass_reused_under_different_assessment_fails() {
    let bound = bound_fixture();
    let mut context = bound.fixture.context();
    context["assessment_id"] = json!("assessment-2");
    let context2 = bound
        .fixture
        .write_context("context-assessment2.json", &context);
    let (code, value) = bound.verify_with_context(&context2);
    assert_eq!(code, 1, "{value}");
    assert_code(&value, "assessment-mismatch");
}

#[test]
fn reviewer_pass_does_not_erase_machine_blocked_or_incomplete() {
    let bound = bound_fixture();
    for (verdict, exit, code_name, want_code, machine, ev_file, rv_file) in [
        (
            "blocked",
            Some(1),
            "machine-blocked",
            1,
            "blocked",
            "evidence-blocked.json",
            "review-pass-blocked.json",
        ),
        (
            "incomplete",
            None,
            "machine-incomplete",
            2,
            "incomplete",
            "evidence-incomplete.json",
            "review-pass-incomplete.json",
        ),
    ] {
        let (evidence, review) = machine_case(&bound, verdict, exit, ev_file, rv_file);
        let (code, value) = bound.verify(&evidence, Some(&review));
        assert_eq!(code, want_code, "{value}");
        assert_code(&value, code_name);
        assert_eq!(value["machine_verdict"], machine, "{value}");
        assert_eq!(value["reviewer_disposition"], "pass", "{value}");
    }
}

#[test]
fn evidence_set_mutated_after_review_fails() {
    let bound = bound_fixture();
    let candidate_digest = bound.candidate_digest();
    let extra = EvidenceSpec {
        criterion: "crit-1",
        check: "extra-check",
        verdict: "pass",
        exit_code: Some(0),
        command: "cargo test extra",
        report_path: "reports/extra.txt",
        report_bytes: b"extra report bytes\n",
    };
    let (extra_file, _) = build_evidence(
        &bound.fixture,
        &candidate_digest,
        &extra,
        "evidence-extra.json",
    );
    let mut evidence = bound.evidence.clone();
    evidence.push(extra_file);
    let (code, value) = bound.verify(&evidence, Some(&bound.review));
    assert_eq!(code, 1, "{value}");
    assert_code(&value, "evidence-set-mismatch");
}

#[test]
fn self_declared_authority_claim_is_rejected_not_believed() {
    let bound = bound_fixture();
    let text = std::fs::read_to_string(&bound.evidence[0]).expect("read evidence");
    let mut record: Value = serde_json::from_str(&text).expect("evidence json");
    record["authority"] = json!("reviewer");
    let claimed = bound.fixture.write_json("evidence-authority.json", &record);
    let evidence = vec![claimed, bound.evidence[1].clone()];
    let (code, value) = bound.verify(&evidence, Some(&bound.review));
    assert_eq!(code, 2, "{value}");
    assert_eq!(value["reason"], "invalid-evidence", "{value}");
}
