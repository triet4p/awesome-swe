//! Pure applicability derivation from the trusted contract and full diff.
//!
//! `precheck` validates ledger/boundary identity, grant, bound executable,
//! delegate risk, and base gate argv BEFORE any commit-object read for offered
//! files. A `KnownEmpty` skip requires an authenticated file-local clause in
//! the trusted contract plus a complete diff with no extraction errors,
//! considering both ends of renames. Version-1 `applies` patterns only filter
//! offered files; they never authorize skipping an obligation.

use std::collections::BTreeSet;

use swe_context::scope_diff::ScopeStatus;
use swe_policy::scope::glob_matches;

use super::clause;
use super::types::{
    ApplicabilityFacts, ContractGranularity, Decision, DelegateProfile, ExternalContract,
    ExternalGap, ExternalGapReason, ExternalGrant, ExternalKind, ExternalLeg, ExternalSource,
    FullDiff, LegDecision, OfferedFiles, PermittedExternal, RunReason, SkipProof,
};
use crate::planning::internal::{BoundCandidate, check_obligation_identity};
use crate::planning::obligations::{ObligationClass, ObligationLedger};
use crate::planning::schedule::SchedulePlan;

pub(super) fn diff_sides(diff: &FullDiff) -> Vec<String> {
    let mut sides = BTreeSet::new();
    for entry in &diff.entries {
        if let Some(old) = &entry.old_path {
            sides.insert(old.clone());
        }
        sides.insert(entry.path.clone());
    }
    sides.into_iter().collect()
}

pub(super) fn expected_paths(contract: &ExternalContract, offered: &OfferedFiles) -> Vec<String> {
    let mut expected = BTreeSet::new();
    for path in offered.keys() {
        if contract.declared.iter().any(|rule| {
            rule.include
                .iter()
                .any(|pattern| glob_matches(pattern, path))
                && !rule
                    .exclude
                    .iter()
                    .any(|pattern| glob_matches(pattern, path))
        }) {
            expected.insert(path.clone());
        }
    }
    expected.into_iter().collect()
}

fn gap(
    leg: &ExternalLeg,
    facts: &ApplicabilityFacts,
    reason: ExternalGapReason,
    detail: impl Into<String>,
) -> (LegDecision, Option<ExternalGap>) {
    (
        LegDecision {
            obligation_index: leg.obligation_index,
            name: leg.contract.name.clone(),
            kind: leg.contract.kind,
            decision: Decision::Gap(reason),
            applicability: facts.clone(),
            executable: None,
        },
        Some(ExternalGap {
            obligation_index: leg.obligation_index,
            name: Some(leg.contract.name.clone()),
            reason,
            detail: detail.into(),
        }),
    )
}

pub(super) fn admission_gap(
    leg: &ExternalLeg,
    reason: ExternalGapReason,
    detail: impl Into<String>,
) -> (LegDecision, ExternalGap) {
    let (decision, gap) = gap(leg, &empty_facts(leg), reason, detail);
    (decision, gap.expect("gap always present"))
}

fn empty_facts(leg: &ExternalLeg) -> ApplicabilityFacts {
    ApplicabilityFacts {
        contract_digest: leg.contract.contract_digest.clone(),
        contract_source: leg.contract.source,
        offered: Vec::new(),
        rename_sides_checked: Vec::new(),
        extraction_error: None,
        offering_errors: Vec::new(),
    }
}

fn binding_issue(
    ledger: &ObligationLedger,
    candidate: &BoundCandidate,
    diff: &FullDiff,
    grant: &ExternalGrant,
    schedule: Option<&SchedulePlan>,
) -> Option<(ExternalGapReason, String)> {
    if schedule.is_some_and(|plan| plan.boundary.identity.ledger != ledger.identity) {
        return Some((
            ExternalGapReason::StaleExecutionGrant,
            "boundary ledger identity differs from the supplied ledger".into(),
        ));
    }
    if !grant.source.is_trusted() {
        return Some((
            ExternalGapReason::UntrustedPolicy,
            "external grant source is not caller/trusted policy".into(),
        ));
    }
    let Some(execution) = &grant.execution else {
        return Some((
            ExternalGapReason::MissingExecutionGrant,
            "caller execution grant is absent".into(),
        ));
    };
    if let Some(schedule) = schedule
        && (execution.policy_revision != schedule.boundary.policy_revision
            || execution.toolchain_revision != schedule.boundary.toolchain_revision)
    {
        return Some((
            ExternalGapReason::StaleExecutionGrant,
            "execution grant revisions differ from the schedule boundary".into(),
        ));
    }
    if !diff.complete {
        return Some((
            ExternalGapReason::ExtractionGap,
            diff.extraction_error
                .clone()
                .unwrap_or_else(|| "complete changed-set extraction unavailable".into()),
        ));
    }
    if let Some(error) = &diff.extraction_error {
        return Some((ExternalGapReason::ExtractionGap, error.clone()));
    }
    if diff.base != candidate.base.0 || diff.head != candidate.head.0 {
        return Some((
            ExternalGapReason::IdentityMismatch,
            "full diff endpoints differ from the bound base/head pair".into(),
        ));
    }
    None
}

