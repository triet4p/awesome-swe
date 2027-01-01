//! Pure policy validation against caller/trusted execution facts.

use std::path::{Component, Path};

use swe_adapter::bounded::BoundedPolicy;
use swe_adapter::python::{PYRIGHT_VERSION, PYTEST_VERSION};

use super::types::{
    AdmissionGapReason, ArgvBinding, ConfigBinding, CwdBinding, EnvBinding, NativeGrant, NativeLeg,
    NativeTool, ToolPolicy, ToolSelection, VersionContract,
};

pub(super) fn validate_policy(
    policy: &ToolPolicy,
    grant: &NativeGrant,
    leg: &NativeLeg,
) -> Result<BoundedPolicy, (AdmissionGapReason, String)> {
    let fail = |reason, detail: &str| Err((reason, detail.to_string()));
    if !policy.source.is_trusted() {
        return fail(
            AdmissionGapReason::UntrustedPolicy,
            "tool policy source is not caller/trusted policy",
        );
    }
    if policy.tool != leg.tool {
        return fail(
            AdmissionGapReason::UnsupportedToolKind,
            "tool policy does not match the selected leg tool",
        );
    }
    if policy.config != ConfigBinding::AdapterIsolated {
        return fail(
            AdmissionGapReason::CandidateInfluencedConfig,
            "only the host-built isolated adapter config is admitted",
        );
    }
    if policy.env != EnvBinding::AdapterScrubbed {
        return fail(
            AdmissionGapReason::UnsupportedEnv,
            "only the adapter's scrubbed environment allowlist is admitted",
        );
    }
    if policy.cwd != CwdBinding::SnapshotRoot {
        return fail(
            AdmissionGapReason::UnsupportedCwd,
            "only snapshot-root cwd binding is admitted",
        );
    }
    if policy.argv != ArgvBinding::AdapterFixed {
        return fail(
            AdmissionGapReason::UnsupportedArgv,
            "only the adapter's fixed trusted argv is admitted; no shell or H argv",
        );
    }
    if !policy.output_bound.is_valid() {
        return fail(
            AdmissionGapReason::InvalidOutputBound,
            "timeout and output cap must be positive",
        );
    }
    validate_selection(&policy.selection, grant)?;
    validate_version(policy, leg.tool)?;
    validate_targets(leg)?;
    Ok(BoundedPolicy {
        timeout: std::time::Duration::from_millis(policy.output_bound.timeout_millis),
        output_cap_bytes: policy.output_bound.max_output_bytes,
    })
}

fn validate_selection(
    selection: &ToolSelection,
    grant: &NativeGrant,
) -> Result<(), (AdmissionGapReason, String)> {
    let fail = |reason: AdmissionGapReason, detail: &str| Err((reason, detail.to_string()));
    let check_in_root = |path: &Path| -> Result<(), (AdmissionGapReason, String)> {
        if !path.is_absolute() {
            return fail(
                AdmissionGapReason::UntrustedToolRoot,
                "tool path must be absolute",
            );
        }
        if !path.starts_with(&grant.tool_root) {
            return fail(
                AdmissionGapReason::UntrustedToolRoot,
                "tool path is outside the caller/trusted tool root",
            );
        }
        if path.starts_with(&grant.scratch_root) || path.starts_with(&grant.cwd) {
            return fail(
                AdmissionGapReason::UntrustedToolRoot,
                "tool path must not come from the candidate or scratch tree",
            );
        }
        Ok(())
    };
    match selection {
        ToolSelection::OrderedPath(entries) => {
            if entries.is_empty() {
                return fail(
                    AdmissionGapReason::MissingToolSelection,
                    "ordered PATH entries are empty",
                );
            }
            for entry in entries {
                check_in_root(entry)?;
            }
        }
        ToolSelection::Interpreter(interpreter) => check_in_root(interpreter)?,
    }
    Ok(())
}

fn validate_version(
    policy: &ToolPolicy,
    tool: NativeTool,
) -> Result<(), (AdmissionGapReason, String)> {
    if policy.version.is_empty() {
        return Err((
            AdmissionGapReason::VersionContractUnsupported,
            "version contract is empty".into(),
        ));
    }
    match (tool, &policy.version) {
        (NativeTool::PyrightTyped, VersionContract::Exact(version))
            if version == PYRIGHT_VERSION =>
        {
            Ok(())
        }
        (NativeTool::PytestTextCollection, VersionContract::Exact(version))
            if version == PYTEST_VERSION =>
        {
            Ok(())
        }
        (NativeTool::RuffLintFormat, VersionContract::Exact(_))
        | (NativeTool::RuffLintFormat, VersionContract::Minimum(_)) => Ok(()),
        _ => Err((
            AdmissionGapReason::VersionContractUnsupported,
            format!("{tool:?} requires an exact pinned version under the safe adapter profile"),
        )),
    }
}

fn validate_targets(leg: &NativeLeg) -> Result<(), (AdmissionGapReason, String)> {
    let fail = |reason, detail: &str| Err((reason, detail.to_string()));
    let safe_relative = |path: &str| -> bool {
        if path == "." {
            return true;
        }
        let candidate = Path::new(path);
        !candidate.as_os_str().is_empty()
            && candidate
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
    };
    match leg.tool {
        NativeTool::RuffLintFormat | NativeTool::PytestTextCollection => {
            if leg.requested.is_empty() {
                return fail(
                    AdmissionGapReason::InvalidTargets,
                    "requested targets are empty",
                );
            }
            for target in &leg.requested {
                if !safe_relative(target) {
                    return fail(
                        AdmissionGapReason::InvalidTargets,
                        "targets must be normalized relative snapshot paths",
                    );
                }
            }
            // Non-text targets are passed to the trusted adapter only so it can
            // report them as unsupported gaps; it stages `.txt` files alone and
            // never imports candidate code (see `map_collection_result`).
        }
        NativeTool::PyrightTyped => {
            let Some(root) = leg.type_root.as_deref() else {
                return fail(
                    AdmissionGapReason::MissingTypeRoot,
                    "Pyright requires a caller/trusted declared type root",
                );
            };
            if !safe_relative(root) {
                return fail(
                    AdmissionGapReason::InvalidTargets,
                    "type root must be a normalized relative snapshot path",
                );
            }
        }
    }
    Ok(())
}
