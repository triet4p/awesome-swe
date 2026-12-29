use super::*;
use crate::git;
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
    fn base() -> Self {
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
        fs::create_dir_all(&root).expect("create root");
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

    fn new() -> Self {
        let fixture = Self::base();
        let root = &fixture.root;
        let canary = &fixture.canary;
        fs::create_dir_all(root.join("src")).expect("create src");
        fs::create_dir_all(root.join("tests")).expect("create tests");
        fs::create_dir_all(root.join("subdir")).expect("create subdir");
        fs::create_dir_all(root.join("docs")).expect("create docs");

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
        fs::write(canary.join("nested/canary.py"), "SECRET = 2\n").expect("write nested canary.py");

        create_symlink_dir(canary, &root.join("linked_canary"));
        create_symlink_file(&canary.join("canary.py"), &root.join("linked_canary.py"));
        fixture
    }

    fn mixed() -> Self {
        let fixture = Self::base();
        let root = &fixture.root;
        let canary = &fixture.canary;

        for dir in [
            "tools/worker/src",
            "tools/cli/src",
            "services/api/src",
            "services/api/tests",
            "services/api/nested",
            "web/src",
            "docs",
        ] {
            fs::create_dir_all(root.join(dir)).expect("create mixed fixture directory");
        }
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"tools/worker\", \"tools/cli\"]\n",
        )
        .expect("write workspace manifest");
        fs::write(
            root.join("tools/worker/Cargo.toml"),
            "[package]\nname = \"worker\"\nversion = \"0.1.0\"\n",
        )
        .expect("write worker manifest");
        fs::write(root.join("tools/worker/src/lib.rs"), "pub fn worker() {}\n")
            .expect("write worker source");
        fs::write(
            root.join("tools/cli/Cargo.toml"),
            "[package]\nname = \"cli\"\nversion = \"0.1.0\"\n",
        )
        .expect("write cli manifest");
        fs::write(root.join("tools/cli/src/main.rs"), "fn main() {}\n").expect("write cli source");

        fs::write(
            root.join("services/api/pyproject.toml"),
            "[project]\nname = \"api\"\n",
        )
        .expect("write api pyproject");
        fs::write(
            root.join("services/api/package.json"),
            "{\"scripts\":{\"build\":\"echo RAN > scripts_sentinel.txt\"}}\n",
        )
        .expect("write overlapping api package.json");
        fs::write(root.join("services/api/src/app.py"), "VALUE = 1\n").expect("write api app.py");
        fs::write(root.join("services/api/tests/test_app.py"), "assert True\n")
            .expect("write api test_app.py");
        fs::write(
            root.join("services/api/nested/pyproject.toml"),
            "[project]\nname = \"nested\"\n",
        )
        .expect("write nested pyproject");
        fs::write(root.join("services/api/nested/data.txt"), "data\n")
            .expect("write nested non-source data");

        fs::write(
            root.join("web/package.json"),
            "{\"scripts\":{\"preinstall\":\"echo RAN > scripts_sentinel.txt\"}}\n",
        )
        .expect("write web package.json");
        fs::write(root.join("web/src/index.js"), "console.log(\"web\");\n")
            .expect("write web source");
        fs::write(root.join("docs/readme.md"), "mixed\n").expect("write docs");

        for (name, content) in [
            ("Cargo.toml", "[package]\nname = \"canary\"\n"),
            ("pyproject.toml", "[project]\nname = \"canary\"\n"),
            (
                "package.json",
                "{\"scripts\":{\"build\":\"echo RAN > scripts_sentinel.txt\"}}\n",
            ),
            ("canary.rs", "pub fn secret() {}\n"),
            ("canary.py", "SECRET = 1\n"),
            ("canary.js", "console.log(\"canary\");\n"),
        ] {
            fs::write(canary.join(name), content).expect("write canary marker");
        }
        fs::create_dir_all(canary.join("nested")).expect("create nested canary");
        fs::write(canary.join("nested/canary.py"), "SECRET = 2\n").expect("write nested canary.py");
        fs::write(canary.join("nested/canary.rs"), "pub fn secret() {}\n")
            .expect("write nested canary.rs");

        create_symlink_dir(canary, &root.join("linked_canary"));
        create_symlink_file(&canary.join("canary.py"), &root.join("linked_canary.py"));
        create_symlink_file(&canary.join("canary.rs"), &root.join("linked_canary.rs"));
        create_symlink_file(&canary.join("canary.js"), &root.join("linked_canary.js"));
        fixture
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

    let from_subdir =
        discover_python(&fixture.root, &fixture.root.join("subdir")).expect("discover from subdir");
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

#[test]
fn mixed_repo() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let fixture = Fixture::mixed();
    let canonical_root = fs::canonicalize(&fixture.root).expect("canonical fixture root");
    let before = fixture.state();
    assert!(
        git::resolve_commit(&fixture.root, "HEAD").is_err(),
        "fixture must have no commit OID"
    );

    let base = discover_mixed(&fixture.root, &fixture.root).expect("mixed discovery");
    assert_eq!(base.root, canonical_root);
    assert_eq!(base.status, MixedInventoryStatus::Grounded);
    assert!(base.candidates.is_empty());
    assert_eq!(
        base.proposed_roots,
        vec!["services/api", "tools/cli", "tools/worker"]
    );
    assert_eq!(
        base.packages,
        vec![
            PackageFacts {
                root: String::new(),
                manifest: "Cargo.toml".into(),
                kind: ManifestKind::Cargo,
                basis: FactBasis::Manifest,
                source_files: vec![],
                readiness: PackageReadiness::InsufficientSourceFiles,
            },
            PackageFacts {
                root: "services/api".into(),
                manifest: "services/api/pyproject.toml".into(),
                kind: ManifestKind::Python,
                basis: FactBasis::Manifest,
                source_files: vec![
                    "services/api/src/app.py".into(),
                    "services/api/tests/test_app.py".into(),
                ],
                readiness: PackageReadiness::Ready,
            },
            PackageFacts {
                root: "services/api".into(),
                manifest: "services/api/package.json".into(),
                kind: ManifestKind::JavaScript,
                basis: FactBasis::Manifest,
                source_files: vec![],
                readiness: PackageReadiness::DetectedOnly,
            },
            PackageFacts {
                root: "services/api/nested".into(),
                manifest: "services/api/nested/pyproject.toml".into(),
                kind: ManifestKind::Python,
                basis: FactBasis::Manifest,
                source_files: vec![],
                readiness: PackageReadiness::InsufficientSourceFiles,
            },
            PackageFacts {
                root: "tools/cli".into(),
                manifest: "tools/cli/Cargo.toml".into(),
                kind: ManifestKind::Cargo,
                basis: FactBasis::WorkspaceMembership,
                source_files: vec!["tools/cli/src/main.rs".into()],
                readiness: PackageReadiness::Ready,
            },
            PackageFacts {
                root: "tools/worker".into(),
                manifest: "tools/worker/Cargo.toml".into(),
                kind: ManifestKind::Cargo,
                basis: FactBasis::WorkspaceMembership,
                source_files: vec!["tools/worker/src/lib.rs".into()],
                readiness: PackageReadiness::Ready,
            },
            PackageFacts {
                root: "web".into(),
                manifest: "web/package.json".into(),
                kind: ManifestKind::JavaScript,
                basis: FactBasis::Manifest,
                source_files: vec!["web/src/index.js".into()],
                readiness: PackageReadiness::DetectedOnly,
            },
        ]
    );
    assert_eq!(
        base.ready_packages()
            .map(|package| package.root.as_str())
            .collect::<Vec<_>>(),
        vec!["services/api", "tools/cli", "tools/worker"]
    );
    assert_eq!(
        base.detected_only_packages()
            .map(|package| package.manifest.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Cargo.toml",
            "services/api/package.json",
            "services/api/nested/pyproject.toml",
            "web/package.json",
        ]
    );
    assert_eq!(
        base.limits,
        InventoryLimits {
            max_packages: MAX_PACKAGES,
            max_source_files_per_package: MAX_SOURCE_FILES_PER_PACKAGE,
            max_candidate_roots: MAX_CANDIDATE_ROOTS,
            truncated_packages: false,
            truncated_files: false,
        }
    );

    // Same facts from a nested invocation directory.
    let from_subdir = discover_mixed(&fixture.root, &fixture.root.join("services/api/src"))
        .expect("discover from subdir");
    assert_eq!(from_subdir, base);

    // Read-only boundary: no canary, reparse point, script sentinel, index,
    // ref, or test-home mutation for any manifest kind.
    for package in &base.packages {
        assert!(!package.manifest.contains("canary"));
        assert!(
            package
                .source_files
                .iter()
                .all(|path| !path.contains("canary"))
        );
    }
    assert!(discover_mixed(&fixture.root, &fixture.canary).is_err());
    let alias = fixture.sandbox.join("root_alias");
    create_symlink_dir(&fixture.root, &alias);
    let via_alias = discover_mixed(&alias, &alias).expect("discover via parent reparse");
    assert_eq!(via_alias, base);
    assert!(discover_mixed(&alias, &fixture.canary).is_err());
    assert!(fixture.canary.join("Cargo.toml").exists());
    assert!(fixture.canary.join("pyproject.toml").exists());
    assert!(fixture.canary.join("package.json").exists());
    assert!(!fixture.root.join("scripts_sentinel.txt").exists());
    assert!(!fixture.canary.join("scripts_sentinel.txt").exists());
    assert_eq!(
        before,
        fixture.state(),
        "discovery must not execute manifest scripts or mutate root, index, refs, or test home"
    );

    // Competing Python roots: return candidates instead of picking the first.
    fs::write(
        fixture.root.join("pyproject.toml"),
        "[project]\nname = \"root\"\n",
    )
    .expect("write competing root pyproject");
    fs::write(fixture.root.join("root_script.py"), "VALUE = 0\n")
        .expect("write competing root Python file");
    let competing = discover_mixed(&fixture.root, &fixture.root).expect("discover competing roots");
    assert_eq!(competing.status, MixedInventoryStatus::Ambiguous);
    assert!(competing.proposed_roots.is_empty());
    assert_eq!(
        competing.candidates,
        vec![RootCandidates {
            reason: CandidateReason::CompetingLanguageRoots,
            kind: ManifestKind::Python,
            roots: vec![String::new(), "services/api".into()],
            limit: MAX_CANDIDATE_ROOTS,
            truncated: false,
        }]
    );
    let root_python = competing
        .packages
        .iter()
        .find(|package| package.manifest == "pyproject.toml")
        .expect("root Python package");
    assert_eq!(root_python.source_files, vec!["root_script.py"]);
    assert_eq!(root_python.readiness, PackageReadiness::Ready);
    fs::remove_file(fixture.root.join("pyproject.toml")).expect("remove root pyproject");
    fs::remove_file(fixture.root.join("root_script.py")).expect("remove root_script.py");

    // Unsupported Cargo workspace metadata: membership stays undecided and
    // all Cargo roots are returned as bounded candidates.
    fs::write(
        fixture.root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"tools/*\"]\n",
    )
    .expect("write unsupported glob workspace");
    let undecided =
        discover_mixed(&fixture.root, &fixture.root).expect("discover undecided membership");
    assert_eq!(undecided.status, MixedInventoryStatus::Ambiguous);
    assert!(undecided.proposed_roots.is_empty());
    assert_eq!(
        undecided.candidates,
        vec![RootCandidates {
            reason: CandidateReason::UndecidedCargoMembership,
            kind: ManifestKind::Cargo,
            roots: vec![String::new(), "tools/cli".into(), "tools/worker".into()],
            limit: MAX_CANDIDATE_ROOTS,
            truncated: false,
        }]
    );
    assert!(
        undecided
            .packages
            .iter()
            .filter(|package| package.kind == ManifestKind::Cargo)
            .all(|package| package.basis == FactBasis::Manifest)
    );
    fs::write(
        fixture.root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"tools/worker\", \"tools/cli\"]\n",
    )
    .expect("restore workspace manifest");

    // Candidate lists stay bounded and deterministic.
    for index in 0..=MAX_CANDIDATE_ROOTS {
        let dir = format!("cand{index:02}");
        fs::create_dir_all(fixture.root.join(&dir)).expect("create candidate root");
        fs::write(
            fixture.root.join(&dir).join("pyproject.toml"),
            "[project]\n",
        )
        .expect("write candidate pyproject");
        fs::write(fixture.root.join(dir).join("app.py"), "VALUE = 1\n")
            .expect("write candidate Python file");
    }
    let bounded =
        discover_mixed(&fixture.root, &fixture.root).expect("discover bounded candidates");
    assert_eq!(bounded.status, MixedInventoryStatus::Ambiguous);
    assert!(bounded.proposed_roots.is_empty());
    let python_candidates = bounded
        .candidates
        .iter()
        .find(|set| set.kind == ManifestKind::Python)
        .expect("Python candidate set");
    assert_eq!(
        python_candidates.roots,
        (0..MAX_CANDIDATE_ROOTS)
            .map(|index| format!("cand{index:02}"))
            .collect::<Vec<_>>()
    );
    assert!(python_candidates.truncated);
    assert_eq!(python_candidates.limit, MAX_CANDIDATE_ROOTS);
    assert!(!fixture.root.join("scripts_sentinel.txt").exists());
    assert!(!fixture.canary.join("scripts_sentinel.txt").exists());

    // A reparse point at .git cannot widen a mixed root.
    let reparse_git = fixture.sandbox.join("reparse_git_root");
    fs::create_dir(&reparse_git).expect("create reparse git root");
    create_symlink_dir(&fixture.root.join(".git"), &reparse_git.join(".git"));
    fs::write(reparse_git.join("Cargo.toml"), "[package]\nname = \"x\"\n")
        .expect("write reparse marker");
    assert!(discover_mixed(&reparse_git, &reparse_git).is_err());
}
