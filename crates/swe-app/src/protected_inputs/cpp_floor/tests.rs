use super::{BINDING_TOOL, FloorGate, load_gate};
use crate::protected_inputs::{ReviewInput, check_protected};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use swe_model::{RunStatus, Verdict};
use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

const PIN_B: &str = "\
clang = \"19.1.1\"
clang_format = \"19.1.1\"
clang_tidy = \"19.1.1\"
cmake = \"4.1.3\"
ctest = \"4.1.3\"
ninja = \"1.12.1\"
generator = \"Ninja\"
";

const PIN_H: &str = "\
clang = \"20.0.0\"
clang_format = \"20.0.0\"
clang_tidy = \"20.0.0\"
cmake = \"4.1.3\"
ctest = \"4.1.3\"
ninja = \"1.12.1\"
generator = \"Ninja\"
";

const WORKFLOW_B: &str = "\
name: cpp
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: ctest
        run: ctest --test-dir build
";

const WORKFLOW_H: &str = "\
name: cpp-changed
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: ctest
        run: ctest --test-dir other
";

fn policy(project_unit_dir: &str) -> String {
    format!(
        "[cpp_floor]\n\
         project = \"native\"\n\
         recipe = \"native/CMakeLists.txt\"\n\
         pin_lock = \"tools/cpp-floor.lock\"\n\
         style_file = \"native/.clang-format\"\n\
         tidy_config = \"native/.clang-tidy\"\n\
         workflow = \".github/workflows/cpp-stage.yml\"\n\
         job = \"test\"\n\
         step = \"ctest\"\n\
         \n\
         [[cpp_floor.unit]]\n\
         id = \"core\"\n\
         directories = [\"{project_unit_dir}\"]\n\
         \n\
         [cpp_floor.stage]\n\
         id = \"unit\"\n"
    )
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

/// Files every repo in this module needs for `check_protected`
/// to load its base bindings, plus the C++ declaration inputs.
fn base_files(policy_text: &str) -> Vec<(&str, String)> {
    let mut files: Vec<(&str, String)> = vec![
        ("sample.py", "VALUE = 1\n".into()),
        ("tools/ruff.lock", "ruff = \"9.9.9\"\n".into()),
        ("tools/cpp-floor.lock", PIN_B.into()),
        (".swe/policy.toml", policy_text.into()),
        (
            "native/CMakeLists.txt",
            "cmake_minimum_required(VERSION 3.20)\n".into(),
        ),
        ("native/.clang-format", "BasedOnStyle: LLVM\n".into()),
        ("native/.clang-tidy", "Checks: '*'\n".into()),
        ("native/core/main.cpp", "int main() { return 0; }\n".into()),
        (".github/workflows/cpp-stage.yml", WORKFLOW_B.into()),
    ];
    for (path, id, verifier, severity) in [
        (
            "rules/SUP-001.toml",
            "SUP-001",
            VERIFIER_SUPPRESSION,
            "error",
        ),
        ("rules/CFG-002.toml", "CFG-002", VERIFIER_PIN, "error"),
        (
            "rules/DEP-001.toml",
            "DEP-001",
            "check:cpp/include-graph",
            "error",
        ),
        (
            "rules/TST-006.toml",
            "TST-006",
            "check:cpp/stage-mapping",
            "error",
        ),
        ("rules/DEP-004.toml", "DEP-004", VERIFIER_BUDGET, "advisory"),
        ("rules/SCP-001.toml", "SCP-001", VERIFIER_SCOPE, "error"),
    ] {
        files.push((path, rule_text(id, verifier, severity)));
    }
    files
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
            "aw-swe-cpp-floor-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create test repo");
        let repo = TestRepo { root };
        repo.git(&["init", "-q", "--initial-branch=main", "."]);
        repo.git(&["config", "user.email", "test@example.com"]);
        repo.git(&["config", "user.name", "Test"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed");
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
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("rev-parse");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
}

#[test]
fn absent_at_base_stays_disabled_and_head_cannot_enable_it() {
    let repo = TestRepo::new();
    for (path, content) in base_files("") {
        repo.write(path, &content);
    }
    // No declaration inputs are consulted at the base: the
    // pin and workflow files exist but nothing opts in.
    let base = repo.commit("base");
    repo.write(".swe/policy.toml", &policy("native/core"));
    let head = repo.commit("head");

    assert!(matches!(load_gate(&repo.root, &base), FloorGate::Disabled));
    // Control: the same declaration binds when it is the base.
    assert!(matches!(load_gate(&repo.root, &head), FloorGate::Bound(_)));
}

#[test]
fn invalid_at_base_is_failed_not_disabled() {
    let repo = TestRepo::new();
    let bad = policy("native/core").replace("tools/cpp-floor.lock", "tools/other.lock");
    for (path, content) in base_files(&bad) {
        repo.write(path, &content);
    }
    let base = repo.commit("base");

    match load_gate(&repo.root, &base) {
        FloorGate::Failed(reason) => {
            assert!(reason.contains("C++ floor declaration"), "{reason}");
            assert!(reason.contains("bad pin_lock reference"), "{reason}");
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn missing_reference_at_base_is_failed() {
    let repo = TestRepo::new();
    for (path, content) in base_files(&policy("native/core")) {
        if path != "native/.clang-tidy" {
            repo.write(path, &content);
        }
    }
    let base = repo.commit("base");

    match load_gate(&repo.root, &base) {
        FloorGate::Failed(reason) => {
            assert!(reason.contains("tidy config reference"), "{reason}");
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn bound_gate_reads_pin_workflow_and_scope_at_base_only() {
    let repo = TestRepo::new();
    for (path, content) in base_files(&policy("native/core")) {
        repo.write(path, &content);
    }
    let base = repo.commit("base");
    // Head rewrites every effective input: pin, workflow,
    // graph scope in the policy, recipe, and trusted configs.
    repo.write("tools/cpp-floor.lock", PIN_H);
    repo.write(".github/workflows/cpp-stage.yml", WORKFLOW_H);
    repo.write(".swe/policy.toml", &policy("native/other"));
    repo.write(
        "native/CMakeLists.txt",
        "cmake_minimum_required(VERSION 9.9)\n",
    );
    repo.write("native/.clang-format", "BasedOnStyle: Google\n");
    repo.write("native/.clang-tidy", "Checks: 'other-*'\n");
    let _head = repo.commit("head");

    match load_gate(&repo.root, &base) {
        FloorGate::Bound(prepared) => {
            assert_eq!(prepared.pin.clang, "19.1.1");
            assert_eq!(prepared.workflow.as_deref(), Some(WORKFLOW_B));
            assert_eq!(prepared.floor.units[0].directories, ["native/core"]);
            assert_eq!(prepared.floor.recipe, "native/CMakeLists.txt");
            assert_eq!(prepared.floor.style_file, "native/.clang-format");
            assert_eq!(prepared.floor.tidy_config, "native/.clang-tidy");
            assert_eq!(prepared.floor.workflow, ".github/workflows/cpp-stage.yml");
        }
        other => panic!("expected Bound, got {other:?}"),
    }
}

#[test]
fn head_changes_to_declared_inputs_are_cfg001_drift() {
    let repo = TestRepo::new();
    for (path, content) in base_files(&policy("native/core")) {
        repo.write(path, &content);
    }
    let base = repo.commit("base");
    repo.write("tools/cpp-floor.lock", PIN_H);
    repo.write(".github/workflows/cpp-stage.yml", WORKFLOW_H);
    repo.write(".swe/policy.toml", &policy("native/other"));
    repo.write(
        "native/CMakeLists.txt",
        "cmake_minimum_required(VERSION 9.9)\n",
    );
    repo.write("native/.clang-format", "BasedOnStyle: Google\n");
    repo.write("native/.clang-tidy", "Checks: 'other-*'\n");
    let head = repo.commit("head");

    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    // The bound legs run over this pair and cannot complete:
    // the head recipe cannot configure a database, so the
    // verdict is incomplete beside the measured drift.
    assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
    let cfg_paths: Vec<&str> = outcome
        .report
        .findings()
        .iter()
        .filter(|finding| finding.rule_id == "CFG-001")
        .map(|finding| finding.path.as_str())
        .collect();
    for expected in [
        "tools/cpp-floor.lock",
        "native/CMakeLists.txt",
        "native/.clang-format",
        "native/.clang-tidy",
        ".github/workflows/cpp-stage.yml",
        ".swe/policy.toml",
    ] {
        assert!(
            cfg_paths.contains(&expected),
            "missing CFG-001 for {expected}; got {cfg_paths:?}"
        );
    }
    // A bound declaration runs its legs; it adds a binding
    // run only when the declaration itself cannot load.
    assert!(
        outcome
            .report
            .runs()
            .iter()
            .all(|run| run.tool != BINDING_TOOL),
        "bound gate must not add a binding run"
    );
}

#[test]
fn head_only_declaration_adds_no_cpp_binding_run() {
    let repo = TestRepo::new();
    for (path, content) in base_files("") {
        repo.write(path, &content);
    }
    let base = repo.commit("base");
    repo.write(".swe/policy.toml", &policy("native/core"));
    let head = repo.commit("head");

    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    assert!(
        outcome
            .report
            .runs()
            .iter()
            .all(|run| run.tool != BINDING_TOOL),
        "head-only declaration must not bind: {:?}",
        outcome.report.runs()
    );
    // The head policy edit itself is ordinary protected drift.
    assert!(
        outcome
            .report
            .findings()
            .iter()
            .any(|finding| { finding.rule_id == "CFG-001" && finding.path == ".swe/policy.toml" })
    );
}

#[test]
fn invalid_base_declaration_is_incomplete_not_absent() {
    let repo = TestRepo::new();
    let bad = policy("native/core").replace("tools/cpp-floor.lock", "tools/other.lock");
    for (path, content) in base_files(&bad) {
        repo.write(path, &content);
    }
    let base = repo.commit("base");
    repo.write("native/core/main.cpp", "int main() { return 1; }\n");
    let head = repo.commit("head");

    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
    let binding = outcome
        .report
        .runs()
        .iter()
        .find(|run| run.tool == BINDING_TOOL)
        .expect("failed binding run");
    assert_eq!(binding.status, RunStatus::Failed);
    assert!(binding.required);
    let reason = binding.reason.clone().expect("binding reason");
    assert!(reason.contains("bad pin_lock reference"), "{reason}");
}
