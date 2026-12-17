//! Two-caller pilot gate: a non-OMP consumer harness. Builds
//! `aw-swe` and drives it with plain JSON context/receipt files
//! and Git only (no runtime roles, no spawning), running the
//! scenario matrix shared with the pack README recipe (`WF-xx`
//! ids; the parity case proves each id is listed there):
//! `WF-01` Light, no Git authority; `WF-02` identity/stale
//! rejected; `WF-03` PASS reuse blocked; `WF-04` no default
//! Git rights; `WF-05` receipt-primary freeze (the candidate
//! manifest comparison survives only as labelled rollback-path
//! coverage); `WF-06` staging drift and `WF-07` post-review
//! drift blocked by the canonical receipt phases, with the
//! manifest recomputation kept as rollback-path coverage;
//! `WF-08` isolated install, no role surface.
//! Exits: 0 matched, 1 mismatched, 2 could not run.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::docs;
use crate::release_support::{
    GitRepo, ScratchGuard, Suite, base_command, build_aw_swe, resolve_tool, unique_scratch_root,
};

const TASK: &str = "worktask";
const MANIFEST_REL: &str = ".swe/scope/worktask.toml";
const CRITERION: &str = "crit-1";
const CHECK: &str = "fixture-check";
const EVIDENCE_REPORT: &[u8] = b"crit-1 fixture report bytes\n";
const REVIEW_REPORT: &[u8] = b"review report bytes\n";
pub(crate) const MATRIX_IDS: [&str; 8] = [
    "WF-01", "WF-02", "WF-03", "WF-04", "WF-05", "WF-06", "WF-07", "WF-08",
];

pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "workflow: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("workflow: FAILED {failure}");
            }
            eprintln!(
                "workflow: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("workflow: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("workflow")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    let binary = copy_binary(&aw_exe, &scratch_root)?;
    let git_exe = resolve_tool("git")
        .ok_or_else(|| "git not found on PATH; the gate requires Git".to_string())?;
    let ctx = Ctx {
        binary,
        scratch_root,
        git_exe,
        pack_source: root.join("plugins/agent-workflow"),
        pack_readme: root.join("plugins/agent-workflow/README.md"),
    };
    let mut suite = Suite::new("workflow");
    case_light(&mut suite, &ctx)?;
    case_identity(&mut suite, &ctx)?;
    case_pass_reuse(&mut suite, &ctx)?;
    case_receipt_primary(&mut suite, &ctx)?;
    drift_case(&mut suite, &ctx, "wf06-staging", "WF-06", false)?;
    drift_case(&mut suite, &ctx, "wf07-postreview", "WF-07", true)?;
    crate::agent_workflow_cases::case_isolated_install(&mut suite, &ctx)?;
    crate::agent_workflow_cases::case_matrix_parity(&mut suite, &ctx)?;
    Ok(suite)
}

pub(crate) struct Ctx {
    pub(crate) binary: PathBuf,
    pub(crate) scratch_root: PathBuf,
    git_exe: PathBuf,
    pub(crate) pack_source: PathBuf,
    pub(crate) pack_readme: PathBuf,
}

