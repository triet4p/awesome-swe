//! Per-commit added-line counts over a resolved base/head pair.
//!
//! Every commit reachable from the head but not from the base
//! (`base..head`, including side-branch commits) is enumerated
//! exactly once. Each commit is compared against its first parent —
//! a root commit against the empty tree — with
//! `git diff --numstat -z`, and only added text lines are summed:
//! deletions never count, a rename/copy pair contributes its added
//! lines once, and a binary entry (`-`) is never converted to a
//! number. History or object failures are errors, never an empty
//! or partial result. Worktree and index state never contribute.

use std::fmt;
use std::io;
use std::path::Path;

use crate::git::{self, GitError};

/// Added-line count for one commit in the range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitStat {
    /// Full commit OID.
    pub oid: String,
    /// First parent OID; `None` for a root commit.
    pub first_parent: Option<String>,
    /// Text lines added relative to the first parent (or the empty
    /// tree for a root). Binary entries contribute nothing.
    pub added_lines: u64,
}

/// Per-commit statistics for every commit in `base..head`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitStats {
    base_oid: String,
    head_oid: String,
    commits: Vec<CommitStat>,
}

impl CommitStats {
    pub fn base_oid(&self) -> &str {
        &self.base_oid
    }

    pub fn head_oid(&self) -> &str {
        &self.head_oid
    }

    /// Statistics in history order (topological, oldest first).
    pub fn commits(&self) -> &[CommitStat] {
        &self.commits
    }

    pub fn len(&self) -> usize {
        self.commits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commits.is_empty()
    }

    /// The statistic for `oid`, if that commit is in the range.
    pub fn get(&self, oid: &str) -> Option<&CommitStat> {
        self.commits.iter().find(|stat| stat.oid == oid)
    }
}

/// Errors that prevent a complete per-commit measurement.
/// Returning an error is the incomplete signal: callers must not
/// treat any failure here as a clean or empty history.
#[derive(Debug)]
pub enum CommitStatsError {
    Io(io::Error),
    Git(GitError),
    /// The base does not resolve to a commit given as a full OID.
    UnresolvableBase {
        rev: String,
        stderr: String,
    },
    /// The head does not resolve to a commit given as a full OID.
    UnresolvableHead {
        rev: String,
        stderr: String,
    },
    MalformedOutput {
        detail: String,
    },
}

impl fmt::Display for CommitStatsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommitStatsError::Io(err) => write!(f, "io error: {err}"),
            CommitStatsError::Git(err) => write!(f, "{err}"),
            CommitStatsError::UnresolvableBase { rev, stderr } => {
                write!(
                    f,
                    "cannot resolve base '{rev}' to a commit: {}",
                    stderr.trim()
                )
            }
            CommitStatsError::UnresolvableHead { rev, stderr } => {
                write!(
                    f,
                    "cannot resolve head '{rev}' to a commit: {}",
                    stderr.trim()
                )
            }
            CommitStatsError::MalformedOutput { detail } => {
                write!(f, "malformed git output: {detail}")
            }
        }
    }
}

