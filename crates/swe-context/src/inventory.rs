//! The committed catalog inventory at one resolved commit: every
//! regular `rules/*.toml` blob in that commit's tree, read with
//! `git cat-file` from the object store. Worktree bytes never
//! contribute, so CRLF conversion, filters, and dirty files in a
//! checkout cannot change the result.

use std::path::Path;

use crate::git::{self, Result, SnapshotBlobKind};

/// One committed inventory file: its repository-relative path
/// (`rules/<name>.toml`) and exact blob contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedFile {
    pub path: String,
    pub content: Vec<u8>,
}

/// Whether `path` is a direct `rules/<name>.toml` inventory path.
fn is_inventory_path(path: &str) -> bool {
    let Some(name) = path.strip_prefix("rules/") else {
        return false;
    };
    !name.is_empty() && !name.contains('/') && name.ends_with(".toml")
}

/// Read every regular `rules/*.toml` blob from the tree of the
/// explicit resolved commit `commit_oid` in the repository
/// containing `dir`, sorted by relative-path bytes. The OID must
/// be a full commit OID in this repository; refs are never
/// resolved, and no worktree content is read.
pub fn committed_inventory_at_oid(dir: &Path, commit_oid: &str) -> Result<Vec<CommittedFile>> {
    let entries = git::tree_entries_at_oid(dir, commit_oid)?;
    let mut files: Vec<CommittedFile> = Vec::new();
    for path in entries.keys() {
        if !is_inventory_path(path) {
            continue;
        }
        let Some(blob) = git::read_snapshot_blob_at_oid(dir, commit_oid, path)? else {
            continue;
        };
        if blob.kind != SnapshotBlobKind::Regular {
            continue;
        }
        files.push(CommittedFile {
            path: path.clone(),
            content: blob.content,
        });
    }
    files.sort_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));
    Ok(files)
}
