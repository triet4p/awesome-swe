use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_model::Verdict;
use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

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
            "aw-swe-protected-applicability-test-{}-{counter}-{nanos}",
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
        String::from_utf8_lossy(&self.git(&["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn rule_text(id: &str, verifier: &str, severity: &str) -> String {
    let (kind, required, precedence) = if id == "DEP-004" {
        ("advisory", false, "default")
    } else {
        ("hard", true, "floor")
    };
    format!(
        "id = \"{id}\"\n\
         version = 1\n\
         kind = \"{kind}\"\n\
         claim = \"{id} claim\"\n\
         trigger = [\"git\"]\n\
         applies = {{ include = [\"**\"], exclude = [] }}\n\
         verifier = \"{verifier}\"\n\
         predicate = \"{id} predicate\"\n\
         binding = {{ gate = \"gate\", required = {required}, severity = \"{severity}\" }}\n\
         precedence = \"{precedence}\"\n\
         verdict = \"code\"\n\
         bypass = []\n\
         fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
         evidence = []\n\
         status = \"active\"\n\
         owner = \"aw-swe\"\n"
    )
}

const ALL_RULES: [(&str, &str, &str, &str); 4] = [
    (
        "rules/SUP-001.toml",
        "SUP-001",
        VERIFIER_SUPPRESSION,
        "error",
    ),
    ("rules/CFG-002.toml", "CFG-002", VERIFIER_PIN, "error"),
    ("rules/DEP-004.toml", "DEP-004", VERIFIER_BUDGET, "advisory"),
    ("rules/SCP-001.toml", "SCP-001", VERIFIER_SCOPE, "error"),
];

/// Two-commit repo whose base holds only the named valid binding
/// records; the head adds exactly one file at `head_path`.
fn two_commit(valid_ids: &[&str], head_path: &str) -> (TestRepo, String, String) {
    let repo = TestRepo::new();
    repo.write("main.go", "package main\n");
    for (path, id, verifier, severity) in ALL_RULES {
        if valid_ids.contains(&id) {
            repo.write(path, &rule_text(id, verifier, severity));
        }
    }
    let base = repo.commit("base");
    let content = if head_path.ends_with(".py") {
        "VALUE = 1\n"
    } else {
        "package other\n"
    };
    repo.write(head_path, content);
    let head = repo.commit("head");
    (repo, base, head)
}

fn check(repo: &TestRepo, base: &str, head: &str, request: bool) -> CheckOutcome {
    let scope_request = request.then_some(scope::ScopeRequest {
        task: "task",
        scope_ref: "scope-ref",
    });
    check_protected(&repo.root, base, head, scope_request, ReviewInput::Absent)
}

#[test]
fn go_change_without_any_binding_records_passes() {
    let (repo, base, head) = two_commit(&[], "other.go");
    let outcome = check(&repo, &base, &head, false);
    assert_eq!(outcome.report.verdict(), Verdict::Pass);
    assert!(outcome.report.reason().is_none());
    assert_eq!(outcome.report.runs().len(), 1);
    assert_eq!(outcome.report.runs()[0].tool, PROTECTED_INPUTS_TOOL);
}

#[test]
fn python_change_requires_suppression_pin_and_budget_records() {
    let cases: [(&[&str], &str); 3] = [
        (&[], "rules/SUP-001.toml"),
        (&["SUP-001"], "rules/CFG-002.toml"),
        (&["SUP-001", "CFG-002"], "rules/DEP-004.toml"),
    ];
    for (valid_ids, missing_path) in cases {
        let (repo, base, head) = two_commit(valid_ids, "sample.py");
        let outcome = check(&repo, &base, &head, false);
        assert_eq!(outcome.report.verdict().code(), 2, "{missing_path}");
        let reason = outcome.report.reason().expect("reason recorded");
        assert!(
            reason.contains(&format!("{missing_path}: missing at base")),
            "{reason}"
        );
    }
}

#[test]
fn scope_record_required_only_with_a_scope_request() {
    let (repo, base, head) = two_commit(&["SUP-001", "CFG-002", "DEP-004"], "other.go");
    let outcome = check(&repo, &base, &head, false);
    assert_eq!(outcome.report.verdict(), Verdict::Pass);
    let outcome = check(&repo, &base, &head, true);
    assert_eq!(outcome.report.verdict().code(), 2);
    let reason = outcome.report.reason().expect("reason recorded");
    assert!(
        reason.contains("rules/SCP-001.toml: missing at base"),
        "{reason}"
    );
}

#[test]
fn loader_reads_no_inapplicable_record_at_the_base() {
    let (repo, base, _head) = two_commit(&[], "other.go");
    let loaded = base_bindings::load_bindings(
        &repo.root,
        &base,
        crate::applicability::BindingsApplicability::new(false, false),
    )
    .expect("no applicable binding loads");
    assert!(loaded.suppression.is_none());
    assert!(loaded.pin.is_none());
    assert!(loaded.budget.is_none());
    assert!(loaded.scope.is_none());

    let err = base_bindings::load_bindings(
        &repo.root,
        &base,
        crate::applicability::BindingsApplicability::new(true, false),
    )
    .expect_err("Python targets require the suppression record");
    assert_eq!(err.path, "rules/SUP-001.toml");
    let err = base_bindings::load_bindings(
        &repo.root,
        &base,
        crate::applicability::BindingsApplicability::new(false, true),
    )
    .expect_err("a scope request requires the scope record");
    assert_eq!(err.path, "rules/SCP-001.toml");
}

#[test]
fn pure_diff_selector_agrees_with_execution_changeset_applicability() {
    for (head_path, expected_python) in [
        ("sample.py", true),
        ("README.md", false),
        ("services/api/app.py", true),
    ] {
        let (repo, base, head) = two_commit(&[], head_path);
        let diff = swe_context::scope_diff::collect_trees(&repo.root, &base, &head).expect("diff");
        let selected = crate::applicability::python_targets_from_diff(&diff);
        let changeset = git::collect_resolved(&repo.root, &base, &head).expect("changeset");
        assert_eq!(selected, changeset.python_paths(), "{head_path}");
        assert_eq!(
            crate::applicability::BindingsApplicability::new(!selected.is_empty(), false)
                .required_verifiers(),
            if expected_python {
                &[VERIFIER_SUPPRESSION, VERIFIER_PIN, VERIFIER_BUDGET][..]
            } else {
                &[][..]
            },
            "{head_path}"
        );
    }
}
