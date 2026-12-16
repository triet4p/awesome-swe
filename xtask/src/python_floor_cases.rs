//! Cases for the Python floor gate: real fixture commits whose
//! base declares the floor, judged by the real binary in
//! protected-inputs mode and through `doctor --coverage`. Heads
//! are assembled from the tracked base/red/green overlays (the
//! tracked suppression fixtures included), changing only the
//! predicate under proof; the other axes stay at their green
//! background so each case isolates one measured outcome. The
//! fixture workflow lives only inside the scratch repository.
//!
//! A fixture that cannot be read or committed, or a child that
//! cannot be spawned, is infrastructure (suite exit 2); a child
//! that runs but returns an unexpected exit or payload is
//! evidence (suite exit 1). Deliberate environment damage turns
//! only the child environment, never the inputs: the same pair
//! that passes clean must come back incomplete, with measured
//! findings kept.

use serde_json::Value;
use swe_adapter::python::{PYRIGHT_VERSION, PYTEST_VERSION};
use swe_adapter::ruff::RUFF_VERSION;

use crate::pilot_policy::wrong_first_path;
use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::{assert_cfg, assert_pair, head_with};
use crate::python_floor::{
    assert_doctor_covered, assert_finding, assert_finding_count, assert_native_exit,
    assert_no_findings, assert_reason_contains, assert_run_coverage, assert_run_status,
    check_floor_at, coverage_row, doctor_coverage_at, pyright_less_path, tracked, tracked_text,
    write_floor_base,
};
use crate::release_support::{GitRepo, Services, Suite, findings_by_rule, parse_json, run_by_tool};

