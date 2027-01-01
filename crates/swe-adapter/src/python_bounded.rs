//! Bounded, phase-separable native Python measurements for the planner.
//!
//! These entry points use the exact same trusted argv, host-built config,
//! staging, scrubbed environment, and pure output classifiers as the v1
//! adapters, but accept caller-owned `BoundedPolicy` timeout/output bounds and
//! separate probe, raw invoke, and parse so the planner can time each phase on
//! its own. Ordered-PATH resolution keeps the first-tool rule: only the first
//! candidate is probed, and a mismatch never falls through to a second tool.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::bounded::{BoundedOutput, BoundedPolicy, run_command_bounded};
use crate::python::{PyrightRun, PytestRun, PythonRun, pyright, pytest};
use crate::ruff::{
    self, ProbeFailure, RuffRunStatus, absolutize, classify_probe_output, path_to_repo_string,
    snippet,
};
use crate::ruff_format;

/// One Ruff executable resolved from the first ordered PATH entry and probed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedRuff {
    pub executable: PathBuf,
    pub version: String,
}

/// One Pyright executable resolved from the first ordered PATH entry and probed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedPyright {
    pub executable: PathBuf,
    pub version: String,
}

/// Bounded raw outputs from one Ruff lint+format invoke, before decoding.
pub struct RawRuff {
    pub lint: BoundedOutput,
    pub format: BoundedOutput,
    pub root: PathBuf,
    pub target_strings: Vec<String>,
}

/// Bounded raw output from one Pyright typed invoke, before decoding.
pub struct RawPyright {
    pub output: BoundedOutput,
    pub root: PathBuf,
    pub type_root: String,
    pub policy: BoundedPolicy,
}

/// Bounded raw output from one pytest collection invoke, before decoding.
pub struct RawCollection {
    pub(crate) output: BoundedOutput,
    pub(crate) staging: pytest::Staging,
    pub(crate) scope: pytest::CollectionScope,
    pub(crate) version: String,
    pub(crate) policy: BoundedPolicy,
}

/// Exact host environment key allowlist copied after `env_clear` for every
/// bounded native probe and invoke. Only key names are published; values are
/// never persisted as execution contract metadata.
pub const SCRUBBED_ENV_KEYS: &[&str] =
    &["PATH", "HOME", "USERPROFILE", "SystemRoot", "TEMP", "TMP"];

fn scrubbed_command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command.env_clear();
    for key in SCRUBBED_ENV_KEYS {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.stdin(Stdio::null());
    command
}

fn probe_failure(
    output: &BoundedOutput,
    tool: &str,
    expected_version: &str,
    policy: &BoundedPolicy,
) -> Option<ProbeFailure> {
    if output.timed_out {
        return Some(ProbeFailure {
            status: RuffRunStatus::Failed,
            observed_version: None,
            reason: format!("{tool} version probe timed out; its process tree was killed"),
        });
    }
    if output.truncated {
        return Some(ProbeFailure {
            status: RuffRunStatus::Failed,
            observed_version: None,
            reason: format!(
                "{tool} version probe exceeded the caller output bound of {} bytes",
                policy.output_cap_bytes
            ),
        });
    }
    if let Some(err) = &output.start_error {
        return Some(ProbeFailure {
            status: if err.contains("No such file") {
                RuffRunStatus::MissingTool
            } else {
                RuffRunStatus::Failed
            },
            observed_version: None,
            reason: format!(
                "{tool} probe for pinned version {expected_version} could not start: {err}"
            ),
        });
    }
    None
}

/// Probe exactly the first Ruff candidate in ordered `entries`.
pub fn probe_ruff(
    entries: &[PathBuf],
    expected_version: &str,
    policy: &BoundedPolicy,
) -> Result<ProbedRuff, ProbeFailure> {
    if expected_version.trim().is_empty() {
        return Err(ProbeFailure {
            status: RuffRunStatus::Failed,
            observed_version: None,
            reason: "expected Ruff version is empty".to_string(),
        });
    }
    let Some(executable) = ruff::resolve_in(entries) else {
        return Err(ProbeFailure {
            status: RuffRunStatus::MissingTool,
            observed_version: None,
            reason: format!("pinned Ruff {expected_version} not found in the ordered tool root"),
        });
    };
    let output = run_command_bounded(scrubbed_command(&executable).arg("--version"), policy);
    if let Some(failure) = probe_failure(&output, "Ruff", expected_version, policy) {
        return Err(failure);
    }
    let version = classify_probe_output(
        expected_version,
        output.exit_code,
        &output.stdout,
        &output.stderr,
    )?;
    Ok(ProbedRuff {
        executable,
        version,
    })
}

