//! Internal predicate measurements over caller-bound base/head input.
//!
//! Every measurement is attached to one exact obligation and one exact
//! `(base, head, view)` candidate identity, including the identity carried by
//! the predicate input itself. Nothing here reads the repository, its index,
//! or its worktree, and no native executable or report is consulted: inputs
//! are in-memory head content and resolved module edges supplied by the caller.
//!
//! Findings from these predicates are observations only. They never establish
//! native verifier coverage, and a measured finding is preserved even when a
//! required leg or its target/graph coverage is incomplete elsewhere.

mod types;

pub use types::*;

use std::collections::{BTreeMap, BTreeSet};

use swe_check::import_cycles::{self, ImportCycleBinding};
use swe_check::suppression::{self, SuppressionBinding};
use swe_registry::VERIFIER_IMPORT_CYCLES;

use super::obligations::{
    Applicability, LedgerIdentity, Obligation, ObligationClass, ObligationScope,
};
use crate::suppression_run::{SUPPRESSION_RULE_ID, suppression_run};

/// Measure only the selected internal predicate legs on bound input, retaining
/// every required applicable obligation as an observed, incomplete, or
/// unsupported entry. Findings stay attached to the exact obligation and
/// candidate they were measured for.
pub fn derive(request: InternalRequest<'_>) -> ActualLedger {
    let bound = request.candidate.clone();
    let ledger_binding = check_ledger_identity(&request.ledger.identity, &bound);
    let mut legs_by_index = BTreeMap::<usize, Vec<&PredicateLeg>>::new();
    for leg in request.legs {
        legs_by_index
            .entry(leg.obligation_index)
            .or_default()
            .push(leg);
    }

    let mut entries = Vec::new();
    let mut ignored_legs = Vec::new();
    let mut required_incomplete = BTreeSet::new();
    for leg in request.legs {
        let reason = match request.ledger.obligations.get(leg.obligation_index) {
            None => Some(IgnoredLegReason::OutOfRange),
            Some(obligation) if obligation.class != ObligationClass::Required => {
                Some(IgnoredLegReason::ObligationNotRequired)
            }
            Some(obligation) if obligation.applicability == Applicability::NotApplicable => {
                Some(IgnoredLegReason::ObligationNotApplicable)
            }
            Some(_) => None,
        };
        if let Some(reason) = reason {
            ignored_legs.push(IgnoredLeg {
                obligation_index: leg.obligation_index,
                predicate: leg.predicate,
                reason,
            });
        }
    }
    for (index, obligation) in request.ledger.obligations.iter().enumerate() {
        if !is_required_applicable(obligation) {
            continue;
        }
        if request.other_incomplete.contains(&index) {
            required_incomplete.insert(index);
        }
        let legs = legs_by_index.get(&index).map(Vec::as_slice).unwrap_or(&[]);
        let entry = match legs {
            [] => incomplete_entry(
                index,
                &bound,
                IncompleteReason::MissingBoundInput("no internal predicate leg bound".into()),
            ),
            [leg] => measure(
                obligation,
                index,
                leg,
                &bound,
                ledger_binding.as_ref().err().map(|detail| detail.clone()),
            ),
            _ => unsupported_entry(
                index,
                Some(legs[0].predicate),
                Some(legs[0].binding.clone()),
                &bound,
                UnsupportedReason::PredicateNotApplicable(
                    "multiple predicate legs bound to one obligation".into(),
                ),
            ),
        };
        if matches!(
            entry.status,
            ActualStatus::Incomplete | ActualStatus::Unsupported
        ) {
            required_incomplete.insert(index);
        }
        entries.push(entry);
    }

    let native_coverage = if entries.iter().any(|entry| {
        matches!(
            entry.status,
            ActualStatus::ObservedFinding | ActualStatus::ObservedClean
        )
    }) {
        NativeCoverageState::NotDischarged
    } else {
        NativeCoverageState::NotMeasured
    };

    ActualLedger {
        candidate: bound,
        entries,
        required_incomplete: required_incomplete.into_iter().collect(),
        ignored_legs,
        native_coverage,
    }
}

fn is_required_applicable(obligation: &Obligation) -> bool {
    obligation.class == ObligationClass::Required
        && obligation.applicability != Applicability::NotApplicable
}

pub(crate) fn check_ledger_identity(
    identity: &LedgerIdentity,
    bound: &BoundCandidate,
) -> Result<(), String> {
    match (
        identity.base.as_ref().map(|p| &p.value),
        identity.head.as_ref().map(|p| &p.value),
        identity.view.as_ref().map(|p| &p.value),
    ) {
        (Some(base), Some(head), Some(view))
            if base == &bound.base && head == &bound.head && view == &bound.view =>
        {
            Ok(())
        }
        (base, head, view) => Err(format!(
            "ledger identity ({:?}, {:?}, {:?}) does not bind ({}, {}, {})",
            base.map(|v| v.0.as_str()),
            head.map(|v| v.0.as_str()),
            view.map(|v| v.0.as_str()),
            bound.base.0,
            bound.head.0,
            bound.view.0
        )),
    }
}

