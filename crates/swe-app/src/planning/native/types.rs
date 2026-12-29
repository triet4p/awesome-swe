//! Typed caller/trusted policy, admission plans, and native measurements.

use std::path::PathBuf;

use crate::planning::internal::{BoundCandidate, NativeCoverageState};
use crate::planning::obligations::{LedgerIdentity, ObligationLedger};
use crate::planning::schedule::{BoundaryStamp, ExecutionGrant, SchedulePlan};

/// Provenance of one tool/execution policy value. H proposals never grant
/// permission to probe, materialize, or spawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicySource {
    TrustedPolicy,
    Caller,
    HeadProposal,
    Unspecified,
}

impl PolicySource {
    pub fn is_trusted(self) -> bool {
        matches!(self, Self::TrustedPolicy | Self::Caller)
    }
}

/// The only native tools admitted here. Test execution, hooks, scripts,
/// arbitrary shell commands, and candidate imports are never admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeTool {
    /// Read-only Ruff lint + `ruff format --check` over one probed executable.
    RuffLintFormat,
    /// Host-configured Pyright typed check over a declared type root.
    PyrightTyped,
    /// Trusted text-only pytest collection; never test execution.
    PytestTextCollection,
}

/// Which side of the bound B/H pair is materialized for a leg.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeSide {
    Base,
    Head,
}

/// Caller/trusted version contract. Ruff accepts minimum or exact;
/// Pyright and pytest require exact pins under the safe adapter profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionContract {
    Minimum(String),
    Exact(String),
}

impl VersionContract {
    pub fn expected(&self) -> &str {
        match self {
            Self::Minimum(v) | Self::Exact(v) => v,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.expected().trim().is_empty()
    }
}

/// Executable selection, entirely from caller/trusted policy. Ordered PATH
/// preserves the first-tool rule: only the first candidate is ever probed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolSelection {
    OrderedPath(Vec<PathBuf>),
    Interpreter(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigBinding {
    /// Host-built isolated config; no candidate config file is read.
    AdapterIsolated,
    CandidateConfig,
    CustomArgv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvBinding {
    /// Adapter's scrubbed, fixed environment allowlist.
    AdapterScrubbed,
    CandidateSupplied,
    CustomAllowlist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CwdBinding {
    SnapshotRoot,
    CandidateWorktree,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgvBinding {
    /// Adapter's fixed trusted argv; no shell.
    AdapterFixed,
    CandidateSupplied,
    CallerArgv,
}

/// Caller-owned timeout and output cap enforced by the bounded adapter seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputBound {
    pub timeout_millis: u64,
    pub max_output_bytes: usize,
}

impl OutputBound {
    pub fn is_valid(self) -> bool {
        self.timeout_millis > 0 && self.max_output_bytes > 0
    }
}

/// The complete execution contract for one native leg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolPolicy {
    pub source: PolicySource,
    pub tool: NativeTool,
    pub selection: ToolSelection,
    pub version: VersionContract,
    pub config: ConfigBinding,
    pub env: EnvBinding,
    pub cwd: CwdBinding,
    pub argv: ArgvBinding,
    pub output_bound: OutputBound,
}

/// Affirmative caller/trusted permission to invoke native executables for the
/// exact named tools and policy/toolchain revisions. Distinct from the
/// scheduler's `ExecutionGrant`, which explicitly grants no invocation right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeInvocationPermit {
    pub owner: String,
    pub policy_revision: String,
    pub toolchain_revision: String,
    pub permitted_tools: Vec<NativeTool>,
}

/// Caller-owned execution grant, affirmative native invocation permit, and
/// trusted tool/scratch roots. Everything a native process can see or write is
/// rooted here, never in H.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeGrant {
    pub source: PolicySource,
    pub execution: Option<ExecutionGrant>,
    pub invocation: Option<NativeInvocationPermit>,
    pub boundary: Option<BoundaryStamp>,
    pub cwd: PathBuf,
    pub tool_root: PathBuf,
    pub scratch_root: PathBuf,
}

/// One caller-selected native leg attached to one ledger obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeLeg {
    pub obligation_index: usize,
    pub tool: NativeTool,
    pub side: NativeSide,
    pub policy: ToolPolicy,
    /// Requested targets relative to the materialized snapshot root.
    pub requested: Vec<String>,
    /// Declared type root for Pyright, from trusted policy.
    pub type_root: Option<String>,
}

