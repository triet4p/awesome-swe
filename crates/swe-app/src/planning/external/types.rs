//! Typed contracts, admission plans, and bounded external observations.

use std::collections::BTreeMap;
use std::path::PathBuf;

use swe_context::scope_diff::ScopeStatus;
use swe_model::counters::RuleCounters;
use swe_model::{GateResult, Run};
use swe_verifier::wire::PluginFileInfo;

use crate::planning::internal::BoundCandidate;
use crate::planning::obligations::{LedgerIdentity, ObligationLedger};
use crate::planning::schedule::{BoundaryStamp, ExecutionGrant, SchedulePlan};

/// Which v1 external contract this leg executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalKind {
    Plugin,
    DeclaredGate,
}

/// Provenance of a contract or execution policy. Head proposals never
/// grant admission or skip permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalSource {
    BaseSnapshot,
    CallerTrusted,
    HeadProposal,
    Unspecified,
}

impl ExternalSource {
    pub fn is_trusted(self) -> bool {
        matches!(self, Self::BaseSnapshot | Self::CallerTrusted)
    }
}

/// Contract-owned granularity. Only a file-local contract may authorize
/// skipping a proven-empty turn; v1 `applies` patterns are an offered filter
/// and never grant that permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractGranularity {
    FileLocal,
    WholeTree,
}

/// Explicit file-local empty-skip clause from a trusted contract. `locator`
/// names a repo-relative file in the trusted contract revision and `contract_digest`
/// binds its exact bytes; both are authenticated before a skip is allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmptySkipClause {
    pub locator: String,
    pub contract_digest: String,
}

/// One rule binding declared by the trusted contract, in report vocabulary.
/// Severity always comes from the host rule record, never from plugin output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredRuleSpec {
    pub namespaced: String,
    pub severity: String,
    pub required: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

/// Whether the bound invocation can reach and execute head-authored code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelegateProfile {
    /// Trusted base-bundle/host executable, fixed argv, host-built config,
    /// scrubbed environment; reads head tree only as data.
    HostBoundTrusted,
    /// cwd, config, or delegate could execute head code; requires mandatory
    /// runner isolation, which a bounded host process does not provide.
    MayExecuteHeadCode,
}

/// What the runner actually isolates. A deadline kill or offline launch is
/// not a sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunnerIsolation {
    HostBounded,
    LaunchOffline,
    MandatoryIsolated,
}

impl RunnerIsolation {
    pub fn is_mandatory(self) -> bool {
        self == Self::MandatoryIsolated
    }
}

/// Trusted contract describing one plugin or declared gate. Constructed
/// from the base snapshot or caller-trusted policy, never from H.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalContract {
    pub source: ExternalSource,
    pub revision: String,
    pub name: String,
    pub kind: ExternalKind,
    pub granularity: ContractGranularity,
    /// Only set when the trusted contract explicitly authorizes an empty skip.
    pub empty_skip: Option<EmptySkipClause>,
    /// Contract requirement to execute even with zero offered paths.
    pub empty_run_required: bool,
    /// v1 manifest `applies`: offered-path filter only, never skip permission.
    pub applies: Vec<String>,
    /// Trusted argv from the base manifest, bound before any commit read.
    pub argv: Vec<String>,
    pub declared: Vec<DeclaredRuleSpec>,
    pub delegate: DelegateProfile,
    pub timeout_millis: u64,
    pub output_cap_bytes: usize,
    /// SHA-256 hex of the trusted contract bytes.
    pub contract_digest: String,
}

/// One complete tree-to-tree diff entry, including both ends of a rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullDiffEntry {
    pub old_path: Option<String>,
    pub path: String,
    pub status: ScopeStatus,
}

/// Complete trusted diff over the exact bound `(base, head)` pair.
/// `complete == false` or `extraction_error.is_some()` means extraction
/// failed: an offer built from it is never proof of emptiness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullDiff {
    pub base: String,
    pub head: String,
    pub entries: Vec<FullDiffEntry>,
    pub complete: bool,
    pub extraction_error: Option<String>,
}

/// Exact executable and contract binding the caller permits a leg to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermittedExternal {
    pub name: String,
    pub kind: ExternalKind,
    pub executable: PathBuf,
    pub contract_digest: String,
    pub base_oid: String,
    pub delegate: DelegateProfile,
}

/// Affirmative caller/trusted invocation permit for exact bound executables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalInvocationPermit {
    pub owner: String,
    pub policy_revision: String,
    pub toolchain_revision: String,
    pub permitted: Vec<PermittedExternal>,
}

/// Caller-owned fixture, tool root, scratch root, and permission.
/// The candidate worktree is never a spawn cwd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalGrant {
    pub source: crate::planning::native::PolicySource,
    pub execution: Option<ExecutionGrant>,
    pub invocation: Option<ExternalInvocationPermit>,
    pub boundary: Option<BoundaryStamp>,
    pub fixture_root: PathBuf,
    pub tool_root: PathBuf,
    pub scratch_root: PathBuf,
    pub isolation: RunnerIsolation,
}

