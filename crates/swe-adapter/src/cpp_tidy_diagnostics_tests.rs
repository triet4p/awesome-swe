use super::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn classify(exit: Option<i32>, stdout: &str, stderr: &str) -> Result<Vec<RawDiagnostic>, String> {
    let root = Path::new("snapshot");
    classify_tidy_run(exit, stdout.as_bytes(), stderr.as_bytes(), root, root)
}

const TIDY_WARNING: &str = "src/tidy.cpp:2:27: warning: use nullptr [modernize-use-nullptr]\n    2 | int *ptr_entry() { return NULL; }\n      |                           ^~~~\n      |                           nullptr\n";

#[test]
fn silent_exit_zero_is_clean() {
    let outcome = classify(Some(0), "", "").expect("silent run classifies");
    assert!(outcome.is_empty());
}

#[test]
fn warnings_are_findings_and_promoted_errors_keep_their_check() {
    let outcome =
        classify(Some(0), TIDY_WARNING, "1 warning generated.\n").expect("warning run classifies");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].path, "src/tidy.cpp");
    assert_eq!((outcome[0].line, outcome[0].column), (2, 27));
    assert_eq!(outcome[0].severity, "warning");
    assert_eq!(outcome[0].message, "use nullptr");
    assert_eq!(outcome[0].check, "modernize-use-nullptr");

    let promoted = TIDY_WARNING
        .replace("warning: use nullptr", "error: use nullptr")
        .replace(
            "[modernize-use-nullptr]",
            "[modernize-use-nullptr,-warnings-as-errors]",
        );
    let outcome =
        classify(Some(1), &promoted, "1 warning generated.\n").expect("promoted run classifies");
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0].severity, "error");
    assert_eq!(outcome[0].check, "modernize-use-nullptr");
}

#[test]
fn frontend_warnings_are_not_tidy_findings() {
    let passthrough = "src/warn.cpp:1:24: warning: unused variable 'unused' [clang-diagnostic-unused-variable]\n    1 | int warn_entry() { int unused = 1; return 0; }\n";
    let outcome = classify(Some(0), passthrough, "1 warning generated.\n")
        .expect("passthrough warning run classifies");
    assert!(outcome.is_empty());

    // A frontend warning the trusted configuration promotes
    // to an error explains a failing exit without becoming a
    // tidy finding; the compiler leg owns that diagnostic.
    let promoted = passthrough
        .replace("warning: unused variable", "error: unused variable")
        .replace(
            "[clang-diagnostic-unused-variable]",
            "[clang-diagnostic-unused-variable,-warnings-as-errors]",
        );
    let outcome = classify(Some(1), &promoted, "1 warning generated.\n")
        .expect("promoted passthrough run classifies");
    assert!(outcome.is_empty());
}

#[test]
fn notes_are_never_findings() {
    let mut text = TIDY_WARNING.to_string();
    text.push_str("src/tidy.cpp:2:27: note: a related note [modernize-use-nullptr]\n");
    text.push_str("    1 | int s = \"x:1:2: error: fake\";\n");
    let outcome = classify(Some(0), &text, "").expect("note run classifies");
    assert_eq!(outcome.len(), 1);
}

#[test]
fn exit_and_output_must_agree() {
    let error_finding = TIDY_WARNING
        .replace("warning: use nullptr", "error: use nullptr")
        .replace(
            "[modernize-use-nullptr]",
            "[modernize-use-nullptr,-warnings-as-errors]",
        );
    for (exit, stdout, stderr) in [
        (Some(1), TIDY_WARNING, ""),
        (Some(0), error_finding.as_str(), ""),
        (Some(1), "", "Error: no checks enabled.\n"),
        (Some(2), error_finding.as_str(), ""),
        (
            Some(0),
            "src/x.cpp:1:2: warning: something without a check\n",
            "",
        ),
        (Some(1), "", "Error while processing src/x.cpp.\n"),
    ] {
        assert!(
            classify(exit, stdout, stderr).is_err(),
            "exit {exit:?} stdout {stdout:?} stderr {stderr:?} must not classify"
        );
    }
    assert!(classify(None, "", "").is_err(), "no exit must not classify");
}

#[test]
fn frontend_errors_mean_the_checks_did_not_run() {
    let frontend =
        "src/broken.cpp:1:29: error: use of undeclared identifier 'x' [clang-diagnostic-error]\n";
    assert!(classify(Some(1), frontend, "1 error generated.\n").is_err());
}

