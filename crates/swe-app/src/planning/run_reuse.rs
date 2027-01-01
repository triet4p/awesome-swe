//! Internal opt-in reuse seam for one completed native measurement.
//!
//! This module sits strictly after [`super::native::admit`] and before/after
//! [`super::native::run`]. It never changes admission, grants, obligations,
//! schedules, or report wire v1. When no [`ReuseContext`] is supplied the
//! cold path is untouched: no store read, no store write.
//!
//! With an explicit [`ReuseContext`], only the supported positive leg
//! (`RuffLintFormat` / `Head`, safe adapter profile, exact pinned version) is
//! eligible for substitution. For that leg the current input is encoded via
//! `run_identity::derive` using caller/trusted
//! [`ResolvedToolFacts`] and freshness proof, then looked up in the store
//! `run_store::lookup_by_index`. Acceptance re-verifies the full typed identity,
//! producer/policy binding, schema, integrity, stage, coverage, and exact
//! requested/target coverage. On a verified hit only that leg's invocation is
//! replaced by an observation mapped onto the current obligation; other legs,
//! blockers, gaps, and required-incomplete causes remain from the cold path.
//! After a real cold execution of the positive leg, its completed observation
//! is published to the store; publication failure never alters the cold result.
//!
//! No coverage union across runs, no cached `ActualView` verdicts, no leases,
//! no concurrent join, and no public CLI flag are part of this seam.

use std::borrow::Cow;
use std::collections::BTreeSet;

use sha2::{Digest, Sha256};

use super::external::RunnerIsolation;
use super::internal::NativeCoverageState;
use super::native::{
    self, NativeGrant, NativeLeg, NativeObservation, NativePlan, NativeResult, NativeRunRequest,
    PolicySource, RequestedActual, ToolPolicy,
};
use super::obligations::ObligationLedger;
use super::run_identity::{
    self, AxisReason, FreshnessProof, IdentityAxis, IdentityOutcome, MeasurementStage,
    ResolvedToolFacts,
};
use super::run_store::{
    self, ProducerBinding, PublishOutcome, PublishRequest, StoreLimits, StoreRoots, StoredRunRecord,
};
use super::schedule::SchedulePlan;

