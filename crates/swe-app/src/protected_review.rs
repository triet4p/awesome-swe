//! Independent review disposition for protected-input changes.
//!
//! A trusted caller that has already authenticated an authorized
//! reviewer and resolved `review_id` to a real review hands this
//! consumer one JSON record over a byte channel (stdin):
//!
//! ```json
//! {
//!   "schema_version": 1,
//!   "base": "<full base commit OID>",
//!   "head": "<full head commit OID>",
//!   "paths": ["rules/SUP-001.toml"],
//!   "review_id": "review-123",
//!   "reviewer": "reviewer-name",
//!   "disposition": "approved"
//! }
//! ```
//!
//! The consumer checks only the record shape, the exact resolved
//! base/head pair under evaluation, the exact protected-drift path
//! set, and an explicit `approved` disposition. It never reads
//! candidate files, refs, PR text, or grant approvals, and derives
//! no trust from head content or the reviewer self-claim: the
//! caller, not this record, establishes who the reviewer is.
//!
//! Bytes that cannot be decoded as a JSON object (invalid UTF-8,
//! JSON syntax errors, read failures) are channel errors, distinct
//! from a readable record that is not approved. Neither outcome is
//! an approval; only an exact match yields one.
//!
//! The disposition also maps onto the protected-inputs findings
//! and run for the drift set: approval is advisory, a decline or
//! absent record is an error under a completed run, and a channel
//! failure is an error under a failed run.

use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;

use serde_json::{Map, Value};
use swe_model::{Finding, Run, RunStatus};

use crate::protected_inputs::{PROTECTED_INPUTS_TOOL, PROTECTED_RULE_ID, ReviewInput};

/// The only review-record schema version this consumer supports.
pub const SUPPORTED_SCHEMA_VERSION: u64 = 1;

/// Record fields, in the order they are validated.
const KNOWN_FIELDS: &[&str] = &[
    "schema_version",
    "base",
    "head",
    "paths",
    "review_id",
    "reviewer",
    "disposition",
];

/// An approved review: the record matched the evaluated pair and
/// path set exactly, so its identity may be reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedReview {
    pub review_id: String,
    pub reviewer: String,
}

/// Why a readable record does not approve the evaluated change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotApprovedReason {
    /// A required field is absent.
    MissingField(&'static str),
    /// A required field has the wrong JSON type.
    InvalidField(&'static str),
    /// A field this consumer does not define is present.
    UnknownField(String),
    /// `schema_version` is present but not the supported version.
    UnsupportedSchemaVersion,
    /// `base` or `head` is not a full OID (40 or 64 hex digits).
    InvalidOid(&'static str),
    /// The record's base is not the base under evaluation.
    StaleBase,
    /// The record's head is not the head under evaluation.
    StaleHead,
    /// The record approves no paths.
    EmptyPaths,
    /// The record lists a path more than once.
    DuplicatePaths,
    /// The record's path set is not exactly the drift set.
    PathsMismatch,
    /// `review_id` is missing, empty, or whitespace only.
    MissingReviewId,
    /// `reviewer` is missing, empty, or whitespace only.
    MissingReviewer,
    /// `disposition` is not the explicit string `approved`
    /// (for example `pending` or `rejected`); carries the value seen.
    DispositionNotApproved(String),
}

impl fmt::Display for NotApprovedReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingField(name) => write!(f, "review record is missing field `{name}`"),
            Self::InvalidField(name) => write!(f, "review field `{name}` has the wrong type"),
            Self::UnknownField(name) => write!(f, "review record has unknown field `{name}`"),
            Self::UnsupportedSchemaVersion => {
                write!(f, "unsupported review record schema version")
            }
            Self::InvalidOid(name) => {
                write!(f, "review field `{name}` is not a full commit OID")
            }
            Self::StaleBase => write!(f, "review record base does not match the evaluated base"),
            Self::StaleHead => write!(f, "review record head does not match the evaluated head"),
            Self::EmptyPaths => write!(f, "review record approves no paths"),
            Self::DuplicatePaths => write!(f, "review record lists a path more than once"),
            Self::PathsMismatch => {
                write!(
                    f,
                    "review record paths do not match the protected drift set"
                )
            }
            Self::MissingReviewId => write!(f, "review record has no review_id"),
            Self::MissingReviewer => write!(f, "review record has no reviewer"),
            Self::DispositionNotApproved(value) => {
                write!(f, "review disposition `{value}` is not approved")
            }
        }
    }
}

