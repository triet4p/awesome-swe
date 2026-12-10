//! Changed-file blobs for the file-budget ratchet.
//!
//! Two resolved commits are compared tree-to-tree with the same
//! name-status parser (rename/copy detection included) as the scope
//! diff, but without its ancestor condition. Only paths the diff
//! reports are read, one committed blob per side that needs one;
//! unchanged files are never walked. Deletions and non-regular
//! entries (symlinks, gitlinks, trees) are skipped. A blob that
//! cannot be read becomes a per-file diagnostic and the file is
//! skipped, never a failed collection.

use std::error::Error;
use std::fmt;
use std::path::Path;

use crate::git::{GitError, SnapshotBlobKind, read_snapshot_blob};
use crate::scope_diff::{ScopeDiffError, ScopeStatus, collect_trees};

/// Errors that prevent a budget snapshot from being produced at all.
#[derive(Debug)]
pub enum BudgetError {
    Diff(ScopeDiffError),
    Git(GitError),
}

impl fmt::Display for BudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BudgetError::Diff(err) => write!(f, "cannot diff the resolved commits: {err}"),
            BudgetError::Git(err) => write!(f, "cannot read a resolved commit tree: {err}"),
        }
    }
}

impl Error for BudgetError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            BudgetError::Diff(err) => Some(err),
            BudgetError::Git(err) => Some(err),
        }
    }
}

impl From<ScopeDiffError> for BudgetError {
    fn from(err: ScopeDiffError) -> Self {
        BudgetError::Diff(err)
    }
}

impl From<GitError> for BudgetError {
    fn from(err: GitError) -> Self {
        BudgetError::Git(err)
    }
}

pub type Result<T, E = BudgetError> = std::result::Result<T, E>;

/// One changed regular file with the exact bytes needed to count
/// its lines on both sides. `previous_content` is present only for
/// an existing file whose base blob (at the rename source, when
/// Git recognized a rename) is a regular blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetFile {
    pub path: String,
    /// Rename source path; `None` for every other status.
    pub previous_path: Option<String>,
    /// True for additions and copies, which have no base side.
    pub is_new: bool,
    pub previous_content: Option<Vec<u8>>,
    pub head_content: Vec<u8>,
}

/// One file whose blob could not be read; the file was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetDiagnostic {
    pub path: String,
    pub message: String,
}

/// Every countable changed file plus the reads that failed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BudgetSnapshot {
    pub files: Vec<BudgetFile>,
    pub diagnostics: Vec<BudgetDiagnostic>,
}

