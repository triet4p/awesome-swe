//! C++ coverage tests over synthetic reports: per-axis and
//! per-unit gaps, absence versus gap, other-language and
//! native evidence never borrowed, and shared-workflow
//! attribution confined to the C++ leg's own shapes.

use super::*;
use crate::coverage::java::JavaCoverageFacts;
use crate::coverage::{
    CoverageLanguage, CoverageReport, CoverageStatus, RustCoverageFacts, evaluate_coverage,
};
use crate::python_coverage::PythonCoverageFacts;
use swe_model::{Finding, Report, Run, RunStatus};

const PIN: &str = "0.11.13";
const WORKFLOW: &str = ".github/workflows/fixture-stage.yml";
const CPP_TOKENS: &[&str] = &["unit:core", "unit:util", "config:0123abcdef"];

fn bound() -> AxisBinding {
    AxisBinding {
        valid: true,
        detail: None,
    }
}

fn run(tool: &str, requested: &[&str], targets: &[&str]) -> Run {
    Run {
        tool: tool.to_string(),
        required: true,
        status: RunStatus::Completed,
        rules: Vec::new(),
        targets: targets.iter().map(|p| (*p).to_string()).collect(),
        requested: requested.iter().map(|p| (*p).to_string()).collect(),
        unsupported: Vec::new(),
        version: None,
        native_exit: Some(0),
        reason: None,
    }
}

fn failed_run(tool: &str, requested: &[&str], reason: &str) -> Run {
    Run {
        status: RunStatus::Failed,
        reason: Some(reason.to_string()),
        ..run(tool, requested, &[])
    }
}

fn finding(rule_id: &str, path: &str, message: &str) -> Finding {
    Finding {
        rule_id: rule_id.to_string(),
        severity: "error".to_string(),
        path: path.to_string(),
        line: 1,
        column: 1,
        message: message.to_string(),
    }
}

fn report(findings: Vec<Finding>, runs: Vec<Run>, reason: Option<&str>) -> Report {
    Report::new(
        Some("base".to_string()),
        Some("head".to_string()),
        findings,
        runs,
        reason.map(str::to_string),
    )
}

fn evaluate(
    report: &Report,
    python: &PythonCoverageFacts,
    rust: &RustCoverageFacts,
    java: &JavaCoverageFacts,
    cpp: &CppCoverageFacts,
) -> CoverageReport {
    evaluate_coverage(report, python, rust, java, cpp, Vec::new())
}

fn row<'a>(
    report: &'a CoverageReport,
    language: CoverageLanguage,
    rule_id: &str,
) -> &'a crate::coverage::CoverageRow {
    report
        .rows
        .iter()
        .find(|row| row.language == language && row.rule_id == rule_id)
        .unwrap_or_else(|| panic!("{language:?} {rule_id} row present in {report:?}"))
}

fn assert_status(
    report: &CoverageReport,
    language: CoverageLanguage,
    rule_id: &str,
    expected: CoverageStatus,
) {
    assert_eq!(
        row(report, language, rule_id).status,
        expected,
        "{report:?}"
    );
}

fn assert_gap_contains(
    report: &CoverageReport,
    language: CoverageLanguage,
    rule_id: &str,
    needle: &str,
) {
    let gap_row = row(report, language, rule_id);
    assert_eq!(gap_row.status, CoverageStatus::Gap, "{gap_row:?}");
    assert!(
        gap_row.gaps.iter().any(|gap| gap.contains(needle)),
        "{gap_row:?}"
    );
}

fn python_ok() -> PythonCoverageFacts {
    PythonCoverageFacts {
        declared: true,
        floor_bound: true,
        cycles_binding: bound(),
        stage_binding: bound(),
        stale_binding: bound(),
        suppression_binding: bound(),
        stage_mapping: Some(MappingFact::Matched),
        ruff_pin: Some(PIN.to_string()),
        stage_id: Some("unit".to_string()),
        workflow: Some(WORKFLOW.to_string()),
        stage_paths: vec!["tests/test_stage.txt".to_string()],
        ..PythonCoverageFacts::default()
    }
}

