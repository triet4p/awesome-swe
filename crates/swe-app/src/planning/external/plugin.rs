//! Bounded execution of one trusted base-bundle plugin turn.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use swe_model::RunStatus;
use swe_policy::scope::glob_matches;
use swe_verifier::wire::{PluginFileInfo, parse_result};

use super::bundle::{
    HeadView, load_trusted_bundle, offered_from_diff, run_bounded_stdin, scrubbed_env,
};
use super::types::{
    ContractGranularity, DelegateProfile, ExternalContract, ExternalCoverage, ExternalFailurePhase,
    ExternalGap, ExternalGapReason, ExternalObservation, ExternalPhases, ExternalRunRequest,
    ExternalStatus, LegDecision, OfferedFiles,
};
use super::{
    changed_files, elapsed_micros, failure_from_reasons, incomplete_observation, map_finding,
    permitted_entry,
};
use crate::planning::internal::BoundCandidate;
use crate::protected_inputs::plugin_lifecycle::{
    build_context, declared_rule, evaluate_turn, expected_paths as v1_expected_paths, lang_of,
    python_imports, sha256_hex,
};
use crate::protected_inputs::plugin_spawn::TurnOutcome;

pub(super) fn execute_plugin(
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
                    ExternalFailurePhase::OutputBound => ExternalGapReason::OutputBound,
                    ExternalFailurePhase::Parse => ExternalGapReason::WireParseFailed,
                    ExternalFailurePhase::Coverage => ExternalGapReason::CoverageInvalid,
                    ExternalFailurePhase::Isolation => {
                        ExternalGapReason::MandatoryIsolationRequired
                    }
                    _ => ExternalGapReason::TrustedBundleInvalid,
                },
                detail: reason,
            }],
        )
    };

    if contract.delegate != DelegateProfile::HostBoundTrusted {
        return failure(
            ExternalFailurePhase::Isolation,
            "cwd/config/delegate can execute head code without mandatory isolation".into(),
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

    let context_started = Instant::now();
    let trusted = match load_trusted_bundle(
        &grant.fixture_root,
        contract,
        &permitted,
        &grant.scratch_root,
    ) {
        Ok(trusted) => trusted,
        Err(detail) => {
            return failure(
                ExternalFailurePhase::Admission,
                format!("trusted bundle refused: {detail}"),
                ExternalPhases::default(),
            );
        }
    };
    let mut declared = Vec::new();
    for rule in &trusted.bundle.rules {
        match declared_rule(&trusted.bundle, rule) {
            Ok(Some(decl)) => declared.push(decl),
            Ok(None) => {}
            Err(reason) => {
                return failure(
                    ExternalFailurePhase::Admission,
                    reason,
                    ExternalPhases::default(),
                );
            }
        }
    }
    if declared.is_empty() {
        return failure(
            ExternalFailurePhase::Admission,
            "trusted bundle declares no active rules".into(),
            ExternalPhases::default(),
        );
    }
    let (offered, offering_errors) =
        offered_from_diff(&grant.fixture_root, request.diff, &contract.applies, None);
    if !offering_errors.is_empty() {
        return failure(
            ExternalFailurePhase::Offering,
            offering_errors.join("; "),
            ExternalPhases::default(),
        );
    }
    let changed = changed_files(request.diff);
    let context = build_context(
        &grant.fixture_root,
        &contract.revision,
        &changed,
        &declared,
        &offered,
    );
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

    let coverage_offered =
        if contract.granularity == ContractGranularity::WholeTree || contract.empty_run_required {
            match whole_tree_domain(&head_view.root, contract) {
                Ok(domain) => domain,
                Err(detail) => {
                    return failure(ExternalFailurePhase::Offering, detail, phases);
                }
            }
        } else {
            offered
        };

    let input = match serde_json::to_string(&context) {
        Ok(input) => input,
        Err(err) => {
            return failure(
                ExternalFailurePhase::Parse,
                format!("cannot serialize plugin context: {err}"),
                phases,
            );
        }
    };
    let argv = trusted.bundle.resolved_command().to_vec();
    let Some((program, args)) = argv.split_first() else {
        return failure(
            ExternalFailurePhase::Start,
            "trusted plugin argv is empty".into(),
            phases,
        );
    };
    let envs = scrubbed_env(
        &grant.fixture_root,
        &grant.scratch_root,
        &head_view.root,
        &[],
    );
    let timeout = Duration::from_millis(contract.timeout_millis);
    let invoke_started = Instant::now();
    let spawned = run_bounded_stdin(
        Path::new(program),
        args,
        &head_view.root,
        &envs,
        timeout,
        contract.output_cap_bytes,
        input.as_bytes(),
    );
    phases.invoke_micros = elapsed_micros(invoke_started);
    phases.invoke_processes = 1;

    let turn = if let Some(spawn_failure) = &spawned.spawn_failure {
        return failure(
            ExternalFailurePhase::Start,
            format!("plugin could not start: {}", spawn_failure.message),
            phases,
        );
    } else if spawned.timed_out {
        return failure(
            ExternalFailurePhase::Timeout,
            format!("plugin exceeded its {} ms budget", contract.timeout_millis),
            phases,
        );
    } else {
        match spawned.exit_code {
            Some(0) => TurnOutcome::Result {
                parsed: parse_result(&String::from_utf8_lossy(&spawned.stdout)),
                stderr: String::from_utf8_lossy(&spawned.stderr).into_owned(),
            },
            code => TurnOutcome::Exited {
                code,
                stderr: String::from_utf8_lossy(&spawned.stderr).into_owned(),
            },
        }
    };
    let parse_started = Instant::now();
    let expected_map = v1_expected_paths(&declared, &coverage_offered);
    let mut parts = evaluate_turn(
        &trusted.bundle,
        &declared,
        &expected_map,
        &coverage_offered,
        turn,
    );
    if spawned.truncated {
        parts.reasons.push(format!(
            "external-output-bound: plugin output exceeded {} bytes",
            contract.output_cap_bytes
        ));
    }
    phases.parse_micros = elapsed_micros(parse_started);
    phases.probe_processes = 0;

    let completed_rules: BTreeSet<&str> = parts
        .runs
        .iter()
        .filter(|run| run.status == RunStatus::Completed)
        .map(|run| run.tool.as_str())
        .collect();
    let all_completed = declared
        .iter()
        .all(|rule| completed_rules.contains(rule.namespaced.as_str()));
    let coverage = if parts.reasons.is_empty() && all_completed && !spawned.truncated {
        ExternalCoverage::ExecutionDischarged
    } else {
        ExternalCoverage::NotDischarged
    };
    let findings: Vec<_> = parts
        .findings
        .iter()
        .map(|finding| map_finding(finding, leg.obligation_index, candidate))
        .collect();
    let status = if !findings.is_empty() {
        ExternalStatus::ObservedFinding
    } else if coverage.discharges_execution() {
        ExternalStatus::ObservedClean
    } else {
        ExternalStatus::Incomplete
    };
    let failure = (!parts.reasons.is_empty() || spawned.truncated || !all_completed)
        .then(|| failure_from_reasons(&parts.reasons, ExternalFailurePhase::Coverage));
    let gaps = failure
        .as_ref()
        .map(|failure| ExternalGap {
            obligation_index: leg.obligation_index,
            name: Some(leg.name.clone()),
            reason: match failure.phase {
                ExternalFailurePhase::Parse => ExternalGapReason::WireParseFailed,
                ExternalFailurePhase::OutputBound => ExternalGapReason::OutputBound,
                _ => ExternalGapReason::CoverageInvalid,
            },
            detail: failure.reason.clone(),
        })
        .into_iter()
        .collect();

    let observation = ExternalObservation {
        obligation_index: leg.obligation_index,
        name: leg.name.clone(),
        kind: leg.kind,
        candidate: candidate.clone(),
        status,
        coverage,
        findings,
        runs: parts.runs,
        counters: parts.counters,
        gate_results: Vec::new(),
        reasons: parts.reasons,
        phases,
        executable: Some(program.clone()),
        output_digest: None,
        output_truncated: spawned.truncated,
        failure,
    };
    (observation, gaps)
}

/// Whole-tree coverage domain derived from the materialized head tree (data
/// only): every file matching a declared rule's include/exclude patterns.
/// Context `files` stays the diff-offered set, while host coverage validation
/// checks completed runs against the whole-tree domain for whole-tree legs.
pub(super) fn whole_tree_domain(
    root: &Path,
    contract: &ExternalContract,
) -> Result<OfferedFiles, String> {
    let mut domain = OfferedFiles::new();
    collect_domain(root, root, contract, &mut domain)?;
    Ok(domain)
}

fn collect_domain(
    root: &Path,
    dir: &Path,
    contract: &ExternalContract,
    domain: &mut OfferedFiles,
) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|err| format!("external-whole-tree-unreadable: {}: {err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| {
            format!(
                "external-whole-tree-unreadable: entry in {}: {err}",
                dir.display()
            )
        })?;
        let path = entry.path();
        let kind = entry
            .file_type()
            .map_err(|err| format!("external-whole-tree-unreadable: {}: {err}", path.display()))?;
        if kind.is_dir() {
            collect_domain(root, &path, contract, domain)?;
            continue;
        }
        if !kind.is_file() {
            return Err(format!(
                "external-whole-tree-nonregular: {} is not a regular file",
                path.display()
            ));
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|err| format!("external-whole-tree-path: {err}"))?;
        let relative = relative
            .to_str()
            .ok_or_else(|| format!("external-whole-tree-path: {} is not UTF-8", path.display()))?
            .replace('\\', "/");
        let applies = contract.declared.iter().any(|rule| {
            rule.include
                .iter()
                .any(|pattern| glob_matches(pattern, &relative))
                && !rule
                    .exclude
                    .iter()
                    .any(|pattern| glob_matches(pattern, &relative))
        });
        if !applies {
            continue;
        }
        let content = fs::read(&path)
            .map_err(|err| format!("external-whole-tree-unreadable: {}: {err}", path.display()))?;
        let lang = lang_of(&relative);
        domain.insert(
            relative,
            PluginFileInfo {
                imports: if lang == "python" {
                    python_imports(&content)
                } else {
                    Vec::new()
                },
                lang,
                size: content.len() as u64,
                hash: sha256_hex(&content),
            },
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planning::external::types::{
        ContractGranularity, DeclaredRuleSpec, ExternalKind, ExternalSource,
    };

    fn contract() -> ExternalContract {
        ExternalContract {
            source: ExternalSource::BaseSnapshot,
            revision: "a".repeat(40),
            name: "diagram".into(),
            kind: ExternalKind::Plugin,
            granularity: ContractGranularity::WholeTree,
            empty_skip: None,
            empty_run_required: true,
            applies: vec!["docs/diagrams/**".into()],
            argv: vec!["python".into(), "checks.py".into()],
            declared: vec![DeclaredRuleSpec {
                namespaced: "local/diagram/DIAGRAM-001".into(),
                severity: "error".into(),
                required: true,
                include: vec!["docs/diagrams/**".into()],
                exclude: Vec::new(),
            }],
            delegate: DelegateProfile::HostBoundTrusted,
            timeout_millis: 1000,
            output_cap_bytes: 1024,
            contract_digest: "digest".into(),
        }
    }

    #[test]
    fn whole_tree_domain_enumeration_failure_is_not_an_empty_domain() {
        let missing = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.tmp")
            .join(format!("external-missing-domain-{}", std::process::id()));
        let err = whole_tree_domain(&missing, &contract())
            .expect_err("missing head view root must be an extraction error, not an empty domain");
        assert!(err.contains("external-whole-tree-unreadable"), "{err}");
    }
}
