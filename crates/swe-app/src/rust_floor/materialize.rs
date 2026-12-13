//! Head-tree materialization for native Rust runs.

use std::path::Path;
use std::process::{Command, Stdio};

use swe_context::git::{self, SnapshotBlobKind};

fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(root).args(args);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        command.env_remove(name);
    }
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.stdin(Stdio::null());
    let output = command
        .output()
        .map_err(|err| format!("cannot run git {}: {err}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

/// Materialize every regular tracked file of the head tree into
/// `dest_root`, from git objects only. Any non-regular entry or
/// unreadable blob fails the whole materialization: native legs
/// then report incompleteness instead of running over a partial
/// or worktree tree.
pub(super) fn materialize_head_tree(
    cwd: &Path,
    head_oid: &str,
    dest_root: &Path,
) -> Result<(), String> {
    let root = git::repo_root(cwd).map_err(|err| err.to_string())?;
    let raw = git_bytes(&root, &["ls-tree", "-r", "-z", "--name-only", head_oid])?;
    let mut paths: Vec<String> = Vec::new();
    for chunk in raw.split(|byte| *byte == 0) {
        if chunk.is_empty() {
            continue;
        }
        paths.push(
            String::from_utf8(chunk.to_vec())
                .map_err(|_| "head tree contains a non-UTF-8 path".to_string())?,
        );
    }
    std::fs::create_dir_all(dest_root)
        .map_err(|err| format!("cannot create {}: {err}", dest_root.display()))?;
    for path in &paths {
        if path.is_empty()
            || path.starts_with('/')
            || path.split('/').any(|part| part.is_empty() || part == "..")
        {
            return Err(format!("unsafe path {path:?} at head"));
        }
        let blob = git::read_snapshot_blob_at_oid(cwd, head_oid, path)
            .map_err(|err| format!("cannot read {path:?} at head: {err}"))?
            .ok_or_else(|| format!("{path:?} is absent at head"))?;
        if blob.kind != SnapshotBlobKind::Regular {
            return Err(format!("{path:?} is not a regular file at head"));
        }
        let dest = dest_root.join(path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
        }
        std::fs::write(&dest, &blob.content)
            .map_err(|err| format!("cannot write {}: {err}", dest.display()))?;
    }
    Ok(())
}
