//! Static Python import graph for one declared import root.
//!
//! Regular `.py` blobs under the root are indexed by module name
//! (`pkg/mod.py` is `pkg.mod`, `pkg/__init__.py` is `pkg`) and parsed
//! with RustPython AST only; Python code is never executed. Only
//! indexed names count as modules: external imports produce no edge
//! and no symbol is guessed to be a module.
//!
//! `import a.b.c` resolves to the longest indexed prefix; `from a.b
//! import name` resolves to `a.b.name` when indexed, else to `a.b`
//! (except a name defined in the importing module itself). Relative
//! imports resolve against the importer's package; escaping the root
//! is unsupported. Layout is strict (regular `__init__.py` packages,
//! unique module names, regular UTF-8 parseable blobs): any violation
//! is an error, never a silently clean graph.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use rustpython_parser::text_size::TextRange;
use rustpython_parser::{Mode, ast, parse};

use crate::git::{GitError, read_blob_oid, repo_root, tree_entries_at_oid};

/// A 1-based source span as reported by the parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceSpan {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

/// One resolved internal import: module `from` imports module `to`
/// at `span` in the repository-relative source file `path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleEdge {
    pub from: String,
    pub to: String,
    pub path: String,
    pub span: SourceSpan,
}

/// Indexed modules and resolved internal edges for one tree. Edges are
/// sorted by `(from, to)`, deduplicated, keeping the earliest span.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportGraph {
    pub modules: BTreeMap<String, String>,
    pub edges: Vec<ModuleEdge>,
}

impl ImportGraph {
    /// Edges leaving `module`, in `(to)` order.
    pub fn edges_from(&self, module: &str) -> impl Iterator<Item = &ModuleEdge> {
        self.edges.iter().filter(move |edge| edge.from == module)
    }
}

/// One candidate source file for [`index_modules`]: repository-relative
/// path and exact blob bytes. Files outside the root are ignored.
#[derive(Debug, Clone, Copy)]
pub struct ModuleSource<'a> {
    pub path: &'a str,
    pub content: &'a [u8],
}

/// Errors preventing a graph; every variant is an explicit non-clean state.
#[derive(Debug)]
pub enum ImportGraphError {
    Git(GitError),
    InvalidImportRoot { root: String, reason: &'static str },
    NonRegularFile { path: String, mode: String },
    InvalidEncoding { path: String },
    Parse { path: String, message: String },
    UnsupportedLayout { path: String, reason: &'static str },
    UnresolvableRelativeImport { path: String, level: u32 },
}

impl fmt::Display for ImportGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git(err) => write!(f, "{err}"),
            Self::InvalidImportRoot { root, reason } => {
                write!(f, "invalid root '{root}': {reason}")
            }
            Self::NonRegularFile { path, mode } => {
                write!(f, "not a regular file: '{path}' (mode {mode})")
            }
            Self::InvalidEncoding { path } => write!(f, "'{path}' is not valid UTF-8"),
            Self::Parse { path, message } => write!(f, "parse error in {path}: {message}"),
            Self::UnsupportedLayout { path, reason } => {
                write!(f, "unsupported layout at '{path}': {reason}")
            }
            Self::UnresolvableRelativeImport { path, level } => {
                write!(
                    f,
                    "relative import level {level} in '{path}' escapes the root"
                )
            }
        }
    }
}
pub type Result<T, E = ImportGraphError> = std::result::Result<T, E>;

impl std::error::Error for ImportGraphError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Git(err) => Some(err),
            _ => None,
        }
    }
}

impl From<GitError> for ImportGraphError {
    fn from(err: GitError) -> Self {
        Self::Git(err)
    }
}

/// Normalize a declared import root to a repository-relative prefix
/// (`""` for the repository root itself).
fn normalize_import_root(root: &str) -> Result<String> {
    let reject = |reason: &'static str| ImportGraphError::InvalidImportRoot {
        root: root.to_string(),
        reason,
    };
    let root = root.trim_start_matches("./");
    if root.is_empty() || root == "." {
        return Ok(String::new());
    }
    let bytes = root.as_bytes();
    let absolute =
        root.starts_with('/') || root.starts_with('\\') || (bytes.len() >= 2 && bytes[1] == b':');
    if absolute {
        return Err(reject("absolute path"));
    }
    if root.contains('\\') {
        return Err(reject("backslash separator"));
    }
    let root = root.trim_end_matches('/');
    if root
        .split('/')
        .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return Err(reject("path is not normalized"));
    }
    Ok(root.to_string())
}

