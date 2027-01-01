//! Caller-chosen state root separation checks.
//!
//! No ACL, mode, or path-string check alone is treated as trust. Both the
//! lexically normalized path and the canonical resolved path (symlinks and
//! reparse points resolved by the OS) must be disjoint from the candidate
//! worktree, receipt root, and artifacts root.

use std::path::{Component, Path, PathBuf};

use super::StoreRoots;

/// Normalize `.` and `..` components lexically without touching the filesystem.
pub(super) fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    Some(out)
}

/// Resolve a caller root, tolerating a not-yet-created leaf directory by
/// canonicalizing its nearest existing parent.
pub(super) fn canonical_root(path: &Path) -> Option<PathBuf> {
    let lexical = normalize_lexical(path)?;
    match std::fs::canonicalize(&lexical) {
        Ok(canonical) => Some(canonical),
        Err(_) => {
            let parent = lexical.parent()?;
            let leaf = lexical.file_name()?;
            Some(std::fs::canonicalize(parent).ok()?.join(leaf))
        }
    }
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Return an untrusted-root reason when the state root overlaps any protected
/// root, or when any root cannot be resolved to an absolute path.
pub(super) fn validate_roots(roots: &StoreRoots) -> Result<PathBuf, &'static str> {
    let lexical_state = normalize_lexical(&roots.state_root)
        .ok_or("state_root must be an absolute caller-chosen path")?;
    let lexical_candidate =
        normalize_lexical(&roots.candidate_root).ok_or("candidate_root must be absolute")?;
    let lexical_receipt =
        normalize_lexical(&roots.receipt_root).ok_or("receipt_root must be absolute")?;
    let lexical_artifacts =
        normalize_lexical(&roots.artifacts_root).ok_or("artifacts_root must be absolute")?;

    for other in [&lexical_candidate, &lexical_receipt, &lexical_artifacts] {
        if overlaps(&lexical_state, other) {
            return Err("state_root overlaps protected root");
        }
    }

    let canonical_state =
        canonical_root(&roots.state_root).ok_or("state_root cannot be resolved")?;
    let canonical_candidate =
        canonical_root(&roots.candidate_root).ok_or("candidate_root cannot be resolved")?;
    let canonical_receipt =
        canonical_root(&roots.receipt_root).ok_or("receipt_root cannot be resolved")?;
    let canonical_artifacts =
        canonical_root(&roots.artifacts_root).ok_or("artifacts_root cannot be resolved")?;

    for other in [
        &canonical_candidate,
        &canonical_receipt,
        &canonical_artifacts,
    ] {
        if overlaps(&canonical_state, other) {
            return Err("canonical state_root overlaps protected root");
        }
    }
    if !canonical_state.is_dir() {
        return Err("state_root is not a directory");
    }

    Ok(canonical_state)
}

/// Verify a resolved file lives directly inside the canonical records directory
/// of the assigned state root, with no symlink escape.
pub(super) fn is_direct_child_of(candidate: &Path, directory: &Path) -> bool {
    std::fs::canonicalize(candidate)
        .ok()
        .is_some_and(|canonical| canonical.parent() == Some(directory))
}
