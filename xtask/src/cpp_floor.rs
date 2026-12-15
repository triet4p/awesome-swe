//! C++ floor gate suite.
//!
//! Builds `aw-swe` from this checkout and runs it in
//! protected-inputs mode and in `doctor --coverage` mode over
//! real Git fixture repositories whose base declares the C++
//! floor in its tracked `.swe/policy.toml`: one CMake project
//! (the `core` and `util` units over a shared directory, the
//! pinned `tools/cpp-floor.lock`, and the Clang, CMake, and
//! Ninja executables the checkout lock names), and one stage
//! bound to a fixture workflow job/step that is matched as
//! data, never executed. Heads are independent commits over
//! the base that change only the predicate under proof; every
//! case asserts its exit code plus the JSON evidence: exact
//! findings, run statuses, versions, requested/covered scope,
//! and coverage rows. A head that declares a floor the base
//! does not gains no C++ legs. One joint Python/Rust/Java/C++
//! base proves a single doctor report carrying every
//! language's covered axes, with a C++-only gap beside covered
//! rows in the other languages as the negative control.
//!
//! Exit codes: 0 when every assertion matched, 1 when the
//! binary ran but its exit or payload mismatched, 2 when a
//! case could not be built or run at all (missing Git or
//! pinned Ruff, an unset or invalid
//! `AW_SWE_TEST_WRONG_RUFF`, an unresolvable pinned C++
//! toolchain, a failed build or spawn, or a fixture that
//! cannot be committed). The suite preflight probes the
//! pinned toolchain once; a child case that points a tool
//! home at a missing directory proves the child's own
//! missing-tool verdict `2` without turning the suite itself
//! into an infrastructure failure. A CLI case that exits with
//! its expected code — including expected negative exits 1
//! and 2 — never fails the suite by itself. This suite calls
//! only its own cases through the prepared entry; it does not
//! chain the older gates or invoke nested Cargo beyond the
//! product's own native C++ legs.

use std::fs;
use std::path::Path;

use serde_json::Value;
use swe_adapter::cpp_toolchain::{CppToolchain, parse_cpp_pin_lock};

use crate::docs;
use crate::release_support::{
    Services, Suite, build_aw_swe, checked_tools, services_for, unique_scratch_root,
};

/// Fixture-relative paths the base writer copies into the
/// scratch repository, mirroring the tracked fixture layout
/// at the repository root.
const BASE_FILES: &[&str] = &[
    "native/CMakeLists.txt",
    "native/.clang-format",
    "native/.clang-tidy",
    "native/core/answer.h",
    "native/core/b.h",
    "native/core/gamma.h",
    "native/core/answer.cpp",
    "native/core/b.cpp",
    "native/common/shared.h",
    "native/util/util.h",
    "native/util/util.cpp",
];

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "cpp-floor: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("cpp-floor: FAILED {failure}");
            }
            eprintln!(
                "cpp-floor: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("cpp-floor: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let tools = checked_tools(true)?;
    checked_cpp_toolchain(&root)?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("cpp-floor")?;
    let _guard = crate::release_support::ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    run_prepared(&services)
}

/// Run the C++ floor cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact,
/// and the probed tools (including the validated
/// wrong-version Ruff counter-proof) in `services`, plus this
/// suite's scratch namespace. The pinned C++ toolchain named
/// by the checkout's `tools/cpp-floor.lock` is resolved and
/// probed here as well, over the same provision the
/// standalone entry uses. Failure classification is
/// unchanged: `Err` is infrastructure, a returned suite with
/// failures is evidence mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    checked_cpp_toolchain(&services.root)?;
    let mut suite = Suite::new("cpp-floor");
    crate::cpp_floor_cases::run_cases(&mut suite, services)?;
    crate::cpp_floor_joint_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}

/// Resolve the C++ toolchain pinned by this checkout's
/// `tools/cpp-floor.lock` against the process environment.
/// Any failure is infrastructure: the fixture base carries
/// the same pin, so a suite environment without it could
/// never run a case.
pub(crate) fn checked_cpp_toolchain(root: &Path) -> Result<CppToolchain, String> {
    let pin_text = tracked_text_path(root, "tools/cpp-floor.lock")?;
    let pin = parse_cpp_pin_lock(&pin_text)
        .map_err(|err| format!("could not parse the pinned C++ toolchain lock: {err}"))?;
    CppToolchain::resolve(&pin)
        .map_err(|err| format!("pinned C++ toolchain could not be resolved: {err}"))
}