/// Path of `path` relative to the normalized root prefix, when it is
/// strictly below the root.
fn relative_under_root<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        Some(path)
    } else {
        path.strip_prefix(prefix)?.strip_prefix('/')
    }
}

/// Index `files` under `import_root` into an import graph. See the
/// module documentation for layout and resolution rules.
pub fn index_modules(import_root: &str, files: &[ModuleSource<'_>]) -> Result<ImportGraph> {
    let prefix = normalize_import_root(import_root)?;

    let mut candidates: Vec<(&str, &[u8])> = files
        .iter()
        .filter(|f| f.path.ends_with(".py") && relative_under_root(f.path, &prefix).is_some())
        .map(|f| (f.path, f.content))
        .collect();
    candidates.sort_by_key(|(path, _content)| *path);
    let indexed_paths: BTreeSet<&str> = candidates.iter().map(|(path, _)| *path).collect();

    let unsupported = |path: &str, reason: &'static str| ImportGraphError::UnsupportedLayout {
        path: path.to_string(),
        reason,
    };

    // Layout pass: module name per file, strict regular packages.
    let mut modules: BTreeMap<String, String> = BTreeMap::new();
    let mut packages: BTreeSet<String> = BTreeSet::new();
    let mut parsed_inputs: Vec<(String, String, &[u8])> = Vec::new();
    for &(path, content) in &candidates {
        let rel =
            relative_under_root(path, &prefix).expect("candidate was filtered to below the root");
        let components: Vec<&str> = rel.split('/').collect();
        let (dirs, file_name) = components.split_at(components.len() - 1);
        let file_name = file_name[0];
        let stem = file_name.strip_suffix(".py").unwrap_or(file_name);
        if stem.is_empty() {
            return Err(unsupported(path, "empty module name"));
        }
        for depth in 1..=dirs.len() {
            let init_rel = format!("{}/__init__.py", dirs[..depth].join("/"));
            let init_path = if prefix.is_empty() {
                init_rel
            } else {
                format!("{prefix}/{init_rel}")
            };
            if !indexed_paths.contains(init_path.as_str()) {
                return Err(unsupported(path, "package directory lacks __init__.py"));
            }
        }
        let mut module_components: Vec<&str> = dirs.to_vec();
        let is_package = stem == "__init__";
        if !is_package {
            module_components.push(stem);
        }
        if module_components.is_empty() {
            return Err(unsupported(path, "root __init__.py has no module name"));
        }
        if module_components.iter().any(|c| c.is_empty()) {
            return Err(unsupported(path, "empty module name component"));
        }
        let module = module_components.join(".");
        if modules.contains_key(&module) {
            return Err(unsupported(path, "duplicate module name"));
        }
        modules.insert(module.clone(), path.to_string());
        if is_package {
            packages.insert(module.clone());
        }
        parsed_inputs.push((module, path.to_string(), content));
    }
    parsed_inputs.sort_by(|a, b| a.0.cmp(&b.0));

    // Parse and resolve pass.
    let mut edge_map: BTreeMap<(String, String), ModuleEdge> = BTreeMap::new();
    for (module, path, content) in &parsed_inputs {
        let source = std::str::from_utf8(content)
            .map_err(|_| ImportGraphError::InvalidEncoding { path: path.clone() })?;
        let tree = parse(source, Mode::Module, path)
            .map_err(|err| parse_error(path, format!("{err:?}")))?;
        let ast::Mod::Module(module_node) = tree else {
            return Err(parse_error(
                path,
                "parser did not produce a module".to_string(),
            ));
        };
        let mut raw_imports = Vec::new();
        let starts = line_start_offsets(source);
        collect_imports_inner(&module_node.body, source, &starts, &mut raw_imports);
        for raw in &raw_imports {
            resolve_raw_import(raw, module, path, &modules, &packages, &mut edge_map)?;
        }
    }

    Ok(ImportGraph {
        modules,
        edges: edge_map.into_values().collect(),
    })
}