fn rust_ok() -> RustCoverageFacts {
    RustCoverageFacts {
        declared: true,
        floor_bound: true,
        cycles_binding: bound(),
        stage_binding: bound(),
        suppression_binding: bound(),
        stage_id: Some("unit".to_string()),
        workflow: Some(WORKFLOW.to_string()),
        ..RustCoverageFacts::default()
    }
}

fn java_ok() -> JavaCoverageFacts {
    JavaCoverageFacts {
        declared: true,
        floor_bound: true,
        cycles_binding: bound(),
        stage_binding: bound(),
        suppression_binding: bound(),
        stage_mapping: Some(MappingFact::Matched),
        stage_id: Some("unit".to_string()),
        workflow: Some(WORKFLOW.to_string()),
        ..JavaCoverageFacts::default()
    }
}

fn cpp_unit(id: &str, dir: &str) -> CppUnitFact {
    CppUnitFact {
        id: id.to_string(),
        directories: vec![dir.to_string()],
    }
}

fn cpp_ok() -> CppCoverageFacts {
    CppCoverageFacts {
        declared: true,
        floor_bound: true,
        cycles_binding: bound(),
        stage_binding: bound(),
        suppression_binding: bound(),
        stage_mapping: Some(MappingFact::Matched),
        stage_id: Some("unit".to_string()),
        workflow: Some(WORKFLOW.to_string()),
        units: vec![
            cpp_unit("core", "native/core"),
            cpp_unit("util", "native/util"),
        ],
        ..CppCoverageFacts::default()
    }
}

fn python_runs() -> Vec<Run> {
    let mut lint = run("ruff", &["sample.py"], &["sample.py"]);
    lint.version = Some(PIN.to_string());
    vec![
        run("dep-001:import-cycles", &["src/a.py"], &["src/a.py"]),
        run(
            "pytest",
            &["tests/test_stage.txt"],
            &["tests/test_stage.txt"],
        ),
        lint,
        run("sup-001:python-suppression", &["sample.py"], &["sample.py"]),
    ]
}

fn rust_runs() -> Vec<Run> {
    vec![
        run(
            "dep-001:rust-import-cycles",
            &["crates/example/src/lib.rs"],
            &["crates/example/src/lib.rs"],
        ),
        run(
            "cargo-test",
            &["stage:unit", "job:test", "step:cargo-test"],
            &["crates/example/tests/it.rs"],
        ),
        run(
            "sup-001:rust-suppression",
            &["crates/example/src/lib.rs"],
            &["crates/example/src/lib.rs"],
        ),
    ]
}

fn java_runs() -> Vec<Run> {
    vec![
        run(
            "dep-001:java-import-cycles",
            &["src/A.java"],
            &["src/A.java"],
        ),
        run(
            "maven-surefire",
            &["module:services/api", "profile:ci"],
            &["module:services/api", "profile:ci"],
        ),
        run("sup-001:java-suppression", &["src/A.java"], &["src/A.java"]),
    ]
}

fn cpp_runs() -> Vec<Run> {
    vec![
        run(
            CYCLES_TOOL,
            CPP_TOKENS,
            &["native/core/main.cpp", "native/util/util.cpp"],
        ),
        run(COLLECTION_TOOL, CPP_TOKENS, CPP_TOKENS),
        run(
            SUPPRESSION_TOOL,
            &["native/core/main.cpp"],
            &["native/core/main.cpp"],
        ),
    ]
}

fn cpp_native_runs() -> Vec<Run> {
    vec![
        run(
            "cfg-002:cpp-toolchain",
            &["tools/cpp-floor.lock"],
            &["tools/cpp-floor.lock"],
        ),
        run("clang-format", &["unit:core"], &["native/core/main.cpp"]),
        run("clang++", &["unit:core"], &["native/core/main.cpp"]),
        run("clang-tidy", &["unit:core"], &["native/core/main.cpp"]),
    ]
}

fn all_runs() -> Vec<Run> {
    [
        python_runs(),
        rust_runs(),
        java_runs(),
        cpp_runs(),
        cpp_native_runs(),
    ]
    .concat()
}

