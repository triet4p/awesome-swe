//! Pinned Pyright type check over a declared type root.
//!
//! The configuration is built by the host from the snapshot type
//! root alone: a generated `pyrightconfig.json` in a caller-owned
//! config directory pins `typeCheckingMode` to `strict` with
//! `reportUnnecessaryTypeIgnoreComment`, `reportUnnecessaryCast`,
//! and `reportUnnecessaryIsInstance` at `error`, and includes
//! exactly that type root. Nothing is read from the snapshot:
//! no candidate `pyrightconfig.json`, `pyproject.toml`, Python
//! path, or environment setting can alter the run; the child
//! process receives a scrubbed environment carrying only the
//! variables the launcher itself needs to locate its runtime.
//!
//! A run is only completed after a successful spawn, a native
//! exit of 0 or 1, and a `--outputjson` payload whose version,
//! summary counts, diagnostic scopes, and exit all agree. Any
//! contradiction, a diagnostic outside the snapshot or the
//! requested type root, output on stderr, an unreadable payload,
//! or an executable that fails the version pin is a failed run
//! with a `reason`, never a pass derived from the JSON alone.
//! This module never decides the caller's process exit.

use std::env;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ruff::{
    ProbeFailure, RuffRunStatus, absolutize, normalize_snapshot_path, path_to_repo_string, snippet,
};

/// The single pinned Pyright version. Probe and payload output
/// must match it exactly.
pub const PYRIGHT_VERSION: &str = "1.1.411";

/// One diagnostic decoded from Pyright JSON. `code` is the native
/// rule name, or `None` when Pyright reported the diagnostic
/// without one. `line` and `column` are 1-based, converted from
/// Pyright's 0-based range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PyrightDiagnostic {
    pub code: Option<String>,
    pub severity: String,
    /// Repository-relative path with `/` separators.
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Result of one Pyright run over a declared type root.
/// `diagnostics` and `files_analyzed` are populated only when the
/// status is completed; other statuses carry `reason`. `targets`
/// holds the single declared type root the run was scoped to.
/// `version` is the pinned version on a started run and the
/// observed version on a probe mismatch when one could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PyrightRun {
    pub status: RuffRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    pub targets: Vec<String>,
    pub files_analyzed: Option<u64>,
    pub diagnostics: Vec<PyrightDiagnostic>,
    pub reason: Option<String>,
}

impl PyrightRun {
    pub fn is_completed(&self) -> bool {
        self.status == RuffRunStatus::Completed
    }
}

fn make_run(
    status: RuffRunStatus,
    version: Option<String>,
    native_exit: Option<i32>,
    targets: Vec<String>,
    files_analyzed: Option<u64>,
    diagnostics: Vec<PyrightDiagnostic>,
    reason: Option<String>,
) -> PyrightRun {
    PyrightRun {
        status,
        version,
        native_exit,
        targets,
        files_analyzed,
        diagnostics,
        reason,
    }
}

pub(crate) fn failed(
    status: RuffRunStatus,
    version: Option<String>,
    targets: Vec<String>,
    reason: String,
) -> PyrightRun {
    make_run(
        status,
        version,
        None,
        targets,
        None,
        Vec::new(),
        Some(reason),
    )
}

/// Shared core behind the Python coordinator's typed variants:
/// validate the declared type root, resolve and probe Pyright
/// once, then run that same absolute executable. A wrong-version
/// first candidate is never skipped for another candidate.
pub(crate) fn run_typed_core(
    entries: &[PathBuf],
    expected_version: &str,
    snapshot_root: &Path,
    type_root: &Path,
    config_root: &Path,
) -> PyrightRun {
    let Some(type_root_string) = path_to_repo_string(type_root) else {
        return failed(
            RuffRunStatus::Failed,
            None,
            Vec::new(),
            format!(
                "declared type root '{}' is not a normalized relative path",
                type_root.display()
            ),
        );
    };
    let targets = vec![type_root_string.clone()];
    if expected_version.trim().is_empty() {
        return failed(
            RuffRunStatus::Failed,
            None,
            targets,
            "expected Pyright version is empty; a Pyright run needs a pinned \
             version to probe against"
                .to_string(),
        );
    }
    let Some(executable) = resolve_pyright_in(entries) else {
        return failed(
            RuffRunStatus::MissingTool,
            None,
            targets,
            format!(
                "pinned Pyright {expected_version} not found on PATH ({}); install it",
                pyright_executable_name()
            ),
        );
    };
    match probe_pyright(&executable, expected_version) {
        Err(failure) => failed(
            failure.status,
            failure.observed_version,
            targets,
            failure.reason,
        ),
        Ok(version) => execute_typed_check(
            &executable,
            version,
            snapshot_root,
            &type_root_string,
            config_root,
            targets,
        ),
    }
}