impl std::error::Error for CommitStatsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CommitStatsError::Io(err) => Some(err),
            CommitStatsError::Git(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for CommitStatsError {
    fn from(err: io::Error) -> Self {
        CommitStatsError::Io(err)
    }
}

impl From<GitError> for CommitStatsError {
    fn from(err: GitError) -> Self {
        CommitStatsError::Git(err)
    }
}

pub type Result<T, E = CommitStatsError> = std::result::Result<T, E>;

/// Measure every commit in `base_oid..head_oid`, each exactly once,
/// by its added text lines against its first parent (the empty
/// tree for a root).
///
/// Both ends must be full OIDs naming commits in the repository
/// containing `dir`; refs and short forms are rejected rather than
/// resolved, and an unresolvable or missing history is an error.
/// An empty range (`base_oid == head_oid`) yields no commits.
pub fn collect(dir: &Path, base_oid: &str, head_oid: &str) -> Result<CommitStats> {
    let root = git::repo_root(dir)?;
    let base_oid = resolve_full_oid(&root, base_oid, true)?;
    let head_oid = resolve_full_oid(&root, head_oid, false)?;
    let range = format!("{base_oid}..{head_oid}");
    let raw = git::run_git(
        &root,
        "rev-list --parents",
        &["rev-list", "--parents", "--topo-order", "--reverse", &range],
    )?;
    let mut commits = Vec::new();
    for (oid, first_parent) in parse_rev_list(&raw)? {
        let added_lines = added_lines(&root, &oid, first_parent.as_deref())?;
        commits.push(CommitStat {
            oid,
            first_parent,
            added_lines,
        });
    }
    Ok(CommitStats {
        base_oid,
        head_oid,
        commits,
    })
}

fn resolve_full_oid(root: &Path, rev: &str, is_base: bool) -> Result<String> {
    let unresolvable = |stderr: String| {
        if is_base {
            CommitStatsError::UnresolvableBase {
                rev: rev.to_string(),
                stderr,
            }
        } else {
            CommitStatsError::UnresolvableHead {
                rev: rev.to_string(),
                stderr,
            }
        }
    };
    if !is_full_oid(rev) {
        return Err(unresolvable(
            "expected a full commit OID (40 or 64 hex digits)".to_string(),
        ));
    }
    match git::resolve_commit(root, rev) {
        Ok(oid) if oid.eq_ignore_ascii_case(rev) => Ok(oid),
        Ok(_) => Err(unresolvable(
            "full OID does not name that commit".to_string(),
        )),
        Err(GitError::Io(err)) => Err(CommitStatsError::Io(err)),
        Err(other) => Err(unresolvable(other.to_string())),
    }
}

/// `(commit, first parent)` pairs from `git rev-list --parents`
/// output, one line per commit. A root lists no parents.
fn parse_rev_list(raw: &[u8]) -> Result<Vec<(String, Option<String>)>> {
    let text = std::str::from_utf8(raw).map_err(|_| malformed("rev-list output is not UTF-8"))?;
    let mut commits = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(oid) = fields.next() else {
            continue;
        };
        if !is_full_oid(oid) {
            return Err(malformed("rev-list line does not start with a full OID"));
        }
        let parents: Vec<&str> = fields.collect();
        if parents.iter().any(|parent| !is_full_oid(parent)) {
            return Err(malformed("rev-list parent is not a full OID"));
        }
        let first_parent = parents.first().map(|parent| parent.to_string());
        commits.push((oid.to_string(), first_parent));
    }
    Ok(commits)
}

/// Added text lines of `oid` against `first_parent`, or against the
/// empty tree when `first_parent` is `None` (a root commit).
fn added_lines(root: &Path, oid: &str, first_parent: Option<&str>) -> Result<u64> {
    let args: Vec<&str> = match first_parent {
        Some(parent) => vec![
            "diff",
            "--numstat",
            "-z",
            "-M",
            "-C",
            "--find-copies-harder",
            "--no-ext-diff",
            "--no-textconv",
            parent,
            oid,
            "--",
        ],
        None => vec![
            "diff-tree",
            "--root",
            "--numstat",
            "-z",
            "-r",
            "-M",
            "-C",
            "--find-copies-harder",
            "--no-ext-diff",
            "--no-textconv",
            "--no-commit-id",
            oid,
        ],
    };
    let raw = git::run_git(root, "diff --numstat", &args)?;
    parse_numstat_added(&raw)
}

