//! Single-authority resolution of catalog, policy and pin sources for
//! read-only preview.
//!
//! In base/head mode only a valid full-OID base commit is the authority
//! for catalog, policy and pin lanes; head and worktree bytes are
//! proposals and protected-input drift, never replacements. In local
//! mode a caller-selected directory snapshot is a reference
//! inventory/pin, and the embedded catalog is a proposal only when no
//! repository source was selected. An invalid selected source or two
//! same-authority sources yield a gap or conflict, never a union of
//! catalogs. Precedence (`floor > project > default`) ranks records and
//! spans inside the catalog domain only, never Git sources.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;
use swe_policy::python_floor as policy_floor;

use crate::base_bindings;
use crate::catalog_lock::LOCK_PATH;

mod base;
pub(super) use base::EXPECTED_BINDINGS;
mod catalog;
mod local;
#[cfg(test)]
mod tests;

const EMBEDDED_LOCATOR: &str = "embedded catalog";
const LEGACY_RUFF_LOCK: &str = base_bindings::RUFF_LOCK_PATH;
const POLICY_PATH: &str = policy_floor::POLICY_PATH;
const FLOOR_LOCK_PATH: &str = policy_floor::PYTHON_FLOOR_LOCK_PATH;
const PREVIEW_CONFIG_PATH: &str = ".swe/config.toml";

/// Which authority mode the caller chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorityMode<'a> {
    /// Local reference mode: no base commit grants protected obligations.
    Local {
        /// Optional caller-selected directory snapshot holding `rules/`
        /// and an optional `aw-swe.lock`.
        directory: Option<&'a Path>,
        /// Caller-supplied local catalog sources at one equal-authority tier.
        sources: Vec<SourceInput<'a>>,
    },
    /// Base/head mode: `base` must be a valid full commit OID and is the
    /// sole catalog/policy/pin authority; `head` supplies proposals only.
    BaseHead {
        base: &'a str,
        head: Option<&'a str>,
        /// Caller-supplied catalog sources at the base authority tier;
        /// competing with the base inventory or each other is a conflict.
        sources: Vec<SourceInput<'a>>,
    },
}

impl AuthorityMode<'_> {
    /// Stable mode name for filtered output.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Local { .. } => "local",
            Self::BaseHead { .. } => "base_head",
        }
    }
}

/// One caller-supplied catalog source with its filtered locator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInput<'a> {
    pub locator: String,
    pub text: &'a str,
}

/// Inputs for one authority resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorityRequest<'a> {
    pub root: &'a Path,
    pub mode: AuthorityMode<'a>,
    /// Whether the native Ruff pin applies to this preview.
    pub ruff_applicable: bool,
    /// Separate approved-scope ref, used only when the caller supplies one.
    pub scope_ref: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    Catalog,
    Pin,
    Policy,
    Scope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneStatus {
    /// One valid authority produced an effective value.
    Effective,
    /// Local reference inventory/pin; never grants a protected gate.
    Reference,
    /// Embedded catalog or absent local source; proposal only.
    Proposal,
    /// Selected authority invalid or unreadable: gap, no fallback.
    Gap,
    /// Two or more same-authority sources compete: no winner.
    Conflict,
    /// No source was selected for this lane.
    NotSelected,
}

/// One rejected proposal with its locator and filtered reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RejectedProposal {
    pub lane: LaneKind,
    pub locator: String,
    pub revision: Option<String>,
    pub reason: String,
}

/// Two or more same-authority sources with every competing locator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuthorityConflict {
    pub lane: LaneKind,
    pub locators: Vec<String>,
    pub reason: String,
}

/// One resolved lane: effective value, source locator, revision or
/// digest, rejected proposals and filtered reasons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lane {
    pub kind: LaneKind,
    pub status: LaneStatus,
    pub effective: Option<String>,
    pub locator: Option<String>,
    pub revision: Option<String>,
    pub digest: Option<String>,
    pub rejected_proposals: Vec<RejectedProposal>,
    pub reasons: Vec<String>,
}

impl Lane {
    pub(super) fn empty(kind: LaneKind, status: LaneStatus) -> Self {
        Self {
            kind,
            status,
            effective: None,
            locator: None,
            revision: None,
            digest: None,
            rejected_proposals: Vec::new(),
            reasons: Vec::new(),
        }
    }
}

