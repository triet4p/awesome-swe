//! Operation-local `git` read accounting for admission inputs.
//!
//! Each `admit` owns a fresh [`GitReadMeter`]. Counts therefore reflect only
//! the git processes started for that operation, never concurrent unrelated
//! git activity elsewhere in the process.

use std::cell::Cell;
use std::path::Path;
use std::process::{Command, Stdio};

use swe_context::git::{SnapshotBlob, SnapshotBlobKind};

#[derive(Debug, Default)]
pub(super) struct GitReadMeter {
    processes: Cell<u32>,
}

impl GitReadMeter {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn processes(&self) -> u32 {
        self.processes.get()
    }

    fn record(&self) {
        self.processes.set(self.processes.get().saturating_add(1));
    }
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Run one scrubbed `git` command, optionally charging its process to the
/// calling operation's meter.
pub(super) fn git_bytes(
    root: &Path,
    args: &[&str],
    meter: Option<&GitReadMeter>,
) -> Result<Vec<u8>, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(root).args(args);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
    ] {
        command.env_remove(name);
    }
    for (key, _) in std::env::vars_os() {
        let key = key.to_string_lossy();
        if key.starts_with("GIT_CONFIG_KEY_") || key.starts_with("GIT_CONFIG_VALUE_") {
            command.env_remove(key.as_ref());
        }
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    if let Some(meter) = meter {
        meter.record();
    }
    let output = command
        .output()
        .map_err(|err| format!("cannot start git {}: {err}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

/// Read one committed blob under an explicit full commit OID from the
/// trusted repository. No refs are resolved and no worktree content is read.
pub(super) fn read_blob_at_oid(
    root: &Path,
    commit_oid: &str,
    path: &str,
    meter: &GitReadMeter,
) -> Result<Option<SnapshotBlob>, String> {
    if !is_full_oid(commit_oid) {
        return Err("commit OID must be a full OID".into());
    }
    let object_type = git_bytes(root, &["cat-file", "-t", commit_oid], Some(meter))?;
    if String::from_utf8_lossy(&object_type).trim() != "commit" {
        return Err(format!("{commit_oid} does not name a commit"));
    }
    let tree = git_bytes(
        root,
        &["ls-tree", "-z", "--full-tree", commit_oid, "--", path],
        Some(meter),
    )?;
    let Some(record) = tree
        .split(|byte| *byte == 0)
        .find(|chunk| !chunk.is_empty())
    else {
        return Ok(None);
    };
    let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
        return Err("malformed ls-tree output".into());
    };
    let meta = String::from_utf8_lossy(&record[..tab]).into_owned();
    let mut fields = meta.split_whitespace();
    let mode = fields.next().unwrap_or_default();
    let entry_type = fields.next().unwrap_or_default();
    let blob_oid = fields.next().unwrap_or_default();
    let kind = match (mode, entry_type) {
        ("100644" | "100755", "blob") => SnapshotBlobKind::Regular,
        ("120000", "blob") => SnapshotBlobKind::Symlink,
        ("040000", "tree") => SnapshotBlobKind::Tree,
        _ => SnapshotBlobKind::Other,
    };
    let content = if kind == SnapshotBlobKind::Regular {
        git_bytes(root, &["cat-file", "blob", blob_oid], Some(meter))?
    } else {
        Vec::new()
    };
    Ok(Some(SnapshotBlob { kind, content }))
}