/// SHA-256 hex digest of caller/trusted bytes used to bind a contract.
pub fn trusted_digest(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update(b"\0");
    }
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn is_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Strip the Windows extended-length `\\?\` prefix introduced by
/// `std::fs::canonicalize`, so the resolved path compares lexically with the
/// caller's canonical `tool_root` and with the probe's executable string.
fn normalize_resolved_path(path: &str) -> Cow<'_, str> {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        Cow::Owned(format!(r"\\{rest}"))
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        Cow::Borrowed(rest)
    } else {
        Cow::Borrowed(path)
    }
}

/// Versioned digest of the exact trusted check + format argv and policy
/// output contract. Both halves of the `RuffLintFormat` leg must enter the
/// digest; otherwise a change to the format argv could reuse check-equivalent
/// findings produced under a different format contract.
pub fn ruff_config_contract_digest(policy: &ToolPolicy, format_flags: &[&str]) -> String {
    let check_flags = swe_adapter::bounded::RUFF_TRUSTED_ARGV_FLAGS;
    trusted_digest(&[
        &format!("check={}", check_flags.join("\0")),
        &format!("format={}", format_flags.join("\0")),
        swe_adapter::bounded::RUFF_SELECT_ARG,
        swe_adapter::ruff::RUFF_VERSION,
        &format!("{:?}", policy.config),
        &format!("{:?}", policy.cwd),
        &format!("{:?}", policy.argv),
        &policy.output_bound.timeout_millis.to_string(),
        &policy.output_bound.max_output_bytes.to_string(),
    ])
}

/// Build the verified tool/runtime/config facts required by identity derivation from the real
/// trusted adapter contract and the resolved executable digest. No label,
/// timestamp, candidate content, or process output is used.
pub fn trusted_ruff_facts(
    policy: &ToolPolicy,
    executable: &str,
    executable_digest: &str,
    observed_version: &str,
) -> Option<ResolvedToolFacts> {
    if !is_hex_digest(executable_digest) || observed_version.is_empty() || executable.is_empty() {
        return None;
    }
    let executable = normalize_resolved_path(executable).into_owned();
    let config_contract_digest =
        ruff_config_contract_digest(policy, swe_adapter::bounded::RUFF_FORMAT_TRUSTED_ARGV_FLAGS);
    let env_contract_digest = trusted_digest(&[
        &swe_adapter::bounded::SCRUBBED_ENV_KEYS.join("\0"),
        &format!("{:?}", policy.env),
    ]);
    let runtime_digest = trusted_digest(&[
        executable_digest,
        observed_version,
        swe_adapter::ruff::RUFF_VERSION,
        &format!("{:?}", policy.tool),
    ]);
    Some(ResolvedToolFacts {
        executable: Some(executable.to_string()),
        executable_digest: Some(executable_digest.to_string()),
        observed_version: Some(observed_version.to_string()),
        config_contract_digest: Some(config_contract_digest),
        env_contract_digest: Some(env_contract_digest),
        runtime_digest: Some(runtime_digest),
        isolation: Some(RunnerIsolation::HostBounded),
    })
}

/// Bind a producer identity and trusted policy/original-run digests.
pub fn producer_binding(
    producer_id: &str,
    trust_source: PolicySource,
    policy_digest: &str,
    original_run_digest: &str,
    original_run_ref: &str,
) -> ProducerBinding {
    ProducerBinding {
        producer_id: producer_id.to_string(),
        trust_source,
        policy_revision: policy_digest.to_string(),
        policy_digest: policy_digest.to_string(),
        original_run_digest: original_run_digest.to_string(),
        original_run_ref: original_run_ref.to_string(),
    }
}

/// Provenance of one leg: an actual cold run or a verified reuse with a link
/// to the original run identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegProvenanceKind {
    Ran,
    Reused,
    Joined,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegProvenance {
    pub obligation_index: usize,
    pub tool: native::NativeTool,
    pub kind: LegProvenanceKind,
    pub original_run_ref: Option<String>,
    pub identity_hash: Option<String>,
    pub record_digest: Option<String>,
    pub producer_id: Option<String>,
}

impl LegProvenance {
    pub(crate) fn ran(leg: &NativeLeg) -> Self {
        Self {
            obligation_index: leg.obligation_index,
            tool: leg.tool,
            kind: LegProvenanceKind::Ran,
            original_run_ref: None,
            identity_hash: None,
            record_digest: None,
            producer_id: None,
        }
    }

    pub(crate) fn reused(leg: &NativeLeg, record: &StoredRunRecord) -> Self {
        Self {
            obligation_index: leg.obligation_index,
            tool: leg.tool,
            kind: LegProvenanceKind::Reused,
            original_run_ref: Some(record.producer.original_run_ref.clone()),
            identity_hash: Some(record.identity_lookup_hash.clone()),
            record_digest: Some(record.record_digest.clone()),
            producer_id: Some(record.producer.producer_id.clone()),
        }
    }

    pub(crate) fn joined(leg: &NativeLeg, producer: &ProducerBinding, identity_hash: &str) -> Self {
        Self {
            obligation_index: leg.obligation_index,
            tool: leg.tool,
            kind: LegProvenanceKind::Joined,
            original_run_ref: Some(producer.original_run_ref.clone()),
            identity_hash: Some(identity_hash.to_string()),
            record_digest: None,
            producer_id: Some(producer.producer_id.clone()),
        }
    }
}

/// Real leg and process counters for this invocation of the seam.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReuseCounters {
    pub invoked_legs: usize,
    pub reused_legs: usize,
    pub invoked_processes: u32,
    pub published_records: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReuseRunResult {
    pub result: NativeResult,
    pub provenance: Vec<LegProvenance>,
    pub counters: ReuseCounters,
}

/// Everything the opt-in seam needs from the caller/trusted environment.
#[derive(Debug, Clone)]
pub struct ReuseContext<'a> {
    pub roots: &'a StoreRoots,
    pub limits: StoreLimits,
    pub producer: &'a ProducerBinding,
    pub facts: &'a ResolvedToolFacts,
    pub freshness: &'a FreshnessProof,
    pub not_applicable: &'a [(IdentityAxis, AxisReason)],
}

#[derive(Debug, Clone)]
pub struct ReuseRunRequest<'a> {
    pub plan: &'a NativePlan,
    pub ledger: &'a ObligationLedger,
    pub grant: &'a NativeGrant,
    pub schedule: Option<&'a SchedulePlan>,
    /// `None` keeps exact M3 cold behavior (default OFF).
    pub reuse: Option<ReuseContext<'a>>,
}

fn cold_run(request: &ReuseRunRequest<'_>) -> ReuseRunResult {
    let result = native::run(NativeRunRequest {
        plan: request.plan,
        ledger: request.ledger,
        grant: request.grant,
        schedule: request.schedule,
    });
    let provenance = request
        .plan
        .admitted
        .iter()
        .map(|admitted| LegProvenance::ran(&admitted.leg))
        .collect();
    ReuseRunResult {
        counters: ReuseCounters {
            invoked_legs: request.plan.admitted.len(),
            reused_legs: 0,
            invoked_processes: result.total_invoke_processes,
            published_records: 0,
        },
        result,
        provenance,
    }
}

/// Expected completed-stage observation derived from current trusted input.
/// This is only an identity-derivation input, never outcome evidence.
pub(crate) fn expected_observation(
    plan: &NativePlan,
    leg: &NativeLeg,
    facts: &ResolvedToolFacts,
) -> NativeObservation {
    NativeObservation {
        obligation_index: leg.obligation_index,
        tool: leg.tool,
        side: leg.side,
        candidate: plan.binding.candidate.clone(),
        status: native::NativeStatus::ObservedClean,
        native_coverage: native::CoverageState::ExecutionDischarged,
        internal_coverage: NativeCoverageState::NotDischarged,
        findings: Vec::new(),
        collected_nodes: Vec::new(),
        requested_actual: RequestedActual {
            requested: leg.requested.clone(),
            accepted: leg.requested.clone(),
            actual: Vec::new(),
            unsupported: Vec::new(),
        },
        phases: native::PhaseTimings {
            probe_processes: 1,
            invoke_processes: 2,
            ..native::PhaseTimings::default()
        },
        tool_executable: facts.executable.clone(),
        observed_version: facts.observed_version.clone(),
        native_exit: None,
        files_analyzed: None,
        failure: None,
    }
}

pub(crate) fn derive_for(
    request: &ReuseRunRequest<'_>,
    ctx: &ReuseContext<'_>,
    observation: &NativeObservation,
) -> IdentityOutcome {
    run_identity::derive(run_identity::RunIdentityRequest {
        plan: request.plan,
        ledger: request.ledger,
        grant: request.grant,
        schedule: request.schedule,
        observation,
        facts: ctx.facts,
        freshness: ctx.freshness,
        stage: MeasurementStage::CompletedObservation,
        not_applicable: ctx.not_applicable,
    })
}

/// Map one verified stored record onto the current obligation/action.
/// Returns `None` when the stored coverage is not the exact current scope.
pub(crate) fn map_record_to_observation(
    record: &StoredRunRecord,
    plan: &NativePlan,
    leg: &NativeLeg,
    ctx: &ReuseContext<'_>,
) -> Option<NativeObservation> {
    let outcome = &record.outcome;
    if !outcome.native_coverage.discharges_execution()
        || !matches!(
            outcome.status,
            native::NativeStatus::ObservedClean | native::NativeStatus::ObservedFinding
        )
        || outcome.tool != leg.tool
        || outcome.covered_targets != leg.requested
        || outcome.observed_version != ctx.facts.observed_version.as_deref().unwrap_or_default()
    {
        return None;
    }
    let mut actual: BTreeSet<String> = BTreeSet::new();
    let findings = outcome
        .findings
        .iter()
        .map(|finding| {
            actual.insert(finding.path.clone());
            native::NativeFinding {
                obligation_index: leg.obligation_index,
                tool: leg.tool,
                rule_id: finding.rule_id.clone(),
                version: outcome.observed_version.clone(),
                severity: finding.severity.clone(),
                path: finding.path.clone(),
                line: finding.line,
                column: finding.column,
                end_line: None,
                end_column: None,
                message: String::new(),
                candidate: plan.binding.candidate.clone(),
            }
        })
        .collect();
    Some(NativeObservation {
        obligation_index: leg.obligation_index,
        tool: leg.tool,
        side: leg.side,
        candidate: plan.binding.candidate.clone(),
        status: outcome.status,
        native_coverage: outcome.native_coverage,
        internal_coverage: NativeCoverageState::NotDischarged,
        findings,
        collected_nodes: Vec::new(),
        requested_actual: RequestedActual {
            requested: leg.requested.clone(),
            accepted: outcome.covered_targets.clone(),
            actual: actual.into_iter().collect(),
            unsupported: Vec::new(),
        },
        phases: native::PhaseTimings::default(),
        tool_executable: ctx.facts.executable.clone(),
        observed_version: Some(outcome.observed_version.clone()),
        native_exit: None,
        files_analyzed: None,
        failure: None,
    })
}

pub(crate) fn filtered_plan(plan: &NativePlan, reused_indices: &BTreeSet<usize>) -> NativePlan {
    let admitted: Vec<native::AdmittedLeg> = plan
        .admitted
        .iter()
        .enumerate()
        .filter(|(index, _)| !reused_indices.contains(index))
        .map(|(_, entry)| entry.clone())
        .collect();
    let policies = admitted
        .iter()
        .map(|entry| entry.leg.policy.clone())
        .collect();
    NativePlan {
        binding: native::PlanBinding {
            policies,
            ..plan.binding.clone()
        },
        admitted,
        gaps: plan.gaps.clone(),
        required_incomplete: plan.required_incomplete.clone(),
        probe_processes: 0,
        invoke_processes: 0,
        materialize_calls: 0,
    }
}

fn empty_cold_result(plan: &NativePlan) -> NativeResult {
    NativeResult {
        binding: plan.binding.clone(),
        observations: Vec::new(),
        gaps: plan.gaps.clone(),
        required_incomplete: plan.required_incomplete.clone(),
        total_probe_processes: 0,
        total_invoke_processes: 0,
        total_materialize_calls: 0,
        total_materialize_processes: 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_completed(
    request: &ReuseRunRequest<'_>,
    ctx: &ReuseContext<'_>,
    cold_result: &NativeResult,
) -> usize {
    let mut published = 0;
    for admitted in &request.plan.admitted {
        if !run_identity::is_supported_positive_leg(&admitted.leg) {
            continue;
        }
        let Some(observation) = cold_result
            .observations
            .iter()
            .find(|observation| observation.obligation_index == admitted.leg.obligation_index)
        else {
            continue;
        };
        if observation.tool != admitted.leg.tool
            || observation.side != admitted.leg.side
            || observation.failure.is_some()
            || !observation.native_coverage.discharges_execution()
            || !matches!(
                observation.status,
                native::NativeStatus::ObservedClean | native::NativeStatus::ObservedFinding
            )
            || observation.phases.invoke_processes == 0
        {
            continue;
        }
        let IdentityOutcome::Eligible(identity) = derive_for(request, ctx, observation) else {
            continue;
        };
        let index_digest = identity.pre_invocation_index();
        if matches!(
            run_store::publish(PublishRequest {
                roots: ctx.roots,
                identity: &identity,
                lookup_index: &index_digest,
                producer: ctx.producer,
                observation,
                limits: ctx.limits,
            }),
            PublishOutcome::Stored(_)
        ) {
            published += 1;
        }
    }
    published
}

/// Read-only exact lookup of one completed record for a supported positive
/// leg. No spawn and no store write; returns the mapped observation with its
/// reuse provenance when the current input matches exactly.
pub(crate) fn lookup_completed_for_leg(
    request: &ReuseRunRequest<'_>,
    ctx: &ReuseContext<'_>,
    leg: &NativeLeg,
) -> Option<(NativeObservation, LegProvenance)> {
    if !run_identity::is_supported_positive_leg(leg) {
        return None;
    }
    let expected = expected_observation(request.plan, leg, ctx.facts);
    let IdentityOutcome::Eligible(identity) = derive_for(request, ctx, &expected) else {
        return None;
    };
    let index_digest = identity.pre_invocation_index();
    let verify = |record: &StoredRunRecord| -> bool {
        let Some(mut observed) = map_record_to_observation(record, request.plan, leg, ctx) else {
            return false;
        };
        // The immutable record already proves the original invocation;
        // the phase guard only rejects a partial observation of *this*
        // run, so apply it to the derived check and not the reused value.
        observed.phases.invoke_processes = 1;
        let IdentityOutcome::Eligible(derived) = derive_for(request, ctx, &observed) else {
            return false;
        };
        derived.canonical == record.identity_canonical
            && derived.lookup_key().to_hex() == record.identity_lookup_hash
            && derived.pre_invocation_index() == index_digest
            && record.producer.original_run_ref == ctx.producer.original_run_ref
    };
    let record =
        run_store::lookup_by_index(ctx.roots, &index_digest, ctx.producer, ctx.limits, verify)?;
    let observation = map_record_to_observation(&record, request.plan, leg, ctx)?;
    Some((observation, LegProvenance::reused(leg, &record)))
}

/// Run the current admitted plan with opt-in reuse for the one positive leg.
pub fn run(request: ReuseRunRequest<'_>) -> ReuseRunResult {
    let Some(ctx) = request.reuse.as_ref() else {
        return cold_run(&request);
    };
    // Any stale binding / grant / permit issue must keep exact cold behavior
    // and gap causes; no lookup may run before revalidation succeeds.
    if native::revalidation_issue(&NativeRunRequest {
        plan: request.plan,
        ledger: request.ledger,
        grant: request.grant,
        schedule: request.schedule,
    })
    .is_some()
    {
        return cold_run(&request);
    }

    let mut reused: Vec<(usize, NativeObservation, LegProvenance)> = Vec::new();
    let mut reused_indices = BTreeSet::new();
    for (index, admitted) in request.plan.admitted.iter().enumerate() {
        if let Some((observation, provenance)) =
            lookup_completed_for_leg(&request, ctx, &admitted.leg)
        {
            reused_indices.insert(index);
            reused.push((index, observation, provenance));
        }
    }

    let cold_plan = filtered_plan(request.plan, &reused_indices);
    let mut cold_result = if cold_plan.admitted.is_empty() {
        let binding = native::PlanBinding {
            policies: cold_plan.binding.policies.clone(),
            ..request.plan.binding.clone()
        };
        let mut result = empty_cold_result(request.plan);
        result.binding = binding;
        result
    } else {
        native::run(NativeRunRequest {
            plan: &cold_plan,
            ledger: request.ledger,
            grant: request.grant,
            schedule: request.schedule,
        })
    };

    let published_records = publish_completed(&request, ctx, &cold_result);

    let mut observations = Vec::with_capacity(request.plan.admitted.len());
    let mut provenance = Vec::with_capacity(request.plan.admitted.len());
    let mut cold_observations = std::mem::take(&mut cold_result.observations).into_iter();
    let mut reused_iter = reused.into_iter().peekable();
    for (index, admitted) in request.plan.admitted.iter().enumerate() {
        let take_reused = reused_iter
            .peek()
            .is_some_and(|(reused_index, _, _)| *reused_index == index);
        if take_reused {
            let (_, observation, record_provenance) = reused_iter.next().expect("peeked");
            observations.push(observation);
            provenance.push(record_provenance);
        } else {
            observations.push(cold_observations.next().expect("cold observation"));
            provenance.push(LegProvenance::ran(&admitted.leg));
        }
    }
    cold_result.observations = observations;

    ReuseRunResult {
        counters: ReuseCounters {
            invoked_legs: cold_plan.admitted.len(),
            reused_legs: reused_indices.len(),
            invoked_processes: cold_result.total_invoke_processes,
            published_records,
        },
        result: cold_result,
        provenance,
    }
}