pub(crate) fn pyright_executable_name() -> &'static str {
    if cfg!(windows) {
        "pyright.exe"
    } else {
        "pyright"
    }
}

/// First `<entry>/<executable>` that is a regular file, absolutized.
pub(crate) fn resolve_pyright_in(entries: &[PathBuf]) -> Option<PathBuf> {
    for entry in entries {
        let candidate = entry.join(pyright_executable_name());
        if !candidate.is_file() {
            continue;
        }
        if candidate.is_absolute() {
            return Some(candidate);
        }
        if let Ok(absolute) = fs::canonicalize(&candidate) {
            return Some(absolute);
        }
        if let Ok(cwd) = env::current_dir() {
            return Some(cwd.join(&candidate));
        }
        return Some(candidate);
    }
    None
}

/// A command for the pinned executable with a scrubbed
/// environment: only the variables the launcher needs to find
/// its own runtime are forwarded from the host process. Settings
/// such as `PYRIGHT_PYTHON_FORCE_VERSION`, `PYTHONPATH`,
/// `VIRTUAL_ENV`, or `NODE_OPTIONS` never reach the tool.
pub(crate) fn trusted_command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command.env_clear();
    for key in ["PATH", "HOME", "USERPROFILE", "SystemRoot", "TEMP", "TMP"] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    command.stdin(Stdio::null());
    command
}

pub(crate) fn probe_pyright(
    executable: &Path,
    expected_version: &str,
) -> Result<String, ProbeFailure> {
    let fail = |status, reason| ProbeFailure {
        status,
        observed_version: None,
        reason,
    };
    let output = match trusted_command(executable).arg("--version").output() {
        Ok(output) => output,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(fail(
                RuffRunStatus::MissingTool,
                format!(
                    "Pyright {} could not be started: {err}; install Pyright {expected_version}",
                    executable.display()
                ),
            ));
        }
        Err(err) => {
            return Err(fail(
                RuffRunStatus::Failed,
                format!(
                    "could not start Pyright probe at {}: {err}",
                    executable.display()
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

/// Success requires exit 0 and an exact version token on the
/// first output line; later lines (such as an update notice)
/// carry no version claim and are ignored.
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
            "Pyright --version did not succeed (exit {exit_code:?}); expected pinned \
             version {expected_version}; stdout: {}; stderr: {}",
            snippet(&text),
            snippet(&String::from_utf8_lossy(stderr))
        )));
    }
    match observed.as_deref() {
        Some(version) if version == expected_version => Ok(expected_version.to_string()),
        Some(version) => Err(fail(format!(
            "Pyright version {version} on PATH does not match pinned version \
             {expected_version}; install Pyright {expected_version}"
        ))),
        None => Err(fail(format!(
            "could not read a Pyright version from --version output; expected \
             pinned version {expected_version}; stdout: {}; stderr: {}",
            snippet(&text),
            snippet(&String::from_utf8_lossy(stderr))
        ))),
    }
}

fn parse_version_output(text: &str) -> Option<String> {
    let mut tokens = text.lines().next()?.split_whitespace();
    if tokens.next()? != "pyright" {
        return None;
    }
    tokens.next().map(ToString::to_string)
}

