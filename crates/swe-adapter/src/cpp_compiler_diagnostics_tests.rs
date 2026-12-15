use super::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn classify(exit: Option<i32>, stderr: &str) -> Result<Vec<RawDiagnostic>, String> {
    let root = Path::new("snapshot");
    classify_compiler_run(exit, stderr.as_bytes(), root, root)
}

#[test]
fn silent_exit_zero_is_clean() {
    let outcome = classify(Some(0), "").expect("silent run classifies");
    assert!(outcome.is_empty());
}

#[test]
fn warnings_are_findings_at_their_positions_with_their_group() {
    let stderr = "src/warn.cpp:1:24: warning: unused variable 'unused' [-Wunused-variable]\n    1 | int warn_entry() { int unused = 1; return 0; }\n      |                        ^~~~~~\n1 warning generated.\n";
    let outcome = classify(Some(0), stderr).expect("warning run classifies");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].path, "src/warn.cpp");
    assert_eq!((outcome[0].line, outcome[0].column), (1, 24));
    assert_eq!(outcome[0].severity, "warning");
    assert_eq!(outcome[0].message, "unused variable 'unused'");
    assert_eq!(outcome[0].code.as_deref(), Some("-Wunused-variable"));
}

#[test]
fn errors_and_fatal_errors_are_findings_on_a_failing_exit() {
    let error = "src/broken.cpp:1:29: error: use of undeclared identifier 'missing_name'\n1 error generated.\n";
    let outcome = classify(Some(1), error).expect("error run classifies");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].severity, "error");
    assert_eq!(outcome[0].code, None);

    let fatal = "src/missing.cpp:1:10: fatal error: 'nope.h' file not found\n1 error generated.\n";
    let outcome = classify(Some(1), fatal).expect("fatal run classifies");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].severity, "fatal error");
    assert_eq!(outcome[0].message, "'nope.h' file not found");
}

#[test]
fn notes_and_excerpt_lines_never_become_findings() {
    let stderr = "src/macro.cpp:1:9: warning: 'FOO' macro redefined [-Wmacro-redefined]\n    1 | #define FOO 2\n      |         ^\n<command line>:1:9: note: previous definition is here\n    1 | exit(0); // not:1:2: error: real\n1 warning generated.\n";
    let outcome = classify(Some(0), stderr).expect("note run classifies");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].severity, "warning");
}

#[test]
fn diagnostics_in_headers_attribute_to_the_header_path() {
    let stderr = "src/hw.h:1:30: warning: unused variable 'unused_h' [-Wunused-variable]\n1 warning generated.\n";
    let outcome = classify(Some(0), stderr).expect("header run classifies");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].path, "src/hw.h");
}

#[test]
fn exit_and_output_must_agree() {
    let warning = "src/warn.cpp:1:24: warning: unused variable 'unused' [-Wunused-variable]\n";
    let error = "src/broken.cpp:1:29: error: use of undeclared identifier 'x'\n";
    for (exit, text) in [
        (Some(1), warning),
        (Some(0), error),
        (Some(1), ""),
        (Some(2), error),
        (None, ""),
        (None, error),
    ] {
        assert!(
            classify(exit, text).is_err(),
            "exit {exit:?} with {text:?} must not classify"
        );
    }
}

