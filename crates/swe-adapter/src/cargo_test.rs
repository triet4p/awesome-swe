//! Cargo test collection over one verified toolchain.
//!
//! The run spawns the verified Cargo by argv, never a shell:
//! `cargo test --offline --all-targets ... -- --list` under
//! the caller-supplied snapshot root (a scratch
//! materialization). `--list` enumerates without executing
//! test bodies, so the count is collection, never an outcome.
//!
//! Counts come solely from the list payload: each target's
//! stdout section must agree with its summary line and pairs
//! by order with the `Running ...` headers in stderr. The
//! exit code is evidence only: non-zero exit, timeout, or
//! unreadable payload is Failed with `total_tests: None`,
//! never a faked zero, while zero sections complete as a
//! measured zero. Repeated sections merge by name; a missing
//! required target fails. Only libtest targets are readable;
//! doc-tests are not `--all-targets` collection.
//!
//! The snapshot must hold one package at its root: metadata
//! resolution runs first, and a multi-package workspace (whose
//! members print colliding package-relative headers) fails
//! before any collection spawn. Required targets are paths
//! relative to that root package. Stage identity, profile,
//! and required paths are validated and echoed for app-layer
//! workflow matching; nothing here executes workflow text.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::ruff::{absolutize, normalize_snapshot_path, snippet};
use crate::rust_metadata::RustMetadataScope;
use crate::rust_native::run_metadata_with_toolchain;
use crate::rust_toolchain::{RustNativeRunStatus, RustToolchain};

/// One declared collection request: stage identity, declared
/// profile, and required target source paths. An empty
/// `required_targets` binds no minimum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoTestRequest {
    /// Declared stage/job/step ids, echoed for workflow matching.
    pub stage_id: String,
    pub job: String,
    pub step: String,
    /// Declared profile: features (empty = Cargo defaults), target triple.
    pub scope: RustMetadataScope,
    /// Repo-relative POSIX source paths that must run.
    pub required_targets: Vec<String>,
}

impl CargoTestRequest {
    /// Deterministic requested tokens naming the exact stage
    /// binding and profile asked for: `stage:<id>`, `job:<id>`,
    /// `step:<id>`, then the profile's feature/target tokens.
    pub fn requested_tokens(&self) -> Vec<String> {
        let mut tokens = vec![
            format!("stage:{}", self.stage_id),
            format!("job:{}", self.job),
            format!("step:{}", self.step),
        ];
        tokens.extend(self.scope.requested_tokens());
        tokens
    }
}

/// One observed target: repo-relative source path plus its
/// unique test/benchmark names, in first-reported order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoTestTarget {
    pub source: String,
    pub tests: Vec<String>,
    pub benchmarks: Vec<String>,
}

/// Result of one collection run: `targets`/`total_tests` are
/// populated only on Completed, so a failure (with
/// `total_tests: None`) can never read as a counted zero. The
/// declared stage identity is present on every outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoTestRun {
    pub status: RustNativeRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    pub stage_id: String,
    pub job: String,
    pub step: String,
    pub requested: Vec<String>,
    pub required_targets: Vec<String>,
    pub targets: Vec<CargoTestTarget>,
    pub total_tests: Option<usize>,
    pub reason: Option<String>,
}

impl CargoTestRun {
    pub fn is_completed(&self) -> bool {
        self.status == RustNativeRunStatus::Completed
    }
}

/// A validated request: deduplicated features and required targets.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreparedRequest {
    features: Vec<String>,
    required_targets: Vec<String>,
}

fn failed_run(
    request: &CargoTestRequest,
    prepared: Option<&PreparedRequest>,
    version: Option<String>,
    native_exit: Option<i32>,
    reason: String,
) -> CargoTestRun {
    CargoTestRun {
        status: RustNativeRunStatus::Failed,
        version,
        native_exit,
        stage_id: request.stage_id.clone(),
        job: request.job.clone(),
        step: request.step.clone(),
        requested: request.requested_tokens(),
        required_targets: prepared.map_or_else(
            || request.required_targets.clone(),
            |prepared| prepared.required_targets.clone(),
        ),
        targets: Vec::new(),
        total_tests: None,
        reason: Some(reason),
    }
}

