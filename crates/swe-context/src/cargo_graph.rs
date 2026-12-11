//! Cargo workspace dependency graph built from committed manifests.
//!
//! Sources are regular blobs of one resolved commit (or caller bytes for the pure
//! core); worktree content and Cargo itself never contribute. Members are the literal
//! `[workspace].members` of the root `Cargo.toml`, plus the root itself when it is
//! also a package. Node ID is the manifest path; label is `[package].name`.
//!
//! Edges are direct path dependencies (`dependencies`, `dev-dependencies`,
//! `build-dependencies`, `[target.…]` tables) including `optional`, `package` aliases,
//! and `workspace = true` inheritance via root `[workspace.dependencies]`; inherited
//! paths resolve from the root, direct paths from the declaring manifest, and evidence
//! is the consuming declaration. Registry and git dependencies without a path are not
//! nodes. Unsupported shapes (missing/non-regular/malformed manifests, glob members,
//! non-empty `exclude`, `[patch]`/`[replace]`, nested workspaces, path escapes,
//! non-member targets, name mismatches, unresolved inheritance) are structured
//! refusals, never an empty graph.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::path::Path;

use toml_edit::{ImDocument, TableLike};

use crate::git::{GitError, read_blob_oid, repo_root, tree_entries_at_oid};
use crate::python::SourceSpan;

/// A parsed manifest retaining declaration spans.
type ManifestDoc = ImDocument<String>;

/// Repository-relative path of the workspace root manifest.
pub const ROOT_MANIFEST: &str = "Cargo.toml";

/// One workspace member: `id` is its manifest path, `label` is `[package].name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoNode {
    pub id: String,
    pub label: String,
}

/// Dependency table an edge was declared in; declaration order sorts duplicates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DependencyKind {
    Normal,
    Dev,
    Build,
}

/// Direct path declaration from `from` to `to`; `target` is the raw `[target.…]` key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoEdge {
    pub from: String,
    pub to: String,
    pub kind: DependencyKind,
    pub target: Option<String>,
    pub optional: bool,
    pub path: String,
    pub span: SourceSpan,
}

/// Indexed members and declarations; edges keep duplicates in stable order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CargoGraph {
    pub nodes: BTreeMap<String, CargoNode>,
    pub edges: Vec<CargoEdge>,
}

impl CargoGraph {
    /// Edges leaving `node_id`, in graph order.
    pub fn edges_from(&self, node_id: &str) -> impl Iterator<Item = &CargoEdge> {
        self.edges.iter().filter(move |edge| edge.from == node_id)
    }
}

/// One candidate manifest for [`index_manifests`]: repo-relative path, exact bytes.
#[derive(Debug, Clone, Copy)]
pub struct ManifestSource<'a> {
    pub path: &'a str,
    pub content: &'a [u8],
}

/// Errors preventing a graph; every variant is an explicit refusal.
#[derive(Debug)]
pub enum CargoGraphError {
    Git(GitError),
    MissingManifest {
        path: String,
    },
    NonRegularManifest {
        path: String,
        mode: String,
    },
    InvalidEncoding {
        path: String,
    },
    Parse {
        path: String,
        message: String,
    },
    Unsupported {
        path: String,
        reason: &'static str,
    },
    UnresolvableInheritance {
        path: String,
        dependency: String,
    },
    PathOutsideRepository {
        path: String,
        dependency: String,
        declared: String,
    },
    NonMemberDependency {
        path: String,
        dependency: String,
        target: String,
    },
    PackageNameMismatch {
        path: String,
        dependency: String,
        expected: String,
        actual: String,
    },
}

