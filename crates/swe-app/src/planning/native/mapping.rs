//! Pure classification and mapping of adapter results into native observations.
//!
//! `accepted` records adapter-validated invocation input; `actual` records only
//! paths that appeared in native output. Clean files emit no per-path output,
//! so discharged coverage rests on the adapter's completed-run contract over
//! the accepted targets plus observed `files_analyzed` where available.

use std::collections::BTreeSet;
use std::time::Instant;

use swe_adapter::python::{pyright, pytest};
use swe_adapter::ruff::RuffRunStatus;

use crate::planning::internal::{BoundCandidate, NativeCoverageState};
use crate::planning::obligations::{Applicability, ObligationClass, ObligationLedger};

use super::types::{
    AdmissionGap, AdmittedLeg, CoverageState, FailurePhase, FailureRecord, NativeFinding,
    NativeLeg, NativeObservation, NativeStatus, NativeTool, PhaseTimings, RequestedActual,
};

/// Classify one adapter failure into the phase that stopped evidence.
pub fn classify_failure(status: RuffRunStatus, reason: &str) -> FailurePhase {
    if status == RuffRunStatus::MissingTool {
        return FailurePhase::Probe;
    }
    if status == RuffRunStatus::VersionMismatch {
        return FailurePhase::VersionMismatch;
    }
    let lower = reason.to_ascii_lowercase();
    if lower.contains("timed out") {
        return FailurePhase::Timeout;
    }
    if lower.contains("output bound") || lower.contains("truncated") {
        return FailurePhase::OutputBound;
    }
    if lower.contains("could not start") || lower.contains("cannot be started") {
        return FailurePhase::Start;
    }
    if lower.contains("version") && lower.contains("mismatch") {
        return FailurePhase::VersionMismatch;
    }
    if lower.contains("payload") || lower.contains("json") || lower.contains("unreadable") {
        return FailurePhase::Parse;
    }
    FailurePhase::Coverage
}

/// Map one paired Ruff lint+format result. Lint findings are preserved even
/// when the format leg fails.
pub fn map_ruff_result(
    leg: &NativeLeg,
    candidate: &BoundCandidate,
    run: &swe_adapter::python::PythonRun,
    mut phases: PhaseTimings,
    duration_micros: u64,
) -> NativeObservation {
    let started = Instant::now();
    phases.invoke_micros = duration_micros;
    let version = run
        .lint
        .version
        .clone()
        .or_else(|| run.format.version.clone());
    let mut observation = base_observation_from(leg, candidate, phases);
    observation.observed_version = version.clone();
    observation.native_exit = run.lint.native_exit.or(run.format.native_exit);
    let version_string = version.unwrap_or_default();
    observation.requested_actual.accepted = run.lint.targets.clone();

    let mut failure = None;
    if !run.lint.is_completed() {
        failure = run.lint.reason.as_deref().map(|reason| FailureRecord {
            phase: classify_failure(run.lint.status, reason),
            reason: reason.to_string(),
        });
    } else {
        observation.findings = run
            .lint
            .diagnostics
            .iter()
            .map(|diagnostic| NativeFinding {
                obligation_index: leg.obligation_index,
                tool: NativeTool::RuffLintFormat,
                rule_id: diagnostic.code.clone(),
                version: version_string.clone(),
                severity: "error".to_string(),
                path: diagnostic.path.clone(),
                line: diagnostic.line,
                column: diagnostic.column,
                end_line: None,
                end_column: None,
                message: diagnostic.message.clone(),
                candidate: candidate.clone(),
            })
            .collect();
        if !run.format.is_completed() {
            failure = run.format.reason.as_deref().map(|reason| FailureRecord {
                phase: classify_failure(run.format.status, reason),
                reason: reason.to_string(),
            });
        } else {
            for path in &run.format.reformatted {
                observation.findings.push(NativeFinding {
                    obligation_index: leg.obligation_index,
                    tool: NativeTool::RuffLintFormat,
                    rule_id: None,
                    version: version_string.clone(),
                    severity: "error".to_string(),
                    path: path.clone(),
                    line: 1,
                    column: 1,
                    end_line: None,
                    end_column: None,
                    message: "format drift: ruff format --check would reformat this file"
                        .to_string(),
                    candidate: candidate.clone(),
                });
            }
        }
    }

    let observed: BTreeSet<String> = observation
        .findings
        .iter()
        .map(|finding| finding.path.clone())
        .chain(run.format.reformatted.iter().cloned())
        .collect();
    observation.requested_actual.actual = observed.into_iter().collect();

    if let Some(failure) = failure {
        observation.failure = Some(failure);
    } else {
        let accepted = &observation.requested_actual.accepted;
        let missing = requested_not_measured(&observation.requested_actual.requested, accepted);
        if !missing.is_empty() {
            observation.failure = Some(FailureRecord {
                phase: FailurePhase::Coverage,
                reason: format!("requested targets not accepted by Ruff: {missing:?}"),
            });
        } else {
            observation.status = if observation.findings.is_empty() {
                NativeStatus::ObservedClean
            } else {
                NativeStatus::ObservedFinding
            };
            observation.native_coverage = CoverageState::ExecutionDischarged;
        }
    }
    observation.phases.parse_micros = started.elapsed().as_micros() as u64;
    observation
}

