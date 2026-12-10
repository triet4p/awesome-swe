//! Scope changed paths between two resolved commits.
//!
//! Tree-to-tree only: staged, unstaged, and untracked worktree state never
//! contributes. Paths are slices of the retained `git diff --name-status -z`
//! output, so exposing them does not allocate per path.

use std::env;
use std::fmt;
use std::io;
use std::ops::Range;
use std::path::Path;
use std::process::{Command, Stdio};

/// Kind of change reported by `git diff --name-status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeStatus {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
    TypeChanged,
}

impl ScopeStatus {
    /// Single-letter code used by Git for this status.
    pub fn code(self) -> char {
        match self {
            ScopeStatus::Added => 'A',
            ScopeStatus::Deleted => 'D',
            ScopeStatus::Modified => 'M',
            ScopeStatus::Renamed => 'R',
            ScopeStatus::Copied => 'C',
            ScopeStatus::TypeChanged => 'T',
        }
    }
}

/// One name-status entry, borrowing its paths from the owning [`ScopeDiff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScopeEntry<'a> {
    pub status: ScopeStatus,
    /// Similarity score for renames/copies (0–100); `None` for other statuses.
    pub score: Option<u16>,
    /// Source path for renames/copies; `None` otherwise.
    pub old_path: Option<&'a str>,
    /// Destination (or only) path. For deletions this is the removed path.
    pub path: &'a str,
}

impl<'a> ScopeEntry<'a> {
    /// Both ends of the entry: source first for rename/copy, otherwise the path.
    pub fn paths(&self) -> impl Iterator<Item = &'a str> + '_ {
        [self.old_path, Some(self.path)].into_iter().flatten()
    }
}

#[derive(Debug, Clone)]
struct EntryMeta {
    status: ScopeStatus,
    score: Option<u16>,
    old_path: Option<Range<usize>>,
    path: Range<usize>,
}

/// Changed paths between two resolved commits, with paths borrowed from the
/// retained raw name-status output.
#[derive(Debug)]
pub struct ScopeDiff {
    base_oid: String,
    head_oid: String,
    raw: Vec<u8>,
    entries: Vec<EntryMeta>,
}

impl ScopeDiff {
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

    /// Entries in the order Git reported them.
    pub fn entries(&self) -> impl Iterator<Item = ScopeEntry<'_>> + '_ {
        self.entries.iter().map(|meta| ScopeEntry {
            status: meta.status,
            score: meta.score,
            old_path: meta.old_path.as_ref().map(|range| self.slice(range)),
            path: self.slice(&meta.path),
        })
    }

    /// Every path in the diff, including both ends of rename/copy entries.
    pub fn paths(&self) -> impl Iterator<Item = &str> + '_ {
        self.entries()
            .flat_map(|entry| [entry.old_path, Some(entry.path)].into_iter().flatten())
    }

    fn slice(&self, range: &Range<usize>) -> &str {
        // Path ranges are validated as UTF-8 while parsing.
        std::str::from_utf8(&self.raw[range.clone()])
            .expect("path ranges validated as UTF-8 during parsing")
    }
}

/// Errors that prevent a scope diff from being produced.
#[derive(Debug)]
pub enum ScopeDiffError {
    Io(io::Error),
    /// The base rev does not resolve to a commit.
    UnresolvableBase {
        rev: String,
        stderr: String,
    },
    /// The head rev does not resolve to a commit.
    UnresolvableHead {
        rev: String,
        stderr: String,
    },
    /// The resolved base is not an ancestor of (merge-base with) the head.
    NotMergeBase {
        base_oid: String,
        head_oid: String,
    },
    Git {
        operation: &'static str,
        stderr: String,
    },
    MalformedOutput {
        detail: String,
    },
    InvalidPath {
        path: String,
        reason: &'static str,
    },
}

