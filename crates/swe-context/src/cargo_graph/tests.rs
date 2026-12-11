use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn sources<'a>(files: &[(&'a str, &'a str)]) -> Vec<ManifestSource<'a>> {
    files
        .iter()
        .map(|&(path, content)| ManifestSource {
            path,
            content: content.as_bytes(),
        })
        .collect()
}

fn index_err(files: &[(&str, &str)]) -> CargoGraphError {
    let owned = sources(files);
    index_manifests(&owned).expect_err("must fail")
}

macro_rules! assert_err {
    ($err:expr, $($pat:tt)+) => {
        assert!(matches!($err, $($pat)+), "{:?}", $err)
    };
}

type EdgeSummary = (String, String, DependencyKind, Option<String>, bool);

fn edge_summaries(graph: &CargoGraph) -> Vec<EdgeSummary> {
    graph
        .edges
        .iter()
        .map(|e| {
            (
                e.from.clone(),
                e.to.clone(),
                e.kind,
                e.target.clone(),
                e.optional,
            )
        })
        .collect()
}

fn node_labels(graph: &CargoGraph) -> Vec<(&str, &str)> {
    graph
        .nodes
        .values()
        .map(|n| (n.id.as_str(), n.label.as_str()))
        .collect()
}

const ROOT: &str = "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n";
const A_PATH_DEP: &str =
    "[package]\nname = \"a-pkg\"\n\n[dependencies]\nb-pkg = { path = \"../b\" }\n";
const B_PLAIN: &str = "[package]\nname = \"b-pkg\"\n";

