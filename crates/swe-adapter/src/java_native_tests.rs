use super::*;
use crate::java_toolchain::{JavaToolchain, embedded_pin};
use std::collections::BTreeMap;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn root() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        r"C:\snapshot"
    } else {
        "/snapshot"
    })
}

fn under(path: &str) -> String {
    format!("{}{path}", root().display().to_string().replace('\\', "/"))
}

fn evaluate_format(
    exit: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    targets: &[&str],
) -> JavaFormatRun {
    evaluate_format_output(
        exit,
        stdout,
        stderr,
        &root(),
        &targets.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "1.28.0".to_string(),
    )
}

fn evaluate_compile(
    mode: JavaCompileMode,
    exit: Option<i32>,
    stderr: &[u8],
    targets: &[&str],
) -> JavaCompileRun {
    evaluate_compile_output(
        mode,
        exit,
        b"",
        stderr,
        &root(),
        &targets.iter().map(ToString::to_string).collect::<Vec<_>>(),
        CompileVersions {
            jdk: "25.0.5.1",
            error_prone: (mode == JavaCompileMode::ErrorProne).then_some("2.48.0"),
        },
    )
}

// Pure payload/exit agreement: no process is spawned.

#[test]
fn format_clean_and_drift_payloads_complete_as_distinct_outcomes() {
    let clean = evaluate_format(Some(0), b"", b"", &["Good.java"]);
    assert_eq!(clean.status, JavaNativeRunStatus::Completed);
    assert!(!clean.needs_format());
    assert_eq!(clean.native_exit, Some(0));

    let drift_stdout = format!("{}\n", under("/Drift.java"));
    let drift = evaluate_format(
        Some(1),
        drift_stdout.as_bytes(),
        b"",
        &["Good.java", "Drift.java"],
    );
    assert_eq!(drift.status, JavaNativeRunStatus::Completed, "{drift:?}");
    assert!(drift.needs_format());
    assert_eq!(drift.reformatted, ["Drift.java"]);
}

#[test]
fn format_contradictory_payloads_never_complete_as_drift() {
    // Exit 1 without any listed path.
    let no_path = evaluate_format(Some(1), b"", b"", &["Good.java"]);
    assert_eq!(no_path.status, JavaNativeRunStatus::Failed);
    // Exit 0 with a listed path.
    let stdout = format!("{}\n", under("/Drift.java"));
    let exit0 = evaluate_format(Some(0), stdout.as_bytes(), b"", &["Drift.java"]);
    assert_eq!(exit0.status, JavaNativeRunStatus::Failed);
    // Exit 1 with stderr errors is a processing failure (for
    // example a syntax error), not drift.
    let syntax = evaluate_format(Some(1), b"", b"Bad.java:1:1: error: nope\n", &["Bad.java"]);
    assert_eq!(syntax.status, JavaNativeRunStatus::Failed, "{syntax:?}");
    assert!(syntax.reason.expect("reason").contains("reported errors"));
    // A path that was not requested, a duplicate, and an
    // unexpected exit all fail.
    let outsider = format!("{}\n", under("/Other.java"));
    let outsider = evaluate_format(Some(1), outsider.as_bytes(), b"", &["Drift.java"]);
    assert_eq!(outsider.status, JavaNativeRunStatus::Failed);
    let dup = format!("{0}\n{0}\n", under("/Drift.java"));
    let dup = evaluate_format(Some(1), dup.as_bytes(), b"", &["Drift.java"]);
    assert_eq!(dup.status, JavaNativeRunStatus::Failed);
    let exit2 = evaluate_format(Some(2), b"", b"", &["Drift.java"]);
    assert_eq!(exit2.status, JavaNativeRunStatus::Failed);
    let no_exit = evaluate_format(None, b"", b"", &["Drift.java"]);
    assert_eq!(no_exit.status, JavaNativeRunStatus::Failed);
}

