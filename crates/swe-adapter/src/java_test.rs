//! Actual Surefire collection over one verified toolchain.
//!
//! The run spawns the probed Maven by argv, never a shell:
//! offline, batch mode, against exactly the declared module's
//! `pom.xml`, compiling up to `test-compile` and then invoking
//! the pinned Surefire plugin goal
//! (`org.apache.maven.plugins:maven-surefire-plugin:<pin>:test`)
//! directly, so the Surefire that runs is the one the toolchain
//! probed and bound — never a lifecycle default. A declared
//! selection is passed as `-Dtest=...` and declared profiles
//! as `-P...`; both are echoed in `invocation` and in
//! `requested` tokens. The snapshot is a scratch
//! materialization: the module's `target` directory is removed
//! before spawning, because Maven writes build output there
//! anyway and a stale report or stale test class planted in
//! the tree must never survive into a fresh measurement.
//!
//! Counts are facts, not a verdict. A run completes only when
//! the console payload and the fresh XML reports agree: the
//! single final `Tests run:` summary must equal the sum of the
//! report suites (and the per-class lines, when tests ran), or
//! an explicit zero marker must be present (a final
//! `Tests run: 0` summary for a selection that matched a class
//! with no tests, or `No tests to run.` for a module with no
//! test classes). Missing, malformed, or disagreeing evidence,
//! a skipped-tests marker, a blocked stage, a spawn failure,
//! and a timeout are all `Failed` with `total_tests: None` —
//! absence is never read as a measured zero. Test failures and
//! errors are reported as counters on a completed run; whether
//! they fail a gate is the caller's binding decision, not this
//! layer's. Nothing here matches workflow text or activates a
//! rule: stage identity is validated and echoed for the caller.
//!
//! [`run_reactor_install`] is the multi-module companion: a
//! per-module `-f` collection cannot resolve a sibling reactor
//! artifact that was never installed, so the host first installs
//! the affected projects and their `-am` upstream closure into
//! a writable repository owned by this check (tests skipped),
//! then measures each module with the per-module run above.
//!
//! No candidate output is ever written to the trusted local
//! repository the toolchain was probed in. Every invocation uses
//! a writable repository inside the check's scratch root and
//! passes the trusted repository only as a read-only Maven
//! *tail* (`-Dmaven.repo.local.tail`), so provisioned plugins and
//! dependencies stay resolvable offline while installs and any
//! resolution markers land in the isolated writable copy. The
//! reactor install gets one stable writable repository (cleared
//! at the start of each install) that its following collections
//! read as an additional read-only tail; each collection gets
//! its own fresh writable repository removed when it finishes.
//! Two independent checks therefore cannot resolve each
//! other's reactor artifacts, and the shared cache is unchanged.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::java_native::JavaNativeRunStatus;
use crate::java_repo_isolation::{RepoGuard, collection_repo, reactor_repo, repo_args, reset_repo};
use crate::java_test_evaluate::evaluate_surefire_output;
use crate::java_test_report::read_reports;
use crate::java_toolchain::JavaToolchain;
use crate::ruff::absolutize;

/// One declared collection request: stage identity, the module
/// directory relative to the snapshot root (`""` is the root
/// module), an optional Surefire selection (`-Dtest` value),
/// and declared profile names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaTestRequest {
    /// Declared stage/job/step ids, echoed for workflow matching.
    pub stage_id: String,
    pub job: String,
    pub step: String,
    /// Repo-relative module directory holding `pom.xml`;
    /// empty selects the snapshot root module.
    pub module: String,
    /// Surefire `-Dtest` selection, or `None` for every test
    /// class in the module.
    pub selection: Option<String>,
    /// Declared Maven profile names (`-P`).
    pub profiles: Vec<String>,
}

impl JavaTestRequest {
    /// Deterministic requested tokens naming the exact stage
    /// binding, module, selection, and profiles asked for.
    pub fn requested_tokens(&self) -> Vec<String> {
        let mut tokens = vec![
            format!("stage:{}", self.stage_id),
            format!("job:{}", self.job),
            format!("step:{}", self.step),
            format!(
                "module:{}",
                if self.module.is_empty() {
                    "."
                } else {
                    &self.module
                }
            ),
            format!("selection:{}", self.selection.as_deref().unwrap_or("all")),
        ];
        tokens.extend(
            self.profiles
                .iter()
                .map(|profile| format!("profile:{profile}")),
        );
        tokens
    }
}