pub(crate) fn check_obligation_identity(
    obligation: &Obligation,
    bound: &BoundCandidate,
) -> Result<(), String> {
    if let Some(candidate) = &obligation.candidate {
        if candidate != &bound.head {
            return Err(format!(
                "obligation candidate {} does not bind head {}",
                candidate.0, bound.head.0
            ));
        }
    }
    if let Some(view) = &obligation.view {
        if view != &bound.view {
            return Err(format!(
                "obligation view {} does not bind view {}",
                view.0, bound.view.0
            ));
        }
    }
    if let Some(revision) = &obligation.source.revision {
        if revision != &bound.base {
            return Err(format!(
                "obligation source revision {} does not bind base {}",
                revision.0, bound.base.0
            ));
        }
    }
    Ok(())
}

fn check_input_identity(input: &LegInput, bound: &BoundCandidate) -> Result<(), String> {
    let input_candidate = match input {
        LegInput::Suppression { candidate, .. } => candidate,
        LegInput::ImportCycle(graph) => &graph.candidate,
        LegInput::Missing { .. } => return Ok(()),
    };
    if input_candidate == bound {
        return Ok(());
    }
    Err(format!(
        "bound input ({}, {}, {}) does not bind candidate ({}, {}, {})",
        input_candidate.base.0,
        input_candidate.head.0,
        input_candidate.view.0,
        bound.base.0,
        bound.head.0,
        bound.view.0
    ))
}

fn check_binding(obligation: &Obligation, leg: &PredicateLeg) -> Result<(), UnsupportedReason> {
    let binding = &leg.binding;
    if binding.severity.trim().is_empty() {
        return Err(UnsupportedReason::PredicateNotApplicable(
            "rule binding has no severity".into(),
        ));
    }
    if obligation.rule_id.as_deref() != Some(binding.rule_id.as_str()) {
        return Err(UnsupportedReason::RuleMismatch {
            expected: obligation.rule_id.clone(),
            got: binding.rule_id.clone(),
        });
    }
    if obligation.version != Some(binding.version) {
        return Err(UnsupportedReason::VersionMismatch {
            expected: obligation.version,
            got: binding.version,
        });
    }
    match (leg.predicate, &leg.proof) {
        (PredicateKind::Suppression, PredicateProof::BuiltInSuppression)
            if binding.rule_id == SUPPRESSION_RULE_ID =>
        {
            Ok(())
        }
        (PredicateKind::Suppression, PredicateProof::BuiltInSuppression) => {
            Err(UnsupportedReason::PredicateNotApplicable(format!(
                "suppression predicate is bound to {SUPPRESSION_RULE_ID}, not {}",
                binding.rule_id
            )))
        }
        (PredicateKind::ImportCycle, PredicateProof::ImportCycleCatalog { locator, verifier })
            if verifier == VERIFIER_IMPORT_CYCLES && obligation.source.locator == *locator =>
        {
            Ok(())
        }
        (PredicateKind::ImportCycle, PredicateProof::ImportCycleCatalog { .. }) => {
            Err(UnsupportedReason::PredicateNotApplicable(format!(
                "obligation catalog record {} is not bound to {VERIFIER_IMPORT_CYCLES}",
                obligation.source.locator
            )))
        }
        _ => Err(UnsupportedReason::PredicateNotApplicable(
            "selected predicate has no catalog applicability proof for this obligation".into(),
        )),
    }
}

fn empty_entry(
    obligation_index: usize,
    predicate: Option<PredicateKind>,
    binding: Option<RuleBinding>,
    candidate: BoundCandidate,
) -> ActualEntry {
    ActualEntry {
        obligation_index,
        predicate,
        binding,
        candidate,
        measured_region: MeasuredRegion::None,
        status: ActualStatus::Incomplete,
        findings: Vec::new(),
        unconfirmed_findings: Vec::new(),
        run: None,
        incomplete_reason: None,
        unsupported_reason: None,
        native_coverage: NativeCoverageState::NotMeasured,
    }
}

fn incomplete_entry(
    obligation_index: usize,
    candidate: &BoundCandidate,
    reason: IncompleteReason,
) -> ActualEntry {
    let mut entry = empty_entry(obligation_index, None, None, candidate.clone());
    entry.incomplete_reason = Some(reason);
    entry
}

