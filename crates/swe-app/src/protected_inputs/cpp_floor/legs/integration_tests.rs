//! Integration tests for the bound C++ legs over real Git
//! base/head pairs (see the unit tests in the parent module
//! for the synthetic parts mapping).

use super::*;
use crate::protected_inputs::ReviewInput;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;
use swe_model::Verdict;
use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

const IWORKFLOW_MATCH: &str = "\
name: cpp\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - id: ctest\n        run: ctest --test-dir build\n";

const IPIN: &str = "\
clang = \"19.1.1\"
clang_format = \"19.1.1\"
clang_tidy = \"19.1.1\"
cmake = \"4.1.3\"
ctest = \"4.1.3\"
ninja = \"1.12.1\"
generator = \"Ninja\"
";

fn toolchain_available() -> bool {
    let ok = ["LLVM_HOME", "CMAKE_HOME", "NINJA_HOME"]
        .iter()
        .all(|name| std::env::var(name).is_ok_and(|value| !value.is_empty()));
    if !ok {
        eprintln!("skipping: LLVM_HOME/CMAKE_HOME/NINJA_HOME not provisioned");
    }
    ok
}

fn ipolicy(units: &[(&str, &[&str])]) -> String {
    let mut text = "\
[cpp_floor]
project = \"native\"
recipe = \"native/CMakeLists.txt\"
pin_lock = \"tools/cpp-floor.lock\"
style_file = \"native/.clang-format\"
tidy_config = \"native/.clang-tidy\"
workflow = \".github/workflows/cpp-stage.yml\"
job = \"test\"
step = \"ctest\"
"
    .to_string();
    for (id, dirs) in units {
        let dirs = dirs
            .iter()
            .map(|dir| format!("\"{dir}\""))
            .collect::<Vec<_>>()
            .join(", ");
        text.push_str(&format!(
            "\n[[cpp_floor.unit]]\nid = \"{id}\"\ndirectories = [{dirs}]\n"
        ));
    }
    text.push_str("\n[cpp_floor.stage]\nid = \"unit\"\n");
    text
}

fn irule_text(id: &str, verifier: &str, severity: &str) -> String {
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

fn recipe(with_test: bool, extra_targets: &str) -> String {
    let test_line = if with_test {
        "add_test(NAME smoke COMMAND ${CMAKE_COMMAND} -E true)\n"
    } else {
        ""
    };
    format!(
        "cmake_minimum_required(VERSION 3.20)\n\
         project(cpp_floor_host CXX)\n\
         enable_testing()\n\
         add_library(core core/answer.cpp)\n\
         target_include_directories(core PRIVATE ${{CMAKE_CURRENT_SOURCE_DIR}})\n\
         {extra_targets}{test_line}"
    )
}

const ANSWER_H: &str = "#pragma once\n\nint answer();\n";
const ANSWER_CPP: &str = "#include \"answer.h\"\n\nint answer() { return 42; }\n";

/// A repo whose base commit holds every binding record the
/// shared check loads plus the declared C++ floor inputs.
fn irepo(
    policy: &str,
    recipe_text: &str,
    workflow: &str,
    pin: &str,
    extra_files: &[(&str, &str)],
) -> (IRepo, String) {
    let repo = IRepo::new();
    let mut files: Vec<(&str, String)> = vec![
        ("sample.py", "VALUE = 1\n".into()),
        ("tools/ruff.lock", "ruff = \"9.9.9\"\n".into()),
        ("tools/cpp-floor.lock", pin.into()),
        (".swe/policy.toml", policy.into()),
        ("native/CMakeLists.txt", recipe_text.into()),
        ("native/.clang-format", "BasedOnStyle: LLVM\n".into()),
        (
            "native/.clang-tidy",
            "Checks: 'modernize-use-nullptr'\n".into(),
        ),
        (".github/workflows/cpp-stage.yml", workflow.into()),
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
        files.push((path, irule_text(id, verifier, severity)));
    }
    for (path, content) in files {
        repo.write(path, &content);
    }
    for (path, content) in extra_files {
        repo.write(path, content);
    }
    let base = repo.commit("base");
    (repo, base)
}

static ICOUNTER: AtomicU64 = AtomicU64::new(0);

struct IRepo {
    root: std::path::PathBuf,
}

impl IRepo {
    fn new() -> Self {
        let counter = ICOUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-cpp-legs-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create test repo");
        let repo = IRepo { root };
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
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(dest, content).expect("write test file");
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

    fn check(&self, base: &str, head: &str) -> crate::CheckOutcome {
        crate::protected_inputs::check_protected(&self.root, base, head, None, ReviewInput::Absent)
    }
}

impl Drop for IRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn run_of<'a>(outcome: &'a crate::CheckOutcome, tool: &str) -> &'a Run {
    outcome
        .report
        .runs()
        .iter()
        .find(|run| run.tool == tool)
        .unwrap_or_else(|| panic!("run {tool} present in {:?}", outcome.report.runs()))
}

