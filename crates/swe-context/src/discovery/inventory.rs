//! Read-only package/root inventory for a caller-authorized Git worktree.
//!
//! Regular `Cargo.toml`, `pyproject.toml`, and `package.json` manifests are
//! grouped by their own directory, so nested and overlapping markers never
//! collapse into one synthetic root. Cargo workspace membership is read from
//! manifest metadata with `cargo_graph::index_manifests` (pure TOML parsing,
//! never `cargo metadata` or an execution graph); `package.json` scripts are
//! never interpreted or executed.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::cargo_graph::{self, ManifestSource};
use crate::git::Result;
use crate::worktree;

use super::{boundary_error, canonical_directory, relative_locator, require_local_git_marker};

/// Maximum number of package roots retained in one inventory.
pub const MAX_PACKAGES: usize = 64;
/// Maximum number of own source locators retained per package.
pub const MAX_SOURCE_FILES_PER_PACKAGE: usize = 512;
/// Maximum number of roots retained per competing candidate set.
pub const MAX_CANDIDATE_ROOTS: usize = 16;
const MAX_CARGO_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Recognized package manifest kinds, in stable recognition order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ManifestKind {
    Cargo,
    Python,
    JavaScript,
}

impl ManifestKind {
    /// Manifest file name observed in the worktree.
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Cargo => "Cargo.toml",
            Self::Python => "pyproject.toml",
            Self::JavaScript => "package.json",
        }
    }

    /// Language of the package described by the manifest.
    pub const fn language(self) -> &'static str {
        match self {
            Self::Cargo => "rust",
            Self::Python => "python",
            Self::JavaScript => "javascript",
        }
    }

    fn from_file_name(name: &OsStr) -> Option<Self> {
        match name.to_str()? {
            "Cargo.toml" => Some(Self::Cargo),
            "pyproject.toml" => Some(Self::Python),
            "package.json" => Some(Self::JavaScript),
            _ => None,
        }
    }

    fn source_extension(self, extension: &OsStr) -> bool {
        let Some(extension) = extension.to_str() else {
            return false;
        };
        match self {
            Self::Cargo => extension == "rs",
            Self::Python => extension == "py",
            Self::JavaScript => matches!(
                extension,
                "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts"
            ),
        }
    }
}

/// How a package's membership in the inventory was established.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactBasis {
    /// Manifest locator observed directly inside the caller-supplied root.
    Manifest,
    /// Cargo member derived from root `Cargo.toml` metadata.
    WorkspaceMembership,
}

/// Readiness of the sourced facts for proposing a root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageReadiness {
    /// Manifest and at least one own source file were observed.
    Ready,
    /// Manifest observed, but no own source file grounds a proposal.
    InsufficientSourceFiles,
    /// Manifest detected only; no gate support is promised for this manifest.
    DetectedOnly,
}

/// Sourced facts for one package root and one manifest kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFacts {
    /// Repo-relative directory holding the manifest (`""` for the repo root).
    pub root: String,
    /// Repo-relative manifest locator.
    pub manifest: String,
    pub kind: ManifestKind,
    pub basis: FactBasis,
    /// Owned repo-relative source locators, attributed to the nearest ancestor
    /// directory with a manifest of the same kind.
    pub source_files: Vec<String>,
    pub readiness: PackageReadiness,
}

/// Why a set of roots competes without a sufficient basis to select one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateReason {
    /// Several ready roots of one language and no workspace basis between them.
    CompetingLanguageRoots,
    /// Cargo workspace membership could not be resolved from manifest metadata.
    UndecidedCargoMembership,
}

/// Bounded candidate roots returned instead of selecting the first root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootCandidates {
    pub reason: CandidateReason,
    pub kind: ManifestKind,
    /// Competing root directories in deterministic recognition order.
    pub roots: Vec<String>,
    pub limit: usize,
    pub truncated: bool,
}

/// Bounds applied while collecting the inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InventoryLimits {
    pub max_packages: usize,
    pub max_source_files_per_package: usize,
    pub max_candidate_roots: usize,
    pub truncated_packages: bool,
    pub truncated_files: bool,
}

/// Overall grounding of the mixed inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixedInventoryStatus {
    /// One or more grounded roots with no competing candidate sets.
    Grounded,
    /// Competing roots: caller must select from `candidates`; none is proposed.
    Ambiguous,
    /// No grounded roots were observed.
    InsufficientFacts,
}

/// Read-only package inventory of one caller-authorized Git worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixedDiscovery {
    pub root: PathBuf,
    /// All observed packages in deterministic `(root, kind, manifest)` order.
    pub packages: Vec<PackageFacts>,
    /// Grounded roots, empty when any roots compete.
    pub proposed_roots: Vec<String>,
    /// Competing root sets returned instead of picking a first root.
    pub candidates: Vec<RootCandidates>,
    pub limits: InventoryLimits,
    pub status: MixedInventoryStatus,
}

