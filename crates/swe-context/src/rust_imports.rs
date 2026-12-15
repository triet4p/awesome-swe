//! Static Rust module import graph for declared graph roots.
//!
//! Each declared graph root (the trusted `[rust_floor]` topology,
//! never inferred from files in a diff) is one crate-like module
//! tree: the root's `lib.rs`/`main.rs`/`mod.rs` is the root
//! module, `foo.rs`/`foo/mod.rs` below it is `foo`, and so on.
//! Module identity is the root path joined with the in-tree path
//! (`crates::example::src::foo`), identical on both sides of a
//! diff. Only indexed modules count: external imports produce
//! no edge, no item is guessed to be a module, and Cargo's
//! package graph is never consulted here.
//!
//! Supported profile (anything else is an explicit gap, never a
//! silently clean graph): file modules declared with plain
//! `mod name;` by their parent file, and `use` paths anchored
//! at `crate::`, `self::`, or an in-tree `super::` chain,
//! including grouped and renamed imports; a `use` resolves to
//! the longest indexed module prefix of its target. Glob
//! imports, inline modules, `#[path]` modules, and `cfg`-gated
//! items are outside the profile. Layout is strict (regular
//! UTF-8 parseable blobs, one root file and one file per module
//! per root, every non-root module declared by its parent).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use syn::visit::Visit;
use syn::{File, ItemMod, ItemUse, UseTree};

use crate::git::{GitError, read_blob_oid, repo_root, tree_entries_at_oid};

/// One resolved internal import: module `from` imports module
/// `to` at the given 1-based span in the repository-relative
/// source file `path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleEdge {
    pub from: String,
    pub to: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

/// Indexed modules and resolved internal edges for one tree.
/// Edges are sorted by `(from, to)`, deduplicated, keeping the
/// earliest span.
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

/// One candidate source file for [`index_modules`]: repository-
/// relative path and exact blob bytes. Files outside every
/// declared root are ignored.
#[derive(Debug, Clone, Copy)]
pub struct ModuleSource<'a> {
    pub path: &'a str,
    pub content: &'a [u8],
}

/// Errors preventing a graph; every variant is an explicit
/// non-clean state rather than an empty graph.
#[derive(Debug)]
pub enum ImportGraphError {
    Git(GitError),
    InvalidGraphRoot { root: String, reason: &'static str },
    NonRegularFile { path: String, mode: String },
    InvalidEncoding { path: String },
    Parse { path: String, message: String },
    UnsupportedLayout { path: String, reason: &'static str },
    UnsupportedProfile { path: String, reason: &'static str },
}

impl fmt::Display for ImportGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git(err) => write!(f, "{err}"),
            Self::InvalidGraphRoot { root, reason } => {
                write!(f, "invalid graph root '{root}': {reason}")
            }
            Self::NonRegularFile { path, mode } => {
                write!(f, "not a regular file: '{path}' (mode {mode})")
            }
            Self::InvalidEncoding { path } => write!(f, "'{path}' is not valid UTF-8"),
            Self::Parse { path, message } => write!(f, "parse error in {path}: {message}"),
            Self::UnsupportedLayout { path, reason } => {
                write!(f, "unsupported layout at '{path}': {reason}")
            }
            Self::UnsupportedProfile { path, reason } => {
                write!(f, "unsupported import profile at '{path}': {reason}")
            }
        }
    }
}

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

pub type Result<T, E = ImportGraphError> = std::result::Result<T, E>;