impl fmt::Display for CargoGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git(err) => write!(f, "{err}"),
            Self::MissingManifest { path } => write!(f, "missing manifest: '{path}'"),
            Self::NonRegularManifest { path, mode } => {
                write!(f, "manifest is not a regular file: '{path}' (mode {mode})")
            }
            Self::InvalidEncoding { path } => write!(f, "'{path}' is not valid UTF-8"),
            Self::Parse { path, message } => write!(f, "parse error in {path}: {message}"),
            Self::Unsupported { path, reason } => {
                write!(f, "unsupported manifest form at '{path}': {reason}")
            }
            Self::UnresolvableInheritance { path, dependency } => {
                write!(
                    f,
                    "'{dependency}' in '{path}' not in [workspace.dependencies]"
                )
            }
            Self::PathOutsideRepository {
                path,
                dependency,
                declared,
            } => {
                write!(
                    f,
                    "'{dependency}' in '{path}': '{declared}' outside the repository"
                )
            }
            Self::NonMemberDependency {
                path,
                dependency,
                target,
            } => {
                write!(
                    f,
                    "'{dependency}' in '{path}' targets non-member '{target}'"
                )
            }
            Self::PackageNameMismatch {
                path,
                dependency,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "'{dependency}' in '{path}': package '{expected}' != '{actual}'"
                )
            }
        }
    }
}

pub type Result<T, E = CargoGraphError> = std::result::Result<T, E>;

impl std::error::Error for CargoGraphError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Git(err) => Some(err),
            _ => None,
        }
    }
}

impl From<GitError> for CargoGraphError {
    fn from(err: GitError) -> Self {
        Self::Git(err)
    }
}

fn unsupported(path: &str, reason: &'static str) -> CargoGraphError {
    CargoGraphError::Unsupported {
        path: path.to_string(),
        reason,
    }
}

fn missing_manifest(path: &str) -> CargoGraphError {
    CargoGraphError::MissingManifest {
        path: path.to_string(),
    }
}

/// Directory portion of a manifest path (`""` for the root manifest).
fn dir_of(manifest_path: &str) -> &str {
    match manifest_path.rfind('/') {
        Some(index) => &manifest_path[..index],
        None => "",
    }
}

enum PathJoinError {
    Outside,
    Invalid(&'static str),
}

/// Lexically join `base_dir` and `relative`; `..` above the root is outside.
fn join_normalized(base_dir: &str, relative: &str) -> std::result::Result<String, PathJoinError> {
    if relative.is_empty() {
        return Err(PathJoinError::Invalid("empty path"));
    }
    let bytes = relative.as_bytes();
    let absolute = relative.starts_with('/')
        || relative.starts_with('\\')
        || (bytes.len() >= 2 && bytes[1] == b':');
    if absolute {
        return Err(PathJoinError::Outside);
    }
    if relative.contains('\\') {
        return Err(PathJoinError::Invalid("backslash separator"));
    }
    // `base_dir` is already normalized and inside the repository.
    let mut parts: Vec<&str> = base_dir
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    for component in relative.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(PathJoinError::Outside);
                }
            }
            other => parts.push(other),
        }
    }
    Ok(parts.join("/"))
}

fn decode_manifest<'a>(path: &str, content: &'a [u8]) -> Result<&'a str> {
    std::str::from_utf8(content).map_err(|_| CargoGraphError::InvalidEncoding {
        path: path.to_string(),
    })
}

fn parse_manifest(path: &str, text: &str) -> Result<ManifestDoc> {
    ManifestDoc::parse(text.to_string()).map_err(|err| CargoGraphError::Parse {
        path: path.to_string(),
        message: err.to_string(),
    })
}

/// The `[package].name` when a package is declared; malformed packages are errors.
fn package_name(path: &str, doc: &ManifestDoc) -> Result<Option<String>> {
    let Some(package) = doc.get("package") else {
        return Ok(None);
    };
    let Some(table) = package.as_table_like() else {
        return Err(unsupported(path, "[package] must be a table"));
    };
    let name = table
        .get("name")
        .and_then(toml_edit::Item::as_str)
        .filter(|name| !name.is_empty());
    match name {
        Some(name) => Ok(Some(name.to_string())),
        None => Err(unsupported(path, "manifest lacks a [package].name")),
    }
}

fn check_no_patch_replace(path: &str, doc: &ManifestDoc) -> Result<()> {
    for key in ["patch", "replace"] {
        let Some(item) = doc.get(key) else { continue };
        let Some(table) = item.as_table_like() else {
            return Err(unsupported(path, "[patch]/[replace] must be tables"));
        };
        if !table.is_empty() {
            return Err(unsupported(
                path,
                "non-empty [patch]/[replace] is unsupported",
            ));
        }
    }
    Ok(())
}

