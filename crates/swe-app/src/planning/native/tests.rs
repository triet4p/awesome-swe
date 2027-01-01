use std::cell::Cell;
use std::time::{Duration, Instant};

use super::*;
use crate::planning::internal::BoundCandidate;
use crate::planning::native::NativeInvocationPermit;
use crate::planning::obligations::{
    Consumer, ContextSource, Deadline, LedgerChangedSet, LedgerIdentity, LedgerPhase, Obligation,
    ObligationLedger, ObligationScope, ObligationSource, Provenanced, RepositoryId, RevisionId,
    SourceKind, ViewId, WorktreeId,
};
use crate::planning::schedule::{BoundaryId, BoundaryKind, BoundaryStamp, ExecutionGrant};
use swe_adapter::python::{PyrightDiagnostic, PyrightRun, PytestRun, PythonRun};
use swe_adapter::ruff::{RuffDiagnostic, RuffRun, RuffRunStatus};
use swe_adapter::ruff_format::RuffFormatRun;

const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const HEAD: &str = "hhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhhh";
const VIEW: &str = "view-native";

thread_local! {
    static PARSE_DELAY: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

pub(super) fn take_parse_delay() -> Duration {
    PARSE_DELAY.with(|cell| cell.replace(Duration::ZERO))
}

fn set_parse_delay(delay: Duration) {
    PARSE_DELAY.with(|cell| cell.set(delay));
}

fn bound() -> BoundCandidate {
    BoundCandidate {
        base: RevisionId::from(BASE),
        head: RevisionId::from(HEAD),
        view: ViewId::from(VIEW),
    }
}

fn obligation() -> Obligation {
    let candidate = bound();
    Obligation {
        rule_id: Some("PYRIGHT".into()),
        version: Some(1),
        rule_kind: Some("typecheck".into()),
        axis: None,
        source: ObligationSource {
            kind: SourceKind::BaseAuthority,
            locator: "policy/pyright.toml".into(),
            revision: Some(candidate.base.clone()),
            scope_ref: None,
        },
        view: Some(candidate.view.clone()),
        candidate: Some(candidate.head.clone()),
        scope: ObligationScope::Targets(vec!["provider.py".into()]),
        applicability: Applicability::Applicable,
        class: ObligationClass::Required,
        consumer: Consumer {
            gate: Some("aw-swe-gate".into()),
            delegated_to: None,
        },
        deadline: Deadline::BeforeExecution,
        explanation: "typecheck full root".into(),
    }
}

fn ledger(obligations: Vec<Obligation>) -> ObligationLedger {
    let candidate = bound();
    ObligationLedger {
        phase: LedgerPhase::BeforeExecution,
        identity: LedgerIdentity {
            repository: Some(Provenanced {
                value: RepositoryId::from("repo"),
                source: ContextSource::GitMetadata,
            }),
            worktree: Some(Provenanced {
                value: WorktreeId::from("wt"),
                source: ContextSource::GitWorktree,
            }),
            view: Some(Provenanced {
                value: candidate.view.clone(),
                source: ContextSource::Caller,
            }),
            base: Some(Provenanced {
                value: candidate.base.clone(),
                source: ContextSource::GitMetadata,
            }),
            head: Some(Provenanced {
                value: candidate.head.clone(),
                source: ContextSource::GitMetadata,
            }),
            scope_ref: None,
            work_id: None,
            attempt_id: None,
        },
        changed_set: LedgerChangedSet::Missing,
        obligations,
        unresolved: Vec::new(),
        contract_facts: Vec::new(),
    }
}

fn policy(tool: NativeTool, source: PolicySource) -> ToolPolicy {
    ToolPolicy {
        source,
        tool,
        selection: match tool {
            NativeTool::PytestTextCollection => {
                ToolSelection::Interpreter(trusted_root().join("python").join("python.exe"))
            }
            _ => ToolSelection::OrderedPath(vec![trusted_root().join("bin")]),
        },
        version: match tool {
            NativeTool::RuffLintFormat => VersionContract::Exact("0.11.13".into()),
            NativeTool::PyrightTyped => VersionContract::Exact(PYRIGHT_VERSION.into()),
            NativeTool::PytestTextCollection => VersionContract::Exact(PYTEST_VERSION.into()),
        },
        config: ConfigBinding::AdapterIsolated,
        env: EnvBinding::AdapterScrubbed,
        cwd: CwdBinding::SnapshotRoot,
        argv: ArgvBinding::AdapterFixed,
        output_bound: OutputBound {
            timeout_millis: 60_000,
            max_output_bytes: 64 * 1024,
        },
    }
}

fn trusted_root() -> PathBuf {
    std::env::temp_dir().join(format!("aw-swe-native-trusted-{}", std::process::id()))
}

fn candidate_root() -> PathBuf {
    std::env::temp_dir().join(format!("aw-swe-native-candidate-{}", std::process::id()))
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("aw-swe-native-scratch-{}", std::process::id()))
}

