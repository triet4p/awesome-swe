//! Python checks coordinated over probed native executables.
//!
//! The Ruff executable is resolved once per call and probed against
//! the expected pin; the same executable and observed version then
//! drive the lint run ([`crate::ruff`], selecting exactly
//! [`crate::ruff::RUFF_RULES`]) and the read-only format check
//! ([`crate::ruff_format`]). When resolution or probing fails, no
//! lint or format process is started: both sub-runs report the probe
//! outcome. The format sub-run claims no lint rules. This module
//! only dispatches and pairs the native results; it never decides
//! the caller's process exit.
//!
//! The typed check is coordinated separately, over a declared
//! type root rather than the Ruff targets: [`run_typed`] and its
//! variants resolve and probe the pinned Pyright executable once
//! and run it with a host-built config over that type root (see
//! [`pyright`]). The Ruff entry points above are unchanged and do
//! not claim a type result.
//!
//! Text collection is coordinated separately again, over
//! requested text files rather than a type root:
//! [`run_collection`] and its variants drive the pinned pytest
//! through the interpreter named by `AW_SWE_PYTHON`, staging
//! only regular text files for native doctest collection (see
//! [`pytest`]). Module paths that would need candidate import
//! to collect are reported by that run as unsupported gaps.

#[path = "pyright.rs"]
pub mod pyright;

pub use pyright::{PYRIGHT_VERSION, PyrightDiagnostic, PyrightRun};

#[path = "pytest.rs"]
pub mod pytest;

#[path = "python_bounded.rs"]
pub mod bounded;

pub use pytest::{PYTEST_VERSION, PytestRun};

use std::env;
use std::path::{Path, PathBuf};

use crate::ruff::{
    ProbeFailure, RUFF_VERSION, RuffRun, RuffRunStatus, executable_name, execute_check,
    probe_executable, resolve_in, validate_targets,
};
use crate::ruff_format::{RuffFormatRun, execute_format_check, failed_format_run};

/// The paired Ruff lint and format outcomes of one Python check
/// over the same targets, from one probed executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonRun {
    pub lint: RuffRun,
    pub format: RuffFormatRun,
}

impl PythonRun {
    /// Both sub-runs completed (format drift still completes).
    pub fn is_completed(&self) -> bool {
        self.lint.is_completed() && self.format.is_completed()
    }
}

fn path_entries() -> Vec<PathBuf> {
    env::var_os("PATH")
        .map(|value| env::split_paths(&value).collect())
        .unwrap_or_default()
}

fn failed_lint(
    status: RuffRunStatus,
    version: Option<String>,
    targets: Vec<String>,
    reason: String,
) -> RuffRun {
    RuffRun {
        status,
        version,
        native_exit: None,
        targets,
        diagnostics: Vec::new(),
        reason: Some(reason),
    }
}

/// Run lint and format over `targets` (relative to `snapshot_root`)
/// against the embedded pinned version, resolved from `PATH`.
pub fn run(snapshot_root: &Path, targets: &[PathBuf]) -> PythonRun {
    run_core(&path_entries(), RUFF_VERSION, snapshot_root, targets)
}