#[test]
fn compile_payloads_parse_into_actionable_diagnostics() {
    let path = under("/Bad.java");
    let stderr = format!(
        "{path}:4: error: incompatible types: int cannot be converted to String\n\
         \x20   String s = 42;\n\
         \x20              ^\n\
         {path}:5: error: incompatible types: String cannot be converted to int\n\
         2 errors\n"
    );
    let run = evaluate_compile(
        JavaCompileMode::CompileOnly,
        Some(1),
        stderr.as_bytes(),
        &["Bad.java"],
    );
    assert_eq!(run.status, JavaNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.mode.as_str(), "javac");
    assert_eq!(run.diagnostics.len(), 2);
    assert_eq!(run.diagnostics[0].severity, "error");
    assert_eq!(run.diagnostics[0].code, None);
    assert_eq!(run.diagnostics[0].path, "Bad.java");
    assert_eq!(run.diagnostics[0].line, 4);
    assert!(run.diagnostics[0].message.contains("incompatible types"));

    // An Error Prone check name becomes the diagnostic code and
    // is stripped from the message.
    let ep_path = under("/Ep.java");
    let stderr = format!(
        "{ep_path}:4: error: [DeadException] Exception created but not thrown\n\
         \x20   new IllegalStateException(\"boom\");\n\
         \x20   ^\n\
         \x20   (see https://errorprone.info/bugpattern/DeadException)\n\
         1 error\n"
    );
    let run = evaluate_compile(
        JavaCompileMode::ErrorProne,
        Some(1),
        stderr.as_bytes(),
        &["Ep.java"],
    );
    assert_eq!(run.status, JavaNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.mode.as_str(), "error_prone");
    assert_eq!(run.error_prone_version.as_deref(), Some("2.48.0"));
    assert_eq!(run.diagnostics.len(), 1);
    assert_eq!(run.diagnostics[0].code.as_deref(), Some("DeadException"));
    assert_eq!(
        run.diagnostics[0].message,
        "Exception created but not thrown"
    );

    // Lint warnings complete on exit 0 with their category code.
    let warn_path = under("/Warn.java");
    let stderr = format!(
        "{warn_path}:4: warning: [deprecation] Date(int,int,int) in Date has been deprecated\n\
         1 warning\n"
    );
    let run = evaluate_compile(
        JavaCompileMode::CompileOnly,
        Some(0),
        stderr.as_bytes(),
        &["Warn.java"],
    );
    assert_eq!(run.status, JavaNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.diagnostics[0].code.as_deref(), Some("deprecation"));
    assert_eq!(run.diagnostics[0].severity, "warning");

    // A source excerpt that merely contains ': error: ' is not a
    // diagnostic: its head does not name a requested target.
    let path = under("/Tricky.java");
    let stderr = format!(
        "{path}:3: error: incompatible types\n\
         \x20   String s = \"{path}:9: error: fake\";\n\
         1 error\n"
    );
    let run = evaluate_compile(
        JavaCompileMode::CompileOnly,
        Some(1),
        stderr.as_bytes(),
        &["Tricky.java"],
    );
    assert_eq!(run.status, JavaNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.diagnostics.len(), 1);
    assert_eq!(run.diagnostics[0].line, 3);
}