fn make_grant(source: PolicySource) -> NativeGrant {
    NativeGrant {
        source,
        execution: Some(ExecutionGrant {
            owner: "caller".into(),
            policy_revision: "policy-1".into(),
            toolchain_revision: "tools-1".into(),
        }),
        invocation: Some(NativeInvocationPermit {
            owner: "caller".into(),
            policy_revision: "policy-1".into(),
            toolchain_revision: "tools-1".into(),
            permitted_tools: vec![
                NativeTool::RuffLintFormat,
                NativeTool::PyrightTyped,
                NativeTool::PytestTextCollection,
            ],
        }),
        boundary: None,
        cwd: candidate_root(),
        tool_root: trusted_root(),
        scratch_root: scratch_root(),
    }
}

fn make_leg(tool: NativeTool) -> NativeLeg {
    NativeLeg {
        obligation_index: 0,
        tool,
        side: NativeSide::Head,
        policy: policy(tool, PolicySource::Caller),
        requested: match tool {
            NativeTool::PyrightTyped => Vec::new(),
            _ => vec!["provider.py".into()],
        },
        type_root: (tool == NativeTool::PyrightTyped).then(|| ".".into()),
    }
}

fn admit_legs(
    ledger: &ObligationLedger,
    grant: &NativeGrant,
    schedule: Option<&SchedulePlan>,
    legs: &[NativeLeg],
    other_incomplete: &[usize],
) -> NativePlan {
    super::admit(NativeAdmissionRequest {
        ledger,
        candidate: bound(),
        grant,
        schedule,
        legs,
        other_incomplete,
    })
}

fn schedule() -> SchedulePlan {
    SchedulePlan {
        boundary: BoundaryStamp {
            id: BoundaryId {
                sequence: 1,
                label: "handoff".into(),
            },
            kind: BoundaryKind::Handoff,
            new_trigger: false,
            identity: crate::planning::schedule::BoundaryIdentity {
                ledger: ledger(Vec::new()).identity,
                batch_key: None,
                batch: None,
                snapshot: None,
            },
            policy_revision: "policy-1".into(),
            toolchain_revision: "tools-1".into(),
            snapshot: None,
        },
        actions: Vec::new(),
        required_incomplete: Vec::new(),
        plan_gaps: Vec::new(),
    }
}

#[test]
fn admit_admits_trusted_policy_without_probe_or_spawn() {
    let ledger = ledger(vec![obligation()]);
    let grant = make_grant(PolicySource::TrustedPolicy);
    let legs = vec![make_leg(NativeTool::PyrightTyped)];
    let plan = admit_legs(&ledger, &grant, None, &legs, &[0]);
    assert_eq!(plan.admitted.len(), 1);
    assert!(plan.gaps.is_empty());
    assert_eq!(plan.required_incomplete, vec![0]);
    assert_eq!(plan.probe_processes, 0);
    assert_eq!(plan.invoke_processes, 0);
    assert_eq!(plan.materialize_calls, 0);
    assert_eq!(plan.admitted[0].bounded_policy.output_cap_bytes, 64 * 1024);
}