fn sha256_hex(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

fn js(value: &str) -> String {
    serde_json::to_string(value).expect("json string")
}

fn domain_digest(domain: &[u8], payload: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(payload.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn copy_binary(aw_exe: &Path, scratch_root: &Path) -> Result<PathBuf, String> {
    if !aw_exe.is_file() {
        return Err(format!("built artifact {} is not a file", aw_exe.display()));
    }
    let bin_dir = scratch_root.join("bin");
    fs::create_dir_all(&bin_dir).map_err(|e| format!("create {}: {e}", bin_dir.display()))?;
    let name = aw_exe
        .file_name()
        .ok_or_else(|| "artifact has no file name".to_string())?;
    let binary = bin_dir.join(name);
    fs::copy(aw_exe, &binary).map_err(|e| format!("copy artifact {}: {e}", binary.display()))?;
    Ok(binary)
}

fn run_aw(ctx: &Ctx, cwd: &Path, args: &[String]) -> Result<(i32, Value), String> {
    let mut cmd = base_command(&ctx.binary);
    cmd.current_dir(cwd).args(args);
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z");
    cmd.env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z");
    let output = cmd
        .output()
        .map_err(|e| format!("start aw-swe {}: {e}", args.join(" ")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let value = serde_json::from_str(&stdout).map_err(|e| {
        format!(
            "aw-swe {} not JSON ({e}): {stdout} stderr: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    Ok((output.status.code().unwrap_or(-1), value))
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn expect(suite: &mut Suite, name: &str, got: (i32, Value), want: i32) {
    suite.expect_exit(name, got.0, want, &got.1.to_string())
}

fn blocked(suite: &mut Suite, name: &str, got: (i32, Value)) {
    suite.check(
        name,
        got.0 != 0 && got.1["verdict"] != "pass",
        &format!("exit {}: {}", got.0, got.1),
    )
}

struct Fixture {
    repo: GitRepo,
    outside: PathBuf,
    base: String,
    scope_oid: String,
}

fn new_fixture(ctx: &Ctx, name: &str) -> Result<Fixture, String> {
    let repo = GitRepo::create(&ctx.git_exe, &ctx.scratch_root, name)?;
    let outside = ctx.scratch_root.join(format!("{name}-outside"));
    fs::create_dir_all(&outside).map_err(|e| format!("create {}: {e}", outside.display()))?;
    for (rel, bytes) in [
        ("plan.md", b"# Plan\n\n## Task\n\nbody\n".as_slice()),
        ("src/owned.txt", b"one\ntwo\n".as_slice()),
        ("src/remove.txt", b"remove\n".as_slice()),
        ("foreign.txt", b"foreign\n".as_slice()),
        ("secrets/keep.txt", b"keep\n".as_slice()),
    ] {
        repo.write(rel, bytes)?;
    }
    let base = repo.commit_all("base")?;
    let manifest = format!(
        "task = \"{TASK}\"\nbase = \"{base}\"\ncreated_at = \"2026-01-01T00:00:00Z\"\n\
         plan = \"plan.md\"\nsection = \"Task\"\nplan_hash = \"{}\"\n\
         allow = [\"src/**\", \"{MANIFEST_REL}\"]\nforbid = [\"secrets/**\"]\n",
        "0".repeat(64)
    );
    repo.write(MANIFEST_REL, manifest.as_bytes())?;
    let scope_oid = repo.commit_all("scope")?;
    Ok(Fixture {
        repo,
        outside,
        base,
        scope_oid,
    })
}

fn make_candidate(fx: &Fixture) -> Result<(), String> {
    fx.repo.write("src/owned.txt", b"candidate owned\n")?;
    fx.repo.write("src/new.txt", b"brand new\n")?;
    fx.repo.remove("src/remove.txt")
}

fn stage_candidate(fx: &Fixture) -> Result<(), String> {
    fx.repo.ok(&["add", "-A", "--", "src"])?;
    Ok(())
}

impl Fixture {
    fn artifacts(&self) -> PathBuf {
        self.outside.join("artifacts")
    }

    /// Caller-approved context; it carries no Git-write grant.
    fn context(&self) -> Value {
        json!({
            "version": "aw-swe-receipt-context-v1", "work_id": "work-1", "attempt_id": "attempt-1",
            "repo_id": "repo-test", "base_oid": self.base, "target_ref": "refs/heads/main",
            "expected_head_oid": self.scope_oid, "scope": { "task": TASK, "oid": self.scope_oid },
            "foreign_paths": [],
        })
    }

    fn full_context(&self) -> Value {
        let mut value = self.context();
        let extra = json!({
            "criteria": [CRITERION], "required_evidence": [{ "criterion_id": CRITERION, "check": CHECK }],
            "reviewer_id": "reviewer-1", "assessment_id": "assessment-1",
        });
        value
            .as_object_mut()
            .expect("context object")
            .extend(extra.as_object().expect("extra object").clone());
        value
    }

    fn checkpoint_context(&self, review_digest: &str) -> Value {
        let mut value = self.full_context();
        let obj = value.as_object_mut().expect("context object");
        obj.insert("operator_id".into(), json!("operator-1"));
        obj.insert("expected_review_digest".into(), json!(review_digest));
        obj.insert("checkpoint_partitions".into(), json!([]));
        value
    }

    fn write_json(&self, name: &str, value: &Value) -> Result<PathBuf, String> {
        let path = self.outside.join(name);
        let text =
            serde_json::to_string_pretty(value).map_err(|e| format!("encode {name}: {e}"))?;
        fs::write(&path, text).map_err(|e| format!("write {}: {e}", path.display()))?;
        Ok(path)
    }

    fn text(&self, path: &Path) -> Result<String, String> {
        path.to_str()
            .map(str::to_string)
            .ok_or_else(|| format!("path {} not UTF-8", path.display()))
    }

    fn capture(&self, ctx: &Ctx, context: &Value) -> Result<Value, String> {
        let context_path = self.write_json("capture-context.json", context)?;
        let args = strings(&[
            "receipt",
            "capture",
            "--context",
            &self.text(&context_path)?,
            "--view",
            "worktree",
        ]);
        let (code, value) = run_aw(ctx, &self.repo.root, &args)?;
        if code != 0 {
            return Err(format!("capture failed (exit {code}): {value}"));
        }
        self.write_json("receipt.json", &value)?;
        Ok(value)
    }

    fn verify(
        &self,
        ctx: &Ctx,
        phase: &str,
        context: &Value,
        extra: &[String],
    ) -> Result<(i32, Value), String> {
        let context_path = self.write_json("verify-context.json", context)?;
        let receipt_text = self.text(&self.outside.join("receipt.json"))?;
        let mut args = strings(&[
            "receipt",
            "verify",
            "--context",
            &self.text(&context_path)?,
            "--receipt",
            &receipt_text,
            "--phase",
            phase,
        ]);
        args.extend(extra.iter().cloned());
        run_aw(ctx, &self.repo.root, &args)
    }

    fn head(&self) -> Result<String, String> {
        self.repo.text(&["rev-parse", "HEAD"])
    }

    fn index_bytes(&self) -> Result<Vec<u8>, String> {
        let rel = self.repo.text(&["rev-parse", "--git-path", "index"])?;
        fs::read(self.repo.root.join(rel)).map_err(|e| format!("read index: {e}"))
    }

    fn manifest_bytes_at_scope(&self) -> Result<Vec<u8>, String> {
        self.repo
            .ok(&["show", &format!("{}:{MANIFEST_REL}", self.scope_oid)])
    }
}

fn has_context_mismatch(value: &Value) -> bool {
    value["findings"]
        .as_array()
        .is_some_and(|items| items.iter().any(|f| f["code"] == "context-mismatch"))
}

/// Write one domain-signed record; returns (file, digest).
fn signed(
    fx: &Fixture,
    name: &str,
    domain: &[u8],
    payload: &str,
    mut record: Value,
    field: &str,
) -> Result<(PathBuf, String), String> {
    let digest = domain_digest(domain, payload);
    record[field] = json!(digest.clone());
    Ok((fx.write_json(name, &record)?, digest))
}

struct Bound {
    evidence: PathBuf,
    review: PathBuf,
    review_digest: String,
}

fn bound_fixture(ctx: &Ctx, fx: &Fixture) -> Result<Bound, String> {
    make_candidate(fx)?;
    let receipt = fx.capture(ctx, &fx.full_context())?;
    let candidate_digest = receipt["candidate_digest"]
        .as_str()
        .ok_or_else(|| format!("no candidate_digest: {receipt}"))?
        .to_string();
    let reports = fx.artifacts().join("reports");
    fs::create_dir_all(&reports).map_err(|e| format!("create {}: {e}", reports.display()))?;
    fs::write(reports.join("crit-1.txt"), EVIDENCE_REPORT)
        .map_err(|e| format!("evidence report: {e}"))?;
    fs::write(reports.join("review.txt"), REVIEW_REPORT)
        .map_err(|e| format!("review report: {e}"))?;
    let report_sha = sha256_hex(EVIDENCE_REPORT);
    let payload = format!(
        "{{\"schema\":\"aw-swe-receipt-evidence-v1\",\"kind\":\"evidence\",\"work_id\":\"work-1\",\
         \"attempt_id\":\"attempt-1\",\"criterion_id\":{},\"check\":{},\"candidate_digest\":{},\
         \"machine_verdict\":\"pass\",\"exit_code\":0,\"command\":\"fixture-check\",\
         \"report\":{{\"path\":\"reports/crit-1.txt\",\"sha256\":{}}}}}",
        js(CRITERION),
        js(CHECK),
        js(&candidate_digest),
        js(&report_sha)
    );
    let (evidence, evidence_digest) = signed(
        fx,
        "evidence-1.json",
        b"aw-swe-receipt-evidence-v1\0",
        &payload,
        json!({
            "schema": "aw-swe-receipt-evidence-v1", "kind": "evidence", "work_id": "work-1",
            "attempt_id": "attempt-1", "criterion_id": CRITERION, "check": CHECK,
            "candidate_digest": candidate_digest, "machine_verdict": "pass", "exit_code": 0,
            "command": "fixture-check", "report": { "path": "reports/crit-1.txt", "sha256": report_sha },
        }),
        "evidence_digest",
    )?;
    let set_digest = domain_digest(
        b"aw-swe-receipt-evidence-set-v1\0",
        &format!("[{}]", js(&evidence_digest)),
    );
    let review_sha = sha256_hex(REVIEW_REPORT);
    let payload = format!(
        "{{\"schema\":\"aw-swe-receipt-review-v1\",\"kind\":\"review\",\"work_id\":\"work-1\",\
         \"attempt_id\":\"attempt-1\",\"assessment_id\":\"assessment-1\",\"reviewer_id\":\"reviewer-1\",\
         \"criterion_set\":[{}],\"candidate_digest\":{},\"evidence_digest\":{},\"disposition\":\"pass\",\
         \"report\":{{\"path\":\"reports/review.txt\",\"sha256\":{}}}}}",
        js(CRITERION),
        js(&candidate_digest),
        js(&set_digest),
        js(&review_sha)
    );
    let (review, review_digest) = signed(
        fx,
        "review.json",
        b"aw-swe-receipt-review-v1\0",
        &payload,
        json!({
            "schema": "aw-swe-receipt-review-v1", "kind": "review", "work_id": "work-1",
            "attempt_id": "attempt-1", "assessment_id": "assessment-1", "reviewer_id": "reviewer-1",
            "criterion_set": [CRITERION], "candidate_digest": candidate_digest,
            "evidence_digest": set_digest, "disposition": "pass",
            "report": { "path": "reports/review.txt", "sha256": review_sha },
        }),
        "review_digest",
    )?;
    Ok(Bound {
        evidence,
        review,
        review_digest,
    })
}

fn verify_bound(
    ctx: &Ctx,
    fx: &Fixture,
    bound: &Bound,
    phase: &str,
    context: &Value,
) -> Result<(i32, Value), String> {
    let mut extra = Vec::new();
    if phase == "review" {
        extra.extend(strings(&["--evidence", &fx.text(&bound.evidence)?]));
    }
    extra.extend(strings(&[
        "--review",
        &fx.text(&bound.review)?,
        "--artifact-root",
        &fx.text(&fx.artifacts())?,
    ]));
    fx.verify(ctx, phase, context, &extra)
}

fn expected_entries(manifest_sha: String) -> BTreeMap<String, (String, Option<String>)> {
    BTreeMap::from([
        (MANIFEST_REL.into(), ("add".into(), Some(manifest_sha))),
        (
            "src/new.txt".into(),
            ("add".into(), Some(sha256_hex(b"brand new\n"))),
        ),
        (
            "src/owned.txt".into(),
            ("modify".into(), Some(sha256_hex(b"candidate owned\n"))),
        ),
        ("src/remove.txt".into(), ("delete".into(), None)),
    ])
}

/// Rollback-path coverage only: freeze the candidate manifest the
/// receipt carrier replaced, so the WF-05–WF-07 manifest
/// comparisons can prove the fallback carrier still blocks drift.
/// This is not a canonical output beside the receipt.
fn write_manifest(fx: &Fixture) -> Result<BTreeMap<String, Option<String>>, String> {
    let manifest_sha = sha256_hex(&fx.manifest_bytes_at_scope()?);
    let entries: Vec<Value> = expected_entries(manifest_sha)
        .iter()
        .map(|(path, (status, sha))| json!({ "path": path, "status": status, "sha256": sha }))
        .collect();
    fx.write_json(
        "candidate-manifest.json",
        &json!({ "schema": "fixture-candidate-manifest-v1", "entries": entries }),
    )?;
    Ok(expected_entries(sha256_hex(&fx.manifest_bytes_at_scope()?))
        .into_iter()
        .map(|(p, (_, s))| (p, s))
        .collect())
}

fn manifest_matches(
    fx: &Fixture,
    frozen: &BTreeMap<String, Option<String>>,
    from_index: bool,
) -> bool {
    frozen.iter().all(|(path, expected)| {
        let actual = if from_index {
            fx.repo
                .ok(&["show", &format!(":{path}")])
                .ok()
                .map(|b| sha256_hex(&b))
        } else {
            fs::read(fx.repo.root.join(path))
                .ok()
                .map(|b| sha256_hex(&b))
        };
        actual == *expected
    })
}

fn case_light(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let fx = new_fixture(ctx, "wf01-light")?;
    make_candidate(&fx)?;
    let (head_before, index_before) = (fx.head()?, fx.index_bytes()?);
    let receipt = fx.capture(ctx, &fx.context())?;
    suite.check(
        "WF-01: capture freezes the uncommitted candidate from JSON alone",
        receipt["schema"] == "aw-swe-receipt-v1"
            && receipt["candidate_digest"]
                .as_str()
                .is_some_and(|d| !d.is_empty()),
        &format!("{receipt}"),
    );
    expect(
        suite,
        "WF-01: verify passes, no commit/grant",
        fx.verify(ctx, "candidate", &fx.context(), &[])?,
        0,
    );
    suite.check(
        "WF-01: HEAD still at scope commit, index unchanged (no Git authority needed)",
        fx.head()? == head_before
            && head_before == fx.scope_oid
            && fx.index_bytes()? == index_before,
        "a read-only surface moved Git state",
    );
    // WF-04: the full read-only sequence (bound capture, candidate
    // verify, review verify) moves no Git state at all.
    // Status first: `git status` may refresh index stat cache.
    let (head0, ref0, status0, index0) = (
        fx.head()?,
        fx.repo.text(&["symbolic-ref", "HEAD"])?,
        fx.repo.text(&["status", "--porcelain"])?,
        fx.index_bytes()?,
    );
    let bound = bound_fixture(ctx, &fx)?;
    expect(
        suite,
        "WF-04: candidate verify passes",
        fx.verify(ctx, "candidate", &fx.full_context(), &[])?,
        0,
    );
    expect(
        suite,
        "WF-04: review verify passes",
        verify_bound(ctx, &fx, &bound, "review", &fx.full_context())?,
        0,
    );
    let index1 = fx.index_bytes()?;
    let status1 = fx.repo.text(&["status", "--porcelain"])?;
    suite.check(
        "WF-04: HEAD/ref/index/status unchanged (nothing staged or committed)",
        fx.head()? == head0
            && fx.repo.text(&["symbolic-ref", "HEAD"])? == ref0
            && index1 == index0
            && status1 == status0,
        &format!("before {status0:?} after {status1:?}"),
    );
    Ok(())
}

fn case_identity(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let fx = new_fixture(ctx, "wf02-identity")?;
    make_candidate(&fx)?;
    fx.capture(ctx, &fx.full_context())?;
    let mut stale = fx.full_context();
    stale["attempt_id"] = json!("attempt-2");
    let got = fx.verify(ctx, "candidate", &stale, &[])?;
    suite.check(
        "WF-02: stale attempt exits 1 context-mismatch",
        got.0 == 1 && has_context_mismatch(&got.1),
        &format!("{got:?}"),
    );
    let bound = bound_fixture(ctx, &fx)?;
    let mut by_reviewer = fx.full_context();
    by_reviewer["reviewer_id"] = json!("reviewer-other");
    blocked(
        suite,
        "WF-02: review under another reviewer rejected",
        verify_bound(ctx, &fx, &bound, "review", &by_reviewer)?,
    );
    let mut by_assessment = fx.full_context();
    by_assessment["assessment_id"] = json!("assessment-2");
    blocked(
        suite,
        "WF-02: review under another assessment rejected",
        verify_bound(ctx, &fx, &bound, "review", &by_assessment)?,
    );
    Ok(())
}

/// WF-03 — PASS reuse after candidate mutation blocked.
fn case_pass_reuse(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let fx = new_fixture(ctx, "wf03-reuse")?;
    let bound = bound_fixture(ctx, &fx)?;
    let got = verify_bound(ctx, &fx, &bound, "review", &fx.full_context())?;
    suite.check(
        "WF-03: bound PASS verifies (machine + disposition pass)",
        got.0 == 0 && got.1["machine_verdict"] == "pass" && got.1["reviewer_disposition"] == "pass",
        &format!("{got:?}"),
    );
    fx.repo.write("src/owned.txt", b"mutated after pass\n")?;
    blocked(
        suite,
        "WF-03: PASS replay after mutation blocked (review)",
        verify_bound(ctx, &fx, &bound, "review", &fx.full_context())?,
    );
    blocked(
        suite,
        "WF-03: mutation blocked (candidate phase)",
        fx.verify(ctx, "candidate", &fx.full_context(), &[])?,
    );
    Ok(())
}

/// WF-05 — receipt is the canonical freeze/verification carrier.
/// The frozen candidate manifest is written here only as
/// rollback-path coverage; the valid candidate must pass verify
/// on the receipt alone.
fn case_receipt_primary(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let fx = new_fixture(ctx, "wf05-primary")?;
    make_candidate(&fx)?;
    let receipt = fx.capture(ctx, &fx.context())?;
    let frozen = write_manifest(&fx)?;
    expect(
        suite,
        "WF-05: valid candidate passes receipt-primary verify",
        fx.verify(ctx, "candidate", &fx.context(), &[])?,
        0,
    );
    let manifest_digest = sha256_hex(&fx.manifest_bytes_at_scope()?);
    suite.check(
        "WF-05: receipt scope digest equals approved manifest bytes",
        receipt["scope_ref"]["digest"] == manifest_digest
            && receipt["scope_ref"]["oid"] == fx.scope_oid
            && receipt["scope_ref"]["task"] == TASK,
        &format!(
            "scope_ref {} vs recomputed {manifest_digest}",
            receipt["scope_ref"]
        ),
    );
    let mut receipt_entries: BTreeMap<String, (String, Option<String>)> = BTreeMap::new();
    for entry in receipt["inventory"].as_array().cloned().unwrap_or_default() {
        receipt_entries.insert(
            entry["path"].as_str().unwrap_or_default().to_string(),
            (
                entry["status"].as_str().unwrap_or_default().to_string(),
                entry["sha256"].as_str().map(str::to_string),
            ),
        );
    }
    suite.check(
        "WF-05 rollback-path: receipt inventory equals frozen manifest",
        receipt_entries == expected_entries(sha256_hex(&fx.manifest_bytes_at_scope()?)),
        &format!("{receipt_entries:?}"),
    );
    suite.check(
        "WF-05 rollback-path: manifest recomputed from worktree agrees",
        manifest_matches(&fx, &frozen, false),
        "worktree recomputation disagrees",
    );
    let mut wrong_scope = fx.context();
    wrong_scope["scope"]["oid"] = json!(fx.base);
    let got = fx.verify(ctx, "candidate", &wrong_scope, &[])?;
    suite.check(
        "WF-05: different scope commit exits 1 context-mismatch",
        got.0 == 1 && has_context_mismatch(&got.1),
        &format!("{got:?}"),
    );
    Ok(())
}

fn drift_case(
    suite: &mut Suite,
    ctx: &Ctx,
    name: &str,
    id: &str,
    post_review: bool,
) -> Result<(), String> {
    let fx = new_fixture(ctx, name)?;
    let bound = bound_fixture(ctx, &fx)?;
    let frozen = write_manifest(&fx)?;
    let checkpoint = fx.checkpoint_context(&bound.review_digest);
    if post_review {
        expect(
            suite,
            &format!("{id}: reviewer PASS verifies before drift"),
            verify_bound(ctx, &fx, &bound, "review", &fx.full_context())?,
            0,
        );
    } else {
        stage_candidate(&fx)?;
        expect(
            suite,
            &format!("{id}: pre-checkpoint passes on correct staging"),
            verify_bound(ctx, &fx, &bound, "pre-checkpoint", &checkpoint)?,
            0,
        );
        suite.check(
            &format!("{id} rollback-path: index matches manifest before drift"),
            manifest_matches(&fx, &frozen, true),
            "staged blobs disagree",
        );
    }
    fx.repo.write(
        "src/owned.txt",
        if post_review {
            b"post-review mutation\n".as_slice()
        } else {
            b"staged drift\n".as_slice()
        },
    )?;
    stage_candidate(&fx)?;
    if post_review {
        blocked(
            suite,
            &format!("{id}: review replay blocks post-review drift"),
            verify_bound(ctx, &fx, &bound, "review", &fx.full_context())?,
        );
    }
    blocked(
        suite,
        &format!("{id}: pre-checkpoint blocks drifted staging"),
        verify_bound(ctx, &fx, &bound, "pre-checkpoint", &checkpoint)?,
    );
    suite.check(
        &format!("{id} rollback-path: manifest from index blocks the drift"),
        !manifest_matches(&fx, &frozen, true),
        "drift still matches manifest",
    );
    if post_review {
        suite.check(
            &format!("{id} rollback-path: manifest from worktree blocks the drift"),
            !manifest_matches(&fx, &frozen, false),
            "drift still matches manifest",
        );
    }
    Ok(())
}