/// Filtered metadata of one effective catalog record (no raw TOML).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordProvenance {
    pub locator: String,
    pub rule_id: String,
    pub verifier: String,
    pub precedence: String,
    pub version: u64,
    pub severity: String,
    #[serde(skip)]
    pub(crate) contract: RuleContract,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuleContract {
    pub(crate) kind: String,
    pub(crate) status: String,
    pub(crate) trigger: Vec<String>,
    pub(crate) applies_include: Vec<String>,
    pub(crate) applies_exclude: Vec<String>,
    pub(crate) gate: Option<String>,
    pub(crate) required: bool,
    pub(crate) consumer: Option<String>,
}

/// `floor > project > default` ranking inside the catalog domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogPrecedence {
    /// Active rule ids in descending precedence rank, then id order.
    pub ranked: Vec<String>,
    /// Top-tier span winners from `resolve_spans`.
    pub winners: Vec<String>,
    /// Lower-tier findings kept visible as advisories.
    pub advisories: Vec<String>,
    /// Conflicting spans with no winner.
    pub conflicts: Vec<String>,
}

/// What head proposes and why the base obligations do not drop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeadDiff {
    pub base_oid: String,
    pub head_oid: String,
    pub changed_paths: Vec<String>,
    /// Protected-input paths from the v1 path selector (CFG-001 drift).
    pub protected_proposals: Vec<String>,
    /// Preview profile config paths head changed.
    pub profile_proposals: Vec<String>,
    pub non_drop_reason: String,
    pub rejected_proposals: Vec<RejectedProposal>,
}

/// Complete single-authority resolution for one preview invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuthorityResolution {
    pub mode: &'static str,
    pub base_oid: Option<String>,
    pub head_oid: Option<String>,
    pub scope_ref: Option<String>,
    pub lanes: BTreeMap<LaneKind, Lane>,
    /// Filtered provenance of effective authoritative records.
    pub records: Vec<RecordProvenance>,
    /// Filtered provenance of embedded or local proposal records.
    pub proposal_records: Vec<RecordProvenance>,
    /// Exact source locators of the single effective catalog authority.
    pub catalog_locators: Vec<String>,
    pub precedence: Option<CatalogPrecedence>,
    /// Effective expected Ruff pin, absent on gap or conflict.
    pub expected_ruff_version: Option<String>,
    /// Lock status of the selected authority (`matched`, `mismatch`,
    /// `invalid`, `not_pinned`, or `absent`).
    pub lock_status: Option<String>,
    /// Declared Python floor from base policy, when effective.
    #[serde(skip)]
    pub floor: Option<policy_floor::PythonFloor>,
    /// Pinned Python floor tools from base policy lock, when effective.
    #[serde(skip)]
    pub floor_pins: Option<policy_floor::PythonFloorPins>,
    /// Filtered summary of the effective floor declaration.
    pub floor_summary: Option<String>,
    /// Filtered summary of the effective floor pins.
    pub floor_pin_summary: Option<String>,
    /// Expected catalog bindings loaded with full source provenance.
    pub expected_bindings: Vec<RecordProvenance>,
    pub head_diff: Option<HeadDiff>,
    pub conflicts: Vec<AuthorityConflict>,
    pub rejected_proposals: Vec<RejectedProposal>,
    /// Preview is read-only: no lane grants or lifts a protected gate.
    pub grants_protected_gate: bool,
}

impl AuthorityResolution {
    pub(super) fn new(mode: &'static str) -> Self {
        let mut lanes = BTreeMap::new();
        for kind in [
            LaneKind::Catalog,
            LaneKind::Pin,
            LaneKind::Policy,
            LaneKind::Scope,
        ] {
            lanes.insert(kind, Lane::empty(kind, LaneStatus::NotSelected));
        }
        Self {
            mode,
            base_oid: None,
            head_oid: None,
            scope_ref: None,
            lanes,
            records: Vec::new(),
            proposal_records: Vec::new(),
            catalog_locators: Vec::new(),
            precedence: None,
            expected_ruff_version: None,
            lock_status: None,
            floor: None,
            floor_pins: None,
            floor_summary: None,
            floor_pin_summary: None,
            expected_bindings: Vec::new(),
            head_diff: None,
            conflicts: Vec::new(),
            rejected_proposals: Vec::new(),
            grants_protected_gate: false,
        }
    }

