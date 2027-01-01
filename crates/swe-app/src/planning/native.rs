//! Admit and measure native tools under caller/trusted policy.
//!
//! [`admit`] is pure and runs BEFORE any probe, materialization, or spawn.
//! [`run`] revalidates the admitted plan binding and affirmative native
//! invocation permit before every probe/spawn. Tool root, executable selection,
//! identity/version contract, config, env, cwd, argv, and output bounds all
//! come from caller or trusted policy, never from H. Ordered-PATH resolution
//! keeps the first-tool rule: a mismatching first candidate is never skipped
//! for a second executable to turn a run green. Probe, materialize, invoke,
//! and parse are measured as separate phases.

mod mapping;
mod policy;
mod types;

pub use mapping::{classify_failure, map_collection_result, map_pyright_result, map_ruff_result};
pub use types::*;

use std::path::{Path, PathBuf};
use std::time::Instant;

use swe_adapter::python::bounded;
pub use swe_adapter::python::{PYRIGHT_VERSION, PYTEST_VERSION};
use swe_adapter::ruff::{self, RuffRunStatus};

use super::internal::{BoundCandidate, check_ledger_identity, check_obligation_identity};
use super::obligations::{Applicability, ObligationClass, ObligationLedger};
use super::schedule::SchedulePlan;
use crate::tree_materialize::{
    MaterializeStats, count_regular_files, materialize_tree_at_oid_counted,
};

use mapping::{admission_failure_observation, base_observation_from, required_incomplete_of};
use policy::validate_policy;

/// Pure admission decision. No filesystem mutation, probe, or spawn occurs.
pub fn admit(request: NativeAdmissionRequest<'_>) -> NativePlan {
    let binding_issue = validate_binding(
        request.ledger,
        &request.candidate,
        request.grant,
        request.schedule,
    );
    let mut admitted = Vec::new();
    let mut gaps = Vec::new();
    let mut policies = Vec::new();

    for leg in request.legs {
        let mut issue = binding_issue.clone();
        if issue.is_none() {
            issue = validate_obligation(request.ledger, &request.candidate, leg.obligation_index);
        }
        if issue.is_none() {
            issue = validate_invocation(request.grant, leg.tool);
        }
        if let Some((reason, detail)) = issue {
            gaps.push(AdmissionGap {
                obligation_index: leg.obligation_index,
                tool: Some(leg.tool),
                reason,
                detail,
            });
            continue;
        }
        match validate_policy(&leg.policy, request.grant, leg) {
            Ok(bounded_policy) => {
                policies.push(leg.policy.clone());
                admitted.push(AdmittedLeg {
                    leg: leg.clone(),
                    bounded_policy,
                });
            }
            Err((reason, detail)) => gaps.push(AdmissionGap {
                obligation_index: leg.obligation_index,
                tool: Some(leg.tool),
                reason,
                detail,
            }),
        }
    }

    let binding = PlanBinding {
        candidate: request.candidate.clone(),
        ledger_identity: request.ledger.identity.clone(),
        boundary: request.grant.boundary.clone(),
        grant: request.grant.clone(),
        policies,
    };
    let required_incomplete = merge_incomplete(
        request.ledger,
        &[
            request.other_incomplete.to_vec(),
            required_incomplete_of(request.ledger, &gaps),
        ]
        .concat(),
    );

    NativePlan {
        binding,
        admitted,
        gaps,
        required_incomplete,
        probe_processes: 0,
        invoke_processes: 0,
        materialize_calls: 0,
    }
}