/// Literal `[workspace].members` paths plus a package root (sole member if package-only).
fn discover_members(root_path: &str, root_doc: &ManifestDoc) -> Result<BTreeSet<String>> {
    let reject = |reason: &'static str| unsupported(root_path, reason);
    check_no_patch_replace(root_path, root_doc)?;
    let root_package = package_name(root_path, root_doc)?;
    let mut members: BTreeSet<String> = BTreeSet::new();
    match root_doc.get("workspace") {
        None if root_package.is_none() => {
            return Err(reject("root has neither [workspace] nor [package]"));
        }
        None => {}
        Some(workspace) => {
            let Some(table) = workspace.as_table_like() else {
                return Err(reject("[workspace] must be a table"));
            };
            if let Some(exclude) = table.get("exclude") {
                let Some(items) = exclude.as_array() else {
                    return Err(reject("[workspace].exclude must be an array"));
                };
                if !items.is_empty() {
                    return Err(reject("non-empty [workspace].exclude is unsupported"));
                }
            }
            if let Some(members_item) = table.get("members") {
                let Some(items) = members_item.as_array() else {
                    return Err(reject("[workspace].members must be an array"));
                };
                for item in items.iter() {
                    let Some(entry) = item.as_str() else {
                        return Err(reject("[workspace].members entries must be strings"));
                    };
                    if entry.chars().any(|c| matches!(c, '*' | '?' | '[')) {
                        return Err(reject("glob workspace members are unsupported"));
                    }
                    let dir =
                        join_normalized(dir_of(root_path), entry).map_err(|err| match err {
                            PathJoinError::Outside => {
                                reject("workspace member path escapes the repository")
                            }
                            PathJoinError::Invalid(reason) => reject(reason),
                        })?;
                    members.insert(if dir.is_empty() {
                        root_path.to_string()
                    } else {
                        format!("{dir}/Cargo.toml")
                    });
                }
            }
        }
    }
    if root_package.is_some() {
        members.insert(root_path.to_string());
    }
    if members.is_empty() {
        return Err(reject("workspace declares no members"));
    }
    Ok(members)
}

/// The root `[workspace.dependencies]` table, when declared.
fn workspace_dependencies<'a>(
    root_path: &str,
    root_doc: &'a ManifestDoc,
) -> Result<Option<&'a dyn TableLike>> {
    let Some(workspace) = root_doc
        .get("workspace")
        .and_then(toml_edit::Item::as_table_like)
    else {
        return Ok(None);
    };
    let Some(deps) = workspace.get("dependencies") else {
        return Ok(None);
    };
    match deps.as_table_like() {
        Some(table) => Ok(Some(table)),
        None => Err(unsupported(
            root_path,
            "[workspace.dependencies] must be a table",
        )),
    }
}

fn bool_field(path: &str, table: &dyn TableLike, key: &str) -> Result<Option<bool>> {
    match table.get(key) {
        None => Ok(None),
        Some(item) => match item.as_bool() {
            Some(value) => Ok(Some(value)),
            None => Err(unsupported(
                path,
                "dependency boolean field has a non-boolean value",
            )),
        },
    }
}

fn string_field(path: &str, table: &dyn TableLike, key: &str) -> Result<Option<String>> {
    match table.get(key) {
        None => Ok(None),
        Some(item) => match item.as_str() {
            Some(value) => Ok(Some(value.to_string())),
            None => Err(unsupported(
                path,
                "dependency string field has a non-string value",
            )),
        },
    }
}

/// Resolved local path source before membership/name checks.
struct PathSource {
    declaring_path: String,
    dependency: String,
    declared_path: String,
    base_dir: String,
    package_name: String,
    optional: bool,
}

