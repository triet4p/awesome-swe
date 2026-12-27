//! Versioned, read-only observation messages shared by runtime adapters and consumers.
//!
//! A successful acknowledgement confirms only delivery receipt. It is not evidence
//! that code ran, an assignment completed, or a handoff succeeded.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: &str = "aw-swe-observer/1";
pub const MAX_MESSAGE_BYTES: usize = 1_048_576;
const MAX_IDENTIFIER_CHARS: usize = 128;
const MAX_CAPABILITY_COUNT: usize = 32;
const MAX_LIMITATION_COUNT: usize = 16;
const MAX_EXTENSION_COUNT: usize = 16;
const MAX_PATH_HINTS: usize = 256;
const MAX_PATH_CHARS: usize = 4_096;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const REQUIRED_BASE_CAPABILITY: &str = "observer.events.v1";
const SUPPORTED_REQUIRED_CAPABILITIES: &[&str] =
    &[REQUIRED_BASE_CAPABILITY, "snapshot.digest.sha256"];

/// A bounded observation message whose identity never grants repository authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationEnvelope {
    pub protocol: String,
    pub message_type: String,
    pub request_id: String,
    pub producer_id: String,
    pub capabilities: Capabilities,
    pub context: ObservationContext,
    pub session: Session,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_binding: Option<CallerBinding>,
    pub delivery: Delivery,
    pub event: ObserverEvent,
    pub snapshot: Snapshot,
    /// Forward-compatible optional data. Consumers ignore its contents.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

impl ObservationEnvelope {
    /// Decode one bounded JSON observation and enforce the v1 consumer contract.
    pub fn decode(bytes: &[u8]) -> Result<Self, ObserverContractError> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(ObserverContractError::MessageTooLarge);
        }
        let envelope: Self =
            serde_json::from_slice(bytes).map_err(|_| ObserverContractError::InvalidJson)?;
        envelope.validate()?;
        Ok(envelope)
    }

    /// Validate values that JSON shape alone cannot constrain.
    pub fn validate(&self) -> Result<(), ObserverContractError> {
        if self.protocol != PROTOCOL_VERSION {
            return Err(ObserverContractError::UnsupportedVersion);
        }
        if self.message_type != "observation" {
            return Err(ObserverContractError::UnsupportedMessageType);
        }
        validate_id(&self.request_id, "request_id")?;
        validate_id(&self.producer_id, "producer_id")?;
        self.capabilities.validate()?;
        validate_id(&self.context.context_id, "context.context_id")?;
        validate_id(
            &self.context.worktree.worktree_id,
            "context.worktree.worktree_id",
        )?;
        validate_id(&self.session.session_id, "session.session_id")?;
        validate_id(&self.session.actor.actor_id, "session.actor.actor_id")?;
        validate_text(&self.session.actor.role, 64, "session.actor.role")?;
        if let Some(binding) = &self.caller_binding {
            validate_id(&binding.work_id, "caller_binding.work_id")?;
            validate_id(&binding.attempt_id, "caller_binding.attempt_id")?;
        }
        validate_id(&self.delivery.delivery_id, "delivery.delivery_id")?;
        if self.delivery.attempt == 0 {
            return Err(ObserverContractError::InvalidEnvelope(
                "delivery.attempt must be positive",
            ));
        }
        validate_id(&self.event.event_id, "event.event_id")?;
        if self.event.sequence > MAX_SAFE_INTEGER || self.event.generation > MAX_SAFE_INTEGER {
            return Err(ObserverContractError::InvalidEnvelope(
                "event counters exceed the interoperable integer range",
            ));
        }
        if self.event.path_hints.len() > MAX_PATH_HINTS {
            return Err(ObserverContractError::InvalidEnvelope(
                "event.path_hints exceeds the item limit",
            ));
        }
        for path in &self.event.path_hints {
            validate_path_hint(path)?;
        }
        if self.event.completeness == Completeness::Missing && !self.event.path_hints.is_empty() {
            return Err(ObserverContractError::InvalidEnvelope(
                "missing path hints must be empty",
            ));
        }
        self.snapshot.validate()?;
        validate_extensions(&self.extensions)
    }
}