const WORKFLOW_PATH: &str = ".github/workflows/fixture-stage.yml";
const POLICY_PATH: &str = ".swe/policy.toml";
const STAGE_TXT: &str = "tests/test_stage.txt";
const SAMPLE_COPY: &str = "src/sample.py";
const CYCLES_TOOL: &str = "dep-001:import-cycles";
const SUPPRESSION_TOOL: &str = "sup-001:python-suppression";

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/DEP-001/base/src/a.py",
        "fixtures/DEP-001/base/src/b.py",
        "fixtures/DEP-001/base/src/c.py",
        "fixtures/DEP-001/red/src/a.py",
        "fixtures/DEP-001/red/src/b.py",
        "fixtures/DEP-001/red/src/c.py",
        "fixtures/DEP-001/green/src/a.py",
        "fixtures/DEP-001/green/src/b.py",
        "fixtures/DEP-001/green/src/c.py",
        "fixtures/TST-006/base/.swe/policy.toml",
        "fixtures/TST-006/base/fixture-stage.yml",
        "fixtures/TST-006/red/tests/test_stage.txt",
        "fixtures/TST-006/green/tests/test_stage.txt",
        "fixtures/TST-006/unsupported/tests/test_stage.py",
        "fixtures/TST-006/red/typed/type_error.py",
        "fixtures/TST-006/green/typed/type_error.py",
        "fixtures/SUP-003/red/src/sample.py",
        "fixtures/SUP-003/green/src/sample.py",
        "fixtures/SUP-001/red/sample.py",
        "fixtures/SUP-001/green/sample.py",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }
    let bytes = |rel: &str| tracked(services, rel);
    let dep_base_c = bytes("fixtures/DEP-001/base/src/c.py")?;
    let dep_red = [
        bytes("fixtures/DEP-001/red/src/a.py")?,
        bytes("fixtures/DEP-001/red/src/b.py")?,
        bytes("fixtures/DEP-001/red/src/c.py")?,
    ];
    let dep_green_a = bytes("fixtures/DEP-001/green/src/a.py")?;
    let sup003_red = bytes("fixtures/SUP-003/red/src/sample.py")?;
    let sup003_green = bytes("fixtures/SUP-003/green/src/sample.py")?;
    let sup001_red = bytes("fixtures/SUP-001/red/sample.py")?;
    let sup001_green = bytes("fixtures/SUP-001/green/sample.py")?;
    let fixture_lock = bytes("tools/ruff-fixture.lock")?;
    let policy_text = tracked_text(services, "fixtures/TST-006/base/.swe/policy.toml")?;
    let workflow_text = tracked_text(services, "fixtures/TST-006/base/fixture-stage.yml")?;

    // -------------------------------------------------------------
    // Fixture repository: the base declares the floor.
    // -------------------------------------------------------------
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "python-floor")?;
    write_floor_base(services, &repo)?;
    let base = repo.commit_all("fixture base")?;

    // Import cycles: the old cycle stays clean without a new
    // edge, a new edge closing it fires once at the new import,
    // and a new acyclic edge stays clean.
    let dep_no_edge_c = {
        let mut copy = dep_base_c.clone();
        copy.extend_from_slice(b"# fixture note\n");
        copy
    };
    let head = head_with(&repo, &base, "no new edge", |repo| {
        repo.write("src/c.py", &dep_no_edge_c)
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "dep-no-new-edge", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("dep-no-new-edge-exit", exit, 0, "");
        assert_pair(suite, "dep-no-new-edge", report, &base, &head);
        assert_no_findings(suite, "dep-no-new-edge", report, "DEP-001");
        assert_run_status(suite, "dep-no-new-edge", report, CYCLES_TOOL, "completed");
    }

    let dep_red_head = head_with(&repo, &base, "new closing edge", |repo| {
        for (index, module) in ["a.py", "b.py", "c.py"].iter().enumerate() {
            repo.write(&format!("src/{module}"), &dep_red[index])?;
        }
        Ok(())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "dep-red", &base, &dep_red_head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("dep-red-exit", exit, 1, "");
        assert_pair(suite, "dep-red", report, &base, &dep_red_head);
        assert_finding_count(suite, "dep-red", report, "DEP-001", 1);
        assert_finding(
            suite,
            "dep-red",
            report,
            "DEP-001",
            "src/c.py",
            1,
            "c -> a -> b -> c",
        );
        assert_run_status(suite, "dep-red", report, CYCLES_TOOL, "completed");
        assert_no_findings(suite, "dep-red", report, "TST-006");
        assert_no_findings(suite, "dep-red", report, "SUP-003");
    }

    let head = head_with(&repo, &base, "acyclic neighbor edge", |repo| {
        repo.write("src/a.py", &dep_green_a)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "dep-green", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("dep-green-exit", exit, 0, "");
        assert_pair(suite, "dep-green", report, &base, &head);
        assert_no_findings(suite, "dep-green", report, "DEP-001");
    }

    // Stage collection: text without an example measures zero,
    // the green background text collects (the full-green case).
    let red_txt = bytes("fixtures/TST-006/red/tests/test_stage.txt")?;
    let head = head_with(&repo, &base, "empty stage text", |repo| {
        repo.write(STAGE_TXT, &red_txt)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "tst-zero", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("tst-zero-exit", exit, 1, "");
        assert_pair(suite, "tst-zero", report, &base, &head);
        assert_finding_count(suite, "tst-zero", report, "TST-006", 1);
        assert_finding(
            suite,
            "tst-zero",
            report,
            "TST-006",
            STAGE_TXT,
            1,
            "collected zero",
        );
        assert_run_coverage(
            suite,
            "tst-zero",
            report,
            "pytest",
            Some(PYTEST_VERSION),
            &[STAGE_TXT],
            &[STAGE_TXT],
        );
        assert_no_findings(suite, "tst-zero", report, "DEP-001");
    }

    // Full green: every leg clean over the green background.
    let full_green_head = head_with(&repo, &base, "full green", |repo| {
        apply_green(repo, &dep_green_a, &sup001_green)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "full-green",
        &base,
        &full_green_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("full-green-exit", exit, 0, "");
        assert_pair(suite, "full-green", report, &base, &full_green_head);
        for rule in ["DEP-001", "TST-006", "SUP-001", "SUP-003", "ruff-format"] {
            assert_no_findings(suite, "full-green", report, rule);
        }
        assert_run_coverage(
            suite,
            "full-green",
            report,
            CYCLES_TOOL,
            None,
            &["src/a.py", "src/b.py", "src/c.py", "src/sample.py"],
            &["src/a.py", "src/b.py", "src/c.py", "src/sample.py"],
        );
        assert_pytest_completed(suite, "full-green", report, STAGE_TXT);
        assert_run_coverage(
            suite,
            "full-green",
            report,
            "pyright",
            Some(PYRIGHT_VERSION),
            &["typed"],
            &["typed"],
        );
        assert_run_coverage(
            suite,
            "full-green",
            report,
            "ruff",
            Some(RUFF_VERSION),
            &["src/a.py", "src/sample.py"],
            &["src/a.py", "src/sample.py"],
        );
        assert_run_coverage(
            suite,
            "full-green",
            report,
            "ruff-format",
            Some(RUFF_VERSION),
            &["src/a.py", "src/sample.py"],
            &["src/a.py", "src/sample.py"],
        );
        assert_run_coverage(
            suite,
            "full-green",
            report,
            SUPPRESSION_TOOL,
            None,
            &["src/a.py", "src/sample.py"],
            &["src/a.py", "src/sample.py"],
        );
    }

    // Suppression audits over the sample copy.
    let head = head_with(&repo, &base, "stale inline suppression", |repo| {
        repo.write(SAMPLE_COPY, &sup003_red)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "sup003-red", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("sup003-red-exit", exit, 1, "");
        assert_pair(suite, "sup003-red", report, &base, &head);
        assert_finding_count(suite, "sup003-red", report, "SUP-003", 1);
        assert_finding(
            suite,
            "sup003-red",
            report,
            "SUP-003",
            SAMPLE_COPY,
            1,
            &format!("bound: Ruff {RUFF_VERSION}"),
        );
        assert_no_findings(suite, "sup003-red", report, "RUF100");
        assert_no_findings(suite, "sup003-red", report, "F401");
        assert_native_exit(suite, "sup003-red", report, "ruff", 1);
    }

    let head = head_with(&repo, &base, "needed suppression", |repo| {
        repo.write(SAMPLE_COPY, &sup003_green)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "sup003-green", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("sup003-green-exit", exit, 0, "");
        assert_sup003_clean(suite, "sup003-green", report);
    }

    let head = head_with(&repo, &base, "import and suppression removed", |repo| {
        repo.write(SAMPLE_COPY, b"NAME = \"fixture\"\n")
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "sup003-removed", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("sup003-removed-exit", exit, 0, "");
        assert_sup003_clean(suite, "sup003-removed", report);
    }

    let head = head_with(&repo, &base, "bare suppression", |repo| {
        repo.write(SAMPLE_COPY, &sup001_red)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "sup001-red", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("sup001-red-exit", exit, 1, "");
        assert_finding_count(suite, "sup001-red", report, "SUP-001", 1);
        let findings = findings_by_rule(report, "SUP-001");
        suite.check(
            "sup001-red-finding",
            findings.iter().any(|finding| {
                finding.get("path").and_then(Value::as_str) == Some(SAMPLE_COPY)
                    && finding.get("line").and_then(Value::as_i64) == Some(1)
                    && finding.get("severity").and_then(Value::as_str) == Some("error")
            }),
            &format!(
                "expected SUP-001 error at {SAMPLE_COPY}:1; findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_native_exit(suite, "sup001-red", report, "ruff", 0);
        assert_no_findings(suite, "sup001-red", report, "SUP-003");
        assert_run_coverage(
            suite,
            "sup001-red",
            report,
            SUPPRESSION_TOOL,
            None,
            &[SAMPLE_COPY],
            &[SAMPLE_COPY],
        );
    }

    let head = head_with(&repo, &base, "specific suppression removed", |repo| {
        repo.write(SAMPLE_COPY, &sup001_green)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "sup001-green", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("sup001-green-exit", exit, 0, "");
        assert_no_findings(suite, "sup001-green", report, "SUP-001");
    }

    // Format and type legs, each measured by its own tool.
    let head = head_with(&repo, &base, "format drift", |repo| {
        apply_green(repo, &dep_green_a, &sup001_green)?;
        repo.write("src/format_probe.py", b"VALUE=1\n")
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "format-red", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("format-red-exit", exit, 1, "");
        assert_finding_count(suite, "format-red", report, "ruff-format", 1);
        assert_finding(
            suite,
            "format-red",
            report,
            "ruff-format",
            "src/format_probe.py",
            1,
            "reformat",
        );
        assert_native_exit(suite, "format-red", report, "ruff-format", 1);
        assert_no_findings(suite, "format-red", report, "DEP-001");
        assert_no_findings(suite, "format-red", report, "TST-006");
    }

    let red_typed = bytes("fixtures/TST-006/red/typed/type_error.py")?;
    let head = head_with(&repo, &base, "type error", |repo| {
        repo.write("typed/type_error.py", &red_typed)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "type-red", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("type-red-exit", exit, 1, "");
        assert_run_coverage(
            suite,
            "type-red",
            report,
            "pyright",
            Some(PYRIGHT_VERSION),
            &["typed"],
            &["typed"],
        );
        assert_native_exit(suite, "type-red", report, "pyright", 1);
        let typed_findings: Vec<_> = report
            .get("findings")
            .and_then(Value::as_array)
            .map(|findings| {
                findings
                    .iter()
                    .filter(|finding| {
                        finding.get("path").and_then(Value::as_str) == Some("typed/type_error.py")
                    })
                    .collect()
            })
            .unwrap_or_default();
        suite.check(
            "type-red-diagnostic",
            typed_findings.iter().any(|finding| {
                finding.get("severity").and_then(Value::as_str) == Some("error")
                    && finding.get("line").and_then(Value::as_i64) == Some(1)
                    && finding
                        .get("rule_id")
                        .and_then(Value::as_str)
                        .is_some_and(|code| code.starts_with("report"))
            }),
            &format!(
                "expected a native Pyright error at typed/type_error.py:1; findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_no_findings(suite, "type-red", report, "TST-006");
    }

    // Trust: pin and policy changes at the head are protected
    // drift; the base pin and base declaration still govern.
    let head = head_with(&repo, &base, "pin drift", |repo| {
        apply_green(repo, &dep_green_a, &sup001_green)?;
        repo.write("tools/ruff.lock", &fixture_lock)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "pin-drift", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("pin-drift-exit", exit, 1, "");
        assert_pair(suite, "pin-drift", report, &base, &head);
        assert_cfg(
            suite,
            "pin-drift",
            report,
            &["tools/ruff.lock"],
            "error",
            "review required",
        );
        assert_run_coverage(
            suite,
            "pin-drift",
            report,
            "ruff",
            Some(RUFF_VERSION),
            &["src/a.py", "src/sample.py"],
            &["src/a.py", "src/sample.py"],
        );
    }

    let evil_policy = mutate(
        &policy_text,
        "paths = [\"tests/test_stage.txt\"]",
        "paths = [\"tests/evil.txt\"]",
        "head policy stage paths",
    )?;
    let head = head_with(&repo, &base, "policy drift", |repo| {
        apply_green(repo, &dep_green_a, &sup001_green)?;
        repo.write(POLICY_PATH, evil_policy.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "policy-drift", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("policy-drift-exit", exit, 1, "");
        assert_cfg(
            suite,
            "policy-drift",
            report,
            &[POLICY_PATH],
            "error",
            "review required",
        );
        assert_pytest_completed(suite, "policy-drift", report, STAGE_TXT);
        assert_no_findings(suite, "policy-drift", report, "TST-006");
    }

    // Mapping drift at the base: collection completes, the
    // declared stage is not what the workflow runs.
    let drifted_workflow = mutate(
        &workflow_text,
        "tests/test_stage.txt",
        "tests/other_stage.txt",
        "fixture workflow run",
    )?;
    let mapping_base = head_with(&repo, &base, "mapping drift base", |repo| {
        repo.write(WORKFLOW_PATH, drifted_workflow.as_bytes())
    })?;
    let head = head_with(&repo, &mapping_base, "collecting head", |repo| {
        repo.write(SAMPLE_COPY, &sup001_green)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "tst-mapping",
        &mapping_base,
        &head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("tst-mapping-exit", exit, 1, "");
        assert_finding_count(suite, "tst-mapping", report, "TST-006", 1);
        assert_finding(
            suite,
            "tst-mapping",
            report,
            "TST-006",
            WORKFLOW_PATH,
            1,
            "not mapped",
        );
        assert_pytest_completed(suite, "tst-mapping", report, STAGE_TXT);
    }

    // Unsupported scope: a declared module path needs candidate
    // import, so collection is incomplete, never empty.
    let py_policy = mutate(
        &policy_text,
        "paths = [\"tests/test_stage.txt\"]",
        "paths = [\"tests/test_stage.py\"]",
        "unsupported stage paths",
    )?;
    let py_workflow = mutate(
        &workflow_text,
        "tests/test_stage.txt",
        "tests/test_stage.py",
        "unsupported workflow run",
    )?;
    let unsupported_base = head_with(&repo, &base, "unsupported base", |repo| {
        repo.write(POLICY_PATH, py_policy.as_bytes())?;
        repo.write(WORKFLOW_PATH, py_workflow.as_bytes())
    })?;
    let unsupported_py = bytes("fixtures/TST-006/unsupported/tests/test_stage.py")?;
    let unsupported_head = head_with(&repo, &unsupported_base, "module stage", |repo| {
        repo.write("tests/test_stage.py", &unsupported_py)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "tst-unsupported",
        &unsupported_base,
        &unsupported_head,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("tst-unsupported-exit", exit, 2, "");
        assert_pair(
            suite,
            "tst-unsupported",
            report,
            &unsupported_base,
            &unsupported_head,
        );
        assert_no_findings(suite, "tst-unsupported", report, "TST-006");
        assert_run_status(suite, "tst-unsupported", report, "pytest", "failed");
        let unsupported = run_by_tool(report, "pytest")
            .and_then(|run| run.get("unsupported"))
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<String>>()
            })
            .unwrap_or_default();
        suite.check(
            "tst-unsupported-scope",
            unsupported == ["tests/test_stage.py"],
            &format!(
                "expected pytest unsupported=[tests/test_stage.py]; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_reason_contains(suite, "tst-unsupported", report, "unsupported");
    }

    // Deliberate environment damage over pairs that already ran.
    let less_path = pyright_less_path(services)?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "broken-pyright",
        &base,
        &dep_red_head,
        &[("PATH", less_path)],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("broken-pyright-exit", exit, 2, "");
        assert_finding_count(suite, "broken-pyright", report, "DEP-001", 1);
        assert_run_status(suite, "broken-pyright", report, "pyright", "missing_tool");
        suite.check(
            "broken-pyright-run-reason",
            run_by_tool(report, "pyright")
                .and_then(|run| run.get("reason"))
                .and_then(Value::as_str)
                .is_some_and(|reason| reason.contains("Pyright")),
            &format!(
                "expected pyright run reason containing \"Pyright\"; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    let wrong_path = wrong_first_path(services)?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "wrong-ruff",
        &base,
        &full_green_head,
        &[("PATH", wrong_path)],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("wrong-ruff-exit", exit, 2, "");
        assert_run_status(suite, "wrong-ruff", report, "ruff", "version_mismatch");
    }

    let absent_python = services
        .scratch_root
        .join("absent-python.exe")
        .into_os_string();
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "broken-python",
        &base,
        &full_green_head,
        &[("AW_SWE_PYTHON", absent_python)],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("broken-python-exit", exit, 2, "");
        assert_run_status(suite, "broken-python", report, "pytest", "failed");
        assert_reason_contains(suite, "broken-python", report, "AW_SWE_PYTHON");
    }

    // Coverage through the real doctor command.
    let out = doctor_coverage_at(services, &repo, &base, &full_green_head, &[])?;
    suite.expect_exit("doctor-covered-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-covered", &out.stdout) {
        assert_doctor_covered(suite, &report, &base, &full_green_head);
    }

    let out = doctor_coverage_at(services, &repo, &unsupported_base, &unsupported_head, &[])?;
    suite.expect_exit("doctor-gap-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-gap", &out.stdout) {
        let row = coverage_row(&report, "TST-006", "python");
        suite.check(
            "doctor-gap-row",
            row.is_some_and(|row| {
                row.get("status").and_then(Value::as_str) == Some("gap")
                    && row
                        .get("gaps")
                        .and_then(Value::as_array)
                        .is_some_and(|gaps| !gaps.is_empty())
            }),
            &format!(
                "expected a TST-006 gap row; rows: {}",
                report.get("rows").cloned().unwrap_or(Value::Null)
            ),
        );
        suite.check(
            "doctor-gap-exit-code",
            report.get("exit_code").and_then(Value::as_i64) == Some(2),
            &format!(
                "expected coverage exit_code 2; got {}",
                report.get("exit_code").cloned().unwrap_or(Value::Null)
            ),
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

fn apply_green(repo: &GitRepo, green_a: &[u8], sample: &[u8]) -> Result<(), String> {
    repo.write("src/a.py", green_a)?;
    repo.write(SAMPLE_COPY, sample)
}

fn assert_pytest_completed(suite: &mut Suite, name: &str, report: &Value, target: &str) {
    assert_run_coverage(
        suite,
        name,
        report,
        "pytest",
        Some(PYTEST_VERSION),
        &[target],
        &[target],
    );
}

fn assert_sup003_clean(suite: &mut Suite, name: &str, report: &Value) {
    assert_no_findings(suite, name, report, "SUP-003");
    assert_no_findings(suite, name, report, "RUF100");
    assert_no_findings(suite, name, report, "F401");
    assert_native_exit(suite, name, report, "ruff", 0);
}
