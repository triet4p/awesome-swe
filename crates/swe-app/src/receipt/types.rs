//! Receipt schemas, context validation, and the canonical digest
//! encoding. Expected values always come from the caller-supplied
//! context; see the snapshot module for capture and verify.

use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use swe_policy::scope::validate_posix_path;

pub const CONTEXT_SCHEMA: &str = "aw-swe-receipt-context-v1";
pub const RECEIPT_SCHEMA: &str = "aw-swe-receipt-v1";
const CANDIDATE_DOMAIN: &[u8] = b"aw-swe-receipt-candidate-v1\0";

// ---------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------

/// Which observed view a snapshot is taken over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    Worktree,
    Index,
    Head,
}

impl View {
    pub fn parse(text: &str) -> Option<View> {
        match text {
            "worktree" => Some(View::Worktree),
            "index" => Some(View::Index),
            "head" => Some(View::Head),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            View::Worktree => "worktree",
            View::Index => "index",
            View::Head => "head",
        }
    }
}

/// Approved scope reference inside a context: the manifest task and
/// the full commit OID at which the manifest is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeRef {
    pub task: String,
    pub oid: String,
}

/// One machine check the caller requires evidence for, identified
/// by the criterion it covers and the check name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequiredEvidence {
    pub criterion_id: String,
    pub check: String,
}

/// Caller-supplied approved context. Every expected value a verify
/// trusts comes from here, supplied independently of the receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub version: String,
    pub work_id: String,
    pub attempt_id: String,
    pub repo_id: String,
    pub base_oid: String,
    pub target_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_head_oid: Option<String>,
    pub scope: ScopeRef,
    /// Exact repo-relative paths whose out-of-scope delta is declared
    /// by the caller. Declared foreign delta is reported distinctly
    /// and never becomes part of the candidate inventory.
    #[serde(default)]
    pub foreign_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
    /// The criterion set a review must bind, from the caller.
    #[serde(default)]
    pub criteria: Vec<String>,
    /// Machine checks whose evidence the review phase requires.
    /// The required set comes from this caller-supplied list,
    /// never from the records being verified.
    #[serde(default)]
    pub required_evidence: Vec<RequiredEvidence>,
    /// Reviewer identity the caller expects for the review phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_id: Option<String>,
    /// Assessment (cycle/round) identity the caller expects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assessment_id: Option<String>,
    /// Operator identity the caller expects for the checkpoint
    /// phases. The caller matches the sender on a trusted channel;
    /// the value here is the expectation, never proof of sender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_id: Option<String>,
    /// Ordered stack partitions the operator may commit, one inner
    /// list per commit in commit order. Empty declares the derived
    /// single-commit expectation: the whole remaining candidate in
    /// exactly one operator commit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkpoint_partitions: Vec<Vec<String>>,
    /// Full tip OID the caller expects the target ref to resolve
    /// to after the checkpoint commits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_tip_oid: Option<String>,
    /// Digest of the reviewer record the caller expects the
    /// checkpoint to bind. When set, the checkpoint phases require
    /// that exact review record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_review_digest: Option<String>,
    /// Whether the criterion set requires a protected-inputs
    /// report bound to the exact base/head pair. Enforced by the
    /// post-checkpoint phase, the first point a head can exist.
    #[serde(default, skip_serializing_if = "is_false")]
    pub protected_required: bool,
    /// SHA-256 of the exact protected report bytes the caller
    /// accepts, as produced by running the protected check on the
    /// exact base/head pair outside the verifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected_report_sha256: Option<String>,
}

/// Scope binding recorded in a receipt: task, OID, and the SHA-256 of
/// the manifest bytes read at that OID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeRefRecord {
    pub task: String,
    pub oid: String,
    pub digest: String,
}

/// One delta entry against the base tree. A deletion is a tombstone:
/// `mode` and `sha256` are `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub status: String,
    pub base_mode: Option<String>,
    pub base_sha256: Option<String>,
    pub mode: Option<String>,
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub forbidden: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The versioned candidate envelope produced by capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub schema: String,
    pub kind: String,
    pub view: View,
    pub work_id: String,
    pub attempt_id: String,
    pub repo_id: String,
    pub base_oid: String,
    pub target_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_head_oid: Option<String>,
    pub head_oid: String,
    pub scope_ref: ScopeRefRecord,
    pub foreign_allow: Vec<String>,
    pub inventory: Vec<Entry>,
    pub foreign: Vec<Entry>,
    /// Out-of-scope delta already staged in the index at capture
    /// time, frozen from the index surface whatever the candidate
    /// capture view was. The checkpoint phases bind preserved
    /// staging against this record only; a worktree-only foreign
    /// change creates no staged record and no obligation.
    #[serde(default)]
    pub staged_foreign: Vec<Entry>,
    pub candidate_digest: String,
}

