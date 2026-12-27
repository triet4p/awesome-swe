//! Read-only Git snapshots that distinguish committed, indexed, and worktree state.
//!
//! A snapshot is a bracketed observation of the caller-supplied worktree root,
//! not a historical event snapshot. HEAD and index entries carry Git object
//! names; worktree entries carry object names computed without writing objects
//! or applying clean filters. Call `check_current` before relying on a mutable
//! view after capture.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::git::{self, GitError};
use crate::snapshot_git;
use crate::worktree::{GitWorktreeIdentity, read_worktree_identity};

pub type SnapshotResult<T> = std::result::Result<T, SnapshotError>;

/// Failure to obtain a complete snapshot or to confirm that it is still current.
#[derive(Debug)]
pub enum SnapshotError {
    Git(GitError),
    Incomplete(String),
    Stale(String),
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git(err) => write!(f, "{err}"),
            Self::Incomplete(reason) => write!(f, "Git snapshot is incomplete: {reason}"),
            Self::Stale(reason) => write!(f, "Git snapshot is stale: {reason}"),
        }
    }
}

impl std::error::Error for SnapshotError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Git(err) => Some(err),
            Self::Incomplete(_) | Self::Stale(_) => None,
        }
    }
}

impl From<GitError> for SnapshotError {
    fn from(err: GitError) -> Self {
        Self::Git(err)
    }
}
impl From<std::io::Error> for SnapshotError {
    fn from(err: std::io::Error) -> Self {
        Self::Git(GitError::Io(err))
    }
}

/// One path's Git mode and content/object name in a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotEntry {
    pub mode: String,
    pub object_oid: String,
}

/// Present entries in one repository view. A missing path is absent in that view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotView {
    entries: BTreeMap<String, SnapshotEntry>,
}

impl SnapshotView {
    pub fn entries(&self) -> &BTreeMap<String, SnapshotEntry> {
        &self.entries
    }

    pub fn get(&self, path: &str) -> Option<&SnapshotEntry> {
        self.entries.get(path)
    }
}

/// Current Git state captured for one caller-authorized worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSnapshot {
    identity: GitWorktreeIdentity,
    head_ref: String,
    head_oid: String,
    index_oid: String,
    head: SnapshotView,
    index: SnapshotView,
    worktree: SnapshotView,
}

impl GitSnapshot {
    /// Capture HEAD, stage-0 index, and non-ignored worktree paths under
    /// `trusted_root`. The invocation directory must be inside that exact
    /// root. All Git-visible paths are inspected without following symlinks
    /// or reading through an intermediate symlink.
    pub fn capture(trusted_root: &Path, invocation_dir: &Path) -> SnapshotResult<Self> {
        let basis = CaptureBasis::read(trusted_root, invocation_dir)?;
        let (head, index, worktree) = read_views(&basis)?;
        verify_capture(
            trusted_root,
            invocation_dir,
            &basis,
            &head,
            &index,
            &worktree,
        )?;
        Ok(Self {
            identity: basis.identity,
            head_ref: basis.head_ref,
            head_oid: basis.head_oid,
            index_oid: basis.index_oid,
            head,
            index,
            worktree,
        })
    }

    pub fn identity(&self) -> &GitWorktreeIdentity {
        &self.identity
    }

    /// Symbolic HEAD target, or `HEAD` when the worktree is detached.
    pub fn head_ref(&self) -> &str {
        &self.head_ref
    }

    pub fn head_oid(&self) -> &str {
        &self.head_oid
    }

    /// Git-format object name of the raw index bytes, computed without writing.
    pub fn index_oid(&self) -> &str {
        &self.index_oid
    }

    pub fn head(&self) -> &SnapshotView {
        &self.head
    }

    pub fn index(&self) -> &SnapshotView {
        &self.index
    }

    pub fn worktree(&self) -> &SnapshotView {
        &self.worktree
    }

