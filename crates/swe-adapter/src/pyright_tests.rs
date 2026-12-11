use super::*;
use crate::python;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn root() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        r"C:\snapshot"
    } else {
        "/snapshot"
    })
}

fn root_text() -> String {
    root().display().to_string().replace('\\', "/")
}

fn diag_json(file: &str, severity: &str, rule: Option<&str>, line: u64, character: u64) -> String {
    let rule_field = match rule {
        Some(rule) => format!(r#","rule":"{rule}""#),
        None => String::new(),
    };
    format!(
        r#"{{"file":"{file}","severity":"{severity}","message":"boom","range":{{"start":{{"line":{line},"character":{character}}},"end":{{"line":{line},"character":{end}}}}}{rule_field}}}"#,
        end = character + 1
    )
}

fn payload_json(
    version: &str,
    diagnostics: &[String],
    files_analyzed: u64,
    error_count: u64,
    warning_count: u64,
    information_count: u64,
) -> String {
    format!(
        r#"{{"version":"{version}","time":"1","generalDiagnostics":[{}],"summary":{{"filesAnalyzed":{files_analyzed},"errorCount":{error_count},"warningCount":{warning_count},"informationCount":{information_count},"timeInSec":0.1}}}}"#,
        diagnostics.join(",")
    )
}

fn evaluate(exit: Option<i32>, stdout: &[u8], stderr: &[u8]) -> PyrightRun {
    evaluate_typed_output(
        exit,
        stdout,
        stderr,
        &root(),
        "typed",
        PYRIGHT_VERSION.to_string(),
    )
}

#[test]
fn version_parsing_requires_exact_pin() {
    let version_line = format!("pyright {PYRIGHT_VERSION}\n");
    let with_notice = format!("{version_line}WARNING: there is a new pyright version available\n");
    assert_eq!(
        parse_version_output(&with_notice).as_deref(),
        Some(PYRIGHT_VERSION)
    );
    assert_eq!(parse_version_output("pyright\n"), None);
    assert_eq!(parse_version_output("other 1.1.411\n"), None);
    let pinned =
        classify_probe_output(PYRIGHT_VERSION, Some(0), version_line.as_bytes(), b"").unwrap();
    assert_eq!(pinned, PYRIGHT_VERSION);
    let wrong =
        classify_probe_output(PYRIGHT_VERSION, Some(0), b"pyright 1.1.410\n", b"").unwrap_err();
    assert_eq!(wrong.status, RuffRunStatus::VersionMismatch);
    assert_eq!(wrong.observed_version.as_deref(), Some("1.1.410"));
    assert!(wrong.reason.contains(PYRIGHT_VERSION));
    let crashed = classify_probe_output(PYRIGHT_VERSION, Some(2), version_line.as_bytes(), b"boom")
        .unwrap_err();
    assert_eq!(crashed.status, RuffRunStatus::VersionMismatch);
    assert!(crashed.reason.contains("boom"));
}

#[test]
fn evaluate_clean_error_and_warning_payloads() {
    let clean = payload_json(PYRIGHT_VERSION, &[], 2, 0, 0, 0);
    let run = evaluate(Some(0), clean.as_bytes(), b"");
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(run.files_analyzed, Some(2));
    assert_eq!(run.targets, vec!["typed".to_string()]);
    assert!(run.diagnostics.is_empty(), "{run:?}");

    let bad_file = format!("{}/typed/bad.py", root_text());
    let error_diag = diag_json(&bad_file, "error", Some("reportAssignmentType"), 0, 9);
    let error_payload = payload_json(PYRIGHT_VERSION, &[error_diag], 2, 1, 0, 0);
    let run = evaluate(Some(1), error_payload.as_bytes(), b"");
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(run.native_exit, Some(1));
    assert_eq!(run.diagnostics.len(), 1, "{run:?}");
    let diagnostic = &run.diagnostics[0];
    assert_eq!(diagnostic.code.as_deref(), Some("reportAssignmentType"));
    assert_eq!(diagnostic.severity, "error");
    assert_eq!(diagnostic.path, "typed/bad.py");
    assert_eq!(diagnostic.line, 1);
    assert_eq!(diagnostic.column, 10);

    let warning_diag = diag_json(&bad_file, "warning", None, 2, 0);
    let warning_payload = payload_json(PYRIGHT_VERSION, &[warning_diag], 1, 0, 1, 0);
    let run = evaluate(Some(0), warning_payload.as_bytes(), b"");
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(run.diagnostics.len(), 1, "{run:?}");
    assert_eq!(run.diagnostics[0].code, None);
    assert_eq!(run.diagnostics[0].severity, "warning");
    assert_eq!(run.diagnostics[0].line, 3);
    assert_eq!(run.diagnostics[0].column, 1);
}

#[test]
fn evaluate_rejects_exit_payload_contradictions() {
    let bad_file = format!("{}/typed/bad.py", root_text());
    let error_diag = diag_json(&bad_file, "error", Some("reportAssignmentType"), 0, 0);
    let error_payload = payload_json(
        PYRIGHT_VERSION,
        std::slice::from_ref(&error_diag),
        1,
        1,
        0,
        0,
    );
    let clean_payload = payload_json(PYRIGHT_VERSION, &[], 1, 0, 0, 0);
    let count_mismatch = payload_json(PYRIGHT_VERSION, &[error_diag], 1, 2, 0, 0);
    let wrong_version = payload_json("1.1.410", &[], 1, 0, 0, 0);
    let mut trailing = clean_payload.clone();
    trailing.push_str("junk");
    let outside_root = format!("{}/src/bad.py", root_text());
    let outside_root_diag = diag_json(&outside_root, "error", Some("reportAssignmentType"), 0, 0);
    let outside_root_payload = payload_json(PYRIGHT_VERSION, &[outside_root_diag], 1, 1, 0, 0);
    let outside_snapshot = if cfg!(windows) {
        r"C:\elsewhere\bad.py"
    } else {
        "/elsewhere/bad.py"
    };
    let outside_diag = diag_json(
        outside_snapshot,
        "error",
        Some("reportAssignmentType"),
        0,
        0,
    );
    let outside_payload = payload_json(PYRIGHT_VERSION, &[outside_diag], 1, 1, 0, 0);

    for (label, exit, stdout, stderr) in [
        (
            "exit 0 with error",
            Some(0),
            error_payload.as_bytes(),
            b"".as_slice(),
        ),
        (
            "exit 1 with clean payload",
            Some(1),
            clean_payload.as_bytes(),
            b"".as_slice(),
        ),
        (
            "summary count mismatch",
            Some(1),
            count_mismatch.as_bytes(),
            b"".as_slice(),
        ),
        (
            "invalid JSON",
            Some(0),
            b"not json".as_slice(),
            b"".as_slice(),
        ),
        (
            "trailing characters",
            Some(0),
            trailing.as_bytes(),
            b"".as_slice(),
        ),
        (
            "payload version mismatch",
            Some(0),
            wrong_version.as_bytes(),
            b"".as_slice(),
        ),
        (
            "fatal exit with valid JSON",
            Some(2),
            error_payload.as_bytes(),
            b"".as_slice(),
        ),
        (
            "no exit code",
            None,
            clean_payload.as_bytes(),
            b"".as_slice(),
        ),
        (
            "stderr output",
            Some(0),
            clean_payload.as_bytes(),
            b"node blew up".as_slice(),
        ),
        (
            "diagnostic outside snapshot",
            Some(1),
            outside_payload.as_bytes(),
            b"".as_slice(),
        ),
        (
            "diagnostic outside type root",
            Some(1),
            outside_root_payload.as_bytes(),
            b"".as_slice(),
        ),
    ] {
        let run = evaluate(exit, stdout, stderr);
        assert_eq!(run.status, RuffRunStatus::Failed, "{label}: {run:?}");
        assert!(run.diagnostics.is_empty(), "{label}: {run:?}");
        assert_eq!(run.files_analyzed, None, "{label}: {run:?}");
        assert!(run.reason.is_some(), "{label}: {run:?}");
    }
    let run = evaluate(Some(1), outside_root_payload.as_bytes(), b"");
    assert!(
        run.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("outside the requested type root")),
        "{run:?}"
    );
}