/// The host-built Pyright configuration for one declared type
/// root: strict checking with the three unnecessary-diagnostic
/// reports at `error`, including exactly the type root. Pyright
/// only honors `include` paths relative to the config directory,
/// so the include is expressed relative to `config_dir`; it is
/// `None` when the two paths share no root.
pub(crate) fn host_config_json(config_dir: &Path, type_root: &Path) -> Option<String> {
    let include = relative_include(config_dir, type_root)?;
    Some(format!(
        "{{\"typeCheckingMode\":\"strict\",\
         \"reportUnnecessaryTypeIgnoreComment\":\"error\",\
         \"reportUnnecessaryCast\":\"error\",\
         \"reportUnnecessaryIsInstance\":\"error\",\
         \"include\":[\"{}\"]}}\n",
        json_escape(&include)
    ))
}

/// Normalized components of an absolute path, with leading root
/// components (drive prefix, root dir) kept apart from the
/// normal components that follow. `.` is dropped and `..` pops
/// a normal component lexically.
fn normalized_parts(path: &Path) -> (Vec<String>, Vec<String>) {
    let mut roots = Vec::new();
    let mut parts = Vec::new();
    for component in absolutize(path).components() {
        match component {
            Component::Prefix(prefix) => {
                roots.push(prefix.as_os_str().to_string_lossy().into_owned())
            }
            Component::RootDir => roots.push("/".to_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
        }
    }
    (roots, parts)
}

/// `target` expressed relative to `from_dir` with `/`
/// separators, or `None` when the paths share no root.
fn relative_include(from_dir: &Path, target: &Path) -> Option<String> {
    let (from_roots, from_parts) = normalized_parts(from_dir);
    let (target_roots, target_parts) = normalized_parts(target);
    if from_roots != target_roots {
        return None;
    }
    let common = from_parts
        .iter()
        .zip(&target_parts)
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative: Vec<&str> = vec![".."; from_parts.len() - common];
    relative.extend(target_parts[common..].iter().map(String::as_str));
    if relative.is_empty() {
        Some(".".to_string())
    } else {
        Some(relative.join("/"))
    }
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

/// The one trusted typed-check argv over a host-built config directory.
pub(crate) fn typed_command(executable: &Path, config_dir: &Path) -> Command {
    let mut command = trusted_command(executable);
    command.arg("--outputjson").arg("--project").arg(config_dir);
    command
}

pub(crate) fn execute_typed_check(
    executable: &Path,
    version: String,
    snapshot_root: &Path,
    type_root: &str,
    config_root: &Path,
    targets: Vec<String>,
) -> PyrightRun {
    let root = absolutize(snapshot_root);
    let type_root_abs = root.join(type_root);
    if !type_root_abs.is_dir() {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            targets,
            format!("declared type root '{type_root}' is not a directory in the snapshot"),
        );
    }
    let config_dir = absolutize(config_root);
    if let Err(err) = fs::create_dir_all(&config_dir) {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            targets,
            format!(
                "could not create host Pyright config directory {}: {err}",
                config_dir.display()
            ),
        );
    }
    let Some(config_text) = host_config_json(&config_dir, &type_root_abs) else {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            targets,
            format!(
                "host Pyright config directory {} and snapshot type root {} \
                 share no root; cannot build a relative include",
                config_dir.display(),
                type_root_abs.display()
            ),
        );
    };
    let config_path = config_dir.join("pyrightconfig.json");
    if let Err(err) = fs::write(&config_path, config_text) {
        return failed(
            RuffRunStatus::Failed,
            Some(version),
            targets,
            format!(
                "could not write host Pyright config {}: {err}",
                config_path.display()
            ),
        );
    }
    let spawned = typed_command(executable, &config_dir).output();
    match spawned {
        Ok(output) => evaluate_typed_output(
            output.status.code(),
            &output.stdout,
            &output.stderr,
            &root,
            type_root,
            version,
        ),
        Err(err) => failed(
            RuffRunStatus::Failed,
            Some(version),
            targets,
            format!("could not start Pyright check: {err}"),
        ),
    }
}

