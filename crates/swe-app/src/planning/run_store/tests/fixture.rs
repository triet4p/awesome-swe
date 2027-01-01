use std::path::PathBuf;
use std::time::Duration;

use sha2::{Digest, Sha256};
use swe_adapter::bounded::BoundedPolicy;
use swe_model::observer::{ReadScope, ReadScopeCompleteness, ReadScopeKind, SnapshotState};

use crate::planning::external::RunnerIsolation;
use crate::planning::internal::{BoundCandidate, NativeCoverageState};
use crate::planning::native::{
    AdmittedLeg, ArgvBinding, ConfigBinding, CoverageState, CwdBinding, EnvBinding, NativeGrant,
    NativeInvocationPermit, NativeLeg, NativeObservation, NativePlan, NativeSide, NativeStatus,
    NativeTool, OutputBound, PhaseTimings, PlanBinding, PolicySource, RequestedActual, ToolPolicy,
    ToolSelection, VersionContract,
};
use crate::planning::obligations::{
    Applicability, ContextSource, LedgerChangedSet, LedgerIdentity, Obligation, ObligationClass,
    ObligationLedger, ObligationSource, RepositoryId, RevisionId, ScopeRefId, SourceKind, ViewId,
    WorkId, WorktreeId,
};
use crate::planning::run_identity::{
    FreshnessProof, IdentityOutcome, MeasurementStage, ResolvedToolFacts, RunIdentity,
    RunIdentityRequest, derive as derive_identity,
};
use crate::planning::run_store::{
    AllowedOutcome, LookupRequest, ProducerBinding, PublishOutcome, PublishRequest, StoreLimits,
    StoreRoots,
};
use crate::planning::schedule::{
    BoundaryId, BoundaryIdentity, BoundaryKind, BoundaryStamp, ExecutionGrant, ScheduleAction,
    SchedulePlan, SnapshotIdentity, SnapshotStamp,
};