/// Validate the stage binding, profile, and required targets.
/// Mapping ids must be single clean tokens (no whitespace
/// anywhere) so they can only ever match one declared job/step
/// exactly; required targets must be exact repo-relative
/// `.rs` paths, never globs.
fn prepare_request(request: &CargoTestRequest) -> Result<PreparedRequest, String> {
    for (label, value) in [
        ("stage id", &request.stage_id),
        ("job", &request.job),
        ("step", &request.step),
    ] {
        if !is_mapping_id(value) {
            return Err(format!("invalid cargo test {label} '{value}'"));
        }
    }
    let mut seen_features = BTreeSet::new();
    let mut features = Vec::new();
    for feature in &request.scope.features {
        if !seen_features.insert(feature.as_str()) {
            continue;
        }
        if !is_feature_name(feature) {
            return Err(format!("invalid Cargo feature name '{feature}'"));
        }
        features.push(feature.clone());
    }
    if let Some(target) = &request.scope.target
        && !is_target_triple(target)
    {
        return Err(format!("invalid rustc target triple '{target}'"));
    }
    let mut seen_targets = BTreeSet::new();
    let mut required_targets = Vec::new();
    for target in &request.required_targets {
        if !is_target_source_path(target) {
            return Err(format!("invalid required cargo test target '{target}'"));
        }
        if seen_targets.insert(target.as_str()) {
            required_targets.push(target.clone());
        }
    }
    Ok(PreparedRequest {
        features,
        required_targets,
    })
}

fn is_mapping_id(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn is_feature_name(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(f) if f.is_ascii_alphanumeric() || f == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn is_target_triple(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.contains('-')
        && value.split('-').all(|part| !part.is_empty())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn is_target_source_path(value: &str) -> bool {
    value.ends_with(".rs")
        && !value.starts_with(['/', ':'])
        && !value.contains(['\\', '*', '?', '['])
        && !value.chars().any(char::is_control)
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != ".." && part.trim() == part)
}

/// Run collection with the verified toolchain, killing the
/// child once `timeout` elapses. Spawned by argv, stdin closed.
pub fn run_cargo_test_collection(
    toolchain: &RustToolchain,
    snapshot_root: &Path,
    request: &CargoTestRequest,
    timeout: Duration,
) -> CargoTestRun {
    let version = Some(toolchain.version().to_string());
    if timeout.is_zero() {
        return failed_run(
            request,
            None,
            version,
            None,
            "timeout must be positive".to_string(),
        );
    }
    let prepared = match prepare_request(request) {
        Ok(prepared) => prepared,
        Err(reason) => return failed_run(request, None, version, None, reason),
    };
    let metadata = run_metadata_with_toolchain(toolchain, snapshot_root, &request.scope);
    let members = metadata
        .workspace
        .as_ref()
        .map_or(0, |w| w.member_ids.len());
    let single_root_package = metadata.is_completed()
        && members == 1
        && metadata.workspace.as_ref().is_some_and(|w| {
            w.member_ids
                .first()
                .and_then(|id| w.package_by_id(id))
                .and_then(|p| p.manifest_path.as_deref())
                == Some("Cargo.toml")
        });
    if !single_root_package {
        let detail = metadata
            .reason
            .as_deref()
            .unwrap_or("no single root package");
        let reason = format!(
            "cargo test collection supports a single package at the snapshot root; \
             metadata {} resolved {members} member(s): {detail}",
            metadata.status.as_str()
        );
        return failed_run(request, Some(&prepared), version, None, reason);
    }
    let root = absolutize(snapshot_root);
    let mut command = Command::new(toolchain.cargo_executable());
    command
        .arg("test")
        .arg("--offline")
        .arg("--all-targets")
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .env("CARGO_NET_OFFLINE", "true");
    if !prepared.features.is_empty() {
        command.arg("--features").arg(prepared.features.join(","));
    }
    if let Some(target) = &request.scope.target {
        command.arg("--target").arg(target);
    }
    command
        .arg("--")
        .arg("--list")
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match run_with_timeout(&mut command, timeout) {
        SpawnOutcome::Finished {
            exit_code,
            stdout,
            stderr,
        } => evaluate_cargo_test_output(
            exit_code, &stdout, &stderr, &root, request, &prepared, version,
        ),
        SpawnOutcome::TimedOut => failed_run(
            request,
            Some(&prepared),
            version,
            None,
            format!(
                "cargo test collection timed out after {}ms; killed before any count was read",
                timeout.as_millis()
            ),
        ),
        SpawnOutcome::StartFailed(reason) => failed_run(
            request,
            Some(&prepared),
            version,
            None,
            format!("could not start cargo test collection: {reason}"),
        ),
        SpawnOutcome::OutputUnfinished => failed_run(
            request,
            Some(&prepared),
            version,
            None,
            "collection output did not finish; no count was read".to_string(),
        ),
    }
}

enum SpawnOutcome {
    Finished {
        exit_code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    TimedOut,
    StartFailed(String),
    OutputUnfinished,
}

fn spawn_reader<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = reader.read_to_end(&mut buffer);
        let _ = sender.send(buffer);
    });
    receiver
}