/// Build the import graph of the tree at the explicit resolved commit
/// `commit_oid` in the repository containing `dir`, indexing regular
/// `.py` blobs under `import_root`. The worktree never contributes.
pub fn build_graph_at_oid(dir: &Path, commit_oid: &str, import_root: &str) -> Result<ImportGraph> {
    let prefix = normalize_import_root(import_root)?;
    let root = repo_root(dir)?;
    let entries = tree_entries_at_oid(&root, commit_oid)?;

    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
    for (path, (mode, blob_oid)) in &entries {
        if !path.ends_with(".py") || relative_under_root(path, &prefix).is_none() {
            continue;
        }
        if mode != "100644" && mode != "100755" {
            return Err(ImportGraphError::NonRegularFile {
                path: path.clone(),
                mode: mode.clone(),
            });
        }
        let content = read_blob_oid(&root, blob_oid)?;
        owned.push((path.clone(), content));
    }
    let sources: Vec<ModuleSource<'_>> = owned
        .iter()
        .map(|(path, content)| ModuleSource { path, content })
        .collect();
    index_modules(import_root, &sources)
}

enum RawImport {
    Import {
        names: Vec<(String, SourceSpan)>,
    },
    From {
        module: Option<String>,
        level: u32,
        names: Vec<(String, SourceSpan)>,
    },
}

fn parse_error(path: &str, message: String) -> ImportGraphError {
    ImportGraphError::Parse {
        path: path.to_string(),
        message,
    }
}
fn line_start_offsets(source: &str) -> Vec<usize> {
    let newlines = source
        .char_indices()
        .filter(|(_, c)| *c == '\n')
        .map(|(i, c)| i + c.len_utf8());
    std::iter::once(0).chain(newlines).collect()
}

fn span_of(range: &TextRange, source: &str, starts: &[usize]) -> SourceSpan {
    let at = |offset: usize| {
        let offset = offset.min(source.len());
        let line_index = match starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index - 1,
        };
        let column = source[starts[line_index]..offset].chars().count();
        ((line_index + 1) as u32, (column + 1) as u32)
    };
    let (start_line, start_column) = at(range.start().to_usize());
    let (end_line, end_column) = at(range.end().to_usize());
    SourceSpan {
        start_line,
        start_column,
        end_line,
        end_column,
    }
}

