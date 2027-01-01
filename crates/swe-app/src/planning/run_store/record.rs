//! Allowlisted record schema, canonical encoding, and integrity/binding checks.
//!
//! Only schema version, typed identity canonical encoding and lookup hash,
//! original-run reference, producer/policy binding, and allowlisted outcome
//! counters are ever serialized. Raw argv, stdout/stderr, config, env, output,
//! absolute user paths, and secrets have no field in this schema.

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::planning::native::{CoverageState, NativeStatus, NativeTool, PolicySource};
use crate::planning::run_identity::{RUN_IDENTITY_VERSION, RunIdentity};

use super::{
    AllowedOutcome, ProducerBinding, RUN_STORE_SCHEMA_VERSION, SafeFinding, StoredRunRecord,
};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordEnvelope {
    pub(super) schema_version: u32,
    pub(super) body: RecordBody,
    pub(super) record_digest: String,
    pub(super) binding_digest: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordBody {
    pub(super) identity_version: u32,
    pub(super) identity_canonical: String,
    pub(super) identity_lookup_hash: String,
    pub(super) lookup_index: String,
    pub(super) original_run_ref: String,
    pub(super) producer_id: String,
    pub(super) producer_trust: String,
    pub(super) policy_revision: String,
    pub(super) policy_digest: String,
    pub(super) original_run_digest: String,
    pub(super) outcome_tool: String,
    pub(super) outcome_status: String,
    pub(super) outcome_coverage: String,
    pub(super) finding_count: usize,
    pub(super) blocker_count: usize,
    pub(super) covered_targets: Vec<String>,
    pub(super) observed_version: String,
    pub(super) findings: Vec<SafeFinding>,
}

pub(super) fn q(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

pub(super) fn is_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn is_safe_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

pub(super) fn is_safe_relative(value: &str) -> bool {
    if value == "." {
        return true;
    }
    !value.is_empty()
        && value.len() <= 256
        && !value.contains('\\')
        && Path::new(value)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn trust_tag(source: PolicySource) -> &'static str {
    match source {
        PolicySource::TrustedPolicy => "trusted_policy",
        PolicySource::Caller => "caller",
        PolicySource::HeadProposal => "head_proposal",
        PolicySource::Unspecified => "unspecified",
    }
}

fn from_trust_tag(tag: &str) -> Option<PolicySource> {
    match tag {
        "trusted_policy" => Some(PolicySource::TrustedPolicy),
        "caller" => Some(PolicySource::Caller),
        "head_proposal" => Some(PolicySource::HeadProposal),
        "unspecified" => Some(PolicySource::Unspecified),
        _ => None,
    }
}

fn tool_tag(tool: NativeTool) -> &'static str {
    match tool {
        NativeTool::RuffLintFormat => "ruff_lint_format",
        NativeTool::PyrightTyped => "pyright_typed",
        NativeTool::PytestTextCollection => "pytest_text_collection",
    }
}

fn from_tool_tag(tag: &str) -> Option<NativeTool> {
    match tag {
        "ruff_lint_format" => Some(NativeTool::RuffLintFormat),
        "pyright_typed" => Some(NativeTool::PyrightTyped),
        "pytest_text_collection" => Some(NativeTool::PytestTextCollection),
        _ => None,
    }
}

fn status_tag(status: NativeStatus) -> &'static str {
    match status {
        NativeStatus::ObservedFinding => "observed_finding",
        NativeStatus::ObservedClean => "observed_clean",
        NativeStatus::Incomplete => "incomplete",
        NativeStatus::Unsupported => "unsupported",
    }
}

fn from_status_tag(tag: &str) -> Option<NativeStatus> {
    match tag {
        "observed_finding" => Some(NativeStatus::ObservedFinding),
        "observed_clean" => Some(NativeStatus::ObservedClean),
        "incomplete" => Some(NativeStatus::Incomplete),
        "unsupported" => Some(NativeStatus::Unsupported),
        _ => None,
    }
}

fn coverage_tag(coverage: CoverageState) -> &'static str {
    match coverage {
        CoverageState::ExecutionDischarged => "execution_discharged",
        CoverageState::CollectionOnly => "collection_only",
        CoverageState::NotDischarged => "not_discharged",
    }
}

