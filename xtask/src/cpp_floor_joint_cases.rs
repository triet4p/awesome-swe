//! Joint-language doctor cases for the C++ floor gate: one
//! base declaring the Python, Rust, Java, and C++ floors
//! under a single policy proves a single
//! `doctor --coverage` report carrying every language's
//! covered axes over one clean head touching all four
//! languages, with a C++-only include-graph gap beside
//! covered Python, Rust, and Java rows as the negative
//! control.

use serde_json::Value;

use crate::cpp_floor::{assert_cpp_row_covered, assert_cpp_row_gap, write_cpp_joint_floor_base};
use crate::java_floor::assert_java_row_covered;
use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::head_with;
use crate::python_floor::{
    assert_doctor_covered, coverage_row, doctor_coverage_at, tracked, tracked_text,
};
use crate::release_support::{GitRepo, Services, Suite, parse_json};
use crate::rust_floor::assert_rust_row_covered;

const B_H: &str = "native/core/b.h";
const ANSWER_CPP: &str = "native/core/answer.cpp";
const API_SERVICE_JAVA: &str = "src/main/java/com/example/api/ApiService.java";
const C_RS: &str = "src/c.rs";
const COLLECTION_TOKENS: [&str; 2] = ["module:.", "profile:integration"];
const CLEAN_GRAPH_PATHS: [&str; 3] = [
    "src/main/java/com/example/api/Api.java",
    API_SERVICE_JAVA,
    "src/main/java/com/example/core/Core.java",
];
const RUST_COLLECTION_TOKENS: [&str; 5] = [
    "stage:rust-unit",
    "job:test",
    "step:cargo-test",
    "feature:fixture",
    "target:any",
];
const RUST_COLLECTION_TARGETS: [&str; 2] = ["src/lib.rs", "tests/fixture_test.rs"];
const RUST_GRAPH_PATHS: [&str; 4] = ["src/a.rs", "src/b.rs", "src/c.rs", "src/lib.rs"];

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/cpp-floor/joint/base/.swe/policy.toml",
        "fixtures/cpp-floor/base/native/CMakeLists.txt",
        "fixtures/cpp-floor/base/native/core/b.h",
        "fixtures/cpp-floor/green/native/core/b.h",
        "fixtures/java-floor/joint/base/.swe/policy.toml",
        "fixtures/java-floor/green/src/main/java/com/example/api/ApiService.java",
        "fixtures/rust-floor/base/src/c.rs",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }

    let joint_repo = GitRepo::create(&services.git_exe, &services.scratch_root, "cpp-floor-joint")?;
    write_cpp_joint_floor_base(services, &joint_repo)?;
    let joint_base = joint_repo.commit_all("joint fixture base")?;

    let base_c = tracked_text(services, "fixtures/rust-floor/base/src/c.rs")?;
    let note_c = mutate(
        &base_c,
        "    3\n",
        "    // fixture note\n    3\n",
        "base c.rs body",
    )?;
    let green_a = tracked(services, "fixtures/DEP-001/green/src/a.py")?;
    let green_sample = tracked(services, "fixtures/SUP-001/green/sample.py")?;
    let green_service = tracked(
        services,
        "fixtures/java-floor/green/src/main/java/com/example/api/ApiService.java",
    )?;
    let green_b_h = tracked(services, "fixtures/cpp-floor/green/native/core/b.h")?;
    let green_b_h_text = tracked_text(services, "fixtures/cpp-floor/green/native/core/b.h")?;
    let unresolved_b_h = mutate(
        &green_b_h_text,
        "#include \"gamma.h\"\n",
        "#include \"gamma.h\"\n#include \"unresolved-fixture.h\"\n",
        "green b.h include",
    )?;

    let write_joint_head = |repo: &GitRepo, gap: bool| -> Result<(), String> {
        repo.write("src/a.py", &green_a)?;
        repo.write("src/sample.py", &green_sample)?;
        repo.write(C_RS, note_c.as_bytes())?;
        repo.write(API_SERVICE_JAVA, &green_service)?;
        if gap {
            repo.write(B_H, unresolved_b_h.as_bytes())?;
        } else {
            repo.write(B_H, &green_b_h)?;
        }
        Ok(())
    };

    // Clean joint doctor: one head touching every language,
    // so one report must carry all thirteen covered rows:
    // the twelve core language/axis rows (three per language)
    // plus the supplementary Python SUP-003 row, which never
    // substitutes for the Python SUP-001 legibility axis.
    let clean_head = head_with(&joint_repo, &joint_base, "joint clean head", |repo| {
        write_joint_head(repo, false)
    })?;
    let out = doctor_coverage_at(services, &joint_repo, &joint_base, &clean_head, &[])?;
    suite.expect_exit("joint-doctor-clean-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "joint-doctor-clean", &out.stdout) {
        assert_doctor_covered(suite, &report, &joint_base, &clean_head);
        assert_joint_rows(suite, "joint-doctor-clean", &report, 13);
        assert_cpp_row_covered(suite, &report, "DEP-001", &["unit:core"], &[ANSWER_CPP]);
        assert_cpp_row_covered(suite, &report, "TST-006", &["unit:core"], &["unit:core"]);
        assert_cpp_row_covered(suite, &report, "SUP-001", &[B_H], &[B_H]);
        assert_java_row_covered(
            suite,
            &report,
            "DEP-001",
            &CLEAN_GRAPH_PATHS,
            &CLEAN_GRAPH_PATHS,
        );
        assert_java_row_covered(
            suite,
            &report,
            "TST-006",
            &COLLECTION_TOKENS,
            &COLLECTION_TOKENS,
        );
        assert_java_row_covered(
            suite,
            &report,
            "SUP-001",
            &[API_SERVICE_JAVA],
            &[API_SERVICE_JAVA],
        );
        assert_rust_row_covered(
            suite,
            &report,
            "DEP-001",
            &RUST_GRAPH_PATHS,
            &RUST_GRAPH_PATHS,
        );
        assert_rust_row_covered(
            suite,
            &report,
            "TST-006",
            &RUST_COLLECTION_TOKENS,
            &RUST_COLLECTION_TARGETS,
        );
        assert_rust_row_covered(suite, &report, "SUP-001", &[C_RS], &[C_RS]);
    }

    // The same clean changes plus a C++ header include the
    // pinned compile context cannot resolve: include
    // extraction cannot complete, so only the C++ graph axis
    // gaps by name while every Python, Rust, and Java row —
    // and the C++ stage and suppression axes — stay covered.
    let gap_head = head_with(&joint_repo, &joint_base, "joint cpp gap head", |repo| {
        write_joint_head(repo, true)
    })?;
    let out = doctor_coverage_at(services, &joint_repo, &joint_base, &gap_head, &[])?;
    suite.expect_exit("joint-doctor-gap-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "joint-doctor-gap", &out.stdout) {
        suite.check(
            "joint-doctor-gap-exit-code",
            report.get("exit_code").and_then(Value::as_i64) == Some(2),
            &format!(
                "expected coverage exit_code 2; got {}",
                report.get("exit_code").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_joint_rows(suite, "joint-doctor-gap", &report, 12);
        assert_cpp_row_gap(
            suite,
            "joint-doctor-gap",
            &report,
            "DEP-001",
            "did not complete",
        );
        assert_cpp_row_covered(suite, &report, "TST-006", &["unit:core"], &["unit:core"]);
        assert_cpp_row_covered(suite, &report, "SUP-001", &[B_H], &[B_H]);
        assert_java_row_covered(
            suite,
            &report,
            "DEP-001",
            &CLEAN_GRAPH_PATHS,
            &CLEAN_GRAPH_PATHS,
        );
        assert_java_row_covered(
            suite,
            &report,
            "TST-006",
            &COLLECTION_TOKENS,
            &COLLECTION_TOKENS,
        );
        assert_java_row_covered(
            suite,
            &report,
            "SUP-001",
            &[API_SERVICE_JAVA],
            &[API_SERVICE_JAVA],
        );
        assert_rust_row_covered(
            suite,
            &report,
            "DEP-001",
            &RUST_GRAPH_PATHS,
            &RUST_GRAPH_PATHS,
        );
        assert_rust_row_covered(
            suite,
            &report,
            "TST-006",
            &RUST_COLLECTION_TOKENS,
            &RUST_COLLECTION_TARGETS,
        );
        assert_rust_row_covered(suite, &report, "SUP-001", &[C_RS], &[C_RS]);
        for rule in ["DEP-001", "TST-006", "SUP-001", "SUP-003"] {
            assert_row_covered_status(suite, "joint-doctor-gap", &report, rule, "python");
        }
    }

    let mut fixtures_after: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_after.push(tracked(services, rel)?);
    }
    suite.check(
        "joint-fixtures-unchanged",
        fixtures_after == fixtures_before,
        "tracked fixture bytes changed during the suite",
    );
    Ok(())
}

/// Assert the report carries at least the thirteen rows of
/// the four declared floors (twelve core axes plus the
/// supplementary Python SUP-003 row), with `covered` of them
/// covered.
fn assert_joint_rows(suite: &mut Suite, name: &str, report: &Value, covered: usize) {
    let rows = report
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let covered_count = rows
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) == Some("covered"))
        .count();
    suite.check(
        &format!("{name}-rows"),
        rows.len() >= 13 && covered_count == covered,
        &format!(
            "expected at least thirteen language/axis rows with {covered} covered; rows: {rows:?}"
        ),
    );
}

fn assert_row_covered_status(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    language: &str,
) {
    let row = coverage_row(report, rule, language);
    let ok = row.is_some_and(|row| {
        row.get("status").and_then(Value::as_str) == Some("covered")
            && row
                .get("gaps")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            && row
                .get("requested")
                .and_then(Value::as_array)
                .is_some_and(|values| !values.is_empty())
    });
    suite.check(
        &format!("{name}-{language}-{rule}-covered"),
        ok,
        &format!(
            "expected covered {language} {rule} row over a non-empty request; rows: {}",
            report.get("rows").cloned().unwrap_or(Value::Null)
        ),
    );
}