/// [`run`] over an explicit list of `PATH` entries instead of the
/// process `PATH`, against the embedded pinned version.
pub fn run_with_path_entries(
    entries: &[PathBuf],
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> PythonRun {
    run_core(entries, RUFF_VERSION, snapshot_root, targets)
}

/// [`run`] against a caller-supplied expected version instead of
/// the embedded pin, resolved from the process `PATH`.
pub fn run_with_expected_version(
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> PythonRun {
    run_core(&path_entries(), expected_version, snapshot_root, targets)
}

/// [`run_with_path_entries`] against a caller-supplied expected
/// version instead of the embedded pin.
pub fn run_with_path_entries_and_expected_version(
    entries: &[PathBuf],
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> PythonRun {
    run_core(entries, expected_version, snapshot_root, targets)
}

/// Run the Pyright type check over `type_root` (relative to
/// `snapshot_root`), writing the host-built config into
/// `config_root`, against the embedded pinned version, resolved
/// from `PATH`.
pub fn run_typed(snapshot_root: &Path, type_root: &Path, config_root: &Path) -> PyrightRun {
    pyright::run_typed_core(
        &path_entries(),
        pyright::PYRIGHT_VERSION,
        snapshot_root,
        type_root,
        config_root,
    )
}

/// [`run_typed`] over an explicit list of `PATH` entries instead
/// of the process `PATH`, against the embedded pinned version.
pub fn run_typed_with_path_entries(
    entries: &[PathBuf],
    snapshot_root: &Path,
    type_root: &Path,
    config_root: &Path,
) -> PyrightRun {
    pyright::run_typed_core(
        entries,
        pyright::PYRIGHT_VERSION,
        snapshot_root,
        type_root,
        config_root,
    )
}

/// [`run_typed`] against a caller-supplied expected version
/// instead of the embedded pin, resolved from the process `PATH`.
pub fn run_typed_with_expected_version(
    expected_version: &str,
    snapshot_root: &Path,
    type_root: &Path,
    config_root: &Path,
) -> PyrightRun {
    pyright::run_typed_core(
        &path_entries(),
        expected_version,
        snapshot_root,
        type_root,
        config_root,
    )
}

/// [`run_typed_with_path_entries`] against a caller-supplied
/// expected version instead of the embedded pin.
pub fn run_typed_with_path_entries_and_expected_version(
    entries: &[PathBuf],
    expected_version: &str,
    snapshot_root: &Path,
    type_root: &Path,
    config_root: &Path,
) -> PyrightRun {
    pyright::run_typed_core(
        entries,
        expected_version,
        snapshot_root,
        type_root,
        config_root,
    )
}
/// Run native pytest text collection over `targets` (relative to
/// `snapshot_root`), staging copies under `staging_root` and
/// driving the embedded pinned pytest through the interpreter
/// named by the `AW_SWE_PYTHON` environment variable.
pub fn run_collection(snapshot_root: &Path, targets: &[PathBuf], staging_root: &Path) -> PytestRun {
    pytest::run_collection_core(
        env_interpreter().as_deref(),
        pytest::PYTEST_VERSION,
        snapshot_root,
        targets,
        staging_root,
    )
}

/// [`run_collection`] through an explicit interpreter instead of
/// the `AW_SWE_PYTHON` environment variable.
pub fn run_collection_with_interpreter(
    interpreter: &Path,
    snapshot_root: &Path,
    targets: &[PathBuf],
    staging_root: &Path,
) -> PytestRun {
    pytest::run_collection_core(
        Some(interpreter),
        pytest::PYTEST_VERSION,
        snapshot_root,
        targets,
        staging_root,
    )
}

/// [`run_collection`] against a caller-supplied expected version
/// instead of the embedded pin.
pub fn run_collection_with_expected_version(
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
    staging_root: &Path,
) -> PytestRun {
    pytest::run_collection_core(
        env_interpreter().as_deref(),
        expected_version,
        snapshot_root,
        targets,
        staging_root,
    )
}

/// [`run_collection_with_interpreter`] against a caller-supplied
/// expected version instead of the embedded pin.
pub fn run_collection_with_interpreter_and_expected_version(
    interpreter: &Path,
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
    staging_root: &Path,
) -> PytestRun {
    pytest::run_collection_core(
        Some(interpreter),
        expected_version,
        snapshot_root,
        targets,
        staging_root,
    )
}

/// The runner-provided interpreter named by `AW_SWE_PYTHON`, or
/// `None` when the variable is unset or empty.
fn env_interpreter() -> Option<PathBuf> {
    match env::var_os("AW_SWE_PYTHON") {
        Some(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => None,
    }
}
/// Ruff resolved and probed once; lint and format share both the
/// executable and the observed version, and nothing else runs.
struct ProbedRuff {
    executable: PathBuf,
    version: String,
}

fn probe_once(entries: &[PathBuf], expected_version: &str) -> Result<ProbedRuff, ProbeFailure> {
    let Some(executable) = resolve_in(entries) else {
        return Err(ProbeFailure {
            status: RuffRunStatus::MissingTool,
            observed_version: None,
            reason: format!(
                "pinned Ruff {expected_version} not found on PATH ({}); install it",
                executable_name()
            ),
        });
    };
    let version = probe_executable(&executable, expected_version)?;
    Ok(ProbedRuff {
        executable,
        version,
    })
}

fn run_core(
    entries: &[PathBuf],
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> PythonRun {
    let target_strings = match validate_targets(targets) {
        Ok(strings) => strings,
        Err(reason) => {
            return PythonRun {
                lint: failed_lint(RuffRunStatus::Failed, None, Vec::new(), reason.clone()),
                format: failed_format_run(RuffRunStatus::Failed, None, Vec::new(), reason),
            };
        }
    };
    if expected_version.trim().is_empty() {
        let reason = "expected Ruff version is empty; a Ruff run needs a pinned \
                      version to probe against"
            .to_string();
        return PythonRun {
            lint: failed_lint(
                RuffRunStatus::Failed,
                None,
                target_strings.clone(),
                reason.clone(),
            ),
            format: failed_format_run(RuffRunStatus::Failed, None, target_strings, reason),
        };
    }
    match probe_once(entries, expected_version) {
        Err(failure) => PythonRun {
            lint: failed_lint(
                failure.status,
                failure.observed_version.clone(),
                target_strings.clone(),
                failure.reason.clone(),
            ),
            format: failed_format_run(
                failure.status,
                failure.observed_version,
                target_strings,
                failure.reason,
            ),
        },
        Ok(probed) => PythonRun {
            lint: execute_check(
                &probed.executable,
                probed.version.clone(),
                snapshot_root,
                targets,
                target_strings.clone(),
            ),
            format: execute_format_check(
                &probed.executable,
                probed.version,
                snapshot_root,
                targets,
                target_strings,
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ruff::{RUFF_RULES, resolve_in};
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn missing_tool_and_bad_inputs_attempt_nothing() {
        let dir = unique_temp_dir("no-tool");
        let targets = [PathBuf::from("sample.py")];
        let missing = run_with_path_entries(&[], &dir, &targets);
        assert_eq!(
            missing.lint.status,
            RuffRunStatus::MissingTool,
            "{missing:?}"
        );
        assert_eq!(
            missing.format.status,
            RuffRunStatus::MissingTool,
            "{missing:?}"
        );
        assert_eq!(missing.format.native_exit, None);
        assert!(!missing.is_completed());
        assert_eq!(missing.format.targets, vec!["sample.py".to_string()]);

        let empty = run_with_path_entries_and_expected_version(&[], "  ", &dir, &targets);
        assert_eq!(empty.lint.status, RuffRunStatus::Failed, "{empty:?}");
        assert_eq!(empty.format.status, RuffRunStatus::Failed, "{empty:?}");
        assert_eq!(empty.format.targets, vec!["sample.py".to_string()]);

        let none = run_with_path_entries(&[], &dir, &[]);
        assert_eq!(none.lint.status, RuffRunStatus::Failed, "{none:?}");
        assert_eq!(none.format.status, RuffRunStatus::Failed, "{none:?}");
        assert!(none.lint.targets.is_empty() && none.format.targets.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn real_shared_probe_runs_lint_and_format_once_each() {
        let on_path = path_entries();
        assert!(
            resolve_in(&on_path).is_some(),
            "pinned Ruff {RUFF_VERSION} must be on PATH for real invocation tests"
        );
        let dir = unique_temp_dir("real-shared");
        fs::write(dir.join("unused.py"), "import os\n\nVALUE = 2\n").unwrap();
        fs::write(dir.join("drift.py"), "VALUE=2\n").unwrap();
        let snapshot = TestSnapshot { root: dir };
        let targets = [PathBuf::from("unused.py"), PathBuf::from("drift.py")];

        let run = run_with_path_entries(&on_path, &snapshot.root, &targets);
        assert!(run.is_completed(), "{run:?}");
        // One probe: both sub-runs report the same pinned version.
        assert_eq!(run.lint.version.as_deref(), Some(RUFF_VERSION));
        assert_eq!(run.format.version.as_deref(), Some(RUFF_VERSION));
        // Lint claims only the rules actually selected for it.
        assert_eq!(run.lint.native_exit, Some(1), "{run:?}");
        assert_eq!(run.lint.diagnostics.len(), 1, "{run:?}");
        assert_eq!(run.lint.diagnostics[0].code.as_deref(), Some("F401"));
        assert!(RUFF_RULES.contains(&run.lint.diagnostics[0].code.as_deref().unwrap()));
        // Format drift is reported on the drifted file only, and the
        // unused (but formatted) import is not a format finding.
        assert_eq!(run.format.native_exit, Some(1), "{run:?}");
        assert_eq!(run.format.reformatted, vec!["drift.py".to_string()]);
    }

    #[test]
    fn real_unselected_rule_is_not_reported() {
        let on_path = path_entries();
        assert!(
            resolve_in(&on_path).is_some(),
            "pinned Ruff {RUFF_VERSION} must be on PATH for real invocation tests"
        );
        let dir = unique_temp_dir("real-unselected");
        // F841 (unused local) is not among the selected lint rules.
        fs::write(
            dir.join("sample.py"),
            "def helper():\n    unused = 1\n    return 2\n",
        )
        .unwrap();
        let snapshot = TestSnapshot { root: dir };

        let run = run_with_path_entries(&on_path, &snapshot.root, &[PathBuf::from("sample.py")]);
        assert_eq!(run.lint.status, RuffRunStatus::Completed, "{run:?}");
        assert_eq!(run.lint.native_exit, Some(0), "{run:?}");
        assert!(run.lint.diagnostics.is_empty(), "{run:?}");
        assert_eq!(run.format.status, RuffRunStatus::Completed, "{run:?}");
        assert!(!run.format.needs_format(), "{run:?}");
    }

    struct TestSnapshot {
        root: PathBuf,
    }
    impl Drop for TestSnapshot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn unique_temp_dir(label: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&base).unwrap();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        for _ in 0..100 {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!(
                "aw-swe-python-test-{label}-{}-{counter}-{nanos}",
                std::process::id()
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return dir,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("could not create test dir {}: {err}", dir.display()),
            }
        }
        panic!("could not create a unique test dir for {label}");
    }
}