/// One executed test class, from its fresh Surefire report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaTestClass {
    /// Fully qualified class name from the report suite.
    pub name: String,
    /// Repo-relative report path under the module.
    pub report: String,
    pub tests: usize,
    pub failures: usize,
    pub errors: usize,
    pub skipped: usize,
}

/// Result of one collection run. The counters are populated
/// only on `Completed`, so a failed run (with
/// `total_tests: None`) can never read as a counted zero. A
/// completed zero is an observed zero for exactly the declared
/// module/selection: tests in other modules or other
/// selections are never summed in, because the invocation ran
/// one module's pom with the declared selection only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaTestRun {
    pub status: JavaNativeRunStatus,
    /// The pinned Surefire version of the probed toolchain.
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    pub stage_id: String,
    pub job: String,
    pub step: String,
    pub requested: Vec<String>,
    /// Declared module directory (`""` is the root module).
    pub module: String,
    pub selection: Option<String>,
    pub profiles: Vec<String>,
    /// Exact argv of the spawned Maven run, executable first.
    pub invocation: Vec<String>,
    /// Executed classes from fresh reports; empty on failure.
    pub classes: Vec<JavaTestClass>,
    pub total_tests: Option<usize>,
    pub failures: Option<usize>,
    pub errors: Option<usize>,
    pub skipped: Option<usize>,
    pub reason: Option<String>,
}

impl JavaTestRun {
    pub fn is_completed(&self) -> bool {
        self.status == JavaNativeRunStatus::Completed
    }
}

/// A validated request: deduplicated profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreparedRequest {
    module: String,
    selection: Option<String>,
    profiles: Vec<String>,
}

fn base_run(
    request: &JavaTestRequest,
    prepared: Option<&PreparedRequest>,
    version: Option<String>,
    invocation: Vec<String>,
) -> JavaTestRun {
    JavaTestRun {
        status: JavaNativeRunStatus::Failed,
        version,
        native_exit: None,
        stage_id: request.stage_id.clone(),
        job: request.job.clone(),
        step: request.step.clone(),
        requested: request.requested_tokens(),
        module: prepared.map_or_else(
            || request.module.clone(),
            |prepared| prepared.module.clone(),
        ),
        selection: prepared.map_or_else(
            || request.selection.clone(),
            |prepared| prepared.selection.clone(),
        ),
        profiles: prepared.map_or_else(
            || request.profiles.clone(),
            |prepared| prepared.profiles.clone(),
        ),
        invocation,
        classes: Vec::new(),
        total_tests: None,
        failures: None,
        errors: None,
        skipped: None,
        reason: None,
    }
}

pub(crate) fn failed(run: &mut JavaTestRun, reason: String) {
    run.status = JavaNativeRunStatus::Failed;
    run.reason = Some(reason);
}

/// Validate the stage binding, module path, selection, and
/// profiles. Mapping ids must be single clean tokens; the
/// module must be a normalized relative path; the selection
/// and profile names must be single argv tokens with no
/// whitespace or shell syntax.
fn prepare_request(request: &JavaTestRequest) -> Result<PreparedRequest, String> {
    for (label, value) in [
        ("stage id", &request.stage_id),
        ("job", &request.job),
        ("step", &request.step),
    ] {
        if !is_mapping_id(value) {
            return Err(format!("invalid java test {label} '{value}'"));
        }
    }
    if !is_module_path(&request.module) {
        return Err(format!(
            "invalid java test module path '{}'",
            request.module
        ));
    }
    if let Some(selection) = &request.selection
        && !is_selection(selection)
    {
        return Err(format!("invalid java test selection '{selection}'"));
    }
    let mut seen = BTreeSet::new();
    let mut profiles = Vec::new();
    for profile in &request.profiles {
        if !is_profile_name(profile) {
            return Err(format!("invalid Maven profile name '{profile}'"));
        }
        if seen.insert(profile.as_str()) {
            profiles.push(profile.clone());
        }
    }
    Ok(PreparedRequest {
        module: request.module.clone(),
        selection: request.selection.clone(),
        profiles,
    })
}

fn is_mapping_id(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub(crate) fn is_module_path(value: &str) -> bool {
    value.is_empty()
        || (!value.starts_with(['/', ':'])
            && !value.contains(['\\', '*', '?', '[', ':'])
            && !value.ends_with('/')
            && !value.chars().any(char::is_control)
            && value
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".." && part.trim() == part))
}

fn is_selection(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.trim() == value
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '.' | '$' | '*' | '#' | ',' | '!' | '-' | '+' | '?')
        })
}