#[test]
fn unattributable_and_unreadable_output_do_not_classify() {
    let outside = "../outside.cpp:1:1: warning: unused variable 'x' [-Wunused-variable]\n";
    assert!(classify(Some(0), outside).is_err());
    let root = Path::new("snapshot");
    assert!(
        classify_compiler_run(Some(0), &[0xff, 0xfe], root, root).is_err(),
        "invalid UTF-8 must not classify"
    );
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let ordinal = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "aw-swe-cpp-compiler-{label}-{}-{nanos}-{ordinal}",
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

fn real_home(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .expect("real C++ test homes must be set")
}

fn real_toolchain() -> crate::cpp_toolchain::CppToolchain {
    let pin = crate::cpp_toolchain::embedded_pin().expect("embedded pin parses");
    crate::cpp_toolchain::CppToolchain::resolve_with(
        &pin,
        Some(&real_home("LLVM_HOME")),
        Some(&real_home("CMAKE_HOME")),
        Some(&real_home("NINJA_HOME")),
        &[],
    )
    .expect("pinned toolchain resolves")
}

const CLEAN_TU: &str = "int clean_entry() {\n  return 0;\n}\n";
const WARN_TU: &str = "int warn_entry() {\n  int unused = 1;\n  return 0;\n}\n";
const BROKEN_TU: &str = "int broken_entry() {\n  return missing_name;\n}\n";
const CONFIG_TU: &str = "#if defined(FAIL_CASE)\n#error configured failure\n#endif\nint config_entry() {\n  return 0;\n}\n";

struct RealFixture {
    root: PathBuf,
    source_root: PathBuf,
    database: crate::cpp_compile_db::CppCompileDatabase,
}

fn load_fixture(
    toolchain: &crate::cpp_toolchain::CppToolchain,
    label: &str,
    files: &[(&str, &str)],
    entries: &[(&str, &[&str])],
) -> RealFixture {
    let root = unique_temp_dir(label);
    let source_root = root.join("src");
    let build_dir = root.join("build");
    fs::create_dir_all(&build_dir).expect("build dir");
    for (rel, text) in files {
        let path = source_root.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("parent dir");
        fs::write(&path, text).expect("fixture file");
    }
    let compiler = toolchain.clangxx_executable().display().to_string();
    let mut json_entries: Vec<serde_json::Value> = Vec::new();
    for (index, (rel, extra)) in entries.iter().enumerate() {
        let abs = source_root.join(rel).display().to_string();
        let mut arguments: Vec<String> = vec![compiler.clone()];
        arguments.extend(extra.iter().map(|arg| (*arg).to_string()));
        arguments.extend([
            "-c".to_string(),
            abs.clone(),
            "-o".to_string(),
            format!("out{index}.o"),
        ]);
        json_entries.push(serde_json::json!({
            "directory": build_dir.display().to_string(),
            "file": abs,
            "arguments": arguments,
        }));
    }
    let db_path = build_dir.join("compile_commands.json");
    fs::write(
        &db_path,
        serde_json::to_string_pretty(&serde_json::json!(json_entries)).expect("db serializes"),
    )
    .expect("db written");
    let database = crate::cpp_compile_db::load_compile_database(
        toolchain,
        &crate::cpp_compile_db::CppCompileDbExpectation {
            database_path: db_path,
            build_dir,
            source_root: source_root.clone(),
        },
    )
    .expect("database loads");
    RealFixture {
        root,
        source_root,
        database,
    }
}

fn scope_for(database: &crate::cpp_compile_db::CppCompileDatabase) -> CppScopeResolution {
    let root = database.source_root().to_path_buf();
    let mut affected: Vec<crate::cpp_scope::CppAffectedTu> = Vec::new();
    let mut configs: Vec<String> = Vec::new();
    for ctx in database.entries() {
        let source = repo_relative(&root, &ctx.source_file).expect("in-boundary TU");
        affected.push(crate::cpp_scope::CppAffectedTu {
            source,
            unit: "core".to_string(),
            config_signature: ctx.config_signature.clone(),
        });
        if !configs.contains(&ctx.config_signature) {
            configs.push(ctx.config_signature.clone());
        }
    }
    affected.sort();
    affected.dedup();
    configs.sort();
    CppScopeResolution {
        status: CppScopeStatus::Completed,
        requested: Vec::new(),
        affected_units: vec!["core".to_string()],
        seed_units: vec!["core".to_string()],
        configs,
        affected_tus: affected,
        reason: None,
    }
}

fn tree_bytes(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("fixture dir reads") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("in tree")
                    .display()
                    .to_string();
                out.insert(rel, fs::read(&path).expect("fixture file reads"));
            }
        }
    }
    out
}

