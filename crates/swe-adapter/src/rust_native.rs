//! Native format and Clippy/rustc runs over a verified toolchain.
//!
//! Every run spawns the absolute executables of one already-probed
//! [`RustToolchain`] by argv, never a shell, under the snapshot
//! root with `--offline`. Format runs `cargo fmt --check`, which
//! writes nothing; a completed run with diffs is formatting drift,
//! reported as repo-relative paths, never as a tool failure.
//! Clippy runs `cargo clippy --message-format=json` under the
//! caller's declared feature/target scope and surfaces each
//! warning/error compiler message (Clippy lints and rustc
//! diagnostics alike) as one [`RustDiagnostic`], deduplicated.
//!
//! Statuses stay measurement-shaped: a native exit code is kept in
//! `native_exit` for evidence but never mapped to a caller verdict
//! here. Missing components stop a run before spawning with
//! [`RustNativeRunStatus::MissingComponent`]; exit/payload
//! disagreement is [`RustNativeRunStatus::Failed`], never drift or
//! an empty diagnostic set.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::ruff::{absolutize, normalize_snapshot_path, snippet};
use crate::rust_metadata::{RustMetadataRun, RustMetadataScope, run_with_executable};
use crate::rust_toolchain::{RustNativeRunStatus, RustToolchain};

/// Result of one `cargo fmt --check` run. `diffs` (repo-relative
/// paths Rustfmt would reformat, in report order) is populated
/// only on [`RustNativeRunStatus::Completed`]. `version` is the
/// probed Cargo version of the toolchain that ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustFormatRun {
    pub status: RustNativeRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    pub diffs: Vec<String>,
    pub reason: Option<String>,
}

impl RustFormatRun {
    pub fn is_completed(&self) -> bool {
        self.status == RustNativeRunStatus::Completed
    }

    /// Completed and at least one file would be reformatted.
    pub fn needs_format(&self) -> bool {
        self.is_completed() && !self.diffs.is_empty()
    }
}

/// One Clippy/rustc diagnostic surfaced from a compiler message.
/// `path` is repo-relative with `/` separators when the span lies
/// under the snapshot; spans outside keep their reported path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustDiagnostic {
    pub code: Option<String>,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub level: String,
    pub message: String,
}

/// Result of one `cargo clippy` run. `diagnostics` is populated
/// only on [`RustNativeRunStatus::Completed`]; `requested` always
/// states the feature/target scope asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustClippyRun {
    pub status: RustNativeRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    pub requested: Vec<String>,
    pub diagnostics: Vec<RustDiagnostic>,
    pub reason: Option<String>,
}

impl RustClippyRun {
    pub fn is_completed(&self) -> bool {
        self.status == RustNativeRunStatus::Completed
    }
}

fn failed_format(
    status: RustNativeRunStatus,
    version: Option<String>,
    reason: String,
) -> RustFormatRun {
    RustFormatRun {
        status,
        version,
        native_exit: None,
        diffs: Vec::new(),
        reason: Some(reason),
    }
}

fn failed_clippy(
    status: RustNativeRunStatus,
    version: Option<String>,
    requested: Vec<String>,
    reason: String,
) -> RustClippyRun {
    RustClippyRun {
        status,
        version,
        native_exit: None,
        requested,
        diagnostics: Vec::new(),
        reason: Some(reason),
    }
}

/// Names of the components a run needs that the toolchain lacks.
fn missing_component_reason(
    toolchain: &RustToolchain,
    needed: &[(&str, &Option<PathBuf>)],
) -> Option<String> {
    let missing: Vec<&str> = needed
        .iter()
        .filter(|(_, path)| path.is_none())
        .map(|(name, _)| *name)
        .collect();
    if missing.is_empty() {
        return None;
    }
    Some(format!(
        "pinned Rust toolchain '{}' at {} is missing component(s) {}; \
         install the trusted toolchain",
        toolchain.pin.channel,
        toolchain.cargo.display(),
        missing.join(", ")
    ))
}

