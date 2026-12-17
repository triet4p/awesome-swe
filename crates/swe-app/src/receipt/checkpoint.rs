//! Checkpoint observation reconciliation (pre/post-checkpoint).
//!
//! The verifier only reconciles observations against the frozen
//! candidate and caller-approved context: staged view before the
//! operator commits, and target ref, linear parent chain,
//! per-commit partitions, cumulative delta, and leftover staged
//! delta after. It never stages, commits, or moves a ref, and
//! never certifies the operator grant: operator identity, review
//! digest, partitions, and protected-report digest are caller
//! expectations. An empty partition declaration means the derived
//! single-commit expectation (whole remaining candidate in one
//! operator commit on the frozen head); a declared stack assigns
//! one path set per commit in order.
//!
//! A required protected report is accepted only when its bytes
//! hash to the caller-declared digest and its base/head/verdict
//! bind the exact existing pair (the protected check result
//! shape, verdict 0). The report is produced outside the
//! verifier; a wrong head, tampered bytes, or a missing head is
//! never a pass, and no commit is forced to manufacture a head.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use super::bindings::{self, ReviewRecord};
use super::types::{
    Context, Entry, Finding, Receipt, SnapshotError, candidate_digest, check_protected_binding,
};
use super::view::{
    Prepared, PresentMap, candidate_end, check_preserved_staged, classify, compare_present,
    compare_to_candidate, delta_map, observe_index_map, prepare, remaining_paths, resolve_oid,
    tree_observed, walk_chain,
};

/// Checkpoint verify outcome; `tip_oid` is post-phase only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckpointReport {
    pub schema: String,
    pub phase: String,
    pub verdict: String,
    pub view: String,
    pub candidate_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operator_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip_oid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_digest: Option<String>,
    pub findings: Vec<Finding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incomplete_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incomplete_detail: Option<String>,
}

impl CheckpointReport {
    pub fn exit_code(&self) -> u8 {
        match self.verdict.as_str() {
            "pass" => 0,
            "mismatch" => 1,
            _ => 2,
        }
    }
}

fn finding(code: &str, path: Option<&str>, detail: String) -> Finding {
    Finding {
        code: code.to_string(),
        path: path.map(str::to_string),
        detail,
    }
}

fn set_incomplete(slot: &mut Option<SnapshotError>, reason: &str, detail: String) {
    if slot.is_none() {
        *slot = Some(SnapshotError::new(reason, detail));
    }
}

fn make_report(
    ctx: &Context,
    receipt: &Receipt,
    phase: &str,
    findings: Vec<Finding>,
    incomplete: Option<SnapshotError>,
    tip_oid: Option<String>,
    review_digest: Option<String>,
) -> CheckpointReport {
    let verdict = if incomplete.is_some() {
        "incomplete"
    } else if findings.is_empty() {
        "pass"
    } else {
        "mismatch"
    };
    let (reason, detail) = match &incomplete {
        Some(err) => (Some(err.reason.clone()), Some(err.detail.clone())),
        None => (None, None),
    };
    CheckpointReport {
        schema: "aw-swe-receipt-verify-v1".to_string(),
        phase: phase.to_string(),
        verdict: verdict.to_string(),
        view: receipt.view.as_str().to_string(),
        candidate_digest: receipt.candidate_digest.clone(),
        operator_id: ctx.operator_id.clone(),
        tip_oid,
        review_digest,
        findings,
        incomplete_reason: reason,
        incomplete_detail: detail,
    }
}

fn expected_partitions(ctx: &Context, remaining: &[String]) -> Vec<Vec<String>> {
    if !ctx.checkpoint_partitions.is_empty() {
        ctx.checkpoint_partitions.clone()
    } else if remaining.is_empty() {
        Vec::new()
    } else {
        vec![remaining.to_vec()]
    }
}

