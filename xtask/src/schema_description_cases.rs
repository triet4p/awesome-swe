//! Cases for the schema-description gate: real fixture commits
//! whose base declares the Python floor and opts one schema
//! artifact in, judged by the real binary in protected-inputs
//! mode (JSON and text) and through `doctor --coverage`. Every
//! head is an independent commit from the shared base carrying
//! the tracked schema artifact bytes and one clean Python edit,
//! changing only the predicate under proof, so a mismatch is
//! always attributable to the schema-description evidence or to
//! the floor case a head deliberately combines with it.
//!
//! A fixture that cannot be read or committed, or a child that
//! cannot be spawned, is infrastructure (suite exit 2); a child
//! that runs but returns an unexpected exit or payload is
//! evidence (suite exit 1).

use std::env;
use std::ffi::OsString;
use std::path::Path;

use serde_json::Value;

use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::{
    assert_cfg, assert_pair, check_protected_at, head_with, review_record,
};
use crate::python_floor::{
    assert_doctor_covered, assert_finding, assert_finding_count, assert_no_findings,
    assert_reason_contains, assert_run_coverage, check_floor_at, coverage_row, doctor_coverage_at,
    tracked, tracked_text, write_floor_base,
};
use crate::release_support::{
    GitRepo, Services, Suite, findings_by_rule, parse_json, run_aw, run_by_tool,
};

const SCHEMA_PATH: &str = "schemas/outbound.schema.json";
const SCHEMA_COPY_PATH: &str = "schemas/outbound-copy.schema.json";
const POLICY_PATH: &str = ".swe/policy.toml";
const WORKFLOW_PATH: &str = ".github/workflows/fixture-stage.yml";
const DOC_TOOL: &str = "doc-005:schema-description";
const DOC_RULE: &str = "DOC-005";
const RED_POINTER: &str = "#/$defs/Payload/properties/code";
const SCHEMA_SECTION: &str = "[schema_description]\npaths = [\"schemas/outbound.schema.json\"]\n";