#[test]
fn compile_contradictory_payloads_never_complete() {
    let path = under("/Bad.java");
    let one_error = format!("{path}:4: error: nope\n1 error\n");
    // Exit 0 with an error diagnostic.
    let exit0 = evaluate_compile(
        JavaCompileMode::CompileOnly,
        Some(0),
        one_error.as_bytes(),
        &["Bad.java"],
    );
    assert_eq!(exit0.status, JavaNativeRunStatus::Failed);
    // Exit 1 with no error diagnostic.
    let exit1 = evaluate_compile(
        JavaCompileMode::CompileOnly,
        Some(1),
        b"1 warning\n",
        &["Bad.java"],
    );
    assert_eq!(exit1.status, JavaNativeRunStatus::Failed);
    // Summary count disagrees with the parsed diagnostics.
    let mismatch = format!("{path}:4: error: nope\n2 errors\n");
    let mismatch = evaluate_compile(
        JavaCompileMode::CompileOnly,
        Some(1),
        mismatch.as_bytes(),
        &["Bad.java"],
    );
    assert_eq!(mismatch.status, JavaNativeRunStatus::Failed, "{mismatch:?}");
    // A crash exit (4) is a tool failure, never a diagnostic set.
    let crash = evaluate_compile(
        JavaCompileMode::ErrorProne,
        Some(4),
        b"An exception has occurred in the compiler (25.0.5.1).\n",
        &["Bad.java"],
    );
    assert_eq!(crash.status, JavaNativeRunStatus::Failed);
    assert!(crash.diagnostics.is_empty());
    let no_exit = evaluate_compile(JavaCompileMode::CompileOnly, None, b"", &["Bad.java"]);
    assert_eq!(no_exit.status, JavaNativeRunStatus::Failed);
}

// Real invocations against the pinned toolchain.

fn verified_toolchain() -> JavaToolchain {
    JavaToolchain::resolve(&embedded_pin().expect("embedded pin parses"))
        .expect("pinned Java toolchain resolves in the provisioned environment")
}

struct TestSnapshot {
    root: PathBuf,
    files: BTreeMap<String, Vec<u8>>,
}

impl TestSnapshot {
    fn write(&mut self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).expect("fixture source");
        self.files
            .insert(name.to_string(), text.as_bytes().to_vec());
    }

    /// Source bytes and the full relative file set, for the
    /// source-unchanged proof.
    fn observe(&self) -> BTreeMap<String, Vec<u8>> {
        let mut observed = BTreeMap::new();
        collect_files(&self.root, &self.root, &mut observed);
        observed
    }
}

impl Drop for TestSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(dir).expect("read snapshot dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out);
        } else {
            let relative = path
                .strip_prefix(root)
                .expect("under root")
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(relative, fs::read(&path).expect("read file"));
        }
    }
}

