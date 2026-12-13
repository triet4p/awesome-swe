//! Java package/slice graph extraction and cycle evaluation.
//!
//! The caller supplies the trusted topology: declared source
//! roots (repo-relative directories indexing `.java` files) and
//! declared slices (a name plus the package selectors belonging
//! to it; a selector matches a package exactly or as a dotted
//! prefix). Nodes are slices, never files, build units, or POM
//! dependencies: this module reads no POM, runs no compiler, and
//! counts no classes as graph evidence. An edge exists when a
//! file in one slice depends on a type in a package of another
//! slice, expressed by a single-type, wildcard, or static
//! import, or by a fully-qualified type reference in code.
//! Dependencies inside one slice are not edges, and packages
//! that are not indexed (JDK, third-party) produce no edge.
//!
//! Extraction is fail-safe: a malformed file, a missing package
//! declaration, a duplicate type, an unclassified indexed
//! package, a declared source root without Java sources, or
//! an invalid topology is an error the caller maps to an
//! incomplete required run, never a silently clean or empty
//! graph. Cycle judgment itself is delegated to the
//! shared ratchet in `swe-check` (the same predicate behind the
//! Python and Rust floors): [`evaluate_graphs`] converts edges
//! and calls it, so a legacy cycle with no new edge and a new
//! acyclic edge stay clean while a new edge closing a cycle
//! through unchanged files is reported at its own span.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::java_graph_source::{RawFile, RawImport, SourceParseError, is_java_ident, parse_file};
use swe_check::import_cycles::{self, ImportCycleBinding, ImportCycleFinding, ImportEdge};

/// One declared graph node: a slice name and the package
/// selectors belonging to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaSliceDecl {
    pub name: String,
    /// Package selectors: exact package or dotted prefix.
    pub packages: Vec<String>,
}

/// Trusted graph topology supplied by the caller: where Java
/// sources are indexed and which declared slice each package
/// belongs to. Nothing here is inferred from the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaGraphTopology {
    /// Repo-relative POSIX source roots (`""` is the snapshot
    /// root) under which `.java` files are indexed.
    pub source_roots: Vec<String>,
    pub slices: Vec<JavaSliceDecl>,
}

/// One resolved dependency between two distinct slices, at the
/// span of the import or fully-qualified reference in the head
/// or base source file `path` (repo-relative POSIX).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaGraphEdge {
    pub from: String,
    pub to: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

/// Indexed packages and resolved slice edges for one snapshot.
/// Edges are deduplicated on `(from, to)` at the earliest span
/// and sorted by `(from, to)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JavaPackageGraph {
    pub edges: Vec<JavaGraphEdge>,
    /// Indexed package -> declared slice it belongs to.
    pub package_slices: BTreeMap<String, String>,
}

/// Why a graph could not be extracted. Every variant is an
/// explicit non-clean state, never an empty graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JavaGraphError {
    InvalidTopology {
        reason: String,
    },
    Unreadable {
        path: String,
        reason: String,
    },
    Parse {
        path: String,
        reason: String,
    },
    MissingPackage {
        path: String,
    },
    DuplicateType {
        fqn: String,
        first_path: String,
        second_path: String,
    },
    UnclassifiedPackage {
        package: String,
        path: String,
    },
}

impl fmt::Display for JavaGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTopology { reason } => write!(f, "invalid java graph topology: {reason}"),
            Self::Unreadable { path, reason } => {
                write!(f, "unreadable java source '{path}': {reason}")
            }
            Self::Parse { path, reason } => write!(f, "java parse error in '{path}': {reason}"),
            Self::MissingPackage { path } => {
                write!(
                    f,
                    "no package declaration in '{path}' (default package is outside the graph profile)"
                )
            }
            Self::DuplicateType {
                fqn,
                first_path,
                second_path,
            } => {
                write!(
                    f,
                    "type '{fqn}' declared by both '{first_path}' and '{second_path}'"
                )
            }
            Self::UnclassifiedPackage { package, path } => {
                write!(
                    f,
                    "package '{package}' in '{path}' belongs to no declared slice"
                )
            }
        }
    }
}

impl std::error::Error for JavaGraphError {}

/// Completeness of one cycle evaluation over two graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JavaGraphStatus {
    Complete,
    Incomplete,
}

/// Outcome of judging head edges against base edges. On
/// `Incomplete` no findings are claimed: a cycle verdict needs
/// both graphs, so partial evidence never reads as clean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaGraphEvaluation {
    pub status: JavaGraphStatus,
    pub findings: Vec<ImportCycleFinding>,
    pub reason: Option<String>,
}

impl JavaGraphEvaluation {
    pub fn is_complete(&self) -> bool {
        self.status == JavaGraphStatus::Complete
    }

