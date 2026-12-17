//! Evidence and review record binding for the review phase. An
//! evidence record binds one machine check outcome to the frozen
//! candidate digest and to the exact report bytes (pointer plus
//! SHA-256) under a caller-assigned artifact root. A review
//! record binds one reviewer disposition to the candidate digest,
//! the caller criterion set, and the digest of the exact evidence
//! set reviewed. The required set, criteria, and expected reviewer
//! and assessment identities always come from the caller context,
//! never from the records: self-declared claims such as an
//! `authority` field are outside both schemas and rejected at
//! parse time. Machine verdicts and reviewer dispositions are
//! reported separately; neither substitutes for the other.
//!
//! Canonical encoding: SHA-256 over a per-record domain prefix
//! (`aw-swe-receipt-evidence-v1\0`, `aw-swe-receipt-review-v1\0`,
//! `aw-swe-receipt-evidence-set-v1\0`) followed by compact JSON in
//! fixed field order. Report hashes are plain SHA-256 over the
//! exact bytes under the artifact root, so verification is by
//! content regardless of where the checkout or artifact root sits.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use swe_policy::scope::validate_posix_path;

use super::snapshot;
use super::types::{
    Context, Finding, Receipt, Result, SnapshotError, VerifyReport, check_token, hex, json_opt,
    json_string, sha256_hex,
};

pub const EVIDENCE_SCHEMA: &str = "aw-swe-receipt-evidence-v1";
pub const REVIEW_SCHEMA: &str = "aw-swe-receipt-review-v1";
const EVIDENCE_DOMAIN: &[u8] = b"aw-swe-receipt-evidence-v1\0";
const REVIEW_DOMAIN: &[u8] = b"aw-swe-receipt-review-v1\0";
const EVIDENCE_SET_DOMAIN: &[u8] = b"aw-swe-receipt-evidence-set-v1\0";

// ---------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------

/// Pointer to report bytes stored under the artifact root: a
/// portable POSIX-relative path plus the SHA-256 of the exact
/// bytes. The pointer never substitutes for the digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportPointer {
    pub path: String,
    pub sha256: String,
}

/// One machine check outcome bound to a candidate digest. The
/// machine verdict (`pass`/`blocked`/`incomplete`) is distinct
/// from any reviewer disposition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRecord {
    pub schema: String,
    pub kind: String,
    pub work_id: String,
    pub attempt_id: String,
    pub criterion_id: String,
    pub check: String,
    pub candidate_digest: String,
    pub machine_verdict: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub report: ReportPointer,
    pub evidence_digest: String,
}

/// One reviewer disposition bound to a candidate digest, the
/// criterion set, and the exact evidence set reviewed. Only the
/// caller can match the reviewer identity; the record itself is
/// not proof of who sent it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRecord {
    pub schema: String,
    pub kind: String,
    pub work_id: String,
    pub attempt_id: String,
    pub assessment_id: String,
    pub reviewer_id: String,
    pub criterion_set: Vec<String>,
    pub candidate_digest: String,
    pub evidence_digest: String,
    pub disposition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<ReportPointer>,
    pub review_digest: String,
}

// ---------------------------------------------------------------------------
// Parsing and validation
// ---------------------------------------------------------------------------

fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check_sha256(field: &str, value: &str, reason: &str) -> Result<()> {
    if !is_sha256_hex(value) {
        return Err(SnapshotError::new(
            reason,
            format!("{field} must be a SHA-256 hex digest (64 hex digits)"),
        ));
    }
    Ok(())
}

fn validate_pointer(pointer: &ReportPointer, reason: &str) -> Result<()> {
    validate_posix_path(&pointer.path).map_err(|err| {
        SnapshotError::new(
            reason,
            format!(
                "report path {:?} is not a portable relative path: {err}",
                pointer.path
            ),
        )
    })?;
    check_sha256("report sha256", &pointer.sha256, reason)
}