fn check_partition_spec(ctx: &Context, remaining: &[String], findings: &mut Vec<Finding>) {
    if ctx.checkpoint_partitions.is_empty() {
        return;
    }
    let remaining_set: BTreeSet<&str> = remaining.iter().map(String::as_str).collect();
    let mut declared: BTreeSet<&str> = BTreeSet::new();
    for partition in &ctx.checkpoint_partitions {
        for path in partition {
            declared.insert(path.as_str());
            if !remaining_set.contains(path.as_str()) {
                findings.push(finding(
                    "partition-spec-mismatch",
                    Some(path),
                    format!("partition path {path:?} is not in the remaining candidate"),
                ));
            }
        }
    }
    for path in remaining {
        if !declared.contains(path.as_str()) {
            findings.push(finding(
                "partition-spec-mismatch",
                Some(path),
                format!("remaining path {path:?} is in no partition"),
            ));
        }
    }
}

fn check_review_binding(
    ctx: &Context,
    receipt: &Receipt,
    review: Option<&ReviewRecord>,
    artifact_root: Option<&Path>,
    findings: &mut Vec<Finding>,
    incomplete: &mut Option<SnapshotError>,
) -> Option<String> {
    let Some(record) = review else {
        if ctx.expected_review_digest.is_some() {
            findings.push(finding(
                "missing-review",
                None,
                "no review record was supplied for a checkpoint binding a review digest".into(),
            ));
            set_incomplete(
                incomplete,
                "missing-review",
                "no review record supplied".into(),
            );
        }
        return None;
    };
    let computed = bindings::review_digest(record);
    let mut flag = |code: &str, bad: bool, detail: &str| {
        if bad {
            findings.push(finding(code, None, detail.to_string()));
        }
    };
    flag(
        "review-digest-mismatch",
        computed != record.review_digest,
        "review digest mismatch",
    );
    if let Some(expected) = &ctx.expected_review_digest {
        flag(
            "expected-review-mismatch",
            computed != *expected,
            "review digest differs from caller expectation",
        );
    }
    flag(
        "review-candidate-mismatch",
        record.candidate_digest != receipt.candidate_digest,
        "review binds another candidate",
    );
    flag(
        "review-context-mismatch",
        record.work_id != ctx.work_id || record.attempt_id != ctx.attempt_id,
        "review work/attempt differs",
    );
    if let Some(expected) = &ctx.assessment_id {
        flag(
            "assessment-mismatch",
            record.assessment_id != *expected,
            "review assessment differs",
        );
    }
    if let Some(expected) = &ctx.reviewer_id {
        flag(
            "reviewer-mismatch",
            record.reviewer_id != *expected,
            "review reviewer differs",
        );
    }
    match record.disposition.as_str() {
        "fail" => findings.push(finding(
            "review-disposition-fail",
            None,
            "disposition is fail".into(),
        )),
        "changes_requested" => findings.push(finding(
            "review-changes-requested",
            None,
            "disposition is changes_requested".into(),
        )),
        _ => {}
    }
    if let Some(pointer) = &record.report {
        bindings::check_report_bytes(
            artifact_root,
            pointer,
            "review-report-digest-mismatch",
            "review-report-unreadable",
            findings,
            incomplete,
        );
    }
    Some(computed)
}

struct Ready {
    findings: Vec<Finding>,
    incomplete: Option<SnapshotError>,
    review_digest: Option<String>,
    prepared: Prepared,
    frozen: PresentMap,
}

