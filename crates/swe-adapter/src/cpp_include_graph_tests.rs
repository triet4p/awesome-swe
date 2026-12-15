use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn binding() -> ImportCycleBinding<'static> {
    ImportCycleBinding {
        rule_id: "DEP-001",
        severity: "error",
    }
}

fn edge(from: &str, to: &str, line: u32, config: &str) -> CppIncludeEdge {
    CppIncludeEdge {
        from: from.to_string(),
        to: to.to_string(),
        path: from.to_string(),
        line,
        column: 1,
        end_line: line,
        end_column: 20,
        config_signature: config.to_string(),
    }
}

#[test]
fn hierarchy_parser_reads_depths_and_ignores_diagnostics() {
    let text = "clang++: warning: unused argument\n. inc/a.h\n.. inc/b.h\n... inc/a.h\nnot a hierarchy line\n. inc/c.h\n";
    let entries = parse_hierarchy(text);
    let rendered: Vec<(u32, String)> = entries
        .iter()
        .map(|(depth, path)| (*depth, path.display().to_string()))
        .collect();
    assert_eq!(
        rendered,
        vec![
            (1, "inc/a.h".to_string()),
            (2, "inc/b.h".to_string()),
            (3, "inc/a.h".to_string()),
            (1, "inc/c.h".to_string()),
        ]
    );
}

#[test]
fn directive_spans_match_literal_spellings_but_never_computed_ones() {
    let text = "#ifndef B_H\n#define B_H\n#include \"a.h\"\n#include <vector>\n#include \"../shared.h\"\n#include COMPUTED_HDR\n#endif\n";
    let directives = directives_in(text);
    assert_eq!(directives.len(), 4);
    assert_eq!(directives[0].line, 3);
    assert_eq!(directives[0].column, 1);
    assert_eq!(directives[0].spelling.as_deref(), Some("a.h"));
    assert_eq!(directives[3].spelling, None);

    let includer = Path::new("root/src/sub/b.h");
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let slot = match_directive(&directives, &used, includer, Path::new("root/src/a.h"))
        .expect("quoted spelling resolves beside the includer tree");
    assert_eq!(slot, 0);
    used.insert(slot);
    // A repeated inclusion through the same directive reuses its span.
    assert_eq!(
        match_directive(&directives, &used, includer, Path::new("root/src/a.h")),
        Some(slot)
    );
    // `../shared.h` resolves through the includer's directory.
    let slot = match_directive(
        &directives,
        &BTreeSet::new(),
        includer,
        Path::new("root/src/shared.h"),
    )
    .expect("dot-dot spelling resolves against the includer");
    assert_eq!(directives[slot].spelling.as_deref(), Some("../shared.h"));
    // No literal spelling names an unrelated target, and the
    // computed include (slot 3) never matches anything.
    assert_eq!(
        match_directive(
            &directives,
            &BTreeSet::new(),
            includer,
            Path::new("root/src/whatever.h"),
        ),
        None
    );
}

#[test]
fn new_edge_through_unchanged_header_closes_cycle() {
    let base = vec![
        edge("main.cpp", "a.h", 1, "cfg"),
        edge("a.h", "b.h", 3, "cfg"),
    ];
    let mut head = base.clone();
    head.push(edge("b.h", "a.h", 3, "cfg"));
    let findings = evaluate_edges(&base, &head, &binding()).expect("edges judge");
    assert_eq!(findings.len(), 1);
    let finding = &findings[0].finding;
    assert_eq!(finding.rule_id, "DEP-001");
    assert_eq!(finding.path, "b.h");
    assert_eq!(finding.line, 3);
    assert_eq!(finding.cycle, vec!["b.h", "a.h", "b.h"]);
    assert_eq!(findings[0].config_signature, "cfg");
}