    /// Re-read the worktree basis and all three views. A changed ref, index,
    /// identity, tracked byte sequence, or Git-visible untracked path is stale.
    pub fn check_current(&self) -> SnapshotResult<()> {
        let basis = CaptureBasis::read(&self.identity.root, &self.identity.root)
            .map_err(|err| SnapshotError::Stale(format!("cannot re-read snapshot basis: {err}")))?;
        if basis.identity != self.identity
            || basis.head_ref != self.head_ref
            || basis.head_oid != self.head_oid
            || basis.index_oid != self.index_oid
        {
            return Err(SnapshotError::Stale(
                "worktree identity, HEAD reference/commit, or index changed".to_string(),
            ));
        }
        let (head, index, worktree) = read_views(&basis)
            .map_err(|err| SnapshotError::Stale(format!("cannot re-read snapshot views: {err}")))?;
        if head != self.head || index != self.index || worktree != self.worktree {
            return Err(SnapshotError::Stale(
                "HEAD, index, or worktree entries changed".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CaptureBasis {
    identity: GitWorktreeIdentity,
    head_ref: String,
    head_oid: String,
    index_oid: String,
}

impl CaptureBasis {
    fn read(trusted_root: &Path, invocation_dir: &Path) -> SnapshotResult<Self> {
        let identity = read_worktree_identity(trusted_root, invocation_dir)?;
        let root = &identity.root;
        let head_ref = git_text(
            root,
            "rev-parse --symbolic-full-name HEAD",
            &["rev-parse", "--symbolic-full-name", "HEAD"],
        )?;
        if head_ref.is_empty() {
            return Err(SnapshotError::Incomplete(
                "Git returned an empty symbolic HEAD name".to_string(),
            ));
        }
        let head_oid = git::resolve_commit(root, "HEAD")?;
        let index_bytes = fs::read(&identity.index_path)?;
        let index_oid = snapshot_git::hash_blob_bytes(root, &index_bytes)?;
        Ok(Self {
            identity,
            head_ref,
            head_oid,
            index_oid,
        })
    }
}

fn verify_capture(
    trusted_root: &Path,
    invocation_dir: &Path,
    basis: &CaptureBasis,
    head: &SnapshotView,
    index: &SnapshotView,
    worktree: &SnapshotView,
) -> SnapshotResult<()> {
    let current_basis = CaptureBasis::read(trusted_root, invocation_dir)
        .map_err(|err| SnapshotError::Stale(format!("cannot re-read capture basis: {err}")))?;
    if &current_basis != basis {
        return Err(SnapshotError::Stale(
            "worktree identity, HEAD reference/commit, or index changed during capture".to_string(),
        ));
    }
    let (current_head, current_index, current_worktree) = read_views(&current_basis)
        .map_err(|err| SnapshotError::Stale(format!("cannot re-read capture views: {err}")))?;
    if &current_head != head || &current_index != index || &current_worktree != worktree {
        return Err(SnapshotError::Stale(
            "HEAD, index, or worktree bytes changed during capture".to_string(),
        ));
    }
    Ok(())
}

fn read_views(basis: &CaptureBasis) -> SnapshotResult<(SnapshotView, SnapshotView, SnapshotView)> {
    let root = &basis.identity.root;
    let head = read_head(root, &basis.head_oid)?;
    let index = read_index(root)?;
    let untracked = read_untracked(root)?;
    let mut paths = BTreeSet::new();
    paths.extend(head.entries.keys().cloned());
    paths.extend(index.entries.keys().cloned());
    paths.extend(untracked);

    let mut worktree = SnapshotView::default();
    for path in paths {
        if let Some(entry) = read_worktree_entry(root, &path)? {
            worktree.entries.insert(path, entry);
        }
    }
    Ok((head, index, worktree))
}

fn read_head(root: &Path, head_oid: &str) -> SnapshotResult<SnapshotView> {
    let raw = snapshot_git::run_git(
        root,
        "ls-tree snapshot HEAD",
        &["ls-tree", "-r", "-z", "--full-tree", head_oid],
    )?;
    let mut view = SnapshotView::default();
    for record in raw
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let (metadata, path_bytes) = split_tab(record).ok_or_else(|| {
            SnapshotError::Incomplete("malformed `git ls-tree` record".to_string())
        })?;
        let metadata = std::str::from_utf8(metadata).map_err(|_| {
            SnapshotError::Incomplete("non-UTF-8 `git ls-tree` metadata".to_string())
        })?;
        let mut fields = metadata.split_whitespace();
        let mode = fields.next().unwrap_or_default();
        let kind = fields.next().unwrap_or_default();
        let object_oid = fields.next().unwrap_or_default();
        if fields.next().is_some() || !valid_mode_kind(mode, kind) || !valid_oid(object_oid) {
            return Err(SnapshotError::Incomplete(
                "unsupported or malformed `git ls-tree` entry".to_string(),
            ));
        }
        let path = parse_path(path_bytes, "tree")?;
        if view
            .entries
            .insert(
                path.clone(),
                SnapshotEntry {
                    mode: mode.to_string(),
                    object_oid: object_oid.to_string(),
                },
            )
            .is_some()
        {
            return Err(SnapshotError::Incomplete(format!(
                "duplicate HEAD tree path {path:?}"
            )));
        }
    }
    Ok(view)
}

fn read_index(root: &Path) -> SnapshotResult<SnapshotView> {
    let raw = snapshot_git::run_git(
        root,
        "ls-files stage-0 snapshot",
        &["ls-files", "--stage", "-z"],
    )?;
    let mut view = SnapshotView::default();
    for record in raw
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let (metadata, path_bytes) = split_tab(record).ok_or_else(|| {
            SnapshotError::Incomplete("malformed `git ls-files --stage` record".to_string())
        })?;
        let metadata = std::str::from_utf8(metadata).map_err(|_| {
            SnapshotError::Incomplete("non-UTF-8 `git ls-files` metadata".to_string())
        })?;
        let mut fields = metadata.split_whitespace();
        let mode = fields.next().unwrap_or_default();
        let object_oid = fields.next().unwrap_or_default();
        let stage = fields.next().unwrap_or_default();
        if fields.next().is_some() || stage != "0" {
            return Err(SnapshotError::Incomplete(
                "index contains an unmerged or malformed entry".to_string(),
            ));
        }
        if !valid_index_mode(mode) || !valid_oid(object_oid) {
            return Err(SnapshotError::Incomplete(
                "unsupported or malformed index entry".to_string(),
            ));
        }
        let path = parse_path(path_bytes, "index")?;
        if view
            .entries
            .insert(
                path.clone(),
                SnapshotEntry {
                    mode: mode.to_string(),
                    object_oid: object_oid.to_string(),
                },
            )
            .is_some()
        {
            return Err(SnapshotError::Incomplete(format!(
                "index contains multiple stages for {path:?}"
            )));
        }
    }
    Ok(view)
}

fn read_untracked(root: &Path) -> SnapshotResult<BTreeSet<String>> {
    let raw = snapshot_git::run_git(
        root,
        "ls-files untracked snapshot",
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?;
    raw.split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .map(|record| parse_path(record, "untracked listing"))
        .collect()
}

fn read_worktree_entry(root: &Path, path: &str) -> SnapshotResult<Option<SnapshotEntry>> {
    git::validate_relative_path(path)?;
    let mut absolute = PathBuf::from(root);
    let components: Vec<&str> = path.split('/').collect();
    for (index, component) in components.iter().enumerate() {
        absolute.push(component);
        let metadata = match fs::symlink_metadata(&absolute) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(SnapshotError::Git(GitError::Io(err))),
        };
        let final_component = index + 1 == components.len();
        if !final_component {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(SnapshotError::Incomplete(format!(
                    "cannot read {path:?} through a non-directory or symlink parent"
                )));
            }
            let canonical = fs::canonicalize(&absolute)?;
            if !canonical.starts_with(root) {
                return Err(SnapshotError::Incomplete(format!(
                    "path {path:?} escapes the trusted worktree root"
                )));
            }
            absolute = canonical;
            continue;
        }

        let entry = if metadata.file_type().is_symlink() {
            let target = fs::read_link(&absolute)?;
            let bytes = symlink_bytes(&target);
            SnapshotEntry {
                mode: "120000".to_string(),
                object_oid: snapshot_git::hash_blob_bytes(root, &bytes)?,
            }
        } else if metadata.is_file() {
            let parent = absolute.parent().ok_or_else(|| {
                SnapshotError::Incomplete(format!("path {path:?} has no parent directory"))
            })?;
            let canonical_parent = fs::canonicalize(parent)?;
            if !canonical_parent.starts_with(root) {
                return Err(SnapshotError::Incomplete(format!(
                    "path {path:?} escapes the trusted worktree root"
                )));
            }
            let bytes = fs::read(&absolute)?;
            SnapshotEntry {
                mode: worktree_file_mode(&metadata),
                object_oid: snapshot_git::hash_blob_bytes(root, &bytes)?,
            }
        } else {
            return Err(SnapshotError::Incomplete(format!(
                "path {path:?} is not a regular file or symlink"
            )));
        };
        return Ok(Some(entry));
    }
    Err(SnapshotError::Incomplete(format!(
        "path {path:?} has no path components"
    )))
}

fn git_text(root: &Path, operation: &str, args: &[&str]) -> SnapshotResult<String> {
    let bytes = snapshot_git::run_git(root, operation, args)?;
    let text = String::from_utf8(bytes).map_err(|err| {
        SnapshotError::Incomplete(format!("{operation} returned invalid UTF-8: {err}"))
    })?;
    Ok(text.trim_end_matches(['\r', '\n']).to_string())
}

fn parse_path(bytes: &[u8], source: &str) -> SnapshotResult<String> {
    let path = String::from_utf8(bytes.to_vec())
        .map_err(|_| SnapshotError::Incomplete(format!("{source} contains a non-UTF-8 path")))?;
    git::validate_relative_path(&path)?;
    Ok(path)
}

fn split_tab(record: &[u8]) -> Option<(&[u8], &[u8])> {
    let tab = record.iter().position(|byte| *byte == b'\t')?;
    Some((&record[..tab], &record[tab + 1..]))
}

fn valid_mode_kind(mode: &str, kind: &str) -> bool {
    matches!(
        (mode, kind),
        ("100644" | "100755" | "120000", "blob") | ("160000", "commit")
    )
}

fn valid_index_mode(mode: &str) -> bool {
    matches!(mode, "100644" | "100755" | "120000" | "160000")
}

fn valid_oid(oid: &str) -> bool {
    !oid.is_empty() && oid.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(unix)]
fn worktree_file_mode(metadata: &fs::Metadata) -> String {
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o111 != 0 {
        "100755".to_string()
    } else {
        "100644".to_string()
    }
}

#[cfg(not(unix))]
fn worktree_file_mode(_metadata: &fs::Metadata) -> String {
    "100644".to_string()
}

#[cfg(unix)]
fn symlink_bytes(target: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    target.as_os_str().as_bytes().to_vec()
}

#[cfg(not(unix))]
fn symlink_bytes(target: &Path) -> Vec<u8> {
    target.to_string_lossy().into_owned().into_bytes()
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
        outside: PathBuf,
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
                "aw-swe-snapshot-test-{}-{counter}-{nanos}",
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
            git(&root, &["config", "user.name", "Git Snapshot Test"]);
            git(&root, &["config", "commit.gpgsign", "false"]);
            for (path, bytes) in [
                ("shared.txt", b"head shared bytes\n".as_slice()),
                ("rename-old.txt", b"rename bytes\n".as_slice()),
                ("delete-me.txt", b"delete bytes\n".as_slice()),
                ("shell.txt", b"shell baseline\n".as_slice()),
            ] {
                fs::write(root.join(path), bytes).expect("write fixture file");
            }
            git(&root, &["add", "-A"]);
            git(&root, &["commit", "-q", "-m", "fixture base"]);

            let linked_root = sandbox.join("linked");
            let linked_text = linked_root.to_str().expect("fixture path is UTF-8");
            git(
                &root,
                &["worktree", "add", "-q", "-b", "linked", linked_text, "HEAD"],
            );
            fs::write(root.join("shared.txt"), b"staged shared bytes\n")
                .expect("write staged shared bytes");
            git(&root, &["add", "shared.txt"]);
            git(&root, &["mv", "rename-old.txt", "rename-new.txt"]);
            git(&root, &["rm", "-q", "delete-me.txt"]);
            fs::write(root.join("shared.txt"), b"dirty shared bytes\n")
                .expect("write dirty shared bytes");
            fs::write(root.join("shell.txt"), b"shell edit without event hints\n")
                .expect("write shell edit");
            fs::write(root.join("untracked.txt"), b"permitted untracked bytes\n")
                .expect("write untracked fixture file");
            let outside = sandbox.join("outside");
            fs::create_dir(&outside).expect("create outside directory");
            fs::write(outside.join("sentinel.txt"), b"outside-root sentinel\n")
                .expect("write outside sentinel");
            Self {
                sandbox,
                root,
                linked_root,
                outside,
            }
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

    fn entry<'a>(view: &'a SnapshotView, path: &str) -> &'a SnapshotEntry {
        view.get(path)
            .unwrap_or_else(|| panic!("missing {path:?} in snapshot view"))
    }