#[test]
fn real_format_compile_and_error_prone_cases_leave_source_unchanged() {
    let toolchain = verified_toolchain();
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("java native snapshot"),
        files: BTreeMap::new(),
    };
    snapshot.write(
        "Good.java",
        "package demo;\n\nclass Good {\n  static int answer() {\n    return 42;\n  }\n}\n",
    );
    snapshot.write(
        "Drift.java",
        "package demo;\nclass Drift{static int f( ){return 1;}}\n",
    );
    snapshot.write(
        "Bad.java",
        "package demo;\n\nclass Bad {\n  static int f() {\n    String s = 42;\n    return s;\n  }\n}\n",
    );
    snapshot.write(
        "Ep.java",
        "package demo;\n\nclass Ep {\n  static void f() {\n    new IllegalStateException(\"boom\");\n  }\n}\n",
    );
    snapshot.write(
        "Warn.java",
        "package demo;\n\nclass Warn {\n  static void f() {\n    java.util.Date d = new java.util.Date(2020, 0, 1);\n    System.out.println(d);\n  }\n}\n",
    );
    let before = snapshot.observe();
    let out_plain = unique_temp_dir("java-out-plain");
    let out_ep = unique_temp_dir("java-out-ep");

    // Format: clean control and drift are distinct completed
    // outcomes, and neither writes the files.
    let clean = run_format_check(&toolchain, &snapshot.root, &[PathBuf::from("Good.java")]);
    assert_eq!(clean.status, JavaNativeRunStatus::Completed, "{clean:?}");
    assert_eq!(clean.native_exit, Some(0));
    assert_eq!(
        clean.version.as_deref(),
        Some(toolchain.formatter_version())
    );
    assert!(!clean.needs_format());

    let drift = run_format_check(
        &toolchain,
        &snapshot.root,
        &[PathBuf::from("Good.java"), PathBuf::from("Drift.java")],
    );
    assert_eq!(drift.status, JavaNativeRunStatus::Completed, "{drift:?}");
    assert_eq!(drift.native_exit, Some(1));
    assert!(drift.needs_format());
    assert_eq!(drift.reformatted, ["Drift.java"]);

    // Compile-only: a type error is an error diagnostic, a
    // deprecation under -Xlint:all is a warning diagnostic on
    // exit 0, and the Error Prone trigger compiles clean.
    let bad = run_javac(
        &toolchain,
        &snapshot.root,
        &[PathBuf::from("Bad.java")],
        &out_plain,
    );
    assert_eq!(bad.status, JavaNativeRunStatus::Completed, "{bad:?}");
    assert_eq!(bad.native_exit, Some(1));
    assert_eq!(bad.diagnostics.len(), 2);
    assert!(
        bad.diagnostics
            .iter()
            .all(|d| d.severity == "error" && d.code.is_none())
    );
    assert_eq!(bad.diagnostics[0].path, "Bad.java");
    assert_eq!(bad.diagnostics[0].line, 5);

    let warn = run_javac(
        &toolchain,
        &snapshot.root,
        &[PathBuf::from("Warn.java")],
        &out_plain,
    );
    assert_eq!(warn.status, JavaNativeRunStatus::Completed, "{warn:?}");
    assert_eq!(warn.native_exit, Some(0));
    assert_eq!(warn.diagnostics.len(), 1);
    assert_eq!(warn.diagnostics[0].severity, "warning");
    assert_eq!(warn.diagnostics[0].code.as_deref(), Some("deprecation"));

    let plain_ep = run_javac(
        &toolchain,
        &snapshot.root,
        &[PathBuf::from("Ep.java")],
        &out_plain,
    );
    assert_eq!(
        plain_ep.status,
        JavaNativeRunStatus::Completed,
        "{plain_ep:?}"
    );
    assert_eq!(plain_ep.native_exit, Some(0));
    assert!(plain_ep.diagnostics.is_empty(), "{plain_ep:?}");

    // Error Prone: the same source the plain compiler accepted
    // now carries a DeadException error diagnostic, while the
    // clean control stays clean under the plugin too.
    let ep = run_error_prone(
        &toolchain,
        &snapshot.root,
        &[PathBuf::from("Ep.java")],
        &out_ep,
    );
    assert_eq!(ep.status, JavaNativeRunStatus::Completed, "{ep:?}");
    assert_eq!(ep.mode, JavaCompileMode::ErrorProne);
    assert_eq!(
        ep.error_prone_version.as_deref(),
        Some(toolchain.error_prone_version())
    );
    assert_eq!(ep.native_exit, Some(1));
    assert_eq!(ep.diagnostics.len(), 1);
    assert_eq!(ep.diagnostics[0].severity, "error");
    assert_eq!(ep.diagnostics[0].code.as_deref(), Some("DeadException"));
    assert_eq!(ep.diagnostics[0].path, "Ep.java");
    assert_eq!(ep.diagnostics[0].line, 5);

    let ep_clean = run_error_prone(
        &toolchain,
        &snapshot.root,
        &[PathBuf::from("Good.java")],
        &out_ep,
    );
    assert_eq!(
        ep_clean.status,
        JavaNativeRunStatus::Completed,
        "{ep_clean:?}"
    );
    assert!(ep_clean.diagnostics.is_empty());
    assert!(out_ep.join("demo/Good.class").is_file());

    // Source-unchanged proof: identical bytes and identical file
    // set after format, compile, and Error Prone runs (class
    // files went to the caller output directories only).
    assert_eq!(snapshot.observe(), before);
    let _ = fs::remove_dir_all(&out_plain);
    let _ = fs::remove_dir_all(&out_ep);
}