/// Spawn the configured command and wait for it under a
/// deadline, draining both pipes on threads so a full pipe
/// cannot deadlock the wait. On timeout the child is killed
/// and reaped; reader threads are detached rather than joined,
/// so no grandchild still holding a pipe can extend the wait.
fn run_with_timeout(command: &mut Command, timeout: Duration) -> SpawnOutcome {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => return SpawnOutcome::StartFailed(err.to_string()),
    };
    let stdout_reader = child.stdout.take().map(spawn_reader);
    let stderr_reader = child.stderr.take().map(spawn_reader);
    let started = Instant::now();
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return SpawnOutcome::TimedOut;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return SpawnOutcome::StartFailed(err.to_string());
            }
        }
    };
    // Bound the drain too: readers report over a channel, so a
    // grandchild still holding a pipe cannot extend the wait
    // past this grace period after the child has exited.
    let collect = |receiver: Option<mpsc::Receiver<Vec<u8>>>| {
        receiver.and_then(|r| r.recv_timeout(Duration::from_millis(250)).ok())
    };
    match (collect(stdout_reader), collect(stderr_reader)) {
        (Some(stdout), Some(stderr)) => SpawnOutcome::Finished {
            exit_code,
            stdout,
            stderr,
        },
        _ => SpawnOutcome::OutputUnfinished,
    }
}

/// Decide a run from one finished process (pure, so payload
/// handling is testable without spawning). Only exit 0 with a
/// fully agreeing payload completes; disagreement never counts.
fn evaluate_cargo_test_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    request: &CargoTestRequest,
    prepared: &PreparedRequest,
    version: Option<String>,
) -> CargoTestRun {
    let fail =
        |reason: String| failed_run(request, Some(prepared), version.clone(), exit_code, reason);
    if exit_code != Some(0) {
        let err_text = snippet(&String::from_utf8_lossy(stderr));
        return fail(format!(
            "cargo test exited {exit_code:?} without a completed collection; stderr: {err_text}"
        ));
    }
    let headers = match parse_running_targets(stderr, snapshot_root) {
        Ok(headers) => headers,
        Err(reason) => return fail(reason),
    };
    let sections = match parse_list_sections(stdout) {
        Ok(sections) => sections,
        Err(reason) => return fail(reason),
    };
    match aggregate_sections(&headers, &sections, &prepared.required_targets) {
        Ok((targets, total_tests)) => CargoTestRun {
            status: RustNativeRunStatus::Completed,
            version,
            native_exit: exit_code,
            stage_id: request.stage_id.clone(),
            job: request.job.clone(),
            step: request.step.clone(),
            requested: request.requested_tokens(),
            required_targets: prepared.required_targets.clone(),
            targets,
            total_tests: Some(total_tests),
            reason: None,
        },
        Err(reason) => fail(reason),
    }
}

/// One target's list section before header pairing.
#[derive(Debug, Default)]
struct ListSection {
    tests: Vec<String>,
    benchmarks: Vec<String>,
}

/// Parse stdout into one section per test binary. Each
/// section's summary must agree with its listed lines; any
/// other non-blank line, or a section with no summary, fails.
fn parse_list_sections(stdout: &[u8]) -> Result<Vec<ListSection>, String> {
    let text = String::from_utf8_lossy(stdout);
    let mut sections = Vec::new();
    let mut current = ListSection::default();
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if let Some((tests, benchmarks)) = parse_summary(line) {
            if current.tests.len() != tests || current.benchmarks.len() != benchmarks {
                return Err(format!(
                    "cargo test list summary '{line}' disagrees with {} listed test(s) \
                     and {} listed benchmark(s)",
                    current.tests.len(),
                    current.benchmarks.len()
                ));
            }
            sections.push(std::mem::take(&mut current));
        } else if let Some(name) = line.strip_suffix(": test") {
            if name.is_empty() || name.trim() != name {
                return Err(format!("unreadable cargo test list line '{line}'"));
            }
            current.tests.push(name.to_string());
        } else if let Some(name) = line.strip_suffix(": bench") {
            if name.is_empty() || name.trim() != name {
                return Err(format!("unreadable cargo test list line '{line}'"));
            }
            current.benchmarks.push(name.to_string());
        } else {
            return Err(format!("unreadable cargo test list line '{line}'"));
        }
    }
    if !current.tests.is_empty() || !current.benchmarks.is_empty() {
        return Err("cargo test list ended without a summary line".to_string());
    }
    Ok(sections)
}