/// Why a capture or verify could not complete. Always incomplete
/// (exit 2 at the CLI): the check set is never narrowed to report
/// green over unreadable inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotError {
    pub reason: String,
    pub detail: String,
}

impl SnapshotError {
    pub(crate) fn new(reason: &str, detail: impl Into<String>) -> SnapshotError {
        SnapshotError {
            reason: reason.to_string(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason, self.detail)
    }
}

impl std::error::Error for SnapshotError {}

pub type Result<T, E = SnapshotError> = std::result::Result<T, E>;

/// One verify finding with a stable machine-readable code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub detail: String,
}

/// Verify outcome. The review phase additionally reports the
/// machine verdict and the reviewer disposition as separate
/// fields: neither ever substitutes for the other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VerifyReport {
    pub schema: String,
    pub phase: String,
    pub verdict: String,
    pub view: String,
    pub candidate_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_verdict: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewer_disposition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assessment_id: Option<String>,
    pub findings: Vec<Finding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incomplete_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incomplete_detail: Option<String>,
}

impl VerifyReport {
    pub fn exit_code(&self) -> u8 {
        match self.verdict.as_str() {
            "pass" => 0,
            "mismatch" => 1,
            _ => 2,
        }
    }
}

// ---------------------------------------------------------------------------
// Parsing and validation
// ---------------------------------------------------------------------------

pub(crate) fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn check_token(field: &str, value: &str, reason: &str) -> Result<()> {
    if value.is_empty() || value.trim() != value || value.chars().any(char::is_control) {
        return Err(SnapshotError::new(
            reason,
            format!("{field} must be a non-empty single-line token"),
        ));
    }
    Ok(())
}

fn normalize_sha256(field: &str, value: &str) -> Result<String> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SnapshotError::new(
            "invalid-context",
            format!("{field} must be a SHA-256 hex digest (64 hex digits)"),
        ));
    }
    Ok(value.to_lowercase())
}

fn normalize_oid(field: &str, value: &str) -> Result<String> {
    if !is_full_oid(value) {
        return Err(SnapshotError::new(
            "invalid-context",
            format!("{field} must be a full commit OID (40 or 64 hex digits)"),
        ));
    }
    Ok(value.to_lowercase())
}