pub(crate) fn is_profile_name(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The exact Maven argv (after the executable) for one
/// prepared request against one module pom, plus its display
/// tokens and the writable repository it owns. The Surefire goal
/// carries the probed pin verbatim; the trusted repository is a
/// read-only tail, never the writable local repository.
fn build_invocation(
    toolchain: &JavaToolchain,
    snapshot_root: &Path,
    module_pom: &Path,
    prepared: &PreparedRequest,
) -> (PathBuf, Vec<OsString>, Vec<String>) {
    let writable = collection_repo(snapshot_root);
    let (local_repo, repo_tail) = repo_args(
        &writable,
        &[&reactor_repo(snapshot_root), toolchain.local_repo()],
    );
    let mut args: Vec<OsString> = vec![
        OsString::from("-o"),
        OsString::from("-B"),
        OsString::from("-ntp"),
        local_repo,
        repo_tail,
        OsString::from("-f"),
        module_pom.as_os_str().to_os_string(),
    ];
    if !prepared.profiles.is_empty() {
        args.push(OsString::from("-P"));
        args.push(OsString::from(prepared.profiles.join(",")));
    }
    if let Some(selection) = &prepared.selection {
        args.push(OsString::from(format!("-Dtest={selection}")));
        args.push(OsString::from("-Dsurefire.failIfNoSpecifiedTests=false"));
    }
    args.push(OsString::from("test-compile"));
    args.push(OsString::from(format!(
        "org.apache.maven.plugins:maven-surefire-plugin:{}:test",
        toolchain.surefire_version()
    )));
    let display = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    (writable, args, display)
}

/// Remove the module's `target` directory (or the path itself
/// when it is a file or link) so no stale build output can
/// survive into the measurement. The snapshot is scratch;
/// Maven recreates the directory during the run.
fn clear_target(target: &Path) -> Result<(), String> {
    match fs::symlink_metadata(target) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("could not inspect {}: {err}", target.display())),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => fs::remove_file(target)
            .map_err(|err| format!("could not remove {}: {err}", target.display())),
        Ok(_) => fs::remove_dir_all(target)
            .map_err(|err| format!("could not remove {}: {err}", target.display())),
    }
}

