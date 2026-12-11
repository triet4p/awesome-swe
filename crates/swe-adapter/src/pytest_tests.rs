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

#[test]
fn classify_splits_text_from_pytest_modules_and_other_paths() {
    let targets: Vec<PathBuf> = [
        "tests/test_stage.txt",
        "tests/test_stage.py",
        "tests/helper.py",
        "notes.md",
        "tests/UPPER.TXT",
        "tests/noext",
        "tests/test_stage.txt",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    let scope = classify_scope(&targets).unwrap();
    assert_eq!(
        scope.collectible,
        vec![
            "tests/test_stage.txt".to_string(),
            "tests/UPPER.TXT".to_string()
        ],
        "{scope:?}"
    );
    assert_eq!(
        scope.unsupported,
        vec![
            "tests/test_stage.py".to_string(),
            "tests/helper.py".to_string(),
            "notes.md".to_string(),
            "tests/noext".to_string()
        ],
        "{scope:?}"
    );
}

#[test]
fn classify_rejects_empty_absolute_and_escaping_targets() {
    assert!(classify_scope(&[]).is_err());
    for bad in ["../x.txt", "a/../../x.txt", ""] {
        let err = classify_scope(&[PathBuf::from(bad)]).unwrap_err();
        assert!(err.contains("normalized"), "{bad}: {err}");
    }
    let absolute = root().join("x.txt");
    assert!(classify_scope(&[absolute]).is_err());
    // A dotfile has no extension: a gap, never collectible text.
    let dotfile = classify_scope(&[PathBuf::from(".txt")]).unwrap();
    assert_eq!(dotfile.unsupported, vec![".txt".to_string()], "{dotfile:?}");
}

#[test]
fn unsupported_only_scope_is_a_gap_not_a_measured_zero() {
    let run = run_collection_core(
        None,
        PYTEST_VERSION,
        Path::new("snapshot"),
        &[PathBuf::from("tests/test_stage.py")],
        Path::new("staging"),
    );
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert!(run.node_ids.is_empty(), "{run:?}");
    assert_eq!(run.node_count(), 0, "{run:?}");
    assert_eq!(run.unsupported, vec!["tests/test_stage.py".to_string()]);
    assert!(run.collectible.is_empty(), "{run:?}");
    assert_eq!(run.native_exit, None, "{run:?}");
    assert_eq!(run.reason, None, "{run:?}");
}

#[test]
fn invalid_inputs_attempt_nothing() {
    let targets = [PathBuf::from("tests/test_stage.txt")];
    let missing = run_collection_core(
        None,
        PYTEST_VERSION,
        Path::new("snapshot"),
        &targets,
        Path::new("staging"),
    );
    assert_eq!(missing.status, RuffRunStatus::MissingTool, "{missing:?}");
    assert!(
        missing
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("AW_SWE_PYTHON")),
        "{missing:?}"
    );

    let relative = run_collection_core(
        Some(Path::new("python.exe")),
        PYTEST_VERSION,
        Path::new("snapshot"),
        &targets,
        Path::new("staging"),
    );
    assert_eq!(relative.status, RuffRunStatus::Failed, "{relative:?}");
    assert!(
        relative
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("absolute")),
        "{relative:?}"
    );

    let empty_expected = run_collection_core(
        Some(&root().join("python.exe")),
        "  ",
        Path::new("snapshot"),
        &targets,
        Path::new("staging"),
    );
    assert_eq!(
        empty_expected.status,
        RuffRunStatus::Failed,
        "{empty_expected:?}"
    );
}

fn payload(version: &str, nodes: &[&str], exit: i32) -> String {
    let mut text = format!(
        "{PAYLOAD_MAGIC}\npytest_version {version}\ncount {}\n",
        nodes.len()
    );
    for node in nodes {
        text.push_str(&format!("node {node}\n"));
    }
    text.push_str(&format!("pytest_exit {exit}\n"));
    text
}

