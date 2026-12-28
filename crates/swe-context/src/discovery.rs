//! Read-only Python facts from a caller-authorized Git worktree.
//!
//! Only the presence of `pyproject.toml` and the paths of regular `.py`
//! files under the caller-supplied root are observed. File contents, Git
//! objects, parent directories, reparse points, and external tools are
//! never read or executed.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::git::{self, GitError, Result};
use crate::worktree;

/// Whether the observed facts justify proposing a Python root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryStatus {
    /// Root `pyproject.toml` and at least one regular `.py` file were found.
    Detected,
    /// Required facts are missing or partial; no profile proposal is justified.
    InsufficientFacts(InsufficientFacts),
}

/// Missing fact behind [`DiscoveryStatus::InsufficientFacts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsufficientFacts {
    NoManifest,
    NoPythonFiles,
    NoManifestOrPythonFiles,
}

/// Repo-relative Python facts for one caller-authorized root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonDiscovery {
    pub root: PathBuf,
    pub status: DiscoveryStatus,
    pub manifest: Option<String>,
    pub python_files: Vec<String>,
}

/// Collect Python facts under `root`, checking that `invocation_dir` is
/// inside the same caller-authorized Git worktree boundary.
///
/// The root may be a repository without any commits: worktree identity is
/// read with Git plumbing only, never a head snapshot or commit OID.
pub fn discover_python(root: &Path, invocation_dir: &Path) -> Result<PythonDiscovery> {
    let root = canonical_directory(root)?;
    let invocation = canonical_directory(invocation_dir)?;
    if !invocation.starts_with(&root) {
        return Err(boundary_error(
            "validate invocation directory",
            "invocation directory is outside the caller-supplied root",
        ));
    }
    require_local_git_marker(&root)?;
    worktree::read_worktree_identity(&root, &invocation)?;

    let mut manifest = None;
    let mut python_files = Vec::new();
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                // Directory and file reparse points can leave the root.
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                let canonical = fs::canonicalize(&path)?;
                if !canonical.starts_with(&root)
                    || fs::symlink_metadata(&canonical)?.file_type().is_symlink()
                {
                    return Err(boundary_error(
                        "validate directory",
                        "directory resolves outside the caller-supplied root",
                    ));
                }
                if canonical.file_name() == Some(OsStr::new(".git")) {
                    continue;
                }
                dirs.push(canonical);
            } else if file_type.is_file() {
                let locator = relative_locator(&path, &root)?;
                if locator == "pyproject.toml" {
                    manifest = Some(locator);
                } else if path.extension() == Some(OsStr::new("py")) {
                    python_files.push(locator);
                }
            }
        }
    }
    python_files.sort();

    let status = match (manifest.is_some(), python_files.is_empty()) {
        (true, false) => DiscoveryStatus::Detected,
        (true, true) => DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoPythonFiles),
        (false, false) => DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoManifest),
        (false, true) => {
            DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoManifestOrPythonFiles)
        }
    };
    Ok(PythonDiscovery {
        root,
        status,
        manifest,
        python_files,
    })
}

fn canonical_directory(path: &Path) -> Result<PathBuf> {
    let canonical = fs::canonicalize(path)?;
    if !canonical.is_dir() {
        return Err(boundary_error(
            "validate directory",
            "path is not a directory",
        ));
    }
    Ok(canonical)
}

fn require_local_git_marker(root: &Path) -> Result<()> {
    let marker = root.join(".git");
    let metadata = fs::symlink_metadata(&marker)?;
    if metadata.file_type().is_symlink() || (!metadata.is_file() && !metadata.is_dir()) {
        return Err(boundary_error(
            "validate root .git",
            "root .git entry is a reparse point or unsupported entry type",
        ));
    }
    Ok(())
}

fn relative_locator(path: &Path, root: &Path) -> Result<String> {
    let relative = path.strip_prefix(root).map_err(|_| GitError::InvalidPath {
        path: path.display().to_string(),
        reason: "path outside caller-supplied root",
    })?;
    let mut parts = Vec::new();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(GitError::InvalidPath {
                path: path.display().to_string(),
                reason: "unexpected path component",
            });
        };
        parts.push(part.to_str().ok_or_else(|| GitError::Utf8Path {
            bytes: part.as_encoded_bytes().to_vec(),
        })?);
    }
    Ok(parts.join("/"))
}