/// Capabilities required to interpret the message and optional capabilities advertised by its producer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    /// Unknown required capabilities are rejected by a v1 consumer.
    pub required: Vec<String>,
    /// Unknown optional capabilities are ignored.
    pub optional: Vec<String>,
    pub readiness: Readiness,
    /// Stable codes describing reduced observation readiness; never grants fallback authority.
    pub limitations: Vec<String>,
}

impl Capabilities {
    fn validate(&self) -> Result<(), ObserverContractError> {
        if self.required.is_empty() || self.required.len() > MAX_CAPABILITY_COUNT {
            return Err(ObserverContractError::InvalidEnvelope(
                "capabilities.required must contain 1 to 32 entries",
            ));
        }
        if self.optional.len() > MAX_CAPABILITY_COUNT {
            return Err(ObserverContractError::InvalidEnvelope(
                "capabilities.optional exceeds the item limit",
            ));
        }
        if self.limitations.len() > MAX_LIMITATION_COUNT {
            return Err(ObserverContractError::InvalidEnvelope(
                "capabilities.limitations exceeds the item limit",
            ));
        }
        let mut required = BTreeSet::new();
        for capability in &self.required {
            if !valid_token(capability, 64) || !required.insert(capability.as_str()) {
                return Err(ObserverContractError::InvalidEnvelope(
                    "required capabilities must be unique tokens",
                ));
            }
            if !SUPPORTED_REQUIRED_CAPABILITIES.contains(&capability.as_str()) {
                return Err(ObserverContractError::UnsupportedRequiredCapability(
                    capability.clone(),
                ));
            }
        }
        if !required.contains(REQUIRED_BASE_CAPABILITY) {
            return Err(ObserverContractError::InvalidEnvelope(
                "required capabilities must include observer.events.v1",
            ));
        }
        let mut optional = BTreeSet::new();
        for capability in &self.optional {
            if !valid_token(capability, 64)
                || !optional.insert(capability.as_str())
                || required.contains(capability.as_str())
            {
                return Err(ObserverContractError::InvalidEnvelope(
                    "optional capabilities must be unique and distinct from required capabilities",
                ));
            }
        }
        if self.limitations.iter().any(|code| !valid_token(code, 64)) {
            return Err(ObserverContractError::InvalidEnvelope(
                "capability limitations must be stable tokens",
            ));
        }
        Ok(())
    }
}