fn begin(
    cwd: &Path,
    ctx: &Context,
    receipt: &Receipt,
    phase: &str,
    review: Option<&ReviewRecord>,
    artifact_root: Option<&Path>,
) -> Result<Ready, CheckpointReport> {
    let mismatch =
        |findings: Vec<Finding>| make_report(ctx, receipt, phase, findings, None, None, None);
    let incomplete =
        |err: SnapshotError| make_report(ctx, receipt, phase, Vec::new(), Some(err), None, None);
        Box::new(make_report(
            ctx,
            receipt,
            phase,
            Vec::new(),
            Some(err),
            None,
            None,
        ))
    if candidate_digest(receipt) != receipt.candidate_digest {
        return Err(mismatch(vec![finding(
            "receipt-digest-mismatch",
            None,
            "candidate_digest does not match its payload".into(),
        )]));
    }
    let mut findings: Vec<Finding> = Vec::new();
    let pairs: [(&str, &str, &str); 8] = [
        ("work_id", &receipt.work_id, &ctx.work_id),
        ("attempt_id", &receipt.attempt_id, &ctx.attempt_id),
        ("repo_id", &receipt.repo_id, &ctx.repo_id),
        ("base_oid", &receipt.base_oid, &ctx.base_oid),
        ("target_ref", &receipt.target_ref, &ctx.target_ref),
        (
            "expected_head_oid",
            receipt.expected_head_oid.as_deref().unwrap_or(""),
            ctx.expected_head_oid.as_deref().unwrap_or(""),
        ),
        ("scope task", &receipt.scope_ref.task, &ctx.scope.task),
        ("scope oid", &receipt.scope_ref.oid, &ctx.scope.oid),
    ];
    for (field, recorded, expected) in pairs {
        if recorded != expected {
            findings.push(finding(
                "context-mismatch",
                None,
                format!("{field} differs between receipt and context"),
            ));
        }
    }
    if receipt.foreign_allow != ctx.foreign_paths {
        findings.push(finding(
            "context-mismatch",
            None,
            "foreign_allow differs".into(),
        ));
    }
    if let Some(view) = ctx.view
        && view != receipt.view
    {
        findings.push(finding(
            "context-mismatch",
            None,
            "view differs between receipt and context".into(),
        ));
    }
    if let Some(expected) = &receipt.expected_head_oid
        && *expected != receipt.head_oid
    {
        findings.push(finding(
            "context-mismatch",
            None,
            "expected_head_oid differs from frozen head_oid".into(),
        ));
    }
    if !findings.is_empty() {
        return Err(mismatch(findings));
    }
    if ctx.operator_id.is_none() {
        return Err(incomplete(SnapshotError::new(
            "missing-operator",
            "the context does not name the expected operator",
        )));
    }
    let prepared = match prepare(cwd, ctx) {
        Ok(prepared) => prepared,
        Err(err) => return Err(incomplete(err)),
    };
    if prepared.manifest_digest != receipt.scope_ref.digest {
        return Err(mismatch(vec![finding(
            "context-mismatch",
            None,
            "scope manifest digest differs".into(),
        )]));
    }
    let frozen_oid = match resolve_oid(&prepared.root, &receipt.head_oid, "head_oid") {
        Ok(oid) => oid,
        Err(err) => return Err(incomplete(err)),
    };
    if frozen_oid != receipt.head_oid.to_lowercase() {
        return Err(mismatch(vec![finding(
            "context-mismatch",
            None,
            "frozen head_oid does not resolve to itself".into(),
        )]));
    }
    let frozen = match tree_observed(&prepared.root, &frozen_oid) {
        Ok(tree) => tree,
        Err(err) => return Err(incomplete(err)),
    };
    let mut findings = Vec::new();
    let mut incomplete = None;
    let review_digest = check_review_binding(
        ctx,
        receipt,
        review,
        artifact_root,
        &mut findings,
        &mut incomplete,
    );
    Ok(Ready {
        findings,
        incomplete,
        review_digest,
        prepared,
        frozen,
    })
}

fn index_present(prepared: &Prepared) -> super::types::Result<PresentMap> {
    let observed = observe_index_map(prepared)?;
    let mut present = PresentMap::new();
    for (path, state) in observed {
        if let Some(entry) = state {
            present.insert(path, entry);
        }
    }
    Ok(present)
}

