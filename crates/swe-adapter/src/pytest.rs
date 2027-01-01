//! Pinned pytest text collection over staged data files.
//!
//! Only one collection shape is supported: native pytest doctest
//! collection over allowlisted regular `.txt` files. The host
//! copies each requested text file from the snapshot into an
//! isolated staging directory it owns, writes the embedded
//! trusted launcher ([`LAUNCHER_SOURCE`]) beside it, and runs that
//! launcher with the runner-provided interpreter from
//! `AW_SWE_PYTHON`. The launcher drives real pytest collection
//! hooks in-process and records the observed node IDs; it never
//! runs the test loop, so no test body, doctest example, fixture,
//! or plugin code from the checked tree executes. This module
//! never invokes a pytest command-line collection mode: the
//! launcher is the only collection path.
//!
//! Requested paths that are not collectible text — every `.py`
//! module, because collecting it would require importing
//! candidate code, and every other non-`.txt` path — are reported
//! as `unsupported` gaps. A gap is not coverage: it is reported
//! separately from a measured zero (a collected text file with no
//! examples), and text collection elsewhere in the same scope
//! never covers it. AST-derived inventories of Python modules are
//! an input to scope classification only; they never become node
//! IDs or counts, which come solely from the validated launcher
//! payload.
//!
//! The staging directory, host config, scrubbed child
//! environment, and launcher copy are all host-built from the
//! requested paths alone. Nothing is read from the snapshot
//! beyond the staged text bytes themselves: no candidate
//! `conftest.py`, pytest configuration, plugin, or environment
//! setting can enter the run, and no `.py` candidate is ever
//! placed in the collection staging area. The child receives a
//! scrubbed environment carrying only the variables the
//! interpreter needs, with plugin autoload disabled and bytecode
//! writing off.
//!
//! A run is only completed after the pinned interpreter probed
//! successfully and the launcher payload validates in full:
//! magic header, probed pytest version, recorded count agreeing
//! with the node list, a native exit consistent with that count,
//! and every node ID naming a requested text file exactly once.
//! The caller owns `staging_root` and its contents after the run.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ruff::{ProbeFailure, RuffRunStatus, absolutize, path_to_repo_string, snippet};

/// The single pinned pytest version. Probe and payload output
/// must match it exactly.
pub const PYTEST_VERSION: &str = "8.4.1";

/// The trusted collection launcher, packaged with the binary and
/// written into host-owned staging at run time.
pub const LAUNCHER_SOURCE: &str = include_str!("pytest_collection.py");

const PAYLOAD_MAGIC: &str = "aw-swe-pytest-collection-v1";
const LAUNCHER_NAME: &str = "pytest_collection.py";

/// One requested scope split into collectible text files and
/// unsupported gaps. Paths are repository-relative with `/`
/// separators, in first-requested order, deduplicated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionScope {
    /// Every requested path, deduplicated, first-requested order.
    pub targets: Vec<String>,
    pub collectible: Vec<String>,
    pub unsupported: Vec<String>,
}

/// Result of one pytest text-collection run. `node_ids` and
/// `native_exit` are populated only when the native collection
/// completed over the collectible subset; a scope whose every
/// path is unsupported also completes, with `unsupported` naming
/// the gap and no node IDs claimed for it. `version` is the
/// pinned version on a probed run and the observed version on a
/// probe mismatch when one could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PytestRun {
    pub status: RuffRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    /// Every requested path, repository-relative.
    pub targets: Vec<String>,
    /// Requested `.txt` paths staged for native collection.
    pub collectible: Vec<String>,
    /// Requested paths needing candidate import (or otherwise
    /// outside text collection): a gap, never coverage.
    pub unsupported: Vec<String>,
    /// Node IDs reported by native pytest over the staged text.
    pub node_ids: Vec<String>,
    pub reason: Option<String>,
}

impl PytestRun {
    pub fn is_completed(&self) -> bool {
        self.status == RuffRunStatus::Completed
    }

    /// Node count observed from the validated native payload.
    pub fn node_count(&self) -> usize {
        self.node_ids.len()
    }
}

fn make_run(
    status: RuffRunStatus,
    version: Option<String>,
    native_exit: Option<i32>,
    scope: &CollectionScope,
    node_ids: Vec<String>,
    reason: Option<String>,
) -> PytestRun {
    let targets = scope.targets.clone();
    PytestRun {
        status,
        version,
        native_exit,
        targets,
        collectible: scope.collectible.clone(),
        unsupported: scope.unsupported.clone(),
        node_ids,
        reason,
    }
}

