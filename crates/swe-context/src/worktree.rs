//! Read-only identity for a caller-authorized Git worktree.
//!
//! Identity is local to a worktree: its root, shared Git directory,
//! per-worktree Git directory, and index path. Refs and resolved commit
//! OIDs are observations of the worktree, not part of its identity; use
//! `crate::git::resolve_commit` to observe a ref separately.

use std::fs;
use std::path::{Path, PathBuf};

use crate::git::{self, GitError, Result};

/// Stable local identity for one Git worktree.
///
/// `common_dir` is shared by linked worktrees. `git_dir` and `index_path`
/// are specific to this worktree. No ref, OID, caller provenance, or
/// permission is included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorktreeIdentity {
    pub root: PathBuf,
    pub common_dir: PathBuf,
    pub git_dir: PathBuf,
    pub index_path: PathBuf,
}

/// Read the identity of the worktree rooted at `trusted_root`.
///
/// `invocation_dir` may be any existing directory beneath that root. The
/// caller must choose the trusted boundary; this function neither infers
/// authority from Git metadata nor reads a repository discovered above it.
/// It runs only Git plumbing through the existing filtered Git command
/// helper and does not inspect or change refs, index entries, or worktree
/// contents. A moved ref changes separately observed state, not this value.
pub fn read_worktree_identity(
    trusted_root: &Path,
    invocation_dir: &Path,
) -> Result<GitWorktreeIdentity> {
    let root = canonical_directory(trusted_root, "trusted worktree root")?;
    let invocation = canonical_directory(invocation_dir, "invocation directory")?;
    if !invocation.starts_with(&root) {
        return Err(identity_error(
            "validate invocation directory",
            "invocation directory is outside the caller-supplied trusted root",
        ));
    }

    // Git otherwise walks upward from a non-repository directory and could
    // select a repository outside the caller's explicit boundary.
    require_git_marker(&root)?;
    let discovered_root = canonical_directory(&git::repo_root(&invocation)?, "Git worktree root")?;
    if discovered_root != root {
        return Err(identity_error(
            "validate Git worktree root",
            "Git resolved a different root than the caller-supplied trusted root",
        ));
    }

    let git_dir_output = git_output_path(
        &root,
        &["rev-parse", "--absolute-git-dir"],
        "rev-parse --absolute-git-dir",
    )?;
    let common_dir_output = git_output_path(
        &root,
        &["rev-parse", "--git-common-dir"],
        "rev-parse --git-common-dir",
    )?;
    let index_output = git_output_path(
        &root,
        &["rev-parse", "--git-path", "index"],
        "rev-parse --git-path index",
    )?;

    let git_dir = canonical_directory(&git_dir_output, "per-worktree Git directory")?;
    let common_dir = canonical_directory(&common_dir_output, "common Git directory")?;
    let index_path = canonical_index_path(&index_output, &git_dir)?;

    Ok(GitWorktreeIdentity {
        root,
        common_dir,
        git_dir,
        index_path,
    })
}

fn require_git_marker(root: &Path) -> Result<()> {
    let marker = root.join(".git");
    let metadata = fs::metadata(&marker).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            identity_error(
                "validate trusted worktree root",
                "trusted root has no .git file or directory",
            )
        } else {
            GitError::Io(err)
        }
    })?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(identity_error(
            "validate trusted worktree root",
            "trusted root .git entry is neither a file nor a directory",
        ));
    }
    Ok(())
}

fn canonical_directory(path: &Path, label: &str) -> Result<PathBuf> {
    let canonical = fs::canonicalize(path)?;
    if !canonical.is_dir() {
        return Err(identity_error(
            "validate Git identity path",
            format!("{label} is not a directory"),
        ));
    }
    Ok(canonical)
}

fn git_output_path(root: &Path, args: &[&str], operation: &str) -> Result<PathBuf> {
    let bytes = git::run_git(root, operation, args)?;
    let output = String::from_utf8(bytes).map_err(|err| GitError::Utf8Path {
        bytes: err.into_bytes(),
    })?;
    let text = output.trim_end_matches(|character| character == '\r' || character == '\n');
    if text.is_empty() {
        return Err(identity_error(operation, "Git returned an empty path"));
    }
    let path = PathBuf::from(text);
    Ok(if path.is_absolute() {
        path
    } else {
        root.join(path)
    })
}

