//! Native format and compile/lint runs over a verified Java
//! toolchain.
//!
//! Every run spawns the absolute executables of one already-probed
//! [`JavaToolchain`] by argv, never a shell, with stdin closed and
//! absolute snapshot paths, so neither the candidate's layout nor
//! whitespace in a path can alter the invocation. The formatter
//! runs google-java-format check-only (`--dry-run
//! --set-exit-if-changed`): a completed run with listed paths is
//! formatting drift, never a tool failure, and no source file is
//! written. Compilation runs the probed `javac` either plain
//! (compile-only) or with the pinned Error Prone plugin; class
//! files go to a caller output directory outside the snapshot,
//! so a run never writes into the tree it measures.
//!
//! Diagnostics are data. Each `javac`/Error Prone diagnostic
//! becomes one [`JavaDiagnostic`] (severity, optional native code
//! such as an Error Prone check name or a `-Xlint` category,
//! repo-relative path, 1-based line/column, first-line message),
//! and `-Xlint:all` is passed explicitly so lint warnings surface
//! as diagnostics instead of being decided by the run. Statuses
//! stay measurement-shaped: a native exit code is kept in
//! `native_exit` for evidence but never mapped to a caller
//! verdict here. Exit/payload disagreement (exit 0 with error
//! diagnostics, exit 1 with none, summary counts that do not
//! match the parsed diagnostics, unexpected stdout, a crash
//! exit) is [`JavaNativeRunStatus::Failed`] with a `reason`,
//! never an empty diagnostic set, and an Error Prone diagnostic
//! is distinguishable from compile-only by the run mode plus its
//! check-name code.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::java_classpath::resolve_runtime_classpath;
use crate::java_diagnostics::parse_diagnostics;
use crate::java_toolchain::JavaToolchain;
use crate::ruff::{absolutize, normalize_snapshot_path, path_to_repo_string, snippet};

/// Packages of `jdk.compiler` the formatter and Error Prone
/// access reflectively on modular JDKs; passed as
/// `--add-exports ...=ALL-UNNAMED` (to the `java` launcher for
/// the formatter, via `-J` to the `javac` launcher for the
/// plugin).
const JAVAC_EXPORTS: &[&str] = &[
    "api",
    "file",
    "parser",
    "tree",
    "util",
    "code",
    "comp",
    "main",
    // Error Prone's ASTHelpersSuggestions reads JavacElements
    // while scanning method invocations, so the model package
    // must be exported too.
    "model",
    "processing",
    "jvm",
];

const FORMATTER_MAIN: &str = "com.google.googlejavaformat.java.Main";

/// Outcome of one required native Java run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JavaNativeRunStatus {
    /// The run spawned and its payload was consistent.
    Completed,
    /// A probed executable vanished before spawning.
    MissingTool,
    /// A component the run needs (a classpath jar) is absent.
    MissingComponent,
    /// Spawn, scope, exit, or payload failure.
    Failed,
}

impl JavaNativeRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::MissingTool => "missing_tool",
            Self::MissingComponent => "missing_component",
            Self::Failed => "failed",
        }
    }
}

/// Result of one formatter check-only run. `reformatted` is
/// populated only when the status is
/// [`JavaNativeRunStatus::Completed`]; `version` is the pinned
/// formatter version of the probed toolchain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaFormatRun {
    pub status: JavaNativeRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    /// Repository-relative target paths with `/` separators.
    pub targets: Vec<String>,
    /// Repository-relative paths the formatter would reformat,
    /// in report order. Non-empty exactly for completed drift.
    pub reformatted: Vec<String>,
    pub reason: Option<String>,
}

impl JavaFormatRun {
    pub fn is_completed(&self) -> bool {
        self.status == JavaNativeRunStatus::Completed
    }

    /// Completed and at least one target would be reformatted.
    pub fn needs_format(&self) -> bool {
        self.is_completed() && !self.reformatted.is_empty()
    }
}