/// Pre-checkpoint: HEAD/ref still at the frozen head, staged view
/// is exactly the frozen candidate, foreign staging preserved.
pub fn verify_pre_checkpoint(
    cwd: &Path,
    ctx: &Context,
    receipt: &Receipt,
    review: Option<&ReviewRecord>,
    artifact_root: Option<&Path>,
) -> CheckpointReport {
    let ready = match begin(cwd, ctx, receipt, "pre-checkpoint", review, artifact_root) {
        Ok(ready) => ready,
        Err(report) => return *report,
    };
    let Ready {
        mut findings,
        incomplete,
        review_digest,
        prepared,
        frozen,
    } = ready;
    let done = |findings: Vec<Finding>, incomplete: Option<SnapshotError>| {
        make_report(
            ctx,
            receipt,
            "pre-checkpoint",
            findings,
            incomplete,
            None,
            review_digest.clone(),
        )
    };
    let frozen_oid = receipt.head_oid.to_lowercase();
    match resolve_oid(&prepared.root, "HEAD", "HEAD") {
        Ok(current) if current != frozen_oid => findings.push(finding(
            "head-moved",
            None,
            format!("HEAD moved from {frozen_oid} to {current}"),
        )),
        Ok(_) => {}
        Err(err) => return done(findings, Some(err)),
    }
    match resolve_oid(&prepared.root, &ctx.target_ref, "target_ref") {
        Ok(current) if current != frozen_oid => findings.push(finding(
            "wrong-tip",
            None,
            "target ref moved before the checkpoint commits".into(),
        )),
        Ok(_) => {}
        Err(err) => return done(findings, Some(err)),
    }
    let remaining = remaining_paths(receipt, &frozen);
    check_partition_spec(ctx, &remaining, &mut findings);
    let index = match index_present(&prepared) {
        Ok(index) => index,
        Err(err) => return done(findings, Some(err)),
    };
    compare_to_candidate(receipt, &index, "missing-from-staged", &mut findings);
    let staged = delta_map(&frozen, &index);
    check_preserved_staged(ctx, receipt, &prepared, &staged, false, &mut findings);
    done(findings, incomplete)
}