/// Parse and validate a caller-supplied context document. OID fields
/// are normalized to lowercase; `foreign_paths` is sorted and
/// deduplicated so receipt binding is deterministic.
pub fn parse_context(text: &str) -> Result<Context> {
    let mut ctx: Context = serde_json::from_str(text).map_err(|err| {
        SnapshotError::new(
            "invalid-context",
            format!("context is not valid JSON: {err}"),
        )
    })?;
    if ctx.version != CONTEXT_SCHEMA {
        return Err(SnapshotError::new(
            "unsupported-context-version",
            format!("expected {CONTEXT_SCHEMA}, got {:?}", ctx.version),
        ));
    }
    check_token("work_id", &ctx.work_id, "invalid-context")?;
    check_token("attempt_id", &ctx.attempt_id, "invalid-context")?;
    check_token("repo_id", &ctx.repo_id, "invalid-context")?;
    if ctx.target_ref.is_empty()
        || ctx
            .target_ref
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(SnapshotError::new(
            "invalid-context",
            "target_ref must be a single-line ref without whitespace",
        ));
    }
    let task_chars_ok = ctx
        .scope
        .task
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && ctx
            .scope
            .task
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !task_chars_ok {
        return Err(SnapshotError::new(
            "invalid-context",
            format!("scope task is not a safe token: {:?}", ctx.scope.task),
        ));
    }
    ctx.base_oid = normalize_oid("base_oid", &ctx.base_oid)?;
    ctx.scope.oid = normalize_oid("scope.oid", &ctx.scope.oid)?;
    if let Some(expected) = &ctx.expected_head_oid {
        ctx.expected_head_oid = Some(normalize_oid("expected_head_oid", expected)?);
    }
    for path in &ctx.foreign_paths {
        validate_posix_path(path).map_err(|err| {
            SnapshotError::new("invalid-context", format!("foreign path {path:?}: {err}"))
        })?;
    }
    ctx.foreign_paths.sort();
    ctx.foreign_paths.dedup();
    for criterion in &ctx.criteria {
        check_token("criteria entry", criterion, "invalid-context")?;
    }
    ctx.criteria.sort();
    ctx.criteria.dedup();
    for required in &ctx.required_evidence {
        check_token(
            "required_evidence criterion_id",
            &required.criterion_id,
            "invalid-context",
        )?;
        check_token(
            "required_evidence check",
            &required.check,
            "invalid-context",
        )?;
        if !ctx.criteria.contains(&required.criterion_id) {
            return Err(SnapshotError::new(
                "invalid-context",
                format!(
                    "required_evidence criterion_id {:?} is not in the caller criteria set",
                    required.criterion_id
                ),
            ));
        }
    }
    ctx.required_evidence.sort_by(|a, b| {
        a.criterion_id
            .cmp(&b.criterion_id)
            .then_with(|| a.check.cmp(&b.check))
    });
    if ctx
        .required_evidence
        .windows(2)
        .any(|pair| pair[0] == pair[1])
    {
        return Err(SnapshotError::new(
            "invalid-context",
            "required_evidence contains a duplicate (criterion_id, check) pair",
        ));
    }
    if let Some(reviewer) = &ctx.reviewer_id {
        check_token("reviewer_id", reviewer, "invalid-context")?;
    }
    if let Some(assessment) = &ctx.assessment_id {
        check_token("assessment_id", assessment, "invalid-context")?;
    }
    if let Some(operator) = &ctx.operator_id {
        check_token("operator_id", operator, "invalid-context")?;
    }
    if let Some(tip) = &ctx.expected_tip_oid {
        ctx.expected_tip_oid = Some(normalize_oid("expected_tip_oid", tip)?);
    }
    if let Some(digest) = &ctx.expected_review_digest {
        ctx.expected_review_digest = Some(normalize_sha256("expected_review_digest", digest)?);
    }
    if let Some(digest) = &ctx.protected_report_sha256 {
        ctx.protected_report_sha256 = Some(normalize_sha256("protected_report_sha256", digest)?);
    }
    let mut partitioned: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for partition in &mut ctx.checkpoint_partitions {
        if partition.is_empty() {
            return Err(SnapshotError::new(
                "invalid-context",
                "checkpoint_partitions entries must not be empty",
            ));
        }
        for path in partition.iter() {
            validate_posix_path(path).map_err(|err| {
                SnapshotError::new(
                    "invalid-context",
                    format!("checkpoint partition path {path:?}: {err}"),
                )
            })?;
        }
        partition.sort();
        partition.dedup();
        for path in partition.iter() {
            if !partitioned.insert(path.as_str()) {
                return Err(SnapshotError::new(
                    "invalid-context",
                    format!("checkpoint path {path:?} appears in more than one partition"),
                ));
            }
        }
    }
    Ok(ctx)
}

/// Parse and structurally validate a receipt document.
pub fn parse_receipt(text: &str) -> Result<Receipt> {
    let receipt: Receipt = serde_json::from_str(text).map_err(|err| {
        SnapshotError::new(
            "invalid-receipt",
            format!("receipt is not valid JSON: {err}"),
        )
    })?;
    if receipt.schema != RECEIPT_SCHEMA {
        return Err(SnapshotError::new(
            "unsupported-receipt-schema",
            format!("expected {RECEIPT_SCHEMA}, got {:?}", receipt.schema),
        ));
    }
    if receipt.kind != "candidate" {
        return Err(SnapshotError::new(
            "unsupported-receipt-kind",
            format!("expected candidate, got {:?}", receipt.kind),
        ));
    }
    for entry in receipt.inventory.iter().chain(receipt.foreign.iter()) {
        if !matches!(entry.status.as_str(), "add" | "modify" | "delete") {
            return Err(SnapshotError::new(
                "invalid-receipt",
                format!(
                    "entry {:?} has unknown status {:?}",
                    entry.path, entry.status
                ),
            ));
        }
        validate_posix_path(&entry.path).map_err(|err| {
            SnapshotError::new(
                "invalid-receipt",
                format!("entry path {:?}: {err}", entry.path),
            )
        })?;
    }
    Ok(receipt)
}

// ---------------------------------------------------------------------------
// Canonical encoding and digests
// ---------------------------------------------------------------------------

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub(crate) fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