/// One compiler diagnostic. `code` is the native bracketed name
/// when the tool emitted one (an Error Prone check name such as
/// `DeadException`, or a `-Xlint` category such as
/// `deprecation`), and `None` for plain compiler errors.
/// `severity` is `error`, `warning`, or `note`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaDiagnostic {
    pub code: Option<String>,
    pub severity: String,
    /// Repository-relative path with `/` separators.
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Which compiler configuration produced a compile run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JavaCompileMode {
    /// Plain probed `javac` (plus `-Xlint:all`).
    CompileOnly,
    /// Probed `javac` with the pinned Error Prone plugin.
    ErrorProne,
}

impl JavaCompileMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CompileOnly => "javac",
            Self::ErrorProne => "error_prone",
        }
    }
}

/// Result of one compilation run. `diagnostics` is populated
/// only when the status is [`JavaNativeRunStatus::Completed`];
/// `version` is the probed JDK version and `error_prone_version`
/// the pinned Error Prone version on Error Prone runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaCompileRun {
    pub status: JavaNativeRunStatus,
    pub mode: JavaCompileMode,
    pub version: Option<String>,
    pub error_prone_version: Option<String>,
    pub native_exit: Option<i32>,
    /// Repository-relative source paths with `/` separators.
    pub targets: Vec<String>,
    pub diagnostics: Vec<JavaDiagnostic>,
    pub reason: Option<String>,
}

impl JavaCompileRun {
    pub fn is_completed(&self) -> bool {
        self.status == JavaNativeRunStatus::Completed
    }
}

fn failed_format(
    status: JavaNativeRunStatus,
    version: Option<String>,
    targets: Vec<String>,
    reason: String,
) -> JavaFormatRun {
    JavaFormatRun {
        status,
        version,
        native_exit: None,
        targets,
        reformatted: Vec::new(),
        reason: Some(reason),
    }
}

fn failed_compile(
    status: JavaNativeRunStatus,
    mode: JavaCompileMode,
    toolchain: &JavaToolchain,
    targets: Vec<String>,
    reason: String,
) -> JavaCompileRun {
    JavaCompileRun {
        status,
        mode,
        version: Some(toolchain.jdk_version().to_string()),
        error_prone_version: (mode == JavaCompileMode::ErrorProne)
            .then(|| toolchain.error_prone_version().to_string()),
        native_exit: None,
        targets,
        diagnostics: Vec::new(),
        reason: Some(reason),
    }
}

/// Validate requested targets against the snapshot: non-empty,
/// normalized relative paths, no duplicates, each an existing
/// regular file under the snapshot root. Returns the absolute
/// root, the repo-relative strings, and the absolute paths in
/// request order.
fn validate_targets(
    snapshot_root: &Path,
    targets: &[PathBuf],
    what: &str,
) -> Result<(PathBuf, Vec<String>, Vec<PathBuf>), String> {
    if targets.is_empty() {
        return Err(format!("no {what} targets were requested"));
    }
    let root = absolutize(snapshot_root);
    let mut strings: Vec<String> = Vec::with_capacity(targets.len());
    let mut absolute: Vec<PathBuf> = Vec::with_capacity(targets.len());
    let mut seen: HashSet<String> = HashSet::new();
    for target in targets {
        let Some(string) = path_to_repo_string(target) else {
            return Err(format!(
                "{what} target '{}' is not a normalized relative path",
                target.display()
            ));
        };
        if !seen.insert(string.clone()) {
            return Err(format!("{what} target '{string}' is requested twice"));
        }
        let path = root.join(target);
        if !path.is_file() {
            return Err(format!(
                "{what} target '{string}' is not a file under the snapshot root '{}'",
                root.display()
            ));
        }
        strings.push(string);
        absolute.push(path);
    }
    Ok((root, strings, absolute))
}

/// The repo-relative strings for a failed-before-validation run,
/// populated only when every target converted cleanly.
fn target_strings(targets: &[PathBuf]) -> Vec<String> {
    let strings: Vec<Option<String>> = targets.iter().map(|t| path_to_repo_string(t)).collect();
    if strings.iter().all(Option::is_some) {
        strings.into_iter().map(Option::unwrap).collect()
    } else {
        Vec::new()
    }
}

