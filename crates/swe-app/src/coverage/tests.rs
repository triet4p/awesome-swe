use super::cpp::CppCoverageFacts;
use super::java::JavaCoverageFacts;
use super::*;
use crate::python_coverage::PythonCoverageFacts;
use swe_model::{Finding, RunStatus};

const PIN: &str = "0.11.13";
const WORKFLOW: &str = ".github/workflows/fixture-stage.yml";

fn run(tool: &str, requested: &[&str], targets: &[&str]) -> swe_model::Run {
    swe_model::Run {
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

fn bound() -> AxisBinding {
    AxisBinding {
        valid: true,
        detail: None,
    }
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

fn python_runs() -> Vec<swe_model::Run> {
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

fn rust_runs() -> Vec<swe_model::Run> {
    vec![
        run(
            RUST_CYCLES_TOOL,
            &["crates/example/src/lib.rs"],
            &["crates/example/src/lib.rs"],
        ),
        run(
            RUST_COLLECTION_TOOL,
            &["stage:unit", "job:test", "step:cargo-test"],
            &["crates/example/tests/it.rs"],
        ),
        run(
            RUST_SUPPRESSION_TOOL,
            &["crates/example/src/lib.rs"],
            &["crates/example/src/lib.rs"],
        ),
    ]
}

fn java_runs() -> Vec<swe_model::Run> {
    vec![
        run(
            "dep-001:java-import-cycles",
            &[
                "services/api/src/main/java/sample/A.java",
                "services/api/src/main/java/sample/B.java",
            ],
            &[
                "services/api/src/main/java/sample/A.java",
                "services/api/src/main/java/sample/B.java",
            ],
        ),
        run(
            "maven-surefire",
            &["module:services/api", "module:services/web", "profile:ci"],
            &["module:services/api", "module:services/web", "profile:ci"],
        ),
        run(
            "sup-001:java-suppression",
            &["services/api/src/main/java/sample/A.java"],
            &["services/api/src/main/java/sample/A.java"],
        ),
    ]
}

fn java_native_runs() -> Vec<swe_model::Run> {
    vec![
        run(
            "cfg-002:java-toolchain",
            &["tools/java-floor.lock"],
            &["tools/java-floor.lock"],
        ),
        run(
            "maven-install",
            &["module:services/api"],
            &["module:services/api"],
        ),
    ]
}

fn native_runs() -> Vec<swe_model::Run> {
    vec![
        run(
            "cargo-metadata",
            &["crates/example"],
            &["crates/example/Cargo.toml"],
        ),
        run(
            "cargo-fmt",
            &["crates/example"],
            &["crates/example/Cargo.toml"],
        ),
        run(
            "cargo-clippy",
            &["crates/example"],
            &["crates/example/Cargo.toml"],
        ),
    ]
}

fn report(findings: Vec<Finding>, runs: Vec<swe_model::Run>, reason: Option<&str>) -> Report {
    Report::new(
        Some("base".to_string()),
        Some("head".to_string()),
        findings,
        runs,
        reason.map(str::to_string),
    )
}

fn row<'a>(
    report: &'a CoverageReport,
    language: CoverageLanguage,
    rule_id: &str,
) -> &'a CoverageRow {
    report
        .rows
        .iter()
        .find(|row| row.language == language && row.rule_id == rule_id)
        .unwrap_or_else(|| panic!("{language:?} {rule_id} row present in {report:?}"))
}

/// Evaluate with no C++ floor declared; the C++ cases live
/// in the C++ coverage tests.
fn evaluate(
    report: &Report,
    python: &PythonCoverageFacts,
    rust: &RustCoverageFacts,
    java: &JavaCoverageFacts,
) -> CoverageReport {
    evaluate_coverage(
        report,
        python,
        rust,
        java,
        &CppCoverageFacts::default(),
        Vec::new(),
    )
}

#[test]
fn two_language_matrix_is_fully_covered() {
    let runs = [python_runs(), rust_runs()].concat();
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &JavaCoverageFacts::default(),
    );
    assert_eq!(evaluated.exit_code, 0, "{evaluated:?}");
    assert_eq!(evaluated.rows.len(), 7, "{evaluated:?}");
    for (language, rule_id) in [
        (CoverageLanguage::Python, "DEP-001"),
        (CoverageLanguage::Python, "TST-006"),
        (CoverageLanguage::Python, "SUP-001"),
        (CoverageLanguage::Python, "SUP-003"),
        (CoverageLanguage::Rust, "DEP-001"),
        (CoverageLanguage::Rust, "TST-006"),
        (CoverageLanguage::Rust, "SUP-001"),
    ] {
        let row = row(&evaluated, language, rule_id);
        assert_eq!(row.status, CoverageStatus::Covered, "{row:?}");
        assert!(row.gaps.is_empty(), "{row:?}");
        assert!(!row.requested.is_empty(), "{row:?}");
        assert!(!row.covered.is_empty(), "{row:?}");
        if !(language == CoverageLanguage::Rust && rule_id == "TST-006") {
            // Path legs cover exactly what they request; the
            // collection leg requests stage/job/step tokens and
            // covers test source paths.
            assert_eq!(row.requested, row.covered, "{row:?}");
        }
    }
    let stage = row(&evaluated, CoverageLanguage::Rust, "TST-006");
    assert_eq!(
        stage.requested,
        ["stage:unit", "job:test", "step:cargo-test"],
        "{stage:?}"
    );
    assert_eq!(stage.covered, ["crates/example/tests/it.rs"], "{stage:?}");
}

#[test]
fn python_only_declarations_keep_the_python_rows_including_sup_001_and_sup_003() {
    let evaluated = evaluate(
        &report(vec![], python_runs(), None),
        &python_ok(),
        &RustCoverageFacts::default(),
        &JavaCoverageFacts::default(),
    );
    assert_eq!(evaluated.exit_code, 0, "{evaluated:?}");
    assert_eq!(evaluated.rows.len(), 4, "{evaluated:?}");
    assert!(
        evaluated
            .rows
            .iter()
            .all(|row| row.language == CoverageLanguage::Python),
        "{evaluated:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "SUP-001").status,
        CoverageStatus::Covered
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "SUP-003").status,
        CoverageStatus::Covered
    );
}