impl MixedDiscovery {
    /// Packages whose manifest and own source files ground a proposal.
    pub fn ready_packages(&self) -> impl Iterator<Item = &PackageFacts> {
        self.packages
            .iter()
            .filter(|package| package.readiness == PackageReadiness::Ready)
    }

    /// Detected packages that do not ground a proposal (including all JS).
    pub fn detected_only_packages(&self) -> impl Iterator<Item = &PackageFacts> {
        self.packages
            .iter()
            .filter(|package| package.readiness != PackageReadiness::Ready)
    }
}

/// Directory portion of a repo-relative locator (`""` for the root).
fn parent_dir(locator: &str) -> &str {
    match locator.rfind('/') {
        Some(index) => &locator[..index],
        None => "",
    }
}

/// Collect package facts under `root`, checking that `invocation_dir` is
/// inside the same caller-authorized Git worktree boundary.
///
/// Only regular directories and files are observed; reparse points, `.git`,
/// parent directories, and external tools are never followed or executed.
/// Cargo workspace membership is derived in memory from regular `Cargo.toml`
/// bytes; `package.json` contents are never read.
pub fn discover_mixed(root: &Path, invocation_dir: &Path) -> Result<MixedDiscovery> {
    let root = canonical_directory(root)?;
    let invocation = canonical_directory(invocation_dir)?;
    if !invocation.starts_with(&root) {
        return Err(boundary_error(
            "validate invocation directory",
            "invocation directory is outside the caller-supplied root",
        ));
    }
    require_local_git_marker(&root)?;
    worktree::read_worktree_identity(&root, &invocation)?;

    let mut manifests: BTreeMap<String, ManifestKind> = BTreeMap::new();
    let mut sources: Vec<(String, ManifestKind)> = Vec::new();
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                // Directory and file reparse points can leave the root.
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                let canonical = fs::canonicalize(&path)?;
                if !canonical.starts_with(&root)
                    || fs::symlink_metadata(&canonical)?.file_type().is_symlink()
                {
                    return Err(boundary_error(
                        "validate directory",
                        "directory resolves outside the caller-supplied root",
                    ));
                }
                if canonical.file_name() == Some(OsStr::new(".git")) {
                    continue;
                }
                dirs.push(canonical);
            } else if file_type.is_file() {
                let locator = relative_locator(&path, &root)?;
                let name = entry.file_name();
                if let Some(kind) = ManifestKind::from_file_name(&name) {
                    manifests.insert(locator, kind);
                } else if let Some(extension) = path.extension() {
                    for kind in [
                        ManifestKind::Cargo,
                        ManifestKind::Python,
                        ManifestKind::JavaScript,
                    ] {
                        if kind.source_extension(extension) {
                            sources.push((locator, kind));
                            break;
                        }
                    }
                }
            }
        }
    }
    sources.sort();

    let cargo_membership = resolve_cargo_membership(&root, &manifests);

    // Nearest manifest of the same language owns each source file.
    let mut owner_manifest: BTreeMap<(String, ManifestKind), String> = BTreeMap::new();
    for (locator, kind) in &manifests {
        owner_manifest.insert((parent_dir(locator).to_string(), *kind), locator.clone());
    }
    let mut files_by_owner: BTreeMap<(String, ManifestKind), Vec<String>> = BTreeMap::new();
    for (locator, kind) in &sources {
        let mut dir = parent_dir(locator);
        loop {
            let key = (dir.to_string(), *kind);
            if owner_manifest.contains_key(&key) {
                files_by_owner.entry(key).or_default().push(locator.clone());
                break;
            }
            if dir.is_empty() {
                break;
            }
            dir = parent_dir(dir);
        }
    }

    let truncated_files = files_by_owner
        .values()
        .any(|files| files.len() > MAX_SOURCE_FILES_PER_PACKAGE);
    let mut package_rows: BTreeMap<(String, ManifestKind), PackageFacts> = BTreeMap::new();
    for (locator, kind) in &manifests {
        let package_root = parent_dir(locator).to_string();
        let basis = if *kind == ManifestKind::Cargo
            && cargo_membership
                .as_ref()
                .is_some_and(|members| members.contains(locator.as_str()))
        {
            FactBasis::WorkspaceMembership
        } else {
            FactBasis::Manifest
        };
        let mut source_files = files_by_owner
            .remove(&(package_root.clone(), *kind))
            .unwrap_or_default();
        let readiness = match kind {
            ManifestKind::JavaScript => PackageReadiness::DetectedOnly,
            _ if source_files.is_empty() => PackageReadiness::InsufficientSourceFiles,
            _ => PackageReadiness::Ready,
        };
        source_files.truncate(MAX_SOURCE_FILES_PER_PACKAGE);
        package_rows.insert(
            (package_root.clone(), *kind),
            PackageFacts {
                root: package_root,
                manifest: locator.clone(),
                kind: *kind,
                basis,
                source_files,
                readiness,
            },
        );
    }

    let all_packages: Vec<PackageFacts> = package_rows.into_values().collect();
    let truncated_packages = all_packages.len() > MAX_PACKAGES;
    let packages: Vec<PackageFacts> = all_packages.into_iter().take(MAX_PACKAGES).collect();

    let mut candidates = Vec::new();
    if cargo_membership.is_none() {
        let cargo_roots: Vec<String> = packages
            .iter()
            .filter(|package| package.kind == ManifestKind::Cargo)
            .map(|package| package.root.clone())
            .collect();
        if cargo_roots.len() > 1 {
            candidates.push(candidate_set(
                CandidateReason::UndecidedCargoMembership,
                ManifestKind::Cargo,
                cargo_roots,
            ));
        }
    }
    for kind in [
        ManifestKind::Cargo,
        ManifestKind::Python,
        ManifestKind::JavaScript,
    ] {
        let ready_roots: Vec<String> = packages
            .iter()
            .filter(|package| package.kind == kind && package.readiness == PackageReadiness::Ready)
            .map(|package| package.root.clone())
            .collect();
        if ready_roots.len() > 1 {
            let competing = kind != ManifestKind::Cargo
                || packages
                    .iter()
                    .filter(|package| {
                        package.kind == ManifestKind::Cargo
                            && package.readiness == PackageReadiness::Ready
                    })
                    .any(|package| package.basis != FactBasis::WorkspaceMembership);
            if competing
                && !candidates.iter().any(|set| {
                    set.kind == kind && set.reason == CandidateReason::UndecidedCargoMembership
                })
            {
                candidates.push(candidate_set(
                    CandidateReason::CompetingLanguageRoots,
                    kind,
                    ready_roots,
                ));
            }
        }
    }

    let mut proposed_roots: BTreeSet<String> = BTreeSet::new();
    if candidates.is_empty() {
        for package in &packages {
            if package.readiness == PackageReadiness::Ready {
                proposed_roots.insert(package.root.clone());
            }
        }
    }
    let status = if !candidates.is_empty() {
        MixedInventoryStatus::Ambiguous
    } else if proposed_roots.is_empty() {
        MixedInventoryStatus::InsufficientFacts
    } else {
        MixedInventoryStatus::Grounded
    };

    Ok(MixedDiscovery {
        root,
        packages,
        proposed_roots: proposed_roots.into_iter().collect(),
        candidates,
        limits: InventoryLimits {
            max_packages: MAX_PACKAGES,
            max_source_files_per_package: MAX_SOURCE_FILES_PER_PACKAGE,
            max_candidate_roots: MAX_CANDIDATE_ROOTS,
            truncated_packages,
            truncated_files,
        },
        status,
    })
}