/// The checkable outcome of evaluating one review record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewOutcome {
    /// The record explicitly approves exactly the evaluated change.
    Approved(ApprovedReview),
    /// The record was readable but does not approve this change.
    NotApproved(NotApprovedReason),
    /// The record bytes could not be read or decoded as a JSON
    /// object; the caller should report the evaluation incomplete.
    ChannelError(String),
}

impl ReviewOutcome {
    /// Whether this outcome approves the evaluated change. Only the
    /// `Approved` variant does; every other outcome is a decline.
    pub fn is_approved(&self) -> bool {
        matches!(self, Self::Approved(_))
    }
}

/// Evaluate the review record supplied as `bytes` against the exact
/// resolved base/head pair and protected-drift set under evaluation.
///
/// `expected_base` and `expected_head` are the full OIDs the caller
/// resolved for this evaluation; `expected_paths` is the protected
/// drift set (order and duplicates in the expectation are ignored,
/// it is compared as a set).
pub fn evaluate_review_record(
    bytes: &[u8],
    expected_base: &str,
    expected_head: &str,
    expected_paths: &[impl AsRef<str>],
) -> ReviewOutcome {
    let value: Value = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => {
            return ReviewOutcome::ChannelError(format!(
                "review record is not valid JSON: {error}"
            ));
        }
    };
    let Value::Object(object) = &value else {
        return ReviewOutcome::ChannelError("review record is not a JSON object".to_string());
    };
    match validate_record(object, expected_base, expected_head, expected_paths) {
        Ok(approved) => ReviewOutcome::Approved(approved),
        Err(reason) => ReviewOutcome::NotApproved(reason),
    }
}

/// Read the record from `reader` and evaluate it as
/// [`evaluate_review_record`]. A read failure is a channel error.
pub fn evaluate_review_record_from_reader<R: Read>(
    mut reader: R,
    expected_base: &str,
    expected_head: &str,
    expected_paths: &[impl AsRef<str>],
) -> ReviewOutcome {
    let mut bytes = Vec::new();
    if let Err(error) = reader.read_to_end(&mut bytes) {
        return ReviewOutcome::ChannelError(format!("failed to read review record: {error}"));
    }
    evaluate_review_record(&bytes, expected_base, expected_head, expected_paths)
}

fn validate_record(
    object: &Map<String, Value>,
    expected_base: &str,
    expected_head: &str,
    expected_paths: &[impl AsRef<str>],
) -> Result<ApprovedReview, NotApprovedReason> {
    for name in object.keys() {
        if !KNOWN_FIELDS.contains(&name.as_str()) {
            return Err(NotApprovedReason::UnknownField(name.clone()));
        }
    }

    match object.get("schema_version") {
        None => return Err(NotApprovedReason::MissingField("schema_version")),
        Some(Value::Number(version)) if version.as_u64() == Some(SUPPORTED_SCHEMA_VERSION) => {}
        Some(Value::Number(_)) => return Err(NotApprovedReason::UnsupportedSchemaVersion),
        Some(_) => return Err(NotApprovedReason::InvalidField("schema_version")),
    }

    let base = field_str(object, "base")?;
    let head = field_str(object, "head")?;
    if !is_full_oid(base) {
        return Err(NotApprovedReason::InvalidOid("base"));
    }
    if !is_full_oid(head) {
        return Err(NotApprovedReason::InvalidOid("head"));
    }

    let paths = record_paths(object)?;

    let review_id = match object.get("review_id") {
        None => return Err(NotApprovedReason::MissingReviewId),
        Some(Value::String(value)) if !value.trim().is_empty() => value.clone(),
        Some(Value::String(_)) => return Err(NotApprovedReason::MissingReviewId),
        Some(_) => return Err(NotApprovedReason::InvalidField("review_id")),
    };
    let reviewer = match object.get("reviewer") {
        None => return Err(NotApprovedReason::MissingReviewer),
        Some(Value::String(value)) if !value.trim().is_empty() => value.clone(),
        Some(Value::String(_)) => return Err(NotApprovedReason::MissingReviewer),
        Some(_) => return Err(NotApprovedReason::InvalidField("reviewer")),
    };

    let disposition = field_str(object, "disposition")?;
    if disposition != "approved" {
        return Err(NotApprovedReason::DispositionNotApproved(
            disposition.to_string(),
        ));
    }

    if !base.eq_ignore_ascii_case(expected_base) {
        return Err(NotApprovedReason::StaleBase);
    }
    if !head.eq_ignore_ascii_case(expected_head) {
        return Err(NotApprovedReason::StaleHead);
    }

    if paths.is_empty() {
        return Err(NotApprovedReason::EmptyPaths);
    }
    let record_set: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    if record_set.len() != paths.len() {
        return Err(NotApprovedReason::DuplicatePaths);
    }
    let expected_set: BTreeSet<&str> = expected_paths.iter().map(AsRef::as_ref).collect();
    if record_set != expected_set {
        return Err(NotApprovedReason::PathsMismatch);
    }

    Ok(ApprovedReview {
        review_id,
        reviewer,
    })
}