/// Exact binding an admitted plan is stamped with and `run` revalidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanBinding {
    pub candidate: BoundCandidate,
    pub ledger_identity: LedgerIdentity,
    pub boundary: Option<BoundaryStamp>,
    pub grant: NativeGrant,
    pub policies: Vec<ToolPolicy>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionGapReason {
    UntrustedPolicy,
    MissingExecutionGrant,
    MissingInvocationPermit,
    StaleExecutionGrant,
    IdentityMismatch,
    UntrustedToolRoot,
    MissingToolSelection,
    VersionContractUnsupported,
    CandidateInfluencedConfig,
    UnsupportedEnv,
    UnsupportedCwd,
    UnsupportedArgv,
    InvalidOutputBound,
    UnsupportedToolKind,
    InvalidTargets,
    MissingTypeRoot,
    ObligationNotRequired,
    InvalidObligationIndex,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissionGap {
    pub obligation_index: usize,
    pub tool: Option<NativeTool>,
    pub reason: AdmissionGapReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedLeg {
    pub leg: NativeLeg,
    pub bounded_policy: swe_adapter::bounded::BoundedPolicy,
}

/// Pure admission result: zero probes, materializations, or spawns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativePlan {
    pub binding: PlanBinding,
    pub admitted: Vec<AdmittedLeg>,
    pub gaps: Vec<AdmissionGap>,
    pub required_incomplete: Vec<usize>,
    pub probe_processes: u32,
    pub invoke_processes: u32,
    pub materialize_calls: u32,
}

/// Phase where a native observation stopped short of completed evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailurePhase {
    Admission,
    Probe,
    Materialize,
    Start,
    Timeout,
    Parse,
    Coverage,
    VersionMismatch,
    ConfigMismatch,
    OutputBound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeStatus {
    ObservedFinding,
    ObservedClean,
    Incomplete,
    Unsupported,
}

/// Native coverage is separate from internal predicate coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageState {
    /// A completed native check over the full requested/type-root coverage.
    ExecutionDischarged,
    /// Native text collection only; execution was never measured.
    CollectionOnly,
    /// No completed native check.
    NotDischarged,
}

impl CoverageState {
    pub fn discharges_execution(self) -> bool {
        self == Self::ExecutionDischarged
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureRecord {
    pub phase: FailurePhase,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhaseTimings {
    pub probe_micros: u64,
    pub materialize_micros: u64,
    pub invoke_micros: u64,
    pub parse_micros: u64,
    pub probe_processes: u32,
    pub materialize_processes: u32,
    pub invoke_processes: u32,
    pub materialized_files: usize,
}

/// Requested, accepted invocation input, and actually observed output paths
/// stay separate. `accepted` is the adapter-validated input (not evidence);
/// `actual` contains only paths present in native output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestedActual {
    pub requested: Vec<String>,
    pub accepted: Vec<String>,
    pub actual: Vec<String>,
    pub unsupported: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFinding {
    pub obligation_index: usize,
    pub tool: NativeTool,
    pub rule_id: Option<String>,
    pub version: String,
    pub severity: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: Option<u32>,
    pub end_column: Option<u32>,
    pub message: String,
    pub candidate: BoundCandidate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeObservation {
    pub obligation_index: usize,
    pub tool: NativeTool,
    pub side: NativeSide,
    pub candidate: BoundCandidate,
    pub status: NativeStatus,
    pub native_coverage: CoverageState,
    /// Internal predicates remain undischarged unless native evidence completed.
    pub internal_coverage: NativeCoverageState,
    pub findings: Vec<NativeFinding>,
    pub collected_nodes: Vec<String>,
    pub requested_actual: RequestedActual,
    pub phases: PhaseTimings,
    pub tool_executable: Option<String>,
    pub observed_version: Option<String>,
    pub native_exit: Option<i32>,
    pub files_analyzed: Option<u64>,
    pub failure: Option<FailureRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeResult {
    pub binding: PlanBinding,
    pub observations: Vec<NativeObservation>,
    pub gaps: Vec<AdmissionGap>,
    pub required_incomplete: Vec<usize>,
    pub total_probe_processes: u32,
    pub total_invoke_processes: u32,
    pub total_materialize_calls: u32,
    pub total_materialize_processes: u32,
}

impl NativeResult {
    pub fn is_incomplete(&self) -> bool {
        !self.required_incomplete.is_empty()
    }

    pub fn findings(&self) -> Vec<&NativeFinding> {
        self.observations
            .iter()
            .flat_map(|observation| observation.findings.iter())
            .collect()
    }
}

pub struct NativeAdmissionRequest<'a> {
    pub ledger: &'a ObligationLedger,
    pub candidate: BoundCandidate,
    pub grant: &'a NativeGrant,
    pub schedule: Option<&'a SchedulePlan>,
    pub legs: &'a [NativeLeg],
    pub other_incomplete: &'a [usize],
}

pub struct NativeRunRequest<'a> {
    pub plan: &'a NativePlan,
    pub ledger: &'a ObligationLedger,
    pub grant: &'a NativeGrant,
    pub schedule: Option<&'a SchedulePlan>,
}