#[test]
fn host_config_pins_strict_rules_and_escapes_include() {
    let config_dir = root().join("host/config");
    let type_root = root().join("host/snapshot/typed");
    let config = host_config_json(&config_dir, &type_root).expect("same-root paths relativize");
    assert!(
        config.contains(r#""typeCheckingMode":"strict""#),
        "{config}"
    );
    assert!(
        config.contains(r#""reportUnnecessaryTypeIgnoreComment":"error""#),
        "{config}"
    );
    assert!(
        config.contains(r#""reportUnnecessaryCast":"error""#),
        "{config}"
    );
    assert!(
        config.contains(r#""reportUnnecessaryIsInstance":"error""#),
        "{config}"
    );
    assert!(config.contains(r#""../snapshot/typed""#), "{config}");
    let quoted_root = root().join("host/snap/ty\"pe");
    let quoted = host_config_json(&config_dir, &quoted_root).expect("same-root paths relativize");
    assert!(quoted.contains("../snap/ty\\\"pe"), "{quoted}");
}

#[test]
fn invalid_type_roots_and_missing_tool_attempt_nothing() {
    let snapshot = root();
    let config = PathBuf::from("config");
    for bad_root in ["../typed", "/typed", ""] {
        let run = run_typed_core(
            &[],
            PYRIGHT_VERSION,
            &snapshot,
            Path::new(bad_root),
            &config,
        );
        assert_eq!(run.status, RuffRunStatus::Failed, "{bad_root}: {run:?}");
        assert!(run.targets.is_empty(), "{bad_root}: {run:?}");
        assert_eq!(run.native_exit, None, "{bad_root}: {run:?}");
    }
    let empty_expected = run_typed_core(&[], "  ", &snapshot, Path::new("typed"), &config);
    assert_eq!(
        empty_expected.status,
        RuffRunStatus::Failed,
        "{empty_expected:?}"
    );
    assert_eq!(empty_expected.targets, vec!["typed".to_string()]);

    let missing = run_typed_core(&[], PYRIGHT_VERSION, &snapshot, Path::new("typed"), &config);
    assert_eq!(missing.status, RuffRunStatus::MissingTool, "{missing:?}");
    assert_eq!(missing.version, None, "{missing:?}");
    assert_eq!(missing.targets, vec!["typed".to_string()]);
}

// Real invocations: the pinned Pyright must be on PATH. A
// wrong-pin executable gates these tests explicitly; there
// is no substitution with another candidate.

fn path_entries() -> Vec<PathBuf> {
    env::var_os("PATH")
        .map(|value| env::split_paths(&value).collect())
        .unwrap_or_default()
}

fn pinned_entries() -> Vec<PathBuf> {
    let entries = path_entries();
    let executable = resolve_pyright_in(&entries).unwrap_or_else(|| {
        panic!("pinned Pyright {PYRIGHT_VERSION} must be on PATH for real invocation tests")
    });
    let observed = probe_pyright(&executable, PYRIGHT_VERSION).unwrap_or_else(|failure| {
        panic!(
            "pinned Pyright probe must succeed: status {:?}, observed {:?}, reason {}",
            failure.status, failure.observed_version, failure.reason
        )
    });
    assert_eq!(observed, PYRIGHT_VERSION);
    entries
}

struct RealDirs {
    base: PathBuf,
    snapshot: PathBuf,
    config: PathBuf,
}

impl RealDirs {
    fn new(label: &str) -> Self {
        let base = unique_temp_dir(label);
        let snapshot = base.join("snapshot");
        let config = base.join("config");
        fs::create_dir_all(snapshot.join("typed")).unwrap();
        fs::create_dir_all(&config).unwrap();
        Self {
            base,
            snapshot,
            config,
        }
    }
}

impl Drop for RealDirs {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn real_type_mismatch_clean_and_unnecessary_ignore_cases() {
    let entries = pinned_entries();
    let dirs = RealDirs::new("real-mismatch");
    fs::write(
        dirs.snapshot.join("typed/bad.py"),
        "value: int = \"text\"\n",
    )
    .unwrap();
    fs::write(dirs.snapshot.join("typed/good.py"), "other: int = 1\n").unwrap();

    let run = python::run_typed_with_path_entries(
        &entries,
        &dirs.snapshot,
        Path::new("typed"),
        &dirs.config,
    );
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(run.version.as_deref(), Some(PYRIGHT_VERSION), "{run:?}");
    assert_eq!(run.native_exit, Some(1), "{run:?}");
    assert_eq!(run.files_analyzed, Some(2), "{run:?}");
    assert_eq!(run.diagnostics.len(), 1, "{run:?}");
    let diagnostic = &run.diagnostics[0];
    assert_eq!(diagnostic.code.as_deref(), Some("reportAssignmentType"));
    assert_eq!(diagnostic.severity, "error");
    assert_eq!(diagnostic.path, "typed/bad.py");
    assert_eq!(diagnostic.line, 1);
    assert!(diagnostic.message.contains("not assignable"), "{run:?}");

    fs::write(dirs.snapshot.join("typed/bad.py"), "value: int = 1\n").unwrap();
    let run = python::run_typed_with_path_entries(
        &entries,
        &dirs.snapshot,
        Path::new("typed"),
        &dirs.config,
    );
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(run.native_exit, Some(0), "{run:?}");
    assert!(run.diagnostics.is_empty(), "{run:?}");

    // The host config's strict unnecessary-report rules are
    // errors: an unneeded type-ignore is reported natively.
    fs::write(
        dirs.snapshot.join("typed/bad.py"),
        "value: int = 1  # type: ignore\n",
    )
    .unwrap();
    let run = python::run_typed_with_path_entries(
        &entries,
        &dirs.snapshot,
        Path::new("typed"),
        &dirs.config,
    );
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(run.native_exit, Some(1), "{run:?}");
    assert_eq!(run.diagnostics.len(), 1, "{run:?}");
    assert_eq!(
        run.diagnostics[0].code.as_deref(),
        Some("reportUnnecessaryTypeIgnoreComment")
    );
    assert_eq!(run.diagnostics[0].severity, "error");
    assert_eq!(run.diagnostics[0].path, "typed/bad.py");
}

#[test]
fn real_wrong_pin_and_missing_type_root_are_incomplete_never_passed() {
    let entries = pinned_entries();
    let dirs = RealDirs::new("real-wrong-pin");
    fs::write(dirs.snapshot.join("typed/good.py"), "value: int = 1\n").unwrap();

    let run = run_typed_core(
        &entries,
        "0.0.0-not-the-pin",
        &dirs.snapshot,
        Path::new("typed"),
        &dirs.config,
    );
    assert_eq!(run.status, RuffRunStatus::VersionMismatch, "{run:?}");
    assert_eq!(run.version.as_deref(), Some(PYRIGHT_VERSION), "{run:?}");
    assert_eq!(run.native_exit, None, "{run:?}");
    assert!(run.diagnostics.is_empty(), "{run:?}");

    let coordinated = python::run_typed_with_path_entries_and_expected_version(
        &entries,
        "0.0.0-not-the-pin",
        &dirs.snapshot,
        Path::new("typed"),
        &dirs.config,
    );
    assert_eq!(
        coordinated.status,
        RuffRunStatus::VersionMismatch,
        "{coordinated:?}"
    );
    let coordinated_missing =
        python::run_typed_with_path_entries(&[], &dirs.snapshot, Path::new("typed"), &dirs.config);
    assert_eq!(
        coordinated_missing.status,
        RuffRunStatus::MissingTool,
        "{coordinated_missing:?}"
    );

    let missing_root = python::run_typed_with_path_entries(
        &entries,
        &dirs.snapshot,
        Path::new("absent"),
        &dirs.config,
    );
    assert_eq!(
        missing_root.status,
        RuffRunStatus::Failed,
        "{missing_root:?}"
    );
    assert_eq!(missing_root.native_exit, None, "{missing_root:?}");
    assert!(
        missing_root
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("not a directory")),
        "{missing_root:?}"
    );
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
            "aw-swe-pyright-test-{label}-{}-{counter}-{nanos}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("could not create temp dir {}: {err}", dir.display()),
        }
    }
    panic!("could not allocate a unique temp dir for {label}");
}
