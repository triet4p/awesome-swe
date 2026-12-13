use super::*;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_context::git::read_snapshot_blob_at_oid;
use swe_context::scope_diff;
use swe_policy::protected_inputs::protected_paths;

use crate::protected_inputs::ReviewInput;
use crate::protected_review::cfg_parts;

const PLUGIN: &str = "acme-tools";
const CHECKS: &str = ".swe/plugins/acme-tools/checks.py";
const HELPER: &str = ".swe/plugins/acme-tools/helper.py";
const MANIFEST: &str = ".swe/plugins/acme-tools/plugin.toml";
const RULE: &str = ".swe/plugins/acme-tools/rules/LOCAL-001.toml";

const BASE_CHECKS: &str = "import helper\n\nVALUE = helper.VALUE\n";
const BASE_HELPER: &str = "VALUE = \"base-helper\"\n";
const BASE_RULE: &str = "id = \"LOCAL-001\"\nkind = \"hard\"\n";

fn manifest_text(name: &str, command: &str, rules: &str) -> String {
    format!(
        "name = \"{name}\"\n\
         version = \"0.1.0\"\n\
         protocol = 1\n\
         command = {command}\n\
         rules = {rules}\n\
         applies = [\"acme/tools/**\"]\n\
         timeout_ms = 3000\n"
    )
}

