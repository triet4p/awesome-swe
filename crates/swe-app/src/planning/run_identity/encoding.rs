//! Deterministic versioned canonical encoding of typed axis values.

use crate::planning::obligations::{LedgerIdentity, Provenanced};
use crate::planning::schedule::{BoundaryStamp, SnapshotIdentity};

use super::types::AxisValue;

fn q(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn opt_q(value: Option<&str>) -> String {
    value.map(q).unwrap_or_else(|| "null".to_string())
}

fn provenanced<T: std::fmt::Debug>(value: &Option<Provenanced<T>>) -> String {
    match value {
        Some(item) => format!(
            "{}:{}",
            q(&format!("{:?}", item.source)),
            q(&format!("{:?}", item.value))
        ),
        None => "null".to_string(),
    }
}

pub(super) fn encode_ledger_identity(identity: &LedgerIdentity) -> String {
    format!(
        "repository={} worktree={} view={} base={} head={} scope_ref={} work_id={} attempt_id={}",
        provenanced(&identity.repository),
        provenanced(&identity.worktree),
        provenanced(&identity.view),
        provenanced(&identity.base),
        provenanced(&identity.head),
        provenanced(&identity.scope_ref),
        opt_q(identity.work_id.as_ref().map(|v| v.0.as_str())),
        opt_q(identity.attempt_id.as_ref().map(|v| v.0.as_str())),
    )
}

fn encode_snapshot(identity: &SnapshotIdentity) -> String {
    format!(
        "generation={} state={:?} head_ref={} head_oid={} index_oid={} digest={} read_scope={:?} unavailable_reason={}",
        identity.generation,
        identity.state,
        opt_q(identity.head_ref.as_deref()),
        opt_q(identity.head_oid.as_deref()),
        opt_q(identity.index_oid.as_deref()),
        opt_q(identity.digest.as_deref()),
        identity.read_scope,
        opt_q(identity.unavailable_reason.as_deref()),
    )
}

fn encode_boundary(stamp: &BoundaryStamp) -> String {
    let snapshot = stamp
        .snapshot
        .as_ref()
        .map(|snap| encode_snapshot(&snap.identity))
        .unwrap_or_else(|| "null".to_string());
    let batch_key = stamp
        .identity
        .batch_key
        .as_ref()
        .map(|key| {
            format!(
                "{}|{}|{:?}|{}",
                q(&key.context_id),
                q(&key.worktree_id),
                key.view,
                key.generation
            )
        })
        .unwrap_or_else(|| "null".to_string());
    format!(
        "sequence={} label={} kind={:?} new_trigger={} policy_revision={} toolchain_revision={} ledger={} batch_key={} batch={:?} snapshot={}",
        stamp.id.sequence,
        q(&stamp.id.label),
        stamp.kind,
        stamp.new_trigger,
        q(&stamp.policy_revision),
        q(&stamp.toolchain_revision),
        encode_ledger_identity(&stamp.identity.ledger),
        batch_key,
        stamp.identity.batch,
        snapshot,
    )
}

pub(super) fn encode_value(value: &AxisValue) -> String {
    match value {
        AxisValue::Candidate(candidate) => format!(
            "base={} head={} view={}",
            q(&candidate.base.0),
            q(&candidate.head.0),
            q(&candidate.view.0)
        ),
        AxisValue::RepoWorktree(axis) => format!(
            "{} grant_source={:?} policy_source={:?}",
            encode_ledger_identity(&axis.ledger_identity),
            axis.grant_source,
            axis.policy_source
        ),
        AxisValue::Boundary(stamp) => encode_boundary(stamp),
        AxisValue::Dependencies(axis) => format!(
            "config={:?} argv={:?} config_digest={} type_root={} version={:?}",
            axis.config,
            axis.argv,
            q(&axis.config_contract_digest),
            opt_q(axis.declared_type_root.as_deref()),
            axis.version_contract
        ),
        AxisValue::Paths(axis) => format!(
            "cwd_binding={:?} cwd={} tool_root={} scratch_root={} selection={:?}",
            axis.cwd_binding,
            q(&axis.cwd.to_string_lossy()),
            q(&axis.tool_root.to_string_lossy()),
            q(&axis.scratch_root.to_string_lossy()),
            axis.selection
        ),
        AxisValue::ExecutionMode(axis) => format!(
            "side={:?} config={:?} env={:?} cwd={:?} argv={:?}",
            axis.side, axis.config, axis.env, axis.cwd, axis.argv
        ),
        AxisValue::Tool(axis) => format!(
            "tool={:?} selection={:?} executable={} digest={}",
            axis.tool,
            axis.selection,
            q(&axis.executable),
            q(&axis.executable_digest)
        ),
        AxisValue::Runtime(axis) => format!(
            "observed_version={} runtime_digest={}",
            q(&axis.observed_version),
            q(&axis.runtime_digest)
        ),
        AxisValue::Environment(axis) => format!(
            "env={:?} env_digest={}",
            axis.env,
            q(&axis.env_contract_digest)
        ),
        AxisValue::Runner(axis) => format!(
            "runner_version={} toolchain_revision={} policy_revision={}",
            q(&axis.runner_version),
            q(&axis.toolchain_revision),
            q(&axis.policy_revision)
        ),
        AxisValue::Policy(policy) => format!(
            "source={:?} tool={:?} selection={:?} version={:?} config={:?} env={:?} cwd={:?} argv={:?} timeout_millis={} max_output_bytes={}",
            policy.source,
            policy.tool,
            policy.selection,
            policy.version,
            policy.config,
            policy.env,
            policy.cwd,
            policy.argv,
            policy.output_bound.timeout_millis,
            policy.output_bound.max_output_bytes
        ),
        AxisValue::Permit(axis) => format!(
            "execution_owner={} policy_revision={} toolchain_revision={} invocation_owner={} invocation_policy_revision={} invocation_toolchain_revision={} permitted_tools={:?}",
            q(&axis.execution.owner),
            q(&axis.execution.policy_revision),
            q(&axis.execution.toolchain_revision),
            q(&axis.invocation.owner),
            q(&axis.invocation.policy_revision),
            q(&axis.invocation.toolchain_revision),
            axis.invocation.permitted_tools
        ),
        AxisValue::Isolation(axis) => format!(
            "isolation={:?} trusted_root_separated={}",
            axis.isolation, axis.trusted_root_separated
        ),
        AxisValue::Stage(stage) => format!("stage={}", stage.as_str()),
        AxisValue::Target(axis) => format!(
            "obligation_index={} requested={} accepted={} actual={} unsupported={} files_analyzed={:?}",
            axis.obligation_index,
            serde_json::to_string(&axis.requested_actual.requested).unwrap_or_default(),
            serde_json::to_string(&axis.requested_actual.accepted).unwrap_or_default(),
            serde_json::to_string(&axis.requested_actual.actual).unwrap_or_default(),
            serde_json::to_string(&axis.requested_actual.unsupported).unwrap_or_default(),
            axis.files_analyzed
        ),
        AxisValue::Coverage(axis) => format!(
            "status={:?} native_coverage={:?} internal_coverage={:?} failure_phase={:?}",
            axis.status, axis.native_coverage, axis.internal_coverage, axis.failure_phase
        ),
        AxisValue::Freshness(axis) => format!(
            "boundary={} snapshot={} generation={:?}",
            axis.boundary
                .as_ref()
                .map(encode_boundary)
                .unwrap_or_else(|| "null".to_string()),
            axis.snapshot
                .as_ref()
                .map(encode_snapshot)
                .unwrap_or_else(|| "null".to_string()),
            axis.generation
        ),
        AxisValue::NotApplicable(reason) => format!("not_applicable={}", reason.as_str()),
    }
}