fn findings_of<'a>(outcome: &'a crate::CheckOutcome, rule: &str) -> Vec<&'a Finding> {
    outcome
        .report
        .findings()
        .iter()
        .filter(|finding| finding.rule_id == rule)
        .collect()
}

#[test]
fn clean_change_passes_every_bound_cpp_leg() {
    if !toolchain_available() {
        return;
    }
    let units = [("core", ["native/core"].as_slice())];
    let (repo, base) = irepo(
        &ipolicy(&units),
        &recipe(true, ""),
        IWORKFLOW_MATCH,
        IPIN,
        &[
            ("native/core/answer.h", ANSWER_H),
            ("native/core/answer.cpp", ANSWER_CPP),
        ],
    );
    repo.write(
        "native/core/answer.cpp",
        "#include \"answer.h\"\n\n// Computed.\nint answer() { return 42; }\n",
    );
    let head = repo.commit("head");

    let outcome = repo.check(&base, &head);
    assert_eq!(
        outcome.report.verdict(),
        Verdict::Pass,
        "findings: {:?}; runs: {:?}; reason: {:?}",
        outcome.report.findings(),
        outcome.report.runs(),
        outcome.report.reason()
    );
    for tool in [
        PIN_TOOL,
        CYCLE_TOOL,
        SUPPRESSION_TOOL,
        FORMAT_TOOL,
        COMPILER_TOOL,
        TIDY_TOOL,
        COLLECTION_TOOL,
    ] {
        let run = run_of(&outcome, tool);
        assert!(run.required, "{tool} must be required");
        assert_eq!(run.status, RunStatus::Completed, "{tool}: {:?}", run.reason);
    }
    for rule in ["DEP-001", "TST-006", "SUP-001", "CFG-002"] {
        assert!(
            findings_of(&outcome, rule).is_empty(),
            "{rule} must not fire"
        );
    }
    let collection = run_of(&outcome, COLLECTION_TOOL);
    assert!(
        collection.targets.iter().any(|token| token == "unit:core"),
        "collection credits the core unit: {:?}",
        collection.targets
    );
}

#[test]
fn bare_nolint_blocks_and_named_suppression_stays_green() {
    if !toolchain_available() {
        return;
    }
    let units = [("core", ["native/core"].as_slice())];

    let (repo, base) = irepo(
        &ipolicy(&units),
        &recipe(true, ""),
        IWORKFLOW_MATCH,
        IPIN,
        &[
            ("native/core/answer.h", ANSWER_H),
            ("native/core/answer.cpp", ANSWER_CPP),
        ],
    );
    repo.write(
        "native/core/answer.cpp",
        "#include \"answer.h\"\n\nint answer() { return 42; } // NOLINT\n",
    );
    let head = repo.commit("head");
    let outcome = repo.check(&base, &head);
    assert_eq!(outcome.report.verdict(), Verdict::Blocked);
    let hits = findings_of(&outcome, "SUP-001");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "native/core/answer.cpp");
    assert_eq!((hits[0].line, hits[0].column), (3, 32));
    assert_eq!(
        run_of(&outcome, SUPPRESSION_TOOL).status,
        RunStatus::Completed
    );

    let (repo, base) = irepo(
        &ipolicy(&units),
        &recipe(true, ""),
        IWORKFLOW_MATCH,
        IPIN,
        &[
            ("native/core/answer.h", ANSWER_H),
            ("native/core/answer.cpp", ANSWER_CPP),
        ],
    );
    repo.write(
        "native/core/answer.cpp",
        "#include \"answer.h\"\n\nint answer() { return 42; } // NOLINT(modernize-use-nullptr)\n",
    );
    let head = repo.commit("head");
    let outcome = repo.check(&base, &head);
    assert_eq!(
        outcome.report.verdict(),
        Verdict::Pass,
        "{:?}",
        outcome.report.runs()
    );
    assert!(findings_of(&outcome, "SUP-001").is_empty());
}