/// Resolve a declaration to its path source, or `None` for registry/git.
fn resolve_dependency(
    path: &str,
    dependency: &str,
    item: &toml_edit::Item,
    root_ws_deps: Option<&dyn TableLike>,
) -> Result<Option<PathSource>> {
    if item.as_str().is_some() {
        return Ok(None);
    }
    let Some(table) = item.as_table_like() else {
        return Err(unsupported(path, "unsupported dependency declaration form"));
    };
    if bool_field(path, table, "workspace")? == Some(true) {
        return resolve_inherited(path, dependency, table, root_ws_deps);
    }
    path_source(path, dependency, table, dir_of(path), None, false)
}

fn resolve_inherited(
    path: &str,
    dependency: &str,
    table: &dyn TableLike,
    root_ws_deps: Option<&dyn TableLike>,
) -> Result<Option<PathSource>> {
    for key in [
        "path", "version", "git", "package", "registry", "branch", "tag", "rev",
    ] {
        if table.get(key).is_some() {
            return Err(unsupported(
                path,
                "inherited dependency must not redefine its source",
            ));
        }
    }
    let optional = bool_field(path, table, "optional")?;
    let Some(root_item) = root_ws_deps.and_then(|deps| deps.get(dependency)) else {
        return Err(CargoGraphError::UnresolvableInheritance {
            path: path.to_string(),
            dependency: dependency.to_string(),
        });
    };
    if root_item.as_str().is_some() {
        return Ok(None);
    }
    let Some(root_entry) = root_item.as_table_like() else {
        return Err(unsupported(
            path,
            "unsupported workspace dependency declaration form",
        ));
    };
    if bool_field(path, root_entry, "workspace")? == Some(true) {
        return Err(unsupported(
            path,
            "nested workspace inheritance is unsupported",
        ));
    }
    if root_entry.get("optional").is_some() {
        return Err(unsupported(
            ROOT_MANIFEST,
            "optional in [workspace.dependencies] is unsupported",
        ));
    }
    // Inherited paths are written in the root manifest.
    path_source(
        path,
        dependency,
        root_entry,
        dir_of(ROOT_MANIFEST),
        optional,
        true,
    )
}

/// Path source from a dependency table, or `None` for registry/git/version.
fn path_source(
    path: &str,
    dependency: &str,
    table: &dyn TableLike,
    base_dir: &str,
    optional: Option<bool>,
    require_source: bool,
) -> Result<Option<PathSource>> {
    let declared = string_field(path, table, "path")?;
    let has_git = table.get("git").is_some();
    if declared.is_some() && has_git {
        return Err(unsupported(path, "dependency declares both path and git"));
    }
    let Some(declared) = declared else {
        if require_source && !has_git && table.get("version").is_none() {
            return Err(unsupported(path, "inherited dependency declares no source"));
        }
        return Ok(None);
    };
    let package_name =
        string_field(path, table, "package")?.unwrap_or_else(|| dependency.to_string());
    let optional = optional
        .or(bool_field(path, table, "optional")?)
        .unwrap_or(false);
    Ok(Some(PathSource {
        declaring_path: path.to_string(),
        dependency: dependency.to_string(),
        declared_path: declared,
        base_dir: base_dir.to_string(),
        package_name,
        optional,
    }))
}

fn line_start_offsets(source: &str) -> Vec<usize> {
    let newlines = source
        .char_indices()
        .filter(|(_, c)| *c == '\n')
        .map(|(i, c)| i + c.len_utf8());
    std::iter::once(0).chain(newlines).collect()
}

