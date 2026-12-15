use super::*;
use crate::cpp_compile_db::{CppCompileDatabase, CppCompilerKind};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from("repo")
}

fn context(source: &str, config: &str) -> CompileContext {
    CompileContext {
        source_file: root().join(source),
        directory: root().join("build"),
        compiler: PathBuf::from("clang++"),
        compiler_kind: CppCompilerKind::Clangxx,
        arguments: Vec::new(),
        defines: Vec::new(),
        include_paths: Vec::new(),
        standard: None,
        config_signature: config.to_string(),
    }
}

fn unit(id: &str, directories: &[&str]) -> CppUnitDeclaration {
    CppUnitDeclaration {
        id: id.to_string(),
        directories: directories.iter().map(|dir| dir.to_string()).collect(),
    }
}

/// Units `a` and `b` both declare `include`; unit `c` declares
/// neither it nor their sources.
fn declaration() -> CppScopeDeclaration {
    CppScopeDeclaration {
        units: vec![
            unit("a", &["src/a", "include"]),
            unit("b", &["src/b", "include"]),
            unit("c", &["src/c"]),
        ],
    }
}

fn standard_contexts() -> Vec<CompileContext> {
    vec![
        context("src/a/a.cpp", "cfg1"),
        context("src/b/b.cpp", "cfg1"),
        context("src/c/c.cpp", "cfg1"),
    ]
}

fn done(unit: &str, config: &str) -> CppCompletedScope {
    CppCompletedScope {
        unit: unit.to_string(),
        config_signature: config.to_string(),
    }
}

fn resolve(
    declaration: &CppScopeDeclaration,
    contexts: &[CompileContext],
    changed: &[&str],
    configs: &[&str],
) -> CppScopeResolution {
    let changed: Vec<String> = changed.iter().map(|path| path.to_string()).collect();
    let configs: Vec<String> = configs.iter().map(|config| config.to_string()).collect();
    declaration.resolve_with_contexts(&root(), contexts, &changed, &configs)
}

#[test]
fn header_change_pulls_unchanged_tus_in_consuming_units_only() {
    let resolution = resolve(
        &declaration(),
        &standard_contexts(),
        &["include/shared.h"],
        &["cfg1"],
    );
    assert_eq!(
        resolution.status,
        CppScopeStatus::Completed,
        "{resolution:?}"
    );
    assert_eq!(resolution.affected_units, ["a", "b"]);
    assert_eq!(
        resolution.requested,
        ["unit:a", "unit:b", &config_token("cfg1")]
    );
    let sources: Vec<&str> = resolution
        .affected_tus
        .iter()
        .map(|tu| tu.source.as_str())
        .collect();
    assert_eq!(sources, ["src/a/a.cpp", "src/b/b.cpp"]);

    // Partial completion credits only the finished unit; the
    // unrelated unit earns nothing even when reported complete.
    assert_eq!(resolution.covered_tokens(&[done("a", "cfg1")]), ["unit:a"]);
    assert_eq!(
        resolution.covered_tokens(&[done("a", "cfg1"), done("b", "cfg1"), done("c", "cfg1")]),
        ["unit:a", "unit:b", &config_token("cfg1")]
    );
}

#[test]
fn requested_scope_ignores_extra_database_entries_and_configs() {
    let mut contexts = standard_contexts();
    contexts.push(context("src/a/a.cpp", "cfg2"));
    contexts.push(context("src/c/c.cpp", "cfg2"));
    let resolution = resolve(&declaration(), &contexts, &["src/a/a.cpp"], &["cfg1"]);
    assert_eq!(
        resolution.status,
        CppScopeStatus::Completed,
        "{resolution:?}"
    );
    assert_eq!(resolution.requested, ["unit:a", &config_token("cfg1")]);
    assert_eq!(resolution.affected_units, ["a"]);
    assert_eq!(resolution.affected_tus.len(), 1);
    assert_eq!(resolution.affected_tus[0].config_signature, "cfg1");
    // Completing the unrequested configuration credits nothing more.
    assert_eq!(
        resolution.covered_tokens(&[done("a", "cfg2")]),
        Vec::<String>::new()
    );
    assert_eq!(
        resolution.covered_tokens(&[done("a", "cfg1")]),
        ["unit:a", &config_token("cfg1")]
    );
}

#[test]
fn changed_tu_without_context_keeps_requested_and_is_incomplete() {
    let resolution = resolve(
        &declaration(),
        &standard_contexts(),
        &["src/a/new.cpp"],
        &["cfg1"],
    );
    assert_eq!(
        resolution.status,
        CppScopeStatus::Incomplete,
        "{resolution:?}"
    );
    assert_eq!(resolution.requested, ["unit:a", &config_token("cfg1")]);
    assert!(resolution.reason.as_ref().unwrap().contains("new.cpp"));
    assert!(resolution.affected_tus.is_empty());
    assert_eq!(
        resolution.covered_tokens(&[done("a", "cfg1")]),
        Vec::<String>::new()
    );
}

