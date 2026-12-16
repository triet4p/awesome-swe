//! Native-leg and joint-language cases for the Java floor
//! gate: independent probe heads over a source root outside
//! the Maven compile roots prove the formatter, `javac`, and
//! Error Prone legs at their true child exit, and one clean
//! Python/Rust/Java base proves a single `doctor --coverage`
//! report carrying every language's covered axes, with a
//! Java-only collection gap beside covered Python and Rust
//! rows as the negative control.

use serde_json::Value;

use crate::java_floor::{assert_java_row_covered, write_joint_floor_base};
use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::head_with;
use crate::python_floor::{
    assert_doctor_covered, assert_finding, assert_finding_count, assert_native_exit,
    assert_no_findings, assert_run_status, check_floor_at, coverage_row, doctor_coverage_at,
    tracked, tracked_text,
};
use crate::release_support::{GitRepo, Services, Suite, parse_json};
use crate::rust_floor::assert_rust_row_covered;

const POLICY_PATH: &str = ".swe/policy.toml";
const LOCK_PATH: &str = "tools/java-floor.lock";
const PROBE_PATH: &str = "native/src/com/example/probe/Probe.java";
const API_SERVICE_JAVA: &str = "src/main/java/com/example/api/ApiService.java";
const TEST_JAVA: &str = "src/test/java/com/example/api/ApiTest.java";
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
const NATIVE_TOOLS: [&str; 3] = ["java-format", "javac", "error_prone"];

