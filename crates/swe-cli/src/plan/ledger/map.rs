//! Pure mapping from typed planning enums to filtered plan-report tokens.
//! No file contents, raw diagnostics, or absolute paths are copied.

use swe_app::planning::impact::{GapReason, ScopeSelection, ScopeTarget};
use swe_app::planning::obligations::{
    Applicability, Obligation, ObligationClass, SourceKind, UnresolvedReason,
};
use swe_app::planning::schedule::{
    ActionKind as ScheduleKind, ActionReason, CostTier, Prerequisite,
};

use swe_report::plan::{ActionKind, ActionLane, ObligationClass as ReportClass, ObligationState};

pub(super) fn snake_debug<T: std::fmt::Debug>(value: &T) -> String {
    let text = format!("{value:?}");
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii_uppercase() {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

pub(super) fn action_kind(kind: &ScheduleKind) -> ActionKind {
    match kind {
        ScheduleKind::Run => ActionKind::Run,
        ScheduleKind::Skip => ActionKind::Skip,
        ScheduleKind::Defer => ActionKind::Defer,
        ScheduleKind::ReportGap => ActionKind::ReportGap,
        ScheduleKind::Guide => ActionKind::Guide,
        ScheduleKind::RequestReview => ActionKind::RequestReview,
    }
}

pub(super) fn action_reason(reason: &ActionReason) -> &'static str {
    match reason {
        ActionReason::ProvenNotApplicable => "proven_not_applicable",
        ActionReason::RequiredDue => "required_due",
        ActionReason::NotDueYet => "not_due_yet",
        ActionReason::MissingOrAmbiguousTiming => "missing_or_ambiguous_timing",
        ActionReason::MissingWakeOwner => "missing_wake_owner",
        ActionReason::InvalidWakeBoundary => "invalid_wake_boundary",
        ActionReason::UnsupportedWake => "unsupported_wake",
        ActionReason::UnknownApplicability => "unknown_applicability",
        ActionReason::ImpactUnavailable => "impact_unavailable",
        ActionReason::ImpactGap => "impact_gap",
        ActionReason::LedgerUnresolved => "ledger_unresolved",
        ActionReason::MissingSnapshot => "missing_snapshot",
        ActionReason::SnapshotUnavailable => "snapshot_unavailable",
        ActionReason::SnapshotMismatch => "snapshot_mismatch",
        ActionReason::BoundaryIdentityMismatch => "boundary_identity_mismatch",
        ActionReason::BatchContentMismatch => "batch_content_mismatch",
        ActionReason::LedgerIdentityMismatch => "ledger_identity_mismatch",
        ActionReason::HandoffRequiresBatch => "handoff_requires_batch",
        ActionReason::ReadOnlyBoundary => "read_only_boundary",
        ActionReason::MissingExecutionGrant => "missing_execution_grant",
        ActionReason::StaleExecutionGrant => "stale_execution_grant",
        ActionReason::MissingConsumer => "missing_consumer",
        ActionReason::AdvisoryGuidance => "advisory_guidance",
        ActionReason::BaseAuthorityReview => "base_authority_review",
    }
}

pub(super) fn prerequisite(value: &Prerequisite) -> &'static str {
    match value {
        Prerequisite::ProvenNotApplicable => "proven_not_applicable",
        Prerequisite::DueAtBoundary => "due_at_boundary",
        Prerequisite::FutureWakeBoundary => "future_wake_boundary",
        Prerequisite::WakeOwner => "wake_owner",
        Prerequisite::SupportedWakeConsumer => "supported_wake_consumer",
        Prerequisite::KnownApplicability => "known_applicability",
        Prerequisite::CompleteImpact => "complete_impact",
        Prerequisite::ResolvedLedger => "resolved_ledger",
        Prerequisite::CurrentSnapshot => "current_snapshot",
        Prerequisite::BatchSnapshotMatch => "batch_snapshot_match",
        Prerequisite::NonReadOnlyBoundary => "non_read_only_boundary",
        Prerequisite::CurrentExecutionGrant => "current_execution_grant",
        Prerequisite::EstablishedConsumer => "established_consumer",
    }
}

pub(super) fn cost_tier(tier: CostTier) -> &'static str {
    match tier {
        CostTier::Observe => "observe",
        CostTier::Feedback => "feedback",
        CostTier::Verify => "verify",
        CostTier::Assure => "assure",
    }
}

pub(super) fn class(class: ObligationClass) -> ReportClass {
    match class {
        ObligationClass::Required => ReportClass::Required,
        ObligationClass::Advisory => ReportClass::Advisory,
    }
}