#[test]
fn nodes_and_normal_path_edge_with_declaration_span() {
    let files = sources(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", A_PATH_DEP),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    let graph = index_manifests(&files).expect("valid manifests index");
    assert_eq!(
        node_labels(&graph),
        [
            ("crates/a/Cargo.toml", "a-pkg"),
            ("crates/b/Cargo.toml", "b-pkg")
        ]
    );
    assert_eq!(graph.edges.len(), 1);
    let edge = &graph.edges[0];
    assert_eq!(edge.from, "crates/a/Cargo.toml");
    assert_eq!(edge.to, "crates/b/Cargo.toml");
    assert_eq!(edge.kind, DependencyKind::Normal);
    assert_eq!(edge.target, None);
    assert!(!edge.optional);
    assert_eq!(edge.path, "crates/a/Cargo.toml");
    assert_eq!((edge.span.start_line, edge.span.start_column), (5, 1));
    assert_eq!(edge.span.end_line, 5);
}

#[test]
fn kinds_target_optional_alias_and_external_dependencies() {
    let a = "[package]\nname = \"a-pkg\"\n\
        \n[dependencies]\n\
        ext = \"1.0\"\n\
        renamed = { path = \"../b\", package = \"b-pkg\", optional = true }\n\
        gitdep = { git = \"https://example.invalid/repo\" }\n\
        \n[dev-dependencies]\n\
        b-pkg = { path = \"../b\" }\n\
        \n[build-dependencies]\n\
        b-pkg = { path = \"../b\" }\n\
        \n[target.'cfg(windows)'.dependencies]\n\
        b-pkg = { path = \"../b\" }\n";
    let files = sources(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", a),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    let graph = index_manifests(&files).expect("valid manifests index");
    let a_id = "crates/a/Cargo.toml";
    let b_id = "crates/b/Cargo.toml";
    assert_eq!(
        edge_summaries(&graph),
        [
            (a_id.into(), b_id.into(), DependencyKind::Normal, None, true),
            (
                a_id.into(),
                b_id.into(),
                DependencyKind::Normal,
                Some("cfg(windows)".into()),
                false
            ),
            (a_id.into(), b_id.into(), DependencyKind::Dev, None, false),
            (a_id.into(), b_id.into(), DependencyKind::Build, None, false),
        ]
    );
    assert_eq!(graph.edges_from(a_id).count(), 4);
    assert_eq!(graph.edges_from(b_id).count(), 0);
}

#[test]
fn inherited_path_dependency_points_at_member_declaration() {
    let root = "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n\
        \n[workspace.dependencies]\n\
        b-pkg = { path = \"crates/b\" }\n\
        serde-crate = \"1.0\"\n";
    let a = "[package]\nname = \"a-pkg\"\n\
        \n[dependencies]\n\
        b-pkg = { workspace = true, optional = true }\n\
        serde-crate = { workspace = true }\n";
    let files = sources(&[
        (ROOT_MANIFEST, root),
        ("crates/a/Cargo.toml", a),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    let graph = index_manifests(&files).expect("inheritance resolves");
    assert_eq!(graph.edges.len(), 1);
    let edge = &graph.edges[0];
    assert_eq!(edge.to, "crates/b/Cargo.toml");
    assert!(edge.optional);
    assert_eq!(edge.path, "crates/a/Cargo.toml");
    assert_eq!((edge.span.start_line, edge.span.start_column), (5, 1));
}

#[test]
fn optional_in_workspace_dependencies_is_refused() {
    let root = "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n\
        \n[workspace.dependencies]\n\
        b-pkg = { path = \"crates/b\", optional = true }\n";
    let a = "[package]\nname = \"a-pkg\"\n\n[dependencies]\nb-pkg = { workspace = true }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, root),
        ("crates/a/Cargo.toml", a),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == ROOT_MANIFEST);
}

#[test]
fn root_package_is_also_a_node() {
    let root = "[package]\nname = \"root-pkg\"\n\
        \n[workspace]\nmembers = [\"crates/a\"]\n\
        \n[dependencies]\na-pkg = { path = \"crates/a\" }\n";
    let a = "[package]\nname = \"a-pkg\"\n";
    let files = sources(&[(ROOT_MANIFEST, root), ("crates/a/Cargo.toml", a)]);
    let graph = index_manifests(&files).expect("root package indexes");
    assert_eq!(
        node_labels(&graph),
        [("Cargo.toml", "root-pkg"), ("crates/a/Cargo.toml", "a-pkg")]
    );
    assert_eq!(graph.edges.len(), 1);
    assert_eq!(graph.edges[0].from, ROOT_MANIFEST);
    assert_eq!(graph.edges[0].to, "crates/a/Cargo.toml");
}

#[test]
fn package_only_root_is_single_node_without_edges() {
    let root = "[package]\nname = \"solo\"\n\n[dependencies]\next = \"1.0\"\n";
    let files = sources(&[(ROOT_MANIFEST, root)]);
    let graph = index_manifests(&files).expect("package-only root indexes");
    assert_eq!(node_labels(&graph), [("Cargo.toml", "solo")]);
    assert!(graph.edges.is_empty());
}

#[test]
fn malformed_manifests_are_parse_errors_not_empty_graphs() {
    let err = index_err(&[(ROOT_MANIFEST, "[workspace\n")]);
    assert_err!(err, CargoGraphError::Parse { ref path, .. } if path == ROOT_MANIFEST);
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", "[package\n"),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::Parse { ref path, .. } if path == "crates/a/Cargo.toml");
}

#[test]
fn missing_root_and_member_manifests_are_refused() {
    let err = index_err(&[("crates/a/Cargo.toml", A_PATH_DEP)]);
    assert_err!(err, CargoGraphError::MissingManifest { ref path } if path == ROOT_MANIFEST);
    let err = index_err(&[(ROOT_MANIFEST, ROOT), ("crates/a/Cargo.toml", A_PATH_DEP)]);
    assert_err!(err, CargoGraphError::MissingManifest { ref path } if path == "crates/b/Cargo.toml");
}

#[test]
fn glob_members_and_nonempty_exclude_are_refused() {
    let err = index_err(&[(ROOT_MANIFEST, "[workspace]\nmembers = [\"crates/*\"]\n")]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == ROOT_MANIFEST);
    let root = "[workspace]\nmembers = [\"crates/a\"]\nexclude = [\"crates/b\"]\n";
    let err = index_err(&[(ROOT_MANIFEST, root), ("crates/a/Cargo.toml", B_PLAIN)]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == ROOT_MANIFEST);
}

#[test]
fn nonempty_patch_is_refused() {
    let root = "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n\
        \n[patch.crates-io]\nfoo = { path = \"crates/b\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, root),
        ("crates/a/Cargo.toml", A_PATH_DEP),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == ROOT_MANIFEST);
}

#[test]
fn nested_workspace_member_is_refused() {
    let b = "[package]\nname = \"b-pkg\"\n\n[workspace]\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", A_PATH_DEP),
        ("crates/b/Cargo.toml", b),
    ]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == "crates/b/Cargo.toml");
}

