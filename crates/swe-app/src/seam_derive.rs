//! Derive a seam *draft* from a reference diff.
//!
//! The draft is proposed from a reference range (`B..R`) that is
//! independent of the candidate under review: both endpoints are
//! resolved to commits and their trees are compared exactly as
//! given — a two-dot tree diff with rename/copy detection, never a
//! silent merge-base substitution. Paths touched by few files stay
//! exact; a directory touched by at least three files collapses to
//! `dir/**`. Both ends of a rename or copy count as touched paths.
//!
//! Derivation only ever *proposes*: the result records its
//! provenance (`derived_from`) and grants no authority. An approver
//! tightens the draft and commits it; only then can the committed
//! seam be read back as approved input. Nothing here changes scope
//! or approval state, and an existing seam file is never
//! overwritten — a broken or empty range leaves the worktree
//! untouched.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use swe_context::git::{repo_root, resolve_commit};
use swe_context::scope_diff::{ScopeDiff, collect_trees};
use swe_model::seam::{DerivedFrom, Seam};
use swe_policy::scope::{seam_to_toml_string, validate_seam_for_uc, write_new};

/// Minimum number of distinct paths in one directory that collapses
/// that directory to a single `dir/**` allow pattern.
const COLLAPSE_MIN_FILES: usize = 3;

/// A derived seam draft: the seam itself, its repo-relative
/// location, and where it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeamDeriveOutcome {
    pub seam: Seam,
    /// Repo-relative POSIX path of the written draft
    /// (`.swe/seams/<uc>.toml`).
    pub seam_path: String,
    /// Filesystem path the draft was written to.
    pub path: PathBuf,
}