/// Parse `<n> test(s), <m> benchmark(s)` summary lines.
fn parse_summary(line: &str) -> Option<(usize, usize)> {
    let (left, right) = line.split_once(", ")?;
    let count = |part: &str, words: &[&str]| -> Option<usize> {
        let (number, word) = part.split_once(' ')?;
        words.contains(&word).then(|| number.parse().ok())?
    };
    Some((
        count(left, &["test", "tests"])?,
        count(right, &["benchmark", "benchmarks"])?,
    ))
}

/// Extract ordered target sources from stderr `Running ...`
/// headers, normalized under the snapshot; other lines pass.
fn parse_running_targets(stderr: &[u8], snapshot_root: &Path) -> Result<Vec<String>, String> {
    let text = String::from_utf8_lossy(stderr);
    let mut targets = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("Running ") else {
            continue;
        };
        let Some((descriptor, _binary)) = rest.rsplit_once(" (") else {
            return Err(format!("unparseable cargo test target header '{line}'"));
        };
        let descriptor = descriptor.trim();
        let source = descriptor
            .strip_prefix("unittests ")
            .or_else(|| descriptor.strip_prefix("doc-tests "))
            .unwrap_or(descriptor);
        let source = source.strip_prefix(r"\\?\").unwrap_or(source);
        let posix = source.replace('\\', "/");
        let normalized = if posix.starts_with('/') || posix.as_bytes().get(1) == Some(&b':') {
            normalize_snapshot_path(&posix, snapshot_root)
                .ok_or_else(|| format!("cargo test target '{source}' is outside the snapshot"))?
        } else {
            posix.strip_prefix("./").unwrap_or(&posix).to_string()
        };
        if !is_target_source_path(&normalized) {
            return Err(format!(
                "unsupported cargo test target header '{line}': \
                 only libtest targets with a source path are collectible"
            ));
        }
        targets.push(normalized);
    }
    Ok(targets)
}

/// Pair headers with sections by run order, merging repeated
/// sections of one target by name; every required target must appear.
fn aggregate_sections(
    headers: &[String],
    sections: &[ListSection],
    required_targets: &[String],
) -> Result<(Vec<CargoTestTarget>, usize), String> {
    if headers.is_empty() {
        return Err("cargo test ran no target; no collection payload was observed".to_string());
    }
    if headers.len() != sections.len() {
        return Err(format!(
            "cargo test list payload has {} target section(s) for {} running target(s)",
            sections.len(),
            headers.len()
        ));
    }
    let mut targets: Vec<CargoTestTarget> = Vec::new();
    for (source, section) in headers.iter().zip(sections) {
        let index = match targets.iter().position(|target| &target.source == source) {
            Some(index) => index,
            None => {
                targets.push(CargoTestTarget {
                    source: source.clone(),
                    tests: Vec::new(),
                    benchmarks: Vec::new(),
                });
                targets.len() - 1
            }
        };
        let target = &mut targets[index];
        for name in &section.tests {
            if !target.tests.contains(name) {
                target.tests.push(name.clone());
            }
        }
        for name in &section.benchmarks {
            if !target.benchmarks.contains(name) {
                target.benchmarks.push(name.clone());
            }
        }
    }
    let missing: Vec<&str> = required_targets
        .iter()
        .map(String::as_str)
        .filter(|required| !targets.iter().any(|target| target.source == *required))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "required cargo test target(s) did not run: {}",
            missing.join(", ")
        ));
    }
    let total_tests = targets.iter().map(|target| target.tests.len()).sum();
    Ok((targets, total_tests))
}

#[cfg(test)]
#[path = "cargo_test_tests.rs"]
mod tests;