/// Post-checkpoint: tip/ref, linear chain from the base through
/// the frozen head, per-commit partitions, cumulative delta,
/// leftover staged delta, and the protected binding when required.
pub fn verify_post_checkpoint(
    cwd: &Path,
    ctx: &Context,
    receipt: &Receipt,
    review: Option<&ReviewRecord>,
    artifact_root: Option<&Path>,
    protected_bytes: Option<&[u8]>,
) -> CheckpointReport {
    let ready = match begin(cwd, ctx, receipt, "post-checkpoint", review, artifact_root) {
        Ok(ready) => ready,
        Err(report) => return *report,
    };
    let Ready {
        mut findings,
        mut incomplete,
        review_digest,
        prepared,
        frozen,
    } = ready;
    let done = |findings: Vec<Finding>, incomplete: Option<SnapshotError>, tip: Option<String>| {
        make_report(
            ctx,
            receipt,
            "post-checkpoint",
            findings,
            incomplete,
            tip,
            review_digest.clone(),
        )
    };
    let root = prepared.root.clone();
    let base_oid = prepared.base_oid.clone();
    let frozen_oid = receipt.head_oid.to_lowercase();
    let remaining = remaining_paths(receipt, &frozen);
    let partitions = expected_partitions(ctx, &remaining);
    check_partition_spec(ctx, &remaining, &mut findings);
    let tip_oid = match resolve_oid(&root, &ctx.target_ref, "target_ref") {
        Ok(oid) => oid,
        Err(err) => return done(findings, Some(err), None),
    };
    if let Some(expected) = &ctx.expected_tip_oid
        && *expected != tip_oid
    {
        findings.push(finding(
            "wrong-tip",
            None,
            format!("target ref tip {tip_oid} differs from expected {expected}"),
        ));
    }
    let (chain, broken) = match walk_chain(&root, &tip_oid, &base_oid) {
        Ok(pair) => pair,
        Err(err) => return done(findings, Some(err), Some(tip_oid)),
    };
    for (commit, parents) in &chain {
        if parents.len() > 1 {
            findings.push(finding(
                "non-linear-chain",
                Some(commit),
                format!("commit {commit} has {} parents", parents.len()),
            ));
        }
    }
    if broken {
        let last = chain
            .last()
            .map(|(commit, _)| commit.as_str())
            .unwrap_or(&tip_oid);
        findings.push(finding(
            "wrong-parent",
            Some(last),
            "parent chain ends before the base".into(),
        ));
    }
    // With nothing remaining, the derived expectation is zero
    // commits: tip at the frozen head is the completed checkpoint
    // and pre/post agree. A non-empty remainder needs a commit.
    let committed = tip_oid != base_oid && (tip_oid != frozen_oid || remaining.is_empty());
    let frozen_index = chain.iter().position(|(commit, _)| *commit == frozen_oid);
    let mut segment: Vec<(String, Vec<String>)> = Vec::new();
    if tip_oid == frozen_oid && !remaining.is_empty() {
        findings.push(finding(
            "checkpoint-not-committed",
            None,
            "target ref still points at the frozen head".into(),
        ));
    } else if !broken {
        match frozen_index {
            Some(index) => {
                segment = chain[..index].to_vec();
                segment.reverse();
            }
            None => {
                findings.push(finding(
                    "wrong-parent",
                    None,
                    "first checkpoint commit is not parented on the frozen head".into(),
                ));
                segment = chain.clone();
                segment.reverse();
            }
        }
    }
    if segment.len() > partitions.len() {
        findings.push(finding(
            "extra-commit",
            None,
            format!(
                "{} checkpoint commits but {} declared",
                segment.len(),
                partitions.len()
            ),
        ));
    } else if committed && !segment.is_empty() && segment.len() < partitions.len() {
        findings.push(finding(
            "missing-commit",
            None,
            format!(
                "{} checkpoint commits but {} declared",
                segment.len(),
                partitions.len()
            ),
        ));
    }
    let tip_tree = match tree_observed(&root, &tip_oid) {
        Ok(tree) => tree,
        Err(err) => return done(findings, Some(err), Some(tip_oid)),
    };
    compare_to_candidate(receipt, &tip_tree, "missing-from-tip", &mut findings);
    let base_tree = match tree_observed(&root, &base_oid) {
        Ok(tree) => tree,
        Err(err) => return done(findings, Some(err), Some(tip_oid)),
    };
    let inventory: BTreeSet<&str> = receipt.inventory.iter().map(|e| e.path.as_str()).collect();
    for path in delta_map(&base_tree, &tip_tree).keys() {
        if !inventory.contains(path.as_str()) {
            let (_in_scope, forbidden) = classify(&prepared.manifest, path);
            let code = if forbidden {
                "forbidden-delta"
            } else {
                "unexpected-in-tip"
            };
            findings.push(finding(
                code,
                Some(path),
                format!("tip delta at {path:?} is not in the candidate"),
            ));
        }
    }
    let entry_by_path: BTreeMap<&str, &Entry> = receipt
        .inventory
        .iter()
        .map(|e| (e.path.as_str(), e))
        .collect();
    let declared_paths: BTreeSet<&str> = partitions
        .iter()
        .flat_map(|p| p.iter().map(String::as_str))
        .collect();
    for (index, (commit, parents)) in segment.iter().enumerate() {
        let Some(assigned) = partitions.get(index) else {
            break;
        };
        let Some(parent) = parents.first() else { break };
        let commit_tree = match tree_observed(&root, commit) {
            Ok(tree) => tree,
            Err(err) => return done(findings, Some(err), Some(tip_oid)),
        };
        let parent_tree = match tree_observed(&root, parent) {
            Ok(tree) => tree,
            Err(err) => return done(findings, Some(err), Some(tip_oid)),
        };
        let commit_delta = delta_map(&parent_tree, &commit_tree);
        for path in assigned {
            match commit_delta.get(path) {
                None => findings.push(finding(
                    "partition-missing",
                    Some(path),
                    format!("commit {commit} lacks assigned path {path:?}"),
                )),
                Some(state) => {
                    let expected = entry_by_path
                        .get(path.as_str())
                        .map(|e| candidate_end(e))
                        .unwrap_or(None);
                    findings.extend(compare_present(path, &expected, state, "partition-missing"));
                }
            }
        }
        let assigned_set: BTreeSet<&str> = assigned.iter().map(String::as_str).collect();
        for path in commit_delta.keys() {
            if !assigned_set.contains(path.as_str()) {
                let detail = if declared_paths.contains(path.as_str()) {
                    format!("commit {commit} contains another partition's delta at {path:?}")
                } else {
                    format!("commit {commit} contains an unassigned delta at {path:?}")
                };
                findings.push(finding("partition-violation", Some(path), detail));
            }
        }
    }
    match index_present(&prepared) {
        Ok(index) => {
            let leftover = delta_map(&tip_tree, &index);
            check_preserved_staged(ctx, receipt, &prepared, &leftover, true, &mut findings);
        }
        Err(err) => incomplete = Some(err),
    }
    check_protected_binding(
        ctx,
        &base_oid,
        &tip_oid,
        committed,
        protected_bytes,
        &mut findings,
        &mut incomplete,
    );
    done(findings, incomplete, Some(tip_oid))
}