    fn oracle_tree_entry(root: &Path, tree: &str, path: &str) -> (String, String, Vec<u8>) {
        let pathspec = format!(":(literal){path}");
        let raw = git(root, &["ls-tree", "-z", tree, "--", &pathspec]);
        let record = raw
            .split(|byte| *byte == 0)
            .find(|record| !record.is_empty())
            .expect("tree entry exists");
        let (metadata, _) = split_tab(record).expect("tree tab");
        let metadata = text(metadata.to_vec());
        let mut fields = metadata.split_whitespace();
        let mode = fields.next().expect("tree mode").to_string();
        let kind = fields.next().expect("tree kind");
        assert_eq!(kind, "blob");
        let oid = fields.next().expect("tree object OID").to_string();
        let bytes = git(root, &["cat-file", "blob", &oid]);
        (mode, oid, bytes)
    }

    fn oracle_index_entry(root: &Path, path: &str) -> (String, String, Vec<u8>) {
        let raw = git(root, &["ls-files", "--stage", "-z", "--", path]);
        let record = raw
            .split(|byte| *byte == 0)
            .find(|record| !record.is_empty())
            .expect("stage-0 entry exists");
        let (metadata, _) = split_tab(record).expect("index tab");
        let metadata = text(metadata.to_vec());
        let mut fields = metadata.split_whitespace();
        let mode = fields.next().expect("index mode").to_string();
        let oid = fields.next().expect("index object OID").to_string();
        assert_eq!(fields.next(), Some("0"));
        let bytes = git(root, &["cat-file", "blob", &oid]);
        (mode, oid, bytes)
    }