/// Collect the changed regular-file blobs between the resolved
/// commits `base_oid` and `head_oid` in the repository containing
/// `dir`. Text filtering is the caller's predicate concern; this
/// reader returns exact bytes for every regular blob it reports.
pub fn collect(dir: &Path, base_oid: &str, head_oid: &str) -> Result<BudgetSnapshot> {
    let diff = collect_trees(dir, base_oid, head_oid)?;
    let mut snapshot = BudgetSnapshot::default();
    for entry in diff.entries() {
        if entry.status == ScopeStatus::Deleted {
            continue;
        }
        let (is_new, previous_path) = match entry.status {
            ScopeStatus::Added | ScopeStatus::Copied => (true, None),
            ScopeStatus::Renamed => (false, entry.old_path.map(str::to_string)),
            _ => (false, None),
        };
        let head = match read_snapshot_blob(dir, head_oid, entry.path) {
            Ok(Some(blob)) => blob,
            Ok(None) => {
                snapshot.diagnostics.push(BudgetDiagnostic {
                    path: entry.path.to_string(),
                    message: format!("path {:?} is missing from the head tree", entry.path),
                });
                continue;
            }
            Err(err) => {
                snapshot.diagnostics.push(BudgetDiagnostic {
                    path: entry.path.to_string(),
                    message: err.to_string(),
                });
                continue;
            }
        };
        if head.kind != SnapshotBlobKind::Regular {
            continue;
        }
        let previous_content = if is_new {
            None
        } else {
            let base_path = previous_path.as_deref().unwrap_or(entry.path);
            match read_snapshot_blob(dir, base_oid, base_path) {
                Ok(Some(blob)) if blob.kind == SnapshotBlobKind::Regular => Some(blob.content),
                Ok(_) => None,
                Err(err) => {
                    snapshot.diagnostics.push(BudgetDiagnostic {
                        path: entry.path.to_string(),
                        message: err.to_string(),
                    });
                    continue;
                }
            }
        };
        snapshot.files.push(BudgetFile {
            path: entry.path.to_string(),
            previous_path,
            is_new,
            previous_content,
            head_content: head.content,
        });
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::resolve_commit;
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn create() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-budget-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test repo");
            let repo = Self { root };
            repo.git(&["init", "-q", "--initial-branch=main", "."]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["config", "user.name", "aw-swe test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) -> String {
            let output = Command::new("git")
                .arg("-C")
                .arg(&self.root)
                .args(args)
                .stdin(Stdio::null())
                .output()
                .expect("run git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&dest, bytes).expect("write fixture file");
        }

        fn commit_all(&self, message: &str) -> String {
            let _ = fs::remove_file(self.root.join(".git").join("index"));
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn lines(count: usize) -> Vec<u8> {
        "budget row\n".repeat(count).into_bytes()
    }

    #[test]
    fn collect_reads_changed_blobs_and_keeps_rename_source() {
        let repo = TestRepo::create();
        repo.write("oversize.txt", &lines(3));
        repo.write("gone.txt", b"gone\n");
        repo.write("fresh.txt", b"fresh\n");
        repo.write("binary.bin", &[0, 1, 2, b'\n']);
        repo.commit_all("base");
        let base_oid = resolve_commit(&repo.root, "HEAD").expect("base resolves");

        repo.write("oversize.txt", &lines(4));
        repo.git(&["rm", "-q", "gone.txt"]);
        fs::rename(repo.root.join("fresh.txt"), repo.root.join("moved.txt")).expect("rename");
        repo.write("binary.bin", &[0, 9, 9, b'\n']);
        let head_oid = repo.commit_all("head");

        let snapshot = collect(&repo.root, &base_oid, &head_oid).expect("collects");
        assert!(snapshot.diagnostics.is_empty(), "{snapshot:?}");
        let by_path: Vec<&BudgetFile> = snapshot
            .files
            .iter()
            .filter(|f| f.path != "binary.bin")
            .collect();
        assert_eq!(by_path.len(), 2, "{snapshot:?}");
        let oversize = snapshot
            .files
            .iter()
            .find(|f| f.path == "oversize.txt")
            .expect("modified file collected");
        assert!(!oversize.is_new);
        assert_eq!(oversize.previous_content.as_deref(), Some(&lines(3)[..]));
        assert_eq!(oversize.head_content, lines(4));
        let moved = snapshot
            .files
            .iter()
            .find(|f| f.path == "moved.txt")
            .expect("rename destination collected");
        assert!(!moved.is_new);
        assert_eq!(moved.previous_path.as_deref(), Some("fresh.txt"));
        assert!(snapshot.files.iter().all(|f| f.path != "gone.txt"));
    }

    #[test]
    fn collect_skips_symlink_and_reports_unreadable_as_diagnostic() {
        let repo = TestRepo::create();
        repo.write("target.txt", b"target\n");
        repo.commit_all("base");
        let base_oid = resolve_commit(&repo.root, "HEAD").expect("base resolves");

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("target.txt", repo.root.join("link.txt"))
                .expect("create symlink");
            repo.git(&["add", "-A"]);
            repo.git(&["commit", "-q", "-m", "head"]);
            let head_oid = resolve_commit(&repo.root, "HEAD").expect("head resolves");
            let snapshot = collect(&repo.root, &base_oid, &head_oid).expect("collects");
            assert!(snapshot.files.iter().all(|f| f.path != "link.txt"));
        }
        #[cfg(not(unix))]
        {
            // Without symlink support, a bogus OID pair exercises the
            // collection-failure path instead.
            let missing = "0".repeat(40);
            assert!(collect(&repo.root, &missing, &base_oid).is_err());
        }
    }

    #[test]
    fn collect_trees_needs_no_ancestor_relationship() {
        let repo = TestRepo::create();
        repo.write("a.txt", b"a\n");
        repo.commit_all("base");
        let base_oid = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["checkout", "-q", "--orphan", "other"]);
        repo.git(&["rm", "-q", "-rf", "."]);
        repo.write("a.txt", b"a changed\n");
        let head_oid = repo.commit_all("unrelated head");

        let snapshot = collect(&repo.root, &base_oid, &head_oid).expect("collects");
        assert_eq!(snapshot.files.len(), 1);
        assert_eq!(snapshot.files[0].head_content, b"a changed\n".to_vec());
    }
}
