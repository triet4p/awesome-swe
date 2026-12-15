//! Fresh CTest test listing over one generated build tree.
//!
//! The probed `ctest` from the verified toolchain lists the
//! tests of exactly one build tree, by argv only, with stdin
//! closed and a caller-supplied deadline:
//! `--test-dir <tree> --show-only=json-v1`, preceded by the
//! declared configuration (`-C`) and selections (`-R`, `-L`)
//! when the request names them. `--show-only` disables test
//! execution: no test body runs, and a test whose command
//! would fail or write a file if executed is only ever listed.
//! Counts are facts, not a verdict: this module binds no rule
//! and claims no pass or failure for any stage. It only
//! separates a measured listing — including a measured zero —
//! from a listing that could not be observed.
//!
//! Freshness is proven, never assumed from a stored output.
//! Every call spawns a new listing; no earlier output file is
//! read. Before spawning, the named tree must prove it is the
//! generated tree for the expected source root and build tree:
//! a generated `CTestTestfile.cmake` and `CMakeCache.txt` must
//! exist, and the build/source directories recorded in both
//! must name exactly the supplied paths. An unconfigured or
//! copied tree fails that proof — `ctest` alone would happily
//! list zero tests for a bare directory, and that pretended
//! zero is never credited here. A declared build configuration
//! must also agree with the cache: a generator's configuration
//! list, or a single-config build type, when the cache records
//! one.
//!
//! A listing completes only when the run exits 0 silently and
//! its stdout parses as one complete `ctestInfo` json-v1
//! document with the pinned shape: every test carrying a name
//! and a string command. Anything else — a timeout, a spawn
//! failure, output that cannot be read to the end, a non-zero
//! exit, unexplained stderr, malformed or wrong-kind json,
//! duplicate test names, or a test whose recorded
//! configuration disagrees with the requested one — is
//! `Incomplete` with no tests credited, so it can never read
//! as a measured zero. A completed zero is an observed zero
//! for exactly the named tree, configuration, and selection:
//! tests in other trees, configurations, or selections are
//! never summed in, because the invocation ran one tree with
//! the declared selections only. `completed_scopes` credits
//! the requested unit/configuration pair only on `Complete`.
//!
//! Loading a build tree's test files can execute CMake logic
//! those files contain, exactly as generation did; the caller
//! points this module only at trees a trusted recipe
//! generated. Test bodies are the one thing listing never
//! reaches. Source edits after generation do not change the
//! recorded identity: freshness against such edits is the
//! generating recipe's job, not this listing's. `ctest` may
//! maintain its `Testing/` logs inside the build tree; the
//! source tree is never written.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::cpp_scope::CppCompletedScope;
use crate::cpp_toolchain::CppToolchain;
use crate::ruff::snippet;

/// Completeness of one CTest collection observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CppTestCollectionStatus {
    /// Listed under the declared selection; possibly a
    /// measured zero.
    Complete,
    /// Could not be observed; absence here proves nothing
    /// and is never a zero.
    Incomplete,
}

impl CppTestCollectionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Incomplete => "incomplete",
        }
    }
}

/// One declared collection request: stage binding, credited
/// unit/configuration pair, absolute build tree and expected
/// source root, and optional `-C`/`-R`/`-L` selections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppTestCollectionRequest {
    /// Declared stage/job/step ids, echoed for matching.
    pub stage_id: String,
    pub job: String,
    pub step: String,
    /// Build/project unit this listing credits.
    pub unit: String,
    /// Opaque configuration signature of the requested
    /// configuration, credited alongside the unit.
    pub config_signature: String,
    /// Absolute generated build tree to list.
    pub build_tree: std::path::PathBuf,
    /// Absolute source root the tree must have been
    /// generated from.
    pub expected_source_root: std::path::PathBuf,
    /// Build configuration (`-C`) to list under, if any.
    pub build_config: Option<String>,
    /// Test-name regex selection (`-R`), if any.
    pub test_regex: Option<String>,
    /// Label regex selection (`-L`), if any.
    pub label_regex: Option<String>,
}

impl CppTestCollectionRequest {
    /// Deterministic requested tokens naming the exact
    /// stage binding, unit, configuration, and selections
    /// asked for. Paths are deliberately absent: tokens
    /// never embed machine-specific locations.
    pub fn requested_tokens(&self) -> Vec<String> {
        vec![
            format!("stage:{}", self.stage_id),
            format!("job:{}", self.job),
            format!("step:{}", self.step),
            format!("unit:{}", self.unit),
            format!("config:{}", self.config_signature),
            format!(
                "build-config:{}",
                self.build_config.as_deref().unwrap_or("all")
            ),
            format!("test-regex:{}", self.test_regex.as_deref().unwrap_or("all")),
            format!(
                "label-regex:{}",
                self.label_regex.as_deref().unwrap_or("all")
            ),
        ]
    }
}