fn validate_scope(scope: &RustMetadataScope) -> Result<Vec<String>, String> {
    let mut seen = BTreeSet::new();
    let mut features = Vec::new();
    for feature in &scope.features {
        if !seen.insert(feature.as_str()) {
            continue;
        }
        if !is_feature_name(feature) {
            return Err(format!("invalid Cargo feature name '{feature}'"));
        }
        features.push(feature.clone());
    }
    if let Some(target) = &scope.target
        && !is_target_triple(target)
    {
        return Err(format!("invalid rustc target triple '{target}'"));
    }
    Ok(features)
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

/// Run `cargo metadata` with the toolchain's verified Cargo
/// executable, so metadata and the native runs share one probed
/// toolchain. The metadata entry point re-probes to record the
/// version; the executable is never re-pinned or replaced.
pub fn run_metadata_with_toolchain(
    toolchain: &RustToolchain,
    snapshot_root: &Path,
    scope: &RustMetadataScope,
) -> RustMetadataRun {
    run_with_executable(toolchain.cargo_executable(), snapshot_root, scope)
}

/// Run `cargo fmt --all -- --check` with the verified toolchain
/// over the snapshot workspace. `--check` guarantees no source
/// file is written.
pub fn run_format_check(toolchain: &RustToolchain, snapshot_root: &Path) -> RustFormatRun {
    let version = Some(toolchain.version().to_string());
    if let Some(reason) = missing_component_reason(
        toolchain,
        &[
            ("rustfmt", &toolchain.rustfmt),
            ("cargo-fmt", &toolchain.cargo_fmt),
        ],
    ) {
        return failed_format(RustNativeRunStatus::MissingComponent, version, reason);
    }
    let root = absolutize(snapshot_root);
    let mut command = Command::new(toolchain.cargo_executable());
    command
        .arg("fmt")
        .arg("--all")
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .arg("--")
        .arg("--check")
        .current_dir(&root)
        .stdin(Stdio::null());
    match command.output() {
        Ok(output) => evaluate_format_output(
            output.status.code(),
            &output.stdout,
            &output.stderr,
            &root,
            version,
        ),
        Err(err) => failed_format(
            RustNativeRunStatus::Failed,
            version,
            format!("could not start cargo fmt: {err}"),
        ),
    }
}

/// Decide a format run from one finished process. Pure, so
/// exit/payload agreement is testable without spawning. Exit 0
/// with no diffs is clean; exit 1 with parseable diffs is drift;
/// any disagreement is a failure, never drift.
fn evaluate_format_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    version: Option<String>,
) -> RustFormatRun {
    let err_text = snippet(&String::from_utf8_lossy(stderr));
    let fail = |reason: String| RustFormatRun {
        status: RustNativeRunStatus::Failed,
        version: version.clone(),
        native_exit: exit_code,
        diffs: Vec::new(),
        reason: Some(reason),
    };
    let diffs = match parse_diff_paths(stdout, snapshot_root) {
        Ok(diffs) => diffs,
        Err(reason) => return fail(reason),
    };
    match exit_code {
        Some(0) if diffs.is_empty() => RustFormatRun {
            status: RustNativeRunStatus::Completed,
            version,
            native_exit: exit_code,
            diffs,
            reason: None,
        },
        Some(0) => fail(format!(
            "cargo fmt exited 0 but reported {} differing file(s); stderr: {err_text}",
            diffs.len()
        )),
        Some(1) if !diffs.is_empty() => RustFormatRun {
            status: RustNativeRunStatus::Completed,
            version,
            native_exit: exit_code,
            diffs,
            reason: None,
        },
        Some(1) => fail(format!(
            "cargo fmt exited 1 without reporting a diff; stderr: {err_text}"
        )),
        other => fail(format!("cargo fmt exited {other:?}; stderr: {err_text}")),
    }
}

/// Decode `Diff in <path>:<line>:` header lines into unique
/// repo-relative paths, in report order.
fn parse_diff_paths(stdout: &[u8], snapshot_root: &Path) -> Result<Vec<String>, String> {
    let text = String::from_utf8_lossy(stdout);
    let mut seen = BTreeSet::new();
    let mut diffs = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("Diff in ") else {
            continue;
        };
        let Some((raw_path, line_number)) = rest
            .strip_suffix(':')
            .and_then(|trimmed| trimmed.rsplit_once(':'))
        else {
            return Err(format!("unparseable cargo fmt diff header '{line}'"));
        };
        if line_number.is_empty() || !line_number.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("unparseable cargo fmt diff header '{line}'"));
        }
        let raw_path = raw_path.strip_prefix(r"\\?\").unwrap_or(raw_path);
        let Some(relative) = normalize_snapshot_path(raw_path, snapshot_root) else {
            return Err(format!(
                "cargo fmt diff path '{raw_path}' is outside the snapshot"
            ));
        };
        if seen.insert(relative.clone()) {
            diffs.push(relative);
        }
    }
    Ok(diffs)
}