fn span_from_range(range: Range<usize>, source: &str, starts: &[usize]) -> SourceSpan {
    let at = |offset: usize| {
        let offset = offset.min(source.len());
        let line_index = match starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index - 1,
        };
        let column = source[starts[line_index]..offset].chars().count();
        ((line_index + 1) as u32, (column + 1) as u32)
    };
    let (start_line, start_column) = at(range.start);
    let (end_line, end_column) = at(range.end);
    SourceSpan {
        start_line,
        start_column,
        end_line,
        end_column,
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_dependency_table(
    path: &str,
    source: &str,
    starts: &[usize],
    table: &dyn TableLike,
    kind: DependencyKind,
    target: Option<String>,
    root_ws_deps: Option<&dyn TableLike>,
    labels: &BTreeMap<String, String>,
    edges: &mut Vec<CargoEdge>,
) -> Result<()> {
    let keys: Vec<String> = table.iter().map(|(key, _)| key.to_string()).collect();
    for dependency in &keys {
        let Some((key, item)) = table.get_key_value(dependency) else {
            continue;
        };
        let Some(source_dep) = resolve_dependency(path, dependency, item, root_ws_deps)? else {
            continue;
        };
        let dir =
            join_normalized(&source_dep.base_dir, &source_dep.declared_path).map_err(|err| {
                match err {
                    PathJoinError::Outside => CargoGraphError::PathOutsideRepository {
                        path: source_dep.declaring_path.clone(),
                        dependency: source_dep.dependency.clone(),
                        declared: source_dep.declared_path.clone(),
                    },
                    PathJoinError::Invalid(reason) => unsupported(path, reason),
                }
            })?;
        let target_manifest = if dir.is_empty() {
            ROOT_MANIFEST.to_string()
        } else {
            format!("{dir}/Cargo.toml")
        };
        if target_manifest == path {
            return Err(unsupported(path, "self path dependency is unsupported"));
        }
        let Some(actual) = labels.get(&target_manifest) else {
            return Err(CargoGraphError::NonMemberDependency {
                path: source_dep.declaring_path.clone(),
                dependency: source_dep.dependency.clone(),
                target: target_manifest,
            });
        };
        if source_dep.package_name != *actual {
            return Err(CargoGraphError::PackageNameMismatch {
                path: source_dep.declaring_path.clone(),
                dependency: source_dep.dependency.clone(),
                expected: source_dep.package_name.clone(),
                actual: actual.clone(),
            });
        }
        let range = key.span().or_else(|| item.span()).unwrap_or(0..0);
        edges.push(CargoEdge {
            from: path.to_string(),
            to: target_manifest,
            kind,
            target: target.clone(),
            optional: source_dep.optional,
            path: path.to_string(),
            span: span_from_range(range, source, starts),
        });
    }
    Ok(())
}

const DEPENDENCY_TABLES: [(&str, DependencyKind); 3] = [
    ("dependencies", DependencyKind::Normal),
    ("dev-dependencies", DependencyKind::Dev),
    ("build-dependencies", DependencyKind::Build),
];

fn dependency_table<'a>(
    path: &str,
    table: &'a dyn TableLike,
    name: &str,
) -> Result<Option<&'a dyn TableLike>> {
    match table.get(name) {
        None => Ok(None),
        Some(item) => match item.as_table_like() {
            Some(inner) => Ok(Some(inner)),
            None => Err(unsupported(path, "dependency section must be a table")),
        },
    }
}