pub(super) fn state(applicability: Applicability, has_gap: bool) -> ObligationState {
    if has_gap {
        return ObligationState::Gap;
    }
    match applicability {
        Applicability::Applicable => ObligationState::Selected,
        Applicability::NotApplicable => ObligationState::SkippedNotApplicable,
        Applicability::Unknown => ObligationState::Undetermined,
    }
}

pub(super) fn gap_reason(reason: &GapReason) -> String {
    snake_debug(reason)
}

pub(super) fn unresolved_reason(reason: &UnresolvedReason) -> String {
    snake_debug(reason)
}

/// Required execution lane for one ledger obligation. Unadapted lanes
/// cannot be marked complete or discharged by any runner.
pub(super) fn lane_for(
    obligation: &Obligation,
    verifier: Option<&str>,
    action: ActionKind,
    external_rules: &[&str],
) -> ActionLane {
    if matches!(action, ActionKind::Guide | ActionKind::RequestReview) {
        return ActionLane::Delegated;
    }
    if obligation.source.kind != SourceKind::BaseAuthority {
        return ActionLane::Unadapted;
    }
    if obligation.rule_id.is_none() {
        return if verifier.is_some_and(|v| v.starts_with("native:")) {
            ActionLane::Native
        } else {
            ActionLane::Internal
        };
    }
    if obligation.source.locator.contains("gates.toml")
        || obligation.source.locator.contains("plugin")
        || obligation
            .rule_id
            .as_deref()
            .is_some_and(|rule| external_rules.contains(&rule))
    {
        return ActionLane::External;
    }
    let rule = obligation
        .rule_id
        .as_deref()
        .or(obligation.axis.as_ref().map(|axis| axis.rule_id.as_str()))
        .unwrap_or_default();
    if rule.starts_with("SUP-") || rule.contains("cycle") || rule.contains("CYC") {
        return ActionLane::Internal;
    }
    if verifier.is_some_and(|v| v.starts_with("check:")) {
        return ActionLane::Internal;
    }
    if verifier.is_some_and(|v| {
        v.starts_with("native:")
            || v.starts_with("ruff")
            || v.starts_with("pyright")
            || v.starts_with("pytest")
    }) {
        return ActionLane::Native;
    }
    ActionLane::Unadapted
}

pub(super) fn expected_tool(
    obligation: &Obligation,
    verifier: Option<&str>,
    lane: ActionLane,
) -> String {
    let name = match lane {
        ActionLane::Internal => {
            if obligation.rule_id.is_none() {
                "internal:base_authority".to_string()
            } else if obligation
                .rule_id
                .as_deref()
                .is_some_and(|rule| rule.starts_with("SUP-"))
            {
                "internal:suppression".to_string()
            } else {
                "internal:import_cycles".to_string()
            }
        }
        ActionLane::External => obligation.consumer.gate.clone().unwrap_or_default(),
        ActionLane::Native => verifier.unwrap_or_default().to_string(),
        ActionLane::Delegated | ActionLane::Unadapted => String::new(),
    };
    let normalized: String = name
        .chars()
        .take(32)
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    if name.trim().is_empty() {
        String::new()
    } else {
        normalized.trim_matches('-').to_string()
    }
}

pub(super) fn filtered_locator(locator: &str) -> String {
    if is_safe_path(locator) || is_safe_token(locator) {
        locator.to_string()
    } else {
        "filtered_locator".to_string()
    }
}

pub(super) fn filtered_consumer(obligation: &Obligation) -> String {
    obligation
        .consumer
        .gate
        .as_deref()
        .or(obligation.consumer.delegated_to.as_deref())
        .filter(|value| is_safe_token(value))
        .unwrap_or("runner")
        .to_string()
}

pub(super) fn is_safe_token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

pub(super) fn lane_permitted(lane: ActionLane, native: bool, external: bool) -> bool {
    match lane {
        ActionLane::Internal | ActionLane::Native => native,
        ActionLane::External => external,
        ActionLane::Delegated | ActionLane::Unadapted => false,
    }
}

pub(super) fn selection_targets(selection: &ScopeSelection) -> Vec<String> {
    match selection {
        ScopeSelection::Original => Vec::new(),
        ScopeSelection::Targets(targets) => targets
            .iter()
            .filter_map(|target| match target {
                ScopeTarget::File(path) | ScopeTarget::Target(path) | ScopeTarget::Root(path)
                    if is_safe_path(path) =>
                {
                    Some(path.clone())
                }
                _ => None,
            })
            .collect(),
    }
}

pub(super) fn is_safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 160
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains("..")
        && !path.contains(':')
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'))
}