#[test]
fn zero_collection_blocks_and_unconfigurable_head_is_incomplete_not_zero() {
    if !toolchain_available() {
        return;
    }
    let units = [("core", ["native/core"].as_slice())];

    // A configured tree that lists no tests at all: the
    // stage really is empty, so TST-006 fires as a blocker.
    let (repo, base) = irepo(
        &ipolicy(&units),
        &recipe(false, ""),
        IWORKFLOW_MATCH,
        IPIN,
        &[
            ("native/core/answer.h", ANSWER_H),
            ("native/core/answer.cpp", ANSWER_CPP),
        ],
    );
    repo.write(
        "native/core/answer.cpp",
        "#include \"answer.h\"\n\n// Computed.\nint answer() { return 42; }\n",
    );
    let head = repo.commit("head");
    let outcome = repo.check(&base, &head);
    assert_eq!(
        outcome.report.verdict(),
        Verdict::Blocked,
        "{:?}",
        outcome.report.runs()
    );
    let hits = findings_of(&outcome, "TST-006");
    assert_eq!(hits.len(), 1);
    assert!(
        hits[0].message.contains("collected zero tests"),
        "{}",
        hits[0].message
    );
    assert_eq!(
        run_of(&outcome, COLLECTION_TOOL).status,
        RunStatus::Completed
    );

    // The head recipe cannot configure: nothing was listed,
    // so the stage is incomplete (2), never a measured zero.
    repo.write(
        "native/CMakeLists.txt",
        "cmake_minimum_required(VERSION 9.9)\nproject(cpp_floor_host CXX)\n",
    );
    let head = repo.commit("broken");
    let outcome = repo.check(&base, &head);
    assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
    assert!(findings_of(&outcome, "TST-006").is_empty());
    let collection = run_of(&outcome, COLLECTION_TOOL);
    assert_eq!(collection.status, RunStatus::Failed);
    assert!(
        collection
            .reason
            .clone()
            .expect("reason")
            .contains("incomplete"),
        "{:?}",
        collection.reason
    );
}

#[test]
fn wrong_pin_is_incomplete_and_wins_over_the_measured_suppression_finding() {
    if !toolchain_available() {
        return;
    }
    let units = [("core", ["native/core"].as_slice())];
    let bad_pin = IPIN.replace("\"19.1.1\"", "\"0.0.0\"");
    let (repo, base) = irepo(
        &ipolicy(&units),
        &recipe(true, ""),
        IWORKFLOW_MATCH,
        &bad_pin,
        &[
            ("native/core/answer.h", ANSWER_H),
            ("native/core/answer.cpp", ANSWER_CPP),
        ],
    );
    repo.write(
        "native/core/answer.cpp",
        "#include \"answer.h\"\n\nint answer() { return 42; } // NOLINT\n",
    );
    let head = repo.commit("head");
    let outcome = repo.check(&base, &head);
    // Child precedence: incomplete (2) wins over blocked
    // (1), and the measured finding is still recorded.
    assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
    let sup = findings_of(&outcome, "SUP-001");
    assert_eq!(sup.len(), 1);
    assert_eq!(sup[0].path, "native/core/answer.cpp");
    let pin_hits = findings_of(&outcome, "CFG-002");
    assert_eq!(pin_hits.len(), 1);
    assert_eq!(pin_hits[0].path, "tools/cpp-floor.lock");
    let pin_run = run_of(&outcome, PIN_TOOL);
    assert_eq!(pin_run.status, RunStatus::VersionMismatch);
    assert_eq!(
        run_of(&outcome, SUPPRESSION_TOOL).status,
        RunStatus::Completed
    );
    assert_eq!(run_of(&outcome, COLLECTION_TOOL).status, RunStatus::Failed);
}

#[test]
fn partial_database_is_incomplete_never_clean_or_zero() {
    if !toolchain_available() {
        return;
    }
    let units = [("core", ["native/core"].as_slice())];
    let (repo, base) = irepo(
        &ipolicy(&units),
        &recipe(true, ""),
        IWORKFLOW_MATCH,
        IPIN,
        &[
            ("native/core/answer.h", ANSWER_H),
            ("native/core/answer.cpp", ANSWER_CPP),
        ],
    );
    // A changed TU the recipe never declares has no compile
    // context: the requested scope cannot be measured.
    repo.write("native/core/extra.cpp", "int extra() { return 1; }\n");
    let head = repo.commit("head");
    let outcome = repo.check(&base, &head);
    assert_eq!(
        outcome.report.verdict(),
        Verdict::Incomplete,
        "{:?}",
        outcome.report.runs()
    );
    assert_eq!(run_of(&outcome, CYCLE_TOOL).status, RunStatus::Failed);
    assert_eq!(run_of(&outcome, COLLECTION_TOOL).status, RunStatus::Failed);
    assert!(findings_of(&outcome, "DEP-001").is_empty());
    assert!(findings_of(&outcome, "TST-006").is_empty());
    let reason = outcome.report.reason().expect("incomplete reason");
    assert!(reason.contains("compile context"), "{reason}");
}

