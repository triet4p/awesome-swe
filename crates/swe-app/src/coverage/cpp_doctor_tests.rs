//! Real doctor runs over Git base/head pairs. The fixture
//! mirrors the bound C++ legs integration shape: a base commit
//! holding every catalog record the shared check loads plus
//! the declared floor inputs, then one clean head change.

use crate::coverage::{CoverageLanguage, CoverageReport, CoverageStatus};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;
use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

const WORKFLOW_MATCH: &str = "\
name: cpp\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - id: ctest\n        run: ctest --test-dir build\n";

const TOOLCHAIN_PIN: &str = "\
clang = \"19.1.1\"\n\
clang_format = \"19.1.1\"\n\
clang_tidy = \"19.1.1\"\n\
cmake = \"4.1.3\"\n\
ctest = \"4.1.3\"\n\
ninja = \"1.12.1\"\n\
generator = \"Ninja\"\n\
";

const ANSWER_H: &str = "#pragma once\n\nint answer();\n";
const ANSWER_CPP: &str = "#include \"answer.h\"\n\nint answer() { return 42; }\n";
const ANSWER_CPP_HEAD: &str =
    "#include \"answer.h\"\n\n// Computed.\nint answer() { return 42; }\n";

fn toolchain_available() -> bool {
    let ok = ["LLVM_HOME", "CMAKE_HOME", "NINJA_HOME"]
        .iter()
        .all(|name| std::env::var(name).is_ok_and(|value| !value.is_empty()));
    if !ok {
        eprintln!("skipping: LLVM_HOME/CMAKE_HOME/NINJA_HOME not provisioned");
    }
    ok
}

fn policy_text() -> String {
    "\
[cpp_floor]
project = \"native\"
recipe = \"native/CMakeLists.txt\"
pin_lock = \"tools/cpp-floor.lock\"
style_file = \"native/.clang-format\"
tidy_config = \"native/.clang-tidy\"
workflow = \".github/workflows/cpp-stage.yml\"
job = \"test\"
step = \"ctest\"

[[cpp_floor.unit]]
id = \"core\"
directories = [\"native/core\"]

[cpp_floor.stage]
id = \"unit\"
"
    .to_string()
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

fn recipe_text(with_test: bool) -> String {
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
         {test_line}"
    )
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestRepo {
    root: std::path::PathBuf,
}

impl TestRepo {
    fn new() -> Self {
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-cpp-doctor-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create test repo");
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
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn repo_with(policy: &str, with_test: bool) -> (TestRepo, String) {
    let repo = TestRepo::new();
    let mut files: Vec<(&str, String)> = vec![
        ("tools/cpp-floor.lock", TOOLCHAIN_PIN.to_string()),
        (".swe/policy.toml", policy.to_string()),
        ("native/CMakeLists.txt", recipe_text(with_test)),
        ("native/.clang-format", "BasedOnStyle: LLVM\n".to_string()),
        (
            "native/.clang-tidy",
            "Checks: 'modernize-use-nullptr'\n".to_string(),
        ),
        (
            ".github/workflows/cpp-stage.yml",
            WORKFLOW_MATCH.to_string(),
        ),
        ("native/core/answer.h", ANSWER_H.to_string()),
        ("native/core/answer.cpp", ANSWER_CPP.to_string()),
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
    for (path, content) in &files {
        repo.write(path, content);
    }
    let base = repo.commit("base");
    (repo, base)
}

fn cpp_row<'a>(report: &'a CoverageReport, rule_id: &str) -> &'a crate::coverage::CoverageRow {
    report
        .rows
        .iter()
        .find(|row| row.language == CoverageLanguage::Cpp && row.rule_id == rule_id)
        .unwrap_or_else(|| panic!("cpp {rule_id} row present in {report:?}"))
}

#[test]
fn doctor_over_real_clean_pair_covers_each_cpp_axis() {
    if !toolchain_available() {
        return;
    }
    let (repo, base) = repo_with(&policy_text(), true);
    repo.write("native/core/answer.cpp", ANSWER_CPP_HEAD);
    let head = repo.commit("head");

    let evaluated = crate::coverage::run_coverage(&repo.root, &base, &head);
    assert_eq!(evaluated.exit_code, 0, "{evaluated:?}");
    assert_eq!(evaluated.rows.len(), 3, "{evaluated:?}");
    for rule_id in ["DEP-001", "TST-006", "SUP-001"] {
        assert_eq!(cpp_row(&evaluated, rule_id).status, CoverageStatus::Covered);
    }
    let cycles = cpp_row(&evaluated, "DEP-001");
    assert!(
        cycles.requested.iter().any(|token| token == "unit:core"),
        "{cycles:?}"
    );
    assert!(
        cycles
            .covered
            .iter()
            .any(|path| path == "native/core/answer.cpp"),
        "{cycles:?}"
    );
    let stage = cpp_row(&evaluated, "TST-006");
    assert_eq!(stage.requested, stage.covered, "{stage:?}");
    assert!(
        stage.requested.iter().any(|token| token == "unit:core"),
        "{stage:?}"
    );
    let suppression = cpp_row(&evaluated, "SUP-001");
    assert_eq!(
        suppression.covered,
        ["native/core/answer.cpp"],
        "{suppression:?}"
    );
}

#[test]
fn doctor_over_real_zero_collection_gaps_only_the_cpp_stage_row() {
    if !toolchain_available() {
        return;
    }
    let (repo, base) = repo_with(&policy_text(), false);
    repo.write("native/core/answer.cpp", ANSWER_CPP_HEAD);
    let head = repo.commit("head");

    let evaluated = crate::coverage::run_coverage(&repo.root, &base, &head);
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
    let stage = cpp_row(&evaluated, "TST-006");
    assert_eq!(stage.status, CoverageStatus::Gap, "{stage:?}");
    assert!(
        stage.gaps.iter().any(|gap| gap.contains("collected zero")),
        "{stage:?}"
    );
    for rule_id in ["DEP-001", "SUP-001"] {
        assert_eq!(
            cpp_row(&evaluated, rule_id).status,
            CoverageStatus::Covered,
            "{evaluated:?}"
        );
    }
}

#[test]
fn doctor_over_undeclared_pair_contributes_no_cpp_rows() {
    let (repo, base) = repo_with("", true);
    repo.write("native/core/answer.cpp", ANSWER_CPP_HEAD);
    let head = repo.commit("head");

    let evaluated = crate::coverage::run_coverage(&repo.root, &base, &head);
    assert_eq!(evaluated.exit_code, 0, "{evaluated:?}");
    assert!(
        evaluated
            .rows
            .iter()
            .all(|row| row.language != CoverageLanguage::Cpp),
        "{evaluated:?}"
    );
}
