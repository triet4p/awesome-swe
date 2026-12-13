//! Head-tree materialization for the Java legs.
//!
//! The shared changeset snapshot holds only the changed
//! Python files (plus whatever the Python floor materialized),
//! so the Java graph, scope, and collection legs cannot run
//! over it directly: they need the whole head tree (sources,
//! POMs, tests). Materialize the tree at the head commit into
//! scratch beside the snapshot — from git objects only, never
//! the worktree — mirroring the Rust floor. When
//! materialization fails the caller falls back to the shared
//! snapshot, whose missing Java inputs make every affected leg
//! incomplete rather than clean.

use std::path::{Path, PathBuf};

use swe_context::git::Changeset;

use crate::scope::snapshot_scratch_dir;
use crate::tree_materialize::materialize_tree_at_oid;

/// The root the Java legs should read, plus the scratch tree
/// to remove when the floor evaluation finishes (`None` when
/// the shared snapshot is used as-is).
pub(crate) fn materialized_head(cwd: &Path, changeset: &Changeset) -> (PathBuf, Option<PathBuf>) {
    let fallback = changeset.snapshot.root().to_path_buf();
    let scratch = snapshot_scratch_dir(&fallback, "java-head");
    match materialize_tree_at_oid(cwd, &changeset.head_oid, &scratch) {
        Ok(()) => (scratch.clone(), Some(scratch)),
        Err(_) => (fallback, None),
    }
}
