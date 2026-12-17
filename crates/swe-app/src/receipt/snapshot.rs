//! Candidate snapshot capture and verification over a dirty tree.
//!
//! A receipt freezes the delta between an approved base commit and
//! one observed view of the repository: raw worktree bytes, the
//! staged blobs actually in the index, or the blobs in a head tree.
//! All three views are read-only: index entries and blob objects are
//! read with `ls-files`/`ls-tree`/`cat-file` under
//! `GIT_OPTIONAL_LOCKS=0`, so no clean filter runs, the index file is
//! never refreshed, and no ref moves. The approved scope manifest is
//! read at the caller-supplied scope commit, never from the
//! candidate, and only its path predicate (allow/forbid/extensions)
//! classifies paths; the wider scope evaluation over commit pairs is
//! unchanged. Expected identity, base, tip, and scope all come from
//! the caller-supplied context, never from the receipt itself.
//!
//! Canonical digest encoding: SHA-256 over the domain prefix
//! `aw-swe-receipt-candidate-v1\0` followed by the compact JSON
//! payload built in the types module (fixed field order, paths
//! sorted, `null` for absent modes/hashes). Content hashes are plain
//! SHA-256 over the exact bytes observed in each view.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub use super::types::{CONTEXT_SCHEMA, RECEIPT_SCHEMA};
pub use super::types::{
    Context, Entry, Finding, Receipt, Result, ScopeRef, ScopeRefRecord, SnapshotError,
    VerifyReport, View, parse_context, parse_receipt,
};
use super::types::{candidate_digest, is_full_oid};
use super::view::{
    Observed, Prepared, blob_sha256, classify, observe_for_view, prepare, resolve_oid,
    staged_foreign_entries,
};

// ---------------------------------------------------------------------------
// Delta construction and scope classification
// ---------------------------------------------------------------------------

fn build_entries(
    prepared: &Prepared,
    observed: &Observed,
    foreign_allow: &BTreeSet<String>,
) -> Result<(Vec<Entry>, Vec<Entry>)> {
    let root = &prepared.root;
    let mut cache = BTreeMap::new();
    let mut universe: BTreeSet<&str> = prepared.base_tree.keys().map(String::as_str).collect();
    universe.extend(observed.keys().map(String::as_str));
    let mut inventory = Vec::new();
    let mut foreign = Vec::new();
    for path in universe {
        let base = prepared.base_tree.get(path);
        let present = observed.get(path).cloned().flatten();
        let (status, mode, hash) = match (base, &present) {
            (None, None) => continue,
            (None, Some((mode, hash))) => ("add", Some(mode.clone()), Some(hash.clone())),
            (Some(_), None) => ("delete", None, None),
            (Some((base_mode, base_blob)), Some((mode, hash))) => {
                let base_hash = blob_sha256(root, base_blob, &mut cache)?;
                if *mode == *base_mode && *hash == base_hash {
                    continue;
                }
                ("modify", Some(mode.clone()), Some(hash.clone()))
            }
        };
        let (base_mode, base_hash) = match base {
            Some((mode, blob)) => (
                Some(mode.clone()),
                Some(blob_sha256(root, blob, &mut cache)?),
            ),
            None => (None, None),
        };
        let (in_scope, forbidden) = classify(&prepared.manifest, path);
        let mut entry = Entry {
            path: path.to_string(),
            status: status.to_string(),
            base_mode,
            base_sha256: base_hash,
            mode,
            sha256: hash,
            allowed: false,
            forbidden,
        };
        if in_scope {
            inventory.push(entry);
        } else {
            entry.allowed = !forbidden && foreign_allow.contains(path);
            foreign.push(entry);
        }
    }
    Ok((inventory, foreign))
}

// ---------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------