/// Derive a seam draft for `uc` from the exact two-dot reference
/// range `range` (`<base>..<head>`) in the repository containing
/// `cwd`, and write it to `.swe/seams/<uc>.toml` in that worktree.
///
/// The draft is created new only: when the range does not resolve,
/// the diff fails or is empty, or the seam file already exists, an
/// error is returned and nothing is written or overwritten.
pub fn derive_seam_draft(cwd: &Path, uc: &str, range: &str) -> Result<SeamDeriveOutcome, String> {
    let (base_rev, head_rev) = split_reference_range(range)?;
    let root = repo_root(cwd).map_err(|e| format!("cannot resolve repository root: {e}"))?;
    let base_oid = resolve_commit(&root, base_rev).map_err(|e| {
        format!("cannot resolve base {base_rev:?} of reference range {range:?}: {e}")
    })?;
    let head_oid = resolve_commit(&root, head_rev).map_err(|e| {
        format!("cannot resolve head {head_rev:?} of reference range {range:?}: {e}")
    })?;
    // Tree-to-tree between the resolved endpoints: this is the
    // two-dot `base..head` diff exactly, with no ancestor condition
    // and no merge-base substitution.
    let diff = collect_trees(&root, &base_oid, &head_oid)
        .map_err(|e| format!("cannot diff reference range {range:?}: {e}"))?;

    let paths = distinct_paths(&diff);
    if paths.is_empty() {
        return Err(format!(
            "reference range {range:?} is empty: no paths to derive a seam from"
        ));
    }
    let seam = Seam {
        uc: uc.to_string(),
        allow: collapse_paths(&paths),
        deny: Vec::new(),
        exclude: Vec::new(),
        derived_from: Some(DerivedFrom {
            base: base_oid,
            head: head_oid,
        }),
    };
    validate_seam_for_uc(&seam, uc).map_err(|e| e.to_string())?;
    let text = seam_to_toml_string(&seam).map_err(|e| e.to_string())?;
    let seam_path = seam.path();
    let path = write_new(&root, &seam_path, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(SeamDeriveOutcome {
        seam,
        seam_path,
        path,
    })
}

/// Split an exact two-dot range into its endpoint revs. Three-dot
/// ranges are rejected outright rather than reinterpreted: their
/// merge-base semantics are not the reference diff.
fn split_reference_range(range: &str) -> Result<(&str, &str), String> {
    if range.contains("...") {
        return Err(format!(
            "reference range {range:?} uses three dots; give an exact two-dot range such as `main..HEAD`"
        ));
    }
    let Some((base, head)) = range.split_once("..") else {
        return Err(format!(
            "reference range {range:?} is not a two-dot range; give `<base>..<head>` such as `main..HEAD`"
        ));
    };
    if base.is_empty() || head.is_empty() || head.contains("..") {
        return Err(format!(
            "reference range {range:?} must name exactly one base and one head rev"
        ));
    }
    if [base, head]
        .iter()
        .any(|rev| rev.chars().any(char::is_whitespace))
    {
        return Err(format!(
            "reference range {range:?} contains whitespace in a rev"
        ));
    }
    Ok((base, head))
}

/// Every path in the diff — both ends of rename/copy entries —
/// deduplicated and sorted.
fn distinct_paths(diff: &ScopeDiff) -> Vec<String> {
    diff.paths()
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Group distinct paths by parent directory: a group of at least
/// [`COLLAPSE_MIN_FILES`] collapses to `dir/**` (or `**` at the
/// repository root); smaller groups stay exact. The result is
/// sorted, so the draft is deterministic for a given diff.
fn collapse_paths(paths: &[String]) -> Vec<String> {
    let mut by_dir: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    for path in paths {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        by_dir.entry(dir).or_default().push(path);
    }
    let mut allow: Vec<String> = Vec::new();
    for (dir, members) in by_dir {
        if members.len() >= COLLAPSE_MIN_FILES {
            if dir.is_empty() {
                allow.push("**".to_string());
            } else {
                allow.push(format!("{dir}/**"));
            }
        } else {
            allow.extend(members.into_iter().cloned());
        }
    }
    allow.sort();
    allow
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use swe_policy::scope::parse_seam_for_uc;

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
                "aw-swe-seam-derive-test-{}-{counter}-{nanos}",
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
            self.rev_parse("HEAD")
        }

        fn rev_parse(&self, rev: &str) -> String {
            let out = self.git(&["rev-parse", rev]);
            String::from_utf8_lossy(&out).trim().to_string()
        }

        fn seam_file(&self, uc: &str) -> PathBuf {
            self.root.join(".swe/seams").join(format!("{uc}.toml"))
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

    #[test]
    fn one_and_two_paths_stay_exact_with_provenance() {
        let repo = TestRepo::new();
        repo.write("src/one.rs", "one\n");
        let base = repo.commit("base");
        repo.write("src/one.rs", "one changed\n");
        repo.write("src/two.rs", "two\n");
        let head = repo.commit("reference");

        let outcome = derive_seam_draft(&repo.root, "add-parser-variant", "main~1..HEAD")
            .expect("derive draft");
        assert_eq!(outcome.seam.uc, "add-parser-variant");
        assert_eq!(outcome.seam.allow, ["src/one.rs", "src/two.rs"]);
        assert!(outcome.seam.deny.is_empty());
        assert!(outcome.seam.exclude.is_empty());
        let derived = outcome.seam.derived_from.as_ref().expect("provenance");
        assert_eq!(derived.base, base);
        assert_eq!(derived.head, head);
        assert_eq!(outcome.seam_path, ".swe/seams/add-parser-variant.toml");

        // The written draft round-trips through the seam contract.
        let text = fs::read_to_string(&outcome.path).expect("read draft");
        let parsed = parse_seam_for_uc(&text, "add-parser-variant").expect("parse draft");
        assert_eq!(parsed, outcome.seam);
    }

    #[test]
    fn three_files_in_one_directory_collapse_others_stay_exact() {
        let repo = TestRepo::new();
        repo.write("keep.txt", "keep\n");
        repo.commit("base");
        for name in ["a", "b", "c"] {
            repo.write(&format!("src/parser/{name}.rs"), "changed\n");
        }
        repo.write("src/lib.rs", "changed\n");
        repo.commit("reference");

        let outcome = derive_seam_draft(&repo.root, "add-parser-variant", "HEAD~1..HEAD")
            .expect("derive draft");
        assert_eq!(outcome.seam.allow, ["src/lib.rs", "src/parser/**"]);
    }

    #[test]
    fn rename_and_copy_contribute_both_ends() {
        let repo = TestRepo::new();
        let rename_body = body("rename");
        let copy_body = body("copy");
        repo.write("old/name.txt", &rename_body);
        repo.write("copy-src.txt", &copy_body);
        repo.commit("base");

        repo.remove("old/name.txt");
        repo.write("new/name.txt", &rename_body);
        repo.write("copy-dst.txt", &copy_body);
        repo.commit("reference");

        let outcome =
            derive_seam_draft(&repo.root, "move-and-copy", "HEAD~1..HEAD").expect("derive draft");
        for expected in [
            "old/name.txt",
            "new/name.txt",
            "copy-src.txt",
            "copy-dst.txt",
        ] {
            assert!(
                outcome.seam.allow.iter().any(|p| p == expected),
                "allow missing {expected}: {:?}",
                outcome.seam.allow
            );
        }
    }

    #[test]
    fn divergent_range_diffs_the_two_trees_exactly() {
        let repo = TestRepo::new();
        repo.write("left.txt", &body("left v1"));
        repo.write("right.txt", &body("right v1"));
        repo.commit("base");

        repo.git(&["checkout", "-q", "-b", "ref-left"]);
        repo.write("left.txt", &body("left v2"));
        let left = repo.commit("left");

        repo.git(&["checkout", "-q", "main"]);
        repo.git(&["checkout", "-q", "-b", "ref-right"]);
        repo.write("right.txt", &body("right v2"));
        let right = repo.commit("right");

        // Two-dot tree diff left..right touches both files; a
        // merge-base (three-dot) diff would only touch right.txt.
        let outcome = derive_seam_draft(&repo.root, "divergent", "ref-left..ref-right")
            .expect("derive draft");
        assert_eq!(outcome.seam.allow, ["left.txt", "right.txt"]);
        let derived = outcome.seam.derived_from.as_ref().expect("provenance");
        assert_eq!(
            (derived.base.as_str(), derived.head.as_str()),
            (left.as_str(), right.as_str())
        );
    }

    #[test]
    fn empty_and_broken_ranges_write_nothing() {
        let repo = TestRepo::new();
        repo.write("file.txt", "v1\n");
        repo.commit("base");
        repo.write("file.txt", "v2\n");
        repo.commit("reference");

        for range in ["HEAD..HEAD", "HEAD~1..HEAD~1"] {
            let err = derive_seam_draft(&repo.root, "nothing-changed", range)
                .expect_err("empty range must fail");
            assert!(err.contains("empty"), "{err}");
            assert!(!repo.seam_file("nothing-changed").exists());
        }
        for range in [
            "no-such-ref..HEAD",
            "HEAD..no-such-ref",
            "main...HEAD",
            "main",
            "..HEAD",
            "main..",
            "main..HEAD..extra",
        ] {
            let err = derive_seam_draft(&repo.root, "broken-range", range)
                .expect_err("broken range must fail");
            assert!(!err.is_empty());
            assert!(!repo.seam_file("broken-range").exists(), "range {range}");
        }
    }

    #[test]
    fn existing_seam_is_never_overwritten() {
        let repo = TestRepo::new();
        repo.write("file.txt", "v1\n");
        repo.commit("base");
        repo.write("file.txt", "v2\n");
        repo.commit("reference");

        let first = derive_seam_draft(&repo.root, "add-parser-variant", "HEAD~1..HEAD")
            .expect("first draft");
        let written = fs::read_to_string(&first.path).expect("read draft");

        // A second derive — valid or broken range — must leave the
        // existing seam file byte-identical.
        assert!(derive_seam_draft(&repo.root, "add-parser-variant", "HEAD~1..HEAD").is_err());
        assert!(derive_seam_draft(&repo.root, "add-parser-variant", "no-such..HEAD").is_err());
        assert_eq!(fs::read_to_string(&first.path).expect("reread"), written);
    }

    #[test]
    fn unsafe_uc_is_rejected_before_any_write() {
        let repo = TestRepo::new();
        repo.write("file.txt", "v1\n");
        repo.commit("base");
        repo.write("file.txt", "v2\n");
        repo.commit("reference");

        for uc in ["../escape", "has space", ""] {
            assert!(
                derive_seam_draft(&repo.root, uc, "HEAD~1..HEAD").is_err(),
                "uc {uc:?}"
            );
        }
        assert!(!repo.root.join(".swe").exists());
    }

    #[test]
    fn collapse_groups_root_files_and_sorts_output() {
        let paths: Vec<String> = ["b.txt", "a.txt", "c.txt", "dir/x.txt"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        assert_eq!(collapse_paths(&paths), ["**", "dir/x.txt"]);
        let paths: Vec<String> = ["dir/b.rs", "dir/a.rs"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        assert_eq!(collapse_paths(&paths), ["dir/a.rs", "dir/b.rs"]);
    }
}