#[test]
fn unattributable_and_unreadable_output_do_not_classify() {
    let outside = "../outside.cpp:1:1: warning: use nullptr [modernize-use-nullptr]\n";
    assert!(classify(Some(0), outside, "").is_err());
    let root = Path::new("snapshot");
    assert!(
        classify_tidy_run(Some(0), &[0xff, 0xfe], b"", root, root).is_err(),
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
            "aw-swe-cpp-tidy-{label}-{}-{nanos}-{ordinal}",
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

const TIDY_TU: &str = "#include <cstddef>\nint *ptr_entry() { return NULL; }\n";
const WARN_TU: &str = "int warn_entry() {\n  int unused = 1;\n  return 0;\n}\n";
const CLEAN_TU: &str = "int clean_entry() {\n  return 0;\n}\n";
const BROKEN_TU: &str = "int broken_entry() {\n  return missing_name;\n}\n";
const TRUSTED_CONFIG: &str = "Checks: \"modernize-use-nullptr\"\n";

struct RealFixture {
    root: PathBuf,
    source_root: PathBuf,
    database: crate::cpp_compile_db::CppCompileDatabase,
    trusted_config: PathBuf,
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
    let trusted_config = root.join("trusted.tidy.yaml");
    fs::write(&trusted_config, TRUSTED_CONFIG).expect("trusted config written");
    RealFixture {
        root,
        source_root,
        database,
        trusted_config,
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
fn real_tidy_only_compiler_only_and_clean_are_independent() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "independent",
        &[
            ("tidy.cpp", TIDY_TU),
            ("warn.cpp", WARN_TU),
            ("clean.cpp", CLEAN_TU),
        ],
        &[
            ("tidy.cpp", &[][..]),
            ("warn.cpp", &["-Wall", "-Wextra"][..]),
            ("clean.cpp", &[][..]),
        ],
    );
    let scope = scope_for(&fixture.database);
    let before = tree_bytes(&fixture.root);

    // The NULL translation unit compiles cleanly under its
    // context and is flagged only by clang-tidy; the warning
    // unit is flagged only by the compiler, whose warning
    // clang-tidy re-emits without it becoming a tidy finding;
    // the clean unit is silent in both legs.
    let compiler =
        crate::cpp_compiler_diagnostics::check_compiler(&toolchain, &fixture.database, &scope);
    assert_eq!(
        compiler.status,
        crate::cpp_compiler_diagnostics::CppCompilerStatus::Complete,
        "{compiler:?}"
    );
    assert_eq!(compiler.checked_tus.len(), 3);
    assert_eq!(compiler.diagnostics.len(), 1, "{compiler:?}");
    assert_eq!(compiler.diagnostics[0].path, "warn.cpp");
    assert_eq!(compiler.diagnostics[0].severity, "warning");

    let tidy = check_tidy(
        &toolchain,
        &fixture.database,
        &scope,
        &fixture.trusted_config,
    );
    assert_eq!(tidy.status, CppTidyStatus::Complete, "{tidy:?}");
    assert_eq!(tidy.checked_tus.len(), 3);
    assert_eq!(tidy.diagnostics.len(), 1, "{tidy:?}");
    let finding = &tidy.diagnostics[0];
    assert_eq!(finding.path, "tidy.cpp");
    assert_eq!(finding.check, "modernize-use-nullptr");
    assert_eq!((finding.line, finding.column), (2, 27));
    assert_eq!(finding.units, ["core"]);
    assert!(
        tidy.completed_scopes.contains(&CppCompletedScope {
            unit: "core".to_string(),
            config_signature: finding.config_signature.clone(),
        }),
        "completed scopes credit the measured configurations"
    );
    assert_eq!(tree_bytes(&fixture.root), before);
}

#[test]
fn real_head_config_beside_sources_never_changes_trusted_checks() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "head-config",
        &[("tidy.cpp", TIDY_TU)],
        &[("tidy.cpp", &[][..])],
    );
    // A similar-looking configuration beside the sources that
    // disables every check — and is not even valid — must not
    // move the trusted result: the explicit configuration
    // replaces discovery rather than merging with it.
    fs::write(
        fixture.source_root.join(".clang-tidy"),
        "Checks: \"-*\"\nthis is not yaml: [\n",
    )
    .expect("head config written");
    let scope = scope_for(&fixture.database);
    let tidy = check_tidy(
        &toolchain,
        &fixture.database,
        &scope,
        &fixture.trusted_config,
    );
    assert_eq!(tidy.status, CppTidyStatus::Complete, "{tidy:?}");
    assert_eq!(tidy.diagnostics.len(), 1, "{tidy:?}");
    assert_eq!(tidy.diagnostics[0].check, "modernize-use-nullptr");
}

#[test]
fn real_broken_unit_is_tidy_incomplete_while_compiler_reports_the_error() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "broken",
        &[("broken.cpp", BROKEN_TU)],
        &[("broken.cpp", &[][..])],
    );
    let scope = scope_for(&fixture.database);

    let compiler =
        crate::cpp_compiler_diagnostics::check_compiler(&toolchain, &fixture.database, &scope);
    assert_eq!(
        compiler.status,
        crate::cpp_compiler_diagnostics::CppCompilerStatus::Complete,
        "{compiler:?}"
    );
    assert_eq!(compiler.diagnostics.len(), 1, "{compiler:?}");
    assert_eq!(compiler.diagnostics[0].severity, "error");

    let tidy = check_tidy(
        &toolchain,
        &fixture.database,
        &scope,
        &fixture.trusted_config,
    );
    assert_eq!(tidy.status, CppTidyStatus::Incomplete, "{tidy:?}");
    assert!(tidy.diagnostics.is_empty());
    assert!(tidy.checked_tus.is_empty());
    assert!(tidy.completed_scopes.is_empty());
    assert!(tidy.reason.is_some());
}

#[test]
fn real_missing_relative_and_nonfile_config_are_incomplete_never_clean() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "bad-config",
        &[("clean.cpp", CLEAN_TU)],
        &[("clean.cpp", &[][..])],
    );
    let scope = scope_for(&fixture.database);

    let missing = fixture.root.join("absent.tidy.yaml");
    let tidy = check_tidy(&toolchain, &fixture.database, &scope, &missing);
    assert_eq!(tidy.status, CppTidyStatus::Incomplete);
    assert!(tidy.checked_tus.is_empty());

    let relative = Path::new("trusted.tidy.yaml");
    let tidy = check_tidy(&toolchain, &fixture.database, &scope, relative);
    assert_eq!(tidy.status, CppTidyStatus::Incomplete);
    assert!(tidy.checked_tus.is_empty());

    let tidy = check_tidy(&toolchain, &fixture.database, &scope, &fixture.source_root);
    assert_eq!(tidy.status, CppTidyStatus::Incomplete);
    assert!(tidy.checked_tus.is_empty());
}