/// Map one Pyright typed result into an observation over the declared root.
pub fn map_pyright_result(
    leg: &NativeLeg,
    candidate: &BoundCandidate,
    run: &pyright::PyrightRun,
    mut phases: PhaseTimings,
    duration_micros: u64,
) -> NativeObservation {
    let started = Instant::now();
    phases.invoke_micros = duration_micros;
    let version = run.version.clone().unwrap_or_default();
    let mut observation = base_observation_from(leg, candidate, phases);
    observation.observed_version = Some(version.clone());
    observation.native_exit = run.native_exit;
    observation.files_analyzed = run.files_analyzed;
    if !run.is_completed() {
        observation.failure = run.reason.as_deref().map(|reason| FailureRecord {
            phase: classify_failure(run.status, reason),
            reason: reason.to_string(),
        });
        observation.phases.parse_micros = started.elapsed().as_micros() as u64;
        return observation;
    }
    observation.findings = run
        .diagnostics
        .iter()
        .map(|diagnostic| NativeFinding {
            obligation_index: leg.obligation_index,
            tool: NativeTool::PyrightTyped,
            rule_id: diagnostic.code.clone(),
            version: version.clone(),
            severity: diagnostic.severity.clone(),
            path: diagnostic.path.clone(),
            line: diagnostic.line,
            column: diagnostic.column,
            end_line: None,
            end_column: None,
            message: diagnostic.message.clone(),
            candidate: candidate.clone(),
        })
        .collect();
    observation.requested_actual.requested = leg.type_root.iter().cloned().collect();
    observation.requested_actual.accepted = run.targets.clone();
    let observed: BTreeSet<String> = observation
        .findings
        .iter()
        .map(|finding| finding.path.clone())
        .collect();
    observation.requested_actual.actual = observed.into_iter().collect();
    let missing = requested_not_measured(&observation.requested_actual.requested, &run.targets);
    if !missing.is_empty() || run.files_analyzed.unwrap_or(0) == 0 {
        observation.failure = Some(FailureRecord {
            phase: FailurePhase::Coverage,
            reason: format!(
                "Pyright coverage incomplete (unaccepted roots: {missing:?}, files_analyzed: {:?})",
                run.files_analyzed
            ),
        });
    } else {
        observation.status = if observation.findings.is_empty() {
            NativeStatus::ObservedClean
        } else {
            NativeStatus::ObservedFinding
        };
        observation.native_coverage = CoverageState::ExecutionDischarged;
    }
    observation.phases.parse_micros = started.elapsed().as_micros() as u64;
    observation
}

/// Map one collection result. Collection never discharges execution coverage.
pub fn map_collection_result(
    leg: &NativeLeg,
    candidate: &BoundCandidate,
    run: &pytest::PytestRun,
    mut phases: PhaseTimings,
    duration_micros: u64,
) -> NativeObservation {
    let started = Instant::now();
    phases.invoke_micros = duration_micros;
    let mut observation = base_observation_from(leg, candidate, phases);
    observation.observed_version = run.version.clone();
    observation.native_exit = run.native_exit;
    observation.native_coverage = CoverageState::CollectionOnly;
    observation.requested_actual.accepted = run.collectible.clone();
    let observed: BTreeSet<String> = run
        .node_ids
        .iter()
        .filter_map(|node| node.split("::").next())
        .map(ToString::to_string)
        .collect();
    observation.requested_actual.actual = observed.into_iter().collect();
    observation.requested_actual.unsupported = run.unsupported.clone();
    observation.collected_nodes = run.node_ids.clone();
    if !run.is_completed() {
        observation.failure = run.reason.as_deref().map(|reason| FailureRecord {
            phase: classify_failure(run.status, reason),
            reason: reason.to_string(),
        });
    } else {
        observation.failure = Some(FailureRecord {
            phase: FailurePhase::Coverage,
            reason: format!(
                "collection only; no test executed ({} collectible, {} unsupported)",
                run.collectible.len(),
                run.unsupported.len()
            ),
        });
    }
    observation.phases.parse_micros = started.elapsed().as_micros() as u64;
    observation
}

pub(super) fn base_observation(
    admitted: &AdmittedLeg,
    candidate: &BoundCandidate,
) -> NativeObservation {
    base_observation_from(&admitted.leg, candidate, PhaseTimings::default())
}

pub(super) fn base_observation_from(
    leg: &NativeLeg,
    candidate: &BoundCandidate,
    phases: PhaseTimings,
) -> NativeObservation {
    NativeObservation {
        obligation_index: leg.obligation_index,
        tool: leg.tool,
        side: leg.side,
        candidate: candidate.clone(),
        status: NativeStatus::Incomplete,
        native_coverage: CoverageState::NotDischarged,
        internal_coverage: NativeCoverageState::NotDischarged,
        findings: Vec::new(),
        collected_nodes: Vec::new(),
        requested_actual: RequestedActual {
            requested: leg.requested.clone(),
            accepted: Vec::new(),
            actual: Vec::new(),
            unsupported: Vec::new(),
        },
        phases,
        tool_executable: None,
        observed_version: None,
        native_exit: None,
        files_analyzed: None,
        failure: None,
    }
}

pub(super) fn admission_failure_observation(
    admitted: &AdmittedLeg,
    candidate: &BoundCandidate,
    detail: &str,
) -> NativeObservation {
    let mut observation = base_observation(admitted, candidate);
    observation.status = NativeStatus::Unsupported;
    observation.failure = Some(FailureRecord {
        phase: FailurePhase::Admission,
        reason: detail.to_string(),
    });
    observation
}

pub(super) fn required_incomplete_of(
    ledger: &ObligationLedger,
    gaps: &[AdmissionGap],
) -> Vec<usize> {
    gaps.iter()
        .filter(|gap| {
            ledger
                .obligations
                .get(gap.obligation_index)
                .is_some_and(|obligation| {
                    obligation.class == ObligationClass::Required
                        && obligation.applicability != Applicability::NotApplicable
                })
        })
        .map(|gap| gap.obligation_index)
        .collect()
}

fn requested_not_measured(requested: &[String], accepted: &[String]) -> Vec<String> {
    requested
        .iter()
        .filter(|target| !accepted.contains(target))
        .cloned()
        .collect()
}