    fn incomplete(reason: String) -> Self {
        Self {
            status: JavaGraphStatus::Incomplete,
            findings: Vec::new(),
            reason: Some(reason),
        }
    }
}

fn invalid_topology(reason: impl Into<String>) -> JavaGraphError {
    JavaGraphError::InvalidTopology {
        reason: reason.into(),
    }
}

fn is_valid_package_name(name: &str) -> bool {
    !name.is_empty() && name.split('.').all(is_java_ident)
}

fn is_valid_source_root(root: &str) -> bool {
    if root.is_empty() {
        return true;
    }
    if root.contains('\\') || root.starts_with('/') {
        return false;
    }
    root.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn package_matches(selector: &str, package: &str) -> bool {
    package == selector
        || (package.len() > selector.len()
            && package.starts_with(selector)
            && package.as_bytes()[selector.len()] == b'.')
}

fn selectors_overlap(left: &str, right: &str) -> bool {
    package_matches(left, right) || package_matches(right, left)
}

/// Validate the trusted topology before any file is read.
fn validate_topology(topology: &JavaGraphTopology) -> Result<(), JavaGraphError> {
    if topology.source_roots.is_empty() {
        return Err(invalid_topology("no source roots declared"));
    }
    let mut roots = BTreeSet::new();
    for root in &topology.source_roots {
        if !is_valid_source_root(root) {
            return Err(invalid_topology(format!("bad source root {root:?}")));
        }
        if !roots.insert(root.as_str()) {
            return Err(invalid_topology(format!("duplicate source root {root:?}")));
        }
    }
    if topology.slices.is_empty() {
        return Err(invalid_topology("no slices declared"));
    }
    let mut names = BTreeSet::new();
    let mut selectors: Vec<(&str, &str)> = Vec::new();
    for slice in &topology.slices {
        if slice.name.trim().is_empty() {
            return Err(invalid_topology("slice with an empty name"));
        }
        if !names.insert(slice.name.as_str()) {
            return Err(invalid_topology(format!(
                "duplicate slice name {:?}",
                slice.name
            )));
        }
        if slice.packages.is_empty() {
            return Err(invalid_topology(format!(
                "slice {:?} declares no packages",
                slice.name
            )));
        }
        for selector in &slice.packages {
            if !is_valid_package_name(selector) {
                return Err(invalid_topology(format!(
                    "slice {:?} has bad package selector {selector:?}",
                    slice.name
                )));
            }
            selectors.push((slice.name.as_str(), selector.as_str()));
        }
    }
    for (index, (left_slice, left)) in selectors.iter().enumerate() {
        for (right_slice, right) in &selectors[index + 1..] {
            if left_slice != right_slice && selectors_overlap(left, right) {
                return Err(invalid_topology(format!(
                    "selectors {left:?} (slice {left_slice:?}) and {right:?} (slice {right_slice:?}) overlap"
                )));
            }
        }
    }
    Ok(())
}

/// The one declared slice a package belongs to. Topology
/// validation rules out overlap, so a second match is a bug
/// state reported as unclassified rather than a silent pick.
fn classify<'a>(topology: &'a JavaGraphTopology, package: &str) -> Option<&'a str> {
    let mut matched: Option<&str> = None;
    for slice in &topology.slices {
        if slice
            .packages
            .iter()
            .any(|sel| package_matches(sel, package))
        {
            if matched.is_some() {
                return None;
            }
            matched = Some(slice.name.as_str());
        }
    }
    matched
}
fn relative_posix(snapshot_root: &Path, path: &Path) -> String {
    match path.strip_prefix(snapshot_root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        _ => ".".to_string(),
    }
}

fn collect_under(
    snapshot_root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, PathBuf>,
    found: &mut usize,
) -> Result<(), JavaGraphError> {
    let read = std::fs::read_dir(dir).map_err(|err| JavaGraphError::Unreadable {
        path: relative_posix(snapshot_root, dir),
        reason: format!("cannot list directory: {err}"),
    })?;
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in read {
        let entry = entry.map_err(|err| JavaGraphError::Unreadable {
            path: relative_posix(snapshot_root, dir),
            reason: format!("cannot list directory entry: {err}"),
        })?;
        entries.push(entry.path());
    }
    entries.sort();
    for path in entries {
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|err| JavaGraphError::Unreadable {
                path: relative_posix(snapshot_root, &path),
                reason: format!("cannot stat entry: {err}"),
            })?;
        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            return Err(JavaGraphError::Unreadable {
                path: relative_posix(snapshot_root, &path),
                reason: "symlink under a declared source root is not followed".to_string(),
            });
        }
        if file_type.is_dir() {
            collect_under(snapshot_root, &path, out, found)?;
        } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "java") {
            *found += 1;
            out.insert(relative_posix(snapshot_root, &path), path);
        }
    }
    Ok(())
}