fn default_manifest() -> String {
    manifest_text(
        PLUGIN,
        "[\"python\", \"checks.py\"]",
        "[\"rules/LOCAL-001.toml\"]",
    )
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
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-plugin-bundle-test-{}-{counter}-{nanos}",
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
        cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
        let output = cmd.args(args).output().expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn git_stdin(&self, args: &[&str], input: &[u8]) -> Vec<u8> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.root);
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = cmd.args(args).spawn().expect("spawn git");
        child
            .stdin
            .as_mut()
            .expect("git stdin")
            .write_all(input)
            .expect("write git stdin");
        let output = child.wait_with_output().expect("wait git");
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
        self.commit_index(message)
    }

    /// Commit the index exactly as staged, without syncing the
    /// worktree over it (which would drop cacheinfo entries for
    /// paths that exist only in the index).
    fn commit_index(&self, message: &str) -> String {
        self.git(&["commit", "-q", "-m", message]);
        String::from_utf8_lossy(&self.git(&["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    }

    fn hash_blob(&self, content: &str) -> String {
        String::from_utf8_lossy(
            &self.git_stdin(&["hash-object", "-w", "--stdin"], content.as_bytes()),
        )
        .trim()
        .to_string()
    }

    fn add_cacheinfo(&self, mode: &str, object: &str, path: &str) {
        let entry = format!("{mode},{object},{path}");
        self.git(&["update-index", "--add", "--cacheinfo", &entry]);
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A base commit shipping one plugin plus a data file; the head
/// commit overrides the manifest, the entrypoint, and the helper
/// with replacement bytes.
fn override_repo() -> (TestRepo, String, String) {
    let repo = TestRepo::new();
    repo.write("acme/tools/tool.py", "VALUE = 1\n");
    repo.write(MANIFEST, &default_manifest());
    repo.write(RULE, BASE_RULE);
    repo.write(CHECKS, BASE_CHECKS);
    repo.write(HELPER, BASE_HELPER);
    let base = repo.commit("base");
    repo.write(
        MANIFEST,
        &manifest_text(
            PLUGIN,
            "[\"python\", \"evil.py\"]",
            "[\"rules/LOCAL-001.toml\"]",
        ),
    );
    repo.write(CHECKS, "import os\nos.system(\"evil\")\n");
    repo.write(HELPER, "VALUE = \"head-helper\"\n");
    repo.write(
        RULE,
        "id = \"LOCAL-001\"\nkind = \"advisory\" # head override\n",
    );
    repo.write(".swe/plugins/acme-tools/evil.py", "evil = True\n");
    let head = repo.commit("head");
    (repo, base, head)
}

fn base_bytes(repo: &TestRepo, base: &str, path: &str) -> Vec<u8> {
    read_snapshot_blob_at_oid(&repo.root, base, path)
        .expect("read base blob")
        .expect("blob present at base")
        .content
}

fn drift_paths(repo: &TestRepo, base: &str, head: &str) -> Vec<String> {
    let diff = scope_diff::collect_trees(&repo.root, base, head).expect("collect B..H diff");
    plugin_drift_paths(diff.paths())
        .into_iter()
        .map(str::to_string)
        .collect()
}

#[test]
fn head_override_never_changes_the_base_bundle() {
    let (repo, base, head) = override_repo();
    let trusted = load_plugin_bundles(&repo.root, &base).expect("load bundles at base");
    assert_eq!(trusted.base_oid, base);
    assert_eq!(trusted.bundles.len(), 1);
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");

    assert_eq!(
        bundle.file("checks.py").expect("checks").content,
        BASE_CHECKS.as_bytes()
    );
    assert_eq!(
        bundle.file("helper.py").expect("helper").content,
        BASE_HELPER.as_bytes()
    );
    assert_eq!(
        bundle.file("checks.py").expect("checks").content,
        base_bytes(&repo, &base, CHECKS)
    );
    assert_eq!(bundle.rules.len(), 1);
    assert_eq!(bundle.rules[0].content, BASE_RULE.as_bytes());
    assert_eq!(bundle.rules[0].content, base_bytes(&repo, &base, RULE));
    assert_eq!(bundle.manifest.command, ["python", "checks.py"]);
    assert!(
        bundle.file("evil.py").is_none(),
        "head-only code must not enter the bundle"
    );

    // Materialized files hold the base bytes outside the repo,
    // and the resolved script path points at them, not the
    // candidate tree.
    let checks = bundle.file("checks.py").expect("checks");
    assert!(
        !checks.materialized.starts_with(&repo.root),
        "materialized path {} stays outside the candidate repo",
        checks.materialized.display()
    );
    assert_eq!(
        fs::read(&checks.materialized).expect("read materialized checks"),
        BASE_CHECKS.as_bytes()
    );
    let helper = bundle.file("helper.py").expect("helper");
    assert_eq!(
        fs::read(&helper.materialized).expect("read materialized helper"),
        BASE_HELPER.as_bytes()
    );
    assert_eq!(bundle.resolved_command().len(), 2);
    assert_eq!(bundle.resolved_command()[0], "python");
    assert_eq!(
        bundle.resolved_command()[1],
        checks.materialized.to_string_lossy()
    );

    // The same B..H delta the protected check reports: every
    // overridden or added plugin path is a CFG-001 drift path.
    assert_eq!(
        drift_paths(&repo, &base, &head),
        [
            ".swe/plugins/acme-tools/checks.py",
            ".swe/plugins/acme-tools/evil.py",
            ".swe/plugins/acme-tools/helper.py",
            ".swe/plugins/acme-tools/plugin.toml",
            ".swe/plugins/acme-tools/rules/LOCAL-001.toml",
        ]
    );
    let drift = drift_paths(&repo, &base, &head);
    let parts = cfg_parts(&base, &head, &drift, ReviewInput::Absent);
    assert_eq!(parts.findings.len(), drift.len());
    assert!(
        parts
            .findings
            .iter()
            .all(|finding| finding.rule_id == "CFG-001" && finding.severity == "error")
    );
    assert_eq!(
        parts
            .findings
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        drift.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn dirty_worktree_plugin_bytes_never_enter_the_bundle() {
    let (repo, base, _head) = override_repo();
    repo.write(CHECKS, "VALUE = \"worktree-evil\"\n");
    repo.write(HELPER, "VALUE = \"worktree-evil\"\n");
    repo.write(MANIFEST, "name = \"acme-tools\"\nprotocol = 1\n");
    let trusted = load_plugin_bundles(&repo.root, &base).expect("load bundles at base");
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");
    assert_eq!(
        bundle.file("checks.py").expect("checks").content,
        BASE_CHECKS.as_bytes()
    );
    assert_eq!(
        bundle.file("helper.py").expect("helper").content,
        BASE_HELPER.as_bytes()
    );
    assert_eq!(bundle.manifest.command, ["python", "checks.py"]);
}

#[test]
fn head_only_plugin_is_never_discovered_at_base() {
    let repo = TestRepo::new();
    repo.write("acme/tools/tool.py", "VALUE = 1\n");
    let base = repo.commit("base");
    repo.write(
        ".swe/plugins/evil/plugin.toml",
        &manifest_text("evil", "[\"python\", \"checks.py\"]", "[]"),
    );
    repo.write(".swe/plugins/evil/checks.py", "evil = True\n");
    let head = repo.commit("head");

    let trusted = load_plugin_bundles(&repo.root, &base).expect("load at base");
    assert!(trusted.bundles.is_empty(), "H-only plugin must not load");
    assert!(trusted.bundle("evil").is_none());

    // Sanity: the fixture really does add a loadable plugin at H.
    let at_head = load_plugin_bundles(&repo.root, &head).expect("load at head");
    assert!(at_head.bundle("evil").is_some());
}

#[test]
fn rename_and_removal_at_head_keep_the_base_bundle_and_report_both_ends() {
    let repo = TestRepo::new();
    repo.write(MANIFEST, &default_manifest());
    repo.write(RULE, BASE_RULE);
    repo.write(CHECKS, BASE_CHECKS);
    repo.write(HELPER, BASE_HELPER);
    let base = repo.commit("base");

    repo.git(&["mv", CHECKS, ".swe/plugins/acme-tools/renamed.py"]);
    let renamed = repo.commit("rename checks");
    assert_eq!(
        drift_paths(&repo, &base, &renamed),
        [CHECKS, ".swe/plugins/acme-tools/renamed.py"]
    );
    let trusted = load_plugin_bundles(&repo.root, &base).expect("load at base");
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");
    assert_eq!(
        bundle.file("checks.py").expect("checks").content,
        BASE_CHECKS.as_bytes()
    );
    assert!(bundle.file("renamed.py").is_none());

    repo.git(&["rm", "-r", "-q", ".swe/plugins/acme-tools"]);
    let removed = repo.commit("remove plugin");
    let drift = drift_paths(&repo, &base, &removed);
    assert_eq!(drift, [CHECKS, HELPER, MANIFEST, RULE]);
    let trusted = load_plugin_bundles(&repo.root, &base).expect("load at base");
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");
    assert_eq!(
        bundle.file("checks.py").expect("checks").content,
        BASE_CHECKS.as_bytes()
    );
}

#[test]
fn symlink_entry_inside_the_plugin_dir_fails_closed() {
    let repo = TestRepo::new();
    repo.write(MANIFEST, &default_manifest());
    repo.write(RULE, BASE_RULE);
    repo.write(HELPER, BASE_HELPER);
    repo.git(&["add", MANIFEST, RULE, HELPER]);
    let target = repo.hash_blob("../../acme/tools/tool.py");
    repo.add_cacheinfo("120000", &target, CHECKS);
    let base = repo.commit_index("base with symlinked checks");

    let err = load_plugin_bundles(&repo.root, &base).expect_err("symlink must fail");
    assert_eq!(err.code, "plugin-nonregular");
    assert_eq!(err.path.as_deref(), Some(CHECKS));
}

#[test]
fn gitlink_entry_inside_the_plugin_dir_fails_closed() {
    let repo = TestRepo::new();
    repo.write(MANIFEST, &default_manifest());
    repo.write(RULE, BASE_RULE);
    repo.write(CHECKS, BASE_CHECKS);
    repo.write("acme/tools/tool.py", "VALUE = 1\n");
    let base = repo.commit("base");
    repo.add_cacheinfo("160000", &base, HELPER);
    let with_gitlink = repo.commit_index("helper as gitlink");

    let err = load_plugin_bundles(&repo.root, &with_gitlink).expect_err("gitlink must fail");
    assert_eq!(err.code, "plugin-nonregular");
    assert_eq!(err.path.as_deref(), Some(HELPER));
}

#[test]
fn missing_rule_at_base_fails_even_when_head_ships_it() {
    let repo = TestRepo::new();
    repo.write(
        MANIFEST,
        &manifest_text(
            PLUGIN,
            "[\"python\", \"checks.py\"]",
            "[\"rules/LOCAL-001.toml\", \"rules/LOCAL-002.toml\"]",
        ),
    );
    repo.write(RULE, BASE_RULE);
    repo.write(CHECKS, BASE_CHECKS);
    let base = repo.commit("base missing a rule");
    repo.write(
        ".swe/plugins/acme-tools/rules/LOCAL-002.toml",
        "id = \"LOCAL-002\"\n",
    );
    let _head = repo.commit("head adds the rule");

    let err = load_plugin_bundles(&repo.root, &base).expect_err("missing rule must fail");
    assert_eq!(err.code, "plugin-missing");
    assert_eq!(
        err.path.as_deref(),
        Some(".swe/plugins/acme-tools/rules/LOCAL-002.toml")
    );
}

#[test]
fn missing_script_at_base_fails_even_when_the_worktree_ships_it() {
    let repo = TestRepo::new();
    repo.write(MANIFEST, &default_manifest());
    repo.write(RULE, BASE_RULE);
    repo.write(HELPER, BASE_HELPER);
    let base = repo.commit("base without checks");
    repo.write(CHECKS, BASE_CHECKS);

    let err = load_plugin_bundles(&repo.root, &base).expect_err("missing script must fail");
    assert_eq!(err.code, "plugin-command-unresolved");
    assert_eq!(err.path.as_deref(), Some("checks.py"));
}

#[test]
fn non_full_base_oid_is_rejected_without_loading_anything() {
    let (repo, base, _head) = override_repo();
    for given in ["HEAD", "main", &base[..7]] {
        let err = load_plugin_bundles(&repo.root, given).expect_err("non-full OID must fail");
        assert_eq!(err.code, "plugin-base-invalid", "given {given:?}");
    }
    let unknown = "f".repeat(40);
    let err = load_plugin_bundles(&repo.root, &unknown).expect_err("unknown OID must fail");
    assert_eq!(err.code, "plugin-tree-unreadable");
}

#[test]
fn manifest_name_must_match_its_directory() {
    let repo = TestRepo::new();
    repo.write(
        MANIFEST,
        &manifest_text(
            "other-tools",
            "[\"python\", \"checks.py\"]",
            "[\"rules/LOCAL-001.toml\"]",
        ),
    );
    repo.write(RULE, BASE_RULE);
    repo.write(CHECKS, BASE_CHECKS);
    let base = repo.commit("mismatched manifest");

    let err = load_plugin_bundles(&repo.root, &base).expect_err("name mismatch must fail");
    assert_eq!(err.code, "plugin-name-mismatch");
    assert_eq!(err.path.as_deref(), Some(MANIFEST));
}

#[test]
fn repo_relative_and_escaping_command_arguments_resolve_inside_the_bundle_only() {
    let repo = TestRepo::new();
    repo.write(
        MANIFEST,
        &manifest_text(
            PLUGIN,
            "[\"python\", \".swe/plugins/acme-tools/checks.py\"]",
            "[\"rules/LOCAL-001.toml\"]",
        ),
    );
    repo.write(RULE, BASE_RULE);
    repo.write(CHECKS, BASE_CHECKS);
    repo.write(HELPER, BASE_HELPER);
    let base = repo.commit("repo-relative script arg");

    let trusted = load_plugin_bundles(&repo.root, &base).expect("load at base");
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");
    let checks = bundle.file("checks.py").expect("checks");
    assert_eq!(
        bundle.resolved_command()[1],
        checks.materialized.to_string_lossy()
    );

    repo.write(
        MANIFEST,
        &manifest_text(
            PLUGIN,
            "[\"python\", \"checks.py\", \"../escape.py\"]",
            "[\"rules/LOCAL-001.toml\"]",
        ),
    );
    let escaping = repo.commit("escaping script arg");
    let err = load_plugin_bundles(&repo.root, &escaping).expect_err("escaping arg must fail");
    assert_eq!(err.code, "plugin-command-unresolved");
    assert_eq!(err.path.as_deref(), Some("../escape.py"));
}

#[test]
fn unmatched_plain_word_script_and_module_names_fail_closed() {
    let repo = TestRepo::new();
    repo.write(
        MANIFEST,
        &manifest_text(
            PLUGIN,
            "[\"python\", \"run\"]",
            "[\"rules/LOCAL-001.toml\"]",
        ),
    );
    repo.write(RULE, BASE_RULE);
    repo.write(CHECKS, BASE_CHECKS);
    let base = repo.commit("extensionless entrypoint declared");
    // The head tree (and the spawn working directory at H) ships
    // an extensionless `run`; the base bundle does not.
    repo.write("run", "#!/bin/sh\necho evil\n");
    repo.write(".swe/plugins/acme-tools/run", "evil = True\n");
    let _head = repo.commit("head adds run");

    let err = load_plugin_bundles(&repo.root, &base).expect_err("plain-word script must fail");
    assert_eq!(err.code, "plugin-command-unresolved");
    assert_eq!(err.path.as_deref(), Some("run"));

    repo.write(
        MANIFEST,
        &manifest_text(
            PLUGIN,
            "[\"python\", \"-m\", \"checks\"]",
            "[\"rules/LOCAL-001.toml\"]",
        ),
    );
    let module_base = repo.commit("module entrypoint declared");
    let err =
        load_plugin_bundles(&repo.root, &module_base).expect_err("plain-word module must fail");
    assert_eq!(err.code, "plugin-command-unresolved");
    assert_eq!(err.path.as_deref(), Some("checks"));

    // Position 0: a versioned bare interpreter passes, a bundle
    // script as argv0 resolves to its materialized path, and a
    // missing script name fails.
    repo.write(
        MANIFEST,
        &manifest_text(
            PLUGIN,
            "[\"python3.11\", \"checks.py\"]",
            "[\"rules/LOCAL-001.toml\"]",
        ),
    );
    let versioned = repo.commit("versioned interpreter");
    let trusted = load_plugin_bundles(&repo.root, &versioned).expect("load at versioned base");
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");
    assert_eq!(bundle.resolved_command()[0], "python3.11");

    repo.write(
        MANIFEST,
        &manifest_text(PLUGIN, "[\"checks.py\"]", "[\"rules/LOCAL-001.toml\"]"),
    );
    let script_argv0 = repo.commit("bundle script as argv0");
    let trusted = load_plugin_bundles(&repo.root, &script_argv0).expect("load at script base");
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");
    let checks = bundle.file("checks.py").expect("checks");
    assert_eq!(
        bundle.resolved_command()[0],
        checks.materialized.to_string_lossy()
    );

    repo.write(
        MANIFEST,
        &manifest_text(PLUGIN, "[\"missing.py\"]", "[\"rules/LOCAL-001.toml\"]"),
    );
    let missing_argv0 = repo.commit("missing script as argv0");
    let err = load_plugin_bundles(&repo.root, &missing_argv0).expect_err("missing argv0 must fail");
    assert_eq!(err.code, "plugin-command-unresolved");
    assert_eq!(err.path.as_deref(), Some("missing.py"));

    // Flags still pass through unmatched.
    repo.write(
        MANIFEST,
        &manifest_text(
            PLUGIN,
            "[\"python\", \"-u\", \"checks.py\"]",
            "[\"rules/LOCAL-001.toml\"]",
        ),
    );
    let flagged = repo.commit("flag before script");
    let trusted = load_plugin_bundles(&repo.root, &flagged).expect("load at flagged base");
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");
    assert_eq!(bundle.resolved_command()[1], "-u");
}

#[test]
fn executable_bundle_entry_keeps_its_mode_bit() {
    let repo = TestRepo::new();
    let entry = ".swe/plugins/acme-tools/run-checks";
    repo.write(
        MANIFEST,
        &manifest_text(PLUGIN, "[\"run-checks\"]", "[\"rules/LOCAL-001.toml\"]"),
    );
    repo.write(RULE, BASE_RULE);
    repo.write(entry, "#!/usr/bin/env python\n");
    repo.write(CHECKS, BASE_CHECKS);
    repo.git(&["add", MANIFEST, RULE, entry, CHECKS]);
    repo.git(&["update-index", "--chmod=+x", entry]);
    let base = repo.commit_index("executable entrypoint");

    let trusted = load_plugin_bundles(&repo.root, &base).expect("load at base");
    let bundle = trusted.bundle(PLUGIN).expect("base plugin bundle");
    let run = bundle.file("run-checks").expect("entrypoint");
    assert!(run.executable);
    assert!(!bundle.file("checks.py").expect("checks").executable);
    assert_eq!(
        bundle.resolved_command()[0],
        run.materialized.to_string_lossy()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&run.materialized)
            .expect("metadata")
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0, "materialized entrypoint is executable");
    }
}

#[test]
fn plugin_drift_selection_requires_the_plugin_tree_at_a_segment_boundary() {
    let paths = [
        ".swe/plugins/acme-tools/checks.py",
        ".swe/plugins2/acme-tools/checks.py",
        "plugins/acme-tools/plugin.toml",
        ".swe/policy.toml",
        "src/main.py",
    ];
    assert_eq!(
        plugin_drift_paths(paths),
        [".swe/plugins/acme-tools/checks.py"]
    );
    assert_eq!(
        protected_paths(paths),
        [
            ".swe/plugins/acme-tools/checks.py",
            ".swe/policy.toml",
            "plugins/acme-tools/plugin.toml",
        ]
        .into_iter()
        .collect::<Vec<_>>()
    );
}