pub(crate) fn failed(
    status: RuffRunStatus,
    version: Option<String>,
    scope: &CollectionScope,
    reason: String,
) -> PytestRun {
    make_run(status, version, None, scope, Vec::new(), Some(reason))
}

/// Split requested paths into collectible `.txt` files and
/// unsupported gaps. Every `.py` module is a gap because knowing
/// its true collection would require importing candidate code;
/// an AST inventory may locate such modules but never substitutes
/// for native collection. Any non-`.txt` path is likewise a gap.
/// Duplicates keep their first occurrence.
pub fn classify_scope(targets: &[PathBuf]) -> Result<CollectionScope, String> {
    if targets.is_empty() {
        return Err("no collection targets supplied for the pytest run".to_string());
    }
    let mut scope = CollectionScope {
        targets: Vec::new(),
        collectible: Vec::new(),
        unsupported: Vec::new(),
    };
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for target in targets {
        let Some(path) = path_to_repo_string(target) else {
            return Err(format!(
                "collection target '{}' is not a normalized relative path",
                target.display()
            ));
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        scope.targets.push(path.clone());
        let is_text = Path::new(&path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"));
        if is_text {
            scope.collectible.push(path);
        } else {
            scope.unsupported.push(path);
        }
    }
    Ok(scope)
}

/// Shared core behind the Python coordinator's collection
/// variants: classify the scope, probe the pinned pytest through
/// the runner-provided interpreter, stage the text files, and
/// collect natively. A scope with nothing collectible is a gap
/// report, resolved before any process starts.
pub(crate) fn run_collection_core(
    interpreter: Option<&Path>,
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
    staging_root: &Path,
) -> PytestRun {
    let scope = match classify_scope(targets) {
        Ok(scope) => scope,
        Err(reason) => {
            let raw = CollectionScope {
                targets: targets
                    .iter()
                    .map(|target| target.display().to_string().replace('\\', "/"))
                    .collect(),
                collectible: Vec::new(),
                unsupported: Vec::new(),
            };
            return failed(RuffRunStatus::Failed, None, &raw, reason);
        }
    };
    if scope.collectible.is_empty() {
        return make_run(
            RuffRunStatus::Completed,
            None,
            None,
            &scope,
            Vec::new(),
            None,
        );
    }
    if expected_version.trim().is_empty() {
        return failed(
            RuffRunStatus::Failed,
            None,
            &scope,
            "expected pytest version is empty; a pytest run needs a pinned \
             version to probe against"
                .to_string(),
        );
    }
    let Some(interpreter) = interpreter else {
        return failed(
            RuffRunStatus::MissingTool,
            None,
            &scope,
            format!(
                "no Python interpreter supplied; set AW_SWE_PYTHON to the \
                 absolute interpreter path carrying pinned pytest {expected_version}"
            ),
        );
    };
    if !interpreter.is_absolute() {
        return failed(
            RuffRunStatus::Failed,
            None,
            &scope,
            format!(
                "Python interpreter '{}' is not an absolute path; \
                 AW_SWE_PYTHON must name the runner-provided interpreter absolutely",
                interpreter.display()
            ),
        );
    }
    let staging = match prepare_staging(snapshot_root, staging_root, &scope.collectible) {
        Ok(staging) => staging,
        Err(reason) => return failed(RuffRunStatus::Failed, None, &scope, reason),
    };
    match probe_pytest(interpreter, &staging.launcher, expected_version) {
        Err(failure) => failed(
            failure.status,
            failure.observed_version,
            &scope,
            failure.reason,
        ),
        Ok(version) => execute_collection(interpreter, &staging, &scope, version),
    }
}

pub(crate) struct Staging {
    pub(crate) data_dir: PathBuf,
    pub(crate) launcher: PathBuf,
    pub(crate) config_ini: PathBuf,
    pub(crate) outfile: PathBuf,
}

/// Derive host-owned staging paths without touching the filesystem.
pub(crate) fn staging_paths(staging_root: &Path) -> Staging {
    let root = absolutize(staging_root);
    let launcher_dir = root.join("launcher");
    Staging {
        launcher: launcher_dir.join(LAUNCHER_NAME),
        config_ini: root.join("pytest.ini"),
        outfile: root.join("collection.txt"),
        data_dir: root.join("data"),
    }
}

/// The one trusted launcher probe argv.
pub(crate) fn launcher_probe_command(interpreter: &Path, launcher: &Path) -> Command {
    let mut command = trusted_command(interpreter, true);
    command.arg(launcher).arg("--probe");
    command
}

/// The one trusted native collection argv over staged text files.
pub(crate) fn collection_command(
    interpreter: &Path,
    staging: &Staging,
    scope: &CollectionScope,
) -> Command {
    let mut command = trusted_command(interpreter, false);
    command
        .arg(&staging.launcher)
        .arg("--collect")
        .arg(&staging.data_dir)
        .arg(&staging.config_ini)
        .arg(&staging.outfile);
    for relative in &scope.collectible {
        command.arg(staging.data_dir.join(relative));
    }
    command
}

/// Build the host-owned staging tree: the embedded launcher, an
/// empty host pytest config, and copies of the requested regular
/// text files under their repository-relative paths. Symlinks and
/// non-regular sources are rejected, never followed into staging.
pub(crate) fn prepare_staging(
    snapshot_root: &Path,
    staging_root: &Path,
    collectible: &[String],
) -> Result<Staging, String> {
    let root = absolutize(staging_root);
    let launcher_dir = root.join("launcher");
    let data_dir = root.join("data");
    let staging = Staging {
        launcher: launcher_dir.join(LAUNCHER_NAME),
        config_ini: root.join("pytest.ini"),
        outfile: root.join("collection.txt"),
        data_dir,
    };
    for dir in [&launcher_dir, &staging.data_dir] {
        fs::create_dir_all(dir).map_err(|err| {
            format!(
                "could not create pytest staging directory {}: {err}",
                dir.display()
            )
        })?;
    }
    fs::write(&staging.launcher, LAUNCHER_SOURCE).map_err(|err| {
        format!(
            "could not write trusted pytest launcher {}: {err}",
            staging.launcher.display()
        )
    })?;
    fs::write(&staging.config_ini, "").map_err(|err| {
        format!(
            "could not write host pytest config {}: {err}",
            staging.config_ini.display()
        )
    })?;
    let snapshot = absolutize(snapshot_root);
    for relative in collectible {
        let source = snapshot.join(relative);
        let metadata = fs::symlink_metadata(&source).map_err(|err| {
            format!(
                "requested text file '{relative}' is not readable in the \
                 snapshot ({}): {err}",
                source.display()
            )
        })?;
        let kind = metadata.file_type();
        if kind.is_symlink() || !kind.is_file() {
            return Err(format!(
                "requested text file '{relative}' is not a regular file; \
                 symlinks and special files are excluded from staging"
            ));
        }
        let destination = staging.data_dir.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                format!(
                    "could not create staging directory {}: {err}",
                    parent.display()
                )
            })?;
        }
        fs::copy(&source, &destination).map_err(|err| {
            format!(
                "could not stage text file '{relative}' from {}: {err}",
                source.display()
            )
        })?;
    }
    Ok(staging)
}