fn unsupported_entry(
    obligation_index: usize,
    predicate: Option<PredicateKind>,
    binding: Option<RuleBinding>,
    candidate: &BoundCandidate,
    reason: UnsupportedReason,
) -> ActualEntry {
    let mut entry = empty_entry(obligation_index, predicate, binding, candidate.clone());
    entry.status = ActualStatus::Unsupported;
    entry.unsupported_reason = Some(reason);
    entry
}

fn measure(
    obligation: &Obligation,
    index: usize,
    leg: &PredicateLeg,
    bound: &BoundCandidate,
    ledger_binding_error: Option<String>,
) -> ActualEntry {
    let mut entry = empty_entry(
        index,
        Some(leg.predicate),
        Some(leg.binding.clone()),
        bound.clone(),
    );
    let mismatch = ledger_binding_error.or_else(|| {
        check_obligation_identity(obligation, bound)
            .err()
            .or_else(|| check_input_identity(&leg.input, bound).err())
    });
    if let Some(detail) = mismatch {
        entry.incomplete_reason = Some(IncompleteReason::IdentityMismatch(detail));
        return entry;
    }
    if let Err(reason) = check_binding(obligation, leg) {
        entry.status = ActualStatus::Unsupported;
        entry.unsupported_reason = Some(reason);
        return entry;
    }
    match (&leg.predicate, &leg.input) {
        (
            PredicateKind::Suppression,
            LegInput::Suppression {
                files,
                missing_targets,
                domain_targets,
                domain_coverage,
                ..
            },
        ) => measure_suppression(
            obligation,
            index,
            leg,
            bound,
            files,
            missing_targets,
            domain_targets,
            *domain_coverage,
        ),
        (PredicateKind::ImportCycle, LegInput::ImportCycle(graph)) => {
            measure_cycle(index, leg, bound, graph)
        }
        (_, LegInput::Missing { detail }) => {
            entry.incomplete_reason = Some(IncompleteReason::MissingBoundInput(detail.clone()));
            entry
        }
        _ => {
            entry.status = ActualStatus::Unsupported;
            entry.unsupported_reason = Some(UnsupportedReason::PredicateNotApplicable(
                "bound leg input does not match the selected predicate".into(),
            ));
            entry
        }
    }
}

fn suppression_targets(
    obligation: &Obligation,
    missing_targets: &[String],
    domain_targets: &[String],
    files: &[BoundPythonFile],
    domain_coverage: DomainCoverageProof,
) -> Vec<String> {
    let mut targets = BTreeSet::new();
    match &obligation.scope {
        ObligationScope::Targets(paths) => {
            for path in paths {
                targets.insert(path.clone());
            }
            for target in missing_targets {
                if paths.contains(target) {
                    targets.insert(target.clone());
                }
            }
        }
        ObligationScope::Domain(_) if domain_coverage == DomainCoverageProof::CompleteForDomain => {
            for target in domain_targets {
                targets.insert(target.clone());
            }
        }
        ObligationScope::Domain(_) => {
            for file in files {
                targets.insert(file.path.clone());
            }
        }
    }
    targets.into_iter().collect()
}

#[allow(clippy::too_many_arguments)]
fn measure_suppression(
    obligation: &Obligation,
    index: usize,
    leg: &PredicateLeg,
    bound: &BoundCandidate,
    files: &[BoundPythonFile],
    missing_targets: &[String],
    domain_targets: &[String],
    domain_coverage: DomainCoverageProof,
) -> ActualEntry {
    let binding = SuppressionBinding {
        rule_id: &leg.binding.rule_id,
        severity: &leg.binding.severity,
    };
    let requested = suppression_targets(
        obligation,
        missing_targets,
        domain_targets,
        files,
        domain_coverage,
    );
    let mut checked = Vec::new();
    let mut failed = BTreeSet::new();
    let mut errors = Vec::new();
    let mut findings = Vec::new();
    let mut regions = Vec::new();

    for file in files {
        if !requested.contains(&file.path) {
            continue;
        }
        let ranges = file.head_ranges.clone();
        match suppression::check(&file.path, &file.content, &ranges, &binding) {
            Ok(found) => {
                checked.push(file.path.clone());
                regions.push(MeasuredFileRegion {
                    path: file.path.clone(),
                    ranges,
                });
                findings.extend(found.into_iter().map(|finding| MeasuredFinding {
                    obligation_index: index,
                    predicate: PredicateKind::Suppression,
                    rule_id: finding.rule_id,
                    version: leg.binding.version,
                    severity: finding.severity,
                    path: finding.path,
                    line: finding.line,
                    column: finding.column,
                    end_line: None,
                    end_column: None,
                    cycle: Vec::new(),
                    message: finding.message,
                    candidate: bound.clone(),
                }));
            }
            Err(err) => {
                failed.insert(file.path.clone());
                errors.push(err.to_string());
            }
        }
    }
    errors.extend(
        requested
            .iter()
            .filter(|target| !checked.contains(target) && !failed.contains(*target))
            .map(|target| format!("no bound head content checked for {target}")),
    );

    let unknown_domain = matches!(obligation.scope, ObligationScope::Domain(_))
        && domain_coverage == DomainCoverageProof::Unproven;
    let unknown_coverage = if unknown_domain {
        Some(format!(
            "domain {:?} target completeness is unproven for the bound files",
            obligation.scope
        ))
    } else {
        None
    };
    let run = suppression_run(
        requested,
        checked,
        &errors,
        Some(leg.binding.rule_id.as_str()),
    );
    let mut entry = empty_entry(
        index,
        Some(leg.predicate),
        Some(leg.binding.clone()),
        bound.clone(),
    );
    entry.measured_region = MeasuredRegion::ChangedHeadLines(regions);
    entry.findings = findings;
    entry.run = Some(run);
    if let Some(detail) = unknown_coverage {
        entry.status = ActualStatus::Incomplete;
        entry.incomplete_reason = Some(IncompleteReason::UnknownCoverage(detail));
    } else if errors.is_empty() {
        entry.status = if entry.findings.is_empty() {
            ActualStatus::ObservedClean
        } else {
            ActualStatus::ObservedFinding
        };
        entry.native_coverage = NativeCoverageState::NotDischarged;
    } else {
        entry.status = ActualStatus::Incomplete;
        entry.incomplete_reason = Some(IncompleteReason::PartialCoverage(errors));
    }
    entry
}