/// One test named by a completed listing: its name, the
/// command argv recorded for it, its labels, and the
/// configuration the listing recorded for it, when any. The
/// command is listing data only; it is never executed here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppCollectedTest {
    pub name: String,
    pub command: Vec<String>,
    pub labels: Vec<String>,
    pub config: Option<String>,
}

/// Result of one collection observation. `tests` and
/// `completed_scopes` are populated only on `Complete`, so a
/// blocked, malformed, or stale observation (with
/// `total_tests() == None`) can never read as a counted zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppTestCollection {
    pub status: CppTestCollectionStatus,
    /// The pinned `ctest` version of the probed toolchain.
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    pub stage_id: String,
    pub job: String,
    pub step: String,
    pub requested: Vec<String>,
    pub unit: String,
    pub config_signature: String,
    /// Display form of the build tree named by the request.
    pub build_tree: String,
    pub build_config: Option<String>,
    pub test_regex: Option<String>,
    pub label_regex: Option<String>,
    /// Spawned `ctest` argv, executable first; empty if
    /// no run was spawned.
    pub invocation: Vec<String>,
    /// Observed tests; empty unless `Complete`.
    pub tests: Vec<CppCollectedTest>,
    /// The requested pair, credited only on `Complete`.
    pub completed_scopes: Vec<CppCompletedScope>,
    pub reason: Option<String>,
}

impl CppTestCollection {
    pub fn is_complete(&self) -> bool {
        self.status == CppTestCollectionStatus::Complete
    }

    /// The observed test count: `Some` only on a completed
    /// listing, where zero is a measured zero for exactly
    /// the named tree/configuration/selection.
    pub fn total_tests(&self) -> Option<usize> {
        self.is_complete().then_some(self.tests.len())
    }

    fn incomplete(
        request: &CppTestCollectionRequest,
        version: Option<String>,
        native_exit: Option<i32>,
        invocation: Vec<String>,
        reason: String,
    ) -> Self {
        Self {
            status: CppTestCollectionStatus::Incomplete,
            version,
            native_exit,
            stage_id: request.stage_id.clone(),
            job: request.job.clone(),
            step: request.step.clone(),
            requested: request.requested_tokens(),
            unit: request.unit.clone(),
            config_signature: request.config_signature.clone(),
            build_tree: request.build_tree.display().to_string(),
            build_config: request.build_config.clone(),
            test_regex: request.test_regex.clone(),
            label_regex: request.label_regex.clone(),
            invocation,
            tests: Vec::new(),
            completed_scopes: Vec::new(),
            reason: Some(reason),
        }
    }
}

