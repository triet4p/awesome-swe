//! Protected-inputs verdict for one explicit commit pair.
//!
//! The caller supplies full base and head commit OIDs. The effective
//! rule bindings and expected Ruff version are read from the base
//! tree; the plain checks then run over the head snapshot with those
//! base values. The tree-to-tree delta is classified against the
//! protected-input inventory, and every changed protected path
//! yields one `CFG-001` finding. A review record supplied over a
//! byte channel is judged against that exact pair and path set: only
//! a matched approval downgrades the finding to advisory, and a
//! channel failure is incompleteness, never a silent decline. No
//! head or worktree content supplies bindings, selectors, or review
//! material, and no head workflow or plugin bytes are executed.
//! Findings and runs merge into one report through the shared
//! report model. With no changed Python file, no Ruff run is
//! reported: the protected-inputs run alone decides.

use std::path::Path;

use swe_adapter::ruff;
use swe_context::git::{self, Changeset};
use swe_context::scope_diff;
use swe_model::{Finding, Report, Run, RunStatus};
use swe_policy::protected_inputs as selector;

use crate::protected_review::{ReviewOutcome, evaluate_review_record};
use crate::{
    CheckOutcome, ScopeParts, base_bindings, change_hygiene, edge_policy, file_budget,
    python_floor, rust_floor, schema_description, scope,
};

/// Rule identifier stamped on protected-input findings.
pub const PROTECTED_RULE_ID: &str = "CFG-001";

/// Tool name stamped on the required protected-inputs run.
pub const PROTECTED_INPUTS_TOOL: &str = "cfg-001:protected-inputs";

/// How the caller supplied the independent review record, if at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewInput<'a> {
    /// No review channel was selected; unread stdin, scanned nothing.
    Absent,
    /// The exact bytes the trusted caller handed over.
    Bytes(&'a [u8]),
    /// Reading the channel failed before any bytes existed.
    ChannelError(String),
}

/// One protected-inputs evaluation mapped into report vocabulary.
#[derive(Debug, Clone)]
struct CfgParts {
    findings: Vec<Finding>,
    run: Run,
    channel_error: Option<String>,
}

fn finding(path: &str, severity: &str, message: String) -> Finding {
    Finding {
        rule_id: PROTECTED_RULE_ID.to_string(),
        severity: severity.to_string(),
        path: path.to_string(),
        line: 1,
        column: 1,
        message,
    }
}

fn cfg_run(drift: &[String], status: RunStatus, reason: Option<String>) -> Run {
    Run {
        tool: PROTECTED_INPUTS_TOOL.to_string(),
        required: true,
        status,
        rules: vec![PROTECTED_RULE_ID.to_string()],
        targets: drift.to_vec(),
        requested: Vec::new(),
        unsupported: Vec::new(),
        version: None,
        native_exit: None,
        reason,
    }
}

/// Build the `CFG-001` findings and run for one drift set. A matched
/// approval is advisory, a declined or absent review is an error
/// under a completed run, and a channel failure is an error under a
/// failed run, so the merged verdict is incomplete, not blocked.
fn cfg_parts(
    base_oid: &str,
    head_oid: &str,
    drift: &[String],
    review: ReviewInput<'_>,
) -> CfgParts {
    let make = |severity: &str, message: &dyn Fn(&str) -> String| {
        drift
            .iter()
            .map(|path| finding(path, severity, message(path)))
            .collect::<Vec<_>>()
    };
    let completed = |findings: Vec<Finding>| CfgParts {
        findings,
        run: cfg_run(drift, RunStatus::Completed, None),
        channel_error: None,
    };
    let channel = |message: &str| CfgParts {
        findings: make("error", &|path| {
            format!(
                "policy-changed: protected input {path:?} changed; \
                 review record could not be read: {message}"
            )
        }),
        run: cfg_run(
            drift,
            RunStatus::Failed,
            Some(format!("protected review channel error: {message}")),
        ),
        channel_error: Some(message.to_string()),
    };
    match review {
        ReviewInput::Absent => completed(make("error", &|path| {
            format!(
                "policy-changed: protected input {path:?} changed; \
                 review required (no review record supplied)"
            )
        })),
        ReviewInput::ChannelError(message) => channel(&message),
        ReviewInput::Bytes(bytes) => {
            match evaluate_review_record(bytes, base_oid, head_oid, drift) {
                ReviewOutcome::Approved(approved) => completed(make("advisory", &|path| {
                    format!(
                        "policy-changed: protected input {path:?} changed; \
                         review approved (review_id={}, reviewer={})",
                        approved.review_id, approved.reviewer
                    )
                })),
                ReviewOutcome::NotApproved(reason) => completed(make("error", &|path| {
                    format!(
                        "policy-changed: protected input {path:?} changed; \
                         review required ({reason})"
                    )
                })),
                ReviewOutcome::ChannelError(message) => channel(&message),
            }
        }
    }
}