/// Build the `-cp` argument for one pinned tool from its POM's
/// runtime closure in the toolchain's local repository. A
/// resolution failure is a missing component (the pinned local
/// repository is incomplete); only the join itself can fail.
fn tool_classpath(
    toolchain: &JavaToolchain,
    jar: &Path,
    tool: &str,
) -> Result<std::ffi::OsString, (JavaNativeRunStatus, String)> {
    let pom = jar.with_extension("pom");
    let paths = resolve_runtime_classpath(toolchain.local_repo(), &pom).map_err(|reason| {
        (
            JavaNativeRunStatus::MissingComponent,
            format!("cannot build the {tool} classpath: {reason}"),
        )
    })?;
    env_join(&paths).map_err(|reason| {
        (
            JavaNativeRunStatus::Failed,
            format!("cannot build the {tool} classpath: {reason}"),
        )
    })
}

fn env_join(paths: &[PathBuf]) -> Result<std::ffi::OsString, String> {
    std::env::join_paths(paths).map_err(|err| format!("{err}"))
}

fn spawn_failure(status: &mut JavaNativeRunStatus, err: &io::Error, what: &str) -> String {
    if err.kind() == io::ErrorKind::NotFound {
        *status = JavaNativeRunStatus::MissingTool;
    }
    format!("could not start {what}: {err}")
}

/// Run google-java-format check-only with the verified toolchain
/// over `targets` (relative to `snapshot_root`). `--dry-run`
/// guarantees no file is written.
pub fn run_format_check(
    toolchain: &JavaToolchain,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> JavaFormatRun {
    let version = toolchain.formatter_version().to_string();
    let (root, strings, absolute) = match validate_targets(snapshot_root, targets, "format") {
        Ok(validated) => validated,
        Err(reason) => {
            return failed_format(
                JavaNativeRunStatus::Failed,
                Some(version),
                target_strings(targets),
                reason,
            );
        }
    };
    let classpath = match tool_classpath(toolchain, toolchain.formatter_jar(), "formatter") {
        Ok(classpath) => classpath,
        Err((status, reason)) => {
            return failed_format(status, Some(version), strings, reason);
        }
    };
    let mut command = Command::new(toolchain.java_executable());
    for package in JAVAC_EXPORTS {
        command.arg(format!(
            "--add-exports=jdk.compiler/com.sun.tools.javac.{package}=ALL-UNNAMED"
        ));
    }
    command
        .arg("-cp")
        .arg(&classpath)
        .arg(FORMATTER_MAIN)
        .arg("--dry-run")
        .arg("--set-exit-if-changed");
    for path in &absolute {
        command.arg(path);
    }
    let spawned = command.stdin(Stdio::null()).current_dir(&root).output();
    match spawned {
        Ok(output) => evaluate_format_output(
            output.status.code(),
            &output.stdout,
            &output.stderr,
            &root,
            &strings,
            version,
        ),
        Err(err) => {
            let mut status = JavaNativeRunStatus::Failed;
            let reason = spawn_failure(&mut status, &err, "formatter check");
            failed_format(status, Some(version), strings, reason)
        }
    }
}

/// Decide a format run from one finished process. Pure, so
/// exit/payload agreement is testable without spawning. Exit 0
/// with no paths is clean; exit 1 with listed paths and no
/// stderr is drift; exit 1 with stderr means the formatter could
/// not process a file (for example a syntax error), which is a
/// failure, never drift.
fn evaluate_format_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    targets: &[String],
    version: String,
) -> JavaFormatRun {
    let make = |status, native_exit, reformatted, reason| JavaFormatRun {
        status,
        version: Some(version.clone()),
        native_exit,
        targets: targets.to_vec(),
        reformatted,
        reason,
    };
    let err_text = snippet(&String::from_utf8_lossy(stderr));
    let failed = |native_exit, reason| {
        make(
            JavaNativeRunStatus::Failed,
            native_exit,
            Vec::new(),
            Some(reason),
        )
    };
    if !err_text.is_empty() {
        return failed(
            exit_code,
            format!("formatter reported errors on exit {exit_code:?}: {err_text}"),
        );
    }
    let text = match std::str::from_utf8(stdout) {
        Ok(text) => text,
        Err(err) => {
            return failed(
                exit_code,
                format!("formatter stdout is not valid UTF-8: {err}"),
            );
        }
    };
    let requested: HashSet<&str> = targets.iter().map(String::as_str).collect();
    let mut reformatted: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        let Some(path) = normalize_snapshot_path(line, snapshot_root) else {
            return failed(
                exit_code,
                format!(
                    "formatter reported '{line}', which is outside the snapshot root '{}'",
                    snapshot_root.display()
                ),
            );
        };
        if !requested.contains(path.as_str()) {
            return failed(
                exit_code,
                format!("formatter reported '{path}', which is not a requested target"),
            );
        }
        if reformatted.contains(&path) {
            return failed(exit_code, format!("formatter reported '{path}' twice"));
        }
        reformatted.push(path);
    }
    match exit_code {
        Some(0) if reformatted.is_empty() => {
            make(JavaNativeRunStatus::Completed, exit_code, reformatted, None)
        }
        Some(1) if !reformatted.is_empty() => {
            make(JavaNativeRunStatus::Completed, exit_code, reformatted, None)
        }
        Some(code) => failed(
            exit_code,
            format!(
                "formatter exit {code} is inconsistent with {} reformatted file(s)",
                reformatted.len()
            ),
        ),
        None => failed(exit_code, "formatter gave no exit code".to_string()),
    }
}