pub(crate) fn run_cases(
    suite: &mut Suite,
    services: &Services,
    pyright_exe: &Path,
    python_exe: &Path,
) -> Result<(), String> {
    let overrides = child_overrides(pyright_exe, python_exe)?;
    let fixture_rels = [
        "fixtures/DOC-005/red/schemas/outbound.schema.json",
        "fixtures/DOC-005/green/schemas/outbound.schema.json",
        "fixtures/DOC-005/base/.swe/policy.toml",
        "fixtures/TST-006/base/.swe/policy.toml",
        "fixtures/TST-006/base/fixture-stage.yml",
        "fixtures/TST-006/unsupported/tests/test_stage.py",
        "fixtures/DEP-001/green/src/a.py",
        "fixtures/SUP-001/green/sample.py",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }
    let red_schema = tracked(
        services,
        "fixtures/DOC-005/red/schemas/outbound.schema.json",
    )?;
    let green_schema = tracked(
        services,
        "fixtures/DOC-005/green/schemas/outbound.schema.json",
    )?;
    let green_base_schema = mutate(
        &String::from_utf8(green_schema.clone())
            .map_err(|_| "green schema fixture is not valid UTF-8".to_string())?,
        "\"title\": \"Outbound\"",
        "\"title\": \"Outbound Fixture\"",
        "green schema root title",
    )?
    .into_bytes();
    let dep_green_a = tracked(services, "fixtures/DEP-001/green/src/a.py")?;
    let sup001_green = tracked(services, "fixtures/SUP-001/green/sample.py")?;
    let floor_policy = tracked_text(services, "fixtures/TST-006/base/.swe/policy.toml")?;
    let workflow_text = tracked_text(services, "fixtures/TST-006/base/fixture-stage.yml")?;
    let spliced_policy = format!("{floor_policy}{SCHEMA_SECTION}");

    // -------------------------------------------------------------
    // Fixture repository: the base declares the floor and opts
    // the schema artifact in. The base carries the green schema
    // under a changed root title, so the red and green heads are
    // both real schema diffs from the same base.
    // -------------------------------------------------------------
    let repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "schema-description",
    )?;
    write_floor_base(services, &repo)?;
    repo.write(POLICY_PATH, spliced_policy.as_bytes())?;
    repo.write(SCHEMA_PATH, &green_base_schema)?;
    let base = repo.commit_all("fixture base")?;

    let apply_clean = |repo: &GitRepo| -> Result<(), String> {
        repo.write("src/a.py", &dep_green_a)?;
        repo.write("src/sample.py", &sup001_green)
    };

    // Registered red: exactly one DOC-005 error at the nested
    // required field, over a completed required run.
    let red_head = head_with(&repo, &base, "red schema", |repo| {
        apply_clean(repo)?;
        repo.write(SCHEMA_PATH, &red_schema)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "registered-red",
        &base,
        &red_head,
        &overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("registered-red-exit", exit, 1, "");
        assert_pair(suite, "registered-red", report, &base, &red_head);
        assert_oid_shape(suite, &base, &red_head);
        assert_finding_count(suite, "registered-red", report, DOC_RULE, 1);
        assert_finding(
            suite,
            "registered-red",
            report,
            DOC_RULE,
            SCHEMA_PATH,
            1,
            RED_POINTER,
        );
        assert_finding_shape(suite, "registered-red", report);
        assert_doc_completed(suite, "registered-red", report);
    }

    // Registered green: no DOC-005 finding over the same
    // completed run, in JSON and in text, and doctor coverage
    // still proves exactly the three floor axes.
    let green_head = head_with(&repo, &base, "green schema", |repo| {
        apply_clean(repo)?;
        repo.write(SCHEMA_PATH, &green_schema)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "registered-green",
        &base,
        &green_head,
        &overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("registered-green-exit", exit, 0, "");
        assert_pair(suite, "registered-green", report, &base, &green_head);
        assert_no_findings(suite, "registered-green", report, DOC_RULE);
        assert_doc_completed(suite, "registered-green", report);
    }
    let out = doctor_coverage_at(services, &repo, &base, &green_head, &overrides)?;
    suite.expect_exit("doctor-covered-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-covered", &out.stdout) {
        assert_doctor_covered(suite, &report, &base, &green_head);
        suite.check(
            "doctor-covered-no-doc-row",
            coverage_row(&report, DOC_RULE, "python").is_none(),
            "DOC-005 must not appear as a doctor coverage (floor) row",
        );
    }
    check_text(
        suite,
        services,
        &repo,
        "text-green",
        &base,
        &green_head,
        &overrides,
        0,
        false,
    )?;
    check_text(
        suite, services, &repo, "text-red", &base, &red_head, &overrides, 1, true,
    )?;

    // Outside the registry: the red bytes at a sibling path the
    // base never registered stay unjudged, and only the schema
    // run for the registered green path exists.
    let outside_head = head_with(&repo, &base, "red bytes outside registry", |repo| {
        apply_clean(repo)?;
        repo.write(SCHEMA_COPY_PATH, &red_schema)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "outside-registry",
        &base,
        &outside_head,
        &overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("outside-registry-exit", exit, 0, "");
        assert_pair(suite, "outside-registry", report, &base, &outside_head);
        assert_no_findings(suite, "outside-registry", report, DOC_RULE);
        assert_doc_completed(suite, "outside-registry", report);
        suite.check(
            "outside-registry-single-doc-run",
            doc_runs(report).len() == 1,
            &format!(
                "expected exactly one schema-description run; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // Artifact not checkable, two independent heads: deletion
    // and malformed JSON are incomplete (exit 2 with a failed
    // required run), never a fabricated missing-description
    // finding and never a covered target.
    let missing_head = head_with(&repo, &base, "registered schema deleted", |repo| {
        apply_clean(repo)?;
        repo.remove(SCHEMA_PATH)
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "artifact-missing",
        &base,
        &missing_head,
        &overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("artifact-missing-exit", exit, 2, "");
        assert_pair(suite, "artifact-missing", report, &base, &missing_head);
        assert_no_findings(suite, "artifact-missing", report, DOC_RULE);
        assert_doc_failed(suite, "artifact-missing", report, "missing");
        assert_reason_contains(suite, "artifact-missing", report, "missing");
    }
    let malformed_head = head_with(&repo, &base, "registered schema malformed", |repo| {
        apply_clean(repo)?;
        repo.write(SCHEMA_PATH, b"{not json\n")
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "artifact-malformed",
        &base,
        &malformed_head,
        &overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("artifact-malformed-exit", exit, 2, "");
        assert_pair(suite, "artifact-malformed", report, &base, &malformed_head);
        assert_no_findings(suite, "artifact-malformed", report, DOC_RULE);
        assert_doc_failed(suite, "artifact-malformed", report, "incomplete");
        assert_reason_contains(suite, "artifact-malformed", report, "malformed");
    }

    // Trust counter-proof: a head that writes the red artifact
    // and removes the opt-in is protected policy drift, and the
    // base binding still fires DOC-005. Replaying the exact pair
    // with an approved review record downgrades only the CFG-001
    // finding, and green worktree bytes written after the red
    // commit never turn the committed head green.
    let trust_head = head_with(&repo, &base, "red schema without opt-in", |repo| {
        apply_clean(repo)?;
        repo.write(SCHEMA_PATH, &red_schema)?;
        repo.write(POLICY_PATH, floor_policy.as_bytes())
    })?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "trust-head-optout",
        &base,
        &trust_head,
        &overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("trust-head-optout-exit", exit, 1, "");
        assert_pair(suite, "trust-head-optout", report, &base, &trust_head);
        assert_cfg(
            suite,
            "trust-head-optout",
            report,
            &[POLICY_PATH],
            "error",
            "review required",
        );
        assert_finding_count(suite, "trust-head-optout", report, DOC_RULE, 1);
        assert_finding(
            suite,
            "trust-head-optout",
            report,
            DOC_RULE,
            SCHEMA_PATH,
            1,
            RED_POINTER,
        );
        assert_doc_completed(suite, "trust-head-optout", report);
    }
    let record = review_record(&base, &trust_head, &[POLICY_PATH], "approved");
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "trust-replay",
        &base,
        &trust_head,
        &overrides,
        Some(&record),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("trust-replay-exit", exit, 1, "");
        assert_pair(suite, "trust-replay", report, &base, &trust_head);
        assert_cfg(
            suite,
            "trust-replay",
            report,
            &[POLICY_PATH],
            "advisory",
            "review approved",
        );
        assert_finding_count(suite, "trust-replay", report, DOC_RULE, 1);
        assert_doc_completed(suite, "trust-replay", report);
    }
    repo.write(SCHEMA_PATH, &green_schema)?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &repo,
        "trust-worktree-green",
        &base,
        &trust_head,
        &overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("trust-worktree-green-exit", exit, 1, "");
        assert_finding_count(suite, "trust-worktree-green", report, DOC_RULE, 1);
        assert_doc_completed(suite, "trust-worktree-green", report);
    }

    // No opt-in at a separate base: the red artifact at a path
    // that looks registered creates no run and no finding.
    let disabled_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "schema-description-disabled",
    )?;
    write_floor_base(services, &disabled_repo)?;
    disabled_repo.write(SCHEMA_PATH, &green_base_schema)?;
    let disabled_base = disabled_repo.commit_all("disabled fixture base")?;
    let disabled_head = head_with(
        &disabled_repo,
        &disabled_base,
        "red schema, no opt-in",
        |repo| {
            apply_clean(repo)?;
            repo.write(SCHEMA_PATH, &red_schema)
        },
    )?;
    let (exit, report) = check_floor_at(
        suite,
        services,
        &disabled_repo,
        "disabled-base",
        &disabled_base,
        &disabled_head,
        &overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("disabled-base-exit", exit, 0, "");
        assert_pair(
            suite,
            "disabled-base",
            report,
            &disabled_base,
            &disabled_head,
        );
        assert_no_findings(suite, "disabled-base", report, DOC_RULE);
        suite.check(
            "disabled-base-no-doc-run",
            doc_runs(report).is_empty(),
            &format!(
                "expected no schema-description run without opt-in; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // Floor gap counter-proof: the unsupported pytest scope on
    // its own base, with the schema green. Doctor still reports
    // the gap axis and exits non-zero; a completed
    // schema-description run never compensates for it.
    let gap_policy = mutate(
        &spliced_policy,
        "paths = [\"tests/test_stage.txt\"]",
        "paths = [\"tests/test_stage.py\"]",
        "unsupported stage paths",
    )?;
    let gap_workflow = mutate(
        &workflow_text,
        "tests/test_stage.txt",
        "tests/test_stage.py",
        "unsupported workflow run",
    )?;
    let gap_base = head_with(&repo, &base, "unsupported scope base", |repo| {
        repo.write(POLICY_PATH, gap_policy.as_bytes())?;
        repo.write(WORKFLOW_PATH, gap_workflow.as_bytes())
    })?;
    let unsupported_py = tracked(services, "fixtures/TST-006/unsupported/tests/test_stage.py")?;
    let gap_head = head_with(&repo, &gap_base, "module stage with green schema", |repo| {
        apply_clean(repo)?;
        repo.write(SCHEMA_PATH, &green_schema)?;
        repo.write("tests/test_stage.py", &unsupported_py)
    })?;
    let out = doctor_coverage_at(services, &repo, &gap_base, &gap_head, &overrides)?;
    suite.expect_exit("doctor-gap-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-gap", &out.stdout) {
        assert_pair(suite, "doctor-gap", &report.clone(), &gap_base, &gap_head);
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
        suite.check(
            "doctor-gap-no-doc-row",
            coverage_row(&report, DOC_RULE, "python").is_none(),
            "DOC-005 must not appear as a doctor coverage (floor) row",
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

/// Child environment pinning the validated tools: the Python
/// interpreter by absolute path through `AW_SWE_PYTHON`, and the
/// validated Pyright directory first on `PATH` with the rest of
/// the harness `PATH` retained behind it.
fn child_overrides(
    pyright_exe: &Path,
    python_exe: &Path,
) -> Result<Vec<(&'static str, OsString)>, String> {
    let pyright_dir = pyright_exe
        .parent()
        .ok_or_else(|| "validated Pyright path has no parent directory".to_string())?
        .to_path_buf();
    let mut entries = vec![pyright_dir];
    entries.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let path = env::join_paths(entries)
        .map_err(|err| format!("could not build child PATH from validated Pyright: {err}"))?;
    Ok(vec![
        ("AW_SWE_PYTHON", python_exe.as_os_str().to_os_string()),
        ("PATH", path),
    ])
}

fn doc_runs(report: &Value) -> Vec<&Value> {
    report
        .get("runs")
        .and_then(Value::as_array)
        .map(|runs| {
            runs.iter()
                .filter(|run| run.get("tool").and_then(Value::as_str) == Some(DOC_TOOL))
                .collect()
        })
        .unwrap_or_default()
}

fn assert_oid_shape(suite: &mut Suite, base: &str, head: &str) {
    let full = |oid: &str| oid.len() == 40 && oid.chars().all(|ch| ch.is_ascii_hexdigit());
    suite.check(
        "registered-red-full-oids",
        full(base) && full(head) && base != head,
        &format!("expected distinct full base/head OIDs; got {base} / {head}"),
    );
}

fn assert_finding_shape(suite: &mut Suite, name: &str, report: &Value) {
    let findings = findings_by_rule(report, DOC_RULE);
    suite.check(
        &format!("{name}-finding-shape"),
        findings.iter().any(|finding| {
            finding.get("column").and_then(Value::as_i64) == Some(1)
                && finding
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains("required field \"code\""))
        }),
        &format!(
            "expected {DOC_RULE} finding at column 1 naming required field \"code\"; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// The schema-description run completed over exactly the
/// registered path, with no native tool exit.
fn assert_doc_completed(suite: &mut Suite, name: &str, report: &Value) {
    assert_run_coverage(
        suite,
        name,
        report,
        DOC_TOOL,
        None,
        &[SCHEMA_PATH],
        &[SCHEMA_PATH],
    );
    let run = run_by_tool(report, DOC_TOOL);
    suite.check(
        &format!("{name}-doc-run-shape"),
        run.is_some_and(|run| {
            run.get("rules") == Some(&Value::Array(vec![Value::String(DOC_RULE.to_string())]))
                && run.get("native_exit").is_none()
        }),
        &format!(
            "expected required {DOC_TOOL} run over [{DOC_RULE}] with no native_exit; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// The schema-description run failed as required, keeping the
/// requested path, covering no target, and stating its reason.
fn assert_doc_failed(suite: &mut Suite, name: &str, report: &Value, needle: &str) {
    let run = run_by_tool(report, DOC_TOOL);
    let strings = |run: &Value, key: &str| -> Vec<String> {
        run.get(key)
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    suite.check(
        &format!("{name}-doc-run-failed"),
        run.is_some_and(|run| {
            run.get("required").and_then(Value::as_bool) == Some(true)
                && run.get("status").and_then(Value::as_str) == Some("failed")
                && strings(run, "requested") == [SCHEMA_PATH]
                && strings(run, "targets").is_empty()
                && run
                    .get("reason")
                    .and_then(Value::as_str)
                    .is_some_and(|reason| reason.contains(needle))
        }),
        &format!(
            "expected failed required {DOC_TOOL} run requested=[{SCHEMA_PATH}] targets=[] \
             reason containing {needle:?}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// One text-mode protected-inputs run over the pair: the green
/// exit carries the clean verdict line, the red exit carries
/// the DOC-005 error line with its pointer.
#[allow(clippy::too_many_arguments)]
fn check_text(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    overrides: &[(&str, OsString)],
    expected_exit: i32,
    expect_doc_error: bool,
) -> Result<(), String> {
    let args = [
        "check",
        "--changed",
        base,
        "--head",
        head,
        "--protected-inputs",
    ];
    let out = run_aw(services, &repo.root, &args, overrides)?;
    suite.expect_exit(
        &format!("{name}-exit"),
        out.exit,
        expected_exit,
        &out.combined(),
    );
    if expect_doc_error {
        suite.check(
            &format!("{name}-doc-line"),
            out.stdout.contains(&format!("error {DOC_RULE}:"))
                && out.stdout.contains(SCHEMA_PATH)
                && out.stdout.contains(RED_POINTER),
            &format!(
                "expected text {DOC_RULE} error at {SCHEMA_PATH} with {RED_POINTER}; stdout: {}",
                out.stdout
            ),
        );
    } else {
        suite.check(
            &format!("{name}-clean"),
            out.stdout.contains("verdict: pass (exit 0)")
                && out.stdout.contains("findings: none")
                && !out.stdout.contains(&format!("error {DOC_RULE}:")),
            &format!(
                "expected clean text verdict with no {DOC_RULE} error; stdout: {}",
                out.stdout
            ),
        );
    }
    Ok(())
}