/// Parse and structurally validate one evidence record document.
/// Unknown fields (including self-declared authority claims) are
/// rejected, never believed.
pub fn parse_evidence(text: &str) -> Result<EvidenceRecord> {
    let record: EvidenceRecord = serde_json::from_str(text).map_err(|err| {
        SnapshotError::new(
            "invalid-evidence",
            format!("evidence record is not valid JSON: {err}"),
        )
    })?;
    if record.schema != EVIDENCE_SCHEMA {
        return Err(SnapshotError::new(
            "unsupported-evidence-schema",
            format!("expected {EVIDENCE_SCHEMA}, got {:?}", record.schema),
        ));
    }
    if record.kind != "evidence" {
        return Err(SnapshotError::new(
            "unsupported-evidence-kind",
            format!("expected evidence, got {:?}", record.kind),
        ));
    }
    for (field, value) in [
        ("work_id", &record.work_id),
        ("attempt_id", &record.attempt_id),
        ("criterion_id", &record.criterion_id),
        ("check", &record.check),
    ] {
        check_token(field, value, "invalid-evidence")?;
    }
    if !matches!(
        record.machine_verdict.as_str(),
        "pass" | "blocked" | "incomplete"
    ) {
        return Err(SnapshotError::new(
            "invalid-evidence",
            format!("unknown machine_verdict {:?}", record.machine_verdict),
        ));
    }
    if let Some(code) = record.exit_code {
        if record.machine_verdict == "pass" && code != 0 {
            return Err(SnapshotError::new(
                "invalid-evidence",
                "machine_verdict pass cannot carry a non-zero exit_code",
            ));
        }
        if record.machine_verdict != "pass" && code == 0 {
            return Err(SnapshotError::new(
                "invalid-evidence",
                "a non-pass machine_verdict cannot carry exit_code 0",
            ));
        }
    }
    if let Some(command) = &record.command {
        if command.is_empty() || command.trim() != command || command.chars().any(char::is_control)
        {
            return Err(SnapshotError::new(
                "invalid-evidence",
                "command must be a non-empty single-line string",
            ));
        }
    }
    check_sha256(
        "candidate_digest",
        &record.candidate_digest,
        "invalid-evidence",
    )?;
    validate_pointer(&record.report, "invalid-evidence")?;
    check_sha256(
        "evidence_digest",
        &record.evidence_digest,
        "invalid-evidence",
    )?;
    Ok(record)
}

/// Parse and structurally validate one review record document.
pub fn parse_review(text: &str) -> Result<ReviewRecord> {
    let record: ReviewRecord = serde_json::from_str(text).map_err(|err| {
        SnapshotError::new(
            "invalid-review",
            format!("review record is not valid JSON: {err}"),
        )
    })?;
    if record.schema != REVIEW_SCHEMA {
        return Err(SnapshotError::new(
            "unsupported-review-schema",
            format!("expected {REVIEW_SCHEMA}, got {:?}", record.schema),
        ));
    }
    if record.kind != "review" {
        return Err(SnapshotError::new(
            "unsupported-review-kind",
            format!("expected review, got {:?}", record.kind),
        ));
    }
    for (field, value) in [
        ("work_id", &record.work_id),
        ("attempt_id", &record.attempt_id),
        ("assessment_id", &record.assessment_id),
        ("reviewer_id", &record.reviewer_id),
    ] {
        check_token(field, value, "invalid-review")?;
    }
    for criterion in &record.criterion_set {
        check_token("criterion_set entry", criterion, "invalid-review")?;
    }
    if record
        .criterion_set
        .windows(2)
        .any(|pair| pair[0] >= pair[1])
    {
        return Err(SnapshotError::new(
            "invalid-review",
            "criterion_set must be sorted and duplicate-free",
        ));
    }
    if !matches!(
        record.disposition.as_str(),
        "pass" | "fail" | "changes_requested"
    ) {
        return Err(SnapshotError::new(
            "invalid-review",
            format!("unknown disposition {:?}", record.disposition),
        ));
    }
    check_sha256(
        "candidate_digest",
        &record.candidate_digest,
        "invalid-review",
    )?;
    check_sha256("evidence_digest", &record.evidence_digest, "invalid-review")?;
    if let Some(report) = &record.report {
        validate_pointer(report, "invalid-review")?;
    }
    check_sha256("review_digest", &record.review_digest, "invalid-review")?;
    Ok(record)
}