/// Run the probed `javac` compile-only over `sources` (relative
/// to `snapshot_root`), writing classes to `output_dir`, which
/// must lie outside the snapshot.
pub fn run_javac(
    toolchain: &JavaToolchain,
    snapshot_root: &Path,
    sources: &[PathBuf],
    output_dir: &Path,
) -> JavaCompileRun {
    run_compile(
        toolchain,
        JavaCompileMode::CompileOnly,
        snapshot_root,
        sources,
        output_dir,
    )
}

/// Run the probed `javac` with the pinned Error Prone plugin over
/// `sources` (relative to `snapshot_root`), writing classes to
/// `output_dir`, which must lie outside the snapshot. Diagnostics
/// the plain compiler would not produce surface with their Error
/// Prone check name as `code`.
pub fn run_error_prone(
    toolchain: &JavaToolchain,
    snapshot_root: &Path,
    sources: &[PathBuf],
    output_dir: &Path,
) -> JavaCompileRun {
    run_compile(
        toolchain,
        JavaCompileMode::ErrorProne,
        snapshot_root,
        sources,
        output_dir,
    )
}

fn run_compile(
    toolchain: &JavaToolchain,
    mode: JavaCompileMode,
    snapshot_root: &Path,
    sources: &[PathBuf],
    output_dir: &Path,
) -> JavaCompileRun {
    let (root, strings, absolute) = match validate_targets(snapshot_root, sources, "compile") {
        Ok(validated) => validated,
        Err(reason) => {
            return failed_compile(
                JavaNativeRunStatus::Failed,
                mode,
                toolchain,
                target_strings(sources),
                reason,
            );
        }
    };
    let output = absolutize(output_dir);
    if output == root || output.starts_with(&root) {
        return failed_compile(
            JavaNativeRunStatus::Failed,
            mode,
            toolchain,
            strings,
            format!(
                "compile output directory '{}' lies inside the snapshot root '{}'; \
                 class files must not be written into the tree being measured",
                output.display(),
                root.display()
            ),
        );
    }
    if let Err(err) = std::fs::create_dir_all(&output) {
        return failed_compile(
            JavaNativeRunStatus::Failed,
            mode,
            toolchain,
            strings,
            format!(
                "cannot create compile output directory '{}': {err}",
                output.display()
            ),
        );
    }
    let mut command = Command::new(toolchain.javac_executable());
    if mode == JavaCompileMode::ErrorProne {
        let classpath = match tool_classpath(toolchain, toolchain.error_prone_jar(), "Error Prone")
        {
            Ok(classpath) => classpath,
            Err((status, reason)) => {
                return failed_compile(status, mode, toolchain, strings, reason);
            }
        };
        for package in JAVAC_EXPORTS {
            command.arg(format!(
                "-J--add-exports=jdk.compiler/com.sun.tools.javac.{package}=ALL-UNNAMED"
            ));
        }
        // Error Prone requires the simple compile policy and the
        // FLOW should-stop policy; both are host-chosen here, not
        // read from the snapshot.
        command
            .arg("-XDcompilePolicy=simple")
            .arg("--should-stop=ifError=FLOW")
            .arg("-processorpath")
            .arg(&classpath)
            .arg("-Xplugin:ErrorProne");
    }
    command
        .arg("-Xlint:all")
        .arg("-encoding")
        .arg("UTF-8")
        .arg("-d")
        .arg(&output);
    for path in &absolute {
        command.arg(path);
    }
    let spawned = command.stdin(Stdio::null()).current_dir(&root).output();
    match spawned {
        Ok(output) => evaluate_compile_output(
            mode,
            output.status.code(),
            &output.stdout,
            &output.stderr,
            &root,
            &strings,
            CompileVersions {
                jdk: toolchain.jdk_version(),
                error_prone: (mode == JavaCompileMode::ErrorProne)
                    .then(|| toolchain.error_prone_version()),
            },
        ),
        Err(err) => {
            let mut status = JavaNativeRunStatus::Failed;
            let reason = spawn_failure(&mut status, &err, "javac");
            failed_compile(status, mode, toolchain, strings, reason)
        }
    }
}