/// One caller-selected external leg attached to a ledger obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalLeg {
    pub obligation_index: usize,
    pub contract: ExternalContract,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalGapReason {
    UntrustedPolicy,
    UntrustedContract,
    MissingExecutionGrant,
    MissingInvocationPermit,
    StaleExecutionGrant,
    IdentityMismatch,
    ContractBindingMismatch,
    UnpermittedExecutable,
    UnpermittedDelegate,
    MandatoryIsolationRequired,
    ExtractionGap,
    OfferingExtractionGap,
    UnauthenticatedSkipClause,
    InvalidOutputBound,
    InvalidObligationIndex,
    ObligationNotRequired,
    PlanChanged,
    TrustedBundleInvalid,
    MaterializeFailed,
    StartFailed,
    Timeout,
    OutputBound,
    WireParseFailed,
    CoverageInvalid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalGap {
    pub obligation_index: usize,
    pub name: Option<String>,
    pub reason: ExternalGapReason,
    pub detail: String,
}

/// Proof that an empty turn is genuinely not applicable. Constructed only
/// after the trusted contract's file-local clause and the complete diff
/// (both rename sides, no extraction errors) have been checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkipProof {
    pub clause: EmptySkipClause,
    pub contract_digest: String,
    pub base: String,
    pub head: String,
    pub rename_sides_checked: Vec<String>,
    pub offered: Vec<String>,
    pub expected: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunReason {
    NonEmptyOffer,
    WholeTreeRequired,
    EmptyRunRequired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Skip(SkipProof),
    Run(RunReason),
    Gap(ExternalGapReason),
}

/// Observed applicability facts attached to each leg decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicabilityFacts {
    pub contract_digest: String,
    pub contract_source: ExternalSource,
    pub offered: Vec<String>,
    pub rename_sides_checked: Vec<String>,
    pub extraction_error: Option<String>,
    pub offering_errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegDecision {
    pub obligation_index: usize,
    pub name: String,
    pub kind: ExternalKind,
    pub decision: Decision,
    pub applicability: ApplicabilityFacts,
    pub executable: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalPlanBinding {
    pub candidate: BoundCandidate,
    pub ledger_identity: LedgerIdentity,
    pub boundary: Option<BoundaryStamp>,
    pub grant: ExternalGrant,
    pub diff: FullDiff,
    pub legs: Vec<ExternalLeg>,
}

/// Pure admission result: zero verifier probes, materializations, or spawns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalPlan {
    pub binding: ExternalPlanBinding,
    pub decisions: Vec<LegDecision>,
    pub gaps: Vec<ExternalGap>,
    pub required_incomplete: Vec<usize>,
    /// Verifier probes: always 0; external legs never probe before admission.
    pub probe_processes: u32,
    /// Read-only `git` object processes started during admission input reads.
    pub input_git_processes: u32,
    pub materialize_calls: u32,
    pub invoke_processes: u32,
}

impl ExternalPlan {
    pub fn should_spawn(&self) -> bool {
        self.decisions
            .iter()
            .any(|leg| matches!(leg.decision, Decision::Run(_)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalFailurePhase {
    Admission,
    Offering,
    Materialize,
    Start,
    Timeout,
    OutputBound,
    Parse,
    Coverage,
    Isolation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalFailure {
    pub phase: ExternalFailurePhase,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalStatus {
    Skipped,
    ObservedFinding,
    ObservedClean,
    Blocked,
    Incomplete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalCoverage {
    ExecutionDischarged,
    NotDischarged,
}

impl ExternalCoverage {
    pub fn discharges_execution(self) -> bool {
        self == Self::ExecutionDischarged
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalFinding {
    pub obligation_index: usize,
    pub rule_id: String,
    pub severity: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
    pub candidate: BoundCandidate,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalPhases {
    pub context_micros: u64,
    pub materialize_micros: u64,
    pub invoke_micros: u64,
    pub parse_micros: u64,
    pub probe_processes: u32,
    pub materialize_calls: u32,
    pub materialize_processes: u32,
    pub materialized_files: usize,
    pub invoke_processes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalObservation {
    pub obligation_index: usize,
    pub name: String,
    pub kind: ExternalKind,
    pub candidate: BoundCandidate,
    pub status: ExternalStatus,
    pub coverage: ExternalCoverage,
    pub findings: Vec<ExternalFinding>,
    pub runs: Vec<Run>,
    pub counters: Vec<RuleCounters>,
    pub gate_results: Vec<GateResult>,
    pub reasons: Vec<String>,
    pub phases: ExternalPhases,
    pub executable: Option<String>,
    pub output_digest: Option<String>,
    pub output_truncated: bool,
    pub failure: Option<ExternalFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalResult {
    pub binding: ExternalPlanBinding,
    pub observations: Vec<ExternalObservation>,
    pub gaps: Vec<ExternalGap>,
    pub required_incomplete: Vec<usize>,
    pub findings: Vec<ExternalFinding>,
    /// Verifier probes: always 0 for external legs.
    pub total_probe_processes: u32,
    /// Read-only `git` processes started during admission input reads.
    pub total_input_git_processes: u32,
    pub total_materialize_calls: u32,
    pub total_materialize_processes: u32,
    pub total_invoke_processes: u32,
}

impl ExternalResult {
    pub fn is_incomplete(&self) -> bool {
        !self.required_incomplete.is_empty()
    }
}

pub struct ExternalAdmissionRequest<'a> {
    pub ledger: &'a ObligationLedger,
    pub candidate: BoundCandidate,
    pub diff: &'a FullDiff,
    pub grant: &'a ExternalGrant,
    pub schedule: Option<&'a SchedulePlan>,
    pub legs: &'a [ExternalLeg],
    pub other_incomplete: &'a [usize],
}

pub struct ExternalRunRequest<'a> {
    pub plan: &'a ExternalPlan,
    pub ledger: &'a ObligationLedger,
    pub diff: &'a FullDiff,
    pub grant: &'a ExternalGrant,
    pub schedule: Option<&'a SchedulePlan>,
    /// Measured findings from other actions; always preserved.
    pub other_findings: &'a [ExternalFinding],
}

/// Offered file map used for the v1 wire context and host coverage checks.
pub type OfferedFiles = BTreeMap<String, PluginFileInfo>;