fn from_coverage_tag(tag: &str) -> Option<CoverageState> {
    match tag {
        "execution_discharged" => Some(CoverageState::ExecutionDischarged),
        "collection_only" => Some(CoverageState::CollectionOnly),
        "not_discharged" => Some(CoverageState::NotDischarged),
        _ => None,
    }
}

pub(super) fn canonical_producer(producer: &ProducerBinding) -> String {
    format!(
        "producer_id={} trust={} policy_revision={} policy_digest={} original_run_digest={} original_run_ref={}",
        q(&producer.producer_id),
        trust_tag(producer.trust_source),
        q(&producer.policy_revision),
        q(&producer.policy_digest),
        q(&producer.original_run_digest),
        q(&producer.original_run_ref),
    )
}

fn body_digest(body: &RecordBody) -> Option<String> {
    let bytes = serde_json::to_vec(body).ok()?;
    Some(hex(Sha256::digest(bytes)))
}

pub(super) fn binding_digest(identity_canonical: &str, producer: &ProducerBinding) -> String {
    hex(Sha256::digest(
        format!("{}\n{}\n", identity_canonical, canonical_producer(producer)).as_bytes(),
    ))
}

pub(super) fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub(super) fn validate_producer(producer: &ProducerBinding) -> bool {
    producer.trust_source.is_trusted()
        && is_safe_token(&producer.producer_id)
        && is_safe_token(&producer.policy_revision)
        && is_hex_digest(&producer.policy_digest)
        && is_hex_digest(&producer.original_run_digest)
        && is_safe_token(&producer.original_run_ref)
}

fn valid_findings(findings: &[SafeFinding]) -> bool {
    findings.len() <= 128
        && findings.iter().all(|finding| {
            finding.rule_id.as_deref().is_none_or(is_safe_token)
                && is_safe_token(&finding.severity)
                && is_safe_relative(&finding.path)
        })
}

pub(super) fn validate_outcome(outcome: &AllowedOutcome) -> bool {
    let blocker_count = outcome
        .findings
        .iter()
        .filter(|finding| finding.severity.eq_ignore_ascii_case("error"))
        .count();
    matches!(
        outcome.status,
        NativeStatus::ObservedClean | NativeStatus::ObservedFinding
    ) && outcome.native_coverage.discharges_execution()
        && outcome.covered_targets.len() <= 64
        && outcome
            .covered_targets
            .iter()
            .all(|target| is_safe_relative(target))
        && is_safe_token(&outcome.observed_version)
        && valid_findings(&outcome.findings)
        && outcome.finding_count == outcome.findings.len()
        && outcome.blocker_count == blocker_count
}

pub(super) fn build_envelope(
    identity: &RunIdentity,
    lookup_index: &str,
    producer: &ProducerBinding,
    outcome: &AllowedOutcome,
) -> Option<RecordEnvelope> {
    if identity.version != RUN_IDENTITY_VERSION
        || !identity
            .canonical
            .starts_with(&format!("v{RUN_IDENTITY_VERSION}\t"))
        || !is_hex_digest(lookup_index)
        || !validate_producer(producer)
        || !validate_outcome(outcome)
    {
        return None;
    }
    let body = RecordBody {
        identity_version: identity.version,
        identity_canonical: identity.canonical.clone(),
        identity_lookup_hash: identity.lookup_key().to_hex(),
        lookup_index: lookup_index.to_string(),
        original_run_ref: producer.original_run_ref.clone(),
        producer_id: producer.producer_id.clone(),
        producer_trust: trust_tag(producer.trust_source).to_string(),
        policy_revision: producer.policy_revision.clone(),
        policy_digest: producer.policy_digest.clone(),
        original_run_digest: producer.original_run_digest.clone(),
        outcome_tool: tool_tag(outcome.tool).to_string(),
        outcome_status: status_tag(outcome.status).to_string(),
        outcome_coverage: coverage_tag(outcome.native_coverage).to_string(),
        finding_count: outcome.finding_count,
        blocker_count: outcome.blocker_count,
        covered_targets: outcome.covered_targets.clone(),
        observed_version: outcome.observed_version.clone(),
        findings: outcome.findings.clone(),
    };
    let record_digest = body_digest(&body)?;
    let binding_digest = binding_digest(&body.identity_canonical, producer);
    Some(RecordEnvelope {
        schema_version: RUN_STORE_SCHEMA_VERSION,
        body,
        record_digest,
        binding_digest,
    })
}

