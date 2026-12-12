//! Shared content delta over a resolved base/head pair: for a [`ScopeDiff`],
//! fetch each regular head blob once (exact bytes) plus the head-side spans
//! new relative to the base, so content evaluators share one fetch. Rename/
//! copy pairing is preserved (pure moves add no spans). Only tree objects
//! are read — no checkout/index/worktree, no diff drivers/textconv, no
//! replace refs; symlink/gitlink blobs are never opened. A strange path or
//! object/hunk failure is an error, never a clean or partial set.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io;
use std::path::Path;

use crate::git::{self, GitError, HeadLineRange};
use crate::scope_diff::{ScopeDiff, ScopeEntry, ScopeStatus};

/// What a changed path is in the head tree. Only `Regular` carries content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeContentKind {
    Regular,
    Symlink,
    Gitlink,
    Tree,
    Other,
    /// Absent from the head tree because the change removed it.
    Deleted,
}

impl ChangeContentKind {
    fn from_mode(mode: &str) -> Self {
        match mode {
            "100644" | "100755" => ChangeContentKind::Regular,
            "120000" => ChangeContentKind::Symlink,
            "160000" => ChangeContentKind::Gitlink,
            "040000" => ChangeContentKind::Tree,
            _ => ChangeContentKind::Other,
        }
    }
}

/// One changed path with its head content and newly added spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeContentEntry {
    pub status: ScopeStatus,
    pub score: Option<u16>,
    pub old_path: Option<String>,
    /// Destination (or only) path; the removed path for deletions.
    pub path: String,
    /// Head tree mode; `None` when absent from the head tree (deletion).
    pub head_mode: Option<String>,
    pub kind: ChangeContentKind,
    /// Exact head blob bytes for regular files, empty otherwise.
    /// LF/CRLF/missing-final-newline bytes are preserved verbatim.
    pub content: Vec<u8>,
    /// Head-side spans new relative to the base pairing (the old path
    /// for rename/copy). Empty for pure moves, deletions, non-regular.
    pub new_ranges: Vec<HeadLineRange>,
}

impl ChangeContentEntry {
    pub fn is_regular(&self) -> bool {
        self.kind == ChangeContentKind::Regular
    }
}

/// The content delta between two resolved commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeContent {
    base_oid: String,
    head_oid: String,
    entries: Vec<ChangeContentEntry>,
}

impl ChangeContent {
    pub fn base_oid(&self) -> &str {
        &self.base_oid
    }

    pub fn head_oid(&self) -> &str {
        &self.head_oid
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries in the order the underlying scope diff reported them.
    pub fn entries(&self) -> &[ChangeContentEntry] {
        &self.entries
    }

    /// Entries whose head side is a regular file with fetched content.
    pub fn regular_entries(&self) -> impl Iterator<Item = &ChangeContentEntry> {
        self.entries.iter().filter(|entry| entry.is_regular())
    }

    /// The entry at `path` (destination path; for deletions, the
    /// removed path), if any.
    pub fn get(&self, path: &str) -> Option<&ChangeContentEntry> {
        self.entries.iter().find(|entry| entry.path == path)
    }
}

/// Errors that prevent a complete content delta from being produced.
/// Returning an error is the incomplete signal: callers must not treat
/// any failure here as a clean or empty change set.
#[derive(Debug)]
pub enum ChangeContentError {
    Io(io::Error),
    Git(GitError),
    InvalidPath { path: String, reason: &'static str },
    MissingInHead(String),
    MissingInBase(String),
    HunkParse { path: String, line: String },
}

impl fmt::Display for ChangeContentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChangeContentError::Io(err) => write!(f, "io error: {err}"),
            ChangeContentError::Git(err) => write!(f, "{err}"),
            ChangeContentError::InvalidPath { path, reason } => {
                write!(f, "path '{path}' is not representable: {reason}")
            }
            ChangeContentError::MissingInHead(path) => {
                write!(f, "path '{path}' is missing from the head tree")
            }
            ChangeContentError::MissingInBase(path) => {
                write!(f, "path '{path}' is missing from the base tree")
            }
            ChangeContentError::HunkParse { path, line } => {
                write!(f, "cannot parse diff hunk for '{path}': {line}")
            }
        }
    }
}