// ---------------------------------------------------------------------------
// Canonical encoding and digests
// ---------------------------------------------------------------------------

fn canonical_pointer(pointer: &ReportPointer) -> String {
    format!(
        "{{\"path\":{},\"sha256\":{}}}",
        json_string(&pointer.path),
        json_string(&pointer.sha256)
    )
}

/// The canonical payload over which the evidence digest is taken:
/// compact JSON in fixed field order. The `evidence_digest` field
/// itself is excluded.
pub fn evidence_canonical_payload(record: &EvidenceRecord) -> String {
    let exit_code = match record.exit_code {
        Some(code) => code.to_string(),
        None => "null".to_string(),
    };
    format!(
        "{{\"schema\":{},\"kind\":{},\"work_id\":{},\"attempt_id\":{},\"criterion_id\":{},\
         \"check\":{},\"candidate_digest\":{},\"machine_verdict\":{},\"exit_code\":{},\
         \"command\":{},\"report\":{}}}",
        json_string(&record.schema),
        json_string(&record.kind),
        json_string(&record.work_id),
        json_string(&record.attempt_id),
        json_string(&record.criterion_id),
        json_string(&record.check),
        json_string(&record.candidate_digest),
        json_string(&record.machine_verdict),
        exit_code,
        json_opt(&record.command),
        canonical_pointer(&record.report),
    )
}

/// The canonical payload over which the review digest is taken:
/// compact JSON in fixed field order. The `review_digest` field
/// itself is excluded.
pub fn review_canonical_payload(record: &ReviewRecord) -> String {
    let criteria = record
        .criterion_set
        .iter()
        .map(|c| json_string(c))
        .collect::<Vec<_>>()
        .join(",");
    let report = match &record.report {
        Some(pointer) => canonical_pointer(pointer),
        None => "null".to_string(),
    };
    format!(
        "{{\"schema\":{},\"kind\":{},\"work_id\":{},\"attempt_id\":{},\"assessment_id\":{},\
         \"reviewer_id\":{},\"criterion_set\":[{}],\"candidate_digest\":{},\
         \"evidence_digest\":{},\"disposition\":{},\"report\":{}}}",
        json_string(&record.schema),
        json_string(&record.kind),
        json_string(&record.work_id),
        json_string(&record.attempt_id),
        json_string(&record.assessment_id),
        json_string(&record.reviewer_id),
        criteria,
        json_string(&record.candidate_digest),
        json_string(&record.evidence_digest),
        json_string(&record.disposition),
        report,
    )
}

fn domain_digest(domain: &[u8], payload: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(payload.as_bytes());
    hex(&hasher.finalize())
}

pub(crate) fn evidence_digest(record: &EvidenceRecord) -> String {
    domain_digest(EVIDENCE_DOMAIN, &evidence_canonical_payload(record))
}

pub(crate) fn review_digest(record: &ReviewRecord) -> String {
    domain_digest(REVIEW_DOMAIN, &review_canonical_payload(record))
}

/// Digest of the exact evidence set: the recorded evidence
/// digests of the supplied records, ordered by (criterion_id,
/// check, evidence_digest) so input order never matters.
pub(crate) fn evidence_set_digest(records: &[EvidenceRecord]) -> String {
    let mut ordered: Vec<&EvidenceRecord> = records.iter().collect();
    ordered.sort_by(|a, b| {
        a.criterion_id
            .cmp(&b.criterion_id)
            .then_with(|| a.check.cmp(&b.check))
            .then_with(|| a.evidence_digest.cmp(&b.evidence_digest))
    });
    let payload = format!(
        "[{}]",
        ordered
            .iter()
            .map(|r| json_string(&r.evidence_digest))
            .collect::<Vec<_>>()
            .join(",")
    );
    domain_digest(EVIDENCE_SET_DOMAIN, &payload)
}