/// A full commit OID in either repository object format: 40
/// (SHA-1) or 64 (SHA-256) hex digits.
fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn reason_only(base: Option<String>, head: Option<String>, reason: String) -> CheckOutcome {
    CheckOutcome {
        report: Report::new(base, head, Vec::new(), Vec::new(), Some(reason)),
        counters: Vec::new(),
        warnings: Vec::new(),
    }
}

/// Merge the base outcome (when it ran), the protected-inputs parts,
/// an optional scope evaluation, and extra incompleteness reasons
/// into one report; [`Report::new`] derives the verdict once.
fn merge(
    base: Option<CheckOutcome>,
    cfg: &CfgParts,
    scope_extra: Option<ScopeParts>,
    base_oid: &str,
    head_oid: &str,
    mut reasons: Vec<String>,
) -> CheckOutcome {
    let (mut findings, mut runs, mut counters, mut warnings, base_reason) = match base {
        Some(outcome) => {
            let CheckOutcome {
                report,
                counters,
                warnings,
            } = outcome;
            (
                report.findings().to_vec(),
                report.runs().to_vec(),
                counters,
                warnings,
                report.reason().map(str::to_string),
            )
        }
        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new(), None),
    };
    let mut reason_parts: Vec<String> = Vec::new();
    if let Some(reason) = &base_reason {
        reason_parts.push(reason.clone());
    }
    if let Some(parts) = &scope_extra {
        findings.extend(parts.findings.iter().cloned());
        runs.push(parts.run.clone());
        counters.extend(parts.counter.iter().cloned());
        warnings.extend(parts.warnings.iter().cloned());
        if let Some(reason) = &parts.reason {
            reason_parts.push(reason.clone());
        }
    }
    reason_parts.append(&mut reasons);
    findings.extend(cfg.findings.iter().cloned());
    runs.push(cfg.run.clone());
    CheckOutcome {
        report: Report::new(
            Some(base_oid.to_string()),
            Some(head_oid.to_string()),
            findings,
            runs,
            (!reason_parts.is_empty()).then(|| reason_parts.join("; ")),
        ),
        counters,
        warnings,
    }
}

fn scope_parts_for(
    cwd: &Path,
    request: Option<scope::ScopeRequest<'_>>,
    head_oid: &str,
    base_oid: &str,
    binding: &crate::BindingInfo,
) -> Option<ScopeParts> {
    request.map(|request| {
        let eval = scope::evaluate_scope(cwd, &request, head_oid, Some(base_oid));
        crate::scope_parts(&eval, Some(binding))
    })
}