fn measure_cycle(
    index: usize,
    leg: &PredicateLeg,
    bound: &BoundCandidate,
    graph: &BoundImportGraph,
) -> ActualEntry {
    const UNCONFIRMED_CYCLE: &str =
        "cycle observed against an incomplete base graph; new-edge status unproven";
    let binding = ImportCycleBinding {
        rule_id: &leg.binding.rule_id,
        severity: &leg.binding.severity,
    };
    let mut entry = empty_entry(
        index,
        Some(leg.predicate),
        Some(leg.binding.clone()),
        bound.clone(),
    );
    entry.measured_region = MeasuredRegion::ImportGraph {
        base_edges: graph.base_edges.clone(),
        head_edges: graph.head_edges.clone(),
    };
    let base_complete = graph.completeness.base.state == GraphSideState::Complete;
    let mut errors = Vec::new();
    match import_cycles::check(&graph.base_edges, &graph.head_edges, &binding) {
        Ok(found) => {
            let observed = found
                .into_iter()
                .map(|finding| MeasuredFinding {
                    obligation_index: index,
                    predicate: PredicateKind::ImportCycle,
                    rule_id: finding.rule_id,
                    version: leg.binding.version,
                    severity: finding.severity,
                    path: finding.path,
                    line: finding.line,
                    column: finding.column,
                    end_line: Some(finding.end_line),
                    end_column: Some(finding.end_column),
                    cycle: finding.cycle,
                    message: if base_complete {
                        finding.message
                    } else {
                        UNCONFIRMED_CYCLE.to_string()
                    },
                    candidate: bound.clone(),
                })
                .collect::<Vec<_>>();
            if base_complete {
                entry.findings = observed;
            } else {
                entry.unconfirmed_findings = observed;
            }
        }
        Err(err) => errors.push(err.to_string()),
    }
    let incomplete_sides = [
        ("base", &graph.completeness.base),
        ("head", &graph.completeness.head),
    ]
    .into_iter()
    .filter(|(_, side)| side.state != GraphSideState::Complete)
    .map(|(name, side)| {
        format!(
            "{name} graph {:?}{}",
            side.state,
            side.detail
                .as_ref()
                .map(|detail| format!(": {detail}"))
                .unwrap_or_default()
        )
    })
    .collect::<Vec<_>>();

    let mut incomplete_reasons = Vec::new();
    if !incomplete_sides.is_empty() {
        incomplete_reasons.push(format!(
            "import graph completeness unproven ({})",
            incomplete_sides.join("; ")
        ));
    }
    if !errors.is_empty() {
        incomplete_reasons.push(errors.join("; "));
    }
    if !incomplete_reasons.is_empty() {
        entry.status = ActualStatus::Incomplete;
        entry.incomplete_reason = Some(IncompleteReason::UnknownCoverage(
            incomplete_reasons.join("; "),
        ));
    } else {
        entry.status = if entry.findings.is_empty() {
            ActualStatus::ObservedClean
        } else {
            ActualStatus::ObservedFinding
        };
        entry.native_coverage = NativeCoverageState::NotDischarged;
    }
    entry
}

#[cfg(test)]
mod tests;