fn failed_python_run(reason: String, targets: Vec<String>) -> PythonRun {
    PythonRun {
        lint: ruff::failed(RuffRunStatus::Failed, None, targets.clone(), reason.clone()),
        format: ruff_format::failed_format_run(RuffRunStatus::Failed, None, targets, reason),
    }
}

/// Invoke Ruff lint and format with the probed executable; no output decoding.
#[allow(clippy::result_large_err)]
pub fn execute_ruff_probed_raw(
    probed: &ProbedRuff,
    snapshot_root: &Path,
    targets: &[PathBuf],
    policy: &BoundedPolicy,
) -> Result<RawRuff, PythonRun> {
    let target_strings =
        ruff::validate_targets(targets).map_err(|reason| failed_python_run(reason, Vec::new()))?;
    let root = absolutize(snapshot_root);
    let lint = run_command_bounded(
        &mut crate::bounded::ruff_check_command(&probed.executable, &root, targets),
        policy,
    );
    let format = run_command_bounded(
        &mut ruff_format::format_command(&probed.executable, &root, targets),
        policy,
    );
    Ok(RawRuff {
        lint,
        format,
        root,
        target_strings,
    })
}

fn check_output(output: &BoundedOutput, tool: &str, policy: &BoundedPolicy) -> Option<String> {
    if output.timed_out {
        return Some(format!(
            "{tool} timed out; its process tree was killed; expected 0 or 1"
        ));
    }
    if output.truncated {
        return Some(format!(
            "{tool} exceeded the caller output bound of {} bytes",
            policy.output_cap_bytes
        ));
    }
    if let Some(err) = &output.start_error {
        return Some(format!("could not start {tool}: {err}"));
    }
    None
}

/// Decode one bounded Ruff invoke through the v1 adapter's pure evaluators.
/// A failed format output never discards an already completed lint leg.
pub fn parse_ruff_probed(probed: &ProbedRuff, raw: &RawRuff, policy: &BoundedPolicy) -> PythonRun {
    if let Some(reason) = check_output(&raw.lint, "Ruff check", policy) {
        return failed_python_run(reason, raw.target_strings.clone());
    }
    let lint = ruff::evaluate_check_output(
        raw.lint.exit_code,
        &raw.lint.stdout,
        &raw.lint.stderr,
        &raw.root,
        &raw.target_strings,
        probed.version.clone(),
    );
    let format = if let Some(reason) = check_output(&raw.format, "Ruff format check", policy) {
        ruff_format::failed_format_run(
            RuffRunStatus::Failed,
            Some(probed.version.clone()),
            raw.target_strings.clone(),
            reason,
        )
    } else {
        ruff_format::evaluate_format_output(
            raw.format.exit_code,
            &raw.format.stdout,
            &raw.format.stderr,
            &raw.root,
            &raw.target_strings,
            probed.version.clone(),
        )
    };
    PythonRun { lint, format }
}

/// Probe exactly the first Pyright candidate in ordered `entries`.
pub fn probe_pyright(
    entries: &[PathBuf],
    expected_version: &str,
    policy: &BoundedPolicy,
) -> Result<ProbedPyright, ProbeFailure> {
    if expected_version.trim().is_empty() {
        return Err(ProbeFailure {
            status: RuffRunStatus::Failed,
            observed_version: None,
            reason: "expected Pyright version is empty".to_string(),
        });
    }
    let Some(executable) = pyright::resolve_pyright_in(entries) else {
        return Err(ProbeFailure {
            status: RuffRunStatus::MissingTool,
            observed_version: None,
            reason: format!("pinned Pyright {expected_version} not found in the ordered tool root"),
        });
    };
    let output = run_command_bounded(
        pyright::trusted_command(&executable).arg("--version"),
        policy,
    );
    if let Some(failure) = probe_failure(&output, "Pyright", expected_version, policy) {
        return Err(failure);
    }
    let version = pyright::classify_probe_output(
        expected_version,
        output.exit_code,
        &output.stdout,
        &output.stderr,
    )?;
    Ok(ProbedPyright {
        executable,
        version,
    })
}