#[test]
fn rust_row_is_never_filled_by_python_row_or_native_pass() {
    // Python legs and the native Cargo legs all completed;
    // the Rust import-graph leg produced no run at all.
    let mut runs = [python_runs(), rust_runs(), native_runs()].concat();
    runs.retain(|run| run.tool != RUST_CYCLES_TOOL);
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &JavaCoverageFacts::default(),
    );
    let cycles = row(&evaluated, CoverageLanguage::Rust, "DEP-001");
    assert_eq!(cycles.status, CoverageStatus::Gap, "{cycles:?}");
    assert!(
        cycles
            .gaps
            .iter()
            .any(|gap| gap.contains("no observed dep-001:rust-import-cycles run")),
        "{cycles:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "DEP-001").status,
        CoverageStatus::Covered
    );
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
}

#[test]
fn unbound_rust_floor_gaps_each_rust_row_with_its_reason() {
    let mut rust = rust_ok();
    rust.floor_bound = false;
    rust.floor_detail = Some("cannot load the Rust floor declaration at base abc".into());
    let runs = rust_runs();
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &PythonCoverageFacts::default(),
        &rust,
        &JavaCoverageFacts::default(),
    );
    for rule_id in ["DEP-001", "TST-006", "SUP-001"] {
        let row = row(&evaluated, CoverageLanguage::Rust, rule_id);
        assert_eq!(row.status, CoverageStatus::Gap, "{row:?}");
        assert!(
            row.gaps
                .iter()
                .any(|gap| gap.contains("cannot load the Rust floor")),
            "{row:?}"
        );
    }
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
}