fn canonical_index_path(path: &Path, git_dir: &Path) -> Result<PathBuf> {
    let parent = path.parent().ok_or_else(|| {
        identity_error(
            "validate index path",
            "Git returned an index path without a parent directory",
        )
    })?;
    let name = path.file_name().ok_or_else(|| {
        identity_error(
            "validate index path",
            "Git returned an index path without a file name",
        )
    })?;
    let parent = fs::canonicalize(parent)?;
    if parent != git_dir {
        return Err(identity_error(
            "validate index path",
            "Git index path is not inside the per-worktree Git directory",
        ));
    }
    Ok(parent.join(name))
}

fn identity_error(operation: &str, detail: impl Into<String>) -> GitError {
    GitError::Git {
        operation: operation.to_string(),
        stderr: detail.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        sandbox: PathBuf,
        root: PathBuf,
        linked_root: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let object_format = text(git(&workspace, &["rev-parse", "--show-object-format"]));
            let object_format = object_format.trim();
            assert!(
                matches!(object_format, "sha1" | "sha256"),
                "unsupported workspace object format {object_format:?}"
            );
            let init_object_format = format!("--object-format={object_format}");
            let scratch = workspace.join(".tmp");
            fs::create_dir_all(&scratch).expect("create workspace scratch directory");
            let counter = FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock after epoch")
                .as_nanos();
            let sandbox = scratch.join(format!(
                "aw-swe-worktree-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir(&sandbox).expect("create fixture sandbox");
            let root = sandbox.join("primary");
            fs::create_dir(&root).expect("create primary repository directory");
            git(
                &root,
                &[
                    "init",
                    "-q",
                    "--initial-branch=main",
                    &init_object_format,
                    ".",
                ],
            );
            git(&root, &["config", "user.email", "test@example.com"]);
            git(&root, &["config", "user.name", "Worktree Identity Test"]);
            git(&root, &["config", "commit.gpgsign", "false"]);
            fs::write(root.join("tracked.txt"), "initial\n").expect("write initial file");
            git(&root, &["add", "tracked.txt"]);
            git(&root, &["commit", "-q", "-m", "initial"]);

            let linked_root = sandbox.join("linked");
            let linked_text = linked_root.to_str().expect("fixture path is UTF-8");
            git(
                &root,
                &["worktree", "add", "-q", "-b", "linked", linked_text, "HEAD"],
            );
            Self {
                sandbox,
                root,
                linked_root,
            }
        }

        fn commit(&self, dir: &Path, message: &str) {
            git(dir, &["add", "-A"]);
            git(dir, &["commit", "-q", "-m", message]);
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.sandbox);
        }
    }

    fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
        git::run_git(dir, "test fixture", args).expect("fixture Git command succeeds")
    }

    fn text(bytes: Vec<u8>) -> String {
        String::from_utf8(bytes).expect("Git plumbing output is UTF-8")
    }

    fn oracle_directory(root: &Path, args: &[&str]) -> PathBuf {
        let output = text(git(root, args));
        let output = output.trim_end_matches(|character| character == '\r' || character == '\n');
        let path = PathBuf::from(output);
        let path = if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
        fs::canonicalize(path).expect("Git oracle directory exists")
    }

    fn oracle_index_path(root: &Path) -> PathBuf {
        let output = text(git(root, &["rev-parse", "--git-path", "index"]));
        let output = output.trim_end_matches(|character| character == '\r' || character == '\n');
        let path = PathBuf::from(output);
        let path = if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
        let parent =
            fs::canonicalize(path.parent().expect("index parent")).expect("index directory exists");
        parent.join(path.file_name().expect("index name"))
    }

    fn index_and_refs(root: &Path) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let index = fs::read(oracle_index_path(root)).expect("fixture index exists");
        let refs = git(root, &["show-ref", "--head"]);
        let head_ref = git(root, &["symbolic-ref", "--quiet", "HEAD"]);
        (index, refs, head_ref)
    }

    #[test]
    fn identifies_primary_and_linked_worktrees_against_git_plumbing_without_writing() {
        let fixture = Fixture::new();
        let nested = fixture.root.join("nested/subdirectory");
        fs::create_dir_all(&nested).expect("create invocation subdirectory");
        let linked_nested = fixture.linked_root.join("nested/subdirectory");
        fs::create_dir_all(&linked_nested).expect("create linked invocation subdirectory");

        let main_before = index_and_refs(&fixture.root);
        let main =
            read_worktree_identity(&fixture.root, &nested).expect("identify primary worktree");
        let object_format = text(git(&fixture.root, &["rev-parse", "--show-object-format"]));
        let expected_oid_length = match object_format.trim() {
            "sha1" => 40,
            "sha256" => 64,
            other => panic!("unsupported fixture object format {other:?}"),
        };
        let head_oid = git::resolve_commit(&fixture.root, "HEAD").expect("resolve fixture HEAD");
        assert_eq!(head_oid.len(), expected_oid_length);
        assert_eq!(
            main.root,
            fs::canonicalize(&fixture.root).expect("canonical primary root")
        );
        assert_eq!(
            main.common_dir,
            oracle_directory(&fixture.root, &["rev-parse", "--git-common-dir"])
        );
        assert_eq!(
            main.git_dir,
            oracle_directory(&fixture.root, &["rev-parse", "--absolute-git-dir"])
        );
        assert_eq!(main.index_path, oracle_index_path(&fixture.root));
        assert_eq!(main_before, index_and_refs(&fixture.root));

        let linked_before = index_and_refs(&fixture.linked_root);
        let linked = read_worktree_identity(&fixture.linked_root, &linked_nested)
            .expect("identify linked worktree");
        assert_eq!(
            linked.root,
            fs::canonicalize(&fixture.linked_root).expect("canonical linked root")
        );
        assert_eq!(
            linked.common_dir,
            oracle_directory(&fixture.linked_root, &["rev-parse", "--git-common-dir"])
        );
        assert_eq!(
            linked.git_dir,
            oracle_directory(&fixture.linked_root, &["rev-parse", "--absolute-git-dir"])
        );
        assert_eq!(linked.index_path, oracle_index_path(&fixture.linked_root));
        assert_eq!(linked.common_dir, main.common_dir);
        assert_ne!(linked.root, main.root);
        assert_ne!(linked.git_dir, main.git_dir);
        assert_ne!(linked.index_path, main.index_path);
        assert_eq!(linked_before, index_and_refs(&fixture.linked_root));
    }

    #[test]
    fn ref_and_head_movement_do_not_change_worktree_identity() {
        let fixture = Fixture::new();
        let before =
            read_worktree_identity(&fixture.root, &fixture.root).expect("initial identity");
        let initial_ref = text(git(&fixture.root, &["symbolic-ref", "--quiet", "HEAD"]));
        let initial_oid = git::resolve_commit(&fixture.root, "HEAD").expect("initial HEAD");

        git(&fixture.root, &["checkout", "-q", "-b", "alternate"]);
        fs::write(fixture.root.join("moved.txt"), "alternate head\n")
            .expect("write alternate file");
        fixture.commit(&fixture.root, "alternate head");
        let moved_ref = text(git(&fixture.root, &["symbolic-ref", "--quiet", "HEAD"]));
        let moved_oid = git::resolve_commit(&fixture.root, "HEAD").expect("moved HEAD");
        assert_ne!(initial_ref, moved_ref);
        assert_ne!(initial_oid, moved_oid);

        let state_before = index_and_refs(&fixture.root);
        let after =
            read_worktree_identity(&fixture.root, &fixture.root).expect("identity after ref move");
        assert_eq!(before, after);
        assert_eq!(state_before, index_and_refs(&fixture.root));
    }

    #[test]
    fn rejects_missing_or_out_of_scope_repository_information() {
        let fixture = Fixture::new();
        let nested_non_root = fixture.root.join("ordinary-subdirectory");
        fs::create_dir_all(&nested_non_root).expect("create non-root directory");
        assert!(read_worktree_identity(&nested_non_root, &nested_non_root).is_err());

        let outside = fixture.sandbox.join("outside");
        fs::create_dir(&outside).expect("create outside repository");
        git(&outside, &["init", "-q", "."]);
        assert!(read_worktree_identity(&fixture.root, &outside).is_err());

        let not_a_repository = fixture.sandbox.join("not-a-repository");
        fs::create_dir(&not_a_repository).expect("create empty directory");
        assert!(read_worktree_identity(&not_a_repository, &not_a_repository).is_err());
    }
}