#[test]
fn real_warning_error_and_clean_at_exact_paths_bytes_unchanged() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "mixed",
        &[
            ("warn.cpp", WARN_TU),
            ("broken.cpp", BROKEN_TU),
            ("clean.cpp", CLEAN_TU),
        ],
        &[
            ("warn.cpp", &["-Wall", "-Wextra"][..]),
            ("broken.cpp", &[][..]),
            ("clean.cpp", &[][..]),
        ],
    );
    let scope = scope_for(&fixture.database);
    let before = tree_bytes(&fixture.root);
    let evaluation = check_compiler(&toolchain, &fixture.database, &scope);
    assert_eq!(
        evaluation.status,
        CppCompilerStatus::Complete,
        "{evaluation:?}"
    );
    assert_eq!(evaluation.checked_tus.len(), 3);
    assert_eq!(evaluation.diagnostics.len(), 2, "{evaluation:?}");

    let warning = evaluation
        .diagnostics
        .iter()
        .find(|diag| diag.path == "warn.cpp")
        .expect("warning diagnostic");
    assert_eq!(warning.severity, "warning");
    assert_eq!((warning.line, warning.column), (2, 7));
    assert_eq!(warning.code.as_deref(), Some("-Wunused-variable"));
    assert_eq!(warning.units, ["core"]);

    let error = evaluation
        .diagnostics
        .iter()
        .find(|diag| diag.path == "broken.cpp")
        .expect("error diagnostic");
    assert_eq!(error.severity, "error");
    assert_eq!((error.line, error.column), (2, 10));

    assert!(
        evaluation.completed_scopes.contains(&CppCompletedScope {
            unit: "core".to_string(),
            config_signature: warning.config_signature.clone(),
        }),
        "completed scopes credit the measured configurations"
    );
    // The build directory the contexts ran in must not gain
    // object or preprocessed files from this leg, and the
    // measured tree keeps its exact bytes.
    assert_eq!(tree_bytes(&fixture.root), before);
}

#[test]
fn real_same_tu_under_two_configs_only_one_fails() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "configs",
        &[("config.cpp", CONFIG_TU)],
        &[
            ("config.cpp", &["-DFAIL_CASE=1"][..]),
            ("config.cpp", &[][..]),
        ],
    );
    let failing_signature = fixture
        .database
        .entries()
        .iter()
        .find(|ctx| ctx.arguments.iter().any(|arg| arg == "-DFAIL_CASE=1"))
        .expect("failing context")
        .config_signature
        .clone();
    let scope = scope_for(&fixture.database);
    assert_eq!(scope.affected_tus.len(), 2);
    let evaluation = check_compiler(&toolchain, &fixture.database, &scope);
    assert_eq!(
        evaluation.status,
        CppCompilerStatus::Complete,
        "{evaluation:?}"
    );
    assert_eq!(evaluation.checked_tus.len(), 2);
    assert_eq!(evaluation.diagnostics.len(), 1, "{evaluation:?}");
    let diag = &evaluation.diagnostics[0];
    assert_eq!(diag.path, "config.cpp");
    assert_eq!(diag.severity, "error");
    assert_eq!(diag.config_signature, failing_signature);
}

#[test]
fn real_missing_file_and_incomplete_inputs_are_incomplete_never_clean() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "missing",
        &[("clean.cpp", CLEAN_TU)],
        &[("clean.cpp", &[][..])],
    );
    let scope = scope_for(&fixture.database);

    // The TU vanished after the database loaded.
    fs::remove_file(fixture.source_root.join("clean.cpp")).expect("source removed");
    let evaluation = check_compiler(&toolchain, &fixture.database, &scope);
    assert_eq!(evaluation.status, CppCompilerStatus::Incomplete);
    assert!(evaluation.diagnostics.is_empty());
    assert!(evaluation.checked_tus.is_empty());
    assert!(evaluation.completed_scopes.is_empty());
    assert!(evaluation.reason.is_some());

    // An incomplete scope never starts a run.
    let mut incomplete_scope = scope_for(&fixture.database);
    incomplete_scope.status = CppScopeStatus::Incomplete;
    incomplete_scope.reason = Some("declared scope unresolved".to_string());
    let evaluation = check_compiler(&toolchain, &fixture.database, &incomplete_scope);
    assert_eq!(evaluation.status, CppCompilerStatus::Incomplete);
    assert!(evaluation.checked_tus.is_empty());

    // A requested configuration with no context is incomplete,
    // never a silently smaller scope.
    let mut unknown_scope = scope_for(&fixture.database);
    unknown_scope.affected_tus[0].config_signature = "no-such-configuration".to_string();
    let evaluation = check_compiler(&toolchain, &fixture.database, &unknown_scope);
    assert_eq!(evaluation.status, CppCompilerStatus::Incomplete);
    assert!(evaluation.checked_tus.is_empty());
}
