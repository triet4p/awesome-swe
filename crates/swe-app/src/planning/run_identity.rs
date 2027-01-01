//! Versioned typed identity and equivalence contract for one completed native
//! measurement.
//!
//! An identity is issued only when every axis that can influence the result is
//! bound to verified facts from the real admission/run seam
//! ([`NativePlan`], [`PlanBinding`], [`ToolPolicy`], [`BoundCandidate`],
//! [`BoundaryStamp`], [`RequestedActual`], [`NativeObservation`]). The SHA-256
//! [`IdentityHash`] is a lookup key only: acceptance always compares the typed
//! axis map, so a hash match alone never discharges an obligation.
//!
//! The single supported positive leg is `NativeTool::RuffLintFormat` on
//! [`NativeSide::Head`] with an exact pinned version, caller/trusted
//! `OrderedPath` selection rooted at `NativeGrant.tool_root`,
//! `AdapterIsolated` config, `AdapterScrubbed` env, `SnapshotRoot` cwd,
//! `AdapterFixed` argv, and safe relative targets over an exact immutable OID
//! tree. This leg can bind the resolved executable (canonical path plus
//! SHA-256 digest), probed version, and trusted config/env/runtime contracts
//! before invocation, so exact immutable tree identity replaces per-file
//! proof. Pyright (declared type root/interpreter contract not wired into
//! `native_legs`) and pytest (`CoverageState::CollectionOnly`, never
//! discharges execution) remain on the cold path.
//!
//! No store, skip, lease, schedule, or report change lives here.

mod encoding;
#[cfg(test)]
mod tests;
mod types;
mod validation;

pub use types::*;
pub use validation::is_supported_positive_leg;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::external::RunnerIsolation;
use super::native::{
    AdmittedLeg, NativeGrant, NativeObservation, NativePlan, ToolPolicy, VersionContract,
};
use super::obligations::ObligationLedger;
use super::schedule::{BoundaryStamp, SchedulePlan, SnapshotIdentity};
use validation::{
    freshness_value, observation_is_discharged, push_unique, requested_actual_matches,
    required_digest, safe_policy_contract,
};

use encoding::encode_value;

/// Wire version of the canonical typed encoding.
pub const RUN_IDENTITY_VERSION: u32 = 1;

/// Exhaustive, ordered set of axes that can change a native measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IdentityAxis {
    Candidate,
    RepoWorktree,
    Boundary,
    Dependencies,
    Paths,
    ExecutionMode,
    Tool,
    Runtime,
    Environment,
    Runner,
    Policy,
    Permit,
    Isolation,
    Stage,
    Target,
    Coverage,
    Freshness,
}

impl IdentityAxis {
    pub const ALL: &'static [Self] = &[
        Self::Candidate,
        Self::RepoWorktree,
        Self::Boundary,
        Self::Dependencies,
        Self::Paths,
        Self::ExecutionMode,
        Self::Tool,
        Self::Runtime,
        Self::Environment,
        Self::Runner,
        Self::Policy,
        Self::Permit,
        Self::Isolation,
        Self::Stage,
        Self::Target,
        Self::Coverage,
        Self::Freshness,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::RepoWorktree => "repo_worktree",
            Self::Boundary => "boundary",
            Self::Dependencies => "dependencies",
            Self::Paths => "paths",
            Self::ExecutionMode => "execution_mode",
            Self::Tool => "tool",
            Self::Runtime => "runtime",
            Self::Environment => "environment",
            Self::Runner => "runner",
            Self::Policy => "policy",
            Self::Permit => "permit",
            Self::Isolation => "isolation",
            Self::Stage => "stage",
            Self::Target => "target",
            Self::Coverage => "coverage",
            Self::Freshness => "freshness",
        }
    }
}