/// Readiness of observation only, not an execution or acceptance verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Readiness {
    Ready,
    Degraded,
    NotReady,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationContext {
    pub context_id: String,
    pub worktree: Worktree,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worktree {
    pub worktree_id: String,
    pub view: SnapshotView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub session_id: String,
    pub actor: Actor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    pub actor_id: String,
    /// Descriptive only; an actor role is not an authorization grant.
    pub role: String,
}

/// Caller-confirmed assignment identity, omitted when no binding was supplied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallerBinding {
    pub work_id: String,
    pub attempt_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    pub delivery_id: String,
    /// One-based delivery attempt; distinct from the event sequence and generation.
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObserverEvent {
    pub event_id: String,
    pub sequence: u64,
    pub generation: u64,
    pub kind: EventKind,
    /// Repository-relative hints only; consumers must resolve them under an already authorized context.
    pub path_hints: Vec<String>,
    pub completeness: Completeness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    FilesChanged,
    WorktreeChanged,
    ReconcileRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Completeness {
    Complete,
    HintsOnly,
    Truncated,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub generation: u64,
    pub state: SnapshotState,
    /// Symbolic HEAD target or `HEAD` for a detached checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_ref: Option<String>,
    /// Full commit object ID, 40-hex SHA-1 or 64-hex SHA-256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_oid: Option<String>,
    /// Object ID of the raw index bytes captured with this snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_oid: Option<String>,
    /// SHA-256 of exactly the byte range described by `read_scope`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_scope: Option<ReadScope>,
    /// Stable reason code required when state is missing or stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

impl Snapshot {
    fn validate(&self) -> Result<(), ObserverContractError> {
        if self.generation > MAX_SAFE_INTEGER {
            return Err(ObserverContractError::InvalidEnvelope(
                "snapshot.generation exceeds the interoperable integer range",
            ));
        }
        match self.state {
            SnapshotState::Available => {
                if self.unavailable_reason.is_some() {
                    return Err(ObserverContractError::InvalidEnvelope(
                        "available snapshot cannot carry unavailable_reason",
                    ));
                }
                validate_snapshot_identity(self)?;
                let digest =
                    self.digest
                        .as_deref()
                        .ok_or(ObserverContractError::InvalidEnvelope(
                            "available snapshot requires a sha256 digest",
                        ))?;
                if !valid_sha256_digest(digest) {
                    return Err(ObserverContractError::InvalidEnvelope(
                        "available snapshot digest must be lowercase sha256",
                    ));
                }
                self.read_scope
                    .as_ref()
                    .ok_or(ObserverContractError::InvalidEnvelope(
                        "available snapshot requires read_scope",
                    ))?
                    .validate()
            }
            SnapshotState::Missing | SnapshotState::Stale => {
                if self.head_ref.is_some()
                    || self.head_oid.is_some()
                    || self.index_oid.is_some()
                    || self.digest.is_some()
                    || self.read_scope.is_some()
                {
                    return Err(ObserverContractError::InvalidEnvelope(
                        "missing or stale snapshot cannot carry observed identity, digest, or read_scope",
                    ));
                }
                if !self
                    .unavailable_reason
                    .as_deref()
                    .is_some_and(|reason| valid_token(reason, 64))
                {
                    return Err(ObserverContractError::InvalidEnvelope(
                        "missing or stale snapshot requires an unavailable_reason token",
                    ));
                }
                Ok(())
            }
        }
    }
}

fn validate_snapshot_identity(snapshot: &Snapshot) -> Result<(), ObserverContractError> {
    let head_ref = snapshot
        .head_ref
        .as_deref()
        .ok_or(ObserverContractError::InvalidEnvelope(
            "available snapshot requires head_ref",
        ))?;
    validate_ref(head_ref, "snapshot.head_ref")?;
    let head_oid = snapshot
        .head_oid
        .as_deref()
        .ok_or(ObserverContractError::InvalidEnvelope(
            "available snapshot requires head_oid",
        ))?;
    validate_full_oid(head_oid, "snapshot.head_oid")?;
    let index_oid = snapshot
        .index_oid
        .as_deref()
        .ok_or(ObserverContractError::InvalidEnvelope(
            "available snapshot requires index_oid",
        ))?;
    validate_full_oid(index_oid, "snapshot.index_oid")
}

/// Exact byte range covered by `Snapshot.digest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadScope {
    pub kind: ReadScopeKind,
    /// Empty for `whole_view`; the exact bounded repository-relative paths for `path_set`.
    pub paths: Vec<String>,
    /// Whether the declared range fully covers the intended observation.
    pub completeness: ReadScopeCompleteness,
}

impl ReadScope {
    fn validate(&self) -> Result<(), ObserverContractError> {
        if self.paths.len() > MAX_PATH_HINTS {
            return Err(ObserverContractError::InvalidEnvelope(
                "snapshot.read_scope.paths exceeds the item limit",
            ));
        }
        let mut paths = BTreeSet::new();
        for path in &self.paths {
            validate_path_hint(path)?;
            if !paths.insert(path.as_str()) {
                return Err(ObserverContractError::InvalidEnvelope(
                    "snapshot.read_scope.paths must be unique",
                ));
            }
        }
        match self.kind {
            ReadScopeKind::WholeView
                if self.paths.is_empty()
                    && self.completeness == ReadScopeCompleteness::Complete =>
            {
                Ok(())
            }
            ReadScopeKind::PathSet if !self.paths.is_empty() => Ok(()),
            _ => Err(ObserverContractError::InvalidEnvelope(
                "read_scope kind, paths, and completeness are inconsistent",
            )),
        }
    }
}

/// `whole_view` means raw bytes for every readable entry in the selected authorized view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadScopeKind {
    WholeView,
    PathSet,
}

/// Whether the descriptor covers all intended entries or only a partial set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadScopeCompleteness {
    Complete,
    Partial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotView {
    Head,
    Index,
    Worktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotState {
    Available,
    Missing,
    Stale,
}

/// A receipt for delivery only; none of these states means code or handoff completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationAck {
    pub protocol: String,
    pub message_type: String,
    pub request_id: String,
    pub producer_id: String,
    pub ack_id: String,
    pub delivery_id: String,
    pub event_id: String,
    pub status: AckStatus,
    /// Forward-compatible optional data. Consumers ignore its contents.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

impl ObservationAck {
    /// Decode one bounded receipt acknowledgement.
    pub fn decode(bytes: &[u8]) -> Result<Self, ObserverContractError> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(ObserverContractError::MessageTooLarge);
        }
        let ack: Self =
            serde_json::from_slice(bytes).map_err(|_| ObserverContractError::InvalidJson)?;
        ack.validate()?;
        Ok(ack)
    }

    pub fn validate(&self) -> Result<(), ObserverContractError> {
        if self.protocol != PROTOCOL_VERSION {
            return Err(ObserverContractError::UnsupportedVersion);
        }
        if self.message_type != "observation_ack" {
            return Err(ObserverContractError::UnsupportedMessageType);
        }
        validate_id(&self.request_id, "request_id")?;
        validate_id(&self.producer_id, "producer_id")?;
        validate_id(&self.ack_id, "ack_id")?;
        validate_id(&self.delivery_id, "delivery_id")?;
        validate_id(&self.event_id, "event_id")?;
        validate_extensions(&self.extensions)
    }
}