/// Index `sources` into a graph; the root source declares membership.
pub fn index_manifests(sources: &[ManifestSource<'_>]) -> Result<CargoGraph> {
    let mut by_path: BTreeMap<&str, &[u8]> = BTreeMap::new();
    for source in sources {
        if by_path.insert(source.path, source.content).is_some() {
            return Err(unsupported(source.path, "duplicate manifest source"));
        }
    }
    let root_content = by_path
        .get(ROOT_MANIFEST)
        .ok_or_else(|| missing_manifest(ROOT_MANIFEST))?;
    let root_text = decode_manifest(ROOT_MANIFEST, root_content)?;
    let root_doc = parse_manifest(ROOT_MANIFEST, root_text)?;
    let members = discover_members(ROOT_MANIFEST, &root_doc)?;
    let root_ws_deps = workspace_dependencies(ROOT_MANIFEST, &root_doc)?;

    let mut labels: BTreeMap<String, String> = BTreeMap::new();
    let mut docs: BTreeMap<String, (String, ManifestDoc)> = BTreeMap::new();
    for member in &members {
        let content = by_path
            .get(member.as_str())
            .ok_or_else(|| missing_manifest(member))?;
        let text = decode_manifest(member, content)?.to_string();
        let doc = parse_manifest(member, &text)?;
        if member != ROOT_MANIFEST && doc.get("workspace").is_some() {
            return Err(unsupported(member, "nested workspace in member manifest"));
        }
        check_no_patch_replace(member, &doc)?;
        let label = package_name(member, &doc)?
            .ok_or_else(|| unsupported(member, "member manifest lacks a [package].name"))?;
        labels.insert(member.clone(), label);
        docs.insert(member.clone(), (text, doc));
    }

    let mut edges: Vec<CargoEdge> = Vec::new();
    for (path, (text, doc)) in &docs {
        let starts = line_start_offsets(text);
        let root_table: &dyn TableLike = doc.as_table();
        let mut scan = |table: &dyn TableLike, kind: DependencyKind, target: Option<String>| {
            scan_dependency_table(
                path,
                text,
                &starts,
                table,
                kind,
                target,
                root_ws_deps,
                &labels,
                &mut edges,
            )
        };
        for (name, kind) in DEPENDENCY_TABLES {
            if let Some(table) = dependency_table(path, root_table, name)? {
                scan(table, kind, None)?;
            }
        }
        if let Some(targets) = doc.get("target") {
            let Some(targets) = targets.as_table_like() else {
                return Err(unsupported(path, "[target] must be a table"));
            };
            let target_names: Vec<String> =
                targets.iter().map(|(name, _)| name.to_string()).collect();
            for target_name in &target_names {
                let Some(target_table) = targets
                    .get(target_name)
                    .and_then(toml_edit::Item::as_table_like)
                else {
                    return Err(unsupported(path, "[target.…] entry must be a table"));
                };
                for (name, kind) in DEPENDENCY_TABLES {
                    if let Some(table) = dependency_table(path, target_table, name)? {
                        scan(table, kind, Some(target_name.clone()))?;
                    }
                }
            }
        }
    }

    fn edge_key(e: &CargoEdge) -> (&str, &str, DependencyKind, Option<&str>, &str) {
        (
            e.from.as_str(),
            e.to.as_str(),
            e.kind,
            e.target.as_deref(),
            e.path.as_str(),
        )
    }
    edges.sort_by(|a, b| {
        edge_key(a)
            .cmp(&edge_key(b))
            .then_with(|| a.span.cmp(&b.span))
            .then_with(|| a.optional.cmp(&b.optional))
    });

    let nodes = labels
        .into_iter()
        .map(|(id, label)| {
            let node = CargoNode {
                id: id.clone(),
                label,
            };
            (id, node)
        })
        .collect();
    Ok(CargoGraph { nodes, edges })
}

/// Build the dependency graph of the tree at the explicit resolved
/// commit `commit_oid` in the repository containing `dir`, reading
/// only regular committed blobs. The worktree never contributes.
pub fn build_graph_at_oid(dir: &Path, commit_oid: &str) -> Result<CargoGraph> {
    let root = repo_root(dir)?;
    let entries = tree_entries_at_oid(&root, commit_oid)?;

    let read_regular = |path: &str| -> Result<Vec<u8>> {
        let Some((mode, blob_oid)) = entries.get(path) else {
            return Err(CargoGraphError::MissingManifest {
                path: path.to_string(),
            });
        };
        if mode != "100644" && mode != "100755" {
            return Err(CargoGraphError::NonRegularManifest {
                path: path.to_string(),
                mode: mode.clone(),
            });
        }
        Ok(read_blob_oid(&root, blob_oid)?)
    };

    let root_bytes = read_regular(ROOT_MANIFEST)?;
    let root_text = decode_manifest(ROOT_MANIFEST, &root_bytes)?;
    let root_doc = parse_manifest(ROOT_MANIFEST, root_text)?;
    let members = discover_members(ROOT_MANIFEST, &root_doc)?;

    let mut owned: Vec<(String, Vec<u8>)> = vec![(ROOT_MANIFEST.to_string(), root_bytes)];
    for member in &members {
        if member != ROOT_MANIFEST {
            owned.push((member.clone(), read_regular(member)?));
        }
    }
    let sources: Vec<ManifestSource<'_>> = owned
        .iter()
        .map(|(path, content)| ManifestSource { path, content })
        .collect();
    index_manifests(&sources)
}

#[cfg(test)]
mod tests;