/// Contractual reasons an axis may be declared not applicable. A bare
/// "unused" claim is not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisReason {
    /// Input is an exact immutable B/H OID tree; freshness is carried by the
    /// candidate identity and resolved tool contracts, not a snapshot stamp.
    ExactImmutableTree,
    /// Whole-tree exact binding replaces per-file coverage proof.
    WholeTreeBinding,
    /// No dirty batch or observer boundary participates in this leg.
    NoBatchInput,
    /// Only the pinned toolchain digest is a dependency; no dynamic layer.
    PinnedToolchainOnly,
    /// Direct bounded native process, no delegate isolation profile.
    DirectBoundedProcess,
    /// Native leg with no external runner contract.
    NativeOnlyLeg,
}

impl AxisReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExactImmutableTree => "exact_immutable_tree",
            Self::WholeTreeBinding => "whole_tree_binding",
            Self::NoBatchInput => "no_batch_input",
            Self::PinnedToolchainOnly => "pinned_toolchain_only",
            Self::DirectBoundedProcess => "direct_bounded_process",
            Self::NativeOnlyLeg => "native_only_leg",
        }
    }

    /// Whether this reason is contractually permitted for the given axis.
    pub fn is_valid_for(self, axis: IdentityAxis) -> bool {
        matches!(
            (axis, self),
            (
                IdentityAxis::Boundary,
                Self::ExactImmutableTree | Self::NoBatchInput
            ) | (IdentityAxis::Freshness, Self::ExactImmutableTree)
                | (IdentityAxis::Dependencies, Self::PinnedToolchainOnly)
                | (IdentityAxis::Target, Self::WholeTreeBinding)
                | (IdentityAxis::Isolation, Self::DirectBoundedProcess)
                | (IdentityAxis::Runner, Self::NativeOnlyLeg)
        )
    }
}

/// Phase of the native observation an identity may describe. Only
/// [`MeasurementStage::CompletedObservation`] is dischargeable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasurementStage {
    AdmissionOnly,
    ProbeOnly,
    MaterializeOnly,
    InvokeOnly,
    CompletedObservation,
}

impl MeasurementStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AdmissionOnly => "admission_only",
            Self::ProbeOnly => "probe_only",
            Self::MaterializeOnly => "materialize_only",
            Self::InvokeOnly => "invoke_only",
            Self::CompletedObservation => "completed_observation",
        }
    }

    pub fn is_completed(self) -> bool {
        self == Self::CompletedObservation
    }
}

/// Exact input a caller can supply for freshness. A label or a wall-clock
/// timestamp is never provenance and always makes the input ineligible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FreshnessProof {
    Boundary(Box<BoundaryStamp>),
    Snapshot(SnapshotIdentity),
    NotApplicable(AxisReason),
    Label(String),
    Timestamp(u64),
}

/// Verified tool/runtime/config facts bound before invocation. Every digest
/// must be a lowercase hex SHA-256 token of the exact resolved artifact;
/// names, version labels, or timestamps are rejected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedToolFacts {
    pub executable: Option<String>,
    pub executable_digest: Option<String>,
    pub observed_version: Option<String>,
    pub config_contract_digest: Option<String>,
    pub env_contract_digest: Option<String>,
    pub runtime_digest: Option<String>,
    pub isolation: Option<RunnerIsolation>,
}