/// Freeze the candidate delta for `view` under the approved context.
/// `--head` is only meaningful for the head view and must be a full
/// commit OID; other views record the resolved `HEAD`.
pub fn capture(cwd: &Path, ctx: &Context, view: View, head: Option<&str>) -> Result<Receipt> {
    if view != View::Head && head.is_some() {
        return Err(SnapshotError::new(
            "invalid-argument",
            "--head is only valid with --view head",
        ));
    }
    let prepared = prepare(cwd, ctx)?;
    let head_oid = match view {
        View::Head => match head {
            Some(text) => {
                if !is_full_oid(text) {
                    return Err(SnapshotError::new(
                        "invalid-argument",
                        "--head must be a full commit OID (40 or 64 hex digits)",
                    ));
                }
                resolve_oid(&prepared.root, &text.to_lowercase(), "--head")?
            }
            None => resolve_oid(&prepared.root, "HEAD", "HEAD")?,
        },
        _ => resolve_oid(&prepared.root, "HEAD", "HEAD")?,
    };
    let observed = observe_for_view(&prepared, view, &head_oid)?;
    let allow: BTreeSet<String> = ctx.foreign_paths.iter().cloned().collect();
    let (inventory, foreign) = build_entries(&prepared, &observed, &allow)?;
    // Freeze the staged foreign surface from the index itself,
    // whatever the candidate view: checkpoint preservation binds
    // against this record, never against the capture view.
    let staged_foreign = staged_foreign_entries(&prepared, &head_oid, &allow)?;
    let mut receipt = Receipt {
        schema: RECEIPT_SCHEMA.to_string(),
        kind: "candidate".to_string(),
        view,
        work_id: ctx.work_id.clone(),
        attempt_id: ctx.attempt_id.clone(),
        repo_id: ctx.repo_id.clone(),
        base_oid: prepared.base_oid.clone(),
        target_ref: ctx.target_ref.clone(),
        expected_head_oid: ctx.expected_head_oid.clone(),
        head_oid,
        scope_ref: ScopeRefRecord {
            task: ctx.scope.task.clone(),
            oid: ctx.scope.oid.clone(),
            digest: prepared.manifest_digest.clone(),
        },
        foreign_allow: ctx.foreign_paths.clone(),
        inventory,
        foreign,
        staged_foreign,
        candidate_digest: String::new(),
    };
    receipt.candidate_digest = candidate_digest(&receipt);
    Ok(receipt)
}

// ---------------------------------------------------------------------------
// Verify (candidate phase)
// ---------------------------------------------------------------------------

fn finding(code: &str, path: Option<&str>, detail: String) -> Finding {
    Finding {
        code: code.to_string(),
        path: path.map(str::to_string),
        detail,
    }
}

fn report(
    receipt: &Receipt,
    verdict: &str,
    findings: Vec<Finding>,
    incomplete: Option<SnapshotError>,
) -> VerifyReport {
    let (reason, detail) = match &incomplete {
        Some(err) => (Some(err.reason.clone()), Some(err.detail.clone())),
        None => (None, None),
    };
    VerifyReport {
        schema: "aw-swe-receipt-verify-v1".to_string(),
        phase: "candidate".to_string(),
        verdict: verdict.to_string(),
        view: receipt.view.as_str().to_string(),
        candidate_digest: receipt.candidate_digest.clone(),
        machine_verdict: None,
        reviewer_disposition: None,
        assessment_id: None,
        findings,
        incomplete_reason: reason,
        incomplete_detail: detail,
    }
}

fn compare_entries(
    label: &str,
    recorded: &[Entry],
    observed: &[Entry],
    findings: &mut Vec<Finding>,
) {
    let recorded_map: BTreeMap<&str, &Entry> =
        recorded.iter().map(|e| (e.path.as_str(), e)).collect();
    let observed_map: BTreeMap<&str, &Entry> =
        observed.iter().map(|e| (e.path.as_str(), e)).collect();
    for (path, before) in &recorded_map {
        let Some(after) = observed_map.get(path) else {
            let code = if label == "inventory" {
                "missing-from-view"
            } else {
                "foreign-changed"
            };
            findings.push(finding(
                code,
                Some(path),
                format!("{label} path {path:?} was frozen but is absent from the recaptured view"),
            ));
            continue;
        };
        if before.status != after.status {
            findings.push(finding(
                "status-changed",
                Some(path),
                format!(
                    "{label} path {path:?} status changed from {} to {}",
                    before.status, after.status
                ),
            ));
        }
        if before.mode != after.mode {
            findings.push(finding(
                "mode-changed",
                Some(path),
                format!(
                    "{label} path {path:?} mode changed from {:?} to {:?}",
                    before.mode, after.mode
                ),
            ));
        }
        if before.sha256 != after.sha256 {
            findings.push(finding(
                "bytes-changed",
                Some(path),
                format!("{label} path {path:?} bytes changed since freeze"),
            ));
        }
        if label == "foreign"
            && (before.allowed != after.allowed || before.forbidden != after.forbidden)
        {
            findings.push(finding(
                "foreign-changed",
                Some(path),
                format!("{label} path {path:?} allowance changed since freeze"),
            ));
        }
    }
    for path in observed_map.keys() {
        if !recorded_map.contains_key(path) {
            findings.push(finding(
                "unexpected-in-view",
                Some(path),
                format!("{label} path {path:?} appears in the recaptured view but was not frozen"),
            ));
        }
    }
}