/// Build the host Pyright config and invoke Pyright; no output decoding.
#[allow(clippy::result_large_err)]
pub fn execute_typed_probed_raw(
    probed: &ProbedPyright,
    snapshot_root: &Path,
    type_root: &Path,
    config_root: &Path,
    policy: &BoundedPolicy,
) -> Result<RawPyright, PyrightRun> {
    let fail = |reason: String, targets: Vec<String>| {
        pyright::failed(
            RuffRunStatus::Failed,
            Some(probed.version.clone()),
            targets,
            reason,
        )
    };
    let Some(type_root_string) = path_to_repo_string(type_root) else {
        return Err(fail(
            format!(
                "declared type root '{}' is not a normalized relative path",
                type_root.display()
            ),
            Vec::new(),
        ));
    };
    let root = absolutize(snapshot_root);
    let type_root_abs = root.join(&type_root_string);
    let config_dir = absolutize(config_root);
    if let Err(err) = fs::create_dir_all(&config_dir) {
        return Err(fail(
            format!(
                "could not create host Pyright config directory {}: {err}",
                config_dir.display()
            ),
            vec![type_root_string],
        ));
    }
    let Some(config_text) = pyright::host_config_json(&config_dir, &type_root_abs) else {
        return Err(fail(
            "host Pyright config and snapshot type root share no root".to_string(),
            vec![type_root_string],
        ));
    };
    if let Err(err) = fs::write(config_dir.join("pyrightconfig.json"), config_text) {
        return Err(fail(
            format!(
                "could not write host Pyright config {}: {err}",
                config_dir.display()
            ),
            vec![type_root_string],
        ));
    }
    let output = run_command_bounded(
        &mut pyright::typed_command(&probed.executable, &config_dir),
        policy,
    );
    Ok(RawPyright {
        output,
        root,
        type_root: type_root_string,
        policy: *policy,
    })
}

/// Decode one bounded Pyright invoke through the v1 adapter's pure evaluator.
pub fn parse_typed_probed(probed: &ProbedPyright, raw: &RawPyright) -> PyrightRun {
    let targets = vec![raw.type_root.clone()];
    if let Some(reason) = check_output(&raw.output, "Pyright check", &raw.policy) {
        return pyright::failed(
            RuffRunStatus::Failed,
            Some(probed.version.clone()),
            targets,
            reason,
        );
    }
    pyright::evaluate_typed_output(
        raw.output.exit_code,
        &raw.output.stdout,
        &raw.output.stderr,
        &raw.root,
        &raw.type_root,
        probed.version.clone(),
    )
}

/// Probe pinned pytest through the trusted collection launcher staged under
/// `staging_root`. No candidate file is read or imported by the probe.
pub fn probe_collection(
    interpreter: &Path,
    staging_root: &Path,
    expected_version: &str,
    policy: &BoundedPolicy,
) -> Result<String, ProbeFailure> {
    if expected_version.trim().is_empty() {
        return Err(ProbeFailure {
            status: RuffRunStatus::Failed,
            observed_version: None,
            reason: "expected pytest version is empty".to_string(),
        });
    }
    let staging = pytest::staging_paths(staging_root);
    if let Some(parent) = staging.launcher.parent()
        && let Err(err) = fs::create_dir_all(parent)
    {
        return Err(ProbeFailure {
            status: RuffRunStatus::Failed,
            observed_version: None,
            reason: format!("could not create pytest launcher directory: {err}"),
        });
    }
    if let Err(err) = fs::write(&staging.launcher, pytest::LAUNCHER_SOURCE) {
        return Err(ProbeFailure {
            status: RuffRunStatus::Failed,
            observed_version: None,
            reason: format!("could not write trusted pytest launcher: {err}"),
        });
    }
    let output = run_command_bounded(
        &mut pytest::launcher_probe_command(interpreter, &staging.launcher),
        policy,
    );
    if let Some(failure) = probe_failure(&output, "pytest", expected_version, policy) {
        return Err(failure);
    }
    pytest::classify_probe_output(
        expected_version,
        output.exit_code,
        &output.stdout,
        &output.stderr,
    )
}