/// Only delivery disposition; code execution and handoff outcomes are not representable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AckStatus {
    Received,
    Duplicate,
    Rejected,
    ReconcileRequired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObserverContractError {
    MessageTooLarge,
    InvalidJson,
    UnsupportedVersion,
    UnsupportedMessageType,
    UnsupportedRequiredCapability(String),
    InvalidEnvelope(&'static str),
}

impl fmt::Display for ObserverContractError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MessageTooLarge => formatter.write_str("observer message exceeds the byte limit"),
            Self::InvalidJson => formatter.write_str("observer message is not valid v1 JSON shape"),
            Self::UnsupportedVersion => {
                formatter.write_str("unsupported observer protocol version")
            }
            Self::UnsupportedMessageType => {
                formatter.write_str("unsupported observer message type")
            }
            Self::UnsupportedRequiredCapability(capability) => {
                write!(
                    formatter,
                    "unsupported required observer capability `{capability}`"
                )
            }
            Self::InvalidEnvelope(reason) => {
                write!(formatter, "invalid observer message: {reason}")
            }
        }
    }
}

impl std::error::Error for ObserverContractError {}

fn validate_id(value: &str, field: &'static str) -> Result<(), ObserverContractError> {
    validate_text(value, MAX_IDENTIFIER_CHARS, field)?;
    if value.trim().is_empty() {
        return Err(ObserverContractError::InvalidEnvelope(field));
    }
    Ok(())
}

fn validate_ref(value: &str, field: &'static str) -> Result<(), ObserverContractError> {
    validate_text(value, 1_024, field)?;
    if value.trim().is_empty() {
        return Err(ObserverContractError::InvalidEnvelope(field));
    }
    Ok(())
}

fn validate_full_oid(value: &str, field: &'static str) -> Result<(), ObserverContractError> {
    if (value.len() != 40 && value.len() != 64)
        || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(ObserverContractError::InvalidEnvelope(field));
    }
    Ok(())
}

fn validate_text(
    value: &str,
    max_chars: usize,
    field: &'static str,
) -> Result<(), ObserverContractError> {
    if value.is_empty() || value.chars().count() > max_chars || value.chars().any(char::is_control)
    {
        return Err(ObserverContractError::InvalidEnvelope(field));
    }
    Ok(())
}

fn valid_token(value: &str, max_chars: usize) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && value.chars().count() <= max_chars
        && chars.all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-')
        })
}

fn validate_path_hint(path: &str) -> Result<(), ObserverContractError> {
    if path.is_empty()
        || path.chars().count() > MAX_PATH_CHARS
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(ObserverContractError::InvalidEnvelope(
            "event path hints must be bounded relative paths using `/` separators",
        ));
    }
    Ok(())
}

fn valid_sha256_digest(digest: &str) -> bool {
    let Some(hex) = digest.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64
        && hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn validate_extensions(extensions: &BTreeMap<String, Value>) -> Result<(), ObserverContractError> {
    if extensions.len() > MAX_EXTENSION_COUNT
        || extensions.keys().any(|name| !valid_token(name, 64))
    {
        return Err(ObserverContractError::InvalidEnvelope(
            "extensions must use at most 16 bounded namespaced tokens",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "observer_tests.rs"]
mod tests;
