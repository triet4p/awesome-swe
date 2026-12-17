//! Cases for the Rust floor gate: real fixture commits whose
//! base declares both floors (each language on its own workflow
//! path), judged by the real binary in protected-inputs mode
//! and through `doctor --coverage`. Heads are assembled from
//! the tracked base/red/green Rust overlays and small mutations
//! of the tracked base texts, changing only the predicate under
//! proof; the Python background stays at its green base so each
//! case isolates one measured outcome. A fixture that cannot be
//! read or committed, or a child that cannot be spawned, is
//! infrastructure (suite exit 2); a child that runs but returns
//! an unexpected exit or payload is evidence (suite exit 1).

use serde_json::Value;

use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::{assert_pair, head_with};
use crate::python_floor::{
    assert_doctor_covered, assert_finding, assert_finding_count, assert_native_exit,
    assert_no_findings, assert_run_coverage, assert_run_status, check_floor_at, coverage_row,
    doctor_coverage_at, tracked, tracked_text,
};
use crate::release_support::{GitRepo, Services, Suite, parse_json, run_by_tool};
use crate::rust_floor::{
    assert_no_run, assert_rust_row_covered, rust_version, write_rust_floor_base,
};

const RUST_WORKFLOW: &str = ".github/workflows/fixture-rust-stage.yml";
const PYTHON_WORKFLOW: &str = ".github/workflows/fixture-stage.yml";
const C_RS: &str = "src/c.rs";
const POLICY_PATH: &str = ".swe/policy.toml";
const COLLECTION_TOKENS: [&str; 5] = [
    "stage:rust-unit",
    "job:test",
    "step:cargo-test",
    "feature:fixture",
    "target:any",
];
const COLLECTION_TARGETS: [&str; 2] = ["src/lib.rs", "tests/fixture_test.rs"];
const GRAPH_PATHS: [&str; 4] = ["src/a.rs", "src/b.rs", "src/c.rs", "src/lib.rs"];
const RUST_RUN_TOOLS: [&str; 7] = [
    "cfg-002:rust-toolchain",
    "cargo-metadata",
    "cargo-fmt",
    "cargo-clippy",
    "cargo-test",
    "dep-001:rust-import-cycles",
    "sup-001:rust-suppression",
];

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/rust-floor/base/Cargo.toml",
        "fixtures/rust-floor/base/.swe/policy.toml",
        "fixtures/rust-floor/base/.github/workflows/fixture-rust-stage.yml",
        "fixtures/rust-floor/base/src/lib.rs",
        "fixtures/rust-floor/base/src/a.rs",
        "fixtures/rust-floor/base/src/b.rs",
        "fixtures/rust-floor/base/src/c.rs",
        "fixtures/rust-floor/base/tests/fixture_test.rs",
        "fixtures/rust-floor/red/src/a.rs",
        "fixtures/rust-floor/red/src/c.rs",
        "fixtures/rust-floor/red/tests/fixture_test.rs",
        "fixtures/rust-floor/green/src/c.rs",
        "rust-toolchain.toml",
        "fixtures/DEP-001/green/src/a.py",
        "fixtures/SUP-001/green/sample.py",
        "fixtures/TST-006/unsupported/tests/test_stage.py",
        "fixtures/TST-006/base/fixture-stage.yml",
        "fixtures/TST-006/base/.swe/policy.toml",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }
    let bytes = |rel: &str| tracked(services, rel);
    let text = |rel: &str| tracked_text(services, rel);
    let version = rust_version(services)?;

    let base_c = text("fixtures/rust-floor/base/src/c.rs")?;
    let note_c = mutate(
        &base_c,
        "    3\n",
        "    // fixture note\n    3\n",
        "base c.rs body",
    )?;
    let fmt_c = mutate(
        &base_c,
        &base_c,
        "pub fn c_value( ) -> i32 { 3 }\n",
        "base c.rs whole text",
    )?;
    let clippy_c = mutate(
        &base_c,
        &base_c,
        "#[deny(clippy::needless_return)]\npub fn c_value() -> i32 {\n    return 3;\n}\n",
        "base c.rs whole text",
    )?;
    let near_miss_c = mutate(
        &base_c,
        &base_c,
        "// #[allow(warnings)] in a comment is only text\n\
         #[allow(dead_code)]\npub fn c_value() -> i32 {\n    3\n}\n",
        "base c.rs whole text",
    )?;
    let red_a = bytes("fixtures/rust-floor/red/src/a.rs")?;
    let red_c = bytes("fixtures/rust-floor/red/src/c.rs")?;
    let red_tests = bytes("fixtures/rust-floor/red/tests/fixture_test.rs")?;
    let green_c = bytes("fixtures/rust-floor/green/src/c.rs")?;
    let cargo_toml = text("fixtures/rust-floor/base/Cargo.toml")?;
    let broken_toml = mutate(
        &cargo_toml,
        "name = \"rust-floor-fixture\"\n",
        "",
        "fixture manifest name",
    )?;
    let combined_policy = text("fixtures/rust-floor/base/.swe/policy.toml")?;
    let pin_text = text("rust-toolchain.toml")?;
    let drifted_pin = mutate(&pin_text, "1.100.0", "1.99.0", "fixture toolchain pin")?;
    let rust_workflow = text("fixtures/rust-floor/base/.github/workflows/fixture-rust-stage.yml")?;
    let drifted_rust_workflow = mutate(
        &rust_workflow,
        "id: cargo-test",
        "id: cargo-test-unit",
        "rust fixture workflow step id",
    )?;

    // -------------------------------------------------------------
    // Fixture repository: the base declares both floors, each
    // language on its own workflow path.
    // -------------------------------------------------------------
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "rust-floor")?;
    write_rust_floor_base(services, &repo)?;
    let base = repo.commit_all("fixture base")?;

    // Clean pair: a Rust comment change over the green
    // background completes every leg, including the declared
    // feature collection.
    let head = head_with(&repo, &base, "rust note", |repo| {
        repo.write(C_RS, note_c.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "clean", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("clean-exit", exit, 0, "");
        assert_pair(suite, "clean", report, &base, &head);
        assert_no_findings(suite, "clean", report, "DEP-001");
        assert_no_findings(suite, "clean", report, "SUP-001");
        assert_no_findings(suite, "clean", report, "TST-006");
        assert_collection_completed(suite, "clean", report, &version);
        assert_run_coverage(
            suite,
            "clean",
            report,
            "dep-001:rust-import-cycles",
            None,
            &GRAPH_PATHS,
            &GRAPH_PATHS,
        );
        assert_run_status(
            suite,
            "clean",
            report,
            "cfg-002:rust-toolchain",
            "completed",
        );
        let pin_version = run_by_tool(report, "cfg-002:rust-toolchain")
            .and_then(|run| run.get("version"))
            .and_then(Value::as_str);
        suite.check(
            "clean-pin-version",
            pin_version == Some(version.as_str()),
            &format!(
                "expected rust toolchain run version {version}; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // Module graph: a new edge closing a cycle fires once at
    // the new import even though the native compile of the same
    // head completes clean.
    let head = head_with(&repo, &base, "cycle edge", |repo| {
        repo.write("src/a.rs", &red_a)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "cycle", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("cycle-exit", exit, 1, "");
        assert_pair(suite, "cycle", report, &base, &head);
        assert_finding_count(suite, "cycle", report, "DEP-001", 1);
        assert_finding(
            suite,
            "cycle",
            report,
            "DEP-001",
            "src/a.rs",
            1,
            "src::a -> src::b -> src::a",
        );
        assert_run_status(
            suite,
            "cycle",
            report,
            "dep-001:rust-import-cycles",
            "completed",
        );
        assert_run_status(suite, "cycle", report, "cargo-clippy", "completed");
        assert_native_exit(suite, "cycle", report, "cargo-clippy", 0);
        assert_no_findings(suite, "cycle", report, "TST-006");
        assert_no_findings(suite, "cycle", report, "SUP-001");
    }

    // Near-miss: a new acyclic edge stays clean.
    let head = head_with(&repo, &base, "acyclic edge", |repo| {
        repo.write(C_RS, &green_c)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "acyclic", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("acyclic-exit", exit, 0, "");
        assert_no_findings(suite, "acyclic", report, "DEP-001");
        assert_run_status(
            suite,
            "acyclic",
            report,
            "dep-001:rust-import-cycles",
            "completed",
        );
    }

    // Stage collection: a completed zero is TST-006 at the
    // declared workflow, never an incomplete run.
    let head = head_with(&repo, &base, "zero collection", |repo| {
        repo.write("tests/fixture_test.rs", &red_tests)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "zero", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("zero-exit", exit, 1, "");
        assert_finding_count(suite, "zero", report, "TST-006", 1);
        assert_finding(
            suite,
            "zero",
            report,
            "TST-006",
            RUST_WORKFLOW,
            1,
            "collected zero test nodes",
        );
        assert_run_status(suite, "zero", report, "cargo-test", "completed");
        assert_native_exit(suite, "zero", report, "cargo-test", 0);
    }

    // Suppression: a broad allow on a changed line fires at the
    // attribute; a specific lint and comment lookalike text do
    // not.
    let head = head_with(&repo, &base, "broad suppression", |repo| {
        repo.write(C_RS, &red_c)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "suppression", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("suppression-exit", exit, 1, "");
        assert_finding_count(suite, "suppression", report, "SUP-001", 1);
        assert_finding(
            suite,
            "suppression",
            report,
            "SUP-001",
            C_RS,
            1,
            "broad lint suppression",
        );
        assert_run_status(
            suite,
            "suppression",
            report,
            "sup-001:rust-suppression",
            "completed",
        );
    }

    let head = head_with(&repo, &base, "specific suppression", |repo| {
        repo.write(C_RS, near_miss_c.as_bytes())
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
            "sup-001:rust-suppression",
            "completed",
        );
    }

    // Native format drift and a blocking Clippy diagnostic are
    // separate measured cases, each with its own run evidence.
    let head = head_with(&repo, &base, "format drift", |repo| {
        repo.write(C_RS, fmt_c.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "format", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("format-exit", exit, 1, "");
        assert_finding(
            suite,
            "format",
            report,
            "rustfmt",
            C_RS,
            1,
            "would reformat",
        );
        assert_run_status(suite, "format", report, "cargo-fmt", "completed");
        assert_native_exit(suite, "format", report, "cargo-fmt", 1);
    }

    let head = head_with(&repo, &base, "clippy error", |repo| {
        repo.write(C_RS, clippy_c.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "clippy", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("clippy-exit", exit, 1, "");
        assert_finding(
            suite,
            "clippy",
            report,
            "clippy::needless_return",
            C_RS,
            3,
            "unneeded `return` statement",
        );
        assert_run_status(suite, "clippy", report, "cargo-clippy", "completed");
        assert_native_exit(suite, "clippy", report, "cargo-clippy", 101);
        assert_no_findings(suite, "clippy", report, "TST-006");
    }

    // Metadata broken in the child snapshot: the required run
    // fails with its reason and covers nothing.
    let head = head_with(&repo, &base, "broken metadata", |repo| {
        repo.write("Cargo.toml", broken_toml.as_bytes())
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "metadata", &base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("metadata-exit", exit, 2, "");
        assert_run_status(suite, "metadata", report, "cargo-metadata", "failed");
        let run = run_by_tool(report, "cargo-metadata");
        suite.check(
            "metadata-no-covered-targets",
            run.is_some_and(|run| {
                run.get("targets")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
                    && run
                        .get("reason")
                        .and_then(Value::as_str)
                        .is_some_and(|reason| reason.contains("Cargo metadata exited"))
            }),
            &format!(
                "expected failed cargo-metadata run with no targets and its reason; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // Mapping drift at the base: collection completes over the
    // declared profile, but the declared step is absent from
    // the Rust workflow, so the stage finding lands there.
    let mapping_base = head_with(&repo, &base, "rust mapping drift base", |repo| {
        repo.write(RUST_WORKFLOW, drifted_rust_workflow.as_bytes())
    })?;
    let head = head_with(&repo, &mapping_base, "collecting head", |repo| {
        repo.write(C_RS, note_c.as_bytes())
    })?;
    let (exit, report) =
        check_floor_at(suite, services, &repo, "mapping", &mapping_base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("mapping-exit", exit, 1, "");
        assert_finding_count(suite, "mapping", report, "TST-006", 1);
        assert_finding(
            suite,
            "mapping",
            report,
            "TST-006",
            RUST_WORKFLOW,
            1,
            "not mapped",
        );
        assert_collection_completed(suite, "mapping", report, &version);
    }

    // Pin mismatch at the base: CFG-002 plus incomplete native
    // legs (exit 2), while an independently measured broad
    // suppression in the same head stays in the report.
    let pin_base = head_with(&repo, &base, "pin drift base", |repo| {
        repo.write("rust-toolchain.toml", drifted_pin.as_bytes())
    })?;
    let head = head_with(&repo, &pin_base, "suppression over pin drift", |repo| {
        repo.write(C_RS, &red_c)
    })?;
    let (exit, report) = check_floor_at(suite, services, &repo, "pin", &pin_base, &head, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("pin-exit", exit, 2, "");
        assert_finding_count(suite, "pin", report, "CFG-002", 1);
        assert_finding(
            suite,
            "pin",
            report,
            "CFG-002",
            "rust-toolchain.toml",
            1,
            "rust toolchain pin incomplete",
        );
        assert_run_status(suite, "pin", report, "cfg-002:rust-toolchain", "failed");
        assert_finding_count(suite, "pin", report, "SUP-001", 1);
        assert_finding(
            suite,
            "pin",
            report,
            "SUP-001",
            C_RS,
            1,
            "broad lint suppression",
        );
    }

    // Undeclared floors stay disabled: a broad Rust suppression
    // over a base declaring neither floor gains no Rust legs
    // and no finding, and coverage over the pair is empty with
    // exit 0 (no fabricated gap rows).
    let undeclared_policy = "enabled = true\nstrict = false\n";
    let undeclared_base = head_with(&repo, &base, "undeclared base", |repo| {
        repo.write(POLICY_PATH, undeclared_policy.as_bytes())
    })?;
    let undeclared_head = head_with(
        &repo,
        &undeclared_base,
        "broad suppression undeclared",
        |repo| repo.write(C_RS, &red_c),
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
        for tool in RUST_RUN_TOOLS {
            assert_no_run(suite, "undeclared", report, tool);
        }
    }

    // A head-side declaration cannot enable the floor its base
    // did not declare: only the protected-policy change itself
    // fires, with no Rust legs and no Rust finding credited.
    let head = head_with(&repo, &undeclared_base, "self enabling head", |repo| {
        repo.write(POLICY_PATH, combined_policy.as_bytes())?;
        repo.write(C_RS, &red_c)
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
        for tool in RUST_RUN_TOOLS {
            assert_no_run(suite, "self-enable", report, tool);
        }
    }

    // Coverage through the real doctor command over the clean
    // two-language pair: six rows, Python and Rust both covered
    // on every axis.
    let green_a = bytes("fixtures/DEP-001/green/src/a.py")?;
    let green_sample = bytes("fixtures/SUP-001/green/sample.py")?;
    let clean_head = head_with(&repo, &base, "doctor clean head", |repo| {
        repo.write("src/a.py", &green_a)?;
        repo.write("src/sample.py", &green_sample)?;
        repo.write(C_RS, note_c.as_bytes())
    })?;
    let out = doctor_coverage_at(services, &repo, &base, &clean_head, &[])?;
    suite.expect_exit("doctor-clean-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-clean", &out.stdout) {
        assert_doctor_covered(suite, &report, &base, &clean_head);
        let rows = report
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        suite.check(
            "doctor-clean-row-count",
            rows.len() == 7,
            &format!(
                "expected seven coverage rows; rows: {:?}",
                Value::Array(rows.clone())
            ),
        );
        assert_rust_row_covered(suite, &report, "DEP-001", &GRAPH_PATHS, &GRAPH_PATHS);
        assert_rust_row_covered(
            suite,
            &report,
            "TST-006",
            &COLLECTION_TOKENS,
            &COLLECTION_TARGETS,
        );
        assert_rust_row_covered(suite, &report, "SUP-001", &[C_RS], &[C_RS]);
    }

    // Doctor Rust-gap control: broken metadata gaps the Rust
    // stage row with its reason and doctor exits 2 while every
    // Python row stays covered.
    let meta_head = head_with(&repo, &base, "doctor rust gap head", |repo| {
        repo.write("src/a.py", &green_a)?;
        repo.write("src/sample.py", &green_sample)?;
        repo.write(C_RS, note_c.as_bytes())?;
        repo.write("Cargo.toml", broken_toml.as_bytes())
    })?;
    let out = doctor_coverage_at(services, &repo, &base, &meta_head, &[])?;
    suite.expect_exit("doctor-rust-gap-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-rust-gap", &out.stdout) {
        assert_row_gap(suite, "doctor-rust-gap", &report, "TST-006", "rust");
        for rule in ["DEP-001", "TST-006", "SUP-001", "SUP-003"] {
            assert_row_covered_status(suite, "doctor-rust-gap", &report, rule, "python");
        }
        suite.check(
            "doctor-rust-gap-exit-code",
            report.get("exit_code").and_then(Value::as_i64) == Some(2),
            &format!(
                "expected coverage exit_code 2; got {}",
                report.get("exit_code").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // Doctor Python-gap control: an unsupported Python stage
    // gaps only the Python row; the Rust rows stay covered on
    // their own workflow and scope.
    let py_policy = mutate(
        &combined_policy,
        "paths = [\"tests/test_stage.txt\"]",
        "paths = [\"tests/test_stage.py\"]",
        "unsupported python stage paths",
    )?;
    let py_workflow = mutate(
        &text("fixtures/TST-006/base/fixture-stage.yml")?,
        "tests/test_stage.txt",
        "tests/test_stage.py",
        "unsupported python workflow run",
    )?;
    let py_gap_base = head_with(&repo, &base, "python gap base", |repo| {
        repo.write(POLICY_PATH, py_policy.as_bytes())?;
        repo.write(PYTHON_WORKFLOW, py_workflow.as_bytes())
    })?;
    let unsupported_py = bytes("fixtures/TST-006/unsupported/tests/test_stage.py")?;
    let py_gap_head = head_with(&repo, &py_gap_base, "python gap head", |repo| {
        repo.write("tests/test_stage.py", &unsupported_py)?;
        repo.write(C_RS, note_c.as_bytes())
    })?;
    let out = doctor_coverage_at(services, &repo, &py_gap_base, &py_gap_head, &[])?;
    suite.expect_exit("doctor-python-gap-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-python-gap", &out.stdout) {
        assert_row_gap(suite, "doctor-python-gap", &report, "TST-006", "python");
        for rule in ["DEP-001", "TST-006", "SUP-001"] {
            assert_row_covered_status(suite, "doctor-python-gap", &report, rule, "rust");
        }
        suite.check(
            "doctor-python-gap-exit-code",
            report.get("exit_code").and_then(Value::as_i64) == Some(2),
            &format!(
                "expected coverage exit_code 2; got {}",
                report.get("exit_code").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // Doctor over a pair whose base declares neither floor:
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
            rows.is_empty() && report.get("exit_code").and_then(Value::as_i64) == Some(0),
            &format!(
                "expected no coverage rows and exit_code 0; rows: {:?}, exit_code: {}",
                Value::Array(rows.clone()),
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

fn assert_collection_completed(suite: &mut Suite, name: &str, report: &Value, version: &str) {
    assert_run_coverage(
        suite,
        name,
        report,
        "cargo-test",
        Some(version),
        &COLLECTION_TOKENS,
        &COLLECTION_TARGETS,
    );
}

fn assert_row_gap(suite: &mut Suite, name: &str, report: &Value, rule: &str, language: &str) {
    let row = coverage_row(report, rule, language);
    suite.check(
        &format!("{name}-{language}-{rule}-gap"),
        row.is_some_and(|row| {
            row.get("status").and_then(Value::as_str) == Some("gap")
                && row
                    .get("gaps")
                    .and_then(Value::as_array)
                    .is_some_and(|gaps| !gaps.is_empty())
        }),
        &format!(
            "expected a {language} {rule} gap row with reasons; rows: {}",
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
    suite.check(
        &format!("{name}-{language}-{rule}-covered"),
        row.is_some_and(|row| row.get("status").and_then(Value::as_str) == Some("covered")),
        &format!(
            "expected a covered {language} {rule} row; rows: {}",
            report.get("rows").cloned().unwrap_or(Value::Null)
        ),
    );
}