/// Classify scope and stage allowed `.txt` files, then invoke the launcher.
/// No candidate `.py` is staged, imported, or executed.
#[allow(clippy::result_large_err)]
pub fn execute_collection_probed_raw(
    interpreter: &Path,
    version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
    staging_root: &Path,
    policy: &BoundedPolicy,
) -> Result<RawCollection, PytestRun> {
    let scope = match pytest::classify_scope(targets) {
        Ok(scope) => scope,
        Err(reason) => {
            let raw = pytest::CollectionScope {
                targets: targets
                    .iter()
                    .map(|target| target.display().to_string().replace('\\', "/"))
                    .collect(),
                collectible: Vec::new(),
                unsupported: Vec::new(),
            };
            return Err(pytest::failed(RuffRunStatus::Failed, None, &raw, reason));
        }
    };
    let staging = match pytest::prepare_staging(snapshot_root, staging_root, &scope.collectible) {
        Ok(staging) => staging,
        Err(reason) => {
            return Err(pytest::failed(
                RuffRunStatus::Failed,
                Some(version.to_string()),
                &scope,
                reason,
            ));
        }
    };
    let output = pytest::execute_collection_bounded_raw(interpreter, &staging, &scope, policy);
    Ok(RawCollection {
        output,
        staging,
        scope,
        version: version.to_string(),
        policy: *policy,
    })
}

/// Decode one bounded collection invoke, enforcing the caller payload cap.
pub fn parse_collection_probed(raw: &RawCollection) -> PytestRun {
    pytest::parse_collection_bounded(
        &raw.output,
        &raw.staging,
        &raw.scope,
        raw.version.clone(),
        &raw.policy,
    )
}

/// Snippet helper for caller-side diagnostics that use adapter text shaping.
pub fn describe_probe_failure(failure: &ProbeFailure) -> String {
    format!("{}: {}", failure.status.as_str(), snippet(&failure.reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn completed_lint_output(root: &Path) -> BoundedOutput {
        let filename = root
            .join("provider.py")
            .display()
            .to_string()
            .replace('\\', "\\\\");
        let stdout = format!(
            "[{{\"code\":\"F401\",\"filename\":\"{filename}\",\"message\":\"`os` imported but unused\",\"location\":{{\"row\":1,\"column\":1}}}}]"
        );
        BoundedOutput {
            exit_code: Some(1),
            stdout: stdout.into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            start_error: None,
            truncated: false,
        }
    }

    #[test]
    fn failed_format_output_preserves_completed_lint_findings() {
        let root = std::env::temp_dir().join("aw-swe-ruff-format-failure-seam");
        let probed = ProbedRuff {
            executable: root.join("ruff.exe"),
            version: "0.11.13".into(),
        };
        let policy = BoundedPolicy {
            timeout: std::time::Duration::from_secs(10),
            output_cap_bytes: 64,
        };
        for format_failure in [
            BoundedOutput {
                exit_code: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
                timed_out: true,
                start_error: None,
                truncated: true,
            },
            BoundedOutput {
                exit_code: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
                timed_out: false,
                start_error: None,
                truncated: true,
            },
        ] {
            let raw = RawRuff {
                lint: completed_lint_output(&root),
                format: format_failure,
                root: root.clone(),
                target_strings: vec!["provider.py".into()],
            };
            let run = parse_ruff_probed(&probed, &raw, &policy);
            assert_eq!(run.lint.status, RuffRunStatus::Completed);
            assert_eq!(run.lint.targets, vec!["provider.py".to_string()]);
            assert_eq!(run.lint.diagnostics.len(), 1, "{:?}", run.lint.reason);
            assert_eq!(run.lint.diagnostics[0].code.as_deref(), Some("F401"));
            assert_eq!(run.lint.diagnostics[0].path, "provider.py");
            assert_eq!(run.format.status, RuffRunStatus::Failed);
            assert!(run.format.reason.is_some());
        }
    }
}