pub(crate) fn json_opt(value: &Option<String>) -> String {
    match value {
        Some(text) => json_string(text),
        None => "null".to_string(),
    }
}

fn canonical_entry(entry: &Entry) -> String {
    let mut out = format!(
        "{{\"path\":{},\"status\":{},\"base_mode\":{},\"base_sha256\":{},\"mode\":{},\"sha256\":{}",
        json_string(&entry.path),
        json_string(&entry.status),
        json_opt(&entry.base_mode),
        json_opt(&entry.base_sha256),
        json_opt(&entry.mode),
        json_opt(&entry.sha256),
    );
    if entry.allowed {
        out.push_str(",\"allowed\":true");
    }
    if entry.forbidden {
        out.push_str(",\"forbidden\":true");
    }
    out.push('}');
    out
}

/// The canonical payload over which the candidate digest is taken:
/// compact JSON, fixed field order as declared on [`Receipt`],
/// inventory and foreign entries in their recorded (path-sorted)
/// order. The `candidate_digest` field itself is excluded.
pub fn canonical_payload(receipt: &Receipt) -> String {
    let list = |entries: &[Entry]| {
        entries
            .iter()
            .map(canonical_entry)
            .collect::<Vec<_>>()
            .join(",")
    };
    let foreign_allow = receipt
        .foreign_allow
        .iter()
        .map(|p| json_string(p))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"schema\":{},\"kind\":{},\"view\":{},\"work_id\":{},\"attempt_id\":{},\"repo_id\":{},\
         \"base_oid\":{},\"target_ref\":{},\"expected_head_oid\":{},\"head_oid\":{},\
         \"scope_ref\":{{\"task\":{},\"oid\":{},\"digest\":{}}},\"foreign_allow\":[{}],\
         \"inventory\":[{}],\"foreign\":[{}],\"staged_foreign\":[{}]}}",
        json_string(&receipt.schema),
        json_string(&receipt.kind),
        json_string(receipt.view.as_str()),
        json_string(&receipt.work_id),
        json_string(&receipt.attempt_id),
        json_string(&receipt.repo_id),
        json_string(&receipt.base_oid),
        json_string(&receipt.target_ref),
        json_opt(&receipt.expected_head_oid),
        json_string(&receipt.head_oid),
        json_string(&receipt.scope_ref.task),
        json_string(&receipt.scope_ref.oid),
        json_string(&receipt.scope_ref.digest),
        foreign_allow,
        list(&receipt.inventory),
        list(&receipt.foreign),
        list(&receipt.staged_foreign),
    )
}

/// Bind protected report bytes to the caller-declared digest and
/// the exact base/head pair. The report shape is the protected
/// check result: `base`/`head` full OIDs plus a numeric verdict
/// (`0` pass, `1` blocked, `2` incomplete). Bytes that do not
/// hash to the declared digest are a mismatch; malformed or
/// absent required inputs are incomplete, never a pass.
pub(crate) fn check_protected_binding(
    ctx: &Context,
    base_oid: &str,
    tip_oid: &str,
    committed: bool,
    protected_bytes: Option<&[u8]>,
    findings: &mut Vec<Finding>,
    incomplete: &mut Option<SnapshotError>,
) {
    let set_incomplete = |slot: &mut Option<SnapshotError>, reason: &str, detail: &str| {
        if slot.is_none() {
            *slot = Some(SnapshotError::new(reason, detail.to_string()));
        }
    };
    if !ctx.protected_required && protected_bytes.is_none() {
        return;
    }
    if ctx.protected_required && !committed {
        set_incomplete(
            incomplete,
            "missing-head",
            "protected report required but no checkpoint head exists",
        );
        return;
    }
    let Some(bytes) = protected_bytes else {
        set_incomplete(
            incomplete,
            "missing-protected-report",
            "protected report required but none supplied",
        );
        return;
    };
    let Some(expected_digest) = &ctx.protected_report_sha256 else {
        set_incomplete(
            incomplete,
            "missing-protected-digest",
            "protected report supplied without a declared digest",
        );
        return;
    };
    if sha256_hex(bytes) != *expected_digest {
        findings.push(Finding {
            code: "protected-report-digest-mismatch".to_string(),
            path: None,
            detail: "protected report bytes differ from the declared digest".to_string(),
        });
        return;
    }
    let value: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(err) => {
            set_incomplete(
                incomplete,
                "invalid-protected-report",
                &format!("protected report is not valid JSON: {err}"),
            );
            return;
        }
    };
    let (Some(reported_base), Some(reported_head)) = (
        value.get("base").and_then(serde_json::Value::as_str),
        value.get("head").and_then(serde_json::Value::as_str),
    ) else {
        set_incomplete(
            incomplete,
            "invalid-protected-report",
            "protected report lacks base/head",
        );
        return;
    };
    let mut flag = |code: &str, bad: bool, detail: &str| {
        if bad {
            findings.push(Finding {
                code: code.to_string(),
                path: None,
                detail: detail.to_string(),
            });
        }
    };
    flag(
        "protected-base-mismatch",
        reported_base != base_oid,
        "protected report base differs",
    );
    flag(
        "protected-head-mismatch",
        reported_head != tip_oid,
        "protected report head differs from the observed tip",
    );
    match value.get("verdict").and_then(serde_json::Value::as_i64) {
        Some(0) => {}
        Some(1) => flag("protected-blocked", true, "protected verdict is blocked"),
        Some(2) => set_incomplete(
            incomplete,
            "protected-incomplete",
            "protected verdict is incomplete",
        ),
        _ => set_incomplete(
            incomplete,
            "invalid-protected-report",
            "protected verdict missing or not numeric",
        ),
    }
}