#[test]
fn missing_or_head_proposed_permission_is_rejected_before_probe() {
    let ledger = ledger(vec![obligation()]);
    let mut grant = make_grant(PolicySource::Caller);
    grant.execution = None;
    let legs = vec![make_leg(NativeTool::PyrightTyped)];
    let plan = admit_legs(&ledger, &grant, None, &legs, &[]);
    assert!(plan.admitted.is_empty());
    assert_eq!(
        plan.gaps[0].reason,
        AdmissionGapReason::MissingExecutionGrant
    );
    assert_eq!(plan.required_incomplete, vec![0]);

    let h_policy = make_grant(PolicySource::HeadProposal);
    let plan = admit_legs(&ledger, &h_policy, None, &legs, &[]);
    assert!(plan.admitted.is_empty());
    assert_eq!(plan.gaps[0].reason, AdmissionGapReason::UntrustedPolicy);

    let mut h_leg = make_leg(NativeTool::PyrightTyped);
    h_leg.policy.source = PolicySource::HeadProposal;
    let plan = admit_legs(
        &ledger,
        &make_grant(PolicySource::Caller),
        None,
        &[h_leg],
        &[],
    );
    assert_eq!(plan.gaps[0].reason, AdmissionGapReason::UntrustedPolicy);
}

#[test]
fn affirmative_invocation_permit_is_required_and_out_of_range_index_is_a_gap() {
    let ledger = ledger(vec![obligation()]);
    let mut grant = make_grant(PolicySource::Caller);
    grant.invocation = None;
    let legs = vec![make_leg(NativeTool::PyrightTyped)];
    let plan = admit_legs(&ledger, &grant, None, &legs, &[]);
    assert!(plan.admitted.is_empty());
    assert_eq!(
        plan.gaps[0].reason,
        AdmissionGapReason::MissingInvocationPermit
    );

    let mut partial = make_grant(PolicySource::Caller);
    partial.invocation.as_mut().unwrap().permitted_tools = vec![NativeTool::RuffLintFormat];
    let plan = admit_legs(&ledger, &partial, None, &legs, &[]);
    assert!(plan.admitted.is_empty());
    assert_eq!(
        plan.gaps[0].reason,
        AdmissionGapReason::MissingInvocationPermit
    );

    let mut out_of_range = make_leg(NativeTool::PyrightTyped);
    out_of_range.obligation_index = 42;
    let plan = admit_legs(
        &ledger,
        &make_grant(PolicySource::Caller),
        None,
        &[out_of_range],
        &[],
    );
    assert!(plan.admitted.is_empty());
    assert_eq!(
        plan.gaps[0].reason,
        AdmissionGapReason::InvalidObligationIndex
    );
}

#[test]
fn stale_schedule_binding_and_candidate_identity_are_rejected() {
    let ledger = ledger(vec![obligation()]);
    let mut grant = make_grant(PolicySource::Caller);
    let schedule = schedule();
    grant.boundary = Some(schedule.boundary.clone());
    let legs = vec![make_leg(NativeTool::RuffLintFormat)];
    let matched = admit_legs(&ledger, &grant, Some(&schedule), &legs, &[]);
    assert_eq!(matched.admitted.len(), 1);

    grant.execution.as_mut().unwrap().policy_revision = "policy-2".into();
    let stale = admit_legs(&ledger, &grant, Some(&schedule), &legs, &[]);
    assert!(stale.admitted.is_empty());
    assert_eq!(
        stale.gaps[0].reason,
        AdmissionGapReason::StaleExecutionGrant
    );

    let mut other = bound();
    other.head = RevisionId::from("ffffffffffffffffffffffffffffffffffffffff");
    let plan = super::admit(NativeAdmissionRequest {
        ledger: &ledger,
        candidate: other,
        grant: &make_grant(PolicySource::Caller),
        schedule: None,
        legs: &legs,
        other_incomplete: &[],
    });
    assert!(plan.admitted.is_empty());
    assert_eq!(plan.gaps[0].reason, AdmissionGapReason::IdentityMismatch);
}

