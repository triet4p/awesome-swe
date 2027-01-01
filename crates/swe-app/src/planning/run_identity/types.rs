//! Typed axis values and the versioned canonical identity record.

use std::collections::BTreeMap;

use super::{AxisReason, IdentityAxis, RUN_IDENTITY_VERSION};
use crate::planning::external::RunnerIsolation;
use crate::planning::internal::{BoundCandidate, NativeCoverageState};
use crate::planning::native::{
    ArgvBinding, ConfigBinding, CoverageState, CwdBinding, EnvBinding, FailurePhase,
    NativeInvocationPermit, NativeSide, NativeStatus, NativeTool, PolicySource, RequestedActual,
    ToolPolicy, ToolSelection, VersionContract,
};
use crate::planning::obligations::LedgerIdentity;
use crate::planning::schedule::{BoundaryStamp, ExecutionGrant, SnapshotIdentity};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoWorktreeAxis {
    pub ledger_identity: LedgerIdentity,
    pub grant_source: PolicySource,
    pub policy_source: PolicySource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyAxis {
    pub config: ConfigBinding,
    pub argv: ArgvBinding,
    pub config_contract_digest: String,
    pub declared_type_root: Option<String>,
    pub version_contract: VersionContract,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathAxis {
    pub cwd_binding: CwdBinding,
    pub cwd: std::path::PathBuf,
    pub tool_root: std::path::PathBuf,
    pub scratch_root: std::path::PathBuf,
    pub selection: ToolSelection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionModeAxis {
    pub side: NativeSide,
    pub config: ConfigBinding,
    pub env: EnvBinding,
    pub cwd: CwdBinding,
    pub argv: ArgvBinding,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolAxis {
    pub tool: NativeTool,
    pub selection: ToolSelection,
    pub executable: String,
    pub executable_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeAxis {
    pub observed_version: String,
    pub runtime_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentAxis {
    pub env: EnvBinding,
    pub env_contract_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerAxis {
    pub runner_version: String,
    pub toolchain_revision: String,
    pub policy_revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermitAxis {
    pub execution: ExecutionGrant,
    pub invocation: NativeInvocationPermit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolationAxis {
    pub isolation: RunnerIsolation,
    pub trusted_root_separated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetAxis {
    pub obligation_index: usize,
    pub requested_actual: RequestedActual,
    pub files_analyzed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageAxis {
    pub status: NativeStatus,
    pub native_coverage: CoverageState,
    pub internal_coverage: NativeCoverageState,
    pub failure_phase: Option<FailurePhase>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreshnessAxis {
    pub boundary: Option<BoundaryStamp>,
    pub snapshot: Option<SnapshotIdentity>,
    pub generation: Option<u64>,
}

/// Typed axis values hold real project types; nothing is inferred from a
/// report string, plan label, or timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxisValue {
    Candidate(BoundCandidate),
    RepoWorktree(RepoWorktreeAxis),
    Boundary(BoundaryStamp),
    Dependencies(DependencyAxis),
    Paths(PathAxis),
    ExecutionMode(ExecutionModeAxis),
    Tool(ToolAxis),
    Runtime(RuntimeAxis),
    Environment(EnvironmentAxis),
    Runner(RunnerAxis),
    Policy(ToolPolicy),
    Permit(PermitAxis),
    Isolation(IsolationAxis),
    Stage(super::MeasurementStage),
    Target(TargetAxis),
    Coverage(CoverageAxis),
    Freshness(FreshnessAxis),
    NotApplicable(AxisReason),
}

/// SHA-256 of the versioned canonical typed encoding, for lookup only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdentityHash([u8; 32]);

impl IdentityHash {
    pub(crate) fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(self) -> String {
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            use std::fmt::Write;
            let _ = write!(out, "{byte:02x}");
        }
        out
    }
}

/// Versioned typed identity. `equivalent` compares every axis; the hash is
/// only an index into candidate records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunIdentity {
    pub version: u32,
    pub axes: BTreeMap<IdentityAxis, AxisValue>,
    pub canonical: String,
    pub lookup_hash: IdentityHash,
}

impl RunIdentity {
    pub fn axis(&self, axis: IdentityAxis) -> Option<&AxisValue> {
        self.axes.get(&axis)
    }

    pub fn lookup_key(&self) -> IdentityHash {
        self.lookup_hash
    }

    /// Versioned lookup index over the axes bound before invocation.
    /// `Target` and `Coverage` depend on the observation itself, so they are
    /// excluded from the index and verified against the stored outcome by
    /// recomputing the full identity at acceptance time.
    pub fn pre_invocation_index(&self) -> String {
        use sha2::{Digest, Sha256};
        use std::fmt::Write;

        let mut canonical = String::new();
        for axis in IdentityAxis::ALL {
            if matches!(axis, IdentityAxis::Target | IdentityAxis::Coverage) {
                continue;
            }
            if let Some(value) = self.axes.get(axis) {
                canonical.push_str(&format!(
                    "v{}\t{}\t{}\n",
                    super::RUN_IDENTITY_VERSION,
                    axis.as_str(),
                    super::encoding::encode_value(value)
                ));
            }
        }
        let mut out = String::with_capacity(64);
        for byte in Sha256::digest(canonical.as_bytes()) {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    /// Full typed equivalence: a hash collision, label, or timestamp can
    /// never make two different axis maps equivalent.
    pub fn equivalent(&self, other: &Self) -> bool {
        self.version == other.version
            && self.lookup_hash == other.lookup_hash
            && self.canonical == other.canonical
            && self.axes == other.axes
    }

    /// Axes whose typed values differ, for diagnosing a rejected lookup.
    pub fn differs_on(&self, other: &Self) -> Vec<IdentityAxis> {
        IdentityAxis::ALL
            .iter()
            .copied()
            .filter(|axis| self.axes.get(axis) != other.axes.get(axis))
            .collect()
    }

    pub(crate) fn from_axes(
        axes: BTreeMap<IdentityAxis, AxisValue>,
        canonical: String,
        lookup_hash: IdentityHash,
    ) -> Self {
        debug_assert!(canonical.starts_with(&format!("v{RUN_IDENTITY_VERSION}\t")));
        Self {
            version: RUN_IDENTITY_VERSION,
            axes,
            canonical,
            lookup_hash,
        }
    }
}