/// Revalidate the admitted plan binding and every admitted leg against the
/// current ledger, grant, and schedule before any probe, materialize, or spawn.
pub(crate) fn revalidation_issue(
    request: &NativeRunRequest<'_>,
) -> Option<(AdmissionGapReason, String)> {
    let plan = request.plan;
    let expected_policies: Vec<ToolPolicy> = plan
        .admitted
        .iter()
        .map(|admitted| admitted.leg.policy.clone())
        .collect();
    let expected_binding = PlanBinding {
        candidate: plan.binding.candidate.clone(),
        ledger_identity: request.ledger.identity.clone(),
        boundary: request.grant.boundary.clone(),
        grant: request.grant.clone(),
        policies: expected_policies,
    };
    if plan.binding != expected_binding {
        return Some((
            AdmissionGapReason::StaleExecutionGrant,
            "plan binding or grant changed before execution".to_string(),
        ));
    }
    validate_binding(
        request.ledger,
        &plan.binding.candidate,
        request.grant,
        request.schedule,
    )
    .or_else(|| {
        for admitted in &plan.admitted {
            let leg = &admitted.leg;
            if let Some(issue) = validate_obligation(
                request.ledger,
                &plan.binding.candidate,
                leg.obligation_index,
            ) {
                return Some(issue);
            }
            if let Some(issue) = validate_invocation(request.grant, leg.tool) {
                return Some(issue);
            }
            if let Err(issue) = validate_policy(&leg.policy, request.grant, leg) {
                return Some(issue);
            }
        }
        None
    })
}

pub fn run(request: NativeRunRequest<'_>) -> NativeResult {
    let plan = request.plan;
    let expected_policies: Vec<ToolPolicy> = plan
        .admitted
        .iter()
        .map(|admitted| admitted.leg.policy.clone())
        .collect();
    let expected_binding = PlanBinding {
        candidate: plan.binding.candidate.clone(),
        ledger_identity: request.ledger.identity.clone(),
        boundary: request.grant.boundary.clone(),
        grant: request.grant.clone(),
        policies: expected_policies,
    };

    if let Some((reason, detail)) = revalidation_issue(&request) {
        let observations = plan
            .admitted
            .iter()
            .map(|admitted| {
                admission_failure_observation(admitted, &plan.binding.candidate, &detail)
            })
            .collect();
        let gaps: Vec<AdmissionGap> = plan
            .admitted
            .iter()
            .map(|admitted| AdmissionGap {
                obligation_index: admitted.leg.obligation_index,
                tool: Some(admitted.leg.tool),
                reason,
                detail: detail.clone(),
            })
            .collect();
        let indices: Vec<usize> = gaps.iter().map(|gap| gap.obligation_index).collect();
        return NativeResult {
            binding: expected_binding,
            observations,
            gaps,
            required_incomplete: merge_incomplete(
                request.ledger,
                &[plan.required_incomplete.clone(), indices].concat(),
            ),
            total_probe_processes: 0,
            total_invoke_processes: 0,
            total_materialize_calls: 0,
            total_materialize_processes: 0,
        };
    }

    let mut observations = Vec::with_capacity(plan.admitted.len());
    let mut total_probe_processes = 0;
    let mut total_invoke_processes = 0;
    let mut total_materialize_calls = 0;
    let mut total_materialize_processes = 0;
    let mut materialized = Vec::new();

    for admitted in &plan.admitted {
        // Probe BEFORE materialization: missing tools or version/config
        // mismatches must never write a snapshot tree.
        let (base_observation, probed) =
            probe_leg(admitted, &plan.binding.candidate, request.grant);
        total_probe_processes += base_observation.phases.probe_processes;
        let Some(probed) = probed else {
            observations.push(base_observation);
            continue;
        };
        let mut observation = base_observation;
        let oid = match admitted.leg.side {
            NativeSide::Base => plan.binding.candidate.base.0.clone(),
            NativeSide::Head => plan.binding.candidate.head.0.clone(),
        };
        let snapshot_root = request.grant.scratch_root.join(admitted.leg.side.as_str());
        total_materialize_calls += 1;
        let materialize_start = Instant::now();
        let stats =
            match prepare_snapshot(&request.grant.cwd, &oid, &snapshot_root, &mut materialized) {
                Ok(stats) => stats,
                Err((phase, detail)) => {
                    observation.phases.materialize_micros =
                        materialize_start.elapsed().as_micros() as u64;
                    observation.failure = Some(FailureRecord {
                        phase,
                        reason: detail,
                    });
                    observations.push(observation);
                    continue;
                }
            };
        observation.phases.materialize_micros = materialize_start.elapsed().as_micros() as u64;
        observation.phases.materialize_processes = stats.git_processes;
        observation.phases.materialized_files = stats.files;
        total_materialize_processes += stats.git_processes;
        let measured = invoke_and_parse(
            admitted,
            &plan.binding.candidate,
            &observation,
            &snapshot_root,
            request.grant,
            probed,
        );
        total_invoke_processes += measured.phases.invoke_processes;
        observations.push(measured);
    }

    let failed: Vec<usize> = observations
        .iter()
        .filter(|observation| {
            observation.status != NativeStatus::ObservedClean
                && observation.status != NativeStatus::ObservedFinding
        })
        .map(|observation| observation.obligation_index)
        .collect();
    NativeResult {
        binding: expected_binding,
        observations,
        gaps: plan.gaps.clone(),
        required_incomplete: merge_incomplete(
            request.ledger,
            &[plan.required_incomplete.clone(), failed].concat(),
        ),
        total_probe_processes,
        total_invoke_processes,
        total_materialize_calls,
        total_materialize_processes,
    }
}