impl fmt::Display for ScopeDiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScopeDiffError::Io(err) => write!(f, "io error: {err}"),
            ScopeDiffError::UnresolvableBase { rev, stderr } => {
                write!(
                    f,
                    "cannot resolve base '{rev}' to a commit: {}",
                    stderr.trim()
                )
            }
            ScopeDiffError::UnresolvableHead { rev, stderr } => {
                write!(
                    f,
                    "cannot resolve head '{rev}' to a commit: {}",
                    stderr.trim()
                )
            }
            ScopeDiffError::NotMergeBase { base_oid, head_oid } => write!(
                f,
                "base {base_oid} is not a merge-base ancestor of head {head_oid}"
            ),
            ScopeDiffError::Git { operation, stderr } => {
                write!(f, "git {operation} failed: {}", stderr.trim())
            }
            ScopeDiffError::MalformedOutput { detail } => {
                write!(f, "malformed git name-status output: {detail}")
            }
            ScopeDiffError::InvalidPath { path, reason } => {
                write!(f, "path '{path}' is not representable: {reason}")
            }
        }
    }
}

impl std::error::Error for ScopeDiffError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ScopeDiffError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for ScopeDiffError {
    fn from(err: io::Error) -> Self {
        ScopeDiffError::Io(err)
    }
}

pub type Result<T, E = ScopeDiffError> = std::result::Result<T, E>;

/// Collect scope changed paths from `base` to `head` in the repository
/// containing `cwd`.
///
/// Both revs are resolved to commits first. The resolved base must be an
/// ancestor of the resolved head — equivalently, it must be their merge-base;
/// otherwise [`ScopeDiffError::NotMergeBase`] is returned and the base is
/// never silently replaced. The diff itself runs tree-to-tree between the
/// two resolved commits with rename/copy detection, so worktree state
/// (staged, unstaged, untracked) cannot affect the result. A gitlink appears
/// as a single path and is never recursed into.
pub fn collect(cwd: &Path, base: &str, head: &str) -> Result<ScopeDiff> {
    let root = crate::git::repo_root(cwd).map_err(|err| match err {
        crate::git::GitError::Io(io) => ScopeDiffError::Io(io),
        other => ScopeDiffError::Git {
            operation: "rev-parse --show-toplevel",
            stderr: other.to_string(),
        },
    })?;
    let base_oid = resolve(&root, base, true)?;
    let head_oid = resolve(&root, head, false)?;

    let ancestor = git_command(&root)
        .args(["merge-base", "--is-ancestor", &base_oid, &head_oid])
        .output()?;
    match ancestor.status.code() {
        Some(0) => {}
        Some(1) => {
            return Err(ScopeDiffError::NotMergeBase { base_oid, head_oid });
        }
        _ => {
            return Err(ScopeDiffError::Git {
                operation: "merge-base --is-ancestor",
                stderr: String::from_utf8_lossy(&ancestor.stderr).into_owned(),
            });
        }
    }
    // After the ancestor check above, the merge-base is exactly `base_oid`,
    // so the three-dot range cannot silently substitute a different base.
    let range = format!("{base_oid}...{head_oid}");
    let raw = run_git(
        &root,
        "diff --name-status",
        &[
            "diff",
            "--name-status",
            "-z",
            "-M",
            "-C",
            "--find-copies-harder",
            "--no-ext-diff",
            "--no-textconv",
            &range,
            "--",
        ],
    )?;
    let entries = parse_entries(&raw)?;
    Ok(ScopeDiff {
        base_oid,
        head_oid,
        raw,
        entries,
    })
}

/// Collect from the repository containing the current working directory.
pub fn collect_current(base: &str, head: &str) -> Result<ScopeDiff> {
    let cwd = env::current_dir()?;
    collect(&cwd, base, head)
}

/// Collect changed paths directly between two already-resolved
/// commit OIDs, with the same rename/copy detection as [`collect`]
/// but no ancestor condition and no rev resolution: the caller
/// supplies a resolved commit pair and the two trees are compared
/// as given.
pub fn collect_trees(cwd: &Path, base_oid: &str, head_oid: &str) -> Result<ScopeDiff> {
    let root = crate::git::repo_root(cwd).map_err(|err| match err {
        crate::git::GitError::Io(io) => ScopeDiffError::Io(io),
        other => ScopeDiffError::Git {
            operation: "rev-parse --show-toplevel",
            stderr: other.to_string(),
        },
    })?;
    let raw = run_git(
        &root,
        "diff --name-status",
        &[
            "diff",
            "--name-status",
            "-z",
            "-M",
            "-C",
            "--find-copies-harder",
            "--no-ext-diff",
            "--no-textconv",
            base_oid,
            head_oid,
            "--",
        ],
    )?;
    let entries = parse_entries(&raw)?;
    Ok(ScopeDiff {
        base_oid: base_oid.to_string(),
        head_oid: head_oid.to_string(),
        raw,
        entries,
    })
}

