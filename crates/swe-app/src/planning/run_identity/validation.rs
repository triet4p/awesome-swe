//! Verification rules for the axes that can make an identity ineligible.

use std::path::{Component, Path};

use crate::planning::native::{
    ArgvBinding, ConfigBinding, CwdBinding, EnvBinding, NativeLeg, NativeSide, NativeStatus,
    NativeTool, PolicySource, RequestedActual, ToolSelection, VersionContract,
};
use crate::planning::schedule::{BoundaryStamp, SnapshotIdentity};
use swe_model::observer::{ReadScopeCompleteness, SnapshotState};

use super::types::FreshnessAxis;
use super::{AxisReason, AxisValue, IdentityAxis, IneligibilityReason};

/// The one native leg this contract supports: Ruff lint+format on the exact
/// immutable head tree under the safe adapter profile.
pub fn is_supported_positive_leg(leg: &NativeLeg) -> bool {
    if leg.tool != NativeTool::RuffLintFormat
        || leg.side != NativeSide::Head
        || leg.type_root.is_some()
        || leg.requested.is_empty()
    {
        return false;
    }
    let policy = &leg.policy;
    if policy.tool != leg.tool
        || !policy.source.is_trusted()
        || policy.config != ConfigBinding::AdapterIsolated
        || policy.env != EnvBinding::AdapterScrubbed
        || policy.cwd != CwdBinding::SnapshotRoot
        || policy.argv != ArgvBinding::AdapterFixed
        || !policy.output_bound.is_valid()
        || leg
            .requested
            .iter()
            .any(|target| !safe_relative_target(target))
    {
        return false;
    }
    matches!(&policy.version, VersionContract::Exact(v) if !v.is_empty())
        && matches!(&policy.selection, ToolSelection::OrderedPath(entries) if !entries.is_empty())
}