impl NativeSide {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Head => "head",
        }
    }
}

#[cfg(test)]
mod tests;

fn merge_incomplete(ledger: &ObligationLedger, indices: &[usize]) -> Vec<usize> {
    let mut out: Vec<usize> = indices
        .iter()
        .copied()
        .filter(|index| {
            ledger.obligations.get(*index).is_some_and(|obligation| {
                obligation.class == ObligationClass::Required
                    && obligation.applicability != Applicability::NotApplicable
            })
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn validate_binding(
    ledger: &ObligationLedger,
    candidate: &BoundCandidate,
    grant: &NativeGrant,
    schedule: Option<&SchedulePlan>,
) -> Option<(AdmissionGapReason, String)> {
    if !grant.source.is_trusted() {
        return Some((
            AdmissionGapReason::UntrustedPolicy,
            "native grant source is not caller/trusted policy".into(),
        ));
    }
    if !grant.cwd.is_absolute()
        || !grant.tool_root.is_absolute()
        || !grant.scratch_root.is_absolute()
    {
        return Some((
            AdmissionGapReason::UntrustedToolRoot,
            "cwd, tool_root, and scratch_root must be absolute caller paths".into(),
        ));
    }
    if grant.scratch_root.starts_with(&grant.cwd) || grant.tool_root.starts_with(&grant.cwd) {
        return Some((
            AdmissionGapReason::UntrustedToolRoot,
            "tool and scratch roots must not live inside the candidate worktree".into(),
        ));
    }
    if let Err(detail) = check_ledger_identity(&ledger.identity, candidate) {
        return Some((AdmissionGapReason::IdentityMismatch, detail));
    }
    let Some(execution) = grant.execution.as_ref() else {
        return Some((
            AdmissionGapReason::MissingExecutionGrant,
            "no caller execution grant for native work".into(),
        ));
    };
    let Some(permit) = grant.invocation.as_ref() else {
        return Some((
            AdmissionGapReason::MissingInvocationPermit,
            "no affirmative caller/trusted permit to invoke native tools".into(),
        ));
    };
    if permit.policy_revision != execution.policy_revision
        || permit.toolchain_revision != execution.toolchain_revision
    {
        return Some((
            AdmissionGapReason::StaleExecutionGrant,
            "native invocation permit revisions differ from the execution grant".into(),
        ));
    }
    if let Some(schedule) = schedule {
        if grant.boundary.as_ref() != Some(&schedule.boundary) {
            return Some((
                AdmissionGapReason::StaleExecutionGrant,
                "grant boundary differs from the admitted schedule boundary".into(),
            ));
        }
        if schedule.boundary.identity.ledger != ledger.identity {
            return Some((
                AdmissionGapReason::IdentityMismatch,
                "schedule boundary ledger identity differs from the ledger".into(),
            ));
        }
        if execution.policy_revision != schedule.boundary.policy_revision
            || execution.toolchain_revision != schedule.boundary.toolchain_revision
        {
            return Some((
                AdmissionGapReason::StaleExecutionGrant,
                "execution grant revisions differ from the schedule boundary".into(),
            ));
        }
    }
    if let Some(boundary) = &grant.boundary
        && (execution.policy_revision != boundary.policy_revision
            || execution.toolchain_revision != boundary.toolchain_revision)
    {
        return Some((
            AdmissionGapReason::StaleExecutionGrant,
            "execution grant revisions differ from its bound boundary".into(),
        ));
    }
    None
}

fn validate_invocation(
    grant: &NativeGrant,
    tool: NativeTool,
) -> Option<(AdmissionGapReason, String)> {
    let permit = grant.invocation.as_ref()?;
    if !permit.permitted_tools.contains(&tool) {
        return Some((
            AdmissionGapReason::MissingInvocationPermit,
            format!("native invocation permit does not name {tool:?}"),
        ));
    }
    None
}

fn validate_obligation(
    ledger: &ObligationLedger,
    candidate: &BoundCandidate,
    index: usize,
) -> Option<(AdmissionGapReason, String)> {
    let Some(obligation) = ledger.obligations.get(index) else {
        return Some((
            AdmissionGapReason::InvalidObligationIndex,
            format!("obligation index {index} is out of range for this ledger"),
        ));
    };
    if obligation.class != ObligationClass::Required
        || obligation.applicability == Applicability::NotApplicable
    {
        return Some((
            AdmissionGapReason::ObligationNotRequired,
            format!("obligation {index} is not required and applicable"),
        ));
    }
    match check_obligation_identity(obligation, candidate) {
        Ok(()) => None,
        Err(detail) => Some((AdmissionGapReason::IdentityMismatch, detail)),
    }
}

fn prepare_snapshot(
    cwd: &Path,
    oid: &str,
    dest_root: &Path,
    materialized: &mut Vec<(String, PathBuf)>,
) -> Result<MaterializeStats, (FailurePhase, String)> {
    if !materialized
        .iter()
        .any(|(seen, path)| seen == oid && path == dest_root)
    {
        if let Err(err) = std::fs::remove_dir_all(dest_root)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err((
                FailurePhase::Materialize,
                format!("cannot clear {}: {err}", dest_root.display()),
            ));
        }
        let stats = materialize_tree_at_oid_counted(cwd, oid, dest_root)
            .map_err(|err| (FailurePhase::Materialize, err))?;
        materialized.push((oid.to_string(), dest_root.to_path_buf()));
        Ok(stats)
    } else {
        let files =
            count_regular_files(dest_root).map_err(|err| (FailurePhase::Materialize, err))?;
        Ok(MaterializeStats {
            files,
            git_processes: 0,
        })
    }
}

struct BoundProbe {
    executable: String,
    version: String,
}

fn probe_leg(
    admitted: &AdmittedLeg,
    candidate: &BoundCandidate,
    grant: &NativeGrant,
) -> (NativeObservation, Option<BoundProbe>) {
    let mut phases = PhaseTimings::default();
    let mut observation = base_observation_from(&admitted.leg, candidate, phases.clone());
    let expected = admitted.leg.policy.version.expected().to_string();
    let exact = matches!(admitted.leg.policy.version, VersionContract::Exact(_));
    let probe_start = Instant::now();
    let probe_result = match admitted.leg.tool {
        NativeTool::RuffLintFormat => bounded::probe_ruff(
            match &admitted.leg.policy.selection {
                ToolSelection::OrderedPath(entries) => entries,
                _ => {
                    return failed_start(
                        observation,
                        "Ruff requires ordered PATH selection",
                        probe_start,
                    );
                }
            },
            &expected,
            &admitted.bounded_policy,
        )
        .map(|probed| BoundProbe {
            executable: probed.executable.display().to_string(),
            version: probed.version,
        }),
        NativeTool::PyrightTyped => bounded::probe_pyright(
            match &admitted.leg.policy.selection {
                ToolSelection::OrderedPath(entries) => entries,
                _ => {
                    return failed_start(
                        observation,
                        "Pyright requires ordered PATH selection",
                        probe_start,
                    );
                }
            },
            &expected,
            &admitted.bounded_policy,
        )
        .map(|probed| BoundProbe {
            executable: probed.executable.display().to_string(),
            version: probed.version,
        }),
        NativeTool::PytestTextCollection => {
            let interpreter = match &admitted.leg.policy.selection {
                ToolSelection::Interpreter(path) => path,
                _ => {
                    return failed_start(
                        observation,
                        "collection requires an absolute interpreter",
                        probe_start,
                    );
                }
            };
            bounded::probe_collection(
                interpreter,
                &grant.scratch_root.join("pytest-staging"),
                &expected,
                &admitted.bounded_policy,
            )
            .map(|version| BoundProbe {
                executable: interpreter.display().to_string(),
                version,
            })
        }
    };
    phases.probe_micros = probe_start.elapsed().as_micros() as u64;
    phases.probe_processes = 1;
    observation.phases = phases;

    let probed = match probe_result {
        Ok(probed) => probed,
        Err(failure) => {
            observation.tool_executable =
                Some(executable_from_selection(&admitted.leg.policy.selection).unwrap_or_default());
            observation.observed_version = failure.observed_version.clone();
            observation.failure = Some(FailureRecord {
                phase: if failure.status == RuffRunStatus::VersionMismatch {
                    FailurePhase::VersionMismatch
                } else if failure.reason.contains("timed out") {
                    FailurePhase::Timeout
                } else if failure.reason.contains("output bound")
                    || failure.reason.contains("truncated")
                {
                    FailurePhase::OutputBound
                } else if failure.reason.contains("could not start")
                    || failure.reason.contains("cannot be started")
                {
                    FailurePhase::Start
                } else {
                    FailurePhase::Probe
                },
                reason: failure.reason,
            });
            return (observation, None);
        }
    };
    observation.tool_executable = Some(probed.executable.clone());
    observation.observed_version = Some(probed.version.clone());
    if exact && probed.version != expected {
        observation.failure = Some(FailureRecord {
            phase: FailurePhase::VersionMismatch,
            reason: format!(
                "observed version {} does not satisfy exact contract {expected}",
                probed.version
            ),
        });
        return (observation, None);
    }
    if !exact && !ruff::version_at_least(&probed.version, &expected) {
        observation.failure = Some(FailureRecord {
            phase: FailurePhase::VersionMismatch,
            reason: format!(
                "observed version {} is below minimum contract {expected}",
                probed.version
            ),
        });
        return (observation, None);
    }
    (observation, Some(probed))
}

fn failed_start(
    mut observation: NativeObservation,
    reason: &str,
    started: Instant,
) -> (NativeObservation, Option<BoundProbe>) {
    observation.phases.probe_micros = started.elapsed().as_micros() as u64;
    observation.failure = Some(FailureRecord {
        phase: FailurePhase::ConfigMismatch,
        reason: reason.to_string(),
    });
    (observation, None)
}

fn executable_from_selection(selection: &ToolSelection) -> Option<String> {
    match selection {
        ToolSelection::OrderedPath(entries) => {
            entries.first().map(|path| path.display().to_string())
        }
        ToolSelection::Interpreter(path) => Some(path.display().to_string()),
    }
}

/// Time only decoding/mapping, never the preceding invoke.
fn timed_parse<T>(parse: impl FnOnce() -> T) -> (T, u64) {
    let parse_start = Instant::now();
    #[cfg(test)]
    {
        let delay = tests::take_parse_delay();
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    let value = parse();
    (value, parse_start.elapsed().as_micros() as u64)
}

fn invoke_and_parse(
    admitted: &AdmittedLeg,
    candidate: &BoundCandidate,
    base: &NativeObservation,
    snapshot_root: &Path,
    grant: &NativeGrant,
    probed: BoundProbe,
) -> NativeObservation {
    let mut phases = base.phases.clone();
    let targets: Vec<PathBuf> = admitted.leg.requested.iter().map(PathBuf::from).collect();
    let invoke_start = Instant::now();
    let (invoke_processes, invoke_micros, parse_micros, mut observation) = match admitted.leg.tool {
        NativeTool::RuffLintFormat => {
            let probed = bounded::ProbedRuff {
                executable: PathBuf::from(&probed.executable),
                version: probed.version.clone(),
            };
            match bounded::execute_ruff_probed_raw(
                &probed,
                snapshot_root,
                &targets,
                &admitted.bounded_policy,
            ) {
                Ok(raw) => {
                    let invoked = invoke_start.elapsed().as_micros() as u64;
                    let (run, parsed) = timed_parse(|| {
                        bounded::parse_ruff_probed(&probed, &raw, &admitted.bounded_policy)
                    });
                    let mut mapped = map_ruff_result(
                        &admitted.leg,
                        candidate,
                        &run,
                        PhaseTimings {
                            parse_micros: parsed,
                            ..phases.clone()
                        },
                        invoked,
                    );
                    mapped.phases.parse_micros = mapped.phases.parse_micros.max(parsed);
                    (2, invoked, parsed, mapped)
                }
                Err(run) => {
                    let invoked = invoke_start.elapsed().as_micros() as u64;
                    (
                        0,
                        invoked,
                        0,
                        map_ruff_result(&admitted.leg, candidate, &run, phases.clone(), invoked),
                    )
                }
            }
        }
        NativeTool::PyrightTyped => {
            let probed = bounded::ProbedPyright {
                executable: PathBuf::from(&probed.executable),
                version: probed.version.clone(),
            };
            let root = admitted.leg.type_root.as_deref().unwrap_or_default();
            match bounded::execute_typed_probed_raw(
                &probed,
                snapshot_root,
                Path::new(root),
                &grant.scratch_root.join("pyright-config"),
                &admitted.bounded_policy,
            ) {
                Ok(raw) => {
                    let invoked = invoke_start.elapsed().as_micros() as u64;
                    let (run, parsed) = timed_parse(|| bounded::parse_typed_probed(&probed, &raw));
                    let mut mapped = map_pyright_result(
                        &admitted.leg,
                        candidate,
                        &run,
                        PhaseTimings {
                            parse_micros: parsed,
                            ..phases.clone()
                        },
                        invoked,
                    );
                    mapped.phases.parse_micros = mapped.phases.parse_micros.max(parsed);
                    (1, invoked, parsed, mapped)
                }
                Err(run) => {
                    let invoked = invoke_start.elapsed().as_micros() as u64;
                    (
                        0,
                        invoked,
                        0,
                        map_pyright_result(&admitted.leg, candidate, &run, phases.clone(), invoked),
                    )
                }
            }
        }
        NativeTool::PytestTextCollection => {
            let interpreter = match &admitted.leg.policy.selection {
                ToolSelection::Interpreter(path) => path.clone(),
                _ => PathBuf::from(&probed.executable),
            };
            match bounded::execute_collection_probed_raw(
                &interpreter,
                &probed.version,
                snapshot_root,
                &targets,
                &grant.scratch_root.join("pytest-staging"),
                &admitted.bounded_policy,
            ) {
                Ok(raw) => {
                    let invoked = invoke_start.elapsed().as_micros() as u64;
                    let (run, parsed) = timed_parse(|| bounded::parse_collection_probed(&raw));
                    let mut mapped = map_collection_result(
                        &admitted.leg,
                        candidate,
                        &run,
                        PhaseTimings {
                            parse_micros: parsed,
                            ..phases.clone()
                        },
                        invoked,
                    );
                    mapped.phases.parse_micros = mapped.phases.parse_micros.max(parsed);
                    (1, invoked, parsed, mapped)
                }
                Err(run) => {
                    let invoked = invoke_start.elapsed().as_micros() as u64;
                    (
                        0,
                        invoked,
                        0,
                        map_collection_result(
                            &admitted.leg,
                            candidate,
                            &run,
                            phases.clone(),
                            invoked,
                        ),
                    )
                }
            }
        }
    };
    phases.invoke_processes = invoke_processes;
    phases.invoke_micros = invoke_micros;
    phases.parse_micros = parse_micros;
    observation.phases = phases;
    observation.tool_executable = Some(probed.executable);
    observation.observed_version = Some(probed.version);
    observation
}