/// Why no dischargeable identity could be issued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IneligibilityReason {
    AmbiguousAdmittedLeg(String),
    LedgerIdentityMismatch,
    BoundaryIdentityMismatch,
    UntrustedPolicy,
    MissingExecutionGrant,
    MissingInvocationPermit,
    StalePolicyOrToolchainRevision,
    InvalidPolicyContract(String),
    UnsupportedPositiveLeg(super::native::NativeTool),
    MissingToolContract(String),
    MissingEnvironmentContract(String),
    MissingRuntimeContract(String),
    MissingIsolationContract,
    MissingFreshnessProof(String),
    DisallowedProvenance(String),
    InvalidDigestToken(String),
    UntrustedRoot(String),
    ResolvedToolMismatch(String),
    IncompleteExecution(MeasurementStage),
    IncompleteCoverage(String),
    RequestedActualMismatch(String),
    InvalidApplicabilityReason(IdentityAxis, AxisReason),
    ConflictingNotApplicable(IdentityAxis, AxisReason),
    ObservationCandidateMismatch,
    PlanGrantMismatch,
    PlanPolicyMismatch,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IneligibilityReport {
    pub reasons: Vec<IneligibilityReason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityOutcome {
    Eligible(RunIdentity),
    Ineligible(IneligibilityReport),
}

impl IdentityOutcome {
    pub fn identity(&self) -> Option<&RunIdentity> {
        match self {
            Self::Eligible(identity) => Some(identity),
            Self::Ineligible(_) => None,
        }
    }

    pub fn is_eligible(&self) -> bool {
        matches!(self, Self::Eligible(_))
    }

    pub fn reasons(&self) -> &[IneligibilityReason] {
        match self {
            Self::Eligible(_) => &[],
            Self::Ineligible(report) => &report.reasons,
        }
    }
}

/// All real bound facts needed to decide one native leg's run identity.
#[derive(Debug, Clone)]
pub struct RunIdentityRequest<'a> {
    pub plan: &'a NativePlan,
    pub ledger: &'a ObligationLedger,
    pub grant: &'a NativeGrant,
    pub schedule: Option<&'a SchedulePlan>,
    pub observation: &'a NativeObservation,
    pub facts: &'a ResolvedToolFacts,
    pub freshness: &'a FreshnessProof,
    pub stage: MeasurementStage,
    /// Contractual declarations for axes that do not apply to this leg.
    /// Each reason must be allowed for its axis by [`AxisReason::is_valid_for`].
    pub not_applicable: &'a [(IdentityAxis, AxisReason)],
}

fn strip_extended_prefix(path: &str) -> Cow<'_, str> {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        // `\\?\UNC\server\share` -> `\\server\share`
        return Cow::Owned(format!(r"\\{rest}"));
    }
    match path.strip_prefix(r"\\?\") {
        Some(rest) => Cow::Borrowed(rest),
        None => Cow::Borrowed(path),
    }
}

fn declared_reason(
    declarations: &[(IdentityAxis, AxisReason)],
    axis: IdentityAxis,
) -> Option<AxisReason> {
    declarations
        .iter()
        .find(|(candidate, _)| *candidate == axis)
        .map(|(_, reason)| *reason)
}