/// Decide a typed run's status from one finished process. Pure,
/// so exit/payload agreement is testable without spawning
/// anything.
pub fn evaluate_typed_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    type_root: &str,
    version: String,
) -> PyrightRun {
    let targets = vec![type_root.to_string()];
    let make = |status, native_exit, files_analyzed, diagnostics, reason| {
        make_run(
            status,
            Some(version.clone()),
            native_exit,
            targets.clone(),
            files_analyzed,
            diagnostics,
            reason,
        )
    };
    let err_text = snippet(&String::from_utf8_lossy(stderr));
    let failed = |native_exit, reason| {
        make(
            RuffRunStatus::Failed,
            native_exit,
            None,
            Vec::new(),
            Some(reason),
        )
    };
    match exit_code {
        Some(0) | Some(1) => {
            if !err_text.is_empty() {
                return failed(exit_code, format!("Pyright wrote to stderr: {err_text}"));
            }
            match parse_payload(stdout, snapshot_root, type_root) {
                Err(message) => failed(
                    exit_code,
                    format!("Pyright exit {exit_code:?} with invalid JSON payload: {message}"),
                ),
                Ok(payload) => {
                    if payload.version != version {
                        return failed(
                            exit_code,
                            format!(
                                "Pyright payload version {} does not match probed \
                                 version {version}",
                                payload.version
                            ),
                        );
                    }
                    let counts = payload.diagnostics.iter().fold(
                        (0u64, 0u64, 0u64),
                        |mut counts, diagnostic| {
                            match diagnostic.severity.as_str() {
                                "error" => counts.0 += 1,
                                "warning" => counts.1 += 1,
                                _ => counts.2 += 1,
                            }
                            counts
                        },
                    );
                    if counts
                        != (
                            payload.error_count,
                            payload.warning_count,
                            payload.information_count,
                        )
                    {
                        return failed(
                            exit_code,
                            format!(
                                "Pyright summary counts ({} errors, {} warnings, \
                                 {} information) inconsistent with {} diagnostic(s)",
                                payload.error_count,
                                payload.warning_count,
                                payload.information_count,
                                payload.diagnostics.len()
                            ),
                        );
                    }
                    if (exit_code == Some(0)) != (payload.error_count == 0) {
                        return failed(
                            exit_code,
                            format!(
                                "Pyright exit {exit_code:?} inconsistent with \
                                 {} error diagnostic(s)",
                                payload.error_count
                            ),
                        );
                    }
                    make(
                        RuffRunStatus::Completed,
                        exit_code,
                        Some(payload.files_analyzed),
                        payload.diagnostics,
                        None,
                    )
                }
            }
        }
        Some(other) => failed(
            Some(other),
            format!("Pyright unexpected exit {other}; expected 0 or 1; stderr: {err_text}"),
        ),
        None => failed(
            None,
            format!("Pyright gave no exit code; stderr: {err_text}"),
        ),
    }
}

struct Payload {
    version: String,
    diagnostics: Vec<PyrightDiagnostic>,
    files_analyzed: u64,
    error_count: u64,
    warning_count: u64,
    information_count: u64,
}

fn parse_payload(stdout: &[u8], snapshot_root: &Path, type_root: &str) -> Result<Payload, String> {
    let text =
        std::str::from_utf8(stdout).map_err(|err| format!("stdout is not valid UTF-8: {err}"))?;
    let root = parse_json(text)?;
    let pairs = as_object(&root, "payload")?;
    let version = required_string(pairs, "version")?;
    if version.is_empty() {
        return Err("Pyright payload 'version' is empty".to_string());
    }
    let items = match required_field(pairs, "generalDiagnostics")? {
        Json::Arr(items) => items,
        _ => return Err("'generalDiagnostics' is not an array".to_string()),
    };
    let mut diagnostics = Vec::with_capacity(items.len());
    for item in items {
        diagnostics.push(parse_diagnostic(item, snapshot_root, type_root)?);
    }
    let summary = as_object(required_field(pairs, "summary")?, "summary")?;
    Ok(Payload {
        version,
        diagnostics,
        files_analyzed: required_unsigned(summary, "filesAnalyzed")?,
        error_count: required_unsigned(summary, "errorCount")?,
        warning_count: required_unsigned(summary, "warningCount")?,
        information_count: required_unsigned(summary, "informationCount")?,
    })
}