fn resolve(dir: &Path, rev: &str, is_base: bool) -> Result<String> {
    crate::git::resolve_commit(dir, rev).map_err(|err| match err {
        crate::git::GitError::Io(io) => ScopeDiffError::Io(io),
        other => {
            let stderr = other.to_string();
            if is_base {
                ScopeDiffError::UnresolvableBase {
                    rev: rev.to_string(),
                    stderr,
                }
            } else {
                ScopeDiffError::UnresolvableHead {
                    rev: rev.to_string(),
                    stderr,
                }
            }
        }
    })
}

// Keep ambient Git environment/config (which could redirect the repository or
// index) out of every invocation, matching the isolation used for the
// changeset flow.
fn git_command(dir: &Path) -> Command {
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
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdin(Stdio::null());
    cmd
}

fn run_git(dir: &Path, operation: &'static str, args: &[&str]) -> Result<Vec<u8>> {
    let output = git_command(dir).args(args).output()?;
    if !output.status.success() {
        return Err(ScopeDiffError::Git {
            operation,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(output.stdout)
}

fn malformed(detail: &str) -> ScopeDiffError {
    ScopeDiffError::MalformedOutput {
        detail: detail.to_string(),
    }
}

fn parse_status(token: &[u8]) -> Result<(ScopeStatus, Option<u16>)> {
    let plain = |status: ScopeStatus| {
        if token.len() == 1 {
            Ok((status, None))
        } else {
            Err(malformed("unexpected suffix on status token"))
        }
    };
    match token[0] {
        b'A' => plain(ScopeStatus::Added),
        b'D' => plain(ScopeStatus::Deleted),
        b'M' => plain(ScopeStatus::Modified),
        b'T' => plain(ScopeStatus::TypeChanged),
        b'R' | b'C' => {
            let status = if token[0] == b'R' {
                ScopeStatus::Renamed
            } else {
                ScopeStatus::Copied
            };
            let digits = std::str::from_utf8(&token[1..])
                .map_err(|_| malformed("rename/copy score is not text"))?;
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(malformed("rename/copy score is missing or not numeric"));
            }
            let score: u16 = digits
                .parse()
                .map_err(|_| malformed("rename/copy score out of range"))?;
            if score > 100 {
                return Err(malformed("rename/copy score above 100"));
            }
            Ok((status, Some(score)))
        }
        _ => Err(malformed("unknown name-status code")),
    }
}

fn parse_entries(raw: &[u8]) -> Result<Vec<EntryMeta>> {
    // Token ranges split on NUL; ranges index into `raw` so paths stay
    // zero-copy slices of the retained output.
    let mut tokens: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    for (index, byte) in raw.iter().enumerate() {
        if *byte == 0 {
            tokens.push(start..index);
            start = index + 1;
        }
    }
    if start != raw.len() {
        return Err(malformed("output is not NUL-terminated"));
    }

    let mut entries = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let status_token = &raw[tokens[i].clone()];
        i += 1;
        if status_token.is_empty() {
            return Err(malformed("empty status token"));
        }
        let (status, score) = parse_status(status_token)?;
        let (old_path, path) = match status {
            ScopeStatus::Renamed | ScopeStatus::Copied => {
                let old = tokens
                    .get(i)
                    .cloned()
                    .ok_or_else(|| malformed("missing source path for rename/copy"))?;
                let new = tokens
                    .get(i + 1)
                    .cloned()
                    .ok_or_else(|| malformed("missing destination path for rename/copy"))?;
                i += 2;
                (Some(old), new)
            }
            _ => {
                let only = tokens
                    .get(i)
                    .cloned()
                    .ok_or_else(|| malformed("missing path for entry"))?;
                i += 1;
                (None, only)
            }
        };
        if let Some(old) = &old_path {
            checked_path(raw, old)?;
        }
        checked_path(raw, &path)?;
        entries.push(EntryMeta {
            status,
            score,
            old_path,
            path,
        });
    }
    Ok(entries)
}

fn checked_path(raw: &[u8], range: &Range<usize>) -> Result<()> {
    let bytes = &raw[range.clone()];
    let path = std::str::from_utf8(bytes).map_err(|_| ScopeDiffError::InvalidPath {
        path: String::from_utf8_lossy(bytes).into_owned(),
        reason: "path is not valid UTF-8",
    })?;
    validate_relative_path(path)
}

fn validate_relative_path(path: &str) -> Result<()> {
    let reject = |reason: &'static str| ScopeDiffError::InvalidPath {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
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
            let root = env::temp_dir().join(format!(
                "aw-swe-scope-diff-test-{}-{counter}-{nanos}",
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
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            cmd.env("GIT_CONFIG_NOSYSTEM", "1");
            cmd.env("GIT_TERMINAL_PROMPT", "0");
            cmd.args(args);
            let output = cmd.output().expect("run git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        }

        fn write(&self, relative: &str, content: &str) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(&dest, content).expect("write test file");
        }

        fn remove(&self, relative: &str) {
            fs::remove_file(self.root.join(relative)).expect("remove test file");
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

    fn body(label: &str) -> String {
        (0..24)
            .map(|i| format!("{label} line {i} repeated payload text\n"))
            .collect()
    }

    type Summary = (ScopeStatus, Option<u16>, Option<String>, String);

    fn summary(diff: &ScopeDiff) -> Vec<Summary> {
        diff.entries()
            .map(|e| {
                (
                    e.status,
                    e.score,
                    e.old_path.map(str::to_string),
                    e.path.to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn add_delete_rename_copy_and_special_names() {
        let repo = TestRepo::new();
        let rename_body = body("rename");
        let copy_body = body("copy");
        repo.write("modify.txt", &body("before"));
        repo.write("rename-src.txt", &rename_body);
        repo.write("copy-src.txt", &copy_body);
        repo.write("delete-me.txt", "delete\n");
        repo.write("keep.txt", "keep\n");
        let base = repo.commit("base");

        repo.write("modify.txt", &body("after"));
        repo.remove("rename-src.txt");
        repo.write("rename-dst.txt", &rename_body);
        repo.write("copy-dst.txt", &copy_body);
        repo.remove("delete-me.txt");
        repo.write("added with spaces.txt", "new\n");
        repo.write("ünïcode-文件.txt", "new\n");
        let head = repo.commit("head");

        let diff = collect(&repo.root, &base, &head).expect("collect scope diff");
        assert_eq!(diff.base_oid(), base);
        assert_eq!(diff.head_oid(), head);
        let entries = summary(&diff);
        assert_eq!(entries.len(), 6, "{entries:?}");
        assert!(entries.contains(&(ScopeStatus::Modified, None, None, "modify.txt".into())));
        assert!(entries.contains(&(ScopeStatus::Deleted, None, None, "delete-me.txt".into())));
        assert!(entries.contains(&(
            ScopeStatus::Added,
            None,
            None,
            "added with spaces.txt".into()
        )));
        assert!(entries.contains(&(ScopeStatus::Added, None, None, "ünïcode-文件.txt".into())));
        let renamed = entries
            .iter()
            .find(|e| e.0 == ScopeStatus::Renamed)
            .expect("rename entry");
        assert_eq!(renamed.2.as_deref(), Some("rename-src.txt"));
        assert_eq!(renamed.3, "rename-dst.txt");
        assert!(renamed.1.is_some_and(|score| score > 0));
        let copied = entries
            .iter()
            .find(|e| e.0 == ScopeStatus::Copied)
            .expect("copy entry");
        assert_eq!(copied.2.as_deref(), Some("copy-src.txt"));
        assert_eq!(copied.3, "copy-dst.txt");

        let paths: Vec<&str> = diff.paths().collect();
        for expected in [
            "rename-src.txt",
            "rename-dst.txt",
            "copy-src.txt",
            "copy-dst.txt",
            "delete-me.txt",
        ] {
            assert!(
                paths.contains(&expected),
                "paths missing {expected}: {paths:?}"
            );
        }
        assert!(!paths.contains(&"keep.txt"));
    }

    #[test]
    fn gitlink_is_one_path_and_dirty_worktree_is_ignored() {
        let repo = TestRepo::new();
        repo.write("file.txt", "v1\n");
        repo.write("settings.toml", "key = 1\n");
        let base = repo.commit("base");

        repo.write("file.txt", "v2\n");
        repo.write("settings.toml", "key = 2\n");
        repo.git(&["add", "file.txt", "settings.toml"]);
        let cacheinfo = format!("160000,{base},vendor/sub");
        repo.git(&["update-index", "--add", "--cacheinfo", &cacheinfo]);
        repo.git(&["commit", "-q", "-m", "head"]);
        let head = repo.head_oid();

        let clean = collect(&repo.root, &base, &head).expect("collect clean diff");
        let clean_summary = summary(&clean);
        assert!(clean_summary.contains(&(ScopeStatus::Added, None, None, "vendor/sub".into())));
        assert!(clean_summary.contains(&(
            ScopeStatus::Modified,
            None,
            None,
            "settings.toml".into()
        )));
        assert_eq!(
            clean
                .paths()
                .filter(|p| p.starts_with("vendor/sub"))
                .count(),
            1,
            "gitlink must be exactly one path"
        );
        assert!(
            collect(&repo.root, &base, &base)
                .expect("empty diff")
                .is_empty()
        );

        repo.write("file.txt", "unstaged\n");
        repo.write("staged-only.txt", "staged\n");
        repo.git(&["add", "staged-only.txt"]);
        repo.write("untracked.txt", "untracked\n");

        let dirty = collect(&repo.root, &base, &head).expect("collect dirty diff");
        assert_eq!(summary(&dirty), clean_summary);
        assert!(!dirty.paths().any(|p| p == "staged-only.txt"));
        assert!(!dirty.paths().any(|p| p == "untracked.txt"));
    }

    #[test]
    fn unresolvable_and_non_merge_base_are_distinct_errors() {
        let repo = TestRepo::new();
        repo.write("a.txt", "a\n");
        let base = repo.commit("base");
        repo.write("a.txt", "a2\n");
        let head = repo.commit("head");

        repo.git(&["checkout", "-q", "-b", "side"]);
        repo.write("side.txt", "side\n");
        let side = repo.commit("side");
        repo.git(&["checkout", "-q", "main"]);
        assert_eq!(repo.head_oid(), head);

        let err = collect(&repo.root, &side, &head).expect_err("non-ancestor base");
        match err {
            ScopeDiffError::NotMergeBase {
                base_oid,
                head_oid: got,
            } => {
                assert_eq!(base_oid, side);
                assert_eq!(got, head);
            }
            other => panic!("expected NotMergeBase, got {other:?}"),
        }

        let err = collect(&repo.root, "no-such-ref-xyz", &head).expect_err("bad base");
        match err {
            ScopeDiffError::UnresolvableBase { rev, .. } => assert_eq!(rev, "no-such-ref-xyz"),
            other => panic!("expected UnresolvableBase, got {other:?}"),
        }

        let err = collect(&repo.root, &base, "no-such-head-xyz").expect_err("bad head");
        match err {
            ScopeDiffError::UnresolvableHead { rev, .. } => {
                assert_eq!(rev, "no-such-head-xyz")
            }
            other => panic!("expected UnresolvableHead, got {other:?}"),
        }
    }

    #[test]
    fn malformed_name_status_output_errors() {
        assert!(parse_entries(b"A\0unterminated").is_err());
        assert!(parse_entries(b"Z\0path.txt\0").is_err());
        assert!(parse_entries(b"R\0old.txt\0new.txt\0").is_err());
        assert!(parse_entries(b"A\0\0").is_err());
        assert!(matches!(
            parse_entries(b"M\0../escape.txt\0"),
            Err(ScopeDiffError::InvalidPath { .. })
        ));
    }
}