#[test]
fn failed_rust_extraction_gaps_despite_python_coverage() {
    let mut failed = run(RUST_CYCLES_TOOL, &["crates/example/src/lib.rs"], &[]);
    failed.status = RunStatus::Failed;
    failed.reason = Some("import graph incomplete: bad utf8".to_string());
    let mut runs = python_runs();
    runs.push(failed);
    runs.extend(
        rust_runs()
            .into_iter()
            .filter(|run| run.tool != RUST_CYCLES_TOOL),
    );
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &JavaCoverageFacts::default(),
    );
    let cycles = row(&evaluated, CoverageLanguage::Rust, "DEP-001");
    assert_eq!(cycles.status, CoverageStatus::Gap, "{cycles:?}");
    assert!(
        cycles
            .gaps
            .iter()
            .any(|gap| gap.contains("import graph incomplete")),
        "{cycles:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "DEP-001").status,
        CoverageStatus::Covered
    );
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
}

#[test]
fn empty_stage_findings_gap_only_their_own_language() {
    let runs = [python_runs(), rust_runs()].concat();
    let rust_zero = report(
        vec![finding(
            "TST-006",
            WORKFLOW,
            "declared stage \"unit\" collected zero test nodes",
        )],
        runs.clone(),
        None,
    );
    let evaluated = evaluate(
        &rust_zero,
        &python_ok(),
        &rust_ok(),
        &JavaCoverageFacts::default(),
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
        CoverageStatus::Gap,
        "{evaluated:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "TST-006").status,
        CoverageStatus::Covered,
        "{evaluated:?}"
    );

    // Listing the shared workflow among the Python stage
    // paths, or an empty Python stage path list, must not
    // attribute the Rust zero to Python either.
    for paths in [vec![WORKFLOW.to_string()], Vec::new()] {
        let mut python = python_ok();
        python.stage_paths = paths;
        let evaluated = evaluate(
            &rust_zero,
            &python,
            &rust_ok(),
            &JavaCoverageFacts::default(),
        );
        assert_eq!(
            row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
            CoverageStatus::Gap,
            "{evaluated:?}"
        );
        assert_eq!(
            row(&evaluated, CoverageLanguage::Python, "TST-006").status,
            CoverageStatus::Covered,
            "{evaluated:?}"
        );
    }

    let python_zero = report(
        vec![finding(
            "TST-006",
            "tests/test_stage.txt",
            "declared stage \"unit\" collected zero test nodes",
        )],
        runs,
        None,
    );
    let evaluated = evaluate(
        &python_zero,
        &python_ok(),
        &rust_ok(),
        &JavaCoverageFacts::default(),
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "TST-006").status,
        CoverageStatus::Gap,
        "{evaluated:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
        CoverageStatus::Covered,
        "{evaluated:?}"
    );
}

#[test]
fn shared_workflow_mapping_finding_is_not_claimed_for_the_other_language() {
    // Both floors share the workflow and stage id. The one
    // mapping finding present is Python's, reconstructed
    // from the Python fact, so the Rust row stays covered.
    let mut python = python_ok();
    python.stage_mapping = Some(MappingFact::Violation("step \"pytest\" absent".into()));
    let runs = [python_runs(), rust_runs()].concat();
    let shared = report(
        vec![finding(
            "TST-006",
            WORKFLOW,
            "stage \"unit\" is not mapped in workflow \".github/workflows/fixture-stage.yml\": step \"pytest\" absent",
        )],
        runs.clone(),
        None,
    );
    let evaluated = evaluate(&shared, &python, &rust_ok(), &JavaCoverageFacts::default());
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "TST-006").status,
        CoverageStatus::Gap,
        "{evaluated:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
        CoverageStatus::Covered,
        "{evaluated:?}"
    );

    // With Python matched, the same-shaped finding is the
    // Rust leg's own mapping violation and gaps only Rust.
    let rust_owned = report(
        vec![finding(
            "TST-006",
            WORKFLOW,
            "stage \"unit\" is not mapped in workflow \".github/workflows/fixture-stage.yml\": step \"cargo-test\" absent",
        )],
        runs,
        None,
    );
    let evaluated = evaluate(
        &rust_owned,
        &python_ok(),
        &rust_ok(),
        &JavaCoverageFacts::default(),
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
        CoverageStatus::Gap,
        "{evaluated:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "TST-006").status,
        CoverageStatus::Covered,
        "{evaluated:?}"
    );
}

