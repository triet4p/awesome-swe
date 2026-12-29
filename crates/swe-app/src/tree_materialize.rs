//! Tree materialization from git objects for native runs.

use std::path::Path;
use std::process::{Command, Stdio};

use swe_context::git::{self, SnapshotBlobKind};
use swe_context::git_command;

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

/// Materialize every regular tracked file of the tree at `oid`
/// into `dest_root`, from git objects only. Any non-regular
/// entry or unreadable blob fails the whole materialization:
/// native legs then report incompleteness instead of running
/// over a partial or worktree tree.
pub(crate) fn materialize_tree_at_oid(
    cwd: &Path,
    oid: &str,
    dest_root: &Path,
) -> Result<(), String> {
    materialize_tree_at_oid_counted(cwd, oid, dest_root).map(|_| ())
}

/// Observed materialization counts: written regular files and git subprocesses
/// (one `ls-tree` plus every git call inside blob reads).
pub(crate) struct MaterializeStats {
    pub files: usize,
    pub git_processes: u32,
}

pub(crate) fn materialize_tree_at_oid_counted(
    cwd: &Path,
    oid: &str,
    dest_root: &Path,
) -> Result<MaterializeStats, String> {
    let before = git_command::observed_git_processes();
    materialize_tree_at_oid_impl(cwd, oid, dest_root)?;
    let after = git_command::observed_git_processes();
    // `git_bytes` starts one `ls-tree` process directly, outside `swe_context`.
    let git_processes = 1 + (after - before) as u32;
    let files = count_regular_files(dest_root)?;
    Ok(MaterializeStats {
        files,
        git_processes,
    })
}

pub(crate) fn count_regular_files(root: &Path) -> Result<usize, String> {
    let mut count = 0;
    for entry in
        std::fs::read_dir(root).map_err(|err| format!("cannot read {}: {err}", root.display()))?
    {
        let entry =
            entry.map_err(|err| format!("cannot read entry in {}: {err}", root.display()))?;
        let kind = entry
            .file_type()
            .map_err(|err| format!("cannot stat {}: {err}", entry.path().display()))?;
        if kind.is_dir() {
            count += count_regular_files(&entry.path())?;
        } else if kind.is_file() {
            count += 1;
        }
    }
    Ok(count)
}

fn materialize_tree_at_oid_impl(cwd: &Path, oid: &str, dest_root: &Path) -> Result<(), String> {
    let root = git::repo_root(cwd).map_err(|err| err.to_string())?;
    let raw = git_bytes(&root, &["ls-tree", "-r", "-z", "--name-only", oid])?;
    let mut paths: Vec<String> = Vec::new();
    for chunk in raw.split(|byte| *byte == 0) {
        if chunk.is_empty() {
            continue;
        }
        paths.push(
            String::from_utf8(chunk.to_vec())
                .map_err(|_| "tree contains a non-UTF-8 path".to_string())?,
        );
    }
    std::fs::create_dir_all(dest_root)
        .map_err(|err| format!("cannot create {}: {err}", dest_root.display()))?;
    for path in &paths {
        if path.is_empty()
            || path.starts_with('/')
            || path.split('/').any(|part| part.is_empty() || part == "..")
        {
            return Err(format!("unsafe path {path:?} in tree {oid}"));
        }
        let blob = git::read_snapshot_blob_at_oid(cwd, oid, path)
            .map_err(|err| format!("cannot read {path:?} at {oid}: {err}"))?
            .ok_or_else(|| format!("{path:?} is absent at {oid}"))?;
        if blob.kind != SnapshotBlobKind::Regular {
            return Err(format!("{path:?} is not a regular file at {oid}"));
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