fn collect_java_files(
    snapshot_root: &Path,
    topology: &JavaGraphTopology,
) -> Result<BTreeMap<String, PathBuf>, JavaGraphError> {
    let mut out: BTreeMap<String, PathBuf> = BTreeMap::new();
    for root in &topology.source_roots {
        let dir = if root.is_empty() {
            snapshot_root.to_path_buf()
        } else {
            snapshot_root.join(root)
        };
        if !dir.is_dir() {
            return Err(JavaGraphError::Unreadable {
                path: if root.is_empty() {
                    ".".to_string()
                } else {
                    root.clone()
                },
                reason: "declared source root is missing or not a directory".to_string(),
            });
        }
        let mut found = 0usize;
        collect_under(snapshot_root, &dir, &mut out, &mut found)?;
        if found == 0 {
            return Err(JavaGraphError::Unreadable {
                path: if root.is_empty() {
                    ".".to_string()
                } else {
                    root.clone()
                },
                reason: "declared source root contains no Java sources".to_string(),
            });
        }
    }
    Ok(out)
}

/// Package of the longest prefix of `name` (at most
/// `max_segments` segments) that is an indexed type.
fn longest_type_package(
    types: &BTreeMap<String, String>,
    name: &str,
    max_segments: usize,
) -> Option<String> {
    let segments: Vec<&str> = name.split('.').collect();
    let upper = max_segments.min(segments.len());
    for take in (1..=upper).rev() {
        let candidate = segments[..take].join(".");
        if let Some(package) = types.get(&candidate) {
            return Some(package.clone());
        }
    }
    None
}