#[test]
fn tool_root_and_candidate_influenced_config_are_gaps() {
    let ledger = ledger(vec![obligation()]);
    let grant = make_grant(PolicySource::Caller);
    let mut outside = make_leg(NativeTool::RuffLintFormat);
    outside.policy.selection = ToolSelection::OrderedPath(vec![candidate_root().join("bin")]);
    let plan = admit_legs(&ledger, &grant, None, &[outside], &[]);
    assert_eq!(plan.gaps[0].reason, AdmissionGapReason::UntrustedToolRoot);

    let mut config = make_leg(NativeTool::PyrightTyped);
    config.policy.config = ConfigBinding::CandidateConfig;
    let plan = admit_legs(&ledger, &grant, None, &[config], &[]);
    assert_eq!(
        plan.gaps[0].reason,
        AdmissionGapReason::CandidateInfluencedConfig
    );

    let mut argv = make_leg(NativeTool::PyrightTyped);
    argv.policy.argv = ArgvBinding::CandidateSupplied;
    let plan = admit_legs(&ledger, &grant, None, &[argv], &[]);
    assert_eq!(plan.gaps[0].reason, AdmissionGapReason::UnsupportedArgv);

    let mut version = make_leg(NativeTool::PyrightTyped);
    version.policy.version = VersionContract::Minimum(PYRIGHT_VERSION.into());
    let plan = admit_legs(&ledger, &grant, None, &[version], &[]);
    assert_eq!(
        plan.gaps[0].reason,
        AdmissionGapReason::VersionContractUnsupported
    );

    let mut mismatched_tool = make_leg(NativeTool::PyrightTyped);
    mismatched_tool.policy.tool = NativeTool::RuffLintFormat;
    let plan = admit_legs(&ledger, &grant, None, &[mismatched_tool], &[]);
    assert_eq!(plan.gaps[0].reason, AdmissionGapReason::UnsupportedToolKind);

    // `.py` is not executed or imported: the safe adapter reports it as an
    // unsupported gap during collection mapping, never as coverage.
    let mut py_targets = make_leg(NativeTool::PytestTextCollection);
    py_targets.requested = vec!["docs/doctest.txt".into(), "provider.py".into()];
    let plan = admit_legs(&ledger, &grant, None, &[py_targets], &[]);
    assert_eq!(plan.admitted.len(), 1);

    let mut traversal = make_leg(NativeTool::RuffLintFormat);
    traversal.requested = vec!["../outside.py".into()];
    let plan = admit_legs(&ledger, &grant, None, &[traversal], &[]);
    assert_eq!(plan.gaps[0].reason, AdmissionGapReason::InvalidTargets);
}

#[test]
fn run_revalidates_plan_binding_before_any_probe_or_materialize() {
    let ledger = ledger(vec![obligation()]);
    let grant = make_grant(PolicySource::Caller);
    let legs = vec![make_leg(NativeTool::PyrightTyped)];
    let plan = admit_legs(&ledger, &grant, None, &legs, &[]);
    let mut changed = grant.clone();
    changed.execution.as_mut().unwrap().toolchain_revision = "tools-2".into();
    let result = super::run(NativeRunRequest {
        plan: &plan,
        ledger: &ledger,
        grant: &changed,
        schedule: None,
    });
    assert_eq!(result.total_probe_processes, 0);
    assert_eq!(result.total_invoke_processes, 0);
    assert_eq!(result.total_materialize_calls, 0);
    assert_eq!(
        result.observations[0].failure.as_ref().unwrap().phase,
        FailurePhase::Admission
    );
    assert_eq!(result.observations[0].status, NativeStatus::Unsupported);
}

#[test]
fn classify_failure_separates_start_timeout_parse_and_coverage() {
    assert_eq!(
        classify_failure(RuffRunStatus::MissingTool, "no tool"),
        FailurePhase::Probe
    );
    assert_eq!(
        classify_failure(RuffRunStatus::VersionMismatch, "wrong version"),
        FailurePhase::VersionMismatch
    );
    assert_eq!(
        classify_failure(RuffRunStatus::Failed, "Ruff check timed out; killed"),
        FailurePhase::Timeout
    );
    assert_eq!(
        classify_failure(RuffRunStatus::Failed, "could not start Ruff check"),
        FailurePhase::Start
    );
    assert_eq!(
        classify_failure(
            RuffRunStatus::Failed,
            "Ruff exit 1 with invalid JSON payload"
        ),
        FailurePhase::Parse
    );
    assert_eq!(
        classify_failure(RuffRunStatus::Failed, "Ruff exit 2 unexpected"),
        FailurePhase::Coverage
    );
    assert_eq!(
        classify_failure(
            RuffRunStatus::Failed,
            "Ruff exceeded the caller output bound"
        ),
        FailurePhase::OutputBound
    );
}