#[test]
fn unreadable_workflow_reason_is_attributed_per_language() {
    let mut python = python_ok();
    python.stage_mapping = Some(MappingFact::Incomplete(
        "workflow root is not a mapping".into(),
    ));
    let runs = [python_runs(), rust_runs()].concat();
    let python_only = report(
        vec![],
        runs.clone(),
        Some("stage mapping incomplete: workflow root is not a mapping"),
    );
    let evaluated = evaluate(
        &python_only,
        &python,
        &rust_ok(),
        &JavaCoverageFacts::default(),
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
        CoverageStatus::Covered,
        "{evaluated:?}"
    );

    let both = report(
        vec![],
        runs,
        Some(
            "stage mapping incomplete: workflow root is not a mapping; \
                 stage mapping incomplete: workflow `jobs` is not a mapping",
        ),
    );
    let evaluated = evaluate(&both, &python, &rust_ok(), &JavaCoverageFacts::default());
    let stage = row(&evaluated, CoverageLanguage::Rust, "TST-006");
    assert_eq!(stage.status, CoverageStatus::Gap, "{stage:?}");
    assert!(
        stage
            .gaps
            .iter()
            .any(|gap| gap.contains("stage mapping incomplete") && gap.contains("jobs")),
        "{stage:?}"
    );
}

#[test]
fn three_language_matrix_is_fully_covered() {
    let runs = [python_runs(), rust_runs(), java_runs(), java_native_runs()].concat();
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
    );
    assert_eq!(evaluated.exit_code, 0, "{evaluated:?}");
    assert_eq!(evaluated.rows.len(), 10, "{evaluated:?}");
    for rule_id in ["DEP-001", "TST-006", "SUP-001"] {
        let row = row(&evaluated, CoverageLanguage::Java, rule_id);
        assert_eq!(row.status, CoverageStatus::Covered, "{row:?}");
        assert!(row.gaps.is_empty(), "{row:?}");
        assert!(!row.requested.is_empty(), "{row:?}");
        assert_eq!(row.requested, row.covered, "{row:?}");
    }
    let stage = row(&evaluated, CoverageLanguage::Java, "TST-006");
    assert_eq!(
        stage.requested,
        ["module:services/api", "module:services/web", "profile:ci"],
        "{stage:?}"
    );
}

#[test]
fn missing_java_opt_in_contributes_no_java_rows() {
    let runs = [python_runs(), rust_runs(), java_runs()].concat();
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &JavaCoverageFacts::default(),
    );
    assert_eq!(evaluated.exit_code, 0, "{evaluated:?}");
    assert_eq!(evaluated.rows.len(), 7, "{evaluated:?}");
    assert!(
        evaluated
            .rows
            .iter()
            .all(|row| row.language != CoverageLanguage::Java),
        "{evaluated:?}"
    );
}

#[test]
fn java_row_is_never_filled_by_python_rust_or_native_pass() {
    // Python and Rust legs and the Java native legs all
    // completed; the Java import-graph leg produced no run.
    let mut runs = [python_runs(), rust_runs(), java_runs(), java_native_runs()].concat();
    runs.retain(|run| run.tool != "dep-001:java-import-cycles");
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
    );
    let cycles = row(&evaluated, CoverageLanguage::Java, "DEP-001");
    assert_eq!(cycles.status, CoverageStatus::Gap, "{cycles:?}");
    assert!(
        cycles
            .gaps
            .iter()
            .any(|gap| gap.contains("no observed dep-001:java-import-cycles run")),
        "{cycles:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "DEP-001").status,
        CoverageStatus::Covered
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "DEP-001").status,
        CoverageStatus::Covered
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Java, "SUP-001").status,
        CoverageStatus::Covered
    );
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
}