#[test]
fn member_without_package_name_is_refused() {
    let b = "[package]\nversion = \"0.1.0\"\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", A_PATH_DEP),
        ("crates/b/Cargo.toml", b),
    ]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == "crates/b/Cargo.toml");
}

#[test]
fn non_member_path_dependency_is_refused() {
    let a = "[package]\nname = \"a-pkg\"\n\n[dependencies]\noutside = { path = \"../outside\" }\n";
    let outside = "[package]\nname = \"outside\"\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", a),
        ("crates/b/Cargo.toml", B_PLAIN),
        ("crates/outside/Cargo.toml", outside),
    ]);
    assert_err!(err, CargoGraphError::NonMemberDependency { ref path, ref target, .. }
        if path == "crates/a/Cargo.toml" && target == "crates/outside/Cargo.toml");
}

#[test]
fn escaping_path_dependency_is_refused() {
    let a =
        "[package]\nname = \"a-pkg\"\n\n[dependencies]\nesc = { path = \"../../../outside\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", a),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::PathOutsideRepository { ref path, ref declared, .. }
        if path == "crates/a/Cargo.toml" && declared == "../../../outside");
}

#[test]
fn package_name_mismatches_are_refused() {
    let alias = "[package]\nname = \"a-pkg\"\n\n[dependencies]\nfoo = { path = \"../b\", package = \"nope\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", alias),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::PackageNameMismatch { ref expected, ref actual, .. }
        if expected == "nope" && actual == "b-pkg");
    let keyed = "[package]\nname = \"a-pkg\"\n\n[dependencies]\nwrong = { path = \"../b\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", keyed),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::PackageNameMismatch { ref expected, ref actual, .. }
        if expected == "wrong" && actual == "b-pkg");
    let underscored =
        "[package]\nname = \"a-pkg\"\n\n[dependencies]\nb_pkg = { path = \"../b\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", underscored),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::PackageNameMismatch { ref expected, ref actual, .. }
        if expected == "b_pkg" && actual == "b-pkg");
    let alias_underscored = "[package]\nname = \"a-pkg\"\n\n[dependencies]\nfoo = { path = \"../b\", package = \"b_pkg\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", alias_underscored),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::PackageNameMismatch { ref expected, ref actual, .. }
        if expected == "b_pkg" && actual == "b-pkg");
}

#[test]
fn self_path_dependency_is_refused() {
    let a = "[package]\nname = \"a-pkg\"\n\n[dependencies]\na-pkg = { path = \".\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", a),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == "crates/a/Cargo.toml");
}

#[test]
fn unresolvable_inheritance_is_refused() {
    let a = "[package]\nname = \"a-pkg\"\n\n[dependencies]\nb-pkg = { workspace = true }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", a),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::UnresolvableInheritance { ref path, ref dependency, .. }
        if path == "crates/a/Cargo.toml" && dependency == "b-pkg");
}

#[test]
fn inherited_dependency_redefining_its_source_is_refused() {
    let root = "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n\
        \n[workspace.dependencies]\nb-pkg = { path = \"crates/b\" }\n";
    let a = "[package]\nname = \"a-pkg\"\n\n[dependencies]\nb-pkg = { workspace = true, path = \"../b\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, root),
        ("crates/a/Cargo.toml", a),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == "crates/a/Cargo.toml");
}

