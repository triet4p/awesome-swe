//! Git tree-to-tree changed sets and head snapshots for Python files.
//!
//! The only source of file content is the resolved head commit. Staged,
//! unstaged, and untracked worktree state never contributes to a changeset.

use std::collections::BTreeMap;
use std::env;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Errors that prevent a successful changeset from being produced.
#[derive(Debug)]
pub enum GitError {
    Io(io::Error),
    Git { operation: String, stderr: String },
    InvalidRef { rev: String, stderr: String },
    InvalidPath { path: String, reason: &'static str },
    Utf8Path { bytes: Vec<u8> },
    MissingInHead { path: String },
    NonRegularFile { path: String, mode: String },
    BlobNotUtf8 { path: String },
    HunkParse { path: String, line: String },
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GitError::Io(err) => write!(f, "io error: {err}"),
            GitError::Git { operation, stderr } => {
                write!(f, "git {operation} failed: {}", stderr.trim())
            }
            GitError::InvalidRef { rev, stderr } => {
                write!(
                    f,
                    "cannot resolve ref '{rev}' to a commit: {}",
                    stderr.trim()
                )
            }
            GitError::InvalidPath { path, reason } => {
                write!(f, "path '{path}' is not representable: {reason}")
            }
            GitError::Utf8Path { bytes } => {
                write!(
                    f,
                    "path is not valid UTF-8: {}",
                    String::from_utf8_lossy(bytes)
                )
            }
            GitError::MissingInHead { path } => {
                write!(f, "path '{path}' is missing from the head tree")
            }
            GitError::NonRegularFile { path, mode } => {
                write!(
                    f,
                    "path '{path}' is not a regular file in the head tree (mode {mode})"
                )
            }
            GitError::BlobNotUtf8 { path } => {
                write!(f, "head blob for '{path}' is not valid UTF-8")
            }
            GitError::HunkParse { path, line } => {
                write!(f, "cannot parse diff hunk for '{path}': {line}")
            }
        }
    }
}

impl std::error::Error for GitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            GitError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for GitError {
    fn from(err: io::Error) -> Self {
        GitError::Io(err)
    }
}

pub type Result<T, E = GitError> = std::result::Result<T, E>;

/// A contiguous range of added or replaced lines on the head side of a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HeadLineRange {
    /// First head line of the range (1-based).
    pub start: u32,
    /// Number of head lines in the range.
    pub count: u32,
}

impl HeadLineRange {
    pub fn end_exclusive(&self) -> u32 {
        self.start.saturating_add(self.count)
    }

    pub fn contains(&self, line: u32) -> bool {
        line >= self.start && line < self.end_exclusive()
    }
}

/// One changed Python file taken from the head commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedPythonFile {
    /// Repository-relative path using `/` separators.
    pub path: String,
    /// Head blob content, decoded as UTF-8.
    pub content: String,
    /// Zero-context head hunks that add at least one line.
    pub head_ranges: Vec<HeadLineRange>,
}

/// A scratch directory holding head blobs at their repository-relative paths.
///
/// The directory is removed on drop, including when construction of a
/// changeset fails part-way through.
#[derive(Debug)]
pub struct Snapshot {
    root: PathBuf,
}