/// Observe the fresh CTest listing of the request's build
/// tree under its declared configuration and selection,
/// killing the child tree once `timeout` elapses. Spawned by
/// argv with stdin closed; the probed `ctest` executable is
/// the one that runs, and `--show-only=json-v1` keeps test
/// bodies from ever executing.
pub fn collect_tests(
    toolchain: &CppToolchain,
    request: &CppTestCollectionRequest,
    timeout: Duration,
) -> CppTestCollection {
    let version = Some(toolchain.ctest_version().to_string());
    if timeout.is_zero() {
        return CppTestCollection::incomplete(
            request,
            version,
            None,
            Vec::new(),
            "collection timeout must be positive; a zero deadline observes nothing".to_string(),
        );
    }
    if let Err(reason) = validate_request(request) {
        return CppTestCollection::incomplete(request, version, None, Vec::new(), reason);
    }
    if let Err(reason) = check_tree_identity(request) {
        return CppTestCollection::incomplete(request, version, None, Vec::new(), reason);
    }

    let ctest = toolchain.ctest_executable();
    let mut argv: Vec<String> = vec![
        "--test-dir".to_string(),
        request.build_tree.display().to_string(),
        "--show-only=json-v1".to_string(),
    ];
    if let Some(config) = &request.build_config {
        argv.push("-C".to_string());
        argv.push(config.clone());
    }
    if let Some(regex) = &request.test_regex {
        argv.push("-R".to_string());
        argv.push(regex.clone());
    }
    if let Some(regex) = &request.label_regex {
        argv.push("-L".to_string());
        argv.push(regex.clone());
    }
    let mut invocation = vec![ctest.display().to_string()];
    invocation.extend(argv.iter().cloned());

    let mut command = Command::new(ctest);
    command
        .args(&argv)
        .current_dir(&request.build_tree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match run_with_timeout(&mut command, timeout) {
        SpawnOutcome::StartFailed(reason) => CppTestCollection::incomplete(
            request,
            version,
            None,
            invocation,
            format!("could not start ctest listing: {reason}"),
        ),
        SpawnOutcome::TimedOut => CppTestCollection::incomplete(
            request,
            version,
            None,
            invocation,
            format!(
                "ctest listing timed out after {}ms; no count was read",
                timeout.as_millis()
            ),
        ),
        SpawnOutcome::OutputUnfinished => CppTestCollection::incomplete(
            request,
            version,
            None,
            invocation,
            "ctest listing output did not finish; no count was read".to_string(),
        ),
        SpawnOutcome::Finished {
            exit_code,
            stdout,
            stderr,
        } => match classify_listing(exit_code, &stdout, &stderr, request.build_config.as_deref()) {
            Ok(tests) => {
                let mut run = CppTestCollection::incomplete(
                    request,
                    version,
                    exit_code,
                    invocation,
                    String::new(),
                );
                run.status = CppTestCollectionStatus::Complete;
                run.tests = tests;
                run.completed_scopes = vec![CppCompletedScope {
                    unit: request.unit.clone(),
                    config_signature: request.config_signature.clone(),
                }];
                run.reason = None;
                run
            }
            Err(reason) => CppTestCollection::incomplete(
                request,
                version,
                exit_code,
                invocation,
                format!("ctest listing could not be classified: {reason}"),
            ),
        },
    }
}

/// Validate the stage binding, unit/configuration identity,
/// selections, and the absolute tree/root paths. Pure, so
/// request-shape failures are testable without spawning.
fn validate_request(request: &CppTestCollectionRequest) -> Result<(), String> {
    for (label, value) in [
        ("stage id", &request.stage_id),
        ("job", &request.job),
        ("step", &request.step),
        ("unit", &request.unit),
    ] {
        if !is_mapping_id(value) {
            return Err(format!("invalid collection {label} '{value}'"));
        }
    }
    if !is_mapping_id(&request.config_signature) {
        return Err(format!(
            "invalid collection config signature '{}'",
            request.config_signature
        ));
    }
    if !request.build_tree.is_absolute() {
        return Err(format!(
            "build tree '{}' is not absolute; the listed tree must not depend on the working directory",
            request.build_tree.display()
        ));
    }
    if !request.expected_source_root.is_absolute() {
        return Err(format!(
            "expected source root '{}' is not absolute; tree identity must not depend on the working directory",
            request.expected_source_root.display()
        ));
    }
    if let Some(config) = &request.build_config
        && !is_config_name(config)
    {
        return Err(format!("invalid collection build config '{config}'"));
    }
    for (label, value) in [
        ("test regex", &request.test_regex),
        ("label regex", &request.label_regex),
    ] {
        if let Some(regex) = value
            && !is_selection_regex(regex)
        {
            return Err(format!("invalid collection {label} '{regex}'"));
        }
    }
    Ok(())
}

fn is_mapping_id(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn is_config_name(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn is_selection_regex(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.trim() == value
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Prove the named tree is the generated tree for the
/// expected source root: the generated test file and cache
/// exist, both record exactly the supplied build tree and
/// source root, and a declared build configuration agrees
/// with the cache. Any mismatch is a stale tree — metadata
/// generated for some other place or snapshot — and is
/// incomplete before anything is spawned.
fn check_tree_identity(request: &CppTestCollectionRequest) -> Result<(), String> {
    let tree = &request.build_tree;
    if !tree.is_dir() {
        return Err(format!(
            "build tree '{}' is not a readable directory; no collection was observed",
            tree.display()
        ));
    }
    let testfile = tree.join("CTestTestfile.cmake");
    let testfile_text = match fs::read_to_string(&testfile) {
        Ok(text) => text,
        Err(err) => {
            return Err(format!(
                "stale or unconfigured build tree '{}': no readable generated CTestTestfile.cmake ({err}); \
                 ctest would list zero tests here and that pretended zero proves nothing",
                tree.display()
            ));
        }
    };
    let recorded_build = generated_header(&testfile_text, "Build directory");
    let recorded_source = generated_header(&testfile_text, "Source directory");
    match (recorded_build, recorded_source) {
        (Some(build), Some(source))
            if same_path_spelling(build, tree)
                && same_path_spelling(source, &request.expected_source_root) => {}
        _ => {
            return Err(format!(
                "stale build tree '{}': its generated test file does not record this build tree \
                 and expected source root; the listing would describe another tree or snapshot",
                tree.display()
            ));
        }
    }

    let cache_path = tree.join("CMakeCache.txt");
    let cache_text = match fs::read_to_string(&cache_path) {
        Ok(text) => text,
        Err(err) => {
            return Err(format!(
                "stale build tree '{}': no readable CMakeCache.txt ({err}); \
                 the tree cannot be tied to the expected source root",
                tree.display()
            ));
        }
    };
    let cache = cache_values(&cache_text);
    let cache_matches = cache
        .get("CMAKE_CACHEFILE_DIR")
        .is_some_and(|value| same_path_spelling(value, tree))
        && cache
            .get("CMAKE_HOME_DIRECTORY")
            .is_some_and(|value| same_path_spelling(value, &request.expected_source_root));
    if !cache_matches {
        return Err(format!(
            "stale build tree '{}': its cache does not record this build tree \
             and expected source root; the listing would describe another tree or snapshot",
            tree.display()
        ));
    }

    if let Some(config) = &request.build_config {
        let known = match cache.get("CMAKE_CONFIGURATION_TYPES") {
            Some(list) if !list.trim().is_empty() => {
                Some(list.split(';').map(str::trim).collect::<Vec<_>>())
            }
            _ => match cache.get("CMAKE_BUILD_TYPE") {
                Some(build_type) if !build_type.trim().is_empty() => Some(vec![build_type.trim()]),
                _ => None,
            },
        };
        if let Some(known) = known
            && !known.contains(&config.as_str())
        {
            return Err(format!(
                "stale build configuration '{config}' for build tree '{}': \
                 the tree was generated for [{}]",
                tree.display(),
                known.join(", ")
            ));
        }
    }
    Ok(())
}

/// The value of a generated `# <label>: <value>` header line.
fn generated_header<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let prefix = format!("# {label}:");
    text.lines()
        .find_map(|line| line.trim_end().strip_prefix(&prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Cache entries as `KEY` -> value, from `KEY:TYPE=value`
/// lines; comment and value-less lines carry no entry.
fn cache_values(text: &str) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.split(':').next().unwrap_or(key).trim();
            if !key.is_empty() {
                values.insert(key.to_string(), value.trim().to_string());
            }
        }
    }
    values
}

/// Compare a path recorded in generated metadata with a
/// supplied path: separators and a trailing slash never
/// matter, and on Windows neither does letter case.
fn same_path_spelling(recorded: &str, expected: &Path) -> bool {
    fn normalize(text: &str) -> String {
        text.trim()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string()
    }
    let recorded = normalize(recorded);
    let expected = normalize(&expected.display().to_string());
    #[cfg(windows)]
    {
        recorded.eq_ignore_ascii_case(&expected)
    }
    #[cfg(not(windows))]
    {
        recorded == expected
    }
}

/// Decide the observed tests from one finished run's exit
/// and output. Pure, so exit/payload agreement is testable
/// without spawning anything. Exit 0, silent stderr, and one
/// complete json-v1 document whose every test is well-formed
/// is the only completed shape — a measured zero included;
/// anything else is unclassifiable rather than guessed.
fn classify_listing(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    requested_config: Option<&str>,
) -> Result<Vec<CppCollectedTest>, String> {
    let stderr_text = String::from_utf8_lossy(stderr);
    match classify_listing_inner(exit_code, stdout, &stderr_text, requested_config) {
        Ok(tests) => Ok(tests),
        Err(reason) => Err(format!(
            "{reason}; exit {exit_code:?}, stdout {}, stderr {}",
            snippet(&String::from_utf8_lossy(stdout)),
            snippet(&stderr_text)
        )),
    }
}

fn classify_listing_inner(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr_text: &str,
    requested_config: Option<&str>,
) -> Result<Vec<CppCollectedTest>, String> {
    if exit_code != Some(0) {
        return Err("listing run did not exit successfully".to_string());
    }
    if !stderr_text.trim().is_empty() {
        return Err("listing run wrote unexplained stderr".to_string());
    }
    let text =
        std::str::from_utf8(stdout).map_err(|err| format!("listing stdout is not UTF-8: {err}"))?;
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|err| format!("malformed listing json: {err}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "listing json is not an object".to_string())?;
    if object.get("kind").and_then(|kind| kind.as_str()) != Some("ctestInfo") {
        return Err("listing json kind is not ctestInfo".to_string());
    }
    let version = object
        .get("version")
        .and_then(|version| version.as_object())
        .ok_or_else(|| "listing json has no version object".to_string())?;
    if version.get("major").and_then(|major| major.as_i64()) != Some(1)
        || version
            .get("minor")
            .and_then(|minor| minor.as_i64())
            .is_none()
    {
        return Err("unsupported listing json version".to_string());
    }
    if let Some(graph) = object.get("backtraceGraph")
        && !graph.is_object()
    {
        return Err("listing backtraceGraph is not an object".to_string());
    }
    let entries = object
        .get("tests")
        .and_then(|tests| tests.as_array())
        .ok_or_else(|| "listing json has no tests array".to_string())?;

    let mut tests: Vec<CppCollectedTest> = Vec::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for entry in entries {
        let entry = entry
            .as_object()
            .ok_or_else(|| "listing test entry is not an object".to_string())?;
        let name = entry
            .get("name")
            .and_then(|name| name.as_str())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "listing test entry has no name".to_string())?
            .to_string();
        if !names.insert(name.clone()) {
            return Err(format!("listing names test '{name}' more than once"));
        }
        let command_values = entry
            .get("command")
            .and_then(|command| command.as_array())
            .filter(|command| !command.is_empty())
            .ok_or_else(|| format!("listing test '{name}' has no command array"))?;
        let mut command: Vec<String> = Vec::with_capacity(command_values.len());
        for token in command_values {
            let token = token
                .as_str()
                .ok_or_else(|| format!("listing test '{name}' command is not all strings"))?;
            command.push(token.to_string());
        }
        let config = match entry.get("config") {
            None => None,
            Some(value) => Some(
                value
                    .as_str()
                    .ok_or_else(|| format!("listing test '{name}' config is not a string"))?
                    .to_string(),
            ),
        };
        if let (Some(wanted), Some(observed)) = (requested_config, &config)
            && wanted != observed
        {
            return Err(format!(
                "listing test '{name}' is recorded for configuration '{observed}', not the requested '{wanted}'"
            ));
        }
        let mut labels: Vec<String> = Vec::new();
        if let Some(properties) = entry.get("properties") {
            let properties = properties
                .as_array()
                .ok_or_else(|| format!("listing test '{name}' properties is not an array"))?;
            for property in properties {
                let property = property
                    .as_object()
                    .ok_or_else(|| format!("listing test '{name}' property is not an object"))?;
                let prop_name = property
                    .get("name")
                    .and_then(|prop| prop.as_str())
                    .ok_or_else(|| format!("listing test '{name}' property has no name"))?;
                if prop_name != "LABELS" {
                    continue;
                }
                let prop_value = property
                    .get("value")
                    .ok_or_else(|| format!("listing test '{name}' LABELS has no value"))?;
                match prop_value {
                    serde_json::Value::Array(items) => {
                        for item in items {
                            let label = item.as_str().ok_or_else(|| {
                                format!("listing test '{name}' LABELS is not all strings")
                            })?;
                            labels.push(label.to_string());
                        }
                    }
                    serde_json::Value::String(single) => labels.push(single.clone()),
                    _ => {
                        return Err(format!(
                            "listing test '{name}' LABELS is neither a string nor an array"
                        ));
                    }
                }
            }
        }
        tests.push(CppCollectedTest {
            name,
            command,
            labels,
            config,
        });
    }
    Ok(tests)
}

/// Drain one piped stream to its end on a thread, reporting
/// the bytes over a channel so the wait stays bounded even
/// if a grandchild keeps the pipe open.
fn spawn_reader<R: Read + Send + 'static>(from: R) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = from;
        let mut buffer = Vec::new();
        let _ = reader.read_to_end(&mut buffer);
        let _ = sender.send(buffer);
    });
    receiver
}

/// Kill the child and, on Windows, its whole process tree:
/// a listing that loads a looping test file must not leave
/// the loader's children behind after a timeout.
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

/// Spawn the listing command and wait for it under a
/// deadline, draining both pipes on threads so a full pipe
/// cannot deadlock the wait. On timeout the child tree is
/// killed and reaped; reader threads are detached rather
/// than joined, so no grandchild still holding a pipe can
/// extend the wait.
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
                    kill_child(&mut child);
                    return SpawnOutcome::TimedOut;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => {
                kill_child(&mut child);
                return SpawnOutcome::StartFailed(err.to_string());
            }
        }
    };
    // Bound the drain too: readers report over a channel, so
    // a grandchild still holding a pipe cannot extend the
    // wait past this grace period after the child has exited.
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

/// How one spawned listing run ended, before classification.
enum SpawnOutcome {
    Finished {
        exit_code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    StartFailed(String),
    TimedOut,
    OutputUnfinished,
}

#[cfg(test)]
#[path = "cpp_test_collection_tests.rs"]
mod tests;