fn collect_imports_inner(
    stmts: &[ast::Stmt],
    source: &str,
    starts: &[usize],
    out: &mut Vec<RawImport>,
) {
    for stmt in stmts {
        match stmt {
            ast::Stmt::Import(node) => out.push(RawImport::Import {
                names: alias_names(&node.names, source, starts),
            }),
            ast::Stmt::ImportFrom(node) => out.push(RawImport::From {
                module: node.module.as_ref().map(|m| m.as_str().to_string()),
                level: node.level.map_or(0, |level| level.to_u32()),
                names: alias_names(&node.names, source, starts),
            }),
            ast::Stmt::FunctionDef(node) => collect_imports_inner(&node.body, source, starts, out),
            ast::Stmt::AsyncFunctionDef(node) => {
                collect_imports_inner(&node.body, source, starts, out)
            }
            ast::Stmt::ClassDef(node) => collect_imports_inner(&node.body, source, starts, out),
            ast::Stmt::For(node) => collect_two(&node.body, &node.orelse, source, starts, out),
            ast::Stmt::AsyncFor(node) => collect_two(&node.body, &node.orelse, source, starts, out),
            ast::Stmt::While(node) => collect_two(&node.body, &node.orelse, source, starts, out),
            ast::Stmt::If(node) => collect_two(&node.body, &node.orelse, source, starts, out),
            ast::Stmt::With(node) => collect_imports_inner(&node.body, source, starts, out),
            ast::Stmt::AsyncWith(node) => collect_imports_inner(&node.body, source, starts, out),
            ast::Stmt::Try(node) => {
                collect_imports_inner(&node.body, source, starts, out);
                for handler in &node.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    collect_imports_inner(&handler.body, source, starts, out);
                }
                collect_imports_inner(&node.orelse, source, starts, out);
                collect_imports_inner(&node.finalbody, source, starts, out);
            }
            ast::Stmt::TryStar(node) => {
                collect_imports_inner(&node.body, source, starts, out);
                for handler in &node.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    collect_imports_inner(&handler.body, source, starts, out);
                }
                collect_imports_inner(&node.orelse, source, starts, out);
                collect_imports_inner(&node.finalbody, source, starts, out);
            }
            ast::Stmt::Match(node) => {
                for case in &node.cases {
                    collect_imports_inner(&case.body, source, starts, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_two(
    body: &[ast::Stmt],
    orelse: &[ast::Stmt],
    source: &str,
    starts: &[usize],
    out: &mut Vec<RawImport>,
) {
    collect_imports_inner(body, source, starts, out);
    collect_imports_inner(orelse, source, starts, out);
}

fn alias_names(names: &[ast::Alias], source: &str, starts: &[usize]) -> Vec<(String, SourceSpan)> {
    names
        .iter()
        .map(|a| {
            (
                a.name.as_str().to_string(),
                span_of(&a.range, source, starts),
            )
        })
        .collect()
}

fn record_edge(
    edges: &mut BTreeMap<(String, String), ModuleEdge>,
    from: &str,
    to: String,
    path: &str,
    span: SourceSpan,
) {
    let key = (from.to_string(), to);
    if edges.get(&key).is_some_and(|e| e.span <= span) {
        return;
    }
    edges.insert(
        key.clone(),
        ModuleEdge {
            from: key.0,
            to: key.1,
            path: path.to_string(),
            span,
        },
    );
}

fn longest_indexed_prefix(modules: &BTreeMap<String, String>, dotted: &str) -> Option<String> {
    let components: Vec<&str> = dotted.split('.').collect();
    (1..=components.len())
        .rev()
        .map(|end| components[..end].join("."))
        .find(|c| modules.contains_key(c))
}

fn resolve_raw_import(
    raw: &RawImport,
    from_module: &str,
    path: &str,
    modules: &BTreeMap<String, String>,
    packages: &BTreeSet<String>,
    edges: &mut BTreeMap<(String, String), ModuleEdge>,
) -> Result<()> {
    match raw {
        RawImport::Import { names } => {
            for (name, span) in names {
                if let Some(to) = longest_indexed_prefix(modules, name) {
                    record_edge(edges, from_module, to, path, *span);
                }
            }
        }
        RawImport::From {
            module,
            level,
            names,
        } => {
            let base = resolve_from_base(module.as_deref(), *level, from_module, packages)
                .map_err(|level| ImportGraphError::UnresolvableRelativeImport {
                    path: path.to_string(),
                    level,
                })?;
            for (name, span) in names {
                if let Some(to) = resolve_from_name(name, &base, from_module, modules) {
                    record_edge(edges, from_module, to, path, *span);
                }
            }
        }
    }
    Ok(())
}

fn resolve_from_name(
    name: &str,
    base: &str,
    from_module: &str,
    modules: &BTreeMap<String, String>,
) -> Option<String> {
    let base_ok = !base.is_empty() && base != from_module && modules.contains_key(base);
    if name == "*" {
        return base_ok.then(|| base.to_string());
    }
    let submodule = if base.is_empty() {
        name.to_string()
    } else {
        format!("{base}.{name}")
    };
    if modules.contains_key(&submodule) {
        Some(submodule)
    } else {
        base_ok.then(|| base.to_string())
    }
}

/// Dotted base module of a `from ... import ...` statement: the
/// written module for absolute imports, or the package-relative
/// resolution. `Err(level)` when a relative import escapes the root.
fn resolve_from_base(
    module: Option<&str>,
    level: u32,
    from_module: &str,
    packages: &BTreeSet<String>,
) -> std::result::Result<String, u32> {
    if level == 0 {
        return Ok(module.unwrap_or_default().to_string());
    }
    let own_components: Vec<&str> = from_module.split('.').collect();
    let package_components: &[&str] = if packages.contains(from_module) {
        &own_components
    } else {
        &own_components[..own_components.len().saturating_sub(1)]
    };
    let drop = (level - 1) as usize;
    if drop > package_components.len() {
        return Err(level);
    }
    let mut base: Vec<&str> = package_components[..package_components.len() - drop].to_vec();
    if let Some(module) = module {
        base.extend(module.split('.'));
    }
    Ok(base.join("."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet as PairSet;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn sources<'a>(files: &[(&'a str, &'a str)]) -> Vec<ModuleSource<'a>> {
        files
            .iter()
            .map(|&(p, c)| ModuleSource {
                path: p,
                content: c.as_bytes(),
            })
            .collect()
    }

    fn assert_pairs(graph: &ImportGraph, expected: &[(&str, &str)]) {
        let actual: PairSet<_> = graph
            .edges
            .iter()
            .map(|e| (e.from.clone(), e.to.clone()))
            .collect();
        let expected: PairSet<_> = expected
            .iter()
            .map(|&(a, b)| (a.to_string(), b.to_string()))
            .collect();
        assert_eq!(actual, expected);
    }

    fn module_names(graph: &ImportGraph) -> Vec<&str> {
        graph.modules.keys().map(String::as_str).collect()
    }

    fn index_err(files: &[ModuleSource<'_>]) -> ImportGraphError {
        index_modules("src", files).expect_err("must fail")
    }

    macro_rules! assert_err {
        ($err:expr, $($pat:tt)+) => {
            assert!(matches!($err, $($pat)+), "{:?}", $err)
        };
    }

    #[test]
    fn layout_resolves_import_alias_multi_and_relative_edges() {
        let files = sources(&[
            ("src/a.py", "import b\nimport a\n"),
            ("src/b.py", "import a\n"),
            (
                "src/c.py",
                "import b as bee, a\nfrom b import X, Y as Z\nfrom os import path\nimport pkg.sub as submod\nfrom b import *\n",
            ),
            ("src/pkg/__init__.py", "from . import sub\n"),
            ("src/pkg/sub.py", "VALUE = 1\n"),
            (
                "src/pkg/mod.py",
                "from . import sibling\nfrom ..a import thing as t\n",
            ),
            ("src/pkg/sibling.py", "VALUE = 2\n"),
        ]);
        let graph = index_modules("src", &files).expect("valid layout indexes");
        assert_eq!(
            module_names(&graph),
            ["a", "b", "c", "pkg", "pkg.mod", "pkg.sibling", "pkg.sub"]
        );
        assert_eq!(graph.modules["pkg"], "src/pkg/__init__.py");
        assert_pairs(
            &graph,
            &[
                ("a", "b"),
                ("b", "a"),
                ("c", "a"),
                ("c", "b"),
                ("a", "a"),
                ("c", "pkg.sub"),
                ("pkg", "pkg.sub"),
                ("pkg.mod", "a"),
                ("pkg.mod", "pkg.sibling"),
            ],
        );
        assert_eq!(graph.edges_from("c").count(), 3);
        let ab = graph.edges_from("a").find(|e| e.to == "b").expect("a edge");
        assert_eq!((ab.path.as_str(), ab.span.start_line), ("src/a.py", 1));
        let rel = graph
            .edges_from("pkg.mod")
            .find(|e| e.to == "pkg.sibling")
            .expect("relative edge");
        assert_eq!(rel.span.start_line, 1);
    }

    #[test]
    fn nested_imports_are_collected_with_earliest_span() {
        let files = sources(&[
            ("src/a.py", "VALUE = 1\n"),
            ("src/b.py", "VALUE = 2\n"),
            (
                "src/m.py",
                "def f():\n    import a\n\ntry:\n    import b\nexcept ImportError:\n    pass\n\nif True:\n    import a as again\n",
            ),
        ]);
        let graph = index_modules("src", &files).expect("nested imports index");
        assert_pairs(&graph, &[("m", "a"), ("m", "b")]);
        let ma = graph.edges_from("m").find(|e| e.to == "a").expect("m->a");
        assert_eq!(ma.span.start_line, 2);
    }

    #[test]
    fn external_missing_and_ignored_files_produce_no_edges() {
        let files = sources(&[(
            "src/a.py",
            "import os\nimport missing.module\nfrom nowhere import thing\n",
        )]);
        let graph = index_modules("src", &files).expect("externals index");
        assert!(graph.edges.is_empty());
        assert_eq!(graph.modules.len(), 1);
        let files = sources(&[
            ("src/a.py", "VALUE = 1\n"),
            ("other/broken.py", "def broken(:\n"),
            ("src/readme.txt", "def broken(:\n"),
        ]);
        let graph = index_modules("src", &files).expect("ignored files do not parse");
        assert_eq!(module_names(&graph), ["a"]);
        let files = sources(&[("a.py", "import b\n"), ("b.py", "VALUE = 1\n")]);
        let graph = index_modules("", &files).expect("root layout indexes");
        assert_pairs(&graph, &[("a", "b")]);
    }

    #[test]
    fn unsupported_layouts_and_bad_root_are_errors() {
        let err = index_err(&sources(&[("src/pkg/mod.py", "VALUE = 1\n")]));
        assert_err!(err, ImportGraphError::UnsupportedLayout { ref path, .. } if path == "src/pkg/mod.py");
        let err = index_err(&sources(&[
            ("src/a.py", "VALUE = 1\n"),
            ("src/a/__init__.py", "VALUE = 2\n"),
        ]));
        assert_err!(err, ImportGraphError::UnsupportedLayout { .. });
        let files = sources(&[("src/a.py", "VALUE = 1\n")]);
        let err = index_modules("../outside", &files).expect_err("bad root must fail");
        assert_err!(err, ImportGraphError::InvalidImportRoot { .. });
    }

    #[test]
    fn invalid_ast_encoding_and_relative_escape_are_errors() {
        let err = index_err(&sources(&[("src/a.py", "def broken(:\n")]));
        assert_err!(err, ImportGraphError::Parse { ref path, .. } if path == "src/a.py");
        let files = vec![ModuleSource {
            path: "src/a.py",
            content: &[0xff, 0xfe, b'\n'],
        }];
        let err = index_err(&files);
        assert_err!(err, ImportGraphError::InvalidEncoding { ref path } if path == "src/a.py");
        let files = sources(&[
            ("src/pkg/__init__.py", ""),
            ("src/pkg/mod.py", "from ... import thing\n"),
            ("src/a.py", "VALUE = 1\n"),
        ]);
        let err = index_err(&files);
        assert_err!(err, ImportGraphError::UnresolvableRelativeImport { ref path, level: 3 } if path == "src/pkg/mod.py");
    }

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let root = std::env::temp_dir().join(format!(
                "aw-swe-py-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test repo dir");
            let repo = TestRepo { root };
            let init_args: &[&str] = &["init", "-q", "--initial-branch=main", "."];
            repo.git(init_args);
            for args in [
                ["config", "user.email", "test@example.com"],
                ["config", "user.name", "Test"],
                ["config", "commit.gpgsign", "false"],
                ["config", "core.autocrlf", "false"],
            ] {
                repo.git(&args);
            }
            repo
        }

        fn git(&self, args: &[&str]) -> Vec<u8> {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            let output = cmd
                .env("GIT_TERMINAL_PROMPT", "0")
                .args(args)
                .output()
                .expect("run git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        }

        fn write(&self, relative: &str, content: &str) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(dest, content).expect("write test file");
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.head_oid()
        }

        fn head_oid(&self) -> String {
            String::from_utf8_lossy(&self.git(&["rev-parse", "HEAD"]))
                .trim()
                .to_string()
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn git_tree_graph_reads_committed_blobs_only() {
        let repo = TestRepo::new();
        repo.write("src/a.py", "import b\n");
        repo.write("src/b.py", "import a\n");
        repo.write("src/pkg/__init__.py", "");
        repo.write("src/pkg/mod.py", "from ..a import thing\n");
        repo.write("outside.py", "import a\n");
        let head = repo.commit("base");
        repo.write("src/a.py", "VALUE = 'dirty'\n"); // worktree-only change
        let graph = build_graph_at_oid(&repo.root, &head, "src").expect("git graph builds");
        assert_eq!(module_names(&graph), ["a", "b", "pkg", "pkg.mod"]);
        assert_pairs(&graph, &[("a", "b"), ("b", "a"), ("pkg.mod", "a")]);
    }

    #[test]
    fn git_tree_symlink_python_file_is_non_regular() {
        let repo = TestRepo::new();
        repo.write("src/a.py", "VALUE = 1\n");
        repo.commit("base");
        repo.write("blob-source.txt", "a.py\n");
        let blob = repo.git(&["hash-object", "-w", "blob-source.txt"]);
        let oid = String::from_utf8_lossy(&blob).trim().to_string();
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{oid},src/link.py"),
        ]);
        repo.git(&["commit", "-q", "-m", "add symlink"]);
        let head = repo.head_oid();
        let err = build_graph_at_oid(&repo.root, &head, "src").expect_err("symlink");
        assert_err!(err, ImportGraphError::NonRegularFile { ref path, ref mode } if path == "src/link.py" && mode == "120000");
    }
}