/// Run the base checks over the head snapshot with the bindings
/// loaded from the base, or record why they could not run.
#[allow(clippy::too_many_arguments)]
fn run_base_checks(
    cwd: &Path,
    base_oid: &str,
    head_oid: &str,
    changeset: &Changeset,
    scope_request: Option<scope::ScopeRequest<'_>>,
    bindings: &base_bindings::BaseBindings,
    reasons: &mut Vec<String>,
    floor_bound: bool,
) -> (
    Option<CheckOutcome>,
    Option<ScopeParts>,
    Option<swe_adapter::python::PythonRun>,
) {
    if changeset.files.is_empty() {
        // No Python target: no suppression predicate and no Ruff run
        // are applicable, so none is fabricated. A requested scope
        // evaluation still joins the report on its own.
        let parts = scope_parts_for(cwd, scope_request, head_oid, base_oid, &bindings.scope);
        return (None, parts, None);
    }
    let expected_version = match base_bindings::load_expected_ruff_version(cwd, base_oid) {
        Ok(version) => version,
        Err(err) => {
            reasons.push(format!(
                "cannot load the expected Ruff version at base {base_oid}: {err}"
            ));
            return (None, None, None);
        }
    };
    let budget_parts = Some(file_budget::evaluate(
        cwd,
        base_oid,
        head_oid,
        &bindings.budget,
    ));
    // With a bound Python floor the shared lint-and-format outcome
    // is captured from the one Ruff execution; without a floor the
    // plain lint closure is used exactly as before.
    let captured = std::cell::RefCell::new(None);
    let floor_expected = floor_bound.then(|| expected_version.clone());
    let outcome = crate::orchestrate_full(
        base_oid,
        head_oid,
        &changeset.files,
        changeset.snapshot.root(),
        &Some(bindings.suppression.clone()),
        &Some(bindings.pin.clone()),
        scope_parts_for(cwd, scope_request, head_oid, base_oid, &bindings.scope),
        budget_parts,
        &expected_version,
        |root, targets| match &floor_expected {
            Some(expected) => {
                let run = swe_adapter::python::run_with_expected_version(expected, root, targets);
                let lint = run.lint.clone();
                *captured.borrow_mut() = Some(run);
                lint
            }
            None => ruff::run_with_expected_version(&expected_version, root, targets),
        },
    );
    (Some(outcome), None, captured.into_inner())
}