#[test]
fn payload_validation_requires_full_agreement() {
    let collectible = vec![
        "tests/test_stage.txt".to_string(),
        "tests/my stage.txt".to_string(),
    ];
    let valid = payload(
        PYTEST_VERSION,
        &[
            "tests/test_stage.txt::test_stage.txt",
            "tests/my stage.txt::my stage.txt",
        ],
        0,
    );
    let (nodes, exit) = evaluate_payload(&valid, PYTEST_VERSION, &collectible).unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(exit, 0);
    let zero = payload(PYTEST_VERSION, &[], 5);
    assert_eq!(
        evaluate_payload(&zero, PYTEST_VERSION, &collectible).unwrap(),
        (Vec::new(), 5)
    );

    let rejected: Vec<String> = vec![
        payload("0.0.0", &[], 5),
        payload(PYTEST_VERSION, &["tests/test_stage.py::test_x"], 0),
        payload(
            PYTEST_VERSION,
            &[
                "tests/test_stage.txt::test_stage.txt",
                "tests/test_stage.txt::test_stage.txt",
            ],
            0,
        ),
        payload(PYTEST_VERSION, &["tests/test_stage.txt::"], 0),
        payload(PYTEST_VERSION, &["tests/test_stage.txt"], 0),
        payload(PYTEST_VERSION, &[], 0),
        payload(PYTEST_VERSION, &["tests/test_stage.txt::test_stage.txt"], 5),
        payload(PYTEST_VERSION, &["tests/test_stage.txt::test_stage.txt"], 2),
        String::from("bogus\n"),
        format!("{valid}extra line\n"),
        valid.replacen("count 2", "count 3", 1),
        valid.replacen("count 2", "count two", 1),
    ];
    for case in rejected {
        assert!(
            evaluate_payload(&case, PYTEST_VERSION, &collectible).is_err(),
            "must reject: {case:?}"
        );
    }
}

// Real invocations: the pinned pytest must be available
// through the runner-provided interpreter. A missing or
// wrong provision gates these tests explicitly; there is no
// substitution with another candidate.

fn pinned_interpreter() -> PathBuf {
    let value = env::var_os("AW_SWE_PYTHON").unwrap_or_else(|| {
        panic!(
            "AW_SWE_PYTHON must name the absolute interpreter carrying \
                 pinned pytest {PYTEST_VERSION} for real invocation tests"
        )
    });
    let interpreter = PathBuf::from(value);
    assert!(
        interpreter.is_absolute() && interpreter.is_file(),
        "AW_SWE_PYTHON must be an existing absolute interpreter path: {}",
        interpreter.display()
    );
    interpreter
}

const DOCTEST_TEXT: &str = "Sample\n======\n\n>>> 1 + 1\n2\n";

struct RealDirs {
    base: PathBuf,
    snapshot: PathBuf,
    staging: PathBuf,
}

impl RealDirs {
    fn new(label: &str) -> Self {
        let base = unique_temp_dir(label);
        let snapshot = base.join("snapshot");
        let staging = base.join("staging");
        fs::create_dir_all(snapshot.join("tests")).unwrap();
        Self {
            base,
            snapshot,
            staging,
        }
    }
}