#[test]
fn fake_ruff_result_keeps_requested_and_actual_separate() {
    let leg = make_leg(NativeTool::RuffLintFormat);
    let run = PythonRun {
        lint: RuffRun {
            status: RuffRunStatus::Completed,
            version: Some("0.11.13".into()),
            native_exit: Some(1),
            targets: vec!["provider.py".into()],
            diagnostics: vec![RuffDiagnostic {
                code: Some("F401".into()),
                path: "provider.py".into(),
                line: 3,
                column: 8,
                message: "`os` imported but unused".into(),
            }],
            reason: None,
        },
        format: RuffFormatRun {
            status: RuffRunStatus::Completed,
            version: Some("0.11.13".into()),
            native_exit: Some(0),
            targets: vec!["provider.py".into()],
            reformatted: Vec::new(),
            reason: None,
        },
    };
    let observation = map_ruff_result(&leg, &bound(), &run, PhaseTimings::default(), 42);
    assert_eq!(observation.status, NativeStatus::ObservedFinding);
    assert!(observation.native_coverage.discharges_execution());
    assert_eq!(observation.findings.len(), 1);
    assert_eq!(observation.findings[0].rule_id.as_deref(), Some("F401"));
    assert_eq!(observation.requested_actual.requested, vec!["provider.py"]);
    assert_eq!(observation.requested_actual.accepted, vec!["provider.py"]);
    assert_eq!(observation.requested_actual.actual, vec!["provider.py"]);
    assert_eq!(observation.phases.invoke_micros, 42);
    assert!(observation.phases.parse_micros > 0);

    let short = PythonRun {
        lint: RuffRun {
            targets: vec!["other.py".into()],
            ..run.lint.clone()
        },
        format: run.format,
    };
    let observation = map_ruff_result(&leg, &bound(), &short, PhaseTimings::default(), 1);
    assert_eq!(observation.status, NativeStatus::Incomplete);
    assert_eq!(observation.failure.unwrap().phase, FailurePhase::Coverage);
}

#[test]
fn fake_pyright_result_reports_unchanged_consumer_and_coverage() {
    let leg = make_leg(NativeTool::PyrightTyped);
    let run = PyrightRun {
        status: RuffRunStatus::Completed,
        version: Some(PYRIGHT_VERSION.into()),
        native_exit: Some(1),
        targets: vec![".".into()],
        files_analyzed: Some(2),
        diagnostics: vec![PyrightDiagnostic {
            code: Some("reportAssignmentType".into()),
            severity: "error".into(),
            path: "consumer.py".into(),
            line: 2,
            column: 1,
            message: "type is str, expected int".into(),
        }],
        reason: None,
    };
    let observation = map_pyright_result(&leg, &bound(), &run, PhaseTimings::default(), 7);
    assert_eq!(observation.status, NativeStatus::ObservedFinding);
    assert!(observation.native_coverage.discharges_execution());
    assert_eq!(observation.findings[0].path, "consumer.py");
    assert_eq!(observation.requested_actual.requested, vec!["."]);
    assert_eq!(observation.requested_actual.accepted, vec!["."]);
    assert_eq!(observation.requested_actual.actual, vec!["consumer.py"]);
    assert_eq!(observation.files_analyzed, Some(2));

    let no_files = PyrightRun {
        files_analyzed: Some(0),
        ..run
    };
    let observation = map_pyright_result(&leg, &bound(), &no_files, PhaseTimings::default(), 1);
    assert_eq!(observation.failure.unwrap().phase, FailurePhase::Coverage);
}