/// Run collection for the declared module/selection with the
/// verified toolchain, killing the child tree once `timeout`
/// elapses. Spawned by argv with stdin closed; `JAVA_HOME` is
/// the probed JDK and ambient Maven option variables are
/// removed so they cannot alter the invocation.
pub fn run_surefire_collection(
    toolchain: &JavaToolchain,
    snapshot_root: &Path,
    request: &JavaTestRequest,
    timeout: Duration,
) -> JavaTestRun {
    let version = Some(toolchain.surefire_version().to_string());
    if timeout.is_zero() {
        let mut run = base_run(request, None, version, Vec::new());
        failed(&mut run, "timeout must be positive".to_string());
        return run;
    }
    let prepared = match prepare_request(request) {
        Ok(prepared) => prepared,
        Err(reason) => {
            let mut run = base_run(request, None, version, Vec::new());
            failed(&mut run, reason);
            return run;
        }
    };
    let root = absolutize(snapshot_root);
    if !root.is_dir() {
        let mut run = base_run(request, Some(&prepared), version, Vec::new());
        failed(
            &mut run,
            format!("snapshot root {} is not a directory", root.display()),
        );
        return run;
    }
    let module_dir = if prepared.module.is_empty() {
        root.clone()
    } else {
        root.join(&prepared.module)
    };
    let module_pom = module_dir.join("pom.xml");
    if !module_pom.is_file() {
        let mut run = base_run(request, Some(&prepared), version, Vec::new());
        failed(
            &mut run,
            format!(
                "no pom.xml for declared java test module '{}'",
                display_module(&prepared.module)
            ),
        );
        return run;
    }
    let (writable, args, display) = build_invocation(toolchain, &root, &module_pom, &prepared);
    let module_label = display_module(&prepared.module).to_string();
    let mut invocation = vec![toolchain.maven_executable().display().to_string()];
    invocation.extend(display);
    let mut run = base_run(request, Some(&prepared), version, invocation);
    if let Err(reason) = reset_repo(&writable) {
        failed(
            &mut run,
            format!("could not prepare isolated Maven repository: {reason}"),
        );
        return run;
    }
    let _repo_guard = RepoGuard(writable);
    if let Err(reason) = clear_target(&module_dir.join("target")) {
        failed(
            &mut run,
            format!("could not clear stale build output before collection: {reason}"),
        );
        return run;
    }
    let mut command = Command::new(toolchain.maven_executable());
    command
        .args(&args)
        .env("JAVA_HOME", toolchain.java_home())
        .env_remove("MAVEN_ARGS")
        .env_remove("MAVEN_OPTS")
        .env_remove("MAVEN_CONFIG")
        .current_dir(&module_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match run_with_timeout(&mut command, timeout) {
        SpawnOutcome::Finished {
            exit_code,
            stdout,
            stderr,
        } => {
            let reports = match read_reports(&module_dir, &prepared.module) {
                Ok(reports) => reports,
                Err(reason) => {
                    run.native_exit = exit_code;
                    failed(&mut run, reason);
                    return run;
                }
            };
            evaluate_surefire_output(exit_code, &stdout, &stderr, &reports, run)
        }
        SpawnOutcome::TimedOut => {
            failed(
                &mut run,
                format!(
                    "surefire collection for module '{module_label}' timed out after {}ms; \
                     killed before any count was read",
                    timeout.as_millis()
                ),
            );
            run
        }
        SpawnOutcome::StartFailed(status, reason) => {
            run.status = status;
            run.reason = Some(format!(
                "could not start surefire collection for module '{module_label}': {reason}"
            ));
            run
        }
        SpawnOutcome::OutputUnfinished => {
            failed(
                &mut run,
                "surefire collection output did not finish; no count was read".to_string(),
            );
            run
        }
    }
}

fn display_module(module: &str) -> &str {
    if module.is_empty() { "." } else { module }
}

enum SpawnOutcome {
    Finished {
        exit_code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    TimedOut,
    StartFailed(JavaNativeRunStatus, String),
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

/// Kill the child and, on Windows, its whole process tree:
/// Maven is a launcher script whose JVM (and Surefire's forked
/// test JVM) would otherwise outlive a timed-out run.
fn kill_child(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Spawn the configured command and wait for it under a
/// deadline, draining both pipes on threads so a full pipe
/// cannot deadlock the wait. On timeout the child tree is
/// killed and reaped; reader threads are detached rather than
/// joined, so no grandchild still holding a pipe can extend
/// the wait.
fn run_with_timeout(command: &mut Command, timeout: Duration) -> SpawnOutcome {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            let status = if err.kind() == std::io::ErrorKind::NotFound {
                JavaNativeRunStatus::MissingTool
            } else {
                JavaNativeRunStatus::Failed
            };
            return SpawnOutcome::StartFailed(status, err.to_string());
        }
    };
    let stdout_reader = child.stdout.take().map(spawn_reader);
    let stderr_reader = child.stderr.take().map(spawn_reader);
    let started = Instant::now();
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if started.elapsed() >= timeout {
                    kill_child(&mut child);
                    return SpawnOutcome::TimedOut;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => {
                kill_child(&mut child);
                return SpawnOutcome::StartFailed(JavaNativeRunStatus::Failed, err.to_string());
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

/// Outcome of installing reactor projects into the probed local
/// repository. Completed only on a zero exit; a failed install
/// never credits a dependent module run with a resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaInstallRun {
    pub status: JavaNativeRunStatus,
    /// The probed Maven version the install ran under.
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    /// The `-pl` selectors asked for, verbatim.
    pub requested: Vec<String>,
    pub reason: Option<String>,
}

impl JavaInstallRun {
    pub fn is_completed(&self) -> bool {
        self.status == JavaNativeRunStatus::Completed
    }
}

fn install_tail(stdout: &[u8], stderr: &[u8]) -> String {
    let texts = [
        String::from_utf8_lossy(stdout).into_owned(),
        String::from_utf8_lossy(stderr).into_owned(),
    ];
    let pick = |pred: &dyn Fn(&str) -> bool| -> Vec<String> {
        texts
            .iter()
            .flat_map(|text| text.lines())
            .filter(|line| pred(line))
            .map(|line| line.trim().to_string())
            .collect()
    };
    let mut errors =
        pick(&|line| line.contains("Failed to execute goal") || line.contains("Could not resolve"));
    if errors.is_empty() {
        errors = pick(&|line| line.contains("[ERROR]"));
    }
    if !errors.is_empty() {
        let tail: Vec<String> = errors.into_iter().rev().take(3).rev().collect();
        return tail.join(" ").chars().take(400).collect();
    }
    "no output".to_string()
}

/// Install the declared reactor projects and their `-am` upstream
/// closure into a writable repository owned by this check, tests
/// skipped, from the aggregator POM at `project` (`""` is the
/// snapshot root). `selectors` are `-pl` values relative to that
/// directory (`"."` is the project module itself). The trusted
/// local repository is a read-only tail so provisioned plugins
/// resolve offline, but candidate artifacts are never published
/// to the shared cache. Spawned by argv, offline, under the
/// probed JDK; nothing is downloaded or substituted on failure.
pub fn run_reactor_install(
    toolchain: &JavaToolchain,
    snapshot_root: &Path,
    project: &str,
    selectors: &[String],
    profiles: &[String],
    timeout: Duration,
) -> JavaInstallRun {
    let mut run = JavaInstallRun {
        status: JavaNativeRunStatus::Failed,
        version: Some(toolchain.maven_version().to_string()),
        native_exit: None,
        requested: selectors.to_vec(),
        reason: None,
    };
    let fail = |run: &mut JavaInstallRun, reason: String| {
        run.status = JavaNativeRunStatus::Failed;
        run.reason = Some(reason);
    };
    if timeout.is_zero() {
        fail(&mut run, "timeout must be positive".to_string());
        return run;
    }
    if !is_module_path(project) {
        fail(
            &mut run,
            format!("invalid java project path '{project}' for reactor install"),
        );
        return run;
    }
    if selectors.is_empty()
        || selectors
            .iter()
            .any(|sel| sel != "." && !is_module_path(sel))
    {
        fail(
            &mut run,
            "reactor install needs at least one clean relative selector".to_string(),
        );
        return run;
    }
    if profiles.iter().any(|p| !is_profile_name(p)) {
        fail(
            &mut run,
            "reactor install profile names must be clean Maven tokens".to_string(),
        );
        return run;
    }
    let root = absolutize(snapshot_root);
    let project_dir = if project.is_empty() {
        root.clone()
    } else {
        root.join(project)
    };
    let project_pom = project_dir.join("pom.xml");
    if !project_pom.is_file() {
        fail(
            &mut run,
            format!(
                "no pom.xml for declared java project '{}'",
                display_module(project)
            ),
        );
        return run;
    }
    let writable = reactor_repo(&root);
    if let Err(reason) = reset_repo(&writable) {
        fail(
            &mut run,
            format!("could not prepare isolated Maven repository: {reason}"),
        );
        return run;
    }
    let (local_repo, repo_tail) = repo_args(&writable, &[toolchain.local_repo()]);
    let mut args: Vec<OsString> = vec![
        OsString::from("-o"),
        OsString::from("-B"),
        OsString::from("-ntp"),
        local_repo,
        repo_tail,
        OsString::from("-f"),
        project_pom.as_os_str().to_os_string(),
        OsString::from("-pl"),
        OsString::from(selectors.join(",")),
        OsString::from("-am"),
    ];
    if !profiles.is_empty() {
        args.push(OsString::from("-P"));
        args.push(OsString::from(profiles.join(",")));
    }
    args.push(OsString::from("-DskipTests"));
    args.push(OsString::from("install"));
    let mut command = Command::new(toolchain.maven_executable());
    command
        .args(&args)
        .env("JAVA_HOME", toolchain.java_home())
        .env_remove("MAVEN_ARGS")
        .env_remove("MAVEN_OPTS")
        .env_remove("MAVEN_CONFIG")
        .current_dir(&project_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match run_with_timeout(&mut command, timeout) {
        SpawnOutcome::Finished {
            exit_code,
            stdout,
            stderr,
        } => {
            run.native_exit = exit_code;
            if exit_code == Some(0) {
                run.status = JavaNativeRunStatus::Completed;
            } else {
                fail(
                    &mut run,
                    format!(
                        "reactor install ended with native exit {exit_code:?}: {}",
                        install_tail(&stdout, &stderr)
                    ),
                );
            }
            run
        }
        SpawnOutcome::TimedOut => {
            fail(
                &mut run,
                format!(
                    "reactor install timed out after {}ms; killed before completion",
                    timeout.as_millis()
                ),
            );
            run
        }
        SpawnOutcome::StartFailed(status, reason) => {
            run.status = status;
            run.reason = Some(format!("reactor install could not spawn: {reason}"));
            run
        }
        SpawnOutcome::OutputUnfinished => {
            fail(
                &mut run,
                "reactor install output was not fully collected".to_string(),
            );
            run
        }
    }
}

#[cfg(test)]
#[path = "java_repo_isolation_tests.rs"]
mod isolation_tests;

#[cfg(test)]
#[path = "java_test_tests.rs"]
mod tests;