fn candidate_set(
    reason: CandidateReason,
    kind: ManifestKind,
    mut roots: Vec<String>,
) -> RootCandidates {
    roots.sort();
    roots.dedup();
    let truncated = roots.len() > MAX_CANDIDATE_ROOTS;
    roots.truncate(MAX_CANDIDATE_ROOTS);
    RootCandidates {
        reason,
        kind,
        roots,
        limit: MAX_CANDIDATE_ROOTS,
        truncated,
    }
}

/// Pure-metadata Cargo workspace membership; `None` means undecided, not empty.
fn resolve_cargo_membership(
    root: &Path,
    manifests: &BTreeMap<String, ManifestKind>,
) -> Option<BTreeSet<String>> {
    if manifests.get("Cargo.toml") != Some(&ManifestKind::Cargo) {
        return None;
    }
    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
    for (locator, kind) in manifests {
        if *kind != ManifestKind::Cargo {
            continue;
        }
        let metadata = fs::symlink_metadata(root.join(locator)).ok()?;
        if !metadata.file_type().is_file() || metadata.len() > MAX_CARGO_MANIFEST_BYTES {
            return None;
        }
        owned.push((locator.clone(), fs::read(root.join(locator)).ok()?));
    }
    let sources: Vec<ManifestSource<'_>> = owned
        .iter()
        .map(|(path, content)| ManifestSource {
            path: path.as_str(),
            content: content.as_slice(),
        })
        .collect();
    cargo_graph::index_manifests(&sources)
        .ok()
        .map(|graph| graph.nodes.into_keys().collect())
}