/// Check the explicit tree-to-tree pair `base`..`head`: run the base
/// checks over the head snapshot with the bindings effective at
/// `base`, report each changed protected input as a `CFG-001`
/// finding, and judge the optional review record against that pair.
/// Both OIDs must be full commit OIDs; refs, short forms, `HEAD`
/// inference, merge-base substitution, and worktree state are never
/// used. Unresolvable input or an unreadable binding, snapshot, or
/// review channel yields an incomplete report with the real reason.
pub fn check_protected(
    cwd: &Path,
    base: &str,
    head: &str,
    scope_request: Option<scope::ScopeRequest<'_>>,
    review: ReviewInput<'_>,
) -> CheckOutcome {
    for (label, oid) in [("base", base), ("head", head)] {
        if !is_full_oid(oid) {
            return reason_only(
                None,
                None,
                format!(
                    "protected-inputs check requires a full {label} commit OID \
                     (40 or 64 hex digits); got {oid:?}"
                ),
            );
        }
    }
    let base_oid = match git::resolve_commit(cwd, base) {
        Ok(oid) => oid,
        Err(err) => {
            return reason_only(
                None,
                None,
                format!("cannot resolve base commit {base}: {err}"),
            );
        }
    };
    let head_oid = match git::resolve_commit(cwd, head) {
        Ok(oid) => oid,
        Err(err) => {
            return reason_only(
                Some(base_oid),
                None,
                format!("cannot resolve head commit {head}: {err}"),
            );
        }
    };
    let diff = match scope_diff::collect_trees(cwd, &base_oid, &head_oid) {
        Ok(diff) => diff,
        Err(err) => {
            let reason = format!(
                "cannot determine the protected-input delta between \
                 {base_oid} and {head_oid}: {err}"
            );
            return reason_only(Some(base_oid), Some(head_oid), reason);
        }
    };
    let drift: Vec<String> = selector::protected_paths(diff.paths())
        .iter()
        .map(|path| (*path).to_string())
        .collect();
    let cfg = cfg_parts(&base_oid, &head_oid, &drift, review);

    let mut reasons: Vec<String> = Vec::new();
    if let Some(message) = &cfg.channel_error {
        reasons.push(format!("protected review channel error: {message}"));
    }
    let bindings = match base_bindings::load_bindings(cwd, &base_oid) {
        Ok(bindings) => bindings,
        Err(err) => {
            reasons.push(format!(
                "cannot load the effective bindings at base {base_oid}: {err}"
            ));
            return merge(None, &cfg, None, &base_oid, &head_oid, reasons);
        }
    };
    let changeset = match git::collect_resolved(cwd, &base_oid, &head_oid) {
        Ok(changeset) => changeset,
        Err(err) => {
            reasons.push(format!(
                "cannot collect the head snapshot between {base_oid} and \
                 {head_oid}: {err}"
            ));
            return merge(None, &cfg, None, &base_oid, &head_oid, reasons);
        }
    };
    let floor_gate = python_floor::load_gate(cwd, &base_oid);
    let floor_bound = matches!(floor_gate, python_floor::FloorGate::Bound(_));
    let edge_gate = edge_policy::load_gate(cwd, &base_oid);
    let shared_head = edge_policy::shared_head_graph(cwd, &head_oid, &floor_gate, &edge_gate);
    let shared_head_ref = shared_head.as_ref();
    let (base_outcome, scope_extra, captured) = run_base_checks(
        cwd,
        &base_oid,
        &head_oid,
        &changeset,
        scope_request,
        &bindings,
        &mut reasons,
        floor_bound,
    );
    let mut outcome = merge(
        base_outcome,
        &cfg,
        scope_extra,
        &base_oid,
        &head_oid,
        reasons,
    );
    outcome.report = match &floor_gate {
        python_floor::FloorGate::Disabled => outcome.report,
        python_floor::FloorGate::Failed(reason) => {
            let parts = python_floor::binding_failure_parts(reason);
            let reasons: Vec<String> = parts.reason.iter().cloned().collect();
            outcome
                .report
                .merge_parts(parts.findings, parts.runs, &reasons)
        }
        python_floor::FloorGate::Bound(prepared) => {
            let parts = python_floor::run_prepared(
                cwd,
                &base_oid,
                &head_oid,
                &changeset,
                prepared,
                captured.as_ref(),
                shared_head_ref,
            );
            let changed: Vec<(String, Vec<git::HeadLineRange>)> = changeset
                .files
                .iter()
                .map(|file| (file.path.clone(), file.head_ranges.clone()))
                .collect();
            python_floor::apply_floor(outcome.report, parts, captured.as_ref(), &changed)
        }
    };
    let rust_gate = rust_floor::load_gate(cwd, &base_oid);
    outcome.report = rust_floor::apply_rust_floor(
        outcome.report,
        &rust_gate,
        cwd,
        &base_oid,
        &head_oid,
        &changeset,
        &diff,
    );
    outcome.report =
        edge_policy::apply_edge(outcome.report, &edge_gate, cwd, &head_oid, shared_head_ref);
    let hygiene_gate = change_hygiene::load_gate(cwd, &base_oid);
    outcome.report = change_hygiene::apply_hygiene(
        outcome.report,
        &hygiene_gate,
        cwd,
        &base_oid,
        &head_oid,
        &diff,
        changeset.snapshot.root(),
    );
    let schema_gate = schema_description::load_gate(cwd, &base_oid);
    outcome.report =
        schema_description::apply_schema_description(outcome.report, &schema_gate, cwd, &head_oid);
    outcome
}