    fn index_path(root: &Path) -> PathBuf {
        let output = text(git(root, &["rev-parse", "--git-path", "index"]));
        let path = PathBuf::from(output.trim());
        let path = if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
        fs::canonicalize(path.parent().expect("index parent"))
            .expect("index directory exists")
            .join(path.file_name().expect("index file name"))
    }

    fn refs(root: &Path) -> (Vec<u8>, Vec<u8>) {
        (
            git(root, &["show-ref", "--head"]),
            git(root, &["rev-parse", "--symbolic-full-name", "HEAD"]),
        )
    }

    #[test]
    fn captures_head_index_and_worktree_independently_against_git_plumbing() {
        let fixture = Fixture::new();
        let index_before = fs::read(index_path(&fixture.root)).expect("read index before capture");
        let refs_before = refs(&fixture.root);
        let snapshot =
            GitSnapshot::capture(&fixture.root, &fixture.root).expect("capture primary worktree");
        assert_eq!(
            fs::read(index_path(&fixture.root)).expect("read index after capture"),
            index_before
        );
        assert_eq!(refs(&fixture.root), refs_before);
        assert!(snapshot.check_current().is_ok());

        let (head_mode, head_oid, head_bytes) =
            oracle_tree_entry(&fixture.root, "HEAD", "shared.txt");
        let (index_mode, index_oid, index_bytes) = oracle_index_entry(&fixture.root, "shared.txt");
        assert_eq!(head_bytes, b"head shared bytes\n");
        assert_eq!(index_bytes, b"staged shared bytes\n");
        assert_ne!(head_oid, index_oid);
        assert_eq!(entry(snapshot.head(), "shared.txt").mode, head_mode);
        assert_eq!(entry(snapshot.head(), "shared.txt").object_oid, head_oid);
        assert_eq!(entry(snapshot.index(), "shared.txt").mode, index_mode);
        assert_eq!(entry(snapshot.index(), "shared.txt").object_oid, index_oid);
        assert_eq!(
            entry(snapshot.worktree(), "shared.txt").object_oid,
            snapshot_git::hash_blob_bytes(&fixture.root, b"dirty shared bytes\n")
                .expect("hash worktree bytes")
        );
        assert_eq!(entry(snapshot.worktree(), "shared.txt").mode, "100644");

        assert!(snapshot.head().get("rename-old.txt").is_some());
        assert!(snapshot.head().get("rename-new.txt").is_none());
        assert!(snapshot.index().get("rename-old.txt").is_none());
        assert!(snapshot.index().get("rename-new.txt").is_some());
        assert!(snapshot.worktree().get("rename-old.txt").is_none());
        assert!(snapshot.worktree().get("rename-new.txt").is_some());
        assert!(snapshot.head().get("delete-me.txt").is_some());
        assert!(snapshot.index().get("delete-me.txt").is_none());
        assert!(snapshot.worktree().get("delete-me.txt").is_none());

        let (shell_mode, shell_oid, shell_bytes) =
            oracle_tree_entry(&fixture.root, "HEAD", "shell.txt");
        assert_eq!(shell_bytes, b"shell baseline\n");
        assert_eq!(entry(snapshot.head(), "shell.txt").mode, shell_mode);
        assert_eq!(entry(snapshot.head(), "shell.txt").object_oid, shell_oid);
        assert_ne!(
            entry(snapshot.worktree(), "shell.txt").object_oid,
            shell_oid
        );
        assert_eq!(
            entry(snapshot.worktree(), "shell.txt").object_oid,
            snapshot_git::hash_blob_bytes(&fixture.root, b"shell edit without event hints\n")
                .expect("hash shell-edited bytes")
        );
        assert!(snapshot.head().get("untracked.txt").is_none());
        assert!(snapshot.index().get("untracked.txt").is_none());
        assert_eq!(
            entry(snapshot.worktree(), "untracked.txt").object_oid,
            snapshot_git::hash_blob_bytes(&fixture.root, b"permitted untracked bytes\n")
                .expect("hash untracked bytes")
        );
    }