fn contract_issue(
    contract: &ExternalContract,
    candidate: &BoundCandidate,
) -> Option<(ExternalGapReason, String)> {
    if !contract.source.is_trusted() {
        return Some((
            ExternalGapReason::UntrustedContract,
            "contract source is not the trusted base snapshot or caller policy".into(),
        ));
    }
    if contract.contract_digest.trim().is_empty() || contract.revision.trim().is_empty() {
        return Some((
            ExternalGapReason::UntrustedContract,
            "contract revision and digest must be present".into(),
        ));
    }
    if contract.source == ExternalSource::BaseSnapshot && contract.revision != candidate.base.0 {
        return Some((
            ExternalGapReason::ContractBindingMismatch,
            "base-snapshot contract revision differs from the bound base OID".into(),
        ));
    }
    if contract.timeout_millis == 0 || contract.output_cap_bytes == 0 {
        return Some((
            ExternalGapReason::InvalidOutputBound,
            "timeout and output cap must be positive".into(),
        ));
    }
    match contract.kind {
        ExternalKind::Plugin => {
            if contract.declared.is_empty() {
                return Some((
                    ExternalGapReason::UntrustedContract,
                    "plugin contract declares no host-owned rule bindings".into(),
                ));
            }
            if contract.granularity == ContractGranularity::WholeTree
                && contract.empty_skip.is_some()
            {
                return Some((
                    ExternalGapReason::UntrustedContract,
                    "whole-tree contract cannot grant a file-local empty skip".into(),
                ));
            }
        }
        ExternalKind::DeclaredGate => {
            if contract.empty_skip.is_some()
                || contract.granularity != ContractGranularity::WholeTree
                || contract.argv.is_empty()
            {
                return Some((
                    ExternalGapReason::UntrustedContract,
                    "declared gate is a whole-tree empty-run obligation with bound argv".into(),
                ));
            }
        }
    }
    None
}

fn permitted_for<'a>(
    contract: &'a ExternalContract,
    grant: &'a ExternalGrant,
    candidate: &BoundCandidate,
) -> Result<&'a PermittedExternal, (ExternalGapReason, String)> {
    let Some(permit) = &grant.invocation else {
        return Err((
            ExternalGapReason::MissingInvocationPermit,
            "affirmative external invocation permit is absent".into(),
        ));
    };
    let Some(execution) = &grant.execution else {
        return Err((
            ExternalGapReason::MissingExecutionGrant,
            "caller execution grant is absent".into(),
        ));
    };
    if permit.owner != execution.owner
        || permit.policy_revision != execution.policy_revision
        || permit.toolchain_revision != execution.toolchain_revision
    {
        return Err((
            ExternalGapReason::StaleExecutionGrant,
            "invocation permit revisions differ from the execution grant".into(),
        ));
    }
    let bound = permit.permitted.iter().find(|entry| {
        entry.name == contract.name
            && entry.kind == contract.kind
            && entry.contract_digest == contract.contract_digest
            && entry.base_oid == candidate.base.0
    });
    let Some(bound) = bound else {
        return Err((
            ExternalGapReason::UnpermittedExecutable,
            format!(
                "no permitted executable bound to contract {} at base {}",
                contract.name, candidate.base.0
            ),
        ));
    };
    if bound.delegate != contract.delegate {
        return Err((
            ExternalGapReason::UnpermittedDelegate,
            "permitted delegate profile differs from the contract delegate".into(),
        ));
    }
    if !bound.executable.is_absolute()
        || !bound.executable.starts_with(&grant.tool_root)
        || bound.executable.starts_with(&grant.fixture_root)
        || bound.executable.starts_with(&grant.scratch_root)
    {
        return Err((
            ExternalGapReason::UnpermittedExecutable,
            "permitted executable must be an absolute path inside the trusted tool root".into(),
        ));
    }
    Ok(bound)
}

