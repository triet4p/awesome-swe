//! Cases for the Java floor gate: real fixture commits whose
//! base declares the Java floor (one root Maven project, the
//! api/core/util slice chain, the `integration` profile, the
//! pinned lock, and its own workflow path), judged by the
//! real binary in protected-inputs mode and through
//! `doctor --coverage`. Heads are independent commits over
//! the base (or over a drifted second base where the drift
//! itself is the fixture) changing only the predicate under
//! proof, so a red case cannot pass through another case's
//! blocker.

use std::fs;

use serde_json::Value;

use crate::java_floor::{
    assert_java_row_covered, assert_no_run, java_jdk_version, java_surefire_version,
    write_java_floor_base,
};
use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::head_with;
use crate::python_floor::{
    assert_finding, assert_finding_count, assert_no_findings, assert_reason_contains,
    assert_run_coverage, assert_run_status, check_floor_at, coverage_row, doctor_coverage_at,
    tracked, tracked_text,
};
use crate::release_support::{GitRepo, Services, Suite, parse_json};

const POLICY_PATH: &str = ".swe/policy.toml";
const JAVA_WORKFLOW: &str = ".github/workflows/fixture-java-stage.yml";
const LOCK_PATH: &str = "tools/java-floor.lock";
const API_JAVA: &str = "src/main/java/com/example/api/Api.java";
const API_SERVICE_JAVA: &str = "src/main/java/com/example/api/ApiService.java";
const CORE_JAVA: &str = "src/main/java/com/example/core/Core.java";
const UTIL_JAVA: &str = "src/main/java/com/example/util/Util.java";
const TEST_JAVA: &str = "src/test/java/com/example/api/ApiTest.java";
const COLLECTION_TOKENS: [&str; 2] = ["module:.", "profile:integration"];
const CLEAN_GRAPH_PATHS: [&str; 3] = [API_JAVA, API_SERVICE_JAVA, CORE_JAVA];
const BASE_GRAPH_PATHS: [&str; 2] = [API_JAVA, CORE_JAVA];
const JAVA_RUN_TOOLS: [&str; 4] = [
    "cfg-002:java-toolchain",
    "dep-001:java-import-cycles",
    "maven-surefire",
    "sup-001:java-suppression",
];

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/java-floor/base/.swe/policy.toml",
        "fixtures/java-floor/base/.github/workflows/fixture-java-stage.yml",
        "fixtures/java-floor/base/pom.xml",
        "fixtures/java-floor/base/src/main/java/com/example/api/Api.java",
        "fixtures/java-floor/base/src/main/java/com/example/core/Core.java",
        "fixtures/java-floor/base/src/main/java/com/example/util/Util.java",
        "fixtures/java-floor/base/src/test/java/com/example/api/ApiTest.java",
        "fixtures/java-floor/green/src/main/java/com/example/api/ApiService.java",
        "fixtures/java-floor/red/src/main/java/com/example/util/Util.java",
        "fixtures/java-floor/red/src/main/java/com/example/api/Api.java",
        "tools/java-floor.lock",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }
    let bytes = |rel: &str| tracked(services, rel);
    let text = |rel: &str| tracked_text(services, rel);
    let version = java_jdk_version(services)?;
    let surefire_version = java_surefire_version(services)?;

    let util_java = text("fixtures/java-floor/base/src/main/java/com/example/util/Util.java")?;
    let note_util = mutate(
        &util_java,
        "        return 1;\n",
        "        // fixture note\n        return 1;\n",
        "base Util.java body",
    )?;
    let cycle_util = bytes("fixtures/java-floor/red/src/main/java/com/example/util/Util.java")?;
    let red_api = bytes("fixtures/java-floor/red/src/main/java/com/example/api/Api.java")?;
    let api_java = text("fixtures/java-floor/base/src/main/java/com/example/api/Api.java")?;
    let near_miss_api = mutate(
        &api_java,
        &api_java,
        "package com.example.api;\n\
         \n\
         import com.example.core.Core;\n\
         \n\
         // @SuppressWarnings(\"all\") in a comment is only text\n\
         public final class Api {\n\
         \x20   @SuppressWarnings(\"unchecked\")\n\
         \x20   public static int value() {\n\
         \x20       String sample = \"@SuppressWarnings(\\\"all\\\")\";\n\
         \x20       return Core.value() + 1 + sample.length() * 0;\n\
         \x20   }\n\
         }\n",
        "base Api.java whole text",
    )?;
    let test_java = text("fixtures/java-floor/base/src/test/java/com/example/api/ApiTest.java")?;
    let zero_test = mutate(
        &test_java,
        "import org.junit.jupiter.api.Test;\n",
        "import org.junit.jupiter.api.Disabled;\nimport org.junit.jupiter.api.Test;\n",
        "base test imports",
    )?;
    let zero_test = mutate(
        &zero_test,
        "    @Test\n",
        "    @Test\n    @Disabled(\"fixture zero\")\n",
        "base test annotation",
    )?;
    let failing_test = mutate(
        &test_java,
        "assertEquals(3, Api.value());",
        "assertEquals(4, Api.value());",
        "base test assertion",
    )?;
    let broken_test = mutate(
        &test_java,
        "assertEquals(3, Api.value());",
        "assertEquals(3, Api.value())",
        "base test assertion",
    )?;
    let policy = text("fixtures/java-floor/base/.swe/policy.toml")?;
    let empty_root_policy = mutate(
        &policy,
        "source_roots = [\"src/main/java\"]",
        "source_roots = [\"src/main/java\", \"src/empty/java\"]",
        "fixture graph source roots",
    )?;
    let workflow = text("fixtures/java-floor/base/.github/workflows/fixture-java-stage.yml")?;
    let drifted_workflow = mutate(
        &workflow,
        "id: surefire",
        "id: surefire-unit",
        "fixture workflow step id",
    )?;
    let lock = text("tools/java-floor.lock")?;
    let drifted_lock = mutate(
        &lock,
        "jdk = \"25.0.5.1\"",
        "jdk = \"0.0.0\"",
        "fixture JDK pin",
    )?;
    let green_service =
        bytes("fixtures/java-floor/green/src/main/java/com/example/api/ApiService.java")?;

    // -------------------------------------------------------------
    // Fixture repository: the base declares the Java floor on
    // its own workflow path, with the api -> core -> util chain.
    // -------------------------------------------------------------
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "java-floor")?;
    write_java_floor_base(services, &repo)?;
    let base = repo.commit_all("fixture base")?;

    // Clean pair: a new acyclic api -> util edge, a measured
    // test over the declared module/profile, and one changed
    // Java file for suppression. Every Java leg completes.
    let clean_head = head_with(&repo, &base, "acyclic edge", |repo| {
        repo.write(API_SERVICE_JAVA, &green_service)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "clean", &base, &clean_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("clean-exit", exit, 0, "");
        assert_no_findings(suite, "clean", report, "DEP-001");
        assert_no_findings(suite, "clean", report, "TST-006");
        assert_no_findings(suite, "clean", report, "SUP-001");
        assert_no_findings(suite, "clean", report, "CFG-002");
        assert_run_coverage(
            suite,
            "clean",
            report,
            "dep-001:java-import-cycles",
            None,
            &CLEAN_GRAPH_PATHS,
            &CLEAN_GRAPH_PATHS,
        );
        assert_run_coverage(
            suite,
            "clean",
            report,
            "maven-surefire",
            Some(&surefire_version),
            &COLLECTION_TOKENS,
            &COLLECTION_TOKENS,
        );
        assert_run_coverage(
            suite,
            "clean",
            report,
            "sup-001:java-suppression",
            None,
            &[API_SERVICE_JAVA],
            &[API_SERVICE_JAVA],
        );
        assert_run_status(
            suite,
            "clean",
            report,
            "cfg-002:java-toolchain",
            "completed",
        );
        let pin_version = crate::release_support::run_by_tool(report, "cfg-002:java-toolchain")
            .and_then(|run| run.get("version"))
            .and_then(Value::as_str);
        suite.check(
            "clean-pin-version",
            pin_version == Some(version.as_str()),
            &format!(
                "expected JDK pin run version {version}; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // A new util -> api edge closes the cycle through the
    // unchanged api -> core -> util chain: one DEP-001 at the
    // new import, and the code still compiles and collects.
    let head = head_with(&repo, &base, "cycle edge", |repo| {
        repo.write(UTIL_JAVA, &cycle_util)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "cycle", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("cycle-exit", exit, 1, "");
        assert_finding(
            suite,
            "cycle",
            report,
            "DEP-001",
            UTIL_JAVA,
            3,
            "new import creates a cycle: util -> api -> core -> util",
        );
        assert_no_findings(suite, "cycle", report, "TST-006");
        assert_run_status(suite, "cycle", report, "maven-surefire", "completed");
    }

    // The same cycle already present at the base is legacy:
    // a head that only annotates its source is not re-stamped.
    let legacy_base = head_with(&repo, &base, "legacy cycle base", |repo| {
        repo.write(UTIL_JAVA, &cycle_util)
    })?;
    let head = head_with(&repo, &legacy_base, "legacy cycle note", |repo| {
        repo.write(UTIL_JAVA, note_util.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "legacy", &legacy_base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("legacy-exit", exit, 0, "");
        assert_no_findings(suite, "legacy", report, "DEP-001");
        assert_run_status(
            suite,
            "legacy",
            report,
            "dep-001:java-import-cycles",
            "completed",
        );
    }

    // A completed collection that executed zero tests (every
    // reported test skipped) is a measured empty stage.
    let zero_head = head_with(&repo, &base, "zero collection", |repo| {
        repo.write(TEST_JAVA, zero_test.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "zero", &base, &zero_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("zero-exit", exit, 1, "");
        assert_finding(
            suite,
            "zero",
            report,
            "TST-006",
            JAVA_WORKFLOW,
            1,
            "collected zero",
        );
        assert_run_status(suite, "zero", report, "maven-surefire", "completed");
    }

    // Failing tests are a measured stage blocker, never an
    // incomplete collection and never a zero.
    let failing_head = head_with(&repo, &base, "failing tests", |repo| {
        repo.write(TEST_JAVA, failing_test.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "failing", &base, &failing_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("failing-exit", exit, 1, "");
        assert_finding(
            suite,
            "failing",
            report,
            "TST-006",
            JAVA_WORKFLOW,
            1,
            "ran failing tests",
        );
        assert_run_status(suite, "failing", report, "maven-surefire", "completed");
    }

    // A test source that does not compile blocks the stage:
    // the collection is incomplete, never a measured zero.
    let head = head_with(&repo, &base, "broken test source", |repo| {
        repo.write(TEST_JAVA, broken_test.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "broken", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("broken-exit", exit, 2, "");
        assert_no_findings(suite, "broken", report, "TST-006");
        assert_run_status(suite, "broken", report, "maven-surefire", "failed");
        assert_reason_contains(suite, "broken", report, "java test collection incomplete");
    }

    // Broad suppression on a changed line blocks at its span.
    let head = head_with(&repo, &base, "broad suppression", |repo| {
        repo.write(API_JAVA, &red_api)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "suppression", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("suppression-exit", exit, 1, "");
        assert_finding(
            suite,
            "suppression",
            report,
            "SUP-001",
            API_JAVA,
            6,
            "broad lint suppression",
        );
        assert_no_findings(suite, "suppression", report, "TST-006");
    }

    // A specific lint name, a comment that merely looks like
    // the annotation, and the same text in a string literal
    // are all text, not findings.
    let head = head_with(&repo, &base, "specific suppression", |repo| {
        repo.write(API_JAVA, near_miss_api.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "suppression-near-miss",
        &base,
        &head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("suppression-near-miss-exit", exit, 0, "");
        assert_no_findings(suite, "suppression-near-miss", report, "SUP-001");
        assert_run_status(
            suite,
            "suppression-near-miss",
            report,
            "sup-001:java-suppression",
            "completed",
        );
    }

    // Mapping drift at the base: collection completes over
    // the declared module/profile, but the declared step is
    // absent from the workflow, so the stage finding lands
    // there once collection completed.
    let mapping_base = head_with(&repo, &base, "mapping drift base", |repo| {
        repo.write(JAVA_WORKFLOW, drifted_workflow.as_bytes())
    })?;
    let head = head_with(&repo, &mapping_base, "collecting head", |repo| {
        repo.write(UTIL_JAVA, note_util.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "mapping", &mapping_base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("mapping-exit", exit, 1, "");
        assert_finding(
            suite,
            "mapping",
            report,
            "TST-006",
            JAVA_WORKFLOW,
            1,
            "is not mapped in workflow",
        );
        assert_run_status(suite, "mapping", report, "maven-surefire", "completed");
    }

    // A declared source root with no Java sources incompletes
    // extraction: a required gap (2), never a clean graph and
    // never a DEP-001 claim.
    let graph_base = head_with(&repo, &base, "empty graph root base", |repo| {
        repo.write(POLICY_PATH, empty_root_policy.as_bytes())
    })?;
    let head = head_with(&repo, &graph_base, "collecting head", |repo| {
        repo.write(UTIL_JAVA, note_util.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "graph-gap", &graph_base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("graph-gap-exit", exit, 2, "");
        assert_no_findings(suite, "graph-gap", report, "DEP-001");
        assert_run_status(
            suite,
            "graph-gap",
            report,
            "dep-001:java-import-cycles",
            "failed",
        );
        assert_reason_contains(suite, "graph-gap", report, "graph incomplete");
    }

    // Pin drift at the base: the probed JDK mismatches the
    // drifted pin (CFG-002, version_mismatch, verdict 2)
    // while a measured broad suppression survives beside it.
    let pin_base = head_with(&repo, &base, "pin drift base", |repo| {
        repo.write(LOCK_PATH, drifted_lock.as_bytes())
    })?;
    let head = head_with(&repo, &pin_base, "suppression over pin drift", |repo| {
        repo.write(API_JAVA, &red_api)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "pin", &pin_base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("pin-exit", exit, 2, "");
        assert_finding(
            suite,
            "pin",
            report,
            "CFG-002",
            LOCK_PATH,
            1,
            "java toolchain pin incomplete (version_mismatch)",
        );
        assert_run_status(
            suite,
            "pin",
            report,
            "cfg-002:java-toolchain",
            "version_mismatch",
        );
        assert_finding_count(suite, "pin", report, "SUP-001", 1);
        assert_finding(
            suite,
            "pin",
            report,
            "SUP-001",
            API_JAVA,
            6,
            "broad lint suppression",
        );
        assert_run_status(suite, "pin", report, "maven-surefire", "failed");
    }

    // Missing required tools in the child are the child's
    // verdict 2 with a CFG-002 naming the tool — never the
    // suite's own infrastructure failure. Each override is an
    // empty home the suite creates in its scratch namespace.
    let no_jdk = services.scratch_root.join("no-jdk-home");
    fs::create_dir_all(&no_jdk).map_err(|err| format!("could not create scratch dir: {err}"))?;
    let head = head_with(&repo, &base, "collecting head", |repo| {
        repo.write(UTIL_JAVA, note_util.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "missing-jdk",
        &base,
        &head,
        &[("JAVA_HOME", no_jdk.as_os_str().to_os_string())],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("missing-jdk-exit", exit, 2, "");
        assert_finding(
            suite,
            "missing-jdk",
            report,
            "CFG-002",
            LOCK_PATH,
            1,
            "javac for pinned JDK not found under JAVA_HOME",
        );
        assert_run_status(
            suite,
            "missing-jdk",
            report,
            "cfg-002:java-toolchain",
            "missing_tool",
        );
        assert_reason_contains(
            suite,
            "missing-jdk",
            report,
            "java collection incomplete (missing_tool)",
        );
    }

    let no_maven = services.scratch_root.join("no-maven-home");
    fs::create_dir_all(&no_maven).map_err(|err| format!("could not create scratch dir: {err}"))?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "missing-maven",
        &base,
        &head,
        &[("MAVEN_HOME", no_maven.as_os_str().to_os_string())],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("missing-maven-exit", exit, 2, "");
        assert_finding(
            suite,
            "missing-maven",
            report,
            "CFG-002",
            LOCK_PATH,
            1,
            "mvn for pinned Maven",
        );
        assert_run_status(
            suite,
            "missing-maven",
            report,
            "cfg-002:java-toolchain",
            "missing_tool",
        );
    }

    // A head-side pin edit is a protected-input change: the
    // check still runs with the base pin, so collection
    // completes while CFG-001 names the lock path.
    let head = head_with(&repo, &base, "head pin edit", |repo| {
        repo.write(LOCK_PATH, drifted_lock.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "protected-pin", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("protected-pin-exit", exit, 1, "");
        assert_finding(
            suite,
            "protected-pin",
            report,
            "CFG-001",
            LOCK_PATH,
            1,
            "policy-changed",
        );
        assert_no_findings(suite, "protected-pin", report, "CFG-002");
        assert_run_status(
            suite,
            "protected-pin",
            report,
            "maven-surefire",
            "completed",
        );
    }

    // Undeclared floors stay disabled: a broad Java
    // suppression over a base declaring no Java floor gains
    // no Java legs and no finding, and coverage over the pair
    // is empty with exit 0 (no fabricated gap rows).
    let undeclared_policy = "enabled = true\nstrict = false\n";
    let undeclared_base = head_with(&repo, &base, "undeclared base", |repo| {
        repo.write(POLICY_PATH, undeclared_policy.as_bytes())
    })?;
    let undeclared_head = head_with(
        &repo,
        &undeclared_base,
        "broad suppression undeclared",
        |repo| repo.write(API_JAVA, &red_api),
    )?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "undeclared",
        &undeclared_base,
        &undeclared_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("undeclared-exit", exit, 0, "");
        assert_no_findings(suite, "undeclared", report, "SUP-001");
        for tool in JAVA_RUN_TOOLS {
            assert_no_run(suite, "undeclared", report, tool);
        }
    }

    // A head-side declaration cannot enable the floor its
    // base did not declare: only the protected-policy change
    // itself fires, with no Java legs credited.
    let head = head_with(&repo, &undeclared_base, "self enabling head", |repo| {
        repo.write(POLICY_PATH, policy.as_bytes())?;
        repo.write(API_JAVA, &red_api)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "self-enable",
        &undeclared_base,
        &head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("self-enable-exit", exit, 1, "");
        assert_finding_count(suite, "self-enable", report, "CFG-001", 1);
        assert_finding(
            suite,
            "self-enable",
            report,
            "CFG-001",
            POLICY_PATH,
            1,
            "policy-changed",
        );
        assert_no_findings(suite, "self-enable", report, "SUP-001");
        for tool in JAVA_RUN_TOOLS {
            assert_no_run(suite, "self-enable", report, tool);
        }
    }

    // Coverage through the real doctor command over the clean
    // pair: three Java rows, every axis covered over its
    // non-empty requested set.
    let out = doctor_coverage_at(services, &repo, &base, &clean_head, &[])?;
    suite.expect_exit("doctor-clean-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-clean", &out.stdout) {
        suite.check(
            "doctor-clean-exit-code",
            report.get("exit_code").and_then(Value::as_i64) == Some(0),
            &format!(
                "expected coverage exit_code 0; got {}",
                report.get("exit_code").cloned().unwrap_or(Value::Null)
            ),
        );
        let rows = report
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        suite.check(
            "doctor-clean-row-count",
            rows.len() == 3,
            &format!("expected exactly the three Java rows; rows: {rows:?}"),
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

    // Failing tests are evidence, not a coverage gap: the
    // collection run completed over the requested scope, so
    // the stage row stays covered even though the protected
    // check itself blocks (1) on the measured failures.
    let out = doctor_coverage_at(services, &repo, &base, &failing_head, &[])?;
    suite.expect_exit("doctor-failing-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-failing", &out.stdout) {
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
            "DEP-001",
            &BASE_GRAPH_PATHS,
            &BASE_GRAPH_PATHS,
        );
        assert_java_row_covered(suite, &report, "SUP-001", &[TEST_JAVA], &[TEST_JAVA]);
    }

    // Doctor gap control: a completed zero collection gaps
    // only the Java stage row while the other axes stay
    // covered on their own evidence.
    let out = doctor_coverage_at(services, &repo, &base, &zero_head, &[])?;
    suite.expect_exit("doctor-zero-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-zero", &out.stdout) {
        assert_row_gap(suite, "doctor-zero", &report, "TST-006", "collected zero");
        assert_java_row_covered(
            suite,
            &report,
            "DEP-001",
            &BASE_GRAPH_PATHS,
            &BASE_GRAPH_PATHS,
        );
        assert_java_row_covered(suite, &report, "SUP-001", &[TEST_JAVA], &[TEST_JAVA]);
    }

    // Doctor over a pair whose base declares no Java floor:
    // zero rows and exit 0, never fabricated gap rows.
    let out = doctor_coverage_at(services, &repo, &undeclared_base, &undeclared_head, &[])?;
    suite.expect_exit("doctor-undeclared-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-undeclared", &out.stdout) {
        let rows = report
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        suite.check(
            "doctor-undeclared-rows",
            rows.is_empty(),
            &format!("expected no coverage rows; rows: {rows:?}"),
        );
    }

    let mut fixtures_after: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_after.push(tracked(services, rel)?);
    }
    suite.check(
        "fixtures-unchanged",
        fixtures_after == fixtures_before,
        "tracked fixture bytes changed during the suite",
    );
    Ok(())
}

fn assert_row_gap(suite: &mut Suite, name: &str, report: &Value, rule: &str, needle: &str) {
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