/// A command for the runner-provided interpreter with a scrubbed
/// environment: only the variables the interpreter needs to
/// locate its runtime and provisioned packages are forwarded
/// (`APPDATA` locates the per-user site-packages on Windows);
/// plugin autoload stays off, and no bytecode is written.
/// Settings such as `PYTHONPATH`,
/// `PYTEST_ADDOPTS`, or `VIRTUAL_ENV` never reach the run; the
/// interpreter is also started with `-E` so `PYTHON*` variables
/// are ignored even if one were forwarded.
pub(crate) fn trusted_command(interpreter: &Path, capture_stdout: bool) -> Command {
    let mut command = Command::new(interpreter);
    command.arg("-E");
    command.env_clear();
    for key in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "SystemRoot",
        "TEMP",
        "TMP",
        "APPDATA",
    ] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    command.env("PYTHONDONTWRITEBYTECODE", "1");
    command.env("PYTEST_DISABLE_PLUGIN_AUTOLOAD", "1");
    command.stdin(Stdio::null());
    if capture_stdout {
        command.stdout(Stdio::piped());
    } else {
        command.stdout(Stdio::null());
    }
    command.stderr(Stdio::piped());
    command
}

pub(crate) fn probe_pytest(
    interpreter: &Path,
    launcher: &Path,
    expected_version: &str,
) -> Result<String, ProbeFailure> {
    let fail = |status, observed_version, reason| ProbeFailure {
        status,
        observed_version,
        reason,
    };
    let spawned = trusted_command(interpreter, true)
        .arg(launcher)
        .arg("--probe")
        .output();
    let output = match spawned {
        Ok(output) => output,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(fail(
                RuffRunStatus::MissingTool,
                None,
                format!(
                    "Python interpreter {} could not be started: {err}; \
                     AW_SWE_PYTHON must name the runner-provided interpreter",
                    interpreter.display()
                ),
            ));
        }
        Err(err) => {
            return Err(fail(
                RuffRunStatus::Failed,
                None,
                format!(
                    "could not start pytest probe at {}: {err}",
                    interpreter.display()
                ),
            ));
        }
    };
    classify_probe_output(
        expected_version,
        output.status.code(),
        &output.stdout,
        &output.stderr,
    )
}