/// Pure pre-admission checks that run before any commit-object read for
/// offered files. Denied actions therefore start zero git or verifier
/// processes beyond this identity/policy validation.
pub(super) fn precheck(
    ledger: &ObligationLedger,
    candidate: &BoundCandidate,
    diff: &FullDiff,
    grant: &ExternalGrant,
    schedule: Option<&SchedulePlan>,
    leg: &ExternalLeg,
) -> Result<PermittedExternal, (ExternalGapReason, String)> {
    let Some(obligation) = ledger.obligations.get(leg.obligation_index) else {
        return Err((
            ExternalGapReason::InvalidObligationIndex,
            format!("obligation index {} is out of range", leg.obligation_index),
        ));
    };
    if obligation.class != ObligationClass::Required {
        return Err((
            ExternalGapReason::ObligationNotRequired,
            format!("obligation {} is not required", leg.obligation_index),
        ));
    }
    if let Err(detail) = check_obligation_identity(obligation, candidate) {
        return Err((ExternalGapReason::IdentityMismatch, detail));
    }
    if let Some(issue) = binding_issue(ledger, candidate, diff, grant, schedule)
        .or_else(|| contract_issue(&leg.contract, candidate))
    {
        return Err(issue);
    }
    let bound = permitted_for(&leg.contract, grant, candidate)?.clone();
    if leg.contract.delegate == DelegateProfile::MayExecuteHeadCode {
        return Err((
            ExternalGapReason::MandatoryIsolationRequired,
            "cwd/config/delegate can execute head code and the bounded runner provides no mandatory isolation; Windows deadline kill and offline launch are not a sandbox".to_string(),
        ));
    }
    if leg.contract.kind == ExternalKind::DeclaredGate
        && let Err(detail) = clause::declared_argv_host_bound(&leg.contract.argv)
    {
        return Err((ExternalGapReason::MandatoryIsolationRequired, detail));
    }
    Ok(bound)
}

/// Pure per-leg applicability over authenticated contract facts, complete
/// diff, and offering extraction results. No spawn or materialization.
pub(super) fn decide_leg(
    diff: &FullDiff,
    leg: &ExternalLeg,
    offered: &OfferedFiles,
    offering_errors: &[String],
    permitted: &PermittedExternal,
    skip_clause_authenticated: bool,
) -> (LegDecision, Option<ExternalGap>) {
    let sides = diff_sides(diff);
    let contract = &leg.contract;
    let mut checked: BTreeSet<String> = diff
        .entries
        .iter()
        .filter(|entry| matches!(entry.status, ScopeStatus::Renamed | ScopeStatus::Copied))
        .flat_map(|entry| {
            entry
                .old_path
                .iter()
                .chain(std::iter::once(&entry.path))
                .cloned()
        })
        .collect();
    for path in &sides {
        if contract
            .applies
            .iter()
            .any(|pattern| glob_matches(pattern, path))
            || contract
                .declared
                .iter()
                .any(|rule| rule.include.iter().any(|p| glob_matches(p, path)))
        {
            checked.insert(path.clone());
        }
    }
    let mut facts = ApplicabilityFacts {
        contract_digest: contract.contract_digest.clone(),
        contract_source: contract.source,
        offered: offered.keys().cloned().collect(),
        rename_sides_checked: checked.into_iter().collect(),
        extraction_error: diff.extraction_error.clone(),
        offering_errors: offering_errors.to_vec(),
    };
    if !offering_errors.is_empty() {
        return gap(
            leg,
            &facts,
            ExternalGapReason::OfferingExtractionGap,
            offering_errors.join("; "),
        );
    }
    if contract.empty_skip.is_some() && !skip_clause_authenticated {
        return gap(
            leg,
            &facts,
            ExternalGapReason::UnauthenticatedSkipClause,
            format!(
                "file-local skip clause for {} could not be authenticated at {}",
                contract.name, contract.revision
            ),
        );
    }

    let expected = expected_paths(contract, offered);
    let can_skip = skip_clause_authenticated
        && contract.granularity == ContractGranularity::FileLocal
        && !contract.empty_run_required
        && offered.is_empty()
        && expected.is_empty();
    facts.offered = offered.keys().cloned().collect();

    if can_skip {
        let clause = contract.empty_skip.clone().expect("authenticated above");
        return (
            LegDecision {
                obligation_index: leg.obligation_index,
                name: contract.name.clone(),
                kind: contract.kind,
                decision: Decision::Skip(SkipProof {
                    clause,
                    contract_digest: contract.contract_digest.clone(),
                    base: diff.base.clone(),
                    head: diff.head.clone(),
                    rename_sides_checked: facts.rename_sides_checked.clone(),
                    offered: Vec::new(),
                    expected: Vec::new(),
                }),
                applicability: facts,
                executable: None,
            },
            None,
        );
    }

    let reason = if contract.empty_run_required {
        RunReason::EmptyRunRequired
    } else if contract.granularity == ContractGranularity::WholeTree {
        RunReason::WholeTreeRequired
    } else {
        RunReason::NonEmptyOffer
    };
    (
        LegDecision {
            obligation_index: leg.obligation_index,
            name: contract.name.clone(),
            kind: contract.kind,
            decision: Decision::Run(reason),
            applicability: facts,
            executable: Some(permitted.executable.clone()),
        },
        None,
    )
}