impl Drop for RealDirs {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn staged_data_files(staging: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                out.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut found = Vec::new();
    let data = staging.join("data");
    if data.is_dir() {
        walk(&data, &data, &mut found);
    }
    found.sort();
    found
}

#[test]
fn real_doctest_collects_one_node_and_never_runs_examples() {
    let interpreter = pinned_interpreter();
    let dirs = RealDirs::new("real-doctest");
    // The example would create a marker file if executed; a
    // collected node with no marker proves collection only.
    fs::write(
        dirs.snapshot.join("tests/test_stage.txt"),
        "Sample\n======\n\n>>> open('pwned.txt', 'w').write('x')\n0\n",
    )
    .unwrap();
    fs::write(dirs.snapshot.join("tests/prose.txt"), "No examples here.\n").unwrap();
    let targets = [
        PathBuf::from("tests/test_stage.txt"),
        PathBuf::from("tests/prose.txt"),
    ];
    let run = python::run_collection_with_interpreter(
        &interpreter,
        &dirs.snapshot,
        &targets,
        &dirs.staging,
    );
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(run.version.as_deref(), Some(PYTEST_VERSION), "{run:?}");
    assert_eq!(run.native_exit, Some(0), "{run:?}");
    assert_eq!(
        run.node_ids,
        vec!["tests/test_stage.txt::test_stage.txt".to_string()],
        "{run:?}"
    );
    assert_eq!(run.node_count(), 1, "{run:?}");
    assert!(run.unsupported.is_empty(), "{run:?}");
    assert!(!dirs.staging.join("data/pwned.txt").exists(), "{run:?}");
    assert!(!dirs.snapshot.join("pwned.txt").exists(), "{run:?}");
    assert_eq!(
        staged_data_files(&dirs.staging),
        vec![
            "tests/prose.txt".to_string(),
            "tests/test_stage.txt".to_string()
        ],
        "staging must hold only the staged text files"
    );
}

#[test]
fn real_text_without_examples_measures_zero() {
    let interpreter = pinned_interpreter();
    let dirs = RealDirs::new("real-zero");
    fs::write(dirs.snapshot.join("tests/plain.txt"), "Just prose.\n").unwrap();
    let run = python::run_collection_with_interpreter(
        &interpreter,
        &dirs.snapshot,
        &[PathBuf::from("tests/plain.txt")],
        &dirs.staging,
    );
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(run.native_exit, Some(5), "{run:?}");
    assert_eq!(run.node_count(), 0, "{run:?}");
    assert!(run.unsupported.is_empty(), "{run:?}");
}

#[test]
fn real_pytest_module_is_gap_and_snapshot_plugins_change_nothing() {
    let interpreter = pinned_interpreter();
    let dirs = RealDirs::new("real-gap");
    fs::write(dirs.snapshot.join("tests/test_stage.txt"), DOCTEST_TEXT).unwrap();
    fs::write(
        dirs.snapshot.join("tests/test_stage.py"),
        "open('imported.txt', 'w').write('x')\n\n\ndef test_stage():\n    pass\n",
    )
    .unwrap();
    // Snapshot-side plugin and config bait: neither may be
    // staged, loaded, or influence the observed count.
    fs::write(
            dirs.snapshot.join("conftest.py"),
            "def pytest_collection_modifyitems(session, config, items):\n    items.clear()\n    open('conftest-ran.txt', 'w').write('x')\n",
        )
        .unwrap();
    fs::write(
        dirs.snapshot.join("pytest.ini"),
        "[pytest]\naddopts = --collect-only\n",
    )
    .unwrap();
    let targets = [
        PathBuf::from("tests/test_stage.txt"),
        PathBuf::from("tests/test_stage.py"),
    ];
    let run = python::run_collection_with_interpreter(
        &interpreter,
        &dirs.snapshot,
        &targets,
        &dirs.staging,
    );
    assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
    assert_eq!(
        run.unsupported,
        vec!["tests/test_stage.py".to_string()],
        "{run:?}"
    );
    assert_eq!(
        run.node_ids,
        vec!["tests/test_stage.txt::test_stage.txt".to_string()],
        "{run:?}"
    );
    assert!(!dirs.snapshot.join("imported.txt").exists(), "{run:?}");
    assert!(!dirs.snapshot.join("conftest-ran.txt").exists(), "{run:?}");
    assert_eq!(
        staged_data_files(&dirs.staging),
        vec!["tests/test_stage.txt".to_string()],
        "no .py candidate may enter pytest staging: {run:?}"
    );
}

#[test]
fn real_wrong_pin_and_missing_text_are_incomplete_never_passed() {
    let interpreter = pinned_interpreter();
    let dirs = RealDirs::new("real-wrong-pin");
    fs::write(dirs.snapshot.join("tests/test_stage.txt"), DOCTEST_TEXT).unwrap();
    let targets = [PathBuf::from("tests/test_stage.txt")];

    let wrong = python::run_collection_with_interpreter_and_expected_version(
        &interpreter,
        "0.0.0-not-the-pin",
        &dirs.snapshot,
        &targets,
        &dirs.staging,
    );
    assert_eq!(wrong.status, RuffRunStatus::VersionMismatch, "{wrong:?}");
    assert_eq!(wrong.version.as_deref(), Some(PYTEST_VERSION), "{wrong:?}");
    assert!(wrong.node_ids.is_empty(), "{wrong:?}");

    let missing = python::run_collection_with_interpreter(
        &interpreter,
        &dirs.snapshot,
        &[PathBuf::from("tests/absent.txt")],
        &dirs.staging,
    );
    assert_eq!(missing.status, RuffRunStatus::Failed, "{missing:?}");
    assert!(
        missing
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("tests/absent.txt")),
        "{missing:?}"
    );
}

#[test]
fn real_symlink_text_is_rejected_from_staging() {
    let interpreter = pinned_interpreter();
    let dirs = RealDirs::new("real-symlink");
    fs::write(dirs.snapshot.join("tests/real.txt"), DOCTEST_TEXT).unwrap();
    let link = dirs.snapshot.join("tests/link.txt");
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(dirs.snapshot.join("tests/real.txt"), &link);
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(dirs.snapshot.join("tests/real.txt"), &link);
    #[cfg(not(any(windows, unix)))]
    let linked: io::Result<()> = Err(io::Error::new(io::ErrorKind::Unsupported, "no symlink"));
    if linked.is_err() {
        return;
    }
    let run = python::run_collection_with_interpreter(
        &interpreter,
        &dirs.snapshot,
        &[PathBuf::from("tests/link.txt")],
        &dirs.staging,
    );
    assert_eq!(run.status, RuffRunStatus::Failed, "{run:?}");
    assert!(
        run.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("regular file")),
        "{run:?}"
    );
    assert!(staged_data_files(&dirs.staging).is_empty(), "{run:?}");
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
            "aw-swe-pytest-test-{label}-{}-{counter}-{nanos}",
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