#[test]
fn unchanged_cycle_and_new_acyclic_edge_are_clean() {
    let cyclic = vec![
        edge("main.cpp", "a.h", 1, "cfg"),
        edge("a.h", "b.h", 3, "cfg"),
        edge("b.h", "a.h", 3, "cfg"),
    ];
    let findings = evaluate_edges(&cyclic, &cyclic, &binding()).expect("edges judge");
    assert!(findings.is_empty(), "pre-existing cycle stays clean");

    let base = vec![edge("main.cpp", "a.h", 1, "cfg")];
    let mut head = base.clone();
    head.push(edge("a.h", "c.h", 4, "cfg"));
    let findings = evaluate_edges(&base, &head, &binding()).expect("edges judge");
    assert!(findings.is_empty(), "acyclic new edge stays clean");
}

#[test]
fn mutually_exclusive_configurations_never_synthesize_a_cycle() {
    // Configuration A walks x -> y; configuration B walks y -> x.
    // Merged they would close a cycle; judged per configuration
    // neither edge closes anything.
    let base = vec![
        edge("main.cpp", "x.h", 2, "cfg-a"),
        edge("main.cpp", "y.h", 4, "cfg-b"),
    ];
    let mut head = base.clone();
    head.push(edge("x.h", "y.h", 3, "cfg-a"));
    head.push(edge("y.h", "x.h", 3, "cfg-b"));
    let findings = evaluate_edges(&base, &head, &binding()).expect("edges judge");
    assert!(findings.is_empty(), "no synthetic cross-config cycle");

    // Both new edges under one configuration, where each one's
    // return path also exists in that configuration, fire.
    let mut head = base.clone();
    head.push(edge("x.h", "y.h", 3, "cfg-a"));
    head.push(edge("y.h", "x.h", 3, "cfg-a"));
    let findings = evaluate_edges(&base, &head, &binding()).expect("edges judge");
    assert_eq!(findings.len(), 2);
    assert!(findings.iter().all(|f| f.config_signature == "cfg-a"));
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
            "aw-swe-cpp-include-test-{label}-{}-{counter}-{nanos}",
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

/// One snapshot side: files written under a fresh source root, a
/// compilation database for `main.cpp` under each spelling in
/// `context_extras` (one configuration per entry), loaded through
/// the public loader against the probed toolchain.
struct RealSide {
    source_root: PathBuf,
    database: crate::cpp_compile_db::CppCompileDatabase,
}

fn load_side(
    toolchain: &crate::cpp_toolchain::CppToolchain,
    label: &str,
    files: &[(String, String)],
    context_extras: &[Vec<String>],
) -> RealSide {
    let root = unique_temp_dir(label);
    let source_root = root.join("src");
    let build_dir = root.join("build");
    fs::create_dir_all(&build_dir).expect("build dir");
    for (rel, text) in files {
        let path = source_root.join(path_from_posix(rel));
        fs::create_dir_all(path.parent().expect("parent")).expect("parent dir");
        fs::write(&path, text).expect("fixture file");
    }
    let compiler = toolchain.clangxx_executable().display().to_string();
    let main_abs = source_root.join("main.cpp").display().to_string();
    let entries: Vec<serde_json::Value> = context_extras
        .iter()
        .enumerate()
        .map(|(index, extra)| {
            let mut argv = vec![serde_json::Value::String(compiler.clone())];
            argv.extend(
                extra
                    .iter()
                    .map(|arg| serde_json::Value::String(arg.clone())),
            );
            argv.push(serde_json::json!("-c"));
            argv.push(serde_json::json!(main_abs.clone()));
            argv.push(serde_json::json!("-o"));
            argv.push(serde_json::json!(format!("main{index}.o")));
            serde_json::json!({
                "directory": build_dir.display().to_string(),
                "file": main_abs.clone(),
                "arguments": argv,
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
    RealSide {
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

fn compile_ok(toolchain: &crate::cpp_toolchain::CppToolchain, side: &RealSide) -> bool {
    Command::new(toolchain.clangxx_executable())
        .arg("-fsyntax-only")
        .arg(side.source_root.join("main.cpp"))
        .output()
        .expect("compiler spawns")
        .status
        .success()
}

const MAIN_INCLUDES_A: &str = "#include \"a.h\"\nint main() { return 0; }\n";
const A_H: &str = "#ifndef A_H\n#define A_H\n#include \"b.h\"\nint a_decl();\n#endif\n";
const B_H_BASE: &str = "#ifndef B_H\n#define B_H\nint b_decl();\n#endif\n";
const B_H_CYCLE: &str = "#ifndef B_H\n#define B_H\n#include \"a.h\"\nint b_decl();\n#endif\n";
const B_H_ACYCLIC: &str = "#ifndef B_H\n#define B_H\n#include \"c.h\"\nint b_decl();\n#endif\n";
const C_H: &str = "#ifndef C_H\n#define C_H\nint c_decl();\n#endif\n";

#[test]
fn real_guarded_cycle_new_edge_fires_unchanged_and_acyclic_stay_clean() {
    let toolchain = real_toolchain();
    let no_extra: &[Vec<String>] = &[Vec::new()];
    let files = |b_h: &str| -> Vec<(String, String)> {
        [
            ("main.cpp", MAIN_INCLUDES_A),
            ("a.h", A_H),
            ("b.h", b_h),
            ("c.h", C_H),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    };
    let base = load_side(&toolchain, "guard-base", &files(B_H_BASE), no_extra);
    let head = load_side(&toolchain, "guard-head", &files(B_H_CYCLE), no_extra);

    // Include guards keep compilation green; the graph must
    // still see the new b.h -> a.h edge and its closed cycle.
    assert!(compile_ok(&toolchain, &head), "guarded head compiles");
    let evaluation = evaluate_include_graphs(
        &base.database,
        &head.database,
        &scope_for(&head.database),
        &binding(),
    );
    assert_eq!(
        evaluation.status,
        CppIncludeStatus::Complete,
        "{evaluation:?}"
    );
    assert_eq!(evaluation.findings.len(), 1, "{evaluation:?}");
    let finding = &evaluation.findings[0].finding;
    assert_eq!(finding.rule_id, "DEP-001");
    assert_eq!(finding.path, "b.h");
    assert_eq!(finding.line, 3);
    assert_eq!(finding.cycle, vec!["b.h", "a.h", "b.h"]);

    let unchanged = evaluate_include_graphs(
        &head.database,
        &head.database,
        &scope_for(&head.database),
        &binding(),
    );
    assert_eq!(unchanged.status, CppIncludeStatus::Complete);
    assert!(unchanged.findings.is_empty(), "unchanged cycle stays clean");

    let acyclic = load_side(&toolchain, "guard-acyclic", &files(B_H_ACYCLIC), no_extra);
    assert!(compile_ok(&toolchain, &acyclic));
    let evaluation = evaluate_include_graphs(
        &base.database,
        &acyclic.database,
        &scope_for(&acyclic.database),
        &binding(),
    );
    assert_eq!(
        evaluation.status,
        CppIncludeStatus::Complete,
        "{evaluation:?}"
    );
    assert!(
        evaluation.findings.is_empty(),
        "new acyclic edge stays clean"
    );
}

#[test]
fn real_pragma_once_cycle_new_edge_fires() {
    let toolchain = real_toolchain();
    let no_extra: &[Vec<String>] = &[Vec::new()];
    let files = |b_h: &str| -> Vec<(String, String)> {
        [
            ("main.cpp", MAIN_INCLUDES_A),
            ("a.h", "#pragma once\n#include \"b.h\"\nint a_decl();\n"),
            ("b.h", b_h),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    };
    let base = load_side(
        &toolchain,
        "pragma-base",
        &files("#pragma once\nint b_decl();\n"),
        no_extra,
    );
    let head = load_side(
        &toolchain,
        "pragma-head",
        &files("#pragma once\n#include \"a.h\"\nint b_decl();\n"),
        no_extra,
    );
    assert!(compile_ok(&toolchain, &head), "pragma-once head compiles");
    let evaluation = evaluate_include_graphs(
        &base.database,
        &head.database,
        &scope_for(&head.database),
        &binding(),
    );
    assert_eq!(
        evaluation.status,
        CppIncludeStatus::Complete,
        "{evaluation:?}"
    );
    assert_eq!(evaluation.findings.len(), 1, "{evaluation:?}");
    let finding = &evaluation.findings[0].finding;
    assert_eq!(finding.path, "b.h");
    assert_eq!(finding.line, 2);
    assert_eq!(finding.cycle, vec!["b.h", "a.h", "b.h"]);
}

#[test]
fn real_mutually_exclusive_configs_and_search_paths_stay_separate() {
    let toolchain = real_toolchain();
    let main = "#ifdef USE_A\n#include \"x.h\"\n#else\n#include \"y.h\"\n#endif\nint main() { return 0; }\n";
    let files = |x_h: &str, y_h: &str| -> Vec<(String, String)> {
        [
            ("main.cpp", main),
            ("x.h", x_h),
            ("y.h", y_h),
            ("inc_a/shared.h", "#pragma once\nint shared_a();\n"),
            ("inc_b/shared.h", "#pragma once\nint shared_b();\n"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    };
    let x_base = "#pragma once\n#ifdef USE_A\n#include \"shared.h\"\n#endif\nint x_decl();\n";
    let y_base = "#pragma once\n#ifdef USE_B\n#include \"shared.h\"\n#endif\nint y_decl();\n";
    let x_head = "#pragma once\n#ifdef USE_A\n#include \"shared.h\"\n#include \"y.h\"\n#endif\nint x_decl();\n";
    let y_head = "#pragma once\n#ifdef USE_B\n#include \"shared.h\"\n#include \"x.h\"\n#endif\nint y_decl();\n";
    // Search paths are spelled relative to each context
    // directory (the build dir beside the source root), so the
    // same spelling resolves inside each snapshot.
    let extras: &[Vec<String>] = &[
        vec!["-DUSE_A".to_string(), "-I../src/inc_a".to_string()],
        vec!["-DUSE_B".to_string(), "-I../src/inc_b".to_string()],
    ];
    let base = load_side(&toolchain, "config-base", &files(x_base, y_base), extras);
    let head = load_side(&toolchain, "config-head", &files(x_head, y_head), extras);
    assert!(
        compile_ok(&toolchain, &head),
        "default-branch head compiles"
    );

    let scope = scope_for(&head.database);
    // The same spelling "shared.h" resolves to a different file
    // per configuration through its search path.
    let edges = extract_include_edges(&head.database, &scope).expect("head edges extract");
    let targets_a: Vec<&str> = edges
        .iter()
        .filter(|edge| edge.from == "x.h")
        .map(|edge| edge.to.as_str())
        .collect();
    assert!(targets_a.contains(&"inc_a/shared.h"), "edges: {edges:?}");
    let targets_b: Vec<&str> = edges
        .iter()
        .filter(|edge| edge.from == "y.h")
        .map(|edge| edge.to.as_str())
        .collect();
    assert!(targets_b.contains(&"inc_b/shared.h"), "edges: {edges:?}");

    // Per configuration: A walks x -> y, B walks y -> x. Merged
    // they would close a cycle; separate, neither does.
    let evaluation = evaluate_include_graphs(&base.database, &head.database, &scope, &binding());
    assert_eq!(
        evaluation.status,
        CppIncludeStatus::Complete,
        "{evaluation:?}"
    );
    assert!(evaluation.findings.is_empty(), "{evaluation:?}");
}

#[test]
fn real_extraction_failure_is_incomplete_not_clean() {
    let toolchain = real_toolchain();
    let no_extra: &[Vec<String>] = &[Vec::new()];
    let files =
        |main: &str| -> Vec<(String, String)> { vec![("main.cpp".to_string(), main.to_string())] };
    let base = load_side(
        &toolchain,
        "missing-base",
        &files("int main() { return 0; }\n"),
        no_extra,
    );
    let head = load_side(
        &toolchain,
        "missing-head",
        &files("#include \"nope.h\"\nint main() { return 0; }\n"),
        no_extra,
    );
    let evaluation = evaluate_include_graphs(
        &base.database,
        &head.database,
        &scope_for(&head.database),
        &binding(),
    );
    assert_eq!(
        evaluation.status,
        CppIncludeStatus::Incomplete,
        "{evaluation:?}"
    );
    assert!(evaluation.findings.is_empty());
    let reason = evaluation.reason.expect("reason recorded");
    assert!(reason.contains("head side"), "reason: {reason}");
}