// ---------------------------------------------------------------------------
// Verify (review phase)
// ---------------------------------------------------------------------------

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

fn machine_verdict(ctx: &Context, evidence: &[EvidenceRecord]) -> String {
    if ctx.required_evidence.is_empty() {
        return "incomplete".to_string();
    }
    let mut saw_blocked = false;
    for required in &ctx.required_evidence {
        let Some(record) = evidence
            .iter()
            .find(|r| r.criterion_id == required.criterion_id && r.check == required.check)
        else {
            return "incomplete".to_string();
        };
        match record.machine_verdict.as_str() {
            "incomplete" => return "incomplete".to_string(),
            "blocked" => saw_blocked = true,
            _ => {}
        }
    }
    if saw_blocked {
        "blocked".to_string()
    } else {
        "pass".to_string()
    }
}

pub(crate) fn check_report_bytes(
    artifact_root: Option<&Path>,
    pointer: &ReportPointer,
    digest_code: &str,
    unreadable_reason: &str,
    findings: &mut Vec<Finding>,
    incomplete: &mut Option<SnapshotError>,
) {
    let Some(root) = artifact_root else {
        set_incomplete(
            incomplete,
            "missing-artifact-root",
            "a report pointer is present but no artifact root was supplied".to_string(),
        );
        return;
    };
    let mut path = root.to_path_buf();
    for segment in pointer.path.split('/') {
        path.push(segment);
    }
    match std::fs::read(&path) {
        Ok(bytes) => {
            if sha256_hex(&bytes) != pointer.sha256 {
                findings.push(finding(
                    digest_code,
                    Some(&pointer.path),
                    format!(
                        "report bytes at {:?} do not match the recorded digest",
                        pointer.path
                    ),
                ));
            }
        }
        Err(err) => set_incomplete(
            incomplete,
            unreadable_reason,
            format!(
                "cannot read report at {:?} under the artifact root: {err}",
                pointer.path
            ),
        ),
    }
}

fn review_report(
    receipt: &Receipt,
    verdict: &str,
    machine: String,
    review: Option<&ReviewRecord>,
    findings: Vec<Finding>,
    incomplete: Option<SnapshotError>,
) -> VerifyReport {
    let (reason, detail) = match &incomplete {
        Some(err) => (Some(err.reason.clone()), Some(err.detail.clone())),
        None => (None, None),
    };
    VerifyReport {
        schema: "aw-swe-receipt-verify-v1".to_string(),
        phase: "review".to_string(),
        verdict: verdict.to_string(),
        view: receipt.view.as_str().to_string(),
        candidate_digest: receipt.candidate_digest.clone(),
        machine_verdict: Some(machine),
        reviewer_disposition: review.map(|r| r.disposition.clone()),
        assessment_id: review.map(|r| r.assessment_id.clone()),
        findings,
        incomplete_reason: reason,
        incomplete_detail: detail,
    }
}