#[test]
fn changed_tu_present_only_in_unrequested_config_is_incomplete() {
    let contexts = vec![context("src/a/a.cpp", "cfg2")];
    let resolution = resolve(&declaration(), &contexts, &["src/a/a.cpp"], &["cfg1"]);
    assert_eq!(
        resolution.status,
        CppScopeStatus::Incomplete,
        "{resolution:?}"
    );
    assert_eq!(resolution.requested, ["unit:a", &config_token("cfg1")]);
    assert!(
        resolution
            .reason
            .as_ref()
            .unwrap()
            .contains("configuration")
    );
}

#[test]
fn consuming_unit_without_tu_under_requested_config_is_incomplete() {
    let contexts = vec![
        context("src/a/a.cpp", "cfg2"),
        context("src/b/b.cpp", "cfg1"),
    ];
    let resolution = resolve(&declaration(), &contexts, &["include/shared.h"], &["cfg1"]);
    assert_eq!(
        resolution.status,
        CppScopeStatus::Incomplete,
        "{resolution:?}"
    );
    assert_eq!(
        resolution.requested,
        ["unit:a", "unit:b", &config_token("cfg1")]
    );
    assert!(resolution.reason.as_ref().unwrap().contains("'a'"));
}

#[test]
fn ambiguous_ownership_widens_to_declared_project() {
    let declaration = CppScopeDeclaration {
        units: vec![
            unit("a", &["src"]),
            unit("b", &["src"]),
            unit("c", &["other"]),
        ],
    };
    let contexts = vec![context("src/x.cpp", "cfg1"), context("other/y.cpp", "cfg1")];
    let resolution = resolve(&declaration, &contexts, &["src/x.cpp"], &["cfg1"]);
    assert_eq!(
        resolution.status,
        CppScopeStatus::ProjectFallback,
        "{resolution:?}"
    );
    assert_eq!(resolution.affected_units, ["a", "b", "c"]);
    assert_eq!(
        resolution.requested,
        ["unit:a", "unit:b", "unit:c", &config_token("cfg1")]
    );
    assert!(resolution.reason.as_ref().unwrap().contains("ambiguous"));
    // The widened unit still blocks the configuration token until
    // it completes too.
    assert_eq!(
        resolution.covered_tokens(&[done("a", "cfg1"), done("b", "cfg1")]),
        ["unit:a", "unit:b"]
    );
}

#[test]
fn unowned_change_and_build_input_widen_to_declared_project() {
    let unowned = resolve(
        &declaration(),
        &standard_contexts(),
        &["docs/readme.md"],
        &["cfg1"],
    );
    assert_eq!(
        unowned.status,
        CppScopeStatus::ProjectFallback,
        "{unowned:?}"
    );
    assert_eq!(unowned.affected_units, ["a", "b", "c"]);

    let build_input = resolve(
        &declaration(),
        &standard_contexts(),
        &["src/a/CMakeLists.txt"],
        &["cfg1"],
    );
    assert_eq!(
        build_input.status,
        CppScopeStatus::ProjectFallback,
        "{build_input:?}"
    );
    assert!(build_input.reason.as_ref().unwrap().contains("build input"));
}

#[test]
fn invalid_declaration_and_missing_config_are_incomplete() {
    let duplicate = CppScopeDeclaration {
        units: vec![unit("a", &["src/a"]), unit("a", &["src/b"])],
    };
    let resolution = resolve(
        &duplicate,
        &standard_contexts(),
        &["src/a/a.cpp"],
        &["cfg1"],
    );
    assert_eq!(
        resolution.status,
        CppScopeStatus::Incomplete,
        "{resolution:?}"
    );
    assert_eq!(
        resolution.requested,
        ["path:src/a/a.cpp", &config_token("cfg1")]
    );

    let no_config = resolve(&declaration(), &standard_contexts(), &["src/a/a.cpp"], &[]);
    assert_eq!(
        no_config.status,
        CppScopeStatus::Incomplete,
        "{no_config:?}"
    );
    assert!(
        no_config
            .requested
            .iter()
            .all(|token| !token.starts_with("unit:"))
    );
}

#[test]
fn resolve_through_database_matches_context_resolution() {
    let database = CppCompileDatabase::from_contexts(
        standard_contexts(),
        root().join("build/compile_commands.json"),
        root().join("build"),
        root(),
    );
    let resolution = declaration().resolve(
        &database,
        &["include/shared.h".to_string()],
        &["cfg1".to_string()],
    );
    assert_eq!(
        resolution.status,
        CppScopeStatus::Completed,
        "{resolution:?}"
    );
    assert_eq!(resolution.affected_units, ["a", "b"]);
    assert_eq!(resolution.affected_tus.len(), 2);
}