#[test]
fn unsupported_dependency_forms_are_refused() {
    let integer = "[package]\nname = \"a-pkg\"\n\n[dependencies]\nb-pkg = 3\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", integer),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == "crates/a/Cargo.toml");
    let both = "[package]\nname = \"a-pkg\"\n\n[dependencies]\nb-pkg = { path = \"../b\", git = \"https://example.invalid/r\" }\n";
    let err = index_err(&[
        (ROOT_MANIFEST, ROOT),
        ("crates/a/Cargo.toml", both),
        ("crates/b/Cargo.toml", B_PLAIN),
    ]);
    assert_err!(err, CargoGraphError::Unsupported { ref path, .. } if path == "crates/a/Cargo.toml");
}

#[test]
fn invalid_utf8_member_is_refused() {
    let files = vec![
        ManifestSource {
            path: ROOT_MANIFEST,
            content: ROOT.as_bytes(),
        },
        ManifestSource {
            path: "crates/a/Cargo.toml",
            content: A_PATH_DEP.as_bytes(),
        },
        ManifestSource {
            path: "crates/b/Cargo.toml",
            content: b"\xff\xfe",
        },
    ];
    let err = index_manifests(&files).expect_err("must fail");
    assert_err!(err, CargoGraphError::InvalidEncoding { ref path } if path == "crates/b/Cargo.toml");
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestRepo {
    root: PathBuf,
}

impl TestRepo {
    fn new() -> Self {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.tmp")
            .join(format!(
                "cargo-graph-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
        fs::create_dir_all(&root).expect("create test repo dir");
        let repo = TestRepo { root };
        repo.git(&["init", "-q", "--initial-branch=main", "."]);
        for args in [
            ["config", "user.email", "test@example.com"],
            ["config", "user.name", "Test"],
            ["config", "commit.gpgsign", "false"],
            ["config", "core.autocrlf", "false"],
        ] {
            repo.git(&args);
        }
        repo
    }

    fn git(&self, args: &[&str]) -> Vec<u8> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.root);
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            cmd.env_remove(name);
        }
        let output = cmd
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args)
            .output()
            .expect("run git");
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
        fs::write(dest, content).expect("write test file");
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        self.head_oid()
    }

    fn head_oid(&self) -> String {
        String::from_utf8_lossy(&self.git(&["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    }

    fn write_workspace(&self) {
        self.write("Cargo.toml", ROOT);
        self.write("crates/a/Cargo.toml", A_PATH_DEP);
        self.write("crates/b/Cargo.toml", B_PLAIN);
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn git_tree_graph_reads_committed_blobs_only() {
    let repo = TestRepo::new();
    repo.write_workspace();
    let head = repo.commit("base");
    repo.write("crates/a/Cargo.toml", "[package]\nname = \"a-pkg\"\n");
    let graph = build_graph_at_oid(&repo.root, &head).expect("committed graph builds");
    assert_eq!(graph.edges.len(), 1);
    assert_eq!(graph.edges[0].to, "crates/b/Cargo.toml");
}

#[test]
fn git_tree_symlink_member_is_non_regular() {
    let repo = TestRepo::new();
    repo.write("Cargo.toml", ROOT);
    repo.write("crates/a/Cargo.toml", A_PATH_DEP);
    repo.write("crates/b/Cargo.toml", B_PLAIN);
    repo.commit("base");
    repo.write("crates/target.txt", "crates/a/Cargo.toml\n");
    let blob = repo.git(&["hash-object", "-w", "crates/target.txt"]);
    let oid = String::from_utf8_lossy(&blob).trim().to_string();
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("120000,{oid},crates/b/Cargo.toml"),
    ]);
    repo.git(&["commit", "-q", "-m", "add symlink member"]);
    let head = repo.head_oid();
    let err = build_graph_at_oid(&repo.root, &head).expect_err("symlink member");
    assert_err!(err, CargoGraphError::NonRegularManifest { ref path, ref mode }
        if path == "crates/b/Cargo.toml" && mode == "120000");
}