#[test]
fn java_stage_missing_one_module_unit_gaps_despite_other_languages() {
    // The Java collection run completed over one of the two
    // requested build units; the profile token is credited
    // only when every unit completes, so it is missing too.
    let mut runs = [python_runs(), rust_runs(), java_native_runs()].concat();
    runs.extend(
        java_runs()
            .into_iter()
            .filter(|run| run.tool != "maven-surefire"),
    );
    runs.push(run(
        "maven-surefire",
        &["module:services/api", "module:services/web", "profile:ci"],
        &["module:services/api"],
    ));
    let evaluated = evaluate(
        &report(vec![], runs, None),
        &python_ok(),
        &rust_ok(),
        &java_ok(),
    );
    let stage = row(&evaluated, CoverageLanguage::Java, "TST-006");
    assert_eq!(stage.status, CoverageStatus::Gap, "{stage:?}");
    assert!(
        stage
            .gaps
            .iter()
            .any(|gap| gap.contains("module:services/web") && gap.contains("profile:ci")),
        "{stage:?}"
    );
    assert_eq!(stage.covered, ["module:services/api"], "{stage:?}");
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "TST-006").status,
        CoverageStatus::Covered
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
        CoverageStatus::Covered
    );
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
}

#[test]
fn unbound_java_floor_gaps_each_java_row_with_its_reason() {
    let mut java = java_ok();
    java.floor_bound = false;
    java.floor_detail = Some("cannot load the Java floor declaration at base abc".into());
    let evaluated = evaluate(
        &report(vec![], java_runs(), None),
        &PythonCoverageFacts::default(),
        &RustCoverageFacts::default(),
        &java,
    );
    for rule_id in ["DEP-001", "TST-006", "SUP-001"] {
        let row = row(&evaluated, CoverageLanguage::Java, rule_id);
        assert_eq!(row.status, CoverageStatus::Gap, "{row:?}");
        assert!(
            row.gaps
                .iter()
                .any(|gap| gap.contains("cannot load the Java floor")),
            "{row:?}"
        );
    }
    assert_eq!(evaluated.exit_code, 2, "{evaluated:?}");
}

#[test]
fn java_zero_stage_finding_gaps_only_java() {
    let runs = [python_runs(), rust_runs(), java_runs()].concat();
    let java_zero = report(
        vec![finding(
            "TST-006",
            WORKFLOW,
            "declared stage \"unit\" in module 'services/api' collected zero tests",
        )],
        runs.clone(),
        None,
    );
    let evaluated = evaluate(&java_zero, &python_ok(), &rust_ok(), &java_ok());
    let stage = row(&evaluated, CoverageLanguage::Java, "TST-006");
    assert_eq!(stage.status, CoverageStatus::Gap, "{stage:?}");
    assert!(
        stage.gaps.iter().any(|gap| gap.contains("collected zero")),
        "{stage:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "TST-006").status,
        CoverageStatus::Covered
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
        CoverageStatus::Covered
    );

    // Shared workflow: listing the Java workflow path among the
    // Python stage paths, or leaving the Python stage path list
    // empty, still attributes the Java zero to Java only.
    let mut shared = python_ok();
    shared.stage_paths = vec![WORKFLOW.to_string()];
    let evaluated = evaluate(&java_zero, &shared, &rust_ok(), &java_ok());
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "TST-006").status,
        CoverageStatus::Covered,
        "{evaluated:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Java, "TST-006").status,
        CoverageStatus::Gap,
        "{evaluated:?}"
    );

    let mut empty = python_ok();
    empty.stage_paths = Vec::new();
    let evaluated = evaluate(&java_zero, &empty, &rust_ok(), &java_ok());
    assert_eq!(
        row(&evaluated, CoverageLanguage::Python, "TST-006").status,
        CoverageStatus::Covered,
        "{evaluated:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Java, "TST-006").status,
        CoverageStatus::Gap,
        "{evaluated:?}"
    );

    // The Rust-shaped zero finding gaps Rust only, never Java.
    let rust_zero = report(
        vec![finding(
            "TST-006",
            WORKFLOW,
            "declared stage \"unit\" collected zero test nodes",
        )],
        runs,
        None,
    );
    let evaluated = evaluate(&rust_zero, &python_ok(), &rust_ok(), &java_ok());
    assert_eq!(
        row(&evaluated, CoverageLanguage::Java, "TST-006").status,
        CoverageStatus::Covered,
        "{evaluated:?}"
    );
    assert_eq!(
        row(&evaluated, CoverageLanguage::Rust, "TST-006").status,
        CoverageStatus::Gap,
        "{evaluated:?}"
    );
}