fn parse_diagnostic(
    value: &Json,
    snapshot_root: &Path,
    type_root: &str,
) -> Result<PyrightDiagnostic, String> {
    let pairs = as_object(value, "diagnostic")?;
    let file = required_string(pairs, "file")?;
    let severity = required_string(pairs, "severity")?;
    let message = required_string(pairs, "message")?;
    if !matches!(severity.as_str(), "error" | "warning" | "information") {
        return Err(format!("diagnostic has unknown severity '{severity}'"));
    }
    if file.is_empty() {
        return Err("diagnostic has an empty file".to_string());
    }
    let range = as_object(required_field(pairs, "range")?, "diagnostic range")?;
    let start = as_object(required_field(range, "start")?, "diagnostic range start")?;
    let line = one_based(required_unsigned(start, "line")?, "range.start.line")?;
    let column = one_based(
        required_unsigned(start, "character")?,
        "range.start.character",
    )?;
    let code = match field(pairs, "rule")? {
        None | Some(Json::Null) => None,
        Some(Json::Str(rule)) => Some(rule.clone()),
        Some(_) => return Err("diagnostic 'rule' is neither a string nor null".to_string()),
    };
    let path = normalize_snapshot_path(&file, snapshot_root).ok_or_else(|| {
        format!(
            "diagnostic file '{file}' is outside the snapshot root '{}'",
            snapshot_root.display()
        )
    })?;
    if path != type_root && !path.starts_with(&format!("{type_root}/")) {
        return Err(format!(
            "diagnostic path '{path}' is outside the requested type root '{type_root}'"
        ));
    }
    Ok(PyrightDiagnostic {
        code,
        severity,
        path,
        line,
        column,
        message,
    })
}

/// Pyright reports 0-based positions; diagnostics carry 1-based ones.
fn one_based(value: u64, field_name: &str) -> Result<u32, String> {
    u32::try_from(value)
        .ok()
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| format!("'{field_name}' is out of range: {value}"))
}

fn as_object<'a>(value: &'a Json, what: &str) -> Result<&'a [(String, Json)], String> {
    match value {
        Json::Obj(pairs) => Ok(pairs),
        _ => Err(format!("'{what}' is not an object")),
    }
}

fn field<'a>(pairs: &'a [(String, Json)], key: &str) -> Result<Option<&'a Json>, String> {
    let mut found = None;
    for (name, value) in pairs {
        if name == key {
            if found.is_some() {
                return Err(format!("duplicate '{key}' field"));
            }
            found = Some(value);
        }
    }
    Ok(found)
}

fn required_field<'a>(pairs: &'a [(String, Json)], key: &str) -> Result<&'a Json, String> {
    field(pairs, key)?.ok_or_else(|| format!("missing '{key}' field"))
}

fn required_string(pairs: &[(String, Json)], key: &str) -> Result<String, String> {
    match required_field(pairs, key)? {
        Json::Str(text) => Ok(text.clone()),
        _ => Err(format!("'{key}' is not a string")),
    }
}

fn required_unsigned(pairs: &[(String, Json)], key: &str) -> Result<u64, String> {
    let raw = match required_field(pairs, key)? {
        Json::Num(raw) => raw,
        _ => return Err(format!("'{key}' is not a number")),
    };
    if !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("'{key}' is not a non-negative integer: {raw}"));
    }
    if raw.len() > 1 && raw.starts_with('0') {
        return Err(format!("'{key}' has a leading zero: {raw}"));
    }
    raw.parse::<u64>()
        .map_err(|_| format!("'{key}' is out of range: {raw}"))
}

#[path = "pyright_json.rs"]
mod pyright_json;

use pyright_json::{Json, parse_json};

#[cfg(test)]
#[path = "pyright_tests.rs"]
mod tests;
