use std::path::PathBuf;
use std::time::Duration;

use sha2::{Digest, Sha256};
use swe_adapter::bounded::BoundedPolicy;
use swe_model::observer::{ReadScope, ReadScopeCompleteness, ReadScopeKind, SnapshotState};

use super::super::*;
use crate::planning::external::RunnerIsolation;
use crate::planning::internal::{BoundCandidate, NativeCoverageState};
use crate::planning::native::{
    AdmittedLeg, ArgvBinding, ConfigBinding, CoverageState, CwdBinding, EnvBinding, NativeGrant,
    NativeInvocationPermit, NativeLeg, NativeObservation, NativeSide, NativeStatus, NativeTool,
    OutputBound, PhaseTimings, PlanBinding, PolicySource, RequestedActual, ToolPolicy,
    ToolSelection, VersionContract,
};
use crate::planning::obligations::{
    Applicability, ContextSource, LedgerChangedSet, LedgerIdentity, Obligation, ObligationClass,
    ObligationLedger, ObligationSource, RepositoryId, RevisionId, ScopeRefId, SourceKind, ViewId,
    WorkId, WorktreeId,
};
use crate::planning::schedule::{
    BoundaryId, BoundaryIdentity, BoundaryKind, BoundaryStamp, ExecutionGrant, ScheduleAction,
    SnapshotIdentity, SnapshotStamp,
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

pub(super) fn base_oid() -> String {
    "a".repeat(40)
}

pub(super) fn head_oid() -> String {
    "b".repeat(40)
}

pub(super) fn tool_root() -> PathBuf {
    std::env::temp_dir().join("aw-swe-run-identity-trusted-tools")
}

pub(super) fn cwd() -> PathBuf {
    std::env::temp_dir().join("aw-swe-run-identity-worktree")
}

pub(super) fn scratch_root() -> PathBuf {
    std::env::temp_dir().join("aw-swe-run-identity-scratch")
}

pub(super) fn executable() -> String {
    tool_root().join("ruff.exe").to_string_lossy().to_string()
}

pub(super) fn snapshot_identity(digest_label: &str) -> SnapshotIdentity {
    SnapshotIdentity {
        generation: 7,
        state: SnapshotState::Available,
        head_ref: Some("HEAD".to_string()),
        head_oid: Some(head_oid()),
        index_oid: Some("c".repeat(40)),
        digest: Some(digest(digest_label)),
        read_scope: Some(ReadScope {
            kind: ReadScopeKind::WholeView,
            paths: Vec::new(),
            completeness: ReadScopeCompleteness::Complete,
        }),
        unavailable_reason: None,
    }
}

pub(super) fn boundary_stamp() -> BoundaryStamp {
    BoundaryStamp {
        id: BoundaryId {
            sequence: 7,
            label: "boundary-7".to_string(),
        },
        kind: BoundaryKind::Trigger,
        new_trigger: false,
        identity: BoundaryIdentity {
            ledger: ledger_identity(),
            batch_key: None,
            batch: None,
            snapshot: Some(snapshot_identity("snapshot-v1")),
        },
        policy_revision: "policy-rev-1".to_string(),
        toolchain_revision: "toolchain-rev-1".to_string(),
        snapshot: Some(SnapshotStamp {
            identity: snapshot_identity("snapshot-v1"),
            batch: None,
        }),
    }
}

pub(super) fn ledger_identity() -> LedgerIdentity {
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

pub(super) fn policy() -> ToolPolicy {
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

pub(super) fn leg() -> NativeLeg {
    NativeLeg {
        obligation_index: 0,
        tool: NativeTool::RuffLintFormat,
        side: NativeSide::Head,
        policy: policy(),
        requested: vec!["src".into()],
        type_root: None,
    }
}

pub(super) struct Fixture {
    pub(super) candidate: BoundCandidate,
    pub(super) ledger: ObligationLedger,
    pub(super) grant: NativeGrant,
    pub(super) leg: NativeLeg,
    pub(super) observation: NativeObservation,
    pub(super) facts: ResolvedToolFacts,
    pub(super) freshness: FreshnessProof,
    pub(super) stage: MeasurementStage,
    pub(super) not_applicable: Vec<(IdentityAxis, AxisReason)>,
    pub(super) extra_admitted: Vec<AdmittedLeg>,
    pub(super) no_admitted: bool,
    pub(super) case: &'static str,
    pub(super) plan_binding_grant_override: Option<NativeGrant>,
    pub(super) plan_binding_policies_override: Option<Vec<ToolPolicy>>,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let candidate = BoundCandidate {
            base: RevisionId(base_oid()),
            head: RevisionId(head_oid()),
            view: ViewId("worktree".into()),
        };
        let identity = ledger_identity();
        let boundary = boundary_stamp();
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
            cwd: cwd(),
            tool_root: tool_root(),
            scratch_root: scratch_root(),
        };
        let selected_leg = leg();
        let observation = NativeObservation {
            obligation_index: 0,
            tool: NativeTool::RuffLintFormat,
            side: NativeSide::Head,
            candidate: candidate.clone(),
            status: NativeStatus::ObservedClean,
            native_coverage: CoverageState::ExecutionDischarged,
            internal_coverage: NativeCoverageState::NotDischarged,
            findings: Vec::new(),
            collected_nodes: Vec::new(),
            requested_actual: RequestedActual {
                requested: selected_leg.requested.clone(),
                accepted: selected_leg.requested.clone(),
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
        let ledger = ObligationLedger {
            phase: crate::planning::obligations::LedgerPhase::BeforeExecution,
            identity: identity.clone(),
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
                scope: crate::planning::obligations::ObligationScope::Targets(vec!["src".into()]),
                applicability: Applicability::Applicable,
                class: ObligationClass::Required,
                consumer: Default::default(),
                deadline: crate::planning::obligations::Deadline::BeforeExecution,
                explanation: String::new(),
            }],
            unresolved: Vec::new(),
            contract_facts: Vec::new(),
        };
        Self {
            candidate,
            ledger,
            grant,
            leg: selected_leg,
            observation,
            facts,
            freshness: FreshnessProof::Boundary(Box::new(boundary)),
            stage: MeasurementStage::CompletedObservation,
            not_applicable: Vec::new(),
            extra_admitted: Vec::new(),
            no_admitted: false,
            case: "baseline",
            plan_binding_grant_override: None,
            plan_binding_policies_override: None,
        }
    }

    pub(super) fn plan(&self, grant: &NativeGrant) -> NativePlan {
        let mut admitted = Vec::new();
        let mut policies = Vec::new();
        if !self.no_admitted {
            admitted.push(AdmittedLeg {
                leg: self.leg.clone(),
                bounded_policy: BoundedPolicy {
                    timeout: Duration::from_millis(self.leg.policy.output_bound.timeout_millis),
                    output_cap_bytes: self.leg.policy.output_bound.max_output_bytes,
                },
            });
            policies.push(self.leg.policy.clone());
            admitted.extend(self.extra_admitted.iter().cloned());
            for extra in &self.extra_admitted {
                policies.push(extra.leg.policy.clone());
            }
        }
        NativePlan {
            binding: PlanBinding {
                candidate: self.candidate.clone(),
                ledger_identity: self.ledger.identity.clone(),
                boundary: grant.boundary.clone(),
                grant: self
                    .plan_binding_grant_override
                    .clone()
                    .unwrap_or_else(|| grant.clone()),
                policies: self
                    .plan_binding_policies_override
                    .clone()
                    .unwrap_or(policies),
            },
            admitted,
            gaps: Vec::new(),
            required_incomplete: Vec::new(),
            probe_processes: 1,
            invoke_processes: 2,
            materialize_calls: 1,
        }
    }

    pub(super) fn schedule(&self, grant: &NativeGrant) -> SchedulePlan {
        SchedulePlan {
            boundary: grant.boundary.clone().unwrap_or_else(boundary_stamp),
            actions: Vec::<ScheduleAction>::new(),
            required_incomplete: Vec::new(),
            plan_gaps: Vec::new(),
        }
    }

    pub(super) fn derive(&self) -> IdentityOutcome {
        let mut grant = self.grant.clone();
        if let Some(boundary) = grant.boundary.as_mut() {
            boundary.identity.ledger = self.ledger.identity.clone();
        }
        let freshness = match &self.freshness {
            FreshnessProof::Boundary(stamp) => {
                let mut stamp = stamp.clone();
                stamp.identity.ledger = self.ledger.identity.clone();
                FreshnessProof::Boundary(stamp)
            }
            other => other.clone(),
        };
        let plan = self.plan(&grant);
        let schedule = self.schedule(&grant);
        derive(RunIdentityRequest {
            plan: &plan,
            ledger: &self.ledger,
            grant: &grant,
            schedule: grant.boundary.as_ref().map(|_| &schedule),
            observation: &self.observation,
            facts: &self.facts,
            freshness: &freshness,
            stage: self.stage,
            not_applicable: &self.not_applicable,
        })
    }

    pub(super) fn identity(&self) -> RunIdentity {
        match self.derive() {
            IdentityOutcome::Eligible(identity) => identity,
            IdentityOutcome::Ineligible(report) => {
                panic!(
                    "expected eligible identity for {}, got {:?}",
                    self.case, report.reasons
                )
            }
        }
    }
}

pub(super) fn has_reason(outcome: &IdentityOutcome, reason: IneligibilityReason) -> bool {
    outcome.reasons().contains(&reason)
}