fn boundary_error(operation: &str, detail: &str) -> GitError {
    GitError::Git {
        operation: operation.to_string(),
        stderr: detail.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::env;
    use std::ffi::OsString;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[derive(Debug, PartialEq, Eq)]
    struct State {
        index: Option<Vec<u8>>,
        refs: Vec<u8>,
        head: Vec<u8>,
        root_files: BTreeMap<String, Vec<u8>>,
        home_files: BTreeMap<String, Vec<u8>>,
    }

    struct Fixture {
        sandbox: PathBuf,
        root: PathBuf,
        canary: PathBuf,
        home: PathBuf,
        saved_env: Vec<(&'static str, Option<OsString>)>,
    }

    impl Fixture {
        fn new() -> Self {
            let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let object_format = text(git(&workspace, &["rev-parse", "--show-object-format"]))
                .trim()
                .to_string();
            assert!(
                matches!(object_format.as_str(), "sha1" | "sha256"),
                "unsupported workspace object format {object_format:?}"
            );
            let scratch = workspace.join(".tmp");
            fs::create_dir_all(&scratch).expect("create workspace scratch directory");
            let counter = FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock after epoch")
                .as_nanos();
            let sandbox = scratch.join(format!(
                "aw-swe-discovery-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            let root = sandbox.join("root");
            let canary = sandbox.join("canary");
            let home = sandbox.join("test-home");
            fs::create_dir_all(root.join("src")).expect("create root");
            fs::create_dir_all(root.join("tests")).expect("create tests");
            fs::create_dir_all(root.join("subdir")).expect("create subdir");
            fs::create_dir_all(root.join("docs")).expect("create docs");
            fs::create_dir_all(canary.join("nested")).expect("create canary");
            fs::create_dir_all(&home).expect("create isolated test home");

            git(
                &root,
                &[
                    "init",
                    "-q",
                    "--initial-branch=main",
                    &format!("--object-format={object_format}"),
                    ".",
                ],
            );
            git(&root, &["config", "user.email", "test@example.com"]);
            git(&root, &["config", "user.name", "Discovery Fixture"]);
            git(&root, &["config", "commit.gpgsign", "false"]);

            fs::write(
                root.join("pyproject.toml"),
                "[project]\nname = \"starter\"\n",
            )
            .expect("write root marker");
            fs::write(root.join("src/app.py"), "VALUE = 1\n").expect("write app.py");
            fs::write(root.join("tests/test_app.py"), "assert True\n").expect("write test_app.py");
            fs::write(root.join("subdir/nested.py"), "VALUE = 2\n").expect("write nested.py");
            fs::write(root.join("docs/readme.md"), "starter\n").expect("write readme");

            fs::write(
                canary.join("pyproject.toml"),
                "[project]\nname = \"canary\"\n",
            )
            .expect("write canary marker");
            fs::write(canary.join("canary.py"), "SECRET = 1\n").expect("write canary.py");
            fs::write(canary.join("nested/canary.py"), "SECRET = 2\n")
                .expect("write nested canary.py");

            create_symlink_dir(&canary, &root.join("linked_canary"));
            create_symlink_file(&canary.join("canary.py"), &root.join("linked_canary.py"));

            let mut saved_env = Vec::new();
            for key in ["HOME", "USERPROFILE", "XDG_CONFIG_HOME"] {
                saved_env.push((key, env::var_os(key)));
                // SAFETY: callers hold ENV_LOCK for the duration of the test;
                // Git plumbing only reads these variables.
                unsafe { env::set_var(key, &home) };
            }
            Self {
                sandbox,
                root,
                canary,
                home,
                saved_env,
            }
        }

        fn state(&self) -> State {
            let index = self.root.join(".git/index");
            State {
                index: fs::read(index).ok(),
                refs: git_oracle(&self.root, &["show-ref", "--head"]),
                head: git(&self.root, &["symbolic-ref", "--quiet", "HEAD"]),
                root_files: tree_files(&self.root),
                home_files: tree_files(&self.home),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for (key, value) in &self.saved_env {
                // SAFETY: callers hold ENV_LOCK for the duration of the test.
                unsafe {
                    match value {
                        Some(value) => env::set_var(key, value),
                        None => env::remove_var(key),
                    }
                }
            }
            let _ = fs::remove_dir_all(&self.sandbox);
        }
    }

    fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
        git::run_git(dir, "test fixture", args).expect("fixture Git command succeeds")
    }

    fn git_oracle(dir: &Path, args: &[&str]) -> Vec<u8> {
        // `show-ref --head` exits 1 with empty stdout on a repo without commits.
        git::git_command(dir)
            .args(args)
            .output()
            .expect("run fixture Git oracle")
            .stdout
    }

    fn text(bytes: Vec<u8>) -> String {
        String::from_utf8(bytes).expect("Git plumbing output is UTF-8")
    }

    fn tree_files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            for entry in fs::read_dir(&current).expect("read fixture directory") {
                let entry = entry.expect("fixture directory entry");
                let relative = entry
                    .path()
                    .strip_prefix(dir)
                    .expect("entry inside fixture directory")
                    .to_string_lossy()
                    .replace('\\', "/");
                let file_type = entry.file_type().expect("fixture entry type");
                if file_type.is_symlink() {
                    files.insert(relative, b"<reparse>".to_vec());
                } else if file_type.is_dir() {
                    stack.push(entry.path());
                } else if file_type.is_file() {
                    files.insert(relative, fs::read(entry.path()).expect("read fixture file"));
                }
            }
        }
        files
    }

    #[cfg(windows)]
    fn create_symlink_dir(target: &Path, link: &Path) {
        std::os::windows::fs::symlink_dir(target, link).expect("create directory reparse point");
    }

    #[cfg(unix)]
    fn create_symlink_dir(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).expect("create directory symlink");
    }

    #[cfg(windows)]
    fn create_symlink_file(target: &Path, link: &Path) {
        std::os::windows::fs::symlink_file(target, link).expect("create file reparse point");
    }

    #[cfg(unix)]
    fn create_symlink_file(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).expect("create file symlink");
    }

    #[test]
    fn new_repo() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let fixture = Fixture::new();
        let canonical_root = fs::canonicalize(&fixture.root).expect("canonical fixture root");
        let before = fixture.state();
        assert!(
            git::resolve_commit(&fixture.root, "HEAD").is_err(),
            "fixture must have no commit OID"
        );

        let from_root = discover_python(&fixture.root, &fixture.root).expect("discover from root");
        assert_eq!(from_root.root, canonical_root);
        assert_eq!(from_root.status, DiscoveryStatus::Detected);
        assert_eq!(from_root.manifest.as_deref(), Some("pyproject.toml"));
        assert_eq!(
            from_root.python_files,
            vec!["src/app.py", "subdir/nested.py", "tests/test_app.py"]
        );
        assert!(fixture.canary.join("pyproject.toml").exists());
        assert!(fixture.root.join("linked_canary/canary.py").exists());
        assert!(
            from_root
                .python_files
                .iter()
                .all(|path| !path.contains("canary"))
        );
        assert!(!from_root.manifest.as_ref().unwrap().contains("canary"));

        let from_subdir = discover_python(&fixture.root, &fixture.root.join("subdir"))
            .expect("discover from subdir");
        assert_eq!(from_subdir, from_root);

        let outside_invocation =
            discover_python(&fixture.root, &fixture.canary).expect_err("reject outside invocation");
        assert!(matches!(outside_invocation, GitError::Git { .. }));

        let alias = fixture.sandbox.join("root_alias");
        create_symlink_dir(&fixture.root, &alias);
        let via_alias = discover_python(&alias, &alias).expect("discover via parent reparse");
        assert_eq!(via_alias.root, canonical_root);
        assert_eq!(via_alias, from_root);
        assert!(discover_python(&alias, &fixture.canary).is_err());

        assert_eq!(
            before,
            fixture.state(),
            "discovery must not create files or mutate index, refs, or test home"
        );

        // Variant without the root marker: paths remain facts, readiness does not.
        fs::remove_file(fixture.root.join("pyproject.toml")).expect("remove root marker");
        let no_marker = discover_python(&fixture.root, &fixture.root).expect("discover no marker");
        assert_eq!(
            no_marker.status,
            DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoManifest)
        );
        assert_eq!(no_marker.manifest, None);
        assert_eq!(no_marker.python_files, from_root.python_files);

        // Variant with marker but no Python files.
        fs::write(fixture.root.join("pyproject.toml"), "[project]\n").expect("restore marker");
        for locator in &from_root.python_files {
            fs::remove_file(fixture.root.join(locator)).expect("remove Python file");
        }
        let no_python = discover_python(&fixture.root, &fixture.root).expect("discover no python");
        assert_eq!(
            no_python.status,
            DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoPythonFiles)
        );
        assert_eq!(no_python.manifest.as_deref(), Some("pyproject.toml"));
        assert!(no_python.python_files.is_empty());

        // Variant with neither marker nor Python files.
        fs::remove_file(fixture.root.join("pyproject.toml")).expect("remove root marker again");
        let empty = discover_python(&fixture.root, &fixture.root).expect("discover empty repo");
        assert_eq!(
            empty.status,
            DiscoveryStatus::InsufficientFacts(InsufficientFacts::NoManifestOrPythonFiles)
        );
        assert_eq!(empty.manifest, None);
        assert!(empty.python_files.is_empty());

        // A reparse point at .git cannot widen a caller-supplied root.
        let reparse_git = fixture.sandbox.join("reparse_git_root");
        fs::create_dir(&reparse_git).expect("create reparse git root");
        create_symlink_dir(&fixture.root.join(".git"), &reparse_git.join(".git"));
        fs::write(reparse_git.join("pyproject.toml"), "[project]\n").expect("write reparse marker");
        assert!(discover_python(&reparse_git, &reparse_git).is_err());
    }
}
