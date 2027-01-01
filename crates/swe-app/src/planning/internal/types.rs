//! Typed inputs, bindings, and actual-ledger records for internal predicates.

use swe_check::import_cycles::ImportEdge;
use swe_check::suppression::ChangedLineRange;
use swe_model::Run;

use crate::planning::obligations::{ObligationLedger, RevisionId, ViewId};

/// Rule identity, version, and severity copied from the caller's catalog
/// binding. Every measured finding is stamped with these exact values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleBinding {
    pub rule_id: String,
    pub version: u64,
    pub severity: String,
}

/// Exact base/head OID and view identity that all bound predicate inputs
/// belong to. View is kept distinct from both OIDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundCandidate {
    pub base: RevisionId,
    pub head: RevisionId,
    pub view: ViewId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PredicateKind {
    /// Built-in broad-suppression predicate (`SUP-001`) over changed head lines.
    Suppression,
    /// New-import cycle ratchet over resolved base/head module edges.
    ImportCycle,
}

/// Caller-catalog evidence that this predicate applies to the exact obligation.
/// Rule IDs stay caller-bound; the module does not assume a fixed cycle rule ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PredicateProof {
    /// Built-in suppression predicate; `suppression_run` fixes its rule ID.
    BuiltInSuppression,
    /// The caller's catalog record for this obligation declares the resolved
    /// import-cycle verifier seam at `locator`.
    ImportCycleCatalog { locator: String, verifier: String },
    /// No applicability proof was supplied.
    Unproven,
}

/// Whether the caller established the complete target set for a domain-scoped
/// obligation. Supplied files alone never prove domain completeness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainCoverageProof {
    CompleteForDomain,
    Unproven,
}

/// Head-side Python file content for one bound candidate. `head_ranges` are
/// the 1-based added/replaced line ranges on this head side, so unchanged base
/// lines are outside the measured region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundPythonFile {
    pub path: String,
    pub content: String,
    pub head_ranges: Vec<ChangedLineRange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphSideState {
    Complete,
    Incomplete,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphSideCompleteness {
    pub state: GraphSideState,
    pub detail: Option<String>,
}

/// Per-side completeness of the resolved base/head import graphs. A subset of
/// edges never proves graph completeness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphCompleteness {
    pub base: GraphSideCompleteness,
    pub head: GraphSideCompleteness,
}

/// Resolved internal import edges for both sides of one bound B/H pair, with
/// its own candidate identity and per-side completeness evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundImportGraph {
    pub candidate: BoundCandidate,
    pub base_edges: Vec<ImportEdge>,
    pub head_edges: Vec<ImportEdge>,
    pub completeness: GraphCompleteness,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegInput {
    Suppression {
        /// Candidate identity this head content and diff were bound from.
        candidate: BoundCandidate,
        files: Vec<BoundPythonFile>,
        /// Requested suppression targets with no bound head content.
        missing_targets: Vec<String>,
        /// Declared complete target set and proof for a domain-scoped obligation.
        domain_targets: Vec<String>,
        domain_coverage: DomainCoverageProof,
    },
    ImportCycle(BoundImportGraph),
    /// The leg was selected, but its bound input is absent.
    Missing {
        detail: String,
    },
}

/// One caller-selected internal predicate leg for one ledger obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredicateLeg {
    pub obligation_index: usize,
    pub predicate: PredicateKind,
    pub binding: RuleBinding,
    pub proof: PredicateProof,
    pub input: LegInput,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredFileRegion {
    pub path: String,
    pub ranges: Vec<ChangedLineRange>,
}

/// The exact region and input the predicate actually measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeasuredRegion {
    ChangedHeadLines(Vec<MeasuredFileRegion>),
    ImportGraph {
        base_edges: Vec<ImportEdge>,
        head_edges: Vec<ImportEdge>,
    },
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActualStatus {
    /// Predicate completed and observed at least one finding.
    ObservedFinding,
    /// Predicate completed over its full measured region with no finding.
    ObservedClean,
    /// Required evidence is missing or only partially measured.
    Incomplete,
    /// Bound input cannot be applied to this obligation under this predicate.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncompleteReason {
    /// Ledger, obligation, or predicate input identities do not match.
    IdentityMismatch(String),
    /// No bound input exists for this selected leg.
    MissingBoundInput(String),
    /// Some requested targets were not measured; observed findings are kept.
    PartialCoverage(Vec<String>),
    /// Target or graph completeness is unknown; never clean.
    UnknownCoverage(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsupportedReason {
    RuleMismatch {
        expected: Option<String>,
        got: String,
    },
    VersionMismatch {
        expected: Option<u64>,
        got: u64,
    },
    PredicateNotApplicable(String),
}

/// Internal predicate observations never discharge native verifier coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeCoverageState {
    /// An internal predicate completed; native coverage remains unestablished.
    NotDischarged,
    /// No internal predicate completed on this obligation.
    NotMeasured,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredFinding {
    pub obligation_index: usize,
    pub predicate: PredicateKind,
    pub rule_id: String,
    pub version: u64,
    pub severity: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: Option<u32>,
    pub end_column: Option<u32>,
    pub cycle: Vec<String>,
    pub message: String,
    pub candidate: BoundCandidate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActualEntry {
    pub obligation_index: usize,
    pub predicate: Option<PredicateKind>,
    pub binding: Option<RuleBinding>,
    pub candidate: BoundCandidate,
    pub measured_region: MeasuredRegion,
    pub status: ActualStatus,
    /// Publishable findings on the measured region.
    pub findings: Vec<MeasuredFinding>,
    /// Raw predicate observations retained when baseline completeness is
    /// unproven. These are distinct from `findings` and never assert a new
    /// edge or a new cycle.
    pub unconfirmed_findings: Vec<MeasuredFinding>,
    /// Run evidence from `suppression_run` for the SUP-001 predicate.
    pub run: Option<Run>,
    pub incomplete_reason: Option<IncompleteReason>,
    pub unsupported_reason: Option<UnsupportedReason>,
    pub native_coverage: NativeCoverageState,
}

/// Why a selected leg was not measured against any required obligation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoredLegReason {
    OutOfRange,
    ObligationNotRequired,
    ObligationNotApplicable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredLeg {
    pub obligation_index: usize,
    pub predicate: PredicateKind,
    pub reason: IgnoredLegReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActualLedger {
    pub candidate: BoundCandidate,
    pub entries: Vec<ActualEntry>,
    /// Required obligations with incomplete coverage: those whose own leg is
    /// incomplete/unsupported plus those reported incomplete elsewhere.
    pub required_incomplete: Vec<usize>,
    /// Selected legs that could not be attached to a required obligation.
    pub ignored_legs: Vec<IgnoredLeg>,
    /// Internal predicate observations cannot establish native coverage.
    pub native_coverage: NativeCoverageState,
}

impl ActualLedger {
    pub fn findings(&self) -> Vec<&MeasuredFinding> {
        self.entries
            .iter()
            .flat_map(|entry| entry.findings.iter())
            .collect()
    }

    pub fn is_incomplete(&self) -> bool {
        !self.required_incomplete.is_empty()
    }
}

pub struct InternalRequest<'a> {
    pub ledger: &'a ObligationLedger,
    pub candidate: BoundCandidate,
    pub legs: &'a [PredicateLeg],
    /// Required obligations already reported incomplete by another planning
    /// surface (for example `SchedulePlan::required_incomplete`).
    pub other_incomplete: &'a [usize],
}
