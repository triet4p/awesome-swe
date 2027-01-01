//! Canonical content digest for the exact captured B/H + index + worktree
//! views, bound into the opt-in verification boundary identity.

use sha2::{Digest as _, Sha256};
use swe_context::snapshot::GitSnapshot;

use super::ledger::hex;
use swe_app::planning::schedule::SchedulePlan;
use swe_model::observer::SnapshotState;

/// Compute a content digest from the captured Git worktree identity, refs,
/// and all three views' ordered mode/object-OID entries. No label or timestamp
/// contributes to this digest.
pub(super) fn content_digest(snapshot: &GitSnapshot) -> String {
    let identity = snapshot.identity();
    let mut material = format!(
        "{}\0{}\0{}\0{}\0{}\0{}\0{}\0",
        identity.root.display(),
        snapshot.head_ref(),
        snapshot.head_oid(),
        snapshot.index_oid(),
        identity.common_dir.display(),
        identity.git_dir.display(),
        identity.index_path.display()
    );
    for view in [snapshot.head(), snapshot.index(), snapshot.worktree()] {
        for (path, entry) in view.entries() {
            material.push_str(&format!("{path}\0{}\0{}\n", entry.mode, entry.object_oid));
        }
    }
    hex(Sha256::digest(material.as_bytes()))
}

/// Bind the verified snapshot digest to the boundary stamp so grant, plan
/// binding, and freshness proof carry one identical identity. The cold v1
/// report never reads this field.
pub(super) fn bind_verified_snapshot(
    schedule: &mut SchedulePlan,
    captured: Option<&GitSnapshot>,
    fresh: bool,
) -> Option<String> {
    let digest = captured.filter(|_| fresh).map(content_digest)?;
    let snapshot = schedule.boundary.snapshot.as_mut()?;
    if snapshot.identity.state != SnapshotState::Available {
        return None;
    }
    snapshot.identity.digest = Some(digest.clone());
    Some(digest)
}
