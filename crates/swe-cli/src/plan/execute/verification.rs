//! Opt-in wiring from caller-granted CLI execution to the local verification
//! state seams. Cold M3 behavior is unchanged when `--verification-state` is
//! absent: this module is only called under the explicit opt-in.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use swe_app::planning::external::RunnerIsolation;
use swe_app::planning::native::{self, NativeGrant, NativePlan, PolicySource};
use swe_app::planning::run_identity::is_supported_positive_leg;
use swe_app::planning::run_identity::{FreshnessProof, RUN_IDENTITY_VERSION};
use swe_app::planning::run_join::{
    self, JoinContext, JoinCoordinator, JoinRunRequest, JoinRunResult,
};
use swe_app::planning::run_lease::LeaseRights;
use swe_app::planning::run_reuse::{self, LegProvenance, LegProvenanceKind};
use swe_app::planning::run_store::{self, RUN_STORE_SCHEMA_VERSION, StoreLimits, StoreRoots};
use swe_report::plan::{
    self, ActualView, LegOrigin, LegProvenanceView, VERIFICATION_ACTUAL_SCHEMA,
    VERIFICATION_SCHEMA, VerificationActualView, VerificationReport, VerificationStateView,
};

use super::ExecuteInputs;

/// Build the trusted facts and rights from the explicit caller grant, then
/// run the positive leg through the T03/T05 store/lease/coordinator seam.
/// An ineligible or missing contract yields a cold result with zero state IO.
pub(super) fn run_verified(
    inputs: &ExecuteInputs<'_>,
    native_grant: &NativeGrant,
    native_plan: &NativePlan,
    state_root: &Path,
) -> JoinRunResult {
    let grant = inputs.grant;
    let Some(positive) = native_plan
        .admitted
        .iter()
        .find(|admitted| is_supported_positive_leg(&admitted.leg))
    else {
        return cold_fallback(inputs, native_grant, native_plan);
    };
    let Some(executable_digest) = grant.digest.clone() else {
        return cold_fallback(inputs, native_grant, native_plan);
    };
    let Some(facts) = run_reuse::trusted_ruff_facts(
        &positive.leg.policy,
        &grant.executable.to_string_lossy(),
        &executable_digest,
        &grant.spec.runner.version,
    ) else {
        return cold_fallback(inputs, native_grant, native_plan);
    };
    let Some(rights) = rights(grant, &executable_digest) else {
        return cold_fallback(inputs, native_grant, native_plan);
    };
    if inputs.core.snapshot_digest.is_none()
        || !inputs
            .core
            .schedule
            .boundary
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.identity.digest.as_deref())
            .is_some_and(|digest| {
                digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    {
        return cold_fallback(inputs, native_grant, native_plan);
    }
    let producer = producer(grant, &executable_digest);
    let freshness = FreshnessProof::Boundary(Box::new(inputs.core.schedule.boundary.clone()));
    let roots = StoreRoots {
        state_root: state_root.to_path_buf(),
        candidate_root: inputs.core.root.clone(),
        receipt_root: grant.cwd.clone(),
        artifacts_root: grant.cwd.clone(),
    };
    let coordinator = Arc::new(JoinCoordinator::new());
    let ctx = JoinContext {
        roots: &roots,
        limits: StoreLimits::default(),
        producer: &producer,
        facts: &facts,
        freshness: &freshness,
        not_applicable: &[],
        rights: &rights,
        consumer_id: "shadow-cli",
        coordinator: &coordinator,
        cancellation: None,
        communication_timeout: None,
    };
    run_join::run(JoinRunRequest {
        plan: native_plan,
        ledger: &inputs.core.ledger,
        grant: native_grant,
        schedule: Some(&inputs.core.schedule),
        join: Some(ctx),
    })
}

fn cold_fallback(
    inputs: &ExecuteInputs<'_>,
    native_grant: &NativeGrant,
    native_plan: &NativePlan,
) -> JoinRunResult {
    let result = native::run(native::NativeRunRequest {
        plan: native_plan,
        ledger: &inputs.core.ledger,
        grant: native_grant,
        schedule: Some(&inputs.core.schedule),
    });
    let provenance = native_plan
        .admitted
        .iter()
        .map(|admitted| LegProvenance {
            obligation_index: admitted.leg.obligation_index,
            tool: admitted.leg.tool,
            kind: LegProvenanceKind::Ran,
            original_run_ref: None,
            identity_hash: None,
            record_digest: None,
            producer_id: None,
        })
        .collect();
    JoinRunResult {
        counters: run_join::JoinCounters {
            invoked_legs: native_plan.admitted.len(),
            invoked_processes: result.total_invoke_processes,
            ..Default::default()
        },
        result,
        provenance,
    }
}

fn rights(grant: &super::super::Grant, executable_digest: &str) -> Option<LeaseRights> {
    let permissions = &grant.spec.permissions;
    LeaseRights::new(
        60_000,
        RunnerIsolation::HostBounded,
        &run_reuse::trusted_digest(&[
            "caller-rights",
            &grant.grant_id,
            executable_digest,
            &grant.spec.runner.version,
            &permissions.native.to_string(),
            &permissions.external.to_string(),
        ]),
    )
}

fn producer(grant: &super::super::Grant, executable_digest: &str) -> run_store::ProducerBinding {
    let policy_digest = run_reuse::trusted_digest(&[
        "caller-policy",
        &grant.grant_id,
        executable_digest,
        &grant.spec.runner.version,
    ]);
    let original_run_digest =
        run_reuse::trusted_digest(&["caller-original-run", &grant.grant_id, executable_digest]);
    let original_run_ref = format!("run:caller-{}", &grant.grant_id[..16]);
    run_reuse::producer_binding(
        "shadow-native-ruff",
        PolicySource::Caller,
        &policy_digest,
        &original_run_digest,
        &original_run_ref,
    )
}

/// Wrap a cold-assembled `ActualView` into the separate versioned opt-in
/// report with explicit per-action provenance and true invocation counts.
pub(super) fn wrap_report(
    report: &plan::PlanReport,
    actual: &ActualView,
    join: Option<&JoinRunResult>,
    indices: &BTreeMap<String, usize>,
    state_root: &Path,
) -> VerificationReport {
    let provenance = build_provenance(report, actual, join, indices);
    let boundary = actual.boundary;
    let grant_id = actual.grant_id.clone();
    VerificationReport {
        schema: VERIFICATION_SCHEMA.to_string(),
        plan_id: report.plan_id.clone(),
        boundary,
        candidate: report.candidate.clone(),
        plan: report.plan.clone(),
        actual: VerificationActualView {
            schema: VERIFICATION_ACTUAL_SCHEMA.to_string(),
            grant_id,
            status: actual.status,
            boundary,
            base_oid: actual.base_oid.clone(),
            head_oid: actual.head_oid.clone(),
            authority: actual.authority.clone(),
            runner: actual.runner.clone(),
            executed: actual.executed.clone(),
            findings: actual.findings.clone(),
            required_incomplete: actual.required_incomplete.clone(),
            reasons: actual.reasons.clone(),
            verification_state: VerificationStateView {
                enabled: true,
                state_root: state_root.to_string_lossy().to_string(),
                identity_version: RUN_IDENTITY_VERSION,
                record_schema_version: RUN_STORE_SCHEMA_VERSION,
            },
            provenance,
        },
    }
}

fn build_provenance(
    report: &plan::PlanReport,
    actual: &ActualView,
    join: Option<&JoinRunResult>,
    indices: &BTreeMap<String, usize>,
) -> Vec<LegProvenanceView> {
    let by_index: BTreeMap<usize, String> = indices
        .iter()
        .map(|(action_id, index)| (*index, action_id.clone()))
        .collect();
    if actual.executed.is_empty() && actual.status == plan::ExecutionStatus::Incomplete {
        return report
            .plan
            .actions
            .iter()
            .filter(|row| row.required && row.action == plan::ActionKind::Run)
            .map(|row| LegProvenanceView {
                action_id: row.action_id.clone(),
                tool: row.tool.clone(),
                origin: LegOrigin::MissGap,
                original_run_ref: None,
                identity_hash: None,
                record_digest: None,
                invoked_processes: 0,
                detail: "execution_not_attempted".to_string(),
            })
            .collect();
    }
    if let Some(join) = join
        && join.result.observations.is_empty()
    {
        let detail = join
            .result
            .gaps
            .first()
            .map(|gap| gap.detail.clone())
            .unwrap_or_else(|| "measurement_gap".to_string());
        return actual
            .executed
            .iter()
            .map(|row| LegProvenanceView {
                action_id: row.action_id.clone(),
                tool: row.tool.clone(),
                origin: LegOrigin::MissGap,
                original_run_ref: None,
                identity_hash: None,
                record_digest: None,
                invoked_processes: 0,
                detail: detail.clone(),
            })
            .collect();
    }
    let Some(join) = join else {
        return actual
            .executed
            .iter()
            .map(|row| LegProvenanceView {
                action_id: row.action_id.clone(),
                tool: row.tool.clone(),
                origin: LegOrigin::Ran,
                original_run_ref: None,
                identity_hash: None,
                record_digest: None,
                invoked_processes: 0,
                detail: "cold_only".to_string(),
            })
            .collect();
    };
    let mut rows = Vec::new();
    for entry in &join.provenance {
        let Some(action_id) = by_index.get(&entry.obligation_index) else {
            continue;
        };
        let origin = match entry.kind {
            LegProvenanceKind::Ran => LegOrigin::Ran,
            LegProvenanceKind::Reused => LegOrigin::Reused,
            LegProvenanceKind::Joined => LegOrigin::Joined,
        };
        let invoked_processes = if origin == LegOrigin::Ran {
            join.counters.invoked_processes
        } else {
            0
        };
        rows.push(LegProvenanceView {
            action_id: action_id.clone(),
            tool: format!("{:?}", entry.tool),
            origin,
            original_run_ref: entry.original_run_ref.clone(),
            identity_hash: entry.identity_hash.clone(),
            record_digest: entry.record_digest.clone(),
            invoked_processes,
            detail: match origin {
                LegOrigin::Ran => "measured_cold".to_string(),
                LegOrigin::Reused => "reused_exact_record".to_string(),
                LegOrigin::Joined => "joined_in_flight_run".to_string(),
                LegOrigin::MissGap => "measurement_gap".to_string(),
            },
        });
    }
    rows
}