impl std::error::Error for ChangeContentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ChangeContentError::Io(err) => Some(err),
            ChangeContentError::Git(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for ChangeContentError {
    fn from(err: io::Error) -> Self {
        ChangeContentError::Io(err)
    }
}

impl From<GitError> for ChangeContentError {
    fn from(err: GitError) -> Self {
        match err {
            GitError::InvalidPath { path, reason } => {
                ChangeContentError::InvalidPath { path, reason }
            }
            other => ChangeContentError::Git(other),
        }
    }
}

pub type Result<T, E = ChangeContentError> = std::result::Result<T, E>;

/// Fetch the content delta for an already-resolved [`ScopeDiff`], using
/// its base/head OIDs as given. Worktree and index never contribute.
pub fn collect(dir: &Path, diff: &ScopeDiff) -> Result<ChangeContent> {
    let root = git::repo_root(dir)?;
    let scope_entries: Vec<ScopeEntry<'_>> = diff.entries().collect();
    let entries = fetch_entries(&root, diff.base_oid(), diff.head_oid(), &scope_entries)?;
    Ok(ChangeContent {
        base_oid: diff.base_oid().to_string(),
        head_oid: diff.head_oid().to_string(),
        entries,
    })
}

fn fetch_entries(
    root: &Path,
    base_oid: &str,
    head_oid: &str,
    scope_entries: &[ScopeEntry<'_>],
) -> Result<Vec<ChangeContentEntry>> {
    // Validate every path up front: a strange path is incomplete,
    // never silently dropped from the set.
    for entry in scope_entries {
        if let Some(old_path) = entry.old_path {
            git::validate_relative_path(old_path)?;
        }
        git::validate_relative_path(entry.path)?;
    }
    if scope_entries.is_empty() {
        return Ok(Vec::new());
    }

    let head_tree = git::tree_entries_at_oid(root, head_oid)?;
    let base_tree = git::tree_entries_at_oid(root, base_oid)?;

    // Each distinct regular head blob is read from Git once, however
    // many destination paths share it (e.g. a pure copy).
    let mut blob_cache: HashMap<String, Vec<u8>> = HashMap::new();
    let mut entries = Vec::with_capacity(scope_entries.len());
    for scope in scope_entries {
        entries.push(fetch_entry(
            root,
            &base_tree,
            &head_tree,
            scope,
            &mut blob_cache,
        )?);
    }
    Ok(entries)
}

fn fetch_entry(
    root: &Path,
    base_tree: &BTreeMap<String, (String, String)>,
    head_tree: &BTreeMap<String, (String, String)>,
    scope: &ScopeEntry<'_>,
    blob_cache: &mut HashMap<String, Vec<u8>>,
) -> Result<ChangeContentEntry> {
    let base_fields = ChangeContentEntry {
        status: scope.status,
        score: scope.score,
        old_path: scope.old_path.map(str::to_string),
        path: scope.path.to_string(),
        head_mode: None,
        kind: ChangeContentKind::Deleted,
        content: Vec::new(),
        new_ranges: Vec::new(),
    };

    if scope.status == ScopeStatus::Deleted {
        return Ok(base_fields);
    }

    let (head_mode, head_blob_oid) = head_tree
        .get(scope.path)
        .ok_or_else(|| ChangeContentError::MissingInHead(scope.path.to_string()))?;
    let kind = ChangeContentKind::from_mode(head_mode);
    let mut entry = ChangeContentEntry {
        head_mode: Some(head_mode.clone()),
        kind,
        ..base_fields
    };
    if kind != ChangeContentKind::Regular {
        // Symlink/gitlink/other blobs are never opened.
        return Ok(entry);
    }

    let content = match blob_cache.get(head_blob_oid) {
        Some(bytes) => bytes.clone(),
        None => {
            let bytes = git::read_blob_oid(root, head_blob_oid)?;
            blob_cache.insert(head_blob_oid.clone(), bytes.clone());
            bytes
        }
    };

    entry.new_ranges = new_ranges_for(root, base_tree, scope, head_blob_oid, &content)?;
    entry.content = content;
    Ok(entry)
}

fn new_ranges_for(
    root: &Path,
    base_tree: &BTreeMap<String, (String, String)>,
    scope: &ScopeEntry<'_>,
    head_blob_oid: &str,
    content: &[u8],
) -> Result<Vec<HeadLineRange>> {
    if scope.status == ScopeStatus::Added {
        return Ok(whole_file_ranges(content));
    }
    let old_path = scope.old_path.unwrap_or(scope.path);
    let (base_mode, base_blob_oid) = base_tree
        .get(old_path)
        .ok_or_else(|| ChangeContentError::MissingInBase(old_path.to_string()))?;
    if ChangeContentKind::from_mode(base_mode) != ChangeContentKind::Regular {
        // The base side held no regular content to diff against (e.g.
        // symlink replaced by a regular file): every head line is new.
        return Ok(whole_file_ranges(content));
    }
    if base_blob_oid == head_blob_oid {
        return Ok(Vec::new());
    }
    blob_new_ranges(root, base_blob_oid, head_blob_oid, scope.path)
}

/// Head-side spans added between two blobs (zero-context; drivers and
/// textconv disabled, replace refs off). Any failure is an error.
fn blob_new_ranges(
    root: &Path,
    base_blob_oid: &str,
    head_blob_oid: &str,
    path: &str,
) -> Result<Vec<HeadLineRange>> {
    if let Some(oid) = [base_blob_oid, head_blob_oid]
        .into_iter()
        .find(|oid| !is_full_oid(oid))
    {
        return Err(ChangeContentError::Git(GitError::Git {
            operation: "diff blobs".to_string(),
            stderr: format!("unexpected blob OID '{oid}'"),
        }));
    }
    let out = git::run_git(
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
            base_blob_oid,
            head_blob_oid,
        ],
    )?;
    parse_hunk_ranges(path, &out)
}

fn parse_hunk_ranges(path: &str, diff_output: &[u8]) -> Result<Vec<HeadLineRange>> {
    let text = String::from_utf8_lossy(diff_output);
    let mut ranges = Vec::new();
    for line in text.lines() {
        if !line.starts_with("@@ ") {
            continue;
        }
        let range = git::parse_hunk_header(path, line).map_err(|err| match err {
            GitError::HunkParse { line, .. } => ChangeContentError::HunkParse {
                path: path.to_string(),
                line,
            },
            other => ChangeContentError::Git(other),
        })?;
        if range.count > 0 {
            ranges.push(range);
        }
    }
    Ok(ranges)
}

/// One range covering every line of `content` (LF or CRLF terminated,
/// with or without a final newline); empty for an empty blob.
fn whole_file_ranges(content: &[u8]) -> Vec<HeadLineRange> {
    let mut lines = content.iter().filter(|byte| **byte == b'\n').count();
    if !content.is_empty() && content.last() != Some(&b'\n') {
        lines += 1;
    }
    if lines == 0 {
        return Vec::new();
    }
    let count = u32::try_from(lines).unwrap_or(u32::MAX);
    vec![HeadLineRange { start: 1, count }]
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scope_diff::collect_trees;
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
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-change-content-test-{}-{counter}-{nanos}",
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
            self.run(args, None)
        }

        fn hash_object(&self, bytes: &[u8]) -> String {
            let out = self.run(&["hash-object", "-w", "--stdin"], Some(bytes));
            String::from_utf8_lossy(&out).trim().to_string()
        }

        fn cacheinfo(&self, mode: &str, oid: &str, path: &str) {
            let spec = format!("{mode},{oid},{path}");
            self.git(&["update-index", "--add", "--cacheinfo", &spec]);
        }

        fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Vec<u8> {
            use std::io::Write as _;
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            cmd.env("GIT_CONFIG_NOSYSTEM", "1").args(args);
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
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        }

        fn write(&self, relative: &str, content: &str) {
            self.write_bytes(relative, content.as_bytes());
        }

        fn write_bytes(&self, relative: &str, content: &[u8]) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(dest, content).expect("write test file");
        }

        fn remove(&self, relative: &str) {
            fs::remove_file(self.root.join(relative)).expect("remove test file");
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.head_oid()
        }

        fn commit_indexed(&self, message: &str) -> String {
            self.git(&["commit", "-q", "-m", message]);
            self.head_oid()
        }

        fn head_oid(&self) -> String {
            let out = self.git(&["rev-parse", "HEAD"]);
            String::from_utf8_lossy(&out).trim().to_string()
        }

        fn remove_blob_object(&self, rev: &str, path: &str) {
            let out = self.git(&["rev-parse", &format!("{rev}:{path}")]);
            let oid = String::from_utf8_lossy(&out).trim().to_string();
            let object = self
                .root
                .join(".git/objects")
                .join(&oid[..2])
                .join(&oid[2..]);
            fs::remove_file(object).expect("remove loose blob object");
        }

        fn content(&self, base: &str, head: &str) -> ChangeContent {
            let diff = collect_trees(&self.root, base, head).expect("collect scope diff");
            collect(&self.root, &diff).expect("collect change content")
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn lines(label: &str, count: usize) -> String {
        (0..count)
            .map(|i| format!("{label} line {i} with enough distinct text\n"))
            .collect()
    }

    fn ranges(entry: &ChangeContentEntry) -> Vec<(u32, u32)> {
        entry
            .new_ranges
            .iter()
            .map(|range| (range.start, range.count))
            .collect()
    }

    fn by_path<'a>(content: &'a ChangeContent, path: &str) -> &'a ChangeContentEntry {
        content
            .get(path)
            .unwrap_or_else(|| panic!("missing entry for {path}: {:?}", content.entries()))
    }

    #[test]
    fn add_modify_rename_copy_preserve_status_mode_and_spans() {
        let repo = TestRepo::new();
        repo.write("modify.txt", "alpha\nbravo\ncharlie\ndelta\n");
        repo.write("gone.txt", "gone\n");
        repo.write("rename-src.txt", &lines("rename", 10));
        repo.write("copy-src.txt", &lines("copy", 10));
        repo.write("copy-edit-src.txt", &lines("copyedit", 10));
        repo.write("rename-edit-src.txt", &lines("moved", 10));
        repo.write("exec.txt", "run = true\n");
        let base = repo.commit("base");

        repo.write(
            "modify.txt",
            "alpha\nbravo changed\ncharlie\ndelta\necho added\n",
        );
        fs::rename(
            repo.root.join("rename-src.txt"),
            repo.root.join("rename-dst.txt"),
        )
        .expect("rename file");
        repo.remove("gone.txt");
        let moved_edit = lines("moved", 10).replace(
            "moved line 4 with enough distinct text\n",
            "moved line 4 edited\n",
        );
        repo.write("rename-edit-dst.txt", &moved_edit);
        repo.remove("rename-edit-src.txt");
        repo.write("copy-dst.txt", &lines("copy", 10));
        let mut copy_edit = lines("copyedit", 10);
        copy_edit.push_str("copyedit extra tail line\n");
        repo.write("copy-dst2.txt", &copy_edit);
        repo.write("added.txt", "one\ntwo\nthree\n");
        repo.write("dir with space/ünïcode.txt", "space\n");
        repo.git(&["add", "-A"]);
        repo.git(&["update-index", "--chmod=+x", "exec.txt"]);
        let head = repo.commit_indexed("head");

        let content = repo.content(&base, &head);

        let added = by_path(&content, "added.txt");
        assert_eq!(added.status, ScopeStatus::Added);
        assert_eq!(added.kind, ChangeContentKind::Regular);
        assert_eq!(added.head_mode.as_deref(), Some("100644"));
        assert_eq!(added.content, b"one\ntwo\nthree\n");
        assert_eq!(ranges(added), vec![(1, 3)]);

        let spaced = by_path(&content, "dir with space/ünïcode.txt");
        assert_eq!(spaced.status, ScopeStatus::Added);
        assert_eq!(spaced.content, b"space\n");

        let modified = by_path(&content, "modify.txt");
        assert_eq!(modified.status, ScopeStatus::Modified);
        assert_eq!(modified.old_path, None);
        assert_eq!(ranges(modified), vec![(2, 1), (5, 1)]);

        let renamed = by_path(&content, "rename-dst.txt");
        assert_eq!(renamed.status, ScopeStatus::Renamed);
        assert_eq!(renamed.old_path.as_deref(), Some("rename-src.txt"));
        assert_eq!(renamed.score, Some(100));
        assert_eq!(renamed.content, lines("rename", 10).as_bytes());
        assert!(renamed.new_ranges.is_empty(), "pure rename adds no lines");

        let copied = by_path(&content, "copy-dst.txt");
        assert_eq!(copied.status, ScopeStatus::Copied);
        assert_eq!(copied.old_path.as_deref(), Some("copy-src.txt"));
        assert_eq!(copied.score, Some(100));
        assert_eq!(copied.content, lines("copy", 10).as_bytes());
        assert!(copied.new_ranges.is_empty(), "pure copy adds no lines");
        // The copy source itself is unchanged and must not appear.
        assert!(content.get("copy-src.txt").is_none());

        let copied_edit = by_path(&content, "copy-dst2.txt");
        assert_eq!(copied_edit.status, ScopeStatus::Copied);
        assert_eq!(copied_edit.old_path.as_deref(), Some("copy-edit-src.txt"));
        assert_eq!(ranges(copied_edit), vec![(11, 1)]);

        let exec = by_path(&content, "exec.txt");
        assert_eq!(exec.status, ScopeStatus::Modified);
        assert_eq!(exec.head_mode.as_deref(), Some("100755"));
        assert_eq!(exec.content, b"run = true\n");
        assert!(exec.new_ranges.is_empty(), "mode-only change adds no lines");

        let moved = by_path(&content, "rename-edit-dst.txt");
        assert_eq!(moved.status, ScopeStatus::Renamed);
        assert_eq!(moved.old_path.as_deref(), Some("rename-edit-src.txt"));
        assert_eq!(ranges(moved), vec![(5, 1)]);
        assert_eq!(moved.content, moved_edit.as_bytes());

        let deleted = by_path(&content, "gone.txt");
        assert_eq!(deleted.status, ScopeStatus::Deleted);
        assert_eq!(deleted.kind, ChangeContentKind::Deleted);
        assert_eq!(deleted.head_mode, None);
        assert!(deleted.content.is_empty() && deleted.new_ranges.is_empty());
    }

    #[test]
    fn crlf_and_missing_final_newline_preserved_exactly() {
        let repo = TestRepo::new();
        repo.write_bytes("tail.txt", b"one\ntwo\nold tail");
        let base = repo.commit("base");

        repo.write_bytes("tail.txt", b"one\ntwo\nnew tail");
        repo.write_bytes("added.txt", b"one\r\ntwo\r\nthree without newline");
        let head = repo.commit("head");

        let content = repo.content(&base, &head);
        let added = by_path(&content, "added.txt");
        assert_eq!(added.content, b"one\r\ntwo\r\nthree without newline");
        assert_eq!(ranges(added), vec![(1, 3)]);

        let tail = by_path(&content, "tail.txt");
        assert_eq!(tail.content, b"one\ntwo\nnew tail");
        assert_eq!(ranges(tail), vec![(3, 1)]);
    }

    #[test]
    fn nonregular_entries_distinguished_and_never_read() {
        let repo = TestRepo::new();
        repo.write("target.txt", "target\n");
        repo.write("file-to-link.txt", "was a file\n");
        repo.git(&["add", "target.txt", "file-to-link.txt"]);
        let link_oid = repo.hash_object(b"target.txt\n");
        repo.cacheinfo("120000", &link_oid, "link-to-file.txt");
        let base = repo.commit_indexed("base");

        // file -> symlink, new symlink, new gitlink, symlink -> regular.
        repo.git(&["rm", "-q", "--cached", "file-to-link.txt"]);
        repo.remove("file-to-link.txt");
        repo.cacheinfo("120000", &link_oid, "file-to-link.txt");
        let other_link_oid = repo.hash_object(b"elsewhere.txt\n");
        repo.cacheinfo("120000", &other_link_oid, "brand-new-link.txt");
        repo.cacheinfo("160000", &base, "vendor/sub");
        repo.git(&["rm", "-q", "--cached", "link-to-file.txt"]);
        repo.write("link-to-file.txt", "now regular\nsecond\n");
        repo.git(&["add", "link-to-file.txt"]);
        let head = repo.commit_indexed("head");

        let content = repo.content(&base, &head);

        let new_link = by_path(&content, "brand-new-link.txt");
        assert_eq!(new_link.status, ScopeStatus::Added);
        assert_eq!(new_link.kind, ChangeContentKind::Symlink);
        assert_eq!(new_link.head_mode.as_deref(), Some("120000"));
        assert!(
            new_link.content.is_empty(),
            "symlink blob must not be opened"
        );
        assert!(new_link.new_ranges.is_empty());

        let gitlink = by_path(&content, "vendor/sub");
        assert_eq!(gitlink.status, ScopeStatus::Added);
        assert_eq!(gitlink.kind, ChangeContentKind::Gitlink);
        assert_eq!(gitlink.head_mode.as_deref(), Some("160000"));
        assert!(gitlink.content.is_empty());

        let type_changed = by_path(&content, "file-to-link.txt");
        assert_eq!(type_changed.status, ScopeStatus::TypeChanged);
        assert_eq!(type_changed.kind, ChangeContentKind::Symlink);
        assert!(type_changed.content.is_empty());

        let now_regular = by_path(&content, "link-to-file.txt");
        assert_eq!(now_regular.status, ScopeStatus::TypeChanged);
        assert_eq!(now_regular.kind, ChangeContentKind::Regular);
        assert_eq!(now_regular.content, b"now regular\nsecond\n");
        assert_eq!(ranges(now_regular), vec![(1, 2)]);
    }

    #[test]
    fn worktree_mutation_does_not_affect_source() {
        let repo = TestRepo::new();
        repo.write("file.txt", "v1\n");
        let base = repo.commit("base");
        repo.write("file.txt", "v2\nline two\n");
        let head = repo.commit("head");

        let diff = collect_trees(&repo.root, &base, &head).expect("collect scope diff");

        repo.write("file.txt", "staged\n");
        repo.git(&["add", "file.txt"]);
        repo.write("file.txt", "unstaged\n");
        repo.write("untracked.txt", "untracked\n");

        let content = collect(&repo.root, &diff).expect("collect change content");
        let entry = by_path(&content, "file.txt");
        assert_eq!(entry.content, b"v2\nline two\n");
        assert_eq!(ranges(entry), vec![(1, 2)]);
        assert!(content.get("untracked.txt").is_none());
    }

    #[test]
    fn strange_paths_and_missing_entries_are_errors_not_clean_sets() {
        let repo = TestRepo::new();
        repo.write("a.txt", "a\n");
        let base = repo.commit("base");
        repo.write("a.txt", "a2\n");
        let head = repo.commit("head");
        let fetch = |entries: &[ScopeEntry<'_>]| fetch_entries(&repo.root, &base, &head, entries);
        let entry = |status, old_path, path| ScopeEntry {
            status,
            score: None,
            old_path,
            path,
        };
        for path in [
            "../escape.txt",
            "/abs.txt",
            "a\\b.txt",
            "a//b.txt",
            "a/./b.txt",
            "",
        ] {
            let entries = [entry(ScopeStatus::Added, None, path)];
            let err = fetch(&entries).expect_err("strange path must be incomplete");
            assert!(
                matches!(err, ChangeContentError::InvalidPath { .. }),
                "path {path:?}"
            );
        }
        let renamed = [entry(
            ScopeStatus::Renamed,
            Some("../escape.txt"),
            "dst.txt",
        )];
        assert!(matches!(
            fetch(&renamed),
            Err(ChangeContentError::InvalidPath { .. })
        ));
        let ghost = [entry(ScopeStatus::Modified, None, "ghost.txt")];
        assert!(matches!(
            fetch(&ghost),
            Err(ChangeContentError::MissingInHead(_))
        ));
    }

    #[test]
    fn missing_blob_objects_are_errors_not_clean_sets() {
        // A missing head blob (fetch) or base blob (span diff) must fail
        // the whole fetch, never yield an entry with empty content.
        for remove_head in [true, false] {
            let repo = TestRepo::new();
            repo.write("file.txt", "v1\n");
            let base = repo.commit("base");
            repo.write("file.txt", "v2\n");
            let head = repo.commit("head");
            let diff = collect_trees(&repo.root, &base, &head).expect("collect scope diff");
            let victim = if remove_head { &head } else { &base };
            repo.remove_blob_object(victim, "file.txt");
            assert!(
                collect(&repo.root, &diff).is_err(),
                "remove_head={remove_head}"
            );
        }
    }

    #[test]
    fn malformed_hunk_header_is_an_error() {
        let err = parse_hunk_ranges("x.txt", b"@@ nonsense @@\n+line\n")
            .expect_err("malformed hunk header must error");
        assert!(
            matches!(err, ChangeContentError::HunkParse { .. }),
            "unexpected error: {err:?}"
        );
        let ranges = parse_hunk_ranges("x.txt", b"@@ -1,2 +1,0 @@\n-a\n-b\n").expect("parse");
        assert!(ranges.is_empty());
    }
}