pub(super) fn safe_relative_target(path: &str) -> bool {
    if path == "." {
        return true;
    }
    let candidate = Path::new(path);
    !candidate.as_os_str().is_empty()
        && candidate
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

pub(super) fn is_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn push_unique(reasons: &mut Vec<IneligibilityReason>, reason: IneligibilityReason) {
    if !reasons.contains(&reason) {
        reasons.push(reason);
    }
}

pub(super) fn required_digest(
    value: &Option<String>,
    missing: IneligibilityReason,
    reasons: &mut Vec<IneligibilityReason>,
) -> Option<String> {
    match value {
        Some(digest) if is_hex_digest(digest) => Some(digest.clone()),
        Some(_) => {
            push_unique(
                reasons,
                IneligibilityReason::InvalidDigestToken("non-sha256 token".into()),
            );
            None
        }
        None => {
            push_unique(reasons, missing);
            None
        }
    }
}

pub(super) fn observation_is_discharged(
    status: NativeStatus,
    native_coverage: crate::planning::native::CoverageState,
    failure: bool,
    invoke_processes: u32,
    reasons: &mut Vec<IneligibilityReason>,
) {
    if invoke_processes == 0 {
        push_unique(
            reasons,
            IneligibilityReason::IncompleteCoverage("no native invocation".into()),
        );
    }
    if !matches!(
        status,
        NativeStatus::ObservedClean | NativeStatus::ObservedFinding
    ) || !native_coverage.discharges_execution()
        || failure
    {
        push_unique(
            reasons,
            IneligibilityReason::IncompleteCoverage(
                "observation did not discharge execution".into(),
            ),
        );
    }
}

pub(super) fn snapshot_is_verified(
    identity: &SnapshotIdentity,
    reasons: &mut Vec<IneligibilityReason>,
) {
    if identity.state != SnapshotState::Available
        || identity
            .digest
            .as_deref()
            .is_none_or(|digest| !is_hex_digest(digest))
    {
        push_unique(
            reasons,
            IneligibilityReason::MissingFreshnessProof("snapshot_state_or_digest".into()),
        );
    }
    if identity
        .read_scope
        .as_ref()
        .is_some_and(|scope| scope.completeness != ReadScopeCompleteness::Complete)
    {
        push_unique(
            reasons,
            IneligibilityReason::IncompleteCoverage("partial_snapshot_read_scope".into()),
        );
    }
}

pub(super) fn requested_actual_matches(
    leg: &NativeLeg,
    requested_actual: &RequestedActual,
    reasons: &mut Vec<IneligibilityReason>,
) {
    if requested_actual.requested != leg.requested {
        push_unique(
            reasons,
            IneligibilityReason::RequestedActualMismatch(
                "requested targets differ from admitted leg".into(),
            ),
        );
    }
    for target in &requested_actual.requested {
        if !requested_actual.accepted.contains(target) {
            push_unique(
                reasons,
                IneligibilityReason::RequestedActualMismatch(format!(
                    "unaccepted target: {target}"
                )),
            );
        }
    }
    if !requested_actual.unsupported.is_empty() {
        push_unique(
            reasons,
            IneligibilityReason::RequestedActualMismatch("unsupported targets present".into()),
        );
    }
    for actual in &requested_actual.actual {
        let covered = requested_actual
            .accepted
            .iter()
            .any(|accepted| accepted == "." || Path::new(actual).starts_with(Path::new(accepted)));
        if !covered {
            push_unique(
                reasons,
                IneligibilityReason::RequestedActualMismatch(format!(
                    "actual path outside accepted scope: {actual}"
                )),
            );
        }
    }
}

pub(super) fn freshness_value(
    proof: &super::FreshnessProof,
    grant_boundary: &Option<BoundaryStamp>,
    reasons: &mut Vec<IneligibilityReason>,
) -> AxisValue {
    match proof {
        super::FreshnessProof::Label(_) | super::FreshnessProof::Timestamp(_) => {
            push_unique(
                reasons,
                IneligibilityReason::DisallowedProvenance(
                    "label/timestamp is not provenance".into(),
                ),
            );
            AxisValue::NotApplicable(AxisReason::ExactImmutableTree)
        }
        super::FreshnessProof::NotApplicable(reason) => {
            if !reason.is_valid_for(IdentityAxis::Freshness) {
                push_unique(
                    reasons,
                    IneligibilityReason::InvalidApplicabilityReason(
                        IdentityAxis::Freshness,
                        *reason,
                    ),
                );
            }
            AxisValue::NotApplicable(*reason)
        }
        super::FreshnessProof::Snapshot(identity) => {
            snapshot_is_verified(identity, reasons);
            AxisValue::Freshness(FreshnessAxis {
                boundary: None,
                snapshot: Some(identity.clone()),
                generation: Some(identity.generation),
            })
        }
        super::FreshnessProof::Boundary(stamp) => {
            if grant_boundary.as_ref() != Some(stamp.as_ref()) {
                push_unique(reasons, IneligibilityReason::BoundaryIdentityMismatch);
            }
            if let Some(identity) = &stamp.snapshot.as_ref().map(|snap| &snap.identity) {
                snapshot_is_verified(identity, reasons);
            }
            AxisValue::Freshness(FreshnessAxis {
                boundary: Some((**stamp).clone()),
                snapshot: stamp.snapshot.as_ref().map(|snap| snap.identity.clone()),
                generation: stamp
                    .identity
                    .batch_key
                    .as_ref()
                    .map(|key| key.generation)
                    .or_else(|| stamp.identity.snapshot.as_ref().map(|snap| snap.generation)),
            })
        }
    }
}

pub(super) fn safe_policy_contract(
    policy_source: PolicySource,
    policy: &crate::planning::native::ToolPolicy,
    reasons: &mut Vec<IneligibilityReason>,
) {
    if !policy_source.is_trusted() {
        push_unique(reasons, IneligibilityReason::UntrustedPolicy);
    }
    if policy.config != ConfigBinding::AdapterIsolated
        || policy.env != EnvBinding::AdapterScrubbed
        || policy.cwd != CwdBinding::SnapshotRoot
        || policy.argv != ArgvBinding::AdapterFixed
        || !policy.output_bound.is_valid()
        || !matches!(&policy.version, VersionContract::Exact(v) if !v.is_empty())
    {
        push_unique(
            reasons,
            IneligibilityReason::InvalidPolicyContract("safe adapter contract not bound".into()),
        );
    }
}