/// Normalize one declared graph root to a repository-relative
/// directory prefix (never empty: a root names a directory).
fn normalize_graph_root(root: &str) -> Result<String> {
    let reject = |reason: &'static str| ImportGraphError::InvalidGraphRoot {
        root: root.to_string(),
        reason,
    };
    let root = root.trim_start_matches("./");
    if root.is_empty() || root == "." {
        return Err(reject("empty root"));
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
    if root.contains(['*', '?', '[']) {
        return Err(reject("glob root"));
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

/// Path of `path` relative to `prefix`, when strictly below it.
fn relative_under<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    path.strip_prefix(prefix)?.strip_prefix('/')
}

/// Module segments of one candidate file relative to its root:
/// `foo.rs` is `foo`, `foo/mod.rs` is `foo`, and the root file
/// (`lib.rs`, `main.rs`, or `mod.rs` at the root) has no
/// in-tree segments.
fn module_segments(relative: &str) -> Option<Vec<String>> {
    let stem = relative.strip_suffix(".rs")?;
    let mut segments: Vec<String> = stem.split('/').map(str::to_string).collect();
    if segments.iter().any(|c| c.is_empty()) {
        return None;
    }
    match segments.last().map(String::as_str) {
        Some("mod") => {
            segments.pop();
        }
        Some("lib") | Some("main") if segments.len() == 1 => {
            segments.pop();
        }
        _ => {}
    }
    Some(segments)
}

/// One parsed file: its module identity and declarations.
struct ParsedFile {
    root: String,
    module: String,
    segments: Vec<String>,
    path: String,
    declarations: BTreeSet<String>,
    uses: Vec<RawUse>,
}

/// One `use` leaf before resolution: path segments with the
/// span of each segment's identifier.
struct RawUse {
    segments: Vec<(String, proc_macro2::Span)>,
}

/// Visitor collecting `mod name;` declarations and `use` leaves
/// from one file, stopping at the first out-of-profile item.
struct Collector {
    path: String,
    declarations: BTreeSet<String>,
    uses: Vec<RawUse>,
    error: Option<ImportGraphError>,
}

impl Collector {
    fn unsupported(&mut self, reason: &'static str) {
        if self.error.is_none() {
            self.error = Some(ImportGraphError::UnsupportedProfile {
                path: self.path.clone(),
                reason,
            });
        }
    }

    fn collect_use_tree(&mut self, tree: &UseTree, prefix: &mut Vec<(String, proc_macro2::Span)>) {
        if self.error.is_some() {
            return;
        }
        match tree {
            UseTree::Path(path) => {
                prefix.push((path.ident.to_string(), path.ident.span()));
                self.collect_use_tree(&path.tree, prefix);
                prefix.pop();
            }
            UseTree::Name(name) => {
                let mut segments = prefix.clone();
                segments.push((name.ident.to_string(), name.ident.span()));
                self.uses.push(RawUse { segments });
            }
            UseTree::Rename(rename) => {
                let mut segments = prefix.clone();
                segments.push((rename.ident.to_string(), rename.ident.span()));
                self.uses.push(RawUse { segments });
            }
            UseTree::Group(group) => {
                for item in &group.items {
                    self.collect_use_tree(item, prefix);
                }
            }
            UseTree::Glob(_) => self.unsupported("glob import"),
        }
    }
}

fn has_cfg_attr(attrs: &[syn::Attribute]) -> bool {
    attrs
        .iter()
        .any(|attr| attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr"))
}

impl<'ast> Visit<'ast> for Collector {
    fn visit_item_use(&mut self, node: &'ast ItemUse) {
        if has_cfg_attr(&node.attrs) {
            self.unsupported("cfg-gated import");
            return;
        }
        let mut prefix = Vec::new();
        self.collect_use_tree(&node.tree, &mut prefix);
    }

    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if node.content.is_some() {
            self.unsupported("inline module");
            return;
        }
        if has_cfg_attr(&node.attrs) {
            self.unsupported("cfg-gated module");
            return;
        }
        if node.attrs.iter().any(|attr| attr.path().is_ident("path")) {
            self.unsupported("path-attribute module");
            return;
        }
        self.declarations.insert(node.ident.to_string());
    }
}

/// Index `files` under the declared `graph_roots` into an import
/// graph. See the module documentation for the supported
/// profile and resolution rules.
pub fn index_modules(graph_roots: &[&str], files: &[ModuleSource<'_>]) -> Result<ImportGraph> {
    if graph_roots.is_empty() {
        return Err(ImportGraphError::InvalidGraphRoot {
            root: String::new(),
            reason: "no graph roots declared",
        });
    }
    let mut roots: Vec<String> = Vec::new();
    for root in graph_roots {
        let normalized = normalize_graph_root(root)?;
        if roots.contains(&normalized) {
            return Err(ImportGraphError::InvalidGraphRoot {
                root: normalized,
                reason: "duplicate graph root",
            });
        }
        roots.push(normalized);
    }

    let unsupported_layout =
        |path: &str, reason: &'static str| ImportGraphError::UnsupportedLayout {
            path: path.to_string(),
            reason,
        };

    let mut modules: BTreeMap<String, String> = BTreeMap::new();
    let mut parsed_inputs: Vec<(String, String, Vec<String>, &[u8])> = Vec::new();
    let mut root_files: BTreeSet<String> = BTreeSet::new();
    let mut files_per_root: BTreeMap<String, usize> = BTreeMap::new();
    let mut candidates: Vec<&ModuleSource<'_>> = files
        .iter()
        .filter(|f| {
            f.path.ends_with(".rs")
                && roots
                    .iter()
                    .any(|root| relative_under(f.path, root).is_some())
        })
        .collect();
    candidates.sort_by_key(|f| f.path);
    for source in candidates {
        let root = roots
            .iter()
            .find(|root| relative_under(source.path, root).is_some())
            .expect("candidate was filtered to a root");
        let relative = relative_under(source.path, root).expect("candidate below root");
        let Some(segments) = module_segments(relative) else {
            return Err(unsupported_layout(source.path, "empty module name"));
        };
        let mut full: Vec<String> = root.split('/').map(str::to_string).collect();
        full.extend(segments.iter().cloned());
        let module = full.join("::");
        if modules.contains_key(&module) {
            return Err(unsupported_layout(source.path, "duplicate module name"));
        }
        modules.insert(module.clone(), source.path.to_string());
        *files_per_root.entry(root.clone()).or_default() += 1;
        if segments.is_empty() && !root_files.insert(root.clone()) {
            return Err(unsupported_layout(
                source.path,
                "multiple root files for one graph root",
            ));
        }
        parsed_inputs.push((
            root.clone(),
            source.path.to_string(),
            segments,
            source.content,
        ));
    }
    for root in &roots {
        if files_per_root.get(root).copied().unwrap_or(0) == 0 {
            return Err(ImportGraphError::InvalidGraphRoot {
                root: root.clone(),
                reason: "graph root has no Rust files",
            });
        }
        if !root_files.contains(root) {
            return Err(ImportGraphError::UnsupportedLayout {
                path: root.clone(),
                reason: "graph root has no root file (lib.rs, main.rs, or mod.rs)",
            });
        }
    }

    let mut parsed_files: Vec<ParsedFile> = Vec::new();
    for (root, path, segments, content) in &parsed_inputs {
        let source = std::str::from_utf8(content)
            .map_err(|_| ImportGraphError::InvalidEncoding { path: path.clone() })?;
        let file: File = syn::parse_file(source).map_err(|err| ImportGraphError::Parse {
            path: path.clone(),
            message: err.to_string(),
        })?;
        let mut collector = Collector {
            path: path.clone(),
            declarations: BTreeSet::new(),
            uses: Vec::new(),
            error: None,
        };
        collector.visit_file(&file);
        if let Some(err) = collector.error {
            return Err(err);
        }
        let mut full: Vec<String> = root.split('/').map(str::to_string).collect();
        full.extend(segments.iter().cloned());
        parsed_files.push(ParsedFile {
            root: root.clone(),
            module: full.join("::"),
            segments: segments.clone(),
            path: path.clone(),
            declarations: collector.declarations,
            uses: collector.uses,
        });
    }

    let module_by_segments: BTreeMap<(String, Vec<String>), String> = parsed_files
        .iter()
        .map(|f| ((f.root.clone(), f.segments.clone()), f.module.clone()))
        .collect();
    for file in &parsed_files {
        for name in &file.declarations {
            let mut child = file.segments.clone();
            child.push(name.clone());
            if !module_by_segments.contains_key(&(file.root.clone(), child)) {
                return Err(unsupported_layout(
                    &file.path,
                    "module declaration has no indexed file",
                ));
            }
        }
        if !file.segments.is_empty() {
            let (parent, _last) = file.segments.split_at(file.segments.len() - 1);
            let Some(parent_module) = module_by_segments.get(&(file.root.clone(), parent.to_vec()))
            else {
                return Err(unsupported_layout(
                    &file.path,
                    "module parent file is missing",
                ));
            };
            let parent_file = parsed_files
                .iter()
                .find(|f| &f.module == parent_module)
                .expect("parent module was indexed");
            if !parent_file
                .declarations
                .contains(&file.segments[file.segments.len() - 1])
            {
                return Err(unsupported_layout(
                    &file.path,
                    "module is not declared by its parent file",
                ));
            }
        }
    }

    let mut edge_map: BTreeMap<(String, String), ModuleEdge> = BTreeMap::new();
    for file in &parsed_files {
        let root_segments: Vec<String> = file.root.split('/').map(str::to_string).collect();
        for raw in &file.uses {
            let Some((target, span)) = resolve_use(raw, file, &root_segments, &modules)? else {
                continue;
            };
            if target == file.module {
                continue;
            }
            let edge = ModuleEdge {
                from: file.module.clone(),
                to: target,
                path: file.path.clone(),
                line: span.0,
                column: span.1,
                end_line: span.2,
                end_column: span.3,
            };
            let key = (edge.from.clone(), edge.to.clone());
            match edge_map.get(&key) {
                Some(existing) if (existing.line, existing.column) <= (edge.line, edge.column) => {}
                _ => {
                    edge_map.insert(key, edge);
                }
            }
        }
    }

    Ok(ImportGraph {
        modules,
        edges: edge_map.into_values().collect(),
    })
}

/// 1-based `(line, column, end_line, end_column)` span of a resolved import.
type Span = (u32, u32, u32, u32);

/// Resolve one `use` leaf: `Ok(None)` for an external import, an
/// error when a `super::` chain escapes the graph root.
fn resolve_use(
    raw: &RawUse,
    file: &ParsedFile,
    root_segments: &[String],
    modules: &BTreeMap<String, String>,
) -> Result<Option<(String, Span)>> {
    let segments: Vec<String> = raw.segments.iter().map(|(name, _)| name.clone()).collect();
    let mut absolute: Vec<String> = match segments.first().map(String::as_str) {
        Some("crate") => {
            let mut abs = root_segments.to_vec();
            abs.extend(segments[1..].iter().cloned());
            abs
        }
        Some("self") => {
            let mut abs = root_segments.to_vec();
            abs.extend(file.segments.iter().cloned());
            abs.extend(segments[1..].iter().cloned());
            abs
        }
        Some("super") => {
            let supers = segments
                .iter()
                .take_while(|s| s.as_str() == "super")
                .count();
            if supers > file.segments.len() {
                return Err(ImportGraphError::UnsupportedProfile {
                    path: file.path.clone(),
                    reason: "super import escapes the graph root",
                });
            }
            let mut abs = root_segments.to_vec();
            abs.extend(
                file.segments[..file.segments.len() - supers]
                    .iter()
                    .cloned(),
            );
            abs.extend(segments[supers..].iter().cloned());
            abs
        }
        _ => return Ok(None),
    };
    if absolute.last().map(String::as_str) == Some("self") {
        absolute.pop();
    }
    let (_, first_span) = &raw.segments[0];
    let (_, last_span) = raw.segments.last().expect("use leaf has a segment");
    let span = (
        first_span.start().line as u32,
        first_span.start().column as u32 + 1,
        last_span.end().line as u32,
        last_span.end().column as u32 + 1,
    );
    while !absolute.is_empty() {
        let candidate = absolute.join("::");
        if modules.contains_key(&candidate) {
            return Ok(Some((candidate, span)));
        }
        absolute.pop();
    }
    Ok(None)
}

/// Build the import graph of the tree at the explicit resolved
/// commit `commit_oid` in the repository containing `dir`,
/// indexing regular `.rs` blobs under the declared
/// `graph_roots`. The worktree never contributes.
pub fn build_graph_at_oid(
    dir: &Path,
    commit_oid: &str,
    graph_roots: &[&str],
) -> Result<ImportGraph> {
    let mut roots: Vec<String> = Vec::new();
    for root in graph_roots {
        roots.push(normalize_graph_root(root)?);
    }
    let root = repo_root(dir)?;
    let entries = tree_entries_at_oid(&root, commit_oid)?;

    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
    for (path, (mode, blob_oid)) in &entries {
        if !path.ends_with(".rs") || !roots.iter().any(|r| relative_under(path, r).is_some()) {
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
    index_modules(graph_roots, &sources)
}

#[cfg(test)]
mod tests {
    use super::{ImportGraphError, ModuleSource, index_modules};

    const ROOT: &str = "crates/ex/src";
    const R: &str = "crates::ex::src";

    fn sources<'a>(files: &[(&'a str, &'a str)]) -> Vec<ModuleSource<'a>> {
        files
            .iter()
            .map(|(path, content)| ModuleSource {
                path,
                content: content.as_bytes(),
            })
            .collect()
    }

    fn edge_pairs(graph: &super::ImportGraph) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = graph
            .edges
            .iter()
            .map(|e| (e.from.clone(), e.to.clone()))
            .collect();
        pairs.sort();
        pairs
    }

    /// Base tree: `b` imports `a`; nothing else.
    fn base_files() -> Vec<(&'static str, &'static str)> {
        vec![
            ("crates/ex/src/lib.rs", "pub mod a;\npub mod b;\n"),
            ("crates/ex/src/a.rs", "pub struct Item;\n"),
            ("crates/ex/src/b.rs", "use crate::a;\n"),
        ]
    }

    #[test]
    fn base_edge_and_span() {
        let files = base_files();
        let graph = index_modules(&[ROOT], &sources(&files)).unwrap();
        assert_eq!(
            edge_pairs(&graph),
            vec![(format!("{R}::b"), format!("{R}::a"))]
        );
        let edge = &graph.edges[0];
        assert_eq!(edge.path, "crates/ex/src/b.rs");
        assert_eq!((edge.line, edge.column), (1, 5));
        assert_eq!(graph.modules.len(), 3);
    }

    #[test]
    fn new_edge_closes_cycle() {
        let base = base_files();
        let head: Vec<(&str, &str)> = vec![
            ("crates/ex/src/lib.rs", "pub mod a;\npub mod b;\n"),
            ("crates/ex/src/a.rs", "use crate::b;\n"),
            ("crates/ex/src/b.rs", "use crate::a;\n"),
        ];
        let base_graph = index_modules(&[ROOT], &sources(&base)).unwrap();
        let head_graph = index_modules(&[ROOT], &sources(&head)).unwrap();
        assert_eq!(
            edge_pairs(&head_graph),
            vec![
                (format!("{R}::a"), format!("{R}::b")),
                (format!("{R}::b"), format!("{R}::a")),
            ]
        );
        let new_edges: Vec<_> = edge_pairs(&head_graph)
            .into_iter()
            .filter(|pair| !edge_pairs(&base_graph).contains(pair))
            .collect();
        assert_eq!(new_edges, vec![(format!("{R}::a"), format!("{R}::b"))]);
        assert!(head_graph.edges_from(&format!("{R}::b")).count() == 1);
    }

    #[test]
    fn unchanged_old_cycle_has_no_new_edge() {
        let cyclic: Vec<(&str, &str)> = vec![
            ("crates/ex/src/lib.rs", "pub mod a;\npub mod b;\n"),
            ("crates/ex/src/a.rs", "use crate::b;\n"),
            ("crates/ex/src/b.rs", "use crate::a;\n"),
        ];
        let base = index_modules(&[ROOT], &sources(&cyclic)).unwrap();
        let head = index_modules(&[ROOT], &sources(&cyclic)).unwrap();
        let new_edges: Vec<_> = edge_pairs(&head)
            .into_iter()
            .filter(|pair| !edge_pairs(&base).contains(pair))
            .collect();
        assert!(new_edges.is_empty(), "unchanged cycle adds no edge");
        assert_eq!(head.edges.len(), 2);
    }

    #[test]
    fn new_acyclic_neighbour_edge() {
        let head: Vec<(&str, &str)> = vec![
            (
                "crates/ex/src/lib.rs",
                "pub mod a;\npub mod b;\npub mod c;\n",
            ),
            ("crates/ex/src/a.rs", "pub struct Item;\n"),
            ("crates/ex/src/b.rs", "use crate::a;\nuse crate::c;\n"),
            ("crates/ex/src/c.rs", "pub struct Leaf;\n"),
        ];
        let graph = index_modules(&[ROOT], &sources(&head)).unwrap();
        assert_eq!(
            edge_pairs(&graph),
            vec![
                (format!("{R}::b"), format!("{R}::a")),
                (format!("{R}::b"), format!("{R}::c")),
            ]
        );
        assert_eq!(graph.edges_from(&format!("{R}::c")).count(), 0);
    }

    #[test]
    fn alias_group_item_and_external_imports() {
        let files: Vec<(&str, &str)> = vec![
            (
                "crates/ex/src/lib.rs",
                "pub mod a;\npub mod b;\npub mod c;\n",
            ),
            ("crates/ex/src/a.rs", "pub struct Item;\n"),
            ("crates/ex/src/b.rs", "pub struct Bee;\n"),
            (
                "crates/ex/src/c.rs",
                "use crate::{a as alpha, b::Bee};\nuse serde::Serialize;\nuse std::collections::HashMap;\n",
            ),
        ];
        let graph = index_modules(&[ROOT], &sources(&files)).unwrap();
        assert_eq!(
            edge_pairs(&graph),
            vec![
                (format!("{R}::c"), format!("{R}::a")),
                (format!("{R}::c"), format!("{R}::b")),
            ]
        );
    }

    #[test]
    fn nested_modules_and_relative_anchors() {
        let files: Vec<(&str, &str)> = vec![
            ("crates/ex/src/lib.rs", "pub mod outer;\n"),
            (
                "crates/ex/src/outer.rs",
                "pub mod inner;\nuse self::inner::Deep;\n",
            ),
            (
                "crates/ex/src/outer/inner.rs",
                "pub struct Deep;\nuse super::super::outer;\n",
            ),
        ];
        let graph = index_modules(&[ROOT], &sources(&files)).unwrap();
        assert_eq!(
            edge_pairs(&graph),
            vec![
                (format!("{R}::outer"), format!("{R}::outer::inner")),
                (format!("{R}::outer::inner"), format!("{R}::outer")),
            ]
        );
    }

    #[test]
    fn out_of_profile_and_parse_failures_are_gaps() {
        let mut glob = base_files();
        glob[2].1 = "use crate::a::*;\n";
        let mut cfg = base_files();
        cfg[2].1 = "#[cfg(feature = \"x\")]\nuse crate::a;\n";
        let mut escaping = base_files();
        escaping[2].1 = "use super::super::a;\n";
        let inline: Vec<(&str, &str)> =
            vec![("crates/ex/src/lib.rs", "mod inline {\n pub fn f() {}\n}\n")];
        for files in [&glob, &cfg, &escaping] {
            let err = index_modules(&[ROOT], &sources(files)).unwrap_err();
            assert!(matches!(err, ImportGraphError::UnsupportedProfile { .. }));
        }
        let err = index_modules(&[ROOT], &sources(&inline)).unwrap_err();
        assert!(matches!(err, ImportGraphError::UnsupportedProfile { .. }));
        let mut broken = base_files();
        broken[2].1 = "use crate::a;\nthis is not rust (\n";
        let err = index_modules(&[ROOT], &sources(&broken)).unwrap_err();
        assert!(matches!(err, ImportGraphError::Parse { .. }));
    }

    #[test]
    fn undeclared_file_and_missing_declaration_are_gaps() {
        let mut files = base_files();
        files.push(("crates/ex/src/orphan.rs", "pub fn f() {}\n"));
        let err = index_modules(&[ROOT], &sources(&files)).unwrap_err();
        assert!(matches!(err, ImportGraphError::UnsupportedLayout { .. }));
        let missing: Vec<(&str, &str)> = vec![
            ("crates/ex/src/lib.rs", "pub mod ghost;\n"),
            ("crates/ex/src/a.rs", "pub struct Item;\n"),
        ];
        let err = index_modules(&[ROOT], &sources(&missing)).unwrap_err();
        assert!(matches!(err, ImportGraphError::UnsupportedLayout { .. }));
        let dup: Vec<(&str, &str)> = vec![
            ("crates/ex/src/lib.rs", "pub mod foo;\n"),
            ("crates/ex/src/foo.rs", "pub fn f() {}\n"),
            ("crates/ex/src/foo/mod.rs", "pub fn g() {}\n"),
        ];
        let err = index_modules(&[ROOT], &sources(&dup)).unwrap_err();
        assert!(matches!(err, ImportGraphError::UnsupportedLayout { .. }));
        let no_root: Vec<(&str, &str)> = vec![("crates/ex/src/foo.rs", "pub fn f() {}\n")];
        let err = index_modules(&[ROOT], &sources(&no_root)).unwrap_err();
        assert!(matches!(err, ImportGraphError::UnsupportedLayout { .. }));
    }

    #[test]
    fn invalid_utf8_is_a_gap() {
        let files = vec![
            ModuleSource {
                path: "crates/ex/src/lib.rs",
                content: b"pub mod a;\n",
            },
            ModuleSource {
                path: "crates/ex/src/a.rs",
                content: &[0xff, 0xfe],
            },
        ];
        let err = index_modules(&[ROOT], &files).unwrap_err();
        assert!(matches!(err, ImportGraphError::InvalidEncoding { .. }));
    }
}