/// Run `cargo clippy --offline --all-targets` with JSON messages
/// under the declared feature/target scope, using the verified
/// toolchain's Cargo. Diagnostics are data: no `-D` flag is added,
/// so warnings surface without the run deciding their severity.
pub fn run_clippy(
    toolchain: &RustToolchain,
    snapshot_root: &Path,
    scope: &RustMetadataScope,
) -> RustClippyRun {
    let requested = scope.requested_tokens();
    let version = Some(toolchain.version().to_string());
    if let Some(reason) = missing_component_reason(
        toolchain,
        &[
            ("cargo-clippy", &toolchain.cargo_clippy),
            ("clippy-driver", &toolchain.clippy_driver),
        ],
    ) {
        return failed_clippy(
            RustNativeRunStatus::MissingComponent,
            version,
            requested,
            reason,
        );
    }
    let features = match validate_scope(scope) {
        Ok(features) => features,
        Err(reason) => {
            return failed_clippy(
                RustNativeRunStatus::Failed,
                version,
                requested,
                format!("invalid requested Rust scope: {reason}"),
            );
        }
    };
    let root = absolutize(snapshot_root);
    let mut command = Command::new(toolchain.cargo_executable());
    command
        .arg("clippy")
        .arg("--offline")
        .arg("--all-targets")
        .arg("--message-format=json")
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .env("CARGO_NET_OFFLINE", "true");
    if !features.is_empty() {
        command.arg("--features").arg(features.join(","));
    }
    if let Some(target) = &scope.target {
        command.arg("--target").arg(target);
    }
    command.current_dir(&root).stdin(Stdio::null());
    match command.output() {
        Ok(output) => evaluate_clippy_output(
            output.status.code(),
            &output.stdout,
            &output.stderr,
            &root,
            requested,
            version,
        ),
        Err(err) => failed_clippy(
            RustNativeRunStatus::Failed,
            version,
            requested,
            format!("could not start cargo clippy: {err}"),
        ),
    }
}

/// Decide a Clippy run from one finished process. Pure, so
/// payload handling is testable without spawning. Exit 0 or 1
/// with a parseable JSON stream completes (diagnostics are data,
/// not exit-driven); exit 101 completes only when an error-level
/// diagnostic was surfaced; anything else, or a malformed JSON
/// line, fails rather than reporting an empty diagnostic set.
fn evaluate_clippy_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    requested: Vec<String>,
    version: Option<String>,
) -> RustClippyRun {
    let err_text = snippet(&String::from_utf8_lossy(stderr));
    let fail = |reason: String| RustClippyRun {
        status: RustNativeRunStatus::Failed,
        version: version.clone(),
        native_exit: exit_code,
        requested: requested.clone(),
        diagnostics: Vec::new(),
        reason: Some(reason),
    };
    let diagnostics = match parse_clippy_messages(stdout, snapshot_root) {
        Ok(diagnostics) => diagnostics,
        Err(reason) => return fail(reason),
    };
    match exit_code {
        Some(0) | Some(1) => RustClippyRun {
            status: RustNativeRunStatus::Completed,
            version,
            native_exit: exit_code,
            requested,
            diagnostics,
            reason: None,
        },
        Some(101) if diagnostics.iter().any(|d| d.level == "error") => RustClippyRun {
            status: RustNativeRunStatus::Completed,
            version,
            native_exit: exit_code,
            requested,
            diagnostics,
            reason: None,
        },
        Some(101) => fail(format!(
            "cargo clippy exited 101 without an error diagnostic; stderr: {err_text}"
        )),
        other => fail(format!("cargo clippy exited {other:?}; stderr: {err_text}")),
    }
}