fn field_str<'a>(
    object: &'a Map<String, Value>,
    name: &'static str,
) -> Result<&'a str, NotApprovedReason> {
    match object.get(name) {
        None => Err(NotApprovedReason::MissingField(name)),
        Some(Value::String(value)) => Ok(value),
        Some(_) => Err(NotApprovedReason::InvalidField(name)),
    }
}

fn record_paths(object: &Map<String, Value>) -> Result<Vec<String>, NotApprovedReason> {
    let values = match object.get("paths") {
        None => return Err(NotApprovedReason::MissingField("paths")),
        Some(Value::Array(values)) => values,
        Some(_) => return Err(NotApprovedReason::InvalidField("paths")),
    };
    let mut paths = Vec::with_capacity(values.len());
    for value in values {
        let Value::String(path) = value else {
            return Err(NotApprovedReason::InvalidField("paths"));
        };
        paths.push(path.clone());
    }
    Ok(paths)
}

/// A full commit OID in either repository object format: 40
/// (SHA-1) or 64 (SHA-256) hex digits.
fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// One protected-inputs evaluation mapped into report vocabulary.
#[derive(Debug, Clone)]
pub(crate) struct CfgParts {
    pub(crate) findings: Vec<Finding>,
    pub(crate) run: Run,
    pub(crate) channel_error: Option<String>,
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
pub(crate) fn cfg_parts(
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

#[cfg(test)]
#[path = "protected_review_schema_docs_tests.rs"]
mod schema_docs_tests;

#[cfg(test)]
mod tests {
    use std::io;

    use serde_json::{Value, json};

    use super::{
        NotApprovedReason, ReviewOutcome, evaluate_review_record,
        evaluate_review_record_from_reader,
    };

    const BASE: &str = "1111111111111111111111111111111111111111";
    const HEAD: &str = "2222222222222222222222222222222222222222";
    const OTHER_HEAD: &str = "3333333333333333333333333333333333333333";
    const WORKFLOW: &str = ".github/workflows/aw-swe.yml";
    const RULE: &str = "rules/SUP-001.toml";

    fn valid_record() -> Value {
        json!({
            "schema_version": 1,
            "base": BASE,
            "head": HEAD,
            "paths": [RULE, WORKFLOW],
            "review_id": "review-123",
            "reviewer": "casey",
            "disposition": "approved",
        })
    }

    fn evaluate(value: &Value) -> ReviewOutcome {
        let bytes = serde_json::to_vec(value).expect("record serializes");
        evaluate_review_record(&bytes, BASE, HEAD, &[WORKFLOW, RULE])
    }

    fn approved(value: &Value) -> ReviewOutcome {
        evaluate_review_record(
            &serde_json::to_vec(value).expect("record serializes"),
            BASE,
            HEAD,
            &[WORKFLOW.to_string(), RULE.to_string()],
        )
    }

    #[test]
    fn approves_exact_pair_and_path_set_regardless_of_path_order() {
        match approved(&valid_record()) {
            ReviewOutcome::Approved(review) => {
                assert_eq!(review.review_id, "review-123");
                assert_eq!(review.reviewer, "casey");
            }
            other => panic!("expected approval, got {other:?}"),
        }
    }

    #[test]
    fn missing_or_blank_review_id_declines() {
        let mut missing = valid_record();
        missing.as_object_mut().expect("object").remove("review_id");
        assert_eq!(
            evaluate(&missing),
            ReviewOutcome::NotApproved(NotApprovedReason::MissingReviewId)
        );

        for blank in ["", "   "] {
            let mut record = valid_record();
            record["review_id"] = json!(blank);
            assert_eq!(
                evaluate(&record),
                ReviewOutcome::NotApproved(NotApprovedReason::MissingReviewId),
                "review_id {blank:?} must not approve"
            );
        }
    }

    #[test]
    fn stale_base_or_head_declines() {
        let mut stale_base = valid_record();
        stale_base["base"] = json!(OTHER_HEAD);
        assert_eq!(
            evaluate(&stale_base),
            ReviewOutcome::NotApproved(NotApprovedReason::StaleBase)
        );

        // Same paths approved for a previous head do not carry over
        // to an amended head.
        let mut stale_head = valid_record();
        stale_head["head"] = json!(OTHER_HEAD);
        assert_eq!(
            evaluate(&stale_head),
            ReviewOutcome::NotApproved(NotApprovedReason::StaleHead)
        );
    }

    #[test]
    fn partial_extra_or_duplicate_paths_decline() {
        let mut partial = valid_record();
        partial["paths"] = json!([RULE]);
        assert_eq!(
            evaluate(&partial),
            ReviewOutcome::NotApproved(NotApprovedReason::PathsMismatch)
        );

        let mut extra = valid_record();
        extra["paths"] = json!([RULE, WORKFLOW, "tools/ruff.lock"]);
        assert_eq!(
            evaluate(&extra),
            ReviewOutcome::NotApproved(NotApprovedReason::PathsMismatch)
        );

        let mut duplicate = valid_record();
        duplicate["paths"] = json!([RULE, WORKFLOW, RULE]);
        assert_eq!(
            evaluate(&duplicate),
            ReviewOutcome::NotApproved(NotApprovedReason::DuplicatePaths)
        );
    }

    #[test]
    fn pending_rejected_or_inexact_disposition_declines() {
        for disposition in ["pending", "rejected", "Approved", " approved"] {
            let mut record = valid_record();
            record["disposition"] = json!(disposition);
            assert_eq!(
                evaluate(&record),
                ReviewOutcome::NotApproved(NotApprovedReason::DispositionNotApproved(
                    disposition.to_string()
                )),
                "disposition {disposition:?} must not approve"
            );
        }
    }

    #[test]
    fn unsupported_schema_version_and_missing_fields_decline() {
        let mut future = valid_record();
        future["schema_version"] = json!(2);
        assert_eq!(
            evaluate(&future),
            ReviewOutcome::NotApproved(NotApprovedReason::UnsupportedSchemaVersion)
        );

        let mut no_reviewer = valid_record();
        no_reviewer
            .as_object_mut()
            .expect("object")
            .remove("reviewer");
        assert_eq!(
            evaluate(&no_reviewer),
            ReviewOutcome::NotApproved(NotApprovedReason::MissingReviewer)
        );

        let mut empty_paths = valid_record();
        empty_paths["paths"] = json!([]);
        assert_eq!(
            evaluate(&empty_paths),
            ReviewOutcome::NotApproved(NotApprovedReason::EmptyPaths)
        );
    }

    #[test]
    fn invalid_json_and_bad_utf8_are_channel_errors_not_approvals() {
        let cases: &[&[u8]] = &[b"{not json", &[0xff, 0xfe, 0x7b], b"[\"approved\"]"];
        for &bytes in cases {
            let outcome = evaluate_review_record(bytes, BASE, HEAD, &[WORKFLOW, RULE]);
            assert!(
                matches!(outcome, ReviewOutcome::ChannelError(_)),
                "bytes {bytes:?} must be a channel error, got {outcome:?}"
            );
            assert!(!outcome.is_approved());
        }
    }

    #[test]
    fn reader_failure_is_a_channel_error_not_an_approval() {
        struct FailingReader;
        impl io::Read for FailingReader {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "stdin closed"))
            }
        }

        let outcome =
            evaluate_review_record_from_reader(FailingReader, BASE, HEAD, &[WORKFLOW, RULE]);
        assert!(
            matches!(outcome, ReviewOutcome::ChannelError(_)),
            "read failure must be a channel error, got {outcome:?}"
        );
        assert!(!outcome.is_approved());
    }
}
