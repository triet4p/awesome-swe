use super::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn violation(path: &Path, line: u32, column: u32) -> String {
    format!(
        "{}:{line}:{column}: error: code should be clang-formatted [-Wclang-format-violations]\n{snippet_line}\n{caret}\n",
        path.display(),
        snippet_line = "int main() {",
        caret = " ".repeat(column as usize - 1) + "^",
    )
}

#[test]
fn silent_exit_zero_is_clean() {
    let path = Path::new("src").join("main.cpp");
    let outcome = classify_format_run(Some(0), b"", &path).expect("silent run classifies");
    assert_eq!(outcome, FormatClassification::Clean);
}

#[test]
fn violation_lines_are_drift_at_the_first_position() {
    let path = Path::new("src").join("main.cpp");
    let stderr = format!("{}{}", violation(&path, 3, 5), violation(&path, 7, 1));
    let outcome = classify_format_run(Some(1), stderr.as_bytes(), &path).expect("drift classifies");
    assert_eq!(outcome, FormatClassification::Drift { line: 3, column: 5 });
}

#[test]
fn anything_but_pure_violations_is_unclassifiable() {
    let path = Path::new("src").join("main.cpp");
    let other = Path::new("src").join("other.cpp");
    let cases: Vec<(Option<i32>, Vec<u8>)> = vec![
        // A non-violation error beside a violation.
        (
            Some(1),
            format!("{}:1:2: error: something else\n", path.display()).into_bytes(),
        ),
        // Violations naming a different file.
        (Some(1), violation(&other, 1, 1).into_bytes()),
        // Exit 1 with no violation payload (missing file shape).
        (Some(1), b"no such file or directory\n".to_vec()),
        // Exit 0 disagreeing with violation lines.
        (Some(0), violation(&path, 1, 1).into_bytes()),
        // Exit 0 with unexplained output.
        (Some(0), b"note: something\n".to_vec()),
        // No exit at all.
        (None, b"".to_vec()),
    ];
    for (exit, stderr) in cases {
        assert!(
            classify_format_run(exit, &stderr, &path).is_err(),
            "exit {exit:?} must not classify"
        );
    }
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
            "aw-swe-cpp-format-{label}-{}-{nanos}-{ordinal}",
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

const TRUSTED_STYLE: &str =
    "BasedOnStyle: LLVM\nIndentWidth: 2\nAllowShortFunctionsOnASingleLine: None\n";
const HEAD_STYLE: &str =
    "BasedOnStyle: LLVM\nIndentWidth: 8\nAllowShortFunctionsOnASingleLine: None\n";
const CLEAN_TWO_SPACE: &str = "int clean_entry() {\n  return 0;\n}\n";
const EIGHT_SPACE: &str = "int eight_entry() {\n        return 0;\n}\n";

struct RealFixture {
    root: PathBuf,
    source_root: PathBuf,
    database: crate::cpp_compile_db::CppCompileDatabase,
    trusted_style: PathBuf,
}

fn load_fixture(
    toolchain: &crate::cpp_toolchain::CppToolchain,
    label: &str,
    files: &[(&str, &str)],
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
    let entries: Vec<serde_json::Value> = files
        .iter()
        .enumerate()
        .map(|(index, (rel, _))| {
            let abs = source_root.join(rel).display().to_string();
            serde_json::json!({
                "directory": build_dir.display().to_string(),
                "file": abs,
                "arguments": [
                    compiler.clone(),
                    "-c",
                    abs,
                    "-o",
                    format!("out{index}.o"),
                ],
            })
        })
        .collect();
    let db_path = build_dir.join("compile_commands.json");
    fs::write(
        &db_path,
        serde_json::to_string_pretty(&serde_json::json!(entries)).expect("db serializes"),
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
    let trusted_style = root.join("trusted-style.yaml");
    fs::write(&trusted_style, TRUSTED_STYLE).expect("trusted style written");
    RealFixture {
        root,
        source_root,
        database,
        trusted_style,
    }
}

fn scope_for(database: &crate::cpp_compile_db::CppCompileDatabase) -> CppScopeResolution {
    let root = database.source_root().to_path_buf();
    let mut affected: Vec<crate::cpp_scope::CppAffectedTu> = Vec::new();
    let mut configs: Vec<String> = Vec::new();
    for ctx in database.entries() {
        let source = repo_relative_pub(&root, &ctx.source_file).expect("in-boundary TU");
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

fn repo_relative_pub(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let mut segments = Vec::new();
    for component in relative.components() {
        match component {
            std::path::Component::Normal(part) => {
                segments.push(part.to_string_lossy().into_owned())
            }
            _ => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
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
fn real_drift_reports_exact_path_clean_stays_silent_bytes_unchanged() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "drift",
        &[("main.cpp", EIGHT_SPACE), ("clean.cpp", CLEAN_TWO_SPACE)],
    );
    let mut scope = scope_for(&fixture.database);
    // A second unit requesting the drifted TU shares attribution.
    let config = scope.configs.first().expect("one config").clone();
    scope.affected_tus.push(crate::cpp_scope::CppAffectedTu {
        source: "main.cpp".to_string(),
        unit: "extra".to_string(),
        config_signature: config,
    });

    let before = tree_bytes(&fixture.source_root);
    let evaluation = check_format(
        &toolchain,
        &fixture.database,
        &scope,
        &fixture.trusted_style,
    );
    let after = tree_bytes(&fixture.source_root);

    assert!(evaluation.is_complete(), "reason: {:?}", evaluation.reason);
    assert_eq!(evaluation.diagnostics.len(), 1);
    let diagnostic = &evaluation.diagnostics[0];
    assert_eq!(diagnostic.path, "main.cpp");
    assert_eq!(
        diagnostic.units,
        vec!["core".to_string(), "extra".to_string()]
    );
    assert!(diagnostic.line >= 1 && diagnostic.column >= 1);
    assert_eq!(
        evaluation.checked_paths,
        vec!["clean.cpp".to_string(), "main.cpp".to_string()]
    );
    assert!(
        evaluation
            .completed_scopes
            .iter()
            .any(|done| done.unit == "extra"),
        "completed run credits every requesting unit"
    );
    assert_eq!(before, after, "check-only run never changes worktree bytes");

    // A project-fallback scope over the same TUs measures too.
    let mut fallback = scope.clone();
    fallback.status = CppScopeStatus::ProjectFallback;
    let evaluation = check_format(
        &toolchain,
        &fixture.database,
        &fallback,
        &fixture.trusted_style,
    );
    assert!(evaluation.is_complete());
    assert_eq!(evaluation.diagnostics.len(), 1);
    assert_eq!(tree_bytes(&fixture.source_root), before);
}

#[test]
fn real_head_config_beside_sources_never_changes_trusted_style() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "headcfg",
        &[("main.cpp", CLEAN_TWO_SPACE), ("other.cpp", EIGHT_SPACE)],
    );
    // A similar-looking config in the measured tree disagrees with
    // the trusted style (8-space indent). Under it, main.cpp would
    // drift and other.cpp would pass; the trusted style reverses both.
    fs::write(fixture.source_root.join(".clang-format"), HEAD_STYLE).expect("head config written");
    let scope = scope_for(&fixture.database);

    let before = tree_bytes(&fixture.source_root);
    let evaluation = check_format(
        &toolchain,
        &fixture.database,
        &scope,
        &fixture.trusted_style,
    );
    assert!(evaluation.is_complete(), "reason: {:?}", evaluation.reason);
    assert_eq!(evaluation.diagnostics.len(), 1);
    assert_eq!(evaluation.diagnostics[0].path, "other.cpp");
    assert_eq!(tree_bytes(&fixture.source_root), before);

    // Even a broken head config is never consulted.
    fs::write(
        fixture.source_root.join(".clang-format"),
        "Broken: [unclosed\n",
    )
    .expect("broken head config written");
    let evaluation = check_format(
        &toolchain,
        &fixture.database,
        &scope,
        &fixture.trusted_style,
    );
    assert!(evaluation.is_complete(), "reason: {:?}", evaluation.reason);
    assert_eq!(evaluation.diagnostics.len(), 1);
    assert_eq!(evaluation.diagnostics[0].path, "other.cpp");
}

#[test]
fn real_missing_relative_style_and_missing_file_are_incomplete_never_clean() {
    let toolchain = real_toolchain();
    let fixture = load_fixture(
        &toolchain,
        "incomplete",
        &[("main.cpp", EIGHT_SPACE), ("clean.cpp", CLEAN_TWO_SPACE)],
    );
    let scope = scope_for(&fixture.database);

    let missing_style = fixture.root.join("no-such-style.yaml");
    let evaluation = check_format(&toolchain, &fixture.database, &scope, &missing_style);
    assert!(!evaluation.is_complete());
    assert!(evaluation.diagnostics.is_empty());
    assert!(evaluation.checked_paths.is_empty());
    assert!(
        evaluation
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("trusted style")),
        "reason: {:?}",
        evaluation.reason
    );

    let evaluation = check_format(
        &toolchain,
        &fixture.database,
        &scope,
        Path::new("relative-style.yaml"),
    );
    assert!(!evaluation.is_complete());
    assert!(
        evaluation
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("not absolute")),
        "reason: {:?}",
        evaluation.reason
    );

    // An incomplete scope names its own reason and measures nothing.
    let mut incomplete_scope = scope.clone();
    incomplete_scope.status = CppScopeStatus::Incomplete;
    incomplete_scope.reason = Some("no compile context".to_string());
    let evaluation = check_format(
        &toolchain,
        &fixture.database,
        &incomplete_scope,
        &fixture.trusted_style,
    );
    assert!(!evaluation.is_complete());
    assert!(evaluation.checked_paths.is_empty());
    assert!(
        evaluation
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("no compile context"))
    );

    // A TU vanished after loading: the clean TU was measured, the
    // run still stops incomplete instead of reading as clean.
    fs::remove_file(fixture.source_root.join("main.cpp")).expect("fixture TU removed");
    let evaluation = check_format(
        &toolchain,
        &fixture.database,
        &scope,
        &fixture.trusted_style,
    );
    assert!(!evaluation.is_complete());
    assert_eq!(evaluation.checked_paths, vec!["clean.cpp".to_string()]);
    assert!(
        evaluation
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("main.cpp")),
        "reason: {:?}",
        evaluation.reason
    );
    assert!(evaluation.completed_scopes.is_empty());
}