#[test]
fn real_error_prone_method_invocations_complete_without_launcher_crash() {
    let toolchain = verified_toolchain();
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("java ep invocations"),
        files: BTreeMap::new(),
    };
    snapshot.write(
        "Support.java",
        "package demo;\n\nfinal class Support {\n  static int value() {\n    return 41;\n  }\n}\n",
    );
    // A static call into another compiled source is the AST shape
    // Error Prone visits through visitMethodInvocation; this used
    // to crash the pinned launcher on an unexported javac.model.
    snapshot.write(
        "Invocations.java",
        "package demo;\n\nclass Invocations {\n  static int render() {\n    return Support.value() + 1;\n  }\n}\n",
    );
    // Same method-invocation shape carrying an Error-Prone-only
    // finding that the plain compiler accepts.
    snapshot.write(
        "EpInvocation.java",
        "package demo;\n\nclass EpInvocation {\n  static int f() {\n    new IllegalStateException(\"boom\");\n    return Support.value() + 1;\n  }\n}\n",
    );
    let before = snapshot.observe();
    let out_plain = unique_temp_dir("java-ep-inv-plain");
    let out_ep = unique_temp_dir("java-ep-inv-ep");

    // javac accepts all three sources; the finding below is
    // Error-Prone-only, not a compiler error.
    let plain = run_javac(
        &toolchain,
        &snapshot.root,
        &[
            PathBuf::from("Support.java"),
            PathBuf::from("Invocations.java"),
            PathBuf::from("EpInvocation.java"),
        ],
        &out_plain,
    );
    assert_eq!(plain.status, JavaNativeRunStatus::Completed, "{plain:?}");
    assert_eq!(plain.native_exit, Some(0), "{plain:?}");
    assert!(
        plain.diagnostics.iter().all(|d| d.severity != "error"),
        "{plain:?}"
    );

    // Clean method-invocation source: the pinned launcher must
    // complete with exit 0, not crash with exit 4 /
    // IllegalAccessError over an unexported javac.model package.
    let clean = run_error_prone(
        &toolchain,
        &snapshot.root,
        &[
            PathBuf::from("Support.java"),
            PathBuf::from("Invocations.java"),
        ],
        &out_ep,
    );
    assert_eq!(clean.status, JavaNativeRunStatus::Completed, "{clean:?}");
    assert_eq!(clean.native_exit, Some(0), "{clean:?}");
    assert!(clean.diagnostics.is_empty(), "{clean:?}");
    assert!(out_ep.join("demo/Invocations.class").is_file());

    // The same machinery still reports an Error-Prone-only finding
    // with its source location instead of hiding it behind a crash.
    let finding = run_error_prone(
        &toolchain,
        &snapshot.root,
        &[
            PathBuf::from("Support.java"),
            PathBuf::from("EpInvocation.java"),
        ],
        &out_ep,
    );
    assert_eq!(
        finding.status,
        JavaNativeRunStatus::Completed,
        "{finding:?}"
    );
    assert_eq!(finding.native_exit, Some(1), "{finding:?}");
    let dead = finding
        .diagnostics
        .iter()
        .find(|d| d.code.as_deref() == Some("DeadException"))
        .expect("Error-Prone-only DeadException finding");
    assert_eq!(dead.severity, "error");
    assert_eq!(dead.path, "EpInvocation.java");
    assert_eq!(dead.line, 5);

    assert_eq!(snapshot.observe(), before);
    let _ = fs::remove_dir_all(&out_plain);
    let _ = fs::remove_dir_all(&out_ep);
}

#[test]
fn real_compile_rejects_output_inside_snapshot_before_spawning() {
    let toolchain = verified_toolchain();
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("java-inside-out"),
        files: BTreeMap::new(),
    };
    snapshot.write("Good.java", "class Good {}\n");
    let run = run_javac(
        &toolchain,
        &snapshot.root,
        &[PathBuf::from("Good.java")],
        &snapshot.root.join("classes"),
    );
    assert_eq!(run.status, JavaNativeRunStatus::Failed, "{run:?}");
    let reason = run.reason.clone().expect("reason");
    assert!(reason.contains("inside the snapshot"), "{reason}");
    assert!(!snapshot.root.join("classes").exists());
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "aw-swe-{label}-{}-{counter}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}