pub(crate) fn candidate_digest(receipt: &Receipt) -> String {
    let mut hasher = Sha256::new();
    hasher.update(CANDIDATE_DOMAIN);
    hasher.update(canonical_payload(receipt).as_bytes());
    hex(&hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, status: &str) -> Entry {
        Entry {
            path: path.to_string(),
            status: status.to_string(),
            base_mode: Some("100644".to_string()),
            base_sha256: Some("aa".to_string()),
            mode: Some("100644".to_string()),
            sha256: Some("bb".to_string()),
            allowed: false,
            forbidden: false,
        }
    }

    #[test]
    fn candidate_digest_matches_handwritten_canonical_payload() {
        let mut foreign_entry = Entry {
            status: "modify".to_string(),
            allowed: true,
            ..entry("foreign.txt", "modify")
        };
        foreign_entry.mode = None;
        foreign_entry.sha256 = None;
        let receipt = Receipt {
            schema: RECEIPT_SCHEMA.to_string(),
            kind: "candidate".to_string(),
            view: View::Worktree,
            work_id: "w".to_string(),
            attempt_id: "a".to_string(),
            repo_id: "r".to_string(),
            base_oid: "b".repeat(40),
            target_ref: "refs/heads/main".to_string(),
            expected_head_oid: None,
            head_oid: "c".repeat(40),
            scope_ref: ScopeRefRecord {
                task: "t".to_string(),
                oid: "d".repeat(40),
                digest: "e".repeat(64),
            },
            foreign_allow: vec!["foreign.txt".to_string()],
            inventory: vec![entry("src/x.txt", "modify")],
            foreign: vec![foreign_entry],
            staged_foreign: Vec::new(),
            candidate_digest: String::new(),
        };
        let expected = format!(
            "{{\"schema\":\"aw-swe-receipt-v1\",\"kind\":\"candidate\",\"view\":\"worktree\",\
             \"work_id\":\"w\",\"attempt_id\":\"a\",\"repo_id\":\"r\",\
             \"base_oid\":\"{}\",\"target_ref\":\"refs/heads/main\",\"expected_head_oid\":null,\
             \"head_oid\":\"{}\",\"scope_ref\":{{\"task\":\"t\",\"oid\":\"{}\",\"digest\":\"{}\"}},\
             \"foreign_allow\":[\"foreign.txt\"],\
             \"inventory\":[{{\"path\":\"src/x.txt\",\"status\":\"modify\",\"base_mode\":\"100644\",\
             \"base_sha256\":\"aa\",\"mode\":\"100644\",\"sha256\":\"bb\"}}],\
             \"foreign\":[{{\"path\":\"foreign.txt\",\"status\":\"modify\",\"base_mode\":\"100644\",\
             \"base_sha256\":\"aa\",\"mode\":null,\"sha256\":null,\"allowed\":true}}],\
             \"staged_foreign\":[]}}",
            "b".repeat(40),
            "c".repeat(40),
            "d".repeat(40),
            "e".repeat(64),
        );
        assert_eq!(canonical_payload(&receipt), expected);
        let mut hasher = Sha256::new();
        hasher.update(CANDIDATE_DOMAIN);
        hasher.update(expected.as_bytes());
        assert_eq!(candidate_digest(&receipt), hex(&hasher.finalize()));
    }
}