/// Derive a dischargeable typed run identity, or an ineligibility report.
/// No identity is issued when an influential axis cannot be verified.
pub fn derive(request: RunIdentityRequest<'_>) -> IdentityOutcome {
    let mut reasons: Vec<IneligibilityReason> = Vec::new();
    let plan = request.plan;
    let ledger = request.ledger;
    let grant = request.grant;
    let observation = request.observation;
    let facts = request.facts;

    let boundary_unbound = grant.boundary.is_none();
    let freshness_unbound = matches!(request.freshness, FreshnessProof::NotApplicable(_));
    for &(axis, reason) in request.not_applicable {
        if !reason.is_valid_for(axis) {
            push_unique(
                &mut reasons,
                IneligibilityReason::InvalidApplicabilityReason(axis, reason),
            );
            continue;
        }
        let genuinely_unbound = match axis {
            IdentityAxis::Boundary => boundary_unbound,
            IdentityAxis::Freshness => freshness_unbound,
            _ => false,
        };
        if !genuinely_unbound {
            push_unique(
                &mut reasons,
                IneligibilityReason::ConflictingNotApplicable(axis, reason),
            );
        }
    }
    if let FreshnessProof::NotApplicable(proof_reason) = request.freshness
        && let Some(declared) = declared_reason(request.not_applicable, IdentityAxis::Freshness)
        && declared != *proof_reason
    {
        push_unique(
            &mut reasons,
            IneligibilityReason::ConflictingNotApplicable(IdentityAxis::Freshness, declared),
        );
    }

    let matching: Vec<&AdmittedLeg> = plan
        .admitted
        .iter()
        .filter(|admitted| {
            admitted.leg.obligation_index == observation.obligation_index
                && admitted.leg.tool == observation.tool
                && admitted.leg.side == observation.side
        })
        .collect();
    let Some(admitted) = (if matching.len() == 1 {
        matching.first().copied()
    } else {
        push_unique(
            &mut reasons,
            IneligibilityReason::AmbiguousAdmittedLeg(format!(
                "expected one admitted leg for observation, found {}",
                matching.len()
            )),
        );
        None
    }) else {
        return IdentityOutcome::Ineligible(IneligibilityReport { reasons });
    };
    let leg = &admitted.leg;
    let policy = &leg.policy;

    if observation.candidate != plan.binding.candidate {
        push_unique(
            &mut reasons,
            IneligibilityReason::ObservationCandidateMismatch,
        );
    }
    if plan.binding.grant != *grant {
        push_unique(&mut reasons, IneligibilityReason::PlanGrantMismatch);
    }
    let admitted_policies: Vec<ToolPolicy> = plan
        .admitted
        .iter()
        .map(|entry| entry.leg.policy.clone())
        .collect();
    if plan.binding.policies != admitted_policies {
        push_unique(&mut reasons, IneligibilityReason::PlanPolicyMismatch);
    }
    if !is_supported_positive_leg(leg) {
        push_unique(
            &mut reasons,
            IneligibilityReason::UnsupportedPositiveLeg(leg.tool),
        );
    }
    safe_policy_contract(grant.source, policy, &mut reasons);
    if plan.binding.ledger_identity != ledger.identity {
        push_unique(&mut reasons, IneligibilityReason::LedgerIdentityMismatch);
    }
    if plan.binding.boundary != grant.boundary {
        push_unique(&mut reasons, IneligibilityReason::BoundaryIdentityMismatch);
    }
    if let Some(schedule) = request.schedule
        && (grant.boundary.as_ref() != Some(&schedule.boundary)
            || schedule.boundary.identity.ledger != ledger.identity)
    {
        push_unique(&mut reasons, IneligibilityReason::BoundaryIdentityMismatch);
    }

    let Some(execution) = grant.execution.as_ref() else {
        push_unique(&mut reasons, IneligibilityReason::MissingExecutionGrant);
        return IdentityOutcome::Ineligible(IneligibilityReport { reasons });
    };
    let Some(invocation) = grant.invocation.as_ref() else {
        push_unique(&mut reasons, IneligibilityReason::MissingInvocationPermit);
        return IdentityOutcome::Ineligible(IneligibilityReport { reasons });
    };
    if invocation.policy_revision != execution.policy_revision
        || invocation.toolchain_revision != execution.toolchain_revision
        || !invocation.permitted_tools.contains(&leg.tool)
    {
        push_unique(&mut reasons, IneligibilityReason::MissingInvocationPermit);
    }
    if let Some(boundary) = &grant.boundary
        && (execution.policy_revision != boundary.policy_revision
            || execution.toolchain_revision != boundary.toolchain_revision)
    {
        push_unique(
            &mut reasons,
            IneligibilityReason::StalePolicyOrToolchainRevision,
        );
    }
    if let Some(schedule) = request.schedule
        && (execution.policy_revision != schedule.boundary.policy_revision
            || execution.toolchain_revision != schedule.boundary.toolchain_revision)
    {
        push_unique(
            &mut reasons,
            IneligibilityReason::StalePolicyOrToolchainRevision,
        );
    }

    let trusted_root_separated = grant.cwd.is_absolute()
        && grant.tool_root.is_absolute()
        && grant.scratch_root.is_absolute()
        && !grant.scratch_root.starts_with(&grant.cwd)
        && !grant.tool_root.starts_with(&grant.cwd)
        && !grant.tool_root.starts_with(&grant.scratch_root)
        && !grant.scratch_root.starts_with(&grant.tool_root);
    if !trusted_root_separated {
        push_unique(
            &mut reasons,
            IneligibilityReason::UntrustedRoot("cwd/tool_root/scratch_root separation".into()),
        );
    }

    let executable = facts
        .executable
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            push_unique(
                &mut reasons,
                IneligibilityReason::MissingToolContract("resolved executable".into()),
            );
            ""
        });
    let executable_digest = required_digest(
        &facts.executable_digest,
        IneligibilityReason::MissingToolContract("executable digest".into()),
        &mut reasons,
    );
    let env_contract_digest = required_digest(
        &facts.env_contract_digest,
        IneligibilityReason::MissingEnvironmentContract("env contract digest".into()),
        &mut reasons,
    );
    let config_contract_digest = required_digest(
        &facts.config_contract_digest,
        IneligibilityReason::MissingToolContract("config contract digest".into()),
        &mut reasons,
    );
    let runtime_digest = required_digest(
        &facts.runtime_digest,
        IneligibilityReason::MissingRuntimeContract("runtime digest".into()),
        &mut reasons,
    );
    let isolation = facts.isolation;
    if isolation.is_none() {
        push_unique(&mut reasons, IneligibilityReason::MissingIsolationContract);
    }
    let observed_version = facts
        .observed_version
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            push_unique(
                &mut reasons,
                IneligibilityReason::MissingRuntimeContract("observed probe version".into()),
            );
            ""
        });

    // `std::fs::canonicalize` preserves the Windows `\\?\` prefix on grant
    // roots while the resolved executable fact strips it for lexical binding;
    // compare normalized paths so both representations agree on containment.
    let tool_root_text = grant.tool_root.to_string_lossy();
    let cwd_text = grant.cwd.to_string_lossy();
    let scratch_text = grant.scratch_root.to_string_lossy();
    let normalized_executable = strip_extended_prefix(executable);
    let normalized_tool_root = strip_extended_prefix(&tool_root_text);
    let normalized_cwd = strip_extended_prefix(&cwd_text);
    let normalized_scratch = strip_extended_prefix(&scratch_text);
    let path = Path::new(normalized_executable.as_ref());
    if !path.starts_with(normalized_tool_root.as_ref())
        || path.starts_with(normalized_cwd.as_ref())
        || path.starts_with(normalized_scratch.as_ref())
        || observation
            .tool_executable
            .as_deref()
            .map(strip_extended_prefix)
            .as_deref()
            != Some(normalized_executable.as_ref())
    {
        push_unique(
            &mut reasons,
            IneligibilityReason::ResolvedToolMismatch(
                "resolved executable outside trusted root or observation".into(),
            ),
        );
    }
    if facts.observed_version.as_deref() != observation.observed_version.as_deref()
        || observation.observed_version.as_deref()
            != match &policy.version {
                VersionContract::Exact(version) => Some(version.as_str()),
                VersionContract::Minimum(_) => None,
            }
    {
        push_unique(
            &mut reasons,
            IneligibilityReason::ResolvedToolMismatch(
                "probed version does not match exact contract".into(),
            ),
        );
    }

    if !request.stage.is_completed() {
        push_unique(
            &mut reasons,
            IneligibilityReason::IncompleteExecution(request.stage),
        );
    }
    observation_is_discharged(
        observation.status,
        observation.native_coverage,
        observation.failure.is_some(),
        observation.phases.invoke_processes,
        &mut reasons,
    );
    requested_actual_matches(leg, &observation.requested_actual, &mut reasons);

    let freshness_axis_value = freshness_value(request.freshness, &grant.boundary, &mut reasons);
    let boundary_value = match grant.boundary.clone() {
        Some(stamp) => AxisValue::Boundary(stamp),
        None => match declared_reason(request.not_applicable, IdentityAxis::Boundary) {
            Some(reason) if reason.is_valid_for(IdentityAxis::Boundary) => {
                AxisValue::NotApplicable(reason)
            }
            _ => {
                if !matches!(freshness_axis_value, AxisValue::NotApplicable(_)) {
                    push_unique(
                        &mut reasons,
                        IneligibilityReason::MissingFreshnessProof("boundary".into()),
                    );
                }
                AxisValue::NotApplicable(AxisReason::ExactImmutableTree)
            }
        },
    };

    let (
        Some(executable_digest),
        Some(env_contract_digest),
        Some(config_contract_digest),
        Some(runtime_digest),
        Some(isolation),
    ) = (
        executable_digest,
        env_contract_digest,
        config_contract_digest,
        runtime_digest,
        isolation,
    )
    else {
        return IdentityOutcome::Ineligible(IneligibilityReport { reasons });
    };
    if !reasons.is_empty() {
        return IdentityOutcome::Ineligible(IneligibilityReport { reasons });
    }

    let mut axes: BTreeMap<IdentityAxis, AxisValue> = BTreeMap::new();
    axes.insert(
        IdentityAxis::Candidate,
        AxisValue::Candidate(plan.binding.candidate.clone()),
    );
    axes.insert(
        IdentityAxis::RepoWorktree,
        AxisValue::RepoWorktree(RepoWorktreeAxis {
            ledger_identity: ledger.identity.clone(),
            grant_source: grant.source,
            policy_source: policy.source,
        }),
    );
    axes.insert(IdentityAxis::Boundary, boundary_value);
    axes.insert(
        IdentityAxis::Dependencies,
        AxisValue::Dependencies(DependencyAxis {
            config: policy.config,
            argv: policy.argv,
            config_contract_digest,
            declared_type_root: leg.type_root.clone(),
            version_contract: policy.version.clone(),
        }),
    );
    axes.insert(
        IdentityAxis::Paths,
        AxisValue::Paths(PathAxis {
            cwd_binding: policy.cwd,
            cwd: grant.cwd.clone(),
            tool_root: grant.tool_root.clone(),
            scratch_root: grant.scratch_root.clone(),
            selection: policy.selection.clone(),
        }),
    );
    axes.insert(
        IdentityAxis::ExecutionMode,
        AxisValue::ExecutionMode(ExecutionModeAxis {
            side: leg.side,
            config: policy.config,
            env: policy.env,
            cwd: policy.cwd,
            argv: policy.argv,
        }),
    );
    axes.insert(
        IdentityAxis::Tool,
        AxisValue::Tool(ToolAxis {
            tool: leg.tool,
            selection: policy.selection.clone(),
            executable: executable.to_string(),
            executable_digest,
        }),
    );
    axes.insert(
        IdentityAxis::Runtime,
        AxisValue::Runtime(RuntimeAxis {
            observed_version: observed_version.to_string(),
            runtime_digest,
        }),
    );
    axes.insert(
        IdentityAxis::Environment,
        AxisValue::Environment(EnvironmentAxis {
            env: policy.env,
            env_contract_digest,
        }),
    );
    axes.insert(
        IdentityAxis::Runner,
        AxisValue::Runner(RunnerAxis {
            runner_version: execution.toolchain_revision.clone(),
            toolchain_revision: execution.toolchain_revision.clone(),
            policy_revision: execution.policy_revision.clone(),
        }),
    );
    axes.insert(IdentityAxis::Policy, AxisValue::Policy(policy.clone()));
    axes.insert(
        IdentityAxis::Permit,
        AxisValue::Permit(PermitAxis {
            execution: execution.clone(),
            invocation: invocation.clone(),
        }),
    );
    axes.insert(
        IdentityAxis::Isolation,
        AxisValue::Isolation(IsolationAxis {
            isolation,
            trusted_root_separated,
        }),
    );
    axes.insert(IdentityAxis::Stage, AxisValue::Stage(request.stage));
    axes.insert(
        IdentityAxis::Target,
        AxisValue::Target(TargetAxis {
            obligation_index: observation.obligation_index,
            requested_actual: observation.requested_actual.clone(),
            files_analyzed: observation.files_analyzed,
        }),
    );
    axes.insert(
        IdentityAxis::Coverage,
        AxisValue::Coverage(CoverageAxis {
            status: observation.status,
            native_coverage: observation.native_coverage,
            internal_coverage: observation.internal_coverage,
            failure_phase: observation.failure.as_ref().map(|failure| failure.phase),
        }),
    );
    axes.insert(IdentityAxis::Freshness, freshness_axis_value);

    let mut canonical = String::new();
    for axis in IdentityAxis::ALL {
        if let Some(value) = axes.get(axis) {
            canonical.push_str(&format!(
                "v{}\t{}\t{}\n",
                RUN_IDENTITY_VERSION,
                axis.as_str(),
                encode_value(value)
            ));
        }
    }
    let lookup_hash = IdentityHash::from_bytes(Sha256::digest(canonical.as_bytes()).into());

    IdentityOutcome::Eligible(RunIdentity::from_axes(axes, canonical, lookup_hash))
}