/// Sum the added column of `git diff --numstat -z` output.
///
/// Each record is `<added>\t<deleted>\t<path>` NUL-terminated; a
/// rename/copy record leaves the path field empty and follows it
/// with source and destination fields, so the pair is consumed as
/// one record. A `-` added token marks a binary entry and stays
/// non-numeric. Paths are never decoded, so any path bytes —
/// whitespace, tabs, non-UTF-8 — are safe.
fn parse_numstat_added(raw: &[u8]) -> Result<u64> {
    let fields: Vec<&[u8]> = raw.split(|byte| *byte == 0).collect();
    let mut total: u64 = 0;
    let mut index = 0;
    while index < fields.len() {
        let field = fields[index];
        index += 1;
        if field.is_empty() {
            // Only the terminator after the last record is empty.
            if index == fields.len() {
                break;
            }
            return Err(malformed("empty numstat record"));
        }
        let mut columns = field.splitn(3, |byte| *byte == b'\t');
        let added = columns.next().expect("first numstat column");
        let deleted = columns.next().ok_or_else(|| malformed("numstat record"))?;
        let path = columns.next().ok_or_else(|| malformed("numstat record"))?;
        parse_count(deleted)?;
        if path.is_empty() {
            // Rename/copy: source and destination fields follow.
            // Both must be present and non-empty; the empty field
            // after the final terminator is not a path.
            let pair_ok = index + 1 < fields.len()
                && !fields[index].is_empty()
                && !fields[index + 1].is_empty();
            if !pair_ok {
                return Err(malformed("rename/copy record without both paths"));
            }
            index += 2;
        }
        let Some(added) = parse_count(added)? else {
            continue;
        };
        total = total
            .checked_add(added)
            .ok_or_else(|| malformed("added-line total overflow"))?;
    }
    Ok(total)
}

/// Parse one numstat count column: `-` (binary) yields `None` and
/// is never converted to a number; anything else must be a plain
/// unsigned count.
fn parse_count(token: &[u8]) -> Result<Option<u64>> {
    if token == b"-" {
        return Ok(None);
    }
    let text = std::str::from_utf8(token).map_err(|_| malformed("numstat count is not UTF-8"))?;
    text.parse::<u64>()
        .map(Some)
        .map_err(|_| malformed("numstat count is not a number"))
}