fn resolve_import(
    import: &RawImport,
    packages: &BTreeSet<String>,
    types: &BTreeMap<String, String>,
) -> Option<String> {
    let segment_count = import.name.split('.').count();
    if import.wildcard && !import.is_static {
        return packages.contains(&import.name).then(|| import.name.clone());
    }
    if import.wildcard && import.is_static {
        if let Some(package) = longest_type_package(types, &import.name, segment_count) {
            return Some(package);
        }
        return packages.contains(&import.name).then(|| import.name.clone());
    }
    if import.is_static {
        return longest_type_package(types, &import.name, segment_count.saturating_sub(1));
    }
    if let Some(package) = longest_type_package(types, &import.name, segment_count) {
        return Some(package);
    }
    if segment_count >= 2 {
        let mut segments: Vec<&str> = import.name.split('.').collect();
        segments.pop();
        let candidate = segments.join(".");
        if packages.contains(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Extract the package/slice graph of one snapshot tree under
/// the trusted `topology`. No POM is read and no process runs.
pub fn extract_graph(
    snapshot_root: &Path,
    topology: &JavaGraphTopology,
) -> Result<JavaPackageGraph, JavaGraphError> {
    validate_topology(topology)?;
    let files = collect_java_files(snapshot_root, topology)?;

    let mut parsed: Vec<(String, RawFile)> = Vec::new();
    for (path, absolute) in &files {
        let bytes = std::fs::read(absolute).map_err(|err| JavaGraphError::Unreadable {
            path: path.clone(),
            reason: format!("cannot read file: {err}"),
        })?;
        let text = String::from_utf8(bytes).map_err(|_| JavaGraphError::Unreadable {
            path: path.clone(),
            reason: "file is not valid UTF-8".to_string(),
        })?;
        let file = parse_file(&text).map_err(|err| match err {
            SourceParseError::MissingPackage => {
                JavaGraphError::MissingPackage { path: path.clone() }
            }
            SourceParseError::Message(reason) => JavaGraphError::Parse {
                path: path.clone(),
                reason,
            },
        })?;
        parsed.push((path.clone(), file));
    }

    let mut packages: BTreeSet<String> = BTreeSet::new();
    let mut types: BTreeMap<String, String> = BTreeMap::new();
    let mut type_paths: BTreeMap<String, String> = BTreeMap::new();
    for (path, file) in &parsed {
        packages.insert(file.package.clone());
        for type_name in &file.type_names {
            let fqn = format!("{}.{}", file.package, type_name);
            if let Some(first_path) = type_paths.get(&fqn) {
                return Err(JavaGraphError::DuplicateType {
                    fqn,
                    first_path: first_path.clone(),
                    second_path: path.clone(),
                });
            }
            type_paths.insert(fqn.clone(), path.clone());
            types.insert(fqn, file.package.clone());
        }
    }

    let mut package_slices: BTreeMap<String, String> = BTreeMap::new();
    for package in &packages {
        let Some(slice) = classify(topology, package) else {
            let path = parsed
                .iter()
                .find(|(_, file)| &file.package == package)
                .map(|(path, _)| path.clone())
                .unwrap_or_default();
            return Err(JavaGraphError::UnclassifiedPackage {
                package: package.clone(),
                path,
            });
        };
        package_slices.insert(package.clone(), slice.to_string());
    }

    let mut candidates: Vec<JavaGraphEdge> = Vec::new();
    let push_edge = |candidates: &mut Vec<JavaGraphEdge>,
                     file: &RawFile,
                     target_package: &str,
                     path: &str,
                     line: u32,
                     column: u32,
                     end_line: u32,
                     end_column: u32| {
        let (Some(from), Some(to)) = (
            package_slices.get(&file.package),
            package_slices.get(target_package),
        ) else {
            return;
        };
        if from == to {
            return;
        }
        candidates.push(JavaGraphEdge {
            from: from.clone(),
            to: to.clone(),
            path: path.to_string(),
            line,
            column,
            end_line,
            end_column,
        });
    };
    for (path, file) in &parsed {
        for import in &file.imports {
            if let Some(target) = resolve_import(import, &packages, &types) {
                push_edge(
                    &mut candidates,
                    file,
                    &target,
                    path,
                    import.line,
                    import.column,
                    import.end_line,
                    import.end_column,
                );
            }
        }
        for (name, line, column, end_line, end_column) in &file.references {
            if let Some(target) = longest_type_package(&types, name, usize::MAX) {
                push_edge(
                    &mut candidates,
                    file,
                    &target,
                    path,
                    *line,
                    *column,
                    *end_line,
                    *end_column,
                );
            }
        }
    }

    candidates.sort_by(|a, b| {
        (
            a.from.as_str(),
            a.to.as_str(),
            a.path.as_str(),
            a.line,
            a.column,
            a.end_line,
            a.end_column,
        )
            .cmp(&(
                b.from.as_str(),
                b.to.as_str(),
                b.path.as_str(),
                b.line,
                b.column,
                b.end_line,
                b.end_column,
            ))
    });
    let mut edges: Vec<JavaGraphEdge> = Vec::new();
    for candidate in candidates {
        let duplicate = edges.last().is_some_and(|last: &JavaGraphEdge| {
            last.from == candidate.from && last.to == candidate.to
        });
        if !duplicate {
            edges.push(candidate);
        }
    }
    Ok(JavaPackageGraph {
        edges,
        package_slices,
    })
}

fn to_import_edges(edges: &[JavaGraphEdge]) -> Vec<ImportEdge> {
    edges
        .iter()
        .map(|edge| ImportEdge {
            from: edge.from.clone(),
            to: edge.to.clone(),
            path: edge.path.clone(),
            line: edge.line,
            column: edge.column,
            end_line: edge.end_line,
            end_column: edge.end_column,
        })
        .collect()
}

/// Judge head slice edges against base slice edges with the
/// shared cycle ratchet. A ratchet error (which extraction
/// makes unreachable for empty names) is incomplete, not clean.
pub fn evaluate_graphs(
    base: &JavaPackageGraph,
    head: &JavaPackageGraph,
    binding: &ImportCycleBinding<'_>,
) -> JavaGraphEvaluation {
    match import_cycles::check(
        &to_import_edges(&base.edges),
        &to_import_edges(&head.edges),
        binding,
    ) {
        Ok(findings) => JavaGraphEvaluation {
            status: JavaGraphStatus::Complete,
            findings,
            reason: None,
        },
        Err(err) => JavaGraphEvaluation::incomplete(format!("java graph evaluation failed: {err}")),
    }
}

/// Extract both snapshots under `topology` and judge them. An
/// extraction failure on either side is `Incomplete` with the
/// failing side and path named; no findings are claimed.
pub fn evaluate_snapshots(
    base_root: &Path,
    head_root: &Path,
    topology: &JavaGraphTopology,
    binding: &ImportCycleBinding<'_>,
) -> JavaGraphEvaluation {
    let base = match extract_graph(base_root, topology) {
        Ok(graph) => graph,
        Err(err) => {
            return JavaGraphEvaluation::incomplete(format!("base graph incomplete: {err}"));
        }
    };
    let head = match extract_graph(head_root, topology) {
        Ok(graph) => graph,
        Err(err) => {
            return JavaGraphEvaluation::incomplete(format!("head graph incomplete: {err}"));
        }
    };
    evaluate_graphs(&base, &head, binding)
}

#[cfg(test)]
#[path = "java_graph_tests.rs"]
mod tests;