pub(crate) fn run_cases(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    base: &str,
) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/java-floor/joint/base/.swe/policy.toml",
        "fixtures/java-floor/native/base/native/src/com/example/probe/Probe.java",
        "fixtures/java-floor/native/clean/native/src/com/example/probe/Probe.java",
        "fixtures/java-floor/native/red/format/native/src/com/example/probe/Probe.java",
        "fixtures/java-floor/native/red/javac/native/src/com/example/probe/Probe.java",
        "fixtures/java-floor/native/red/error-prone/native/src/com/example/probe/Probe.java",
        "fixtures/java-floor/green/src/main/java/com/example/api/ApiService.java",
        "fixtures/java-floor/base/src/test/java/com/example/api/ApiTest.java",
        "fixtures/rust-floor/base/src/c.rs",
        "fixtures/DEP-001/green/src/a.py",
        "fixtures/SUP-001/green/sample.py",
        "tools/java-floor.lock",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }
    let bytes = |rel: &str| tracked(services, rel);

    // -------------------------------------------------------------
    // Native legs: a probe source root declared beside the
    // Maven roots, so a probe diagnostic never blocks the
    // measured stage and each native red stands alone.
    // -------------------------------------------------------------
    let policy = tracked_text(services, "fixtures/java-floor/base/.swe/policy.toml")?;
    let native_policy = mutate(
        &policy,
        "source_roots = [\"src/main/java\"]",
        "source_roots = [\"src/main/java\", \"native/src\"]",
        "fixture native source roots",
    )?;
    let native_policy = mutate(
        &native_policy,
        "[java_floor.stage]",
        "[[java_floor.graph.slice]]\nname = \"probe\"\npackages = [\"com.example.probe\"]\n\n[java_floor.stage]",
        "fixture probe slice",
    )?;
    let probe_base =
        bytes("fixtures/java-floor/native/base/native/src/com/example/probe/Probe.java")?;
    let probe_clean =
        bytes("fixtures/java-floor/native/clean/native/src/com/example/probe/Probe.java")?;
    let native_base = head_with(repo, base, "native probe base", |repo| {
        repo.write(POLICY_PATH, native_policy.as_bytes())?;
        repo.write(PROBE_PATH, &probe_base)
    })?;

    // Clean control: the formatted probe and its caller pass
    // every native leg and the measured stage.
    let head = head_with(repo, &native_base, "native clean probe", |repo| {
        repo.write(PROBE_PATH, &probe_clean)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        repo,
        "native-clean",
        &native_base,
        &head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("native-clean-exit", exit, 0, "");
        for rule in ["google-java-format", "javac", "DeadException", "CFG-002"] {
            assert_no_findings(suite, "native-clean", report, rule);
        }
        for tool in NATIVE_TOOLS {
            assert_run_status(suite, "native-clean", report, tool, "completed");
            assert_native_exit(suite, "native-clean", report, tool, 0);
        }
        assert_run_status(suite, "native-clean", report, "maven-surefire", "completed");
    }

    // Format drift alone: one formatter finding at the probe,
    // both compilers clean over the same source.
    let probe_format =
        bytes("fixtures/java-floor/native/red/format/native/src/com/example/probe/Probe.java")?;
    let head = head_with(repo, &native_base, "native format drift", |repo| {
        repo.write(PROBE_PATH, &probe_format)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        repo,
        "native-format",
        &native_base,
        &head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("native-format-exit", exit, 1, "");
        assert_finding_count(suite, "native-format", report, "google-java-format", 1);
        assert_finding(
            suite,
            "native-format",
            report,
            "google-java-format",
            PROBE_PATH,
            1,
            "would reformat",
        );
        assert_no_findings(suite, "native-format", report, "javac");
        assert_no_findings(suite, "native-format", report, "DeadException");
        assert_run_status(suite, "native-format", report, "java-format", "completed");
        assert_native_exit(suite, "native-format", report, "java-format", 1);
        assert_native_exit(suite, "native-format", report, "javac", 0);
        assert_native_exit(suite, "native-format", report, "error_prone", 0);
        assert_run_status(
            suite,
            "native-format",
            report,
            "maven-surefire",
            "completed",
        );
    }

    // A plain compiler error alone: the formatted probe keeps
    // its `javac` diagnostic and no formatter finding.
    let probe_javac =
        bytes("fixtures/java-floor/native/red/javac/native/src/com/example/probe/Probe.java")?;
    let head = head_with(repo, &native_base, "native javac error", |repo| {
        repo.write(PROBE_PATH, &probe_javac)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        repo,
        "native-javac",
        &native_base,
        &head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("native-javac-exit", exit, 1, "");
        assert_finding_count(suite, "native-javac", report, "javac", 1);
        assert_finding(
            suite,
            "native-javac",
            report,
            "javac",
            PROBE_PATH,
            5,
            "incompatible types",
        );
        assert_no_findings(suite, "native-javac", report, "google-java-format");
        assert_run_status(suite, "native-javac", report, "javac", "completed");
        assert_native_exit(suite, "native-javac", report, "javac", 1);
        assert_run_status(suite, "native-javac", report, "maven-surefire", "completed");
    }

    // Error Prone alone: the probe calls a method while
    // leaving an exception unthrown; plain `javac` accepts
    // the same source.
    let probe_ep = bytes(
        "fixtures/java-floor/native/red/error-prone/native/src/com/example/probe/Probe.java",
    )?;
    let head = head_with(repo, &native_base, "native error prone only", |repo| {
        repo.write(PROBE_PATH, &probe_ep)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        repo,
        "native-error-prone",
        &native_base,
        &head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("native-error-prone-exit", exit, 1, "");
        assert_finding_count(suite, "native-error-prone", report, "DeadException", 1);
        assert_finding(
            suite,
            "native-error-prone",
            report,
            "DeadException",
            PROBE_PATH,
            5,
            "Exception created but not thrown",
        );
        assert_no_findings(suite, "native-error-prone", report, "javac");
        assert_no_findings(suite, "native-error-prone", report, "google-java-format");
        assert_run_status(suite, "native-error-prone", report, "javac", "completed");
        assert_native_exit(suite, "native-error-prone", report, "javac", 0);
        assert_run_status(
            suite,
            "native-error-prone",
            report,
            "error_prone",
            "completed",
        );
        assert_native_exit(suite, "native-error-prone", report, "error_prone", 1);
        assert_run_status(
            suite,
            "native-error-prone",
            report,
            "maven-surefire",
            "completed",
        );
    }

    // Wrong formatter pin at the base: the toolchain probe
    // gaps the check (2) with CFG-002 before any native pass
    // is claimed over the clean probe.
    let lock = tracked_text(services, "tools/java-floor.lock")?;
    let drifted_lock = mutate(
        &lock,
        "formatter = \"1.28.0\"",
        "formatter = \"0.0.0\"",
        "fixture formatter pin",
    )?;
    let pin_base = head_with(repo, &native_base, "wrong formatter pin base", |repo| {
        repo.write(LOCK_PATH, drifted_lock.as_bytes())
    })?;
    let head = head_with(repo, &pin_base, "clean probe over wrong pin", |repo| {
        repo.write(PROBE_PATH, &probe_clean)
    })?;
    let (exit, report) =
        check_floor_at(suite, services, repo, "native-pin", &pin_base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("native-pin-exit", exit, 2, "");
        assert_finding(
            suite,
            "native-pin",
            report,
            "CFG-002",
            LOCK_PATH,
            1,
            "missing_component",
        );
        assert_run_status(
            suite,
            "native-pin",
            report,
            "cfg-002:java-toolchain",
            "failed",
        );
        assert_no_findings(suite, "native-pin", report, "google-java-format");
    }

    // -------------------------------------------------------------
    // Joint doctor: one base declaring Python, Rust, and Java
    // under a single policy; one clean head touching every
    // language, so one doctor report must carry all nine
    // covered language/axis rows.
    // -------------------------------------------------------------
    let joint_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "java-floor-joint",
    )?;
    write_joint_floor_base(services, &joint_repo)?;
    let joint_base = joint_repo.commit_all("joint fixture base")?;

    let base_c = tracked_text(services, "fixtures/rust-floor/base/src/c.rs")?;
    let note_c = mutate(
        &base_c,
        "    3\n",
        "    // fixture note\n    3\n",
        "base c.rs body",
    )?;
    let green_a = bytes("fixtures/DEP-001/green/src/a.py")?;
    let green_sample = bytes("fixtures/SUP-001/green/sample.py")?;
    let green_service =
        bytes("fixtures/java-floor/green/src/main/java/com/example/api/ApiService.java")?;
    let test_java = tracked_text(
        services,
        "fixtures/java-floor/base/src/test/java/com/example/api/ApiTest.java",
    )?;
    let zero_test = mutate(
        &test_java,
        "import org.junit.jupiter.api.Test;\n",
        "import org.junit.jupiter.api.Disabled;\nimport org.junit.jupiter.api.Test;\n",
        "base test imports",
    )?;
    let zero_test = mutate(
        &zero_test,
        "  @Test\n",
        "  @Test\n  @Disabled(\"fixture zero\")\n",
        "base test annotation",
    )?;

    let write_joint_head = |repo: &GitRepo, zero: bool| -> Result<(), String> {
        repo.write("src/a.py", &green_a)?;
        repo.write("src/sample.py", &green_sample)?;
        repo.write(C_RS, note_c.as_bytes())?;
        repo.write(API_SERVICE_JAVA, &green_service)?;
        if zero {
            repo.write(TEST_JAVA, zero_test.as_bytes())?;
        }
        Ok(())
    };
    let clean_head = head_with(&joint_repo, &joint_base, "joint clean head", |repo| {
        write_joint_head(repo, false)
    })?;
    let out = doctor_coverage_at(services, &joint_repo, &joint_base, &clean_head, &[])?;
    suite.expect_exit("joint-doctor-clean-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "joint-doctor-clean", &out.stdout) {
        assert_doctor_covered(suite, &report, &joint_base, &clean_head);
        assert_joint_rows(suite, "joint-doctor-clean", &report, 10);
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
    }

    // The same clean changes plus a Java test that collects
    // zero: the Java itself still compiles and formats green,
    // but the Java stage axis gaps by name while every Python
    // and Rust row stays covered.
    let zero_head = head_with(&joint_repo, &joint_base, "joint zero stage head", |repo| {
        write_joint_head(repo, true)
    })?;
    let out = doctor_coverage_at(services, &joint_repo, &joint_base, &zero_head, &[])?;
    suite.expect_exit("joint-doctor-zero-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "joint-doctor-zero", &out.stdout) {
        suite.check(
            "joint-doctor-zero-exit-code",
            report.get("exit_code").and_then(Value::as_i64) == Some(2),
            &format!(
                "expected coverage exit_code 2; got {}",
                report.get("exit_code").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_joint_rows(suite, "joint-doctor-zero", &report, 9);
        assert_java_row_gap(
            suite,
            "joint-doctor-zero",
            &report,
            "TST-006",
            "collected zero",
        );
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
            "SUP-001",
            &[API_SERVICE_JAVA, TEST_JAVA],
            &[API_SERVICE_JAVA, TEST_JAVA],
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
            assert_row_covered_status(suite, "joint-doctor-zero", &report, rule, "python");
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

/// Assert the report carries at least the ten rows of the
/// three declared floors (nine core axes plus the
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
        rows.len() >= 10 && covered_count == covered,
        &format!("expected at least ten language/axis rows with {covered} covered; rows: {rows:?}"),
    );
}

fn assert_java_row_gap(suite: &mut Suite, name: &str, report: &Value, rule: &str, needle: &str) {
    let row = coverage_row(report, rule, "java");
    let ok = row.is_some_and(|row| {
        row.get("status").and_then(Value::as_str) == Some("gap")
            && row
                .get("gaps")
                .and_then(Value::as_array)
                .is_some_and(|gaps| {
                    gaps.iter()
                        .any(|gap| gap.as_str().is_some_and(|gap| gap.contains(needle)))
                })
    });
    suite.check(
        &format!("{name}-{rule}-gap"),
        ok,
        &format!(
            "expected gap java {rule} row containing {needle:?}; rows: {}",
            report.get("rows").cloned().unwrap_or(Value::Null)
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