#[test]
fn clean_four_language_report_is_fully_covered_in_one_invocation() {
    let evaluated = evaluate(
        &report(vec![], all_runs(), None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
        &cpp_ok(),
    );
    assert_eq!(evaluated.exit_code, 0, "{evaluated:?}");
    assert_eq!(evaluated.rows.len(), 13, "{evaluated:?}");
    for row in &evaluated.rows {
        assert_eq!(row.status, CoverageStatus::Covered, "{row:?}");
    }
    let cycles = row(&evaluated, CoverageLanguage::Cpp, "DEP-001");
    assert_eq!(cycles.requested, CPP_TOKENS, "{cycles:?}");
    assert_eq!(
        cycles.covered,
        ["native/core/main.cpp", "native/util/util.cpp"],
        "{cycles:?}"
    );
    let stage = row(&evaluated, CoverageLanguage::Cpp, "TST-006");
    assert_eq!(stage.requested, CPP_TOKENS, "{stage:?}");
    assert_eq!(stage.covered, CPP_TOKENS, "{stage:?}");
}

#[test]
fn undeclared_cpp_floor_contributes_no_rows() {
    let runs = [python_runs(), rust_runs(), java_runs()].concat();
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
        &CppCoverageFacts::default(),
    );
    assert_eq!(evaluated.exit_code, 0, "{evaluated:?}");
    assert!(
        evaluated
            .rows
            .iter()
            .all(|row| row.language != CoverageLanguage::Cpp),
        "{evaluated:?}"
    );
}

#[test]
fn cpp_rows_are_never_filled_by_other_languages_or_native_runs() {
    let mut runs = all_runs();
    runs.retain(|run| {
        run.tool != CYCLES_TOOL && run.tool != COLLECTION_TOOL && run.tool != SUPPRESSION_TOOL
    });
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
        &cpp_ok(),
    );
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
    for rule_id in ["DEP-001", "TST-006", "SUP-001"] {
        assert_gap_contains(&evaluated, CoverageLanguage::Cpp, rule_id, "no observed");
    }
    assert_status(
        &evaluated,
        CoverageLanguage::Python,
        "TST-006",
        CoverageStatus::Covered,
    );
    assert_status(
        &evaluated,
        CoverageLanguage::Rust,
        "DEP-001",
        CoverageStatus::Covered,
    );
    assert_status(
        &evaluated,
        CoverageLanguage::Java,
        "SUP-001",
        CoverageStatus::Covered,
    );
}

#[test]
fn cpp_missing_one_unit_gaps_only_the_cpp_rows() {
    let mut runs = all_runs();
    for run in &mut runs {
        if run.tool == CYCLES_TOOL {
            run.targets = vec!["native/core/main.cpp".to_string()];
        }
        if run.tool == COLLECTION_TOOL {
            run.targets = vec!["unit:core".to_string(), "config:0123abcdef".to_string()];
        }
    }
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
        &cpp_ok(),
    );
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
    assert_gap_contains(&evaluated, CoverageLanguage::Cpp, "TST-006", "unit:util");
    assert_gap_contains(&evaluated, CoverageLanguage::Cpp, "DEP-001", "unit:util");
    assert_status(
        &evaluated,
        CoverageLanguage::Cpp,
        "SUP-001",
        CoverageStatus::Covered,
    );
    for language in [
        CoverageLanguage::Python,
        CoverageLanguage::Rust,
        CoverageLanguage::Java,
    ] {
        assert_status(&evaluated, language, "TST-006", CoverageStatus::Covered);
    }
}