/// [`check_protected`] from the repository containing the current
/// directory.
pub fn check_protected_current(
    base: &str,
    head: &str,
    scope_request: Option<scope::ScopeRequest<'_>>,
    review: ReviewInput<'_>,
) -> CheckOutcome {
    match std::env::current_dir() {
        Ok(cwd) => check_protected(&cwd, base, head, scope_request, review),
        Err(err) => reason_only(
            None,
            None,
            format!("cannot determine current directory: {err}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;
    use swe_model::Verdict;
    use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

    const BASE_OID: &str = "1111111111111111111111111111111111111111";
    const HEAD_OID: &str = "2222222222222222222222222222222222222222";

    fn raw_finding(severity: &str) -> Finding {
        Finding {
            rule_id: "SUP-001".to_string(),
            severity: severity.to_string(),
            path: "sample.py".to_string(),
            line: 1,
            column: 1,
            message: "base finding".to_string(),
        }
    }

    fn required_run(tool: &str, status: RunStatus) -> Run {
        Run {
            tool: tool.to_string(),
            required: true,
            status,
            rules: Vec::new(),
            targets: vec!["sample.py".to_string()],
            requested: Vec::new(),
            unsupported: Vec::new(),
            version: None,
            native_exit: Some(0),
            reason: None,
        }
    }

    fn base(findings: Vec<Finding>, status: RunStatus, reason: Option<String>) -> CheckOutcome {
        CheckOutcome {
            report: Report::new(
                Some(BASE_OID.to_string()),
                Some(HEAD_OID.to_string()),
                findings,
                vec![required_run("ruff", status)],
                reason,
            ),
            counters: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn review_bytes(base: &str, head: &str, paths: &[&str], disposition: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "schema_version": 1,
            "base": base,
            "head": head,
            "paths": paths,
            "review_id": "review-123",
            "reviewer": "reviewer-name",
            "disposition": disposition,
        }))
        .expect("serialize review record")
    }

    #[test]
    fn merge_layering_keeps_incomplete_over_blocked_over_pass() {
        let drift = vec!["Cargo.lock".to_string()];
        let bytes = review_bytes(BASE_OID, HEAD_OID, &["Cargo.lock"], "approved");
        let parts = |review| cfg_parts(BASE_OID, HEAD_OID, &drift, review);
        let approved = parts(ReviewInput::Bytes(&bytes));
        let unapproved = parts(ReviewInput::Absent);
        let channel = parts(ReviewInput::Bytes(b"not json"));
        let clean = || Some(base(Vec::new(), RunStatus::Completed, None));
        let blocked = || Some(base(vec![raw_finding("error")], RunStatus::Completed, None));
        let run = |b, c: &CfgParts, r: Vec<String>| merge(b, c, None, BASE_OID, HEAD_OID, r);
        // Approved drift over clean checks passes as advisory;
        // unapproved drift blocks; approval never waives a blocker.
        let merged = run(clean(), &approved, Vec::new());
        assert_eq!(merged.report.verdict(), Verdict::Pass);
        assert_eq!(merged.report.findings()[0].severity, "advisory");
        assert_eq!(
            run(clean(), &unapproved, Vec::new())
                .report
                .verdict()
                .code(),
            1
        );
        assert_eq!(
            run(blocked(), &approved, Vec::new()).report.verdict(),
            Verdict::Blocked
        );
        // A channel failure outranks blockers; determined findings survive.
        let merged = run(
            blocked(),
            &channel,
            vec!["channel error: not valid JSON".into()],
        );
        assert_eq!(merged.report.verdict().code(), 2);
        assert_eq!(merged.report.findings().len(), 2);
        let reason = merged.report.reason().expect("channel reason");
        assert!(reason.contains("channel error"), "{reason}");
        // An incomplete base outcome keeps precedence; advisory survives.
        let failed = Some(base(
            Vec::new(),
            RunStatus::Failed,
            Some("run incomplete".into()),
        ));
        let merged = run(failed, &approved, Vec::new());
        assert_eq!(merged.report.verdict(), Verdict::Incomplete);
        assert!(
            merged
                .report
                .findings()
                .iter()
                .any(|f| f.severity == "advisory")
        );
    }

    #[test]
    fn merge_without_base_checks_never_fabricates_a_ruff_run() {
        let drift = vec![".github/workflows/aw-swe.yml".to_string()];
        let cfg = cfg_parts(BASE_OID, HEAD_OID, &drift, ReviewInput::Absent);
        // No Python target: only the protected-inputs run is reported.
        let merged = merge(None, &cfg, None, BASE_OID, HEAD_OID, Vec::new());
        assert_eq!(merged.report.verdict(), Verdict::Blocked);
        assert_eq!(merged.report.runs().len(), 1);
        assert_eq!(merged.report.runs()[0].tool, PROTECTED_INPUTS_TOOL);
        assert!(merged.report.runs()[0].is_completed());
        let merged = merge(
            None,
            &cfg,
            None,
            BASE_OID,
            HEAD_OID,
            vec!["bindings missing".into()],
        );
        assert_eq!(merged.report.verdict(), Verdict::Incomplete);
        assert_eq!(merged.report.runs().len(), 1);
    }

    #[test]
    fn cfg_findings_carry_path_review_state_and_channel_distinction() {
        let drift = vec!["rules/SUP-001.toml".to_string(), "Cargo.lock".to_string()];
        let paths = ["Cargo.lock", "rules/SUP-001.toml"];
        let bytes = review_bytes(BASE_OID, HEAD_OID, &paths, "approved");
        let approved = cfg_parts(BASE_OID, HEAD_OID, &drift, ReviewInput::Bytes(&bytes));
        assert!(approved.channel_error.is_none() && approved.run.is_completed());
        assert_eq!(approved.findings.len(), 2);
        for finding in &approved.findings {
            assert_eq!(finding.rule_id, "CFG-001");
            assert_eq!(finding.severity, "advisory");
            assert_eq!((finding.line, finding.column), (1, 1));
            assert!(
                finding.message.starts_with("policy-changed"),
                "{}",
                finding.message
            );
            assert!(
                finding.message.contains("review_id=review-123"),
                "{}",
                finding.message
            );
        }
        assert_eq!(approved.findings[0].path, "rules/SUP-001.toml");
        assert_eq!(approved.findings[1].path, "Cargo.lock");
        // A readable record for a stale head declines: error findings,
        // a completed run, and no review identity stamped anywhere.
        let stale = "3333333333333333333333333333333333333333";
        let bytes = review_bytes(BASE_OID, stale, &paths, "approved");
        let declined = cfg_parts(BASE_OID, HEAD_OID, &drift, ReviewInput::Bytes(&bytes));
        assert!(declined.channel_error.is_none() && declined.run.is_completed());
        assert!(declined.findings.iter().all(|f| f.severity == "error"
            && f.message.starts_with("policy-changed")
            && !f.message.contains("review-123")));
        // Unreadable bytes are a channel error, not a decline.
        let channel = cfg_parts(BASE_OID, HEAD_OID, &drift, ReviewInput::Bytes(b"[1,2"));
        assert!(channel.channel_error.is_some());
        assert_eq!(channel.run.status, RunStatus::Failed);
        assert!(
            channel
                .run
                .reason
                .expect("run reason")
                .contains("channel error")
        );
        assert!(channel.findings.iter().all(|f| f.severity == "error"));
    }

    #[test]
    fn non_full_oids_are_incomplete_without_runs() {
        let pairs = [
            ("main", HEAD_OID),
            (BASE_OID, "HEAD"),
            ("abc123", HEAD_OID),
            (BASE_OID, ""),
        ];
        for (base, head) in pairs {
            let outcome = check_protected(Path::new("."), base, head, None, ReviewInput::Absent);
            assert_eq!(
                outcome.report.verdict(),
                Verdict::Incomplete,
                "{base} {head}"
            );
            assert!(outcome.report.runs().is_empty(), "{base} {head}");
            let reason = outcome.report.reason().expect("reason recorded");
            assert!(reason.contains("full"), "{base} {head}: {reason}");
        }
    }

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-protected-inputs-test-{}-{counter}-{nanos}",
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
            cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
            let output = cmd.args(args).output().expect("run git");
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
            String::from_utf8_lossy(&self.git(&["rev-parse", "HEAD"]))
                .trim()
                .to_string()
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn rule_text(id: &str, verifier: &str, severity: &str) -> String {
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
             binding = {{ gate = \"gate\", required = {required}, severity = \"{severity}\" }}\n\
             precedence = \"{precedence}\"\n\
             verdict = \"code\"\n\
             bypass = []\n\
             fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
             evidence = []\n\
             status = \"active\"\n\
             owner = \"aw-swe\"\n"
        )
    }

    /// A base commit holding every applied binding record, a Ruff
    /// pin, a clean Python file, and a workflow; the head changes
    /// only the workflow, so no Python target exists between them.
    fn workflow_only_repo() -> (TestRepo, String, String) {
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        for (path, id, verifier, severity) in [
            (
                "rules/SUP-001.toml",
                "SUP-001",
                VERIFIER_SUPPRESSION,
                "error",
            ),
            ("rules/CFG-002.toml", "CFG-002", VERIFIER_PIN, "error"),
            ("rules/DEP-004.toml", "DEP-004", VERIFIER_BUDGET, "advisory"),
            ("rules/SCP-001.toml", "SCP-001", VERIFIER_SCOPE, "error"),
        ] {
            repo.write(path, &rule_text(id, verifier, severity));
        }
        repo.write("tools/ruff.lock", "ruff = \"9.9.9\"\n");
        repo.write(".github/workflows/aw-swe.yml", "name: gate\n");
        let base = repo.commit("base");
        repo.write(
            ".github/workflows/aw-swe.yml",
            "name: gate\non: [pull_request]\n",
        );
        let head = repo.commit("head");
        (repo, base, head)
    }

    #[test]
    fn workflow_only_drift_blocks_without_a_review_and_passes_advisory_when_approved() {
        let (repo, base, head) = workflow_only_repo();
        let drift = ".github/workflows/aw-swe.yml";
        let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
        assert_eq!(outcome.report.verdict(), Verdict::Blocked);
        assert_eq!(outcome.report.findings().len(), 1);
        let finding = &outcome.report.findings()[0];
        assert_eq!(finding.rule_id, "CFG-001");
        assert_eq!(finding.severity, "error");
        assert_eq!(finding.path, drift);
        assert_eq!((finding.line, finding.column), (1, 1));
        assert!(
            finding.message.starts_with("policy-changed"),
            "{}",
            finding.message
        );
        assert_eq!(outcome.report.runs().len(), 1);
        assert_eq!(outcome.report.runs()[0].tool, PROTECTED_INPUTS_TOOL);
        assert!(outcome.report.runs()[0].is_completed());
        assert!(outcome.report.runs().iter().all(|run| run.tool != "ruff"));
        let bytes = review_bytes(&base, &head, &[drift], "approved");
        let review = ReviewInput::Bytes(&bytes);
        let outcome = check_protected(&repo.root, &base, &head, None, review);
        assert_eq!(outcome.report.verdict(), Verdict::Pass);
        assert_eq!(outcome.report.findings().len(), 1);
        let finding = &outcome.report.findings()[0];
        assert_eq!(finding.severity, "advisory");
        assert!(
            finding.message.contains("review_id=review-123"),
            "{}",
            finding.message
        );
        assert!(outcome.report.runs().iter().all(|run| run.tool != "ruff"));
    }

    #[test]
    fn channel_failure_is_incomplete_while_a_stale_record_only_blocks() {
        let (repo, base, head) = workflow_only_repo();
        let drift = ".github/workflows/aw-swe.yml";
        let review = ReviewInput::Bytes(b"not json");
        let outcome = check_protected(&repo.root, &base, &head, None, review);
        assert_eq!(outcome.report.verdict().code(), 2);
        let reason = outcome.report.reason().expect("channel reason recorded");
        assert!(reason.contains("channel error"), "{reason}");
        let cfg_run = &outcome.report.runs()[0];
        assert_eq!(cfg_run.tool, PROTECTED_INPUTS_TOOL);
        assert_eq!(cfg_run.status, RunStatus::Failed);
        assert_eq!(outcome.report.findings().len(), 1);
        assert_eq!(outcome.report.findings()[0].severity, "error");
        let stale = "4444444444444444444444444444444444444444";
        let bytes = review_bytes(&base, stale, &[drift], "approved");
        let review = ReviewInput::Bytes(&bytes);
        let outcome = check_protected(&repo.root, &base, &head, None, review);
        assert_eq!(outcome.report.verdict(), Verdict::Blocked);
        assert!(outcome.report.reason().is_none());
        assert!(outcome.report.runs()[0].is_completed());
    }

    #[test]
    fn unresolvable_base_is_incomplete_with_the_real_reason() {
        let (repo, _base, head) = workflow_only_repo();
        let missing = "0000000000000000000000000000000000000000";
        let outcome = check_protected(&repo.root, missing, &head, None, ReviewInput::Absent);
        assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
        assert!(outcome.report.runs().is_empty());
        let reason = outcome.report.reason().expect("reason recorded");
        assert!(reason.contains("cannot resolve base"), "{reason}");
    }
}