#[test]
fn new_include_edge_closing_a_cycle_is_a_dep001_finding() {
    if !toolchain_available() {
        return;
    }
    let units = [("core", ["native/core"].as_slice())];
    let (repo, base) = irepo(
        &ipolicy(&units),
        &recipe(true, ""),
        IWORKFLOW_MATCH,
        IPIN,
        &[
            (
                "native/core/answer.h",
                "#pragma once\n\n#include \"b.h\"\n\nint answer();\n",
            ),
            (
                "native/core/b.h",
                "#pragma once\n\ninline int b_value() {\n  return 1;\n}\n",
            ),
            ("native/core/answer.cpp", ANSWER_CPP),
        ],
    );
    repo.write(
        "native/core/b.h",
        "#pragma once\n\n#include \"answer.h\"\n\ninline int b_value() {\n  return 1;\n}\n",
    );
    let head = repo.commit("head");
    let outcome = repo.check(&base, &head);
    assert_eq!(
        outcome.report.verdict(),
        Verdict::Blocked,
        "{:?}",
        outcome.report.runs()
    );
    let hits = findings_of(&outcome, "DEP-001");
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].path, "native/core/b.h");
    assert_eq!(hits[0].line, 3);
    assert_eq!(run_of(&outcome, CYCLE_TOOL).status, RunStatus::Completed);
}

#[test]
fn changed_shared_header_pulls_the_other_unit_into_the_requested_scope() {
    if !toolchain_available() {
        return;
    }
    let units = [
        ("core", ["native/core", "native/common"].as_slice()),
        ("util", ["native/util", "native/common"].as_slice()),
    ];
    let extra_targets = "add_library(util util/util.cpp)\n\
         target_include_directories(util PRIVATE ${CMAKE_CURRENT_SOURCE_DIR})\n";
    let (repo, base) = irepo(
        &ipolicy(&units),
        &recipe(true, extra_targets),
        IWORKFLOW_MATCH,
        IPIN,
        &[
            ("native/core/answer.h", ANSWER_H),
            ("native/core/answer.cpp", ANSWER_CPP),
            (
                "native/common/shared.h",
                "#pragma once\n\ninline int shared_value() {\n  return 7;\n}\n",
            ),
            (
                "native/util/util.cpp",
                "#include \"common/shared.h\"\n\nint util_value() { return shared_value(); }\n",
            ),
        ],
    );
    repo.write(
        "native/common/shared.h",
        "#pragma once\n\n// Shared.\ninline int shared_value() {\n  return 7;\n}\n",
    );
    let head = repo.commit("head");
    let outcome = repo.check(&base, &head);
    assert_eq!(
        outcome.report.verdict(),
        Verdict::Pass,
        "{:?}",
        outcome.report.runs()
    );
    let cycle = run_of(&outcome, CYCLE_TOOL);
    assert!(
        cycle.requested.iter().any(|token| token == "unit:core")
            && cycle.requested.iter().any(|token| token == "unit:util"),
        "both consuming units are requested: {:?}",
        cycle.requested
    );
    let format = run_of(&outcome, FORMAT_TOOL);
    assert!(
        format
            .targets
            .iter()
            .any(|path| path == "native/util/util.cpp"),
        "the unchanged util TU is measured: {:?}",
        format.targets
    );
    let collection = run_of(&outcome, COLLECTION_TOOL);
    assert!(
        collection.targets.iter().any(|token| token == "unit:util"),
        "collection credits util too: {:?}",
        collection.targets
    );
}

#[test]
fn without_opt_in_no_cpp_leg_runs_and_no_toolchain_is_needed() {
    // No [cpp_floor] declaration at the base: the check must
    // not resolve, probe, or spawn any C++ tool. This test
    // needs no toolchain environment to be meaningful.
    let units = [("core", ["native/core"].as_slice())];
    let _ = units;
    let (repo, base) = irepo(
        "",
        &recipe(true, ""),
        IWORKFLOW_MATCH,
        IPIN,
        &[
            ("native/core/answer.h", ANSWER_H),
            ("native/core/answer.cpp", ANSWER_CPP),
        ],
    );
    repo.write(
        "native/core/answer.cpp",
        "#include \"answer.h\"\n\nint answer() { return 43; }  // NOLINT\n",
    );
    let head = repo.commit("head");
    let outcome = repo.check(&base, &head);
    for tool in [
        PIN_TOOL,
        CYCLE_TOOL,
        SUPPRESSION_TOOL,
        FORMAT_TOOL,
        COMPILER_TOOL,
        TIDY_TOOL,
        COLLECTION_TOOL,
    ] {
        assert!(
            outcome.report.runs().iter().all(|run| run.tool != tool),
            "{tool} must not run without opt-in: {:?}",
            outcome.report.runs()
        );
    }
    assert!(findings_of(&outcome, "CFG-002").is_empty());
    assert!(findings_of(&outcome, "SUP-001").is_empty());
}