#[test]
fn cpp_zero_gaps_only_cpp_at_a_shared_workflow() {
    let cpp_zero = report(
        vec![finding(
            "TST-006",
            WORKFLOW,
            "declared stage \"unit\" in unit 'core' collected zero tests",
        )],
        all_runs(),
        None,
    );
    let evaluated = evaluate(&cpp_zero, &python_ok(), &rust_ok(), &java_ok(), &cpp_ok());
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
    assert_gap_contains(
        &evaluated,
        CoverageLanguage::Cpp,
        "TST-006",
        "collected zero",
    );
    for language in [
        CoverageLanguage::Python,
        CoverageLanguage::Rust,
        CoverageLanguage::Java,
    ] {
        assert_status(&evaluated, language, "TST-006", CoverageStatus::Covered);
    }

    // Another language's zero at the same workflow never gaps
    // the C++ stage row either.
    for (zero, gapped) in [
        (
            finding(
                "TST-006",
                WORKFLOW,
                "declared stage \"unit\" collected zero test nodes",
            ),
            CoverageLanguage::Rust,
        ),
        (
            finding(
                "TST-006",
                WORKFLOW,
                "declared stage \"unit\" in module 'services/api' collected zero tests",
            ),
            CoverageLanguage::Java,
        ),
    ] {
        let evaluated = evaluate(
            &report(vec![zero], all_runs(), None),
            &python_ok(),
            &rust_ok(),
            &java_ok(),
            &cpp_ok(),
        );
        assert_status(
            &evaluated,
            CoverageLanguage::Cpp,
            "TST-006",
            CoverageStatus::Covered,
        );
        assert_status(&evaluated, gapped, "TST-006", CoverageStatus::Gap);
    }
}

#[test]
fn cpp_shared_workflow_mapping_gaps_only_cpp() {
    let mut cpp = cpp_ok();
    cpp.stage_mapping = Some(MappingFact::Violation("step \"ctest\" absent".into()));
    let violated = report(
        vec![finding(
            "TST-006",
            WORKFLOW,
            "stage \"unit\" is not mapped in workflow \
             \".github/workflows/fixture-stage.yml\": step \"ctest\" absent",
        )],
        all_runs(),
        None,
    );
    let evaluated = evaluate(&violated, &python_ok(), &rust_ok(), &java_ok(), &cpp);
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
    assert_gap_contains(
        &evaluated,
        CoverageLanguage::Cpp,
        "TST-006",
        "step \"ctest\" absent",
    );
    for language in [
        CoverageLanguage::Python,
        CoverageLanguage::Rust,
        CoverageLanguage::Java,
    ] {
        assert_status(&evaluated, language, "TST-006", CoverageStatus::Covered);
    }

    // An unreadable-workflow reason segment that is the C++
    // leg's own never gaps the Rust stage row at the shared
    // workflow.
    let mut cpp = cpp_ok();
    cpp.stage_mapping = Some(MappingFact::Incomplete(
        "workflow root is not a mapping".into(),
    ));
    let unreadable = report(
        vec![],
        all_runs(),
        Some("stage mapping incomplete: workflow root is not a mapping"),
    );
    let evaluated = evaluate(&unreadable, &python_ok(), &rust_ok(), &java_ok(), &cpp);
    assert_status(
        &evaluated,
        CoverageLanguage::Cpp,
        "TST-006",
        CoverageStatus::Gap,
    );
    assert_status(
        &evaluated,
        CoverageLanguage::Rust,
        "TST-006",
        CoverageStatus::Covered,
    );
}

#[test]
fn cpp_incomplete_collection_run_gaps_the_stage_row() {
    let mut runs = all_runs();
    for run in &mut runs {
        if run.tool == COLLECTION_TOOL {
            *run = failed_run(
                COLLECTION_TOOL,
                CPP_TOKENS,
                "cpp test collection incomplete: unit 'util': stale build tree",
            );
        }
    }
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
        &cpp_ok(),
    );
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
    assert_gap_contains(
        &evaluated,
        CoverageLanguage::Cpp,
        "TST-006",
        "stale build tree",
    );
    assert_status(
        &evaluated,
        CoverageLanguage::Cpp,
        "DEP-001",
        CoverageStatus::Covered,
    );
}

#[test]
fn unbound_cpp_floor_gaps_each_row_despite_completed_runs() {
    let cpp = CppCoverageFacts {
        declared: true,
        floor_detail: Some("C++ floor declaration is invalid at the base".to_string()),
        cycles_binding: bound(),
        stage_binding: bound(),
        suppression_binding: bound(),
        ..CppCoverageFacts::default()
    };
    let evaluated = evaluate(
        &report(vec![], all_runs(), None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
        &cpp,
    );
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
    for rule_id in ["DEP-001", "TST-006", "SUP-001"] {
        assert_gap_contains(&evaluated, CoverageLanguage::Cpp, rule_id, "invalid");
    }
    assert_status(
        &evaluated,
        CoverageLanguage::Python,
        "TST-006",
        CoverageStatus::Covered,
    );
}