/// Verify a frozen candidate receipt against the current repository
/// state under a fresh caller-supplied context. The receipt's own
/// expected values never prove freshness: binding fields are compared
/// receipt-against-context first, then the view is recaptured and
/// compared entry by entry. Incomplete recapture dominates mismatch
/// findings collected earlier, never the reverse.
pub fn verify(cwd: &Path, ctx: &Context, receipt: &Receipt) -> VerifyReport {
    if candidate_digest(receipt) != receipt.candidate_digest {
        return report(
            receipt,
            "mismatch",
            vec![finding(
                "receipt-digest-mismatch",
                None,
                "receipt candidate_digest does not match its canonical payload".to_string(),
            )],
            None,
        );
    }
    let mut findings = Vec::new();
    let mut bind = |field: &str, recorded: &str, expected: &str| {
        if recorded != expected {
            findings.push(finding(
                "context-mismatch",
                None,
                format!("{field} differs between receipt and context"),
            ));
        }
    };
    bind("work_id", &receipt.work_id, &ctx.work_id);
    bind("attempt_id", &receipt.attempt_id, &ctx.attempt_id);
    bind("repo_id", &receipt.repo_id, &ctx.repo_id);
    bind("base_oid", &receipt.base_oid, &ctx.base_oid);
    bind("target_ref", &receipt.target_ref, &ctx.target_ref);
    bind(
        "expected_head_oid",
        receipt.expected_head_oid.as_deref().unwrap_or(""),
        ctx.expected_head_oid.as_deref().unwrap_or(""),
    );
    bind("scope task", &receipt.scope_ref.task, &ctx.scope.task);
    bind("scope oid", &receipt.scope_ref.oid, &ctx.scope.oid);
    if receipt.foreign_allow != ctx.foreign_paths {
        findings.push(finding(
            "context-mismatch",
            None,
            "foreign_allow differs between receipt and context".to_string(),
        ));
    }
    if let Some(view) = ctx.view {
        if view != receipt.view {
            findings.push(finding(
                "context-mismatch",
                None,
                format!(
                    "view differs between receipt ({}) and context ({})",
                    receipt.view.as_str(),
                    view.as_str()
                ),
            ));
        }
    }
    if let Some(expected) = &receipt.expected_head_oid {
        if *expected != receipt.head_oid {
            findings.push(finding(
                "context-mismatch",
                None,
                "expected_head_oid differs from the frozen head_oid".to_string(),
            ));
        }
    }
    if !findings.is_empty() {
        return report(receipt, "mismatch", findings, None);
    }

    let prepared = match prepare(cwd, ctx) {
        Ok(prepared) => prepared,
        Err(err) => return report(receipt, "incomplete", findings, Some(err)),
    };
    if prepared.manifest_digest != receipt.scope_ref.digest {
        findings.push(finding(
            "context-mismatch",
            None,
            "scope manifest digest differs between receipt and the approved scope commit"
                .to_string(),
        ));
        return report(receipt, "mismatch", findings, None);
    }

    if receipt.view != View::Head {
        match resolve_oid(&prepared.root, "HEAD", "HEAD") {
            Ok(current) if current != receipt.head_oid => {
                findings.push(finding(
                    "head-moved",
                    None,
                    format!(
                        "HEAD moved from {} at freeze to {current}",
                        receipt.head_oid
                    ),
                ));
            }
            Ok(_) => {}
            Err(err) => return report(receipt, "incomplete", findings, Some(err)),
        }
    }

    let observed = match observe_for_view(&prepared, receipt.view, &receipt.head_oid) {
        Ok(observed) => observed,
        Err(err) => return report(receipt, "incomplete", findings, Some(err)),
    };
    let allow: BTreeSet<String> = ctx.foreign_paths.iter().cloned().collect();
    let (inventory, foreign) = match build_entries(&prepared, &observed, &allow) {
        Ok(pair) => pair,
        Err(err) => return report(receipt, "incomplete", findings, Some(err)),
    };
    compare_entries("inventory", &receipt.inventory, &inventory, &mut findings);
    // Foreign paths are judged against the allowances, not merely
    // against the frozen record: an undeclared or forbidden delta is
    // a finding even when capture froze it unchanged, so freezing a
    // dirty tree cannot launder it. A declared foreign entry must
    // additionally match its frozen record exactly (compared below).
    for entry in &foreign {
        if entry.forbidden {
            findings.push(finding(
                "forbidden-delta",
                Some(&entry.path),
                format!("forbidden delta at {:?}", entry.path),
            ));
        } else if !entry.allowed {
            findings.push(finding(
                "foreign-delta",
                Some(&entry.path),
                format!("undeclared out-of-scope delta at {:?}", entry.path),
            ));
        }
    }
    compare_entries(
        "foreign-recorded",
        &receipt.foreign,
        &foreign,
        &mut findings,
    );
    // compare_entries reports recorded-but-absent and changed foreign
    // entries; unrecorded allowed appearances arrive as
    // unexpected-in-view and are reclassified below.
    for finding in findings.iter_mut() {
        if finding.code == "unexpected-in-view" && finding.path.is_some() {
            let path = finding.path.clone().expect("checked above");
            if foreign.iter().any(|e| e.path == path) {
                finding.code = "foreign-changed".to_string();
                finding.detail = format!("declared foreign path {path:?} appeared after freeze");
            }
        }
    }
    let verdict = if findings.is_empty() {
        "pass"
    } else {
        "mismatch"
    };
    report(receipt, verdict, findings, None)
}