/// Success requires exit 0, empty stderr, and the launcher's sole
/// stdout line to be exactly the pinned version token.
pub(crate) fn classify_probe_output(
    expected_version: &str,
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<String, ProbeFailure> {
    let text = String::from_utf8_lossy(stdout);
    let observed = parse_version_output(&text);
    let fail = |reason| ProbeFailure {
        status: RuffRunStatus::VersionMismatch,
        observed_version: observed.clone(),
        reason,
    };
    if exit_code != Some(0) {
        return Err(fail(format!(
            "pytest probe did not succeed (exit {exit_code:?}); expected pinned \
             version {expected_version}; stdout: {}; stderr: {}",
            snippet(&text),
            snippet(&String::from_utf8_lossy(stderr))
        )));
    }
    if !stderr.is_empty() {
        return Err(fail(format!(
            "pytest probe wrote to stderr: {}",
            snippet(&String::from_utf8_lossy(stderr))
        )));
    }
    match observed.as_deref() {
        Some(version) if version == expected_version => Ok(expected_version.to_string()),
        Some(version) => Err(fail(format!(
            "pytest version {version} does not match pinned version \
             {expected_version}; install pytest {expected_version}"
        ))),
        None => Err(fail(format!(
            "could not read a pytest version from probe output; expected \
             pinned version {expected_version}; stdout: {}",
            snippet(&text)
        ))),
    }
}

fn parse_version_output(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return None;
    }
    Some(trimmed.to_string())
}

fn execute_collection(
    interpreter: &Path,
    staging: &Staging,
    scope: &CollectionScope,
    version: String,
) -> PytestRun {
    let _ = fs::remove_file(&staging.outfile);
    let mut command = trusted_command(interpreter, false);
    command
        .arg(&staging.launcher)
        .arg("--collect")
        .arg(&staging.data_dir)
        .arg(&staging.config_ini)
        .arg(&staging.outfile);
    for relative in &scope.collectible {
        command.arg(staging.data_dir.join(relative));
    }
    let spawned = command.output();
    let output = match spawned {
        Ok(output) => output,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return failed(
                RuffRunStatus::MissingTool,
                Some(version),
                scope,
                format!(
                    "Python interpreter {} could not be started: {err}",
                    interpreter.display()
                ),
            );
        }
        Err(err) => {
            return failed(
                RuffRunStatus::Failed,
                Some(version),
                scope,
                format!("could not start pytest collection: {err}"),
            );
        }
    };
    let err_text = snippet(&String::from_utf8_lossy(&output.stderr));
    if !err_text.is_empty() {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            scope,
            format!("pytest collection wrote to stderr: {err_text}"),
        );
    }
    if !output.status.success() {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            scope,
            format!(
                "pytest collection launcher exited {:?} without a payload; \
                 stderr: {err_text}",
                output.status.code()
            ),
        );
    }
    let payload = match fs::read(&staging.outfile) {
        Ok(bytes) => bytes,
        Err(err) => {
            return failed(
                RuffRunStatus::Failed,
                Some(version),
                scope,
                format!(
                    "pytest collection produced no payload ({}): {err}",
                    staging.outfile.display()
                ),
            );
        }
    };
    let text = match std::str::from_utf8(&payload) {
        Ok(text) => text,
        Err(err) => {
            return failed(
                RuffRunStatus::Failed,
                Some(version),
                scope,
                format!("pytest collection payload is not valid UTF-8: {err}"),
            );
        }
    };
    match evaluate_payload(text, &version, &scope.collectible) {
        Ok((node_ids, native_exit)) => make_run(
            RuffRunStatus::Completed,
            Some(version),
            Some(native_exit),
            scope,
            node_ids,
            None,
        ),
        Err(message) => failed(
            RuffRunStatus::Failed,
            Some(version),
            scope,
            format!("invalid pytest collection payload: {message}"),
        ),
    }
}