fn tracked_text_path(root: &Path, rel: &str) -> Result<String, String> {
    let bytes = crate::release_support::read_tracked(root, rel)?;
    String::from_utf8(bytes).map_err(|_| format!("tracked file {rel} is not valid UTF-8"))
}

/// Build the fixture base in `repo`: the shared tracked
/// catalog and pins, then the C++-only `.swe/policy.toml`
/// replacing the Python-floor one, the C++ pin lock, the C++
/// fixture workflow on its own workflow path, the CMake
/// recipe, the trusted style and tidy configs, and the
/// tracked C++ sources (the answer/b chain over the shared
/// header, and the util unit beside it). The Python
/// background files the shared base also writes stay
/// undeclared: no Python floor is opted in here, so no
/// Python leg runs over C++ heads.
pub(crate) fn write_cpp_floor_base(
    services: &Services,
    repo: &crate::release_support::GitRepo,
) -> Result<(), String> {
    crate::python_floor::write_floor_base(services, repo)?;
    repo.write(
        ".swe/policy.toml",
        &crate::python_floor::tracked(services, "fixtures/cpp-floor/base/.swe/policy.toml")?,
    )?;
    write_cpp_files(services, repo)
}

/// Build the joint fixture base in `repo`: the
/// Python/Rust/Java joint background (both fixture workflows,
/// the import-graph modules, the green Python and Rust stage
/// backgrounds, the Java project and sources), then the
/// four-language `.swe/policy.toml` declaring the Python,
/// Rust, Java, and C++ floors under one base policy, the C++
/// pin lock, the C++ fixture workflow on its own path, the
/// CMake recipe, and the tracked C++ sources beside the
/// other trees.
pub(crate) fn write_cpp_joint_floor_base(
    services: &Services,
    repo: &crate::release_support::GitRepo,
) -> Result<(), String> {
    crate::java_floor::write_joint_floor_base(services, repo)?;
    repo.write(
        ".swe/policy.toml",
        &crate::python_floor::tracked(services, "fixtures/cpp-floor/joint/base/.swe/policy.toml")?,
    )?;
    write_cpp_files(services, repo)
}

fn write_cpp_files(
    services: &Services,
    repo: &crate::release_support::GitRepo,
) -> Result<(), String> {
    repo.write(
        "tools/cpp-floor.lock",
        &crate::python_floor::tracked(services, "tools/cpp-floor.lock")?,
    )?;
    repo.write(
        ".github/workflows/fixture-cpp-stage.yml",
        &crate::python_floor::tracked(
            services,
            "fixtures/cpp-floor/base/.github/workflows/fixture-cpp-stage.yml",
        )?,
    )?;
    for rel in BASE_FILES {
        repo.write(
            rel,
            &crate::python_floor::tracked(services, &format!("fixtures/cpp-floor/base/{rel}"))?,
        )?;
    }
    Ok(())
}