    pub(super) fn lane_mut(&mut self, kind: LaneKind) -> &mut Lane {
        self.lanes
            .get_mut(&kind)
            .expect("all lane kinds initialized")
    }

    pub(super) fn reject(
        &mut self,
        lane: LaneKind,
        locator: impl Into<String>,
        revision: Option<String>,
        reason: impl Into<String>,
    ) {
        self.rejected_proposals.push(RejectedProposal {
            lane,
            locator: locator.into(),
            revision,
            reason: reason.into(),
        });
    }

    pub(super) fn conflict(
        &mut self,
        lane: LaneKind,
        mut locators: Vec<String>,
        reason: impl Into<String>,
    ) {
        locators.sort();
        locators.dedup();
        self.conflicts.push(AuthorityConflict {
            lane,
            locators,
            reason: reason.into(),
        });
    }

    fn finalize(mut self) -> Self {
        self.rejected_proposals.sort_by(|a, b| {
            (a.lane, &a.locator, &a.revision, &a.reason).cmp(&(
                b.lane,
                &b.locator,
                &b.revision,
                &b.reason,
            ))
        });
        self.rejected_proposals.dedup();
        self.conflicts.sort_by(|a, b| {
            (a.lane, &a.locators, &a.reason).cmp(&(b.lane, &b.locators, &b.reason))
        });
        self.conflicts.dedup();
        for kind in [
            LaneKind::Catalog,
            LaneKind::Pin,
            LaneKind::Policy,
            LaneKind::Scope,
        ] {
            let rejected = self
                .rejected_proposals
                .iter()
                .filter(|r| r.lane == kind)
                .cloned()
                .collect();
            let lane = self.lane_mut(kind);
            lane.rejected_proposals = rejected;
            lane.reasons.sort();
            lane.reasons.dedup();
        }
        self
    }
}

/// Resolve the single authority for one preview invocation. All failures
/// become lane gaps or conflicts; nothing falls back to a weaker source.
pub fn resolve(req: AuthorityRequest<'_>) -> AuthorityResolution {
    let mut res = AuthorityResolution::new(req.mode.name());
    res.scope_ref = req.scope_ref.map(ToOwned::to_owned);
    match &req.mode {
        AuthorityMode::Local { directory, sources } => {
            local::resolve(&mut res, *directory, sources, req.ruff_applicable);
        }
        AuthorityMode::BaseHead {
            base,
            head,
            sources,
        } => {
            base::resolve(
                &mut res,
                req.root,
                base,
                *head,
                sources,
                req.ruff_applicable,
            );
        }
    }
    resolve_scope(&mut res, req.scope_ref);
    res.finalize()
}

/// A full commit OID: 40 (SHA-1) or 64 (SHA-256) hex digits.
fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn resolve_scope(res: &mut AuthorityResolution, scope_ref: Option<&str>) {
    let lane = res.lane_mut(LaneKind::Scope);
    match scope_ref {
        Some(locator) if !locator.trim().is_empty() => {
            lane.status = LaneStatus::Effective;
            lane.effective = Some("caller-supplied separate scope ref".to_string());
            lane.locator = Some(locator.to_string());
            lane.revision = is_full_oid(locator).then(|| locator.to_string());
        }
        Some(_) => {
            lane.status = LaneStatus::Gap;
            lane.reasons
                .push("empty caller-supplied scope ref".to_string());
        }
        None => lane.status = LaneStatus::NotSelected,
    }
}

pub(super) fn lane_for_path(path: &str) -> LaneKind {
    if path == LOCK_PATH || path == LEGACY_RUFF_LOCK || path == FLOOR_LOCK_PATH {
        LaneKind::Pin
    } else if path == POLICY_PATH || path == PREVIEW_CONFIG_PATH {
        LaneKind::Policy
    } else {
        LaneKind::Catalog
    }
}
