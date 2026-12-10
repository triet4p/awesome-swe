//! Lifecycle transitions: promotion receipts, supersession, and
//! retirement evidence, all supplied by the caller.

use std::collections::BTreeSet;

use crate::record::{Diagnostic, RuleRecord, Status};

use super::{DEFAULT_RETIREMENT_WINDOW, diag};

/// Caller-produced replay receipt for one rule's fixtures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureReceipt {
    pub rule_id: String,
    pub red_complete: bool,
    pub red_fired: bool,
    pub green_complete: bool,
    pub green_fired: bool,
}

impl FixtureReceipt {
    pub fn proves_promotion(&self) -> bool {
        self.red_complete && self.red_fired && self.green_complete && !self.green_fired
    }
}

/// Caller-computed streak of consecutive applicable, completed,
/// non-firing evaluations, judged against `window`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetirementEvidence {
    pub rule_id: String,
    pub consecutive_clean_completed: u64,
    pub window: u64,
}

impl RetirementEvidence {
    pub fn new(rule_id: impl Into<String>, consecutive_clean_completed: u64) -> Self {
        Self {
            rule_id: rule_id.into(),
            consecutive_clean_completed,
            window: DEFAULT_RETIREMENT_WINDOW,
        }
    }
    pub fn with_window(
        rule_id: impl Into<String>,
        consecutive_clean_completed: u64,
        window: u64,
    ) -> Self {
        Self {
            rule_id: rule_id.into(),
            consecutive_clean_completed,
            window,
        }
    }
    pub fn sufficient(&self) -> bool {
        self.window > 0 && self.consecutive_clean_completed >= self.window
    }
}

/// Caller-supplied evidence for transition checks. Missing pieces
/// refuse transitions rather than being invented.
#[derive(Debug, Clone, Default)]
pub struct TransitionContext {
    pub known_verifiers: Vec<String>,
    pub receipts: Vec<FixtureReceipt>,
    pub retirement_evidence: Vec<RetirementEvidence>,
    pub active_rule_ids: BTreeSet<String>,
}

impl TransitionContext {
    pub fn receipt_for(&self, rule_id: &str) -> Option<&FixtureReceipt> {
        self.receipts.iter().find(|r| r.rule_id == rule_id)
    }
    pub fn retirement_for(&self, rule_id: &str) -> Option<&RetirementEvidence> {
        self.retirement_evidence
            .iter()
            .find(|r| r.rule_id == rule_id)
    }
}

/// Why a `draft -> active` promotion is refused; empty when the
/// binding resolves and the receipt proves red/green behaviour.
pub fn promotion_diagnostics(
    record: &RuleRecord,
    receipt: Option<&FixtureReceipt>,
    known_verifiers: &[String],
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let refuse = |msg: String, out: &mut Vec<Diagnostic>| {
        out.push(diag("invalid-transition", msg, &record.id, "status"));
    };
    if !known_verifiers.iter().any(|v| v == &record.verifier) {
        refuse(
            format!(
                "binding does not resolve: verifier {:?} is not known",
                record.verifier
            ),
            &mut out,
        );
    }
    if !record.binding.resolves() {
        refuse("binding does not resolve: no gate named".into(), &mut out);
    }
    match receipt {
        None => refuse(
            "no fixture receipt supplied; promotion requires caller replay evidence".into(),
            &mut out,
        ),
        Some(r) if r.rule_id != record.id => refuse(
            format!("receipt is for rule {:?}, not {:?}", r.rule_id, record.id),
            &mut out,
        ),
        Some(r) => {
            if !r.red_complete {
                refuse("red fixture replay did not complete".into(), &mut out);
            }
            if !r.red_fired {
                refuse("red fixture did not fire".into(), &mut out);
            }
            if !r.green_complete {
                refuse("green fixture replay did not complete".into(), &mut out);
            }
            if r.green_fired {
                refuse("green fixture fired".into(), &mut out);
            }
        }
    }
    out
}

fn transition_diags(
    previous: &RuleRecord,
    current: &RuleRecord,
    ctx: &TransitionContext,
) -> Vec<Diagnostic> {
    if previous.id != current.id {
        return vec![diag(
            "invalid-transition",
            format!(
                "transition pairs different rules {:?} and {:?}",
                previous.id, current.id
            ),
            &current.id,
            "id",
        )];
    }
    let refuse = |msg: String| diag("invalid-transition", msg, &current.id, "status");
    match (previous.status, current.status) {
        (a, b) if a == b => Vec::new(),
        (Status::Draft, Status::Active) =>
            promotion_diagnostics(current, ctx.receipt_for(&current.id), &ctx.known_verifiers),
        (Status::Active, Status::Deprecated) => match &current.superseded_by {
            None => vec![refuse("active -> deprecated requires superseded_by".into())],
            Some(t) if t == &current.id => vec![refuse("superseded_by must name another rule".into())],
            Some(t) if !ctx.active_rule_ids.contains(t) =>
                vec![refuse(format!("superseded_by {t:?} does not name an active rule"))],
            _ => Vec::new(),
        },
        (Status::Active, Status::Dead) => match ctx.retirement_for(&current.id) {
            Some(ev) if ev.sufficient() => Vec::new(),
            Some(ev) => vec![refuse(format!(
                "retirement evidence is insufficient: {}/{} consecutive clean completed evaluations",
                ev.consecutive_clean_completed, ev.window))],
            None => vec![refuse(
                "no retirement evidence supplied; active -> dead requires a completed-evidence window".into())],
        },
        (from, to) => vec![refuse(format!(
            "transition {} -> {} is not allowed (no re-activation, no return to draft)",
            from.as_str(), to.as_str()))],
    }
}

/// Validate one record's lifecycle transition.
pub fn validate_transition(
    previous: &RuleRecord,
    current: &RuleRecord,
    ctx: &TransitionContext,
) -> Vec<Diagnostic> {
    transition_diags(previous, current, ctx)
}

/// Validate previous records against the current catalog (active set
/// derived from `current`): paired records go through
/// [`validate_transition`], and an `active` rule that vanished is an
/// `invalid-transition` error — retirement is explicit, never silent
/// disappearance. New rules are judged by the catalog lint.
pub fn validate_against_previous(
    previous: &[RuleRecord],
    current: &[RuleRecord],
    ctx: &TransitionContext,
) -> Vec<Diagnostic> {
    let mut effective = ctx.clone();
    effective.active_rule_ids = current
        .iter()
        .filter(|r| r.status == Status::Active)
        .map(|r| r.id.clone())
        .collect();
    let mut out = Vec::new();
    for prev in previous {
        match current.iter().find(|r| r.id == prev.id) {
            Some(curr) => out.extend(transition_diags(prev, curr, &effective)),
            None if prev.status == Status::Active => out.push(diag(
                "invalid-transition",
                "active rule disappeared from the catalog; retire it explicitly \
                 (deprecated with superseded_by, or dead with evidence) instead"
                    .into(),
                &prev.id,
                "status",
            )),
            None => {}
        }
    }
    out
}