/// Assert one C++ coverage row is covered: exact rule and
/// language, no gaps, and the requested tokens and covered
/// targets the caller names present (the graph row requests
/// `unit:`/`config:` tokens and covers translation-unit
/// paths, the collection row requests and covers the same
/// scope tokens, and the suppression row requests and covers
/// the changed C++ files).
pub(crate) fn assert_cpp_row_covered(
    suite: &mut Suite,
    report: &Value,
    rule: &str,
    requested_contains: &[&str],
    covered_contains: &[&str],
) {
    let row = crate::python_floor::coverage_row(report, rule, "cpp");
    let strings = |row: &Value, key: &str| -> Vec<String> {
        row.get(key)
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
    let ok = row.is_some_and(|row| {
        let requested = strings(row, "requested");
        let covered = strings(row, "covered");
        row.get("status").and_then(Value::as_str) == Some("covered")
            && row
                .get("gaps")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            && requested_contains
                .iter()
                .all(|token| requested.iter().any(|seen| seen == token))
            && covered_contains
                .iter()
                .all(|target| covered.iter().any(|seen| seen == target))
    });
    suite.check(
        &format!("cpp-doctor-{rule}-row-covered"),
        ok,
        &format!(
            "expected covered cpp {rule} row with requested containing \
             {requested_contains:?} and covered containing {covered_contains:?}; \
             rows: {}",
            report.get("rows").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert a completed run carries the expected observed
/// version token.
pub(crate) fn assert_run_version(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    tool: &str,
    version: &str,
) {
    let run = crate::release_support::run_by_tool(report, tool);
    suite.check(
        &format!("{name}-{tool}-version"),
        run.is_some_and(|run| run.get("version").and_then(Value::as_str) == Some(version)),
        &format!(
            "expected {tool} run version {version:?}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert one run's named string-array field (requested or
/// targets) contains `needle`.
pub(crate) fn assert_run_contains(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    tool: &str,
    field: &str,
    needle: &str,
) {
    let run = crate::release_support::run_by_tool(report, tool);
    let ok = run.is_some_and(|run| {
        run.get(field)
            .and_then(Value::as_array)
            .is_some_and(|values| values.iter().any(|value| value.as_str() == Some(needle)))
    });
    suite.check(
        &format!("{name}-{tool}-{field}-contains"),
        ok,
        &format!(
            "expected {tool} run {field} containing {needle:?}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert some finding of `rule` sits at `path` with error
/// severity.
pub(crate) fn assert_finding_at(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    path: &str,
) {
    let findings = crate::release_support::findings_by_rule(report, rule);
    suite.check(
        &format!("{name}-{rule}-at-path"),
        findings.iter().any(|finding| {
            finding.get("path").and_then(Value::as_str) == Some(path)
                && finding.get("severity").and_then(Value::as_str) == Some("error")
        }),
        &format!(
            "expected {rule} error at {path}; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert some error finding sits at `path` (the native
/// compiler leg names its finding for the diagnostic code it
/// measured, or for the tool itself).
pub(crate) fn assert_error_finding_at(suite: &mut Suite, name: &str, report: &Value, path: &str) {
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    suite.check(
        &format!("{name}-error-finding"),
        findings.iter().any(|finding| {
            finding.get("path").and_then(Value::as_str) == Some(path)
                && finding.get("severity").and_then(Value::as_str) == Some("error")
        }),
        &format!("expected an error finding at {path}; findings: {findings:?}"),
    );
}

/// Assert one C++ coverage row is a gap naming `needle`.
pub(crate) fn assert_cpp_row_gap(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    needle: &str,
) {
    let row = crate::python_floor::coverage_row(report, rule, "cpp");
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
    let cpp_rows: Vec<Value> = report
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter(|row| row.get("language").and_then(Value::as_str) == Some("cpp"))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    suite.check(
        &format!("{name}-{rule}-gap"),
        ok,
        &format!("expected gap cpp {rule} row containing {needle:?}; cpp rows: {cpp_rows:?}"),
    );
}

/// Assert a doctor report over a clean C++ pair carries the
/// three C++ axes covered: graph and stage rows request the
/// core unit scope, the graph row covers the measured
/// translation unit at `answer_cpp`, and the suppression row
/// covers exactly that changed C++ file.
pub(crate) fn assert_doctor_cpp_clean(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    answer_cpp: &str,
) {
    suite.check(
        &format!("{name}-exit-code"),
        report.get("exit_code").and_then(Value::as_i64) == Some(0),
        &format!(
            "expected coverage exit_code 0; got {}",
            report.get("exit_code").cloned().unwrap_or(Value::Null)
        ),
    );
    assert_cpp_row_covered(suite, report, "DEP-001", &["unit:core"], &[answer_cpp]);
    assert_cpp_row_covered(suite, report, "TST-006", &["unit:core"], &["unit:core"]);
    assert_cpp_row_covered(suite, report, "SUP-001", &[answer_cpp], &[answer_cpp]);
    let row = crate::python_floor::coverage_row(report, "SUP-001", "cpp");
    let covered: Vec<String> = row
        .and_then(|row| row.get("covered"))
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    suite.check(
        &format!("{name}-suppression-covered-exact"),
        covered == [answer_cpp],
        &format!("expected SUP-001 covered exactly [{answer_cpp:?}]; got {covered:?}"),
    );
}

/// The probed pinned Clang version token, for exact run
/// version assertions.
pub(crate) fn cpp_clang_version(services: &Services) -> Result<String, String> {
    Ok(checked_cpp_toolchain(&services.root)?
        .clang_version()
        .to_string())
}

/// The probed pinned CTest version token, for exact run
/// version assertions.
pub(crate) fn cpp_ctest_version(services: &Services) -> Result<String, String> {
    Ok(checked_cpp_toolchain(&services.root)?
        .ctest_version()
        .to_string())
}