    #[test]
    fn linked_worktrees_share_common_dir_but_keep_distinct_snapshot_identity_and_index() {
        let fixture = Fixture::new();
        let primary =
            GitSnapshot::capture(&fixture.root, &fixture.root).expect("capture primary worktree");
        let linked = GitSnapshot::capture(&fixture.linked_root, &fixture.linked_root)
            .expect("capture linked worktree");
        assert_eq!(primary.identity().common_dir, linked.identity().common_dir);
        assert_ne!(primary.identity().root, linked.identity().root);
        assert_ne!(primary.identity().git_dir, linked.identity().git_dir);
        assert_ne!(primary.identity().index_path, linked.identity().index_path);
        assert_ne!(primary.index_oid(), linked.index_oid());
        assert_eq!(
            entry(linked.worktree(), "shared.txt").object_oid,
            entry(linked.head(), "shared.txt").object_oid
        );
    }

    #[test]
    fn rejects_ref_and_worktree_drift_between_capture_phases() {
        let fixture = Fixture::new();
        let basis = CaptureBasis::read(&fixture.root, &fixture.root).expect("read capture basis");
        let (head, index, worktree) = read_views(&basis).expect("read first capture views");
        fs::write(fixture.root.join("shared.txt"), b"changed during capture\n")
            .expect("mutate worktree during capture");
        assert!(matches!(
            verify_capture(
                &fixture.root,
                &fixture.root,
                &basis,
                &head,
                &index,
                &worktree
            ),
            Err(SnapshotError::Stale(_))
        ));

        let other = Fixture::new();
        let basis = CaptureBasis::read(&other.root, &other.root).expect("read second basis");
        let (head, index, worktree) = read_views(&basis).expect("read second capture views");
        git(&other.root, &["checkout", "-q", "-b", "alternate"]);
        assert!(matches!(
            verify_capture(&other.root, &other.root, &basis, &head, &index, &worktree),
            Err(SnapshotError::Stale(_))
        ));
    }

    #[test]
    fn refuses_invocation_outside_the_caller_supplied_root() {
        let fixture = Fixture::new();
        let result = GitSnapshot::capture(&fixture.root, &fixture.outside);
        assert!(result.is_err());
        assert_eq!(
            fs::read(fixture.outside.join("sentinel.txt")).expect("outside sentinel remains"),
            b"outside-root sentinel\n"
        );
    }
}