/// Extract warning/error compiler messages from the JSON stream,
/// deduplicated by their full identity (Cargo may check the same
/// target more than once in one invocation). Non-diagnostic
/// records (`compiler-artifact`, `build-finished`, ...) are
/// skipped; a line that is not a JSON object is malformed.
fn parse_clippy_messages(
    stdout: &[u8],
    snapshot_root: &Path,
) -> Result<Vec<RustDiagnostic>, String> {
    let text = String::from_utf8_lossy(stdout);
    let mut seen = BTreeSet::new();
    let mut diagnostics = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|err| format!("malformed cargo clippy JSON line: {err}"))?;
        if value.get("reason").and_then(Value::as_str) != Some("compiler-message") {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        let level = message
            .get("level")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if level != "warning" && level != "error" {
            continue;
        }
        let Some(span) = primary_span(message) else {
            continue;
        };
        let file_name = span
            .get("file_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let path = normalize_snapshot_path(file_name, snapshot_root)
            .unwrap_or_else(|| file_name.replace('\\', "/"));
        let diagnostic = RustDiagnostic {
            code: message
                .get("code")
                .and_then(|code| code.get("code"))
                .and_then(Value::as_str)
                .map(ToString::to_string),
            path,
            line: span.get("line_start").and_then(Value::as_u64).unwrap_or(0) as u32,
            column: span
                .get("column_start")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            level,
            message: message
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        };
        let key = (
            diagnostic.code.clone(),
            diagnostic.path.clone(),
            diagnostic.line,
            diagnostic.column,
            diagnostic.level.clone(),
            diagnostic.message.clone(),
        );
        if seen.insert(key) {
            diagnostics.push(diagnostic);
        }
    }
    Ok(diagnostics)
}