impl Snapshot {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path_for(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// Remove the scratch directory now instead of waiting for drop.
    pub fn cleanup(self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Resolved base/head plus every changed `.py` file and its head snapshot.
#[derive(Debug)]
pub struct Changeset {
    pub base_oid: String,
    pub head_oid: String,
    pub files: Vec<ChangedPythonFile>,
    pub snapshot: Snapshot,
}

impl Changeset {
    pub fn python_paths(&self) -> Vec<&str> {
        self.files.iter().map(|file| file.path.as_str()).collect()
    }
}

pub(crate) fn git_command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);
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
        cmd.env_remove(name);
    }
    for (key, _) in env::vars_os() {
        let key = key.to_string_lossy();
        if key.starts_with("GIT_CONFIG_KEY_") || key.starts_with("GIT_CONFIG_VALUE_") {
            cmd.env_remove(key.as_ref());
        }
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdin(Stdio::null());
    cmd
}

pub(crate) fn run_git(dir: &Path, operation: &str, args: &[&str]) -> Result<Vec<u8>> {
    let output = git_command(dir).args(args).output()?;
    if !output.status.success() {
        return Err(GitError::Git {
            operation: operation.to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(output.stdout)
}

/// Resolve `rev` to a commit OID in the repository containing `dir`.
pub fn resolve_commit(dir: &Path, rev: &str) -> Result<String> {
    if rev.is_empty() {
        return Err(GitError::InvalidRef {
            rev: rev.to_string(),
            stderr: "empty ref".to_string(),
        });
    }
    let target = format!("{rev}^{{commit}}");
    let output = git_command(dir)
        .args(["rev-parse", "--verify", "--end-of-options", &target])
        .output()?;
    if !output.status.success() {
        return Err(GitError::InvalidRef {
            rev: rev.to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    let oid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let valid_len = oid.len() == 40 || oid.len() == 64;
    if !valid_len || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(GitError::InvalidRef {
            rev: rev.to_string(),
            stderr: format!("unexpected rev-parse output '{oid}'"),
        });
    }
    Ok(oid)
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validate a caller-supplied full commit OID against the repository:
/// refs and short forms are rejected, never resolved as a fallback.
fn validate_commit_oid(root: &Path, oid: &str) -> Result<String> {
    if !is_full_oid(oid) {
        return Err(GitError::InvalidRef {
            rev: oid.to_string(),
            stderr: "expected a full commit OID (40 or 64 hex digits)".to_string(),
        });
    }
    let resolved = resolve_commit(root, oid)?;
    if !resolved.eq_ignore_ascii_case(oid) {
        return Err(GitError::InvalidRef {
            rev: oid.to_string(),
            stderr: "full OID does not name that commit".to_string(),
        });
    }
    Ok(resolved)
}

pub fn repo_root(dir: &Path) -> Result<PathBuf> {
    let out = run_git(
        dir,
        "rev-parse --show-toplevel",
        &["rev-parse", "--show-toplevel"],
    )?;
    let text = String::from_utf8(out).map_err(|_| GitError::Git {
        operation: "rev-parse --show-toplevel".to_string(),
        stderr: "repository root is not valid UTF-8".to_string(),
    })?;
    Ok(PathBuf::from(text.trim()))
}

/// Collect the tree-to-tree changeset between `base` and `head`.
///
/// `head` defaults to `HEAD`. Git runs in the repository containing `cwd`.
/// Only `.py` paths from the diff are considered; each must be a regular
/// UTF-8 file in the head tree. Any ref, snapshot, decode, or path error
/// yields no changeset and removes the partial scratch snapshot.
pub fn collect(cwd: &Path, base: &str, head: Option<&str>) -> Result<Changeset> {
    let root = repo_root(cwd)?;
    let base_oid = resolve_commit(&root, base)?;
    let head_oid = resolve_commit(&root, head.unwrap_or("HEAD"))?;
    collect_from_oids(&root, base_oid, head_oid)
}

/// Collect the changeset between two explicit resolved commit OIDs.
/// Both ends must be full OIDs naming commits in this repository;
/// `HEAD`, branch names, and short forms are rejected rather than
/// resolved, and the worktree never contributes.
pub fn collect_resolved(cwd: &Path, base_oid: &str, head_oid: &str) -> Result<Changeset> {
    let root = repo_root(cwd)?;
    let base_oid = validate_commit_oid(&root, base_oid)?;
    let head_oid = validate_commit_oid(&root, head_oid)?;
    collect_from_oids(&root, base_oid, head_oid)
}

fn collect_from_oids(root: &Path, base_oid: String, head_oid: String) -> Result<Changeset> {
    let diff = run_git(
        root,
        "diff --name-only",
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--diff-filter=AMT",
            &base_oid,
            &head_oid,
        ],
    )?;

    let mut python_paths: Vec<String> = Vec::new();
    for raw in diff.split(|byte| *byte == 0) {
        if raw.is_empty() || !raw.ends_with(b".py") {
            continue;
        }
        let path = String::from_utf8(raw.to_vec()).map_err(|err| GitError::Utf8Path {
            bytes: err.into_bytes(),
        })?;
        validate_relative_path(&path)?;
        python_paths.push(path);
    }

    let snapshot = Snapshot {
        root: create_scratch_dir()?,
    };

    if python_paths.is_empty() {
        return Ok(Changeset {
            base_oid,
            head_oid,
            files: Vec::new(),
            snapshot,
        });
    }

    let head_entries = head_tree_entries(root, &head_oid)?;

    let mut files = Vec::with_capacity(python_paths.len());
    for path in &python_paths {
        let (mode, blob_oid) = head_entries
            .get(path)
            .ok_or_else(|| GitError::MissingInHead { path: path.clone() })?;
        if mode != "100644" && mode != "100755" {
            return Err(GitError::NonRegularFile {
                path: path.clone(),
                mode: mode.clone(),
            });
        }
        let content_bytes = run_git(root, "cat-file blob", &["cat-file", "blob", blob_oid])?;
        let content = String::from_utf8(content_bytes.clone())
            .map_err(|_| GitError::BlobNotUtf8 { path: path.clone() })?;
        let head_ranges = head_line_ranges(root, &base_oid, &head_oid, path)?;

        let dest = snapshot.path_for(path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, &content_bytes)?;

        files.push(ChangedPythonFile {
            path: path.clone(),
            content,
            head_ranges,
        });
    }

    Ok(Changeset {
        base_oid,
        head_oid,
        files,
        snapshot,
    })
}

/// Collect from the repository containing the current working directory.
pub fn collect_current(base: &str, head: Option<&str>) -> Result<Changeset> {
    let cwd = env::current_dir()?;
    collect(&cwd, base, head)
}

/// What a committed path is in a snapshot tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotBlobKind {
    Regular,
    Symlink,
    Gitlink,
    Tree,
    Other,
}

/// One committed file/stream taken from a resolved commit: its kind
/// and, for a regular blob, its exact bytes. Non-regular entries
/// carry no content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotBlob {
    pub kind: SnapshotBlobKind,
    pub content: Vec<u8>,
}

fn snapshot_entry(
    root: &Path,
    commit_oid: &str,
    path: &str,
) -> Result<Option<(SnapshotBlobKind, String)>> {
    validate_relative_path(path)?;
    let out = run_git(
        root,
        "ls-tree snapshot entry",
        &[
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            commit_oid,
            "--",
            path,
        ],
    )?;
    let mut saw_children = false;
    for record in out.split(|b| *b == 0) {
        if record.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(record);
        let Some((meta, entry_path)) = text.split_once('\t') else {
            continue;
        };
        if entry_path != path {
            saw_children = true;
            continue;
        }
        let mut fields = meta.splitn(3, ' ');
        let (mode, object_type, blob_oid) = (
            fields.next().unwrap_or_default(),
            fields.next().unwrap_or_default(),
            fields.next().unwrap_or_default(),
        );
        let kind = match (mode, object_type) {
            ("100644" | "100755", "blob") => SnapshotBlobKind::Regular,
            ("120000", "blob") => SnapshotBlobKind::Symlink,
            ("160000", "commit") => SnapshotBlobKind::Gitlink,
            ("040000", "tree") => SnapshotBlobKind::Tree,
            _ => SnapshotBlobKind::Other,
        };
        return Ok(Some((kind, blob_oid.to_string())));
    }
    Ok(if saw_children {
        Some((SnapshotBlobKind::Tree, String::new()))
    } else {
        None
    })
}

/// Kind of `path` at `rev` in the repository containing `dir`, read
/// from the resolved commit tree only; the worktree never contributes.
pub fn snapshot_blob_kind(dir: &Path, rev: &str, path: &str) -> Result<Option<SnapshotBlobKind>> {
    let root = repo_root(dir)?;
    let oid = resolve_commit(&root, rev)?;
    Ok(snapshot_entry(&root, &oid, path)?.map(|(kind, _)| kind))
}

/// The committed blob at `path` under `rev`: kind plus exact bytes
/// for a regular blob, nothing else read. `Ok(None)` when absent.
pub fn read_snapshot_blob(dir: &Path, rev: &str, path: &str) -> Result<Option<SnapshotBlob>> {
    let root = repo_root(dir)?;
    let oid = resolve_commit(&root, rev)?;
    read_blob_at(&root, &oid, path)
}

/// The committed blob at `path` under an explicit resolved commit
/// OID: kind plus exact bytes for a regular blob. The OID must be a
/// full commit OID in this repository; refs are never resolved.
/// `Ok(None)` when absent.
pub fn read_snapshot_blob_at_oid(
    dir: &Path,
    commit_oid: &str,
    path: &str,
) -> Result<Option<SnapshotBlob>> {
    let root = repo_root(dir)?;
    let oid = validate_commit_oid(&root, commit_oid)?;
    read_blob_at(&root, &oid, path)
}

fn read_blob_at(root: &Path, oid: &str, path: &str) -> Result<Option<SnapshotBlob>> {
    let Some((kind, blob_oid)) = snapshot_entry(root, oid, path)? else {
        return Ok(None);
    };
    let content = if kind == SnapshotBlobKind::Regular {
        run_git(root, "cat-file blob", &["cat-file", "blob", &blob_oid])?
    } else {
        Vec::new()
    };
    Ok(Some(SnapshotBlob { kind, content }))
}

pub(crate) fn validate_relative_path(path: &str) -> Result<()> {
    let reject = |reason: &'static str| GitError::InvalidPath {
        path: path.to_string(),
        reason,
    };
    if path.is_empty() {
        return Err(reject("empty path"));
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(reject("absolute path"));
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return Err(reject("absolute path"));
    }
    if path.contains('\\') {
        return Err(reject("backslash separator"));
    }
    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(reject("path is not normalized"));
        }
    }
    Ok(())
}

fn head_tree_entries(root: &Path, head_oid: &str) -> Result<BTreeMap<String, (String, String)>> {
    let out = run_git(
        root,
        "ls-tree",
        &["ls-tree", "-r", "-z", "--full-tree", head_oid],
    )?;
    let mut entries = BTreeMap::new();
    for record in out.split(|byte| *byte == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let meta = String::from_utf8_lossy(&record[..tab]).into_owned();
        let mut fields = meta.split_whitespace();
        let (Some(mode), Some(_kind), Some(oid)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(path) = String::from_utf8(record[tab + 1..].to_vec()) else {
            continue;
        };
        entries.insert(path, (mode.to_string(), oid.to_string()));
    }
    Ok(entries)
}

/// Tree entries at an explicit resolved commit OID in the repository
/// containing `dir`, keyed by repository-relative path with
/// `(mode, blob_oid)` values. The OID must be a full commit OID in
/// this repository; refs are never resolved.
pub(crate) fn tree_entries_at_oid(
    root: &Path,
    commit_oid: &str,
) -> Result<BTreeMap<String, (String, String)>> {
    let oid = validate_commit_oid(root, commit_oid)?;
    head_tree_entries(root, &oid)
}

/// Exact bytes of the blob `blob_oid` in the repository at `root`.
/// The OID must be a full hex object name, never a ref or option.
pub(crate) fn read_blob_oid(root: &Path, blob_oid: &str) -> Result<Vec<u8>> {
    if !is_full_oid(blob_oid) {
        return Err(GitError::Git {
            operation: "cat-file blob".to_string(),
            stderr: format!("unexpected blob OID '{blob_oid}'"),
        });
    }
    run_git(root, "cat-file blob", &["cat-file", "blob", blob_oid])
}

fn head_line_ranges(
    root: &Path,
    base_oid: &str,
    head_oid: &str,
    path: &str,
) -> Result<Vec<HeadLineRange>> {
    let literal = format!(":(literal){path}");
    let out = run_git(
        root,
        "diff hunks",
        &[
            "diff",
            "--unified=0",
            "--inter-hunk-context=0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--text",
            "--diff-algorithm=myers",
            "--no-indent-heuristic",
            base_oid,
            head_oid,
            "--",
            &literal,
        ],
    )?;
    let text = String::from_utf8_lossy(&out);
    let mut ranges = Vec::new();
    for line in text.lines() {
        if !line.starts_with("@@ ") {
            continue;
        }
        let range = parse_hunk_header(path, line)?;
        if range.count > 0 {
            ranges.push(range);
        }
    }
    Ok(ranges)
}

pub(crate) fn parse_hunk_header(path: &str, line: &str) -> Result<HeadLineRange> {
    let invalid = || GitError::HunkParse {
        path: path.to_string(),
        line: line.to_string(),
    };
    let mut tokens = line.split_whitespace();
    let _open = tokens.next().ok_or_else(invalid)?;
    let _old = tokens.next().ok_or_else(invalid)?;
    let new_token = tokens.next().ok_or_else(invalid)?;
    let spec = new_token.strip_prefix('+').ok_or_else(invalid)?;
    let (start_str, count_str) = match spec.split_once(',') {
        Some((start, count)) => (start, Some(count)),
        None => (spec, None),
    };
    let start: u32 = start_str.parse().map_err(|_| invalid())?;
    let count: u32 = match count_str {
        Some(text) => text.parse().map_err(|_| invalid())?,
        None => 1,
    };
    Ok(HeadLineRange { start, count })
}

fn create_scratch_dir() -> Result<PathBuf> {
    let base = env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let counter = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!(
            "aw-swe-snapshot-{}-{counter}-{nanos}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(GitError::Io(err)),
        }
    }
    Err(GitError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create a unique snapshot directory",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as IoWrite;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let root = env::temp_dir().join(format!(
                "aw-swe-git-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test repo dir");
            let repo = TestRepo { root };
            repo.git(&["init", "-q", "--initial-branch=main", "."]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) -> Vec<u8> {
            self.git_with_stdin(args, None)
        }

        fn git_with_stdin(&self, args: &[&str], stdin: Option<&[u8]>) -> Vec<u8> {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            cmd.env("GIT_TERMINAL_PROMPT", "0");
            cmd.args(args);
            if stdin.is_some() {
                cmd.stdin(Stdio::piped());
            }
            let mut child = cmd
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn git");
            if let Some(input) = stdin {
                child
                    .stdin
                    .as_mut()
                    .expect("git stdin")
                    .write_all(input)
                    .expect("write git stdin");
            }
            let output = child.wait_with_output().expect("run git");
            assert!(
                output.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        }

        fn write(&self, relative: &str, content: &str) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(dest, content).expect("write test file");
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.head_oid()
        }

        fn head_oid(&self) -> String {
            let out = self.git(&["rev-parse", "HEAD"]);
            String::from_utf8_lossy(&out).trim().to_string()
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn ranges(file: &ChangedPythonFile) -> Vec<(u32, u32)> {
        file.head_ranges
            .iter()
            .map(|range| (range.start, range.count))
            .collect()
    }

    #[test]
    fn default_head_uses_head_commit() {
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        let base = repo.commit("base");
        repo.write("sample.py", "VALUE = 2\n");
        let head = repo.commit("head");

        let changeset = collect(&repo.root, &base, None).expect("collect with default head");
        assert_eq!(changeset.head_oid, head);
        assert_eq!(changeset.files.len(), 1);
        assert_eq!(changeset.files[0].content, "VALUE = 2\n");
        assert_eq!(ranges(&changeset.files[0]), vec![(1, 1)]);
    }

    #[test]
    fn explicit_head_differs_from_head() {
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        let base = repo.commit("base");
        repo.write("sample.py", "VALUE = 2\n");
        let explicit = repo.commit("explicit head");
        repo.write("sample.py", "VALUE = 3\n");
        let _head = repo.commit("later head");

        let changeset = collect(&repo.root, &base, Some(&explicit)).expect("collect explicit head");
        assert_eq!(changeset.head_oid, explicit);
        assert_eq!(changeset.files[0].content, "VALUE = 2\n");
    }

    #[test]
    fn whitespace_path_new_file_and_snapshot_cleanup() {
        let repo = TestRepo::new();
        repo.write("base.txt", "base\n");
        let base = repo.commit("base");
        repo.write("dir with space/new file.py", "VALUE = 2\nEXTRA = 3\n");
        let head = repo.commit("add python file");

        let changeset = collect(&repo.root, &base, Some(&head)).expect("collect new file");
        assert_eq!(changeset.files.len(), 1);
        let file = &changeset.files[0];
        assert_eq!(file.path, "dir with space/new file.py");
        assert_eq!(ranges(file), vec![(1, 2)]);

        let snapshot_root = changeset.snapshot.root().to_path_buf();
        let snapshot_file = changeset.snapshot.path_for(&file.path);
        assert_eq!(
            fs::read_to_string(&snapshot_file).expect("read snapshot file"),
            file.content
        );
        drop(changeset);
        assert!(
            !snapshot_root.exists(),
            "snapshot scratch must be cleaned on drop"
        );
    }

    #[test]
    fn add_modify_and_delete_hunks() {
        let repo = TestRepo::new();
        repo.write("sample.py", "gone = 3\nkeep = 1\nchange = 2\ntail = 9\n");
        let base = repo.commit("base");
        repo.write("sample.py", "keep = 1\nchange = 20\ntail = 9\nadded = 4\n");
        let head = repo.commit("head");

        let changeset = collect(&repo.root, &base, Some(&head)).expect("collect hunks");
        assert_eq!(changeset.files.len(), 1);
        assert_eq!(ranges(&changeset.files[0]), vec![(2, 1), (4, 1)]);
    }

    #[test]
    fn delete_only_change_keeps_file_with_no_added_ranges() {
        let repo = TestRepo::new();
        repo.write("sample.py", "a = 1\nb = 2\nc = 3\n");
        let base = repo.commit("base");
        repo.write("sample.py", "a = 1\nc = 3\n");
        let head = repo.commit("delete a line");

        let changeset = collect(&repo.root, &base, Some(&head)).expect("collect delete-only");
        assert_eq!(changeset.files.len(), 1);
        assert_eq!(changeset.files[0].content, "a = 1\nc = 3\n");
        assert!(changeset.files[0].head_ranges.is_empty());
    }

    #[test]
    fn deleted_and_non_python_files_are_excluded() {
        let repo = TestRepo::new();
        repo.write("gone.py", "VALUE = 1\n");
        repo.write("keep.py", "VALUE = 1\n");
        repo.write("notes.txt", "one\n");
        let base = repo.commit("base");
        fs::remove_file(repo.root.join("gone.py")).expect("delete gone.py");
        repo.write("keep.py", "VALUE = 2\n");
        repo.write("notes.txt", "two\n");
        let head = repo.commit("head");

        let changeset = collect(&repo.root, &base, Some(&head)).expect("collect filtered");
        assert_eq!(changeset.python_paths(), vec!["keep.py"]);
    }

    #[test]
    fn dirty_worktree_state_never_enters_result() {
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        let base = repo.commit("base");
        repo.write("sample.py", "VALUE = 2\n");
        let head = repo.commit("head");

        // Staged, unstaged, and untracked Python state that must be ignored.
        repo.write("sample.py", "VALUE = 99\n");
        repo.git(&["add", "sample.py"]);
        repo.write("sample.py", "VALUE = 100\n");
        repo.write("dirty.py", "VALUE = 100\n");

        let changeset = collect(&repo.root, &base, Some(&head)).expect("collect dirty worktree");
        assert_eq!(changeset.python_paths(), vec!["sample.py"]);
        assert_eq!(changeset.files[0].content, "VALUE = 2\n");
        let snapshot_file = changeset.snapshot.path_for("sample.py");
        assert_eq!(
            fs::read_to_string(snapshot_file).expect("read snapshot file"),
            "VALUE = 2\n"
        );
    }

    #[test]
    fn bad_base_and_bad_head_error() {
        let repo = TestRepo::new();
        repo.write("sample.py", "VALUE = 1\n");
        let base = repo.commit("base");

        let err = collect(&repo.root, "no-such-ref-xyz", None)
            .expect_err("bad base must not produce a changeset");
        assert!(
            matches!(err, GitError::InvalidRef { .. }),
            "unexpected error: {err:?}"
        );

        let err = collect(&repo.root, &base, Some("no-such-head-xyz"))
            .expect_err("bad head must not produce a changeset");
        assert!(
            matches!(err, GitError::InvalidRef { .. }),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn python_symlink_in_head_errors() {
        let repo = TestRepo::new();
        repo.write("base.txt", "base\n");
        let base = repo.commit("base");

        let blob = repo.git_with_stdin(&["hash-object", "-w", "--stdin"], Some(b"target.py\n"));
        let blob_oid = String::from_utf8_lossy(&blob).trim().to_string();
        let cacheinfo = format!("120000,{blob_oid},link.py");
        repo.git(&["update-index", "--add", "--cacheinfo", &cacheinfo]);
        repo.git(&["commit", "-q", "-m", "add symlink"]);
        let head = repo.head_oid();

        let err = collect(&repo.root, &base, Some(&head))
            .expect_err("symlink .py must not produce a changeset");
        assert!(
            matches!(err, GitError::NonRegularFile { ref path, ref mode } if path == "link.py" && mode == "120000"),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn snapshot_reads_commit_blob_and_entry_kinds_not_worktree() {
        let repo = TestRepo::new();
        repo.write(".swe/exceptions.toml", "committed\n");
        repo.write("src/x.py", "VALUE = 1\n");
        let committed = repo.commit("base");
        repo.write(".swe/exceptions.toml", "worktree only\n");

        let blob = read_snapshot_blob(&repo.root, &committed, ".swe/exceptions.toml")
            .expect("read committed blob")
            .expect("blob present");
        assert_eq!(blob.kind, SnapshotBlobKind::Regular);
        assert_eq!(blob.content, b"committed\n");
        assert_eq!(
            snapshot_blob_kind(&repo.root, &committed, "src")
                .expect("directory kind")
                .expect("directory present"),
            SnapshotBlobKind::Tree
        );
        assert_eq!(
            snapshot_blob_kind(&repo.root, &committed, "src/gone.py").expect("absent path"),
            None
        );

        let link_blob = repo.git_with_stdin(&["hash-object", "-w", "--stdin"], Some(b"src/x.py\n"));
        let link_oid = String::from_utf8_lossy(&link_blob).trim().to_string();
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{link_oid},link.py"),
        ]);
        repo.git(&["commit", "-q", "-m", "add symlink"]);
        let head = repo.head_oid();
        assert_eq!(
            snapshot_blob_kind(&repo.root, &head, "link.py")
                .expect("symlink kind")
                .expect("symlink present"),
            SnapshotBlobKind::Symlink
        );
    }
}