fn malformed(detail: &str) -> CommitStatsError {
    CommitStatsError::MalformedOutput {
        detail: detail.to_string(),
    }
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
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
                "aw-swe-commit-stats-test-{}-{counter}-{nanos}",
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
            cmd.env("GIT_CONFIG_NOSYSTEM", "1")
                .stdin(Stdio::null())
                .args(args);
            let output = cmd.output().expect("run git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        }

        fn write(&self, relative: &str, content: impl AsRef<str>) {
            self.write_bytes(relative, content.as_ref().as_bytes());
        }

        fn write_bytes(&self, relative: &str, content: &[u8]) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(dest, content).expect("write test file");
        }

        fn commit_all(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.head_oid()
        }

        fn head_oid(&self) -> String {
            let out = self.git(&["rev-parse", "HEAD"]);
            String::from_utf8_lossy(&out).trim().to_string()
        }

        fn stats(&self, base: &str, head: &str) -> CommitStats {
            collect(&self.root, base, head).expect("collect commit stats")
        }

        fn added(&self, stats: &CommitStats, oid: &str) -> u64 {
            stats
                .get(oid)
                .unwrap_or_else(|| panic!("{oid} missing from stats"))
                .added_lines
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn lines(count: usize, prefix: &str) -> String {
        let mut text = String::new();
        for index in 0..count {
            text.push_str(&format!("{prefix}-{index}\n"));
        }
        text
    }

    #[test]
    fn linear_history_counts_added_only_and_ignores_worktree() {
        let repo = TestRepo::new();
        repo.write("file.txt", lines(10, "base"));
        let base = repo.commit_all("base");
        repo.write("file.txt", lines(13, "next"));
        let second = repo.commit_all("grow by 3, rewrite rest");
        repo.write("file.txt", lines(13, "next"));
        repo.write("other.txt", lines(2, "other"));
        let third = repo.commit_all("add other");
        // Dirty worktree state must not change the measurement.
        repo.write("file.txt", lines(500, "dirty"));

        let stats = repo.stats(&base, &third);
        assert_eq!(stats.base_oid(), base);
        assert_eq!(stats.head_oid(), third);
        assert_eq!(stats.len(), 2);
        // Full rewrite: every line differs, so all 13 count as added;
        // deletions of the old 10 never subtract.
        assert_eq!(repo.added(&stats, &second), 13);
        assert_eq!(repo.added(&stats, &third), 2);
        assert_eq!(
            stats.get(&second).expect("second").first_parent.as_deref(),
            Some(base.as_str())
        );
        assert_eq!(
            stats.get(&third).expect("third").first_parent.as_deref(),
            Some(second.as_str())
        );
        // An empty range measures nothing.
        assert!(repo.stats(&third, &third).is_empty());
    }

    #[test]
    fn deletion_only_commit_adds_nothing() {
        let repo = TestRepo::new();
        repo.write("file.txt", lines(10, "base"));
        let base = repo.commit_all("base");
        fs::remove_file(repo.root.join("file.txt")).expect("remove file");
        let deletion = repo.commit_all("delete");

        let stats = repo.stats(&base, &deletion);
        assert_eq!(repo.added(&stats, &deletion), 0);
    }

    #[test]
    fn root_commit_is_measured_against_the_empty_tree() {
        let repo = TestRepo::new();
        repo.write("root.txt", lines(7, "root"));
        let root = repo.commit_all("root");
        repo.write("root.txt", lines(9, "root"));
        let child = repo.commit_all("grow");
        // An unrelated orphan root acts as base so the range
        // includes the first root: reachable from head, not base.
        repo.git(&["switch", "--orphan", "other"]);
        repo.write("other.txt", lines(3, "other"));
        let other_root = repo.commit_all("other root");
        repo.git(&["switch", "main"]);

        let stats = repo.stats(&other_root, &child);
        assert_eq!(stats.len(), 2);
        let root_stat = stats.get(&root).expect("root measured");
        assert_eq!(root_stat.first_parent, None);
        assert_eq!(root_stat.added_lines, 7);
        // The child rewrote its file: 9 lines present, all differ
        // from the first 7 by suffix sharing only at the end; every
        // emitted line counts against the parent text.
        assert_eq!(repo.added(&stats, &child), 2);
    }

    #[test]
    fn merge_includes_side_commits_once_and_diffs_first_parent() {
        let repo = TestRepo::new();
        repo.write("base.txt", lines(10, "base"));
        let base = repo.commit_all("base");
        repo.git(&["switch", "-q", "-c", "side"]);
        repo.write("side.txt", lines(5, "side"));
        let side = repo.commit_all("side work");
        repo.git(&["switch", "-q", "main"]);
        repo.write("main.txt", lines(2, "main"));
        let mainline = repo.commit_all("main work");
        repo.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        let merge = repo.head_oid();

        let stats = repo.stats(&base, &merge);
        assert_eq!(stats.len(), 3, "side, mainline and merge, once each");
        assert_eq!(repo.added(&stats, &side), 5);
        assert_eq!(repo.added(&stats, &mainline), 2);
        let merge_stat = stats.get(&merge).expect("merge measured");
        assert_eq!(merge_stat.first_parent.as_deref(), Some(mainline.as_str()));
        // Against the first parent the merge brings in the side
        // file (5 lines); against the second parent it would be
        // the main file (2 lines), so 5 proves first-parent diffing.
        assert_eq!(merge_stat.added_lines, 5);
        let mut seen = std::collections::HashSet::new();
        for stat in stats.commits() {
            assert!(seen.insert(stat.oid.clone()), "duplicate {}", stat.oid);
        }
    }

    #[test]
    fn rename_copy_binary_and_whitespace_paths() {
        let repo = TestRepo::new();
        repo.write("orig.txt", lines(900, "orig"));
        let base = repo.commit_all("base");
        // Pure rename: no text line is added.
        repo.git(&["mv", "orig.txt", "moved.txt"]);
        let rename = repo.commit_all("pure rename");
        assert_eq!(repo.added(&repo.stats(&base, &rename), &rename), 0);

        // Rename plus growth: only the new lines count.
        repo.write("moved.txt", lines(903, "orig"));
        let grown = repo.commit_all("rename and grow");
        assert_eq!(repo.added(&repo.stats(&rename, &grown), &grown), 3);

        // Pure copy: the copied pair is not double-counted.
        fs::copy(repo.root.join("moved.txt"), repo.root.join("copy.txt")).expect("copy file");
        let copy = repo.commit_all("pure copy");
        assert_eq!(repo.added(&repo.stats(&grown, &copy), &copy), 0);

        // Binary addition: `-` stays non-numeric and adds nothing.
        let mut binary = vec![0u8, 1, 2, 0];
        binary.extend_from_slice(lines(50, "bin").as_bytes());
        repo.write_bytes("blob.bin", &binary);
        let bin_commit = repo.commit_all("binary");
        assert_eq!(repo.added(&repo.stats(&copy, &bin_commit), &bin_commit), 0);

        // Space and non-ASCII in the path survive NUL numstat parsing;
        // a tab cannot be a filename on every host, so tab-bearing
        // records are covered by the parser unit test instead.
        repo.write("dir with space/naïve name.txt", lines(4, "spacey"));
        let spacey = repo.commit_all("spacey path");
        assert_eq!(repo.added(&repo.stats(&bin_commit, &spacey), &spacey), 4);
    }

    #[test]
    fn oversize_then_revert_still_measures_the_oversize_commit() {
        let repo = TestRepo::new();
        repo.write("seed.txt", lines(1, "seed"));
        let base = repo.commit_all("base");
        repo.write("big.txt", lines(2001, "big"));
        let oversize = repo.commit_all("oversize");
        fs::remove_file(repo.root.join("big.txt")).expect("remove big file");
        let revert = repo.commit_all("revert");

        let stats = repo.stats(&base, &revert);
        assert_eq!(repo.added(&stats, &oversize), 2001);
        assert_eq!(repo.added(&stats, &revert), 0);
    }

    #[test]
    fn missing_history_is_an_error_not_an_empty_result() {
        let repo = TestRepo::new();
        repo.write("file.txt", lines(3, "base"));
        let base = repo.commit_all("base");
        let missing = "0".repeat(40);
        let err = collect(&repo.root, &missing, &base).expect_err("missing base");
        assert!(
            matches!(err, CommitStatsError::UnresolvableBase { .. }),
            "{err:?}"
        );
        let err = collect(&repo.root, &base, &missing).expect_err("missing head");
        assert!(
            matches!(err, CommitStatsError::UnresolvableHead { .. }),
            "{err:?}"
        );
        // Short forms and ref names are rejected, never resolved.
        let err = collect(&repo.root, "HEAD", &base).expect_err("ref base");
        assert!(matches!(err, CommitStatsError::UnresolvableBase { .. }));
    }

    #[test]
    fn missing_parent_object_is_an_error() {
        let repo = TestRepo::new();
        repo.write("file.txt", lines(3, "one"));
        let first = repo.commit_all("first");
        repo.write("file.txt", lines(4, "two"));
        let second = repo.commit_all("second");
        repo.write("file.txt", lines(5, "three"));
        let third = repo.commit_all("third");
        // Remove the middle commit object: history is incomplete.
        let object = repo
            .root
            .join(".git/objects")
            .join(&second[..2])
            .join(&second[2..]);
        fs::remove_file(&object).expect("remove middle commit object");
        assert!(collect(&repo.root, &first, &third).is_err());
    }

    #[test]
    fn numstat_parser_sums_added_and_skips_binary_and_rename_pairs() {
        // Normal entry, binary entry, rename pair (empty path field
        // plus source/destination), whitespace path, no trailing
        // record after the final NUL.
        let raw: &[u8] =
            b"3\t2\tplain.txt\x00-\t-\tblob.bin\x005\t1\t\x00old.txt\x00new.txt\x004\t0\twith space.txt\x001\t0\twith\ttab.txt\x00";
        assert_eq!(parse_numstat_added(raw).expect("parse"), 13);
        assert_eq!(parse_numstat_added(b"").expect("empty"), 0);
        assert!(parse_numstat_added(b"3\t2\n").is_err());
        assert!(parse_numstat_added(b"x\t2\tplain.txt\0").is_err());
        assert!(parse_numstat_added(b"3\t1\t\0only-src.txt\0").is_err());
    }
}