fn primary_span(message: &Value) -> Option<&Value> {
    let spans = message.get("spans")?.as_array()?;
    spans
        .iter()
        .find(|span| span.get("is_primary").and_then(Value::as_bool) == Some(true))
        .or_else(|| spans.first())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rust_metadata::RustMetadataRunStatus;
    use crate::rust_toolchain::parse_toolchain_pin;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn verified_toolchain() -> RustToolchain {
        let pin = parse_toolchain_pin(include_str!("../../../rust-toolchain.toml"))
            .expect("repo pin parses");
        RustToolchain::resolve(&pin).expect("pinned toolchain resolves")
    }

    fn write_fixture(root: &Path, lib_text: &str) {
        fs::create_dir_all(root.join("src")).expect("src dir");
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"native-fixture\"\nversion = \"0.1.0\"\n\
             edition = \"2021\"\n\n[workspace]\n",
        )
        .expect("write manifest");
        fs::write(root.join("src/lib.rs"), lib_text).expect("write lib");
    }

    #[test]
    fn format_drift_detected_without_writing_source() {
        let toolchain = verified_toolchain();
        let root = unique_temp_dir("format");
        write_fixture(&root, "pub fn add(a: i32, b: i32) -> i32 { a + b }\n");
        let before = fs::read(root.join("src/lib.rs")).expect("read lib");

        let run = run_format_check(&toolchain, &root);
        assert_eq!(run.status, RustNativeRunStatus::Completed, "{run:?}");
        assert!(run.needs_format(), "{run:?}");
        assert_eq!(run.diffs, ["src/lib.rs"], "{run:?}");
        assert_eq!(
            fs::read(root.join("src/lib.rs")).expect("read lib"),
            before,
            "format check writes no source"
        );

        write_fixture(&root, "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n");
        let clean = run_format_check(&toolchain, &root);
        assert_eq!(clean.status, RustNativeRunStatus::Completed, "{clean:?}");
        assert!(!clean.needs_format(), "{clean:?}");
        assert_eq!(
            fs::read(root.join("src/lib.rs")).expect("read lib"),
            b"pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clippy_surfaces_one_rustc_diagnostic() {
        let toolchain = verified_toolchain();
        let root = unique_temp_dir("clippy");
        write_fixture(&root, "pub fn f() {\n    let unused_var = 1;\n}\n");
        let before = fs::read(root.join("src/lib.rs")).expect("read lib");

        let run = run_clippy(&toolchain, &root, &RustMetadataScope::default());
        assert_eq!(run.status, RustNativeRunStatus::Completed, "{run:?}");
        assert_eq!(run.diagnostics.len(), 1, "{run:?}");
        let diagnostic = &run.diagnostics[0];
        assert_eq!(diagnostic.code.as_deref(), Some("unused_variables"));
        assert_eq!(diagnostic.path, "src/lib.rs");
        assert_eq!(diagnostic.line, 2);
        assert_eq!(diagnostic.level, "warning");
        assert_eq!(
            fs::read(root.join("src/lib.rs")).expect("read lib"),
            before,
            "clippy check writes no source"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_component_stops_run_before_spawn() {
        let mut toolchain = verified_toolchain();
        let root = unique_temp_dir("missing");
        write_fixture(&root, "pub fn f() {}\n");

        toolchain.rustfmt = None;
        let format_run = run_format_check(&toolchain, &root);
        assert_eq!(
            format_run.status,
            RustNativeRunStatus::MissingComponent,
            "{format_run:?}"
        );
        assert!(
            format_run
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("rustfmt")),
            "{format_run:?}"
        );

        toolchain.rustfmt = verified_toolchain().rustfmt;
        toolchain.clippy_driver = None;
        let clippy_run = run_clippy(&toolchain, &root, &RustMetadataScope::default());
        assert_eq!(
            clippy_run.status,
            RustNativeRunStatus::MissingComponent,
            "{clippy_run:?}"
        );
        assert!(
            clippy_run
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("clippy-driver")),
            "{clippy_run:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn metadata_shares_the_verified_toolchain() {
        let toolchain = verified_toolchain();
        let root = unique_temp_dir("metadata");
        write_fixture(&root, "pub fn f() {}\n");
        let run = run_metadata_with_toolchain(&toolchain, &root, &RustMetadataScope::default());
        assert_eq!(run.status, RustMetadataRunStatus::Completed, "{run:?}");
        assert_eq!(
            run.version.as_deref(),
            Some(toolchain.version()),
            "metadata records the probed toolchain version"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn format_exit_payload_agreement_is_strict() {
        let root = unique_temp_dir("format-eval");
        let header = format!(
            "Diff in {}:3:\n-old\n+new\n",
            root.join("src/lib.rs")
                .display()
                .to_string()
                .replace('\\', "/")
        );
        let version = Some("1.100.0".to_string());

        let clean = evaluate_format_output(Some(0), b"", b"", &root, version.clone());
        assert_eq!(clean.status, RustNativeRunStatus::Completed);
        assert!(!clean.needs_format());

        let drift = evaluate_format_output(Some(1), header.as_bytes(), b"", &root, version.clone());
        assert_eq!(drift.status, RustNativeRunStatus::Completed);
        assert_eq!(drift.diffs, ["src/lib.rs"]);

        // Exit/payload disagreement is a failure, never drift.
        let lying_clean =
            evaluate_format_output(Some(0), header.as_bytes(), b"", &root, version.clone());
        assert_eq!(lying_clean.status, RustNativeRunStatus::Failed);
        let lying_drift = evaluate_format_output(Some(1), b"", b"", &root, version);
        assert_eq!(lying_drift.status, RustNativeRunStatus::Failed);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clippy_payload_classification_is_strict() {
        let root = unique_temp_dir("clippy-eval");
        let message = |level: &str| {
            serde_json::json!({
                "reason": "compiler-message",
                "message": {
                    "level": level,
                    "code": {"code": "unused_variables"},
                    "message": "unused variable",
                    "spans": [{
                        "file_name": "src/lib.rs",
                        "line_start": 2,
                        "column_start": 9,
                        "is_primary": true,
                    }],
                },
            })
            .to_string()
        };
        let version = Some("1.100.0".to_string());
        let requested = || RustMetadataScope::default().requested_tokens();

        // The same diagnostic reported twice surfaces once.
        let doubled = format!("{}\n{}\n", message("warning"), message("warning"));
        let run = evaluate_clippy_output(
            Some(0),
            doubled.as_bytes(),
            b"",
            &root,
            requested(),
            version.clone(),
        );
        assert_eq!(run.status, RustNativeRunStatus::Completed, "{run:?}");
        assert_eq!(run.diagnostics.len(), 1, "{run:?}");
        assert_eq!(run.diagnostics[0].path, "src/lib.rs");

        // Exit 101 completes only with an error diagnostic.
        let errored = evaluate_clippy_output(
            Some(101),
            message("error").as_bytes(),
            b"",
            &root,
            requested(),
            version.clone(),
        );
        assert_eq!(
            errored.status,
            RustNativeRunStatus::Completed,
            "{errored:?}"
        );
        let failed =
            evaluate_clippy_output(Some(101), b"", b"", &root, requested(), version.clone());
        assert_eq!(failed.status, RustNativeRunStatus::Failed);

        // Malformed JSON and unexpected exits fail, never empty-ok.
        let malformed = evaluate_clippy_output(
            Some(0),
            b"not json\n",
            b"",
            &root,
            requested(),
            version.clone(),
        );
        assert_eq!(malformed.status, RustNativeRunStatus::Failed);
        let other = evaluate_clippy_output(Some(2), b"", b"boom", &root, requested(), version);
        assert_eq!(other.status, RustNativeRunStatus::Failed);
        let _ = fs::remove_dir_all(&root);
    }

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        for _ in 0..100 {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "aw-swe-rust-native-test-{label}-{}-{counter}-{nanos}",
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