/// The probed versions a compile run is attributed to: the JDK
/// always, and Error Prone on plugin runs.
struct CompileVersions<'a> {
    jdk: &'a str,
    error_prone: Option<&'a str>,
}

/// Decide a compile run from one finished process. Pure, so
/// payload handling is testable without spawning. Exit 0
/// completes with no error diagnostics (warnings are data);
/// exit 1 completes only when at least one error diagnostic was
/// parsed and any summary counts agree; anything else — a crash
/// exit, unexpected stdout, malformed headers, contradictory
/// counts — fails rather than reporting an empty diagnostic set.
fn evaluate_compile_output(
    mode: JavaCompileMode,
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    targets: &[String],
    versions: CompileVersions<'_>,
) -> JavaCompileRun {
    let base = |status, native_exit, diagnostics, reason| JavaCompileRun {
        status,
        mode,
        version: Some(versions.jdk.to_string()),
        error_prone_version: versions.error_prone.map(ToString::to_string),
        native_exit,
        targets: targets.to_vec(),
        diagnostics,
        reason,
    };
    let fail = |reason: String| {
        base(
            JavaNativeRunStatus::Failed,
            exit_code,
            Vec::new(),
            Some(reason),
        )
    };
    let err_text = snippet(&String::from_utf8_lossy(stderr));
    match exit_code {
        Some(0) | Some(1) => {}
        other => {
            return fail(format!(
                "javac exited {other:?}; expected 0 or 1; stderr: {err_text}"
            ));
        }
    }
    if !String::from_utf8_lossy(stdout).trim().is_empty() {
        return fail(format!(
            "javac wrote unexpected output on stdout: {}",
            snippet(&String::from_utf8_lossy(stdout))
        ));
    }
    let (diagnostics, summary) = match parse_diagnostics(stderr, snapshot_root, targets) {
        Ok(parsed) => parsed,
        Err(reason) => return fail(reason),
    };
    let errors = diagnostics.iter().filter(|d| d.severity == "error").count() as u64;
    let warnings = diagnostics
        .iter()
        .filter(|d| d.severity == "warning")
        .count() as u64;
    if let Some((summary_errors, summary_warnings)) = summary
        && (summary_errors != errors || summary_warnings != warnings)
    {
        return fail(format!(
            "javac summary reports {summary_errors} error(s) and {summary_warnings} \
             warning(s) but {} diagnostic(s) were parsed ({errors} error(s), \
             {warnings} warning(s))",
            diagnostics.len()
        ));
    }
    match exit_code {
        Some(0) if errors == 0 => {
            base(JavaNativeRunStatus::Completed, exit_code, diagnostics, None)
        }
        Some(0) => fail(format!(
            "javac exited 0 with {errors} error diagnostic(s); stderr: {err_text}"
        )),
        Some(1) if errors > 0 => base(JavaNativeRunStatus::Completed, exit_code, diagnostics, None),
        _ => fail(format!(
            "javac exited 1 without an error diagnostic; stderr: {err_text}"
        )),
    }
}

#[cfg(test)]
#[path = "java_native_tests.rs"]
mod tests;
