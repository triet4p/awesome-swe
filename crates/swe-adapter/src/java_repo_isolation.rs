//! Isolated writable Maven repositories for Java check invocations.
//!
//! A check's reactor install and the collections that follow it
//! share a writable repository inside the check's scratch root;
//! each collection also owns a fresh writable repository removed
//! when its run finishes. The trusted local repository the
//! toolchain was probed in is passed only as a read-only Maven
//! tail, so provisioned plugins resolve offline but no candidate
//! output is ever published into the shared cache.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::ruff::absolutize;

/// Dot-directory inside one check's scratch root holding the
/// writable repository of its reactor install. Cleared whenever
/// an install starts, so a completed check's candidate artifacts
/// cannot be inherited by the next check.
pub(crate) const REACTOR_REPO: &str = ".aw-swe-maven-reactor-repo";
/// Prefix of a fresh writable repository for one collection. It
/// lives beside the reactor repository inside the same scratch
/// root and is removed as soon as that collection finishes.
pub(crate) const COLLECTION_REPO_PREFIX: &str = ".aw-swe-maven-check-";

static COLLECTION_SEQ: AtomicU64 = AtomicU64::new(0);

/// The writable repository shared by one check's reactor install
/// and the collections that follow it.
pub(crate) fn reactor_repo(snapshot_root: &Path) -> PathBuf {
    absolutize(snapshot_root).join(REACTOR_REPO)
}

/// A brand-new writable repository for exactly one collection.
pub(crate) fn collection_repo(snapshot_root: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let seq = COLLECTION_SEQ.fetch_add(1, Ordering::Relaxed);
    absolutize(snapshot_root).join(format!(
        "{COLLECTION_REPO_PREFIX}{}-{nanos}-{seq}",
        std::process::id()
    ))
}

/// Maven local-repository flags: one writable repository owned
/// by this invocation plus read-only tails of provisioned input.
/// Maven never writes to a tail, so the trusted repository is
/// read but never mutated by a candidate build.
pub(crate) fn repo_args(writable: &Path, tails: &[&Path]) -> (OsString, OsString) {
    let tail = tails
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(",");
    (
        OsString::from(format!("-Dmaven.repo.local={}", writable.display())),
        OsString::from(format!("-Dmaven.repo.local.tail={tail}")),
    )
}

/// Clear a writable repository so a run starts from trusted
/// input only, recreating it as an empty directory.
pub(crate) fn reset_repo(repo: &Path) -> Result<(), String> {
    match fs::symlink_metadata(repo) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(format!("could not inspect {}: {err}", repo.display()));
        }
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            fs::remove_file(repo)
                .map_err(|err| format!("could not remove {}: {err}", repo.display()))?;
        }
        Ok(_) => {
            fs::remove_dir_all(repo)
                .map_err(|err| format!("could not remove {}: {err}", repo.display()))?;
        }
    }
    fs::create_dir_all(repo).map_err(|err| format!("could not create {}: {err}", repo.display()))
}

/// Remove a per-invocation writable repository once its child
/// has exited, so no candidate output survives the check.
pub(crate) struct RepoGuard(pub(crate) PathBuf);

impl Drop for RepoGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