#[path = "pytest_bounded.rs"]
pub(crate) mod bounded_impl;

pub(crate) use bounded_impl::{execute_collection_bounded_raw, parse_collection_bounded};

/// Validate one launcher payload against the probed version and
/// the collectible scope. Pure, so payload agreement is testable
/// without spawning anything. Returns the node IDs in native
/// collection order and the native pytest exit.
pub fn evaluate_payload(
    text: &str,
    probed_version: &str,
    collectible: &[String],
) -> Result<(Vec<String>, i32), String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut next = lines.into_iter();
    let header = next.next().ok_or_else(|| "payload is empty".to_string())?;
    if header != PAYLOAD_MAGIC {
        return Err(format!("payload header '{header}' is not recognized"));
    }
    let version_line = next
        .next()
        .ok_or_else(|| "payload is missing its version line".to_string())?;
    let payload_version = version_line
        .strip_prefix("pytest_version ")
        .ok_or_else(|| "payload version line is malformed".to_string())?;
    if payload_version.is_empty() || payload_version.contains(char::is_whitespace) {
        return Err("payload version is not a single token".to_string());
    }
    if payload_version != probed_version {
        return Err(format!(
            "payload pytest version {payload_version} does not match probed \
             version {probed_version}"
        ));
    }
    let count_line = next
        .next()
        .ok_or_else(|| "payload is missing its count line".to_string())?;
    let count_text = count_line
        .strip_prefix("count ")
        .ok_or_else(|| "payload count line is malformed".to_string())?;
    if count_text.is_empty() || !count_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("payload count '{count_text}' is not a number"));
    }
    let count: usize = count_text
        .parse()
        .map_err(|_| format!("payload count '{count_text}' is out of range"))?;
    let allowed: BTreeSet<&str> = collectible.iter().map(String::as_str).collect();
    let mut node_ids: Vec<String> = Vec::with_capacity(count);
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for _ in 0..count {
        let line = next
            .next()
            .ok_or_else(|| "payload ended before its declared node count".to_string())?;
        let node_id = line
            .strip_prefix("node ")
            .ok_or_else(|| "payload node line is malformed".to_string())?;
        if node_id.is_empty() {
            return Err("payload node ID is empty".to_string());
        }
        let Some((path, name)) = node_id.rsplit_once("::") else {
            return Err(format!("node ID '{node_id}' has no '::' separator"));
        };
        if name.is_empty() {
            return Err(format!("node ID '{node_id}' has an empty item name"));
        }
        if !allowed.contains(path) {
            return Err(format!(
                "node ID '{node_id}' is outside the requested text scope"
            ));
        }
        if !seen.insert(node_id) {
            return Err(format!("node ID '{node_id}' is duplicated in the payload"));
        }
        node_ids.push(node_id.to_string());
    }
    let exit_line = next
        .next()
        .ok_or_else(|| "payload is missing its exit line".to_string())?;
    let exit_text = exit_line
        .strip_prefix("pytest_exit ")
        .ok_or_else(|| "payload exit line is malformed".to_string())?;
    let native_exit: i32 = exit_text
        .parse()
        .map_err(|_| format!("payload pytest exit '{exit_text}' is not a number"))?;
    if let Some(extra) = next.next() {
        return Err(format!("payload has an unexpected trailing line '{extra}'"));
    }
    if !matches!(native_exit, 0 | 5) {
        return Err(format!(
            "native pytest exit {native_exit} is neither a collected run (0) \
             nor a measured zero (5)"
        ));
    }
    if (count == 0) != (native_exit == 5) {
        return Err(format!(
            "native pytest exit {native_exit} is inconsistent with a count of {count}"
        ));
    }
    Ok((node_ids, native_exit))
}
#[cfg(test)]
#[path = "pytest_tests.rs"]
mod tests;