#[test]
fn fake_collection_never_discharges_execution() {
    let mut leg = make_leg(NativeTool::PytestTextCollection);
    leg.requested = vec!["docs/doctest.txt".into(), "provider.py".into()];
    let run = PytestRun {
        status: RuffRunStatus::Completed,
        version: Some(PYTEST_VERSION.into()),
        native_exit: Some(0),
        targets: vec!["docs/doctest.txt".into(), "provider.py".into()],
        collectible: vec!["docs/doctest.txt".into()],
        unsupported: vec!["provider.py".into()],
        node_ids: vec!["docs/doctest.txt::docs.doctest.txt".into()],
        reason: None,
    };
    let observation = map_collection_result(&leg, &bound(), &run, PhaseTimings::default(), 3);
    assert_eq!(observation.status, NativeStatus::Incomplete);
    assert_eq!(observation.native_coverage, CoverageState::CollectionOnly);
    assert!(!observation.native_coverage.discharges_execution());
    assert_eq!(
        observation.requested_actual.accepted,
        vec!["docs/doctest.txt"]
    );
    assert_eq!(
        observation.requested_actual.actual,
        vec!["docs/doctest.txt"]
    );
    assert_eq!(
        observation.requested_actual.unsupported,
        vec!["provider.py"]
    );
    assert_eq!(observation.collected_nodes.len(), 1);
    assert_eq!(observation.failure.unwrap().phase, FailurePhase::Coverage);
}

#[test]
fn fake_ruff_preserves_lint_findings_when_format_fails() {
    let leg = make_leg(NativeTool::RuffLintFormat);
    let run = PythonRun {
        lint: RuffRun {
            status: RuffRunStatus::Completed,
            version: Some("0.11.13".into()),
            native_exit: Some(1),
            targets: vec!["provider.py".into()],
            diagnostics: vec![RuffDiagnostic {
                code: Some("F401".into()),
                path: "provider.py".into(),
                line: 3,
                column: 8,
                message: "`os` imported but unused".into(),
            }],
            reason: None,
        },
        format: RuffFormatRun {
            status: RuffRunStatus::Failed,
            version: Some("0.11.13".into()),
            native_exit: None,
            targets: vec!["provider.py".into()],
            reformatted: Vec::new(),
            reason: Some("Ruff format check exceeded the caller output bound of 16 bytes".into()),
        },
    };
    let observation = map_ruff_result(&leg, &bound(), &run, PhaseTimings::default(), 5);
    assert_eq!(observation.status, NativeStatus::Incomplete);
    assert_eq!(
        observation.failure.unwrap().phase,
        FailurePhase::OutputBound
    );
    assert_eq!(observation.findings.len(), 1);
    assert_eq!(observation.findings[0].rule_id.as_deref(), Some("F401"));
    assert!(!observation.native_coverage.discharges_execution());
}

#[test]
fn invoke_micros_excludes_separately_timed_parse() {
    let entries: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    let policy = swe_adapter::bounded::BoundedPolicy {
        timeout: Duration::from_secs(30),
        output_cap_bytes: 64 * 1024,
    };
    let probed = swe_adapter::python::bounded::probe_ruff(
        &entries,
        swe_adapter::ruff::RUFF_VERSION,
        &policy,
    )
    .expect("real Ruff on host");
    let root = candidate_root().join("timing");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("provider.py"), "value = 1\n").unwrap();
    let admitted = AdmittedLeg {
        leg: make_leg(NativeTool::RuffLintFormat),
        bounded_policy: policy,
    };
    let candidate = bound();
    let base = base_observation_from(&admitted.leg, &candidate, PhaseTimings::default());
    let grant = make_grant(PolicySource::Caller);
    let delay = Duration::from_millis(80);
    set_parse_delay(delay);
    let started = Instant::now();
    let observation = invoke_and_parse(
        &admitted,
        &candidate,
        &base,
        &root,
        &grant,
        BoundProbe {
            executable: probed.executable.display().to_string(),
            version: probed.version,
        },
    );
    let total = started.elapsed().as_micros() as u64;
    assert!(
        observation.phases.parse_micros >= 80_000,
        "{:?}",
        observation.phases
    );
    assert!(
        observation.phases.invoke_micros + 80_000 <= total,
        "invoke_micros must exclude parse and mapping: {:?} total={total}",
        observation.phases
    );
    let _ = std::fs::remove_dir_all(&root);
}