/// Verify the review phase: the frozen candidate must still match
/// a recapture, every required evidence run must be present and
/// bound with matching report bytes, and a reviewer record must
/// bind the candidate, the caller criterion set, and the exact
/// evidence set digest with a pass disposition. The machine
/// verdict is reported distinctly from the disposition; a
/// reviewer pass never erases a machine blocker or incomplete
/// outcome. Incomplete (exit 2) dominates mismatch (exit 1).
pub fn verify_review(
    cwd: &Path,
    ctx: &Context,
    receipt: &Receipt,
    evidence: &[EvidenceRecord],
    review: Option<&ReviewRecord>,
    artifact_root: Option<&Path>,
) -> VerifyReport {
    let machine = machine_verdict(ctx, evidence);
    let mut findings: Vec<Finding> = Vec::new();
    let mut incomplete: Option<SnapshotError> = None;

    for record in evidence {
        if evidence_digest(record) != record.evidence_digest {
            findings.push(finding(
                "evidence-digest-mismatch",
                Some(&record.report.path),
                format!(
                    "evidence record for criterion {:?} check {:?} does not match its canonical digest",
                    record.criterion_id, record.check
                ),
            ));
        }
    }
    if let Some(record) = review {
        if review_digest(record) != record.review_digest {
            findings.push(finding(
                "review-digest-mismatch",
                None,
                "review record does not match its canonical digest".to_string(),
            ));
        }
    }

    let candidate = snapshot::verify(cwd, ctx, receipt);
    if candidate.verdict == "incomplete" {
        let err = SnapshotError {
            reason: candidate
                .incomplete_reason
                .clone()
                .unwrap_or_else(|| "incomplete".to_string()),
            detail: candidate
                .incomplete_detail
                .clone()
                .unwrap_or_else(|| "candidate recapture is incomplete".to_string()),
        };
        return review_report(
            receipt,
            "incomplete",
            machine,
            review,
            candidate.findings,
            Some(err),
        );
    }
    if candidate.verdict == "mismatch" {
        findings.extend(candidate.findings);
    }

    for (absent, reason, detail) in [
        (
            ctx.reviewer_id.is_none(),
            "missing-expected-reviewer",
            "the context does not name the expected reviewer",
        ),
        (
            ctx.assessment_id.is_none(),
            "missing-expected-assessment",
            "the context does not name the expected assessment",
        ),
        (
            ctx.required_evidence.is_empty(),
            "missing-required-set",
            "the context declares no required evidence",
        ),
        (
            ctx.criteria.is_empty(),
            "missing-criteria-set",
            "the context declares no criteria",
        ),
    ] {
        if absent {
            set_incomplete(&mut incomplete, reason, detail.to_string());
        }
    }

    let required: BTreeSet<(&str, &str)> = ctx
        .required_evidence
        .iter()
        .map(|r| (r.criterion_id.as_str(), r.check.as_str()))
        .collect();
    let mut supplied: BTreeMap<(&str, &str), Vec<&EvidenceRecord>> = BTreeMap::new();
    for record in evidence {
        supplied
            .entry((record.criterion_id.as_str(), record.check.as_str()))
            .or_default()
            .push(record);
    }
    let mut missing: Vec<String> = Vec::new();
    for (criterion_id, check) in &required {
        match supplied.get(&(*criterion_id, *check)) {
            None => missing.push(format!("{criterion_id}/{check}")),
            Some(records) => {
                if records.len() > 1 {
                    findings.push(finding(
                        "duplicate-evidence",
                        None,
                        format!(
                            "criterion {criterion_id:?} check {check:?} has {} evidence records",
                            records.len()
                        ),
                    ));
                }
            }
        }
    }
    if !missing.is_empty() {
        findings.push(finding(
            "missing-evidence",
            None,
            format!("required evidence missing for: {}", missing.join(", ")),
        ));
        set_incomplete(
            &mut incomplete,
            "missing-evidence",
            format!("required evidence missing for: {}", missing.join(", ")),
        );
    }
    for ((criterion_id, check), _records) in &supplied {
        if !required.contains(&(*criterion_id, *check)) {
            findings.push(finding(
                "unexpected-evidence",
                None,
                format!(
                    "evidence for criterion {criterion_id:?} check {check:?} is not in the caller required set"
                ),
            ));
        }
    }
    for record in evidence {
        if record.candidate_digest != receipt.candidate_digest {
            findings.push(finding(
                "evidence-candidate-mismatch",
                Some(&record.report.path),
                format!(
                    "evidence for criterion {:?} check {:?} binds a different candidate digest",
                    record.criterion_id, record.check
                ),
            ));
        }
        if record.work_id != ctx.work_id || record.attempt_id != ctx.attempt_id {
            findings.push(finding(
                "evidence-context-mismatch",
                Some(&record.report.path),
                format!(
                    "evidence for criterion {:?} check {:?} differs in work/attempt from the context",
                    record.criterion_id, record.check
                ),
            ));
        }
    }

    for (criterion_id, check) in &required {
        if let Some(records) = supplied.get(&(*criterion_id, *check)) {
            if let Some(record) = records.first() {
                check_report_bytes(
                    artifact_root,
                    &record.report,
                    "report-digest-mismatch",
                    "report-unreadable",
                    &mut findings,
                    &mut incomplete,
                );
            }
        }
    }

    match machine.as_str() {
        "blocked" => findings.push(finding(
            "machine-blocked",
            None,
            "a required machine check reported blocked; a reviewer pass does not erase it"
                .to_string(),
        )),
        "incomplete" => {
            if evidence.iter().any(|r| {
                required.contains(&(r.criterion_id.as_str(), r.check.as_str()))
                    && r.machine_verdict == "incomplete"
            }) {
                findings.push(finding(
                    "machine-incomplete",
                    None,
                    "a required machine check reported incomplete; a reviewer pass does not erase it"
                        .to_string(),
                ));
                set_incomplete(
                    &mut incomplete,
                    "machine-incomplete",
                    "a required machine check reported incomplete".to_string(),
                );
            }
        }
        _ => {}
    }

    match review {
        None => {
            findings.push(finding(
                "missing-review",
                None,
                "no reviewer disposition record was supplied for the review phase".to_string(),
            ));
            set_incomplete(
                &mut incomplete,
                "missing-review",
                "no reviewer disposition record was supplied for the review phase".to_string(),
            );
        }
        Some(record) => {
            if record.work_id != ctx.work_id || record.attempt_id != ctx.attempt_id {
                findings.push(finding(
                    "review-context-mismatch",
                    None,
                    "review work/attempt differs from the context".to_string(),
                ));
            }
            if let Some(expected) = &ctx.assessment_id {
                if record.assessment_id != *expected {
                    findings.push(finding(
                        "assessment-mismatch",
                        None,
                        "review assessment_id differs from the context assessment".to_string(),
                    ));
                }
            }
            if let Some(expected) = &ctx.reviewer_id {
                if record.reviewer_id != *expected {
                    findings.push(finding(
                        "reviewer-mismatch",
                        None,
                        "review reviewer_id differs from the caller-expected reviewer".to_string(),
                    ));
                }
            }
            if record.candidate_digest != receipt.candidate_digest {
                findings.push(finding(
                    "review-candidate-mismatch",
                    None,
                    "review binds a different candidate digest than the frozen receipt".to_string(),
                ));
            }
            if record.criterion_set != ctx.criteria {
                findings.push(finding(
                    "criterion-mismatch",
                    None,
                    "review criterion_set differs from the caller criterion set".to_string(),
                ));
            }
            if record.evidence_digest != evidence_set_digest(evidence) {
                findings.push(finding(
                    "evidence-set-mismatch",
                    None,
                    "review does not bind the exact evidence set supplied".to_string(),
                ));
            }
            match record.disposition.as_str() {
                "fail" => findings.push(finding(
                    "review-disposition-fail",
                    None,
                    "reviewer disposition is fail, not pass".to_string(),
                )),
                "changes_requested" => findings.push(finding(
                    "review-changes-requested",
                    None,
                    "reviewer disposition is changes_requested, not pass".to_string(),
                )),
                _ => {}
            }
            if let Some(pointer) = &record.report {
                check_report_bytes(
                    artifact_root,
                    pointer,
                    "review-report-digest-mismatch",
                    "review-report-unreadable",
                    &mut findings,
                    &mut incomplete,
                );
            }
        }
    }

    let verdict = if incomplete.is_some() {
        "incomplete"
    } else if findings.is_empty() {
        "pass"
    } else {
        "mismatch"
    };
    review_report(receipt, verdict, machine, review, findings, incomplete)
}

#[cfg(test)]
#[path = "bindings_tests.rs"]
mod tests;
