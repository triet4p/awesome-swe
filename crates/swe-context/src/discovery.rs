//! Read-only package metadata facts from a caller-authorized Git worktree.
//!
//! The Python starter collector observes only the presence of
//! `pyproject.toml` and the paths of regular `.py` files. The mixed inventory
//! collector additionally groups regular `Cargo.toml`, `pyproject.toml`, and
//! `package.json` manifests by their own package roots. Git objects, parent
//! directories, reparse points, and external tools are never followed or
//! executed; `package.json` scripts are never interpreted.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::git::{self, GitError, Result};
use crate::worktree;

mod inventory;
#[cfg(test)]
mod tests;

pub use inventory::{
    CandidateReason, FactBasis, InventoryLimits, MAX_CANDIDATE_ROOTS, MAX_PACKAGES,
    MAX_SOURCE_FILES_PER_PACKAGE, ManifestKind, MixedDiscovery, MixedInventoryStatus, PackageFacts,
    PackageReadiness, RootCandidates, discover_mixed,
};

/// Whether the observed facts justify proposing a Python root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryStatus {
    /// Root `pyproject.toml` and at least one regular `.py` file were found.
    Detected,
    /// Required facts are missing or partial; no profile proposal is justified.
    InsufficientFacts(InsufficientFacts),
}

/// Missing fact behind [`DiscoveryStatus::InsufficientFacts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsufficientFacts {
    NoManifest,
    NoPythonFiles,
    NoManifestOrPythonFiles,
}

/// Repo-relative Python facts for one caller-authorized root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonDiscovery {
    pub root: PathBuf,
    pub status: DiscoveryStatus,
    pub manifest: Option<String>,
    pub python_files: Vec<String>,
}

/// Collect Python facts under `root`, checking that `invocation_dir` is
/// inside the same caller-authorized Git worktree boundary.
///
/// The root may be a repository without any commits: worktree identity is
/// read with Git plumbing only, never a head snapshot or commit OID.
pub fn discover_python(root: &Path, invocation_dir: &Path) -> Result<PythonDiscovery> {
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

    let mut manifest = None;
    let mut python_files = Vec::new();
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
                if locator == "pyproject.toml" {
                    manifest = Some(locator);
                } else if path.extension() == Some(OsStr::new("py")) {
                    python_files.push(locator);
                }
            }
        }
    }
    python_files.sort();

    let status = match (manifest.is_some(), python_files.is_empty()) {
        (true, false) => DiscoveryStatus::Detected,
        (true, true) => DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoPythonFiles),
        (false, false) => DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoManifest),
        (false, true) => {
            DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoManifestOrPythonFiles)
        }
    };
    Ok(PythonDiscovery {
        root,
        status,
        manifest,
        python_files,
    })
}

fn canonical_directory(path: &Path) -> Result<PathBuf> {
    let canonical = fs::canonicalize(path)?;
    if !canonical.is_dir() {
        return Err(boundary_error(
            "validate directory",
            "path is not a directory",
        ));
    }
    Ok(canonical)
}

fn require_local_git_marker(root: &Path) -> Result<()> {
    let marker = root.join(".git");
    let metadata = fs::symlink_metadata(&marker)?;
    if metadata.file_type().is_symlink() || (!metadata.is_file() && !metadata.is_dir()) {
        return Err(boundary_error(
            "validate root .git",
            "root .git entry is a reparse point or unsupported entry type",
        ));
    }
    Ok(())
}

fn relative_locator(path: &Path, root: &Path) -> Result<String> {
    let relative = path.strip_prefix(root).map_err(|_| GitError::InvalidPath {
        path: path.display().to_string(),
        reason: "path outside caller-supplied root",
    })?;
    let mut parts = Vec::new();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(GitError::InvalidPath {
                path: path.display().to_string(),
                reason: "unexpected path component",
            });
        };
        parts.push(part.to_str().ok_or_else(|| GitError::Utf8Path {
            bytes: part.as_encoded_bytes().to_vec(),
        })?);
    }
    Ok(parts.join("/"))
}

fn boundary_error(operation: &str, detail: &str) -> GitError {
    GitError::Git {
        operation: operation.to_string(),
        stderr: detail.to_string(),
    }
}
