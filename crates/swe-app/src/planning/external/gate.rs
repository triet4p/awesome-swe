//! Bounded execution of one declared gate from the base manifest only.

use std::path::Path;
use std::time::{Duration, Instant};

use swe_context::git::{self, SnapshotBlobKind};

use super::bundle::{
    HeadView, filtered_path, resolve_permitted_program, run_bounded_stdin, scrubbed_env,
    sha256_text,
};
use super::clause::prepare_gate_argv;
use super::git_read::GitReadMeter;
use super::types::{
    ExternalContract, ExternalCoverage, ExternalFailurePhase, ExternalGap, ExternalGapReason,
    ExternalObservation, ExternalPhases, ExternalRunRequest, ExternalStatus, LegDecision,
};
use super::{elapsed_micros, incomplete_observation, permitted_entry};
use crate::gates::{output_digest, parse_manifest as parse_gates_manifest};
use crate::planning::internal::BoundCandidate;

pub(super) fn execute_gate(
    leg: &LegDecision,
    contract: &ExternalContract,
    candidate: &BoundCandidate,
    executable: &Path,
    request: &ExternalRunRequest<'_>,
) -> (ExternalObservation, Vec<ExternalGap>) {
    let grant = request.grant;
    let failure = |phase: ExternalFailurePhase, reason: String, phases| {
        (
            incomplete_observation(leg, candidate, phase, reason.clone(), phases),
            vec![ExternalGap {
                obligation_index: leg.obligation_index,
                name: Some(leg.name.clone()),
                reason: match phase {
                    ExternalFailurePhase::Materialize => ExternalGapReason::MaterializeFailed,
                    ExternalFailurePhase::Start => ExternalGapReason::StartFailed,
                    ExternalFailurePhase::Timeout => ExternalGapReason::Timeout,
                    _ => ExternalGapReason::TrustedBundleInvalid,
                },
                detail: reason,
            }],
        )
    };

    let context_started = Instant::now();
    let manifest_bytes =
        match git::read_snapshot_blob_at_oid(&grant.fixture_root, &contract.revision, "gates.toml")
        {
            Ok(Some(blob)) if blob.kind == SnapshotBlobKind::Regular => blob.content,
            Ok(_) => {
                return failure(
                    ExternalFailurePhase::Admission,
                    "gates.toml absent at base".into(),
                    ExternalPhases::default(),
                );
            }
            Err(err) => {
                return failure(
                    ExternalFailurePhase::Admission,
                    err.to_string(),
                    ExternalPhases::default(),
                );
            }
        };
    if sha256_text(&manifest_bytes) != contract.contract_digest {
        return failure(
            ExternalFailurePhase::Admission,
            "base gates manifest differs from the bound contract digest".into(),
            ExternalPhases::default(),
        );
    }
    let text = String::from_utf8_lossy(&manifest_bytes);
    let defs = match parse_gates_manifest(&text) {
        Ok(defs) => defs,
        Err(err) => {
            return failure(
                ExternalFailurePhase::Admission,
                err,
                ExternalPhases::default(),
            );
        }
    };
    let Some(def) = defs.iter().find(|def| def.id == contract.name) else {
        return failure(
            ExternalFailurePhase::Admission,
            format!("declared gate {} absent from base manifest", contract.name),
            ExternalPhases::default(),
        );
    };
    if def.argv != contract.argv {
        return failure(
            ExternalFailurePhase::Admission,
            "base gate argv differs from the bound trusted contract argv".into(),
            ExternalPhases::default(),
        );
    }
    let permitted = match permitted_entry(contract, executable, grant, candidate) {
        Ok(entry) => entry,
        Err(detail) => {
            return failure(
                ExternalFailurePhase::Admission,
                detail,
                ExternalPhases::default(),
            );
        }
    };
    let mut phases = ExternalPhases {
        context_micros: elapsed_micros(context_started),
        ..ExternalPhases::default()
    };

    let materialize_started = Instant::now();
    let head_view =
        match HeadView::create(&grant.fixture_root, &grant.scratch_root, &request.diff.head) {
            Ok(view) => view,
            Err(detail) => {
                phases.materialize_micros = elapsed_micros(materialize_started);
                return failure(ExternalFailurePhase::Materialize, detail, phases);
            }
        };
    phases.materialize_micros = elapsed_micros(materialize_started);
    phases.materialize_calls = 1;
    phases.materialize_processes = head_view.stats.git_processes;
    phases.materialized_files = head_view.stats.files;

    let path_var = filtered_path(&grant.fixture_root, &grant.scratch_root, &head_view.root);
    let Some(arg0) = def.argv.first() else {
        return failure(
            ExternalFailurePhase::Start,
            "gate argv empty".into(),
            phases,
        );
    };
    let program = match resolve_permitted_program(
        arg0,
        &head_view.root,
        &grant.fixture_root,
        &grant.scratch_root,
        &permitted.executable,
        path_var.as_os_str(),
    ) {
        Ok(program) => program,
        Err(detail) => return failure(ExternalFailurePhase::Start, detail, phases),
    };
    let (mut args, _argv_scratch) = match prepare_gate_argv(
        &grant.fixture_root,
        &contract.revision,
        &def.argv,
        &grant.scratch_root,
        &GitReadMeter::new(),
    ) {
        Ok(prepared) => prepared,
        Err(detail) => return failure(ExternalFailurePhase::Isolation, detail, phases),
    };
    // Python's -I implies -E/-s/-P: PYTHON* vars are ignored and neither cwd
    // nor the script directory enters sys.path. scrubbed_env also strips those
    // vars before spawn so no head-view module can shadow base or stdlib code.
    let is_python = program
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().starts_with("python"));
    if is_python && !args.iter().any(|arg| arg == "-I") {
        args.insert(0, "-I".to_string());
    }
    let envs = scrubbed_env(
        &grant.fixture_root,
        &grant.scratch_root,
        &head_view.root,
        &def.env,
    );
    let started = Instant::now();
    let spawned = run_bounded_stdin(
        &program,
        &args,
        &head_view.root,
        &envs,
        Duration::from_millis(contract.timeout_millis),
        contract.output_cap_bytes,
        &[],
    );
    phases.invoke_micros = elapsed_micros(started);
    phases.invoke_processes = 1;
    let digest = output_digest(
        &spawned.stdout,
        &spawned.stderr,
        std::slice::from_ref(&head_view.root),
    );

    let (status, reason_code, reason) = if let Some(spawn_failure) = &spawned.spawn_failure {
        (
            "incomplete",
            if spawn_failure.not_found {
                "missing_binary"
            } else {
                "spawn_failed"
            },
            Some(format!(
                "gate program could not start: {}",
                spawn_failure.message
            )),
        )
    } else if spawned.timed_out {
        (
            "incomplete",
            "timeout",
            Some(format!(
                "gate timed out after {} ms",
                contract.timeout_millis
            )),
        )
    } else if spawned.truncated {
        (
            "incomplete",
            "output_truncated",
            Some(format!(
                "gate output exceeded {} bytes",
                contract.output_cap_bytes
            )),
        )
    } else {
        match spawned.exit_code {
            Some(code) if def.expect_exit.contains(&code) => ("pass", "ok", None),
            Some(1) => ("failed", "exit_failed", None),
            other => (
                "incomplete",
                "unclassified_exit",
                Some(format!("gate exit {other:?} is not classified")),
            ),
        }
    };
    let gate_result = swe_model::GateResult {
        id: def.id.clone(),
        status: status.to_string(),
        exit: spawned.exit_code,
        reason_code: reason_code.to_string(),
        output_sha256: Some(digest.clone()),
        output_truncated: spawned.truncated,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    };
    let external_status = match status {
        "pass" => ExternalStatus::ObservedClean,
        "failed" => ExternalStatus::Blocked,
        _ => ExternalStatus::Incomplete,
    };
    let coverage = if status == "incomplete" || spawned.truncated {
        ExternalCoverage::NotDischarged
    } else {
        ExternalCoverage::ExecutionDischarged
    };
    let failure = reason.as_ref().map(|detail| super::types::ExternalFailure {
        phase: match reason_code {
            "timeout" => ExternalFailurePhase::Timeout,
            "output_truncated" => ExternalFailurePhase::OutputBound,
            "missing_binary" | "spawn_failed" => ExternalFailurePhase::Start,
            _ => ExternalFailurePhase::Coverage,
        },
        reason: detail.clone(),
    });
    let gaps = failure
        .as_ref()
        .map(|failure| ExternalGap {
            obligation_index: leg.obligation_index,
            name: Some(leg.name.clone()),
            reason: match failure.phase {
                ExternalFailurePhase::Timeout => ExternalGapReason::Timeout,
                ExternalFailurePhase::Start => ExternalGapReason::StartFailed,
                ExternalFailurePhase::OutputBound => ExternalGapReason::OutputBound,
                _ => ExternalGapReason::CoverageInvalid,
            },
            detail: failure.reason.clone(),
        })
        .into_iter()
        .collect();
    (
        ExternalObservation {
            obligation_index: leg.obligation_index,
            name: leg.name.clone(),
            kind: leg.kind,
            candidate: candidate.clone(),
            status: external_status,
            coverage,
            findings: Vec::new(),
            runs: Vec::new(),
            counters: Vec::new(),
            gate_results: vec![gate_result],
            reasons: reason.into_iter().collect(),
            phases,
            executable: Some(program.to_string_lossy().into_owned()),
            output_digest: Some(digest),
            output_truncated: spawned.truncated,
            failure,
        },
        gaps,
    )
}