pub(super) fn encode_envelope(envelope: &RecordEnvelope) -> Option<Vec<u8>> {
    serde_json::to_vec(envelope).ok()
}

/// Parse, verify integrity, and reconstruct the allowlisted typed record.
/// Any unknown schema, malformed bytes, or digest mismatch is a miss.
pub(super) fn parse_and_verify(bytes: &[u8]) -> Option<StoredRunRecord> {
    let envelope: RecordEnvelope = serde_json::from_slice(bytes).ok()?;
    if envelope.schema_version != RUN_STORE_SCHEMA_VERSION
        || envelope.body.identity_version != RUN_IDENTITY_VERSION
        || !is_hex_digest(&envelope.record_digest)
        || !is_hex_digest(&envelope.binding_digest)
        || body_digest(&envelope.body).as_deref() != Some(envelope.record_digest.as_str())
        || !envelope.body.identity_canonical.ends_with('\n')
        || hex(Sha256::digest(envelope.body.identity_canonical.as_bytes()))
            != envelope.body.identity_lookup_hash
    {
        return None;
    }
    let trust = from_trust_tag(&envelope.body.producer_trust)?;
    let producer = ProducerBinding {
        producer_id: envelope.body.producer_id.clone(),
        policy_revision: envelope.body.policy_revision.clone(),
        policy_digest: envelope.body.policy_digest.clone(),
        original_run_digest: envelope.body.original_run_digest.clone(),
        original_run_ref: envelope.body.original_run_ref.clone(),
        trust_source: trust,
    };
    if producer.original_run_ref != envelope.body.original_run_ref
        || !validate_producer(&producer)
        || binding_digest(&envelope.body.identity_canonical, &producer) != envelope.binding_digest
    {
        return None;
    }
    if !is_hex_digest(&envelope.body.lookup_index)
        || envelope.body.identity_version != RUN_IDENTITY_VERSION
        || !is_hex_digest(&envelope.body.identity_lookup_hash)
    {
        return None;
    }
    let outcome = AllowedOutcome {
        tool: from_tool_tag(&envelope.body.outcome_tool)?,
        status: from_status_tag(&envelope.body.outcome_status)?,
        native_coverage: from_coverage_tag(&envelope.body.outcome_coverage)?,
        finding_count: envelope.body.finding_count,
        blocker_count: envelope.body.blocker_count,
        covered_targets: envelope.body.covered_targets.clone(),
        observed_version: envelope.body.observed_version.clone(),
        findings: envelope.body.findings.clone(),
    };
    if !validate_outcome(&outcome) {
        return None;
    }
    Some(StoredRunRecord {
        schema_version: envelope.schema_version,
        identity_version: envelope.body.identity_version,
        identity_canonical: envelope.body.identity_canonical,
        identity_lookup_hash: envelope.body.identity_lookup_hash,
        lookup_index: envelope.body.lookup_index,
        producer,
        outcome,
        record_digest: envelope.record_digest,
        binding_digest: envelope.binding_digest,
    })
}

/// Full acceptance check: typed identity equivalence plus exact
/// producer/policy binding. A matching lookup hash or record digest alone
/// never discharges a measurement.
pub(super) fn verify_binding(
    record: &StoredRunRecord,
    identity: &RunIdentity,
    producer: &ProducerBinding,
) -> bool {
    let identity_matches = record.identity_version == identity.version
        && record.identity_canonical == identity.canonical
        && record.identity_lookup_hash == identity.lookup_key().to_hex()
        && hex(Sha256::digest(record.identity_canonical.as_bytes())) == record.identity_lookup_hash;
    let producer_matches = record.producer == *producer && validate_producer(producer);
    let binding_matches =
        binding_digest(&record.identity_canonical, &record.producer) == record.binding_digest;
    identity_matches && producer_matches && binding_matches
}