pub(super) fn digest(label: &str) -> String {
    let bytes = Sha256::digest(label.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub(super) struct ScopedStore {
    pub(super) roots: StoreRoots,
    pub(super) limits: StoreLimits,
}

impl ScopedStore {
    pub(super) fn new(label: &str) -> Self {
        let base = std::env::current_dir()
            .expect("cwd")
            .join(".tmp")
            .join("run-store-tests")
            .join(label);
        let _ = std::fs::remove_dir_all(&base);
        for name in ["state", "candidate", "receipt", "artifacts"] {
            std::fs::create_dir_all(base.join(name)).expect("create scoped root");
        }
        Self {
            roots: StoreRoots {
                state_root: base.join("state"),
                candidate_root: base.join("candidate"),
                receipt_root: base.join("receipt"),
                artifacts_root: base.join("artifacts"),
            },
            limits: StoreLimits::default(),
        }
    }

    pub(super) fn state(&self) -> &std::path::Path {
        &self.roots.state_root
    }

    pub(super) fn record_path(&self, identity: &RunIdentity) -> PathBuf {
        self.state()
            .join("records/v1")
            .join(format!("{}.json", identity.lookup_key().to_hex()))
    }
}

fn base_oid() -> String {
    "a".repeat(40)
}

fn head_oid() -> String {
    "b".repeat(40)
}

fn scoped_dir(name: &str) -> PathBuf {
    let dir = std::env::current_dir()
        .expect("cwd")
        .join(".tmp/run-store-tests")
        .join(name);
    std::fs::create_dir_all(&dir).expect("create scoped dir");
    dir
}

fn tool_root() -> PathBuf {
    scoped_dir("trusted-tools")
}

fn executable() -> String {
    tool_root().join("ruff.exe").to_string_lossy().to_string()
}

fn snapshot_identity() -> SnapshotIdentity {
    SnapshotIdentity {
        generation: 7,
        state: SnapshotState::Available,
        head_ref: Some("HEAD".into()),
        head_oid: Some(head_oid()),
        index_oid: Some("c".repeat(40)),
        digest: Some(digest("snapshot-v1")),
        read_scope: Some(ReadScope {
            kind: ReadScopeKind::WholeView,
            paths: Vec::new(),
            completeness: ReadScopeCompleteness::Complete,
        }),
        unavailable_reason: None,
    }
}

fn boundary_stamp(ledger: &LedgerIdentity) -> BoundaryStamp {
    BoundaryStamp {
        id: BoundaryId {
            sequence: 7,
            label: "boundary-7".into(),
        },
        kind: BoundaryKind::Trigger,
        new_trigger: false,
        identity: BoundaryIdentity {
            ledger: ledger.clone(),
            batch_key: None,
            batch: None,
            snapshot: Some(snapshot_identity()),
        },
        policy_revision: "policy-rev-1".into(),
        toolchain_revision: "toolchain-rev-1".into(),
        snapshot: Some(SnapshotStamp {
            identity: snapshot_identity(),
            batch: None,
        }),
    }
}

fn ledger_identity() -> LedgerIdentity {
    LedgerIdentity {
        repository: Some(crate::planning::obligations::Provenanced {
            value: RepositoryId("repo-1".into()),
            source: ContextSource::GitWorktree,
        }),
        worktree: Some(crate::planning::obligations::Provenanced {
            value: WorktreeId("wt-1".into()),
            source: ContextSource::GitWorktree,
        }),
        view: Some(crate::planning::obligations::Provenanced {
            value: ViewId("worktree".into()),
            source: ContextSource::PreviewAuthority,
        }),
        base: Some(crate::planning::obligations::Provenanced {
            value: RevisionId(base_oid()),
            source: ContextSource::GitMetadata,
        }),
        head: Some(crate::planning::obligations::Provenanced {
            value: RevisionId(head_oid()),
            source: ContextSource::GitMetadata,
        }),
        scope_ref: Some(crate::planning::obligations::Provenanced {
            value: ScopeRefId("scope-1".into()),
            source: ContextSource::Caller,
        }),
        work_id: Some(WorkId("task-1".into())),
        attempt_id: Some(crate::planning::obligations::AttemptId("attempt-1".into())),
    }
}

fn policy() -> ToolPolicy {
    ToolPolicy {
        source: PolicySource::Caller,
        tool: NativeTool::RuffLintFormat,
        selection: ToolSelection::OrderedPath(vec![tool_root()]),
        version: VersionContract::Exact("0.11.13".into()),
        config: ConfigBinding::AdapterIsolated,
        env: EnvBinding::AdapterScrubbed,
        cwd: CwdBinding::SnapshotRoot,
        argv: ArgvBinding::AdapterFixed,
        output_bound: OutputBound {
            timeout_millis: 60_000,
            max_output_bytes: 256 * 1024,
        },
    }
}

pub(super) fn observation(targets: &[&str]) -> NativeObservation {
    let requested: Vec<String> = targets.iter().map(|s| (*s).to_string()).collect();
    NativeObservation {
        obligation_index: 0,
        tool: NativeTool::RuffLintFormat,
        side: NativeSide::Head,
        candidate: BoundCandidate {
            base: RevisionId(base_oid()),
            head: RevisionId(head_oid()),
            view: ViewId("worktree".into()),
        },
        status: NativeStatus::ObservedClean,
        native_coverage: CoverageState::ExecutionDischarged,
        internal_coverage: NativeCoverageState::NotDischarged,
        findings: Vec::new(),
        collected_nodes: Vec::new(),
        requested_actual: RequestedActual {
            requested: requested.clone(),
            accepted: requested,
            actual: Vec::new(),
            unsupported: Vec::new(),
        },
        phases: PhaseTimings {
            probe_processes: 1,
            invoke_processes: 2,
            ..PhaseTimings::default()
        },
        tool_executable: Some(executable()),
        observed_version: Some("0.11.13".into()),
        native_exit: Some(0),
        files_analyzed: None,
        failure: None,
    }
}

/// Derive an authentic T01 identity for a completed Ruff head measurement.
pub(super) fn identity(targets: &[&str]) -> RunIdentity {
    let ledger_identity = ledger_identity();
    let boundary = boundary_stamp(&ledger_identity);
    let execution = ExecutionGrant {
        owner: "caller".into(),
        policy_revision: boundary.policy_revision.clone(),
        toolchain_revision: boundary.toolchain_revision.clone(),
    };
    let grant = NativeGrant {
        source: PolicySource::Caller,
        execution: Some(execution.clone()),
        invocation: Some(NativeInvocationPermit {
            owner: "caller".into(),
            policy_revision: execution.policy_revision.clone(),
            toolchain_revision: execution.toolchain_revision.clone(),
            permitted_tools: vec![NativeTool::RuffLintFormat],
        }),
        boundary: Some(boundary.clone()),
        cwd: scoped_dir("worktree"),
        tool_root: tool_root(),
        scratch_root: scoped_dir("scratch"),
    };
    let leg = NativeLeg {
        obligation_index: 0,
        tool: NativeTool::RuffLintFormat,
        side: NativeSide::Head,
        policy: policy(),
        requested: targets.iter().map(|s| (*s).to_string()).collect(),
        type_root: None,
    };
    let obs = observation(targets);
    let ledger = ObligationLedger {
        phase: crate::planning::obligations::LedgerPhase::BeforeExecution,
        identity: ledger_identity.clone(),
        changed_set: LedgerChangedSet::Missing,
        obligations: vec![Obligation {
            rule_id: Some("ruff".into()),
            version: Some(1),
            rule_kind: None,
            axis: None,
            source: ObligationSource {
                kind: SourceKind::BaseAuthority,
                locator: "caller".into(),
                revision: None,
                scope_ref: None,
            },
            view: Some(ViewId("worktree".into())),
            candidate: Some(RevisionId(head_oid())),
            scope: crate::planning::obligations::ObligationScope::Targets(
                targets.iter().map(|s| (*s).to_string()).collect(),
            ),
            applicability: Applicability::Applicable,
            class: ObligationClass::Required,
            consumer: Default::default(),
            deadline: crate::planning::obligations::Deadline::BeforeExecution,
            explanation: String::new(),
        }],
        unresolved: Vec::new(),
        contract_facts: Vec::new(),
    };
    let plan = NativePlan {
        binding: PlanBinding {
            candidate: obs.candidate.clone(),
            ledger_identity: ledger_identity.clone(),
            boundary: Some(boundary.clone()),
            grant: grant.clone(),
            policies: vec![leg.policy.clone()],
        },
        admitted: vec![AdmittedLeg {
            leg: leg.clone(),
            bounded_policy: BoundedPolicy {
                timeout: Duration::from_millis(60_000),
                output_cap_bytes: 256 * 1024,
            },
        }],
        gaps: Vec::new(),
        required_incomplete: Vec::new(),
        probe_processes: 1,
        invoke_processes: 2,
        materialize_calls: 1,
    };
    let schedule = SchedulePlan {
        boundary,
        actions: Vec::<ScheduleAction>::new(),
        required_incomplete: Vec::new(),
        plan_gaps: Vec::new(),
    };
    let facts = ResolvedToolFacts {
        executable: Some(executable()),
        executable_digest: Some(digest("ruff-executable-v1")),
        observed_version: Some("0.11.13".into()),
        config_contract_digest: Some(digest("trusted-adapter-config-v1")),
        env_contract_digest: Some(digest("scrubbed-env-v1")),
        runtime_digest: Some(digest("runtime-v1")),
        isolation: Some(RunnerIsolation::HostBounded),
    };
    match derive_identity(RunIdentityRequest {
        plan: &plan,
        ledger: &ledger,
        grant: &grant,
        schedule: Some(&schedule),
        observation: &obs,
        facts: &facts,
        freshness: &FreshnessProof::Boundary(Box::new(schedule.boundary.clone())),
        stage: MeasurementStage::CompletedObservation,
        not_applicable: &[],
    }) {
        IdentityOutcome::Eligible(identity) => identity,
        IdentityOutcome::Ineligible(report) => {
            panic!(
                "fixture must derive eligible T01 identity: {:?}",
                report.reasons
            )
        }
    }
}

pub(super) fn producer() -> ProducerBinding {
    ProducerBinding {
        producer_id: "shadow-native-ruff".into(),
        trust_source: PolicySource::Caller,
        policy_revision: "policy-rev-1".into(),
        policy_digest: digest("trusted-policy-v1"),
        original_run_digest: digest("original-run-v1"),
        original_run_ref: "run:original-1".into(),
    }
}

pub(super) fn publish(
    store: &ScopedStore,
    identity: &RunIdentity,
    producer: &ProducerBinding,
    observation: &NativeObservation,
) -> PublishOutcome {
    let lookup_index = identity.pre_invocation_index();
    crate::planning::run_store::publish(PublishRequest {
        roots: &store.roots,
        identity,
        lookup_index: &lookup_index,
        producer,
        observation,
        limits: store.limits,
    })
}

pub(super) fn lookup(
    store: &ScopedStore,
    identity: &RunIdentity,
    producer: &ProducerBinding,
) -> Option<crate::planning::run_store::StoredRunRecord> {
    crate::planning::run_store::lookup(LookupRequest {
        roots: &store.roots,
        identity,
        producer,
        limits: store.limits,
    })
}

pub(super) fn allowed_outcome(observation: &NativeObservation) -> AllowedOutcome {
    AllowedOutcome::from_observation(observation).expect("allowlisted outcome")
}
