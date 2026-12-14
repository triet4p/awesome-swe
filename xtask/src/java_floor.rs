//! Java floor gate suite.
//!
//! Builds `aw-swe` from this checkout and runs it in
//! protected-inputs mode and in `doctor --coverage` mode over
//! real Git fixture repositories whose base declares the Java
//! floor in its tracked `.swe/policy.toml`: one root Maven
//! project (the `integration` profile, the pinned
//! `tools/java-floor.lock`, and the JDK/Maven executables the
//! checkout lock names), a three-slice package graph
//! (`api` -> `core` -> `util`), and one stage bound to a
//! fixture workflow job/step that is matched as data, never
//! executed. Heads are independent commits over the base that
//! change only the predicate under proof; every case asserts
//! its exit code plus the JSON evidence: exact findings, run
//! statuses, versions, requested/covered scope, and coverage
//! rows. A head that declares a floor the base does not gains
//! no Java legs. Independent native heads over a probe source
//! root outside the Maven compile roots prove the formatter,
//! `javac`, and Error Prone legs by their true child exit, and
//! one joint Python/Rust/Java base proves a single doctor
//! report carrying every language's covered axes.
//!
//! Exit codes: 0 when every assertion matched, 1 when the
//! binary ran but its exit or payload mismatched, 2 when a
//! case could not be built or run at all (missing Git or
//! pinned Ruff, an unset or invalid
//! `AW_SWE_TEST_WRONG_RUFF`, an unresolvable pinned Java
//! toolchain — JDK, Maven, or a pinned plugin artifact
//! missing from the local repository — a failed build or
//! spawn, or a fixture that cannot be committed). The suite
//! preflight probes the pinned toolchain once; a child case
//! that overrides `JAVA_HOME` or `MAVEN_HOME` proves the
//! child's own missing-tool verdict `2` without turning the
//! suite itself into an infrastructure failure. A CLI case
//! that exits with its expected code — including expected
//! negative exits 1 and 2 — never fails the suite by itself.
//! This suite calls only its own cases through the prepared
//! entry; it does not chain the older gates or invoke nested
//! Cargo beyond the product's own native Java legs.

use std::fs;
use std::path::Path;

use serde_json::Value;
use swe_adapter::java_toolchain::{JavaToolchain, parse_java_pin_lock};

use crate::docs;
use crate::java_floor_cases;
use crate::python_floor::tracked;
use crate::release_support::{
    GitRepo, Services, Suite, build_aw_swe, checked_tools, run_by_tool, services_for,
    unique_scratch_root,
};

/// Fixture-relative paths the base writer copies into the
/// scratch repository, mirroring the tracked fixture layout at
/// the repository root.
const BASE_FILES: &[&str] = &[
    "src/main/java/com/example/api/Api.java",
    "src/main/java/com/example/core/Core.java",
    "src/main/java/com/example/util/Util.java",
    "src/test/java/com/example/api/ApiTest.java",
];

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "java-floor: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("java-floor: FAILED {failure}");
            }
            eprintln!(
                "java-floor: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("java-floor: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let tools = checked_tools(true)?;
    checked_java_toolchain(&root)?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("java-floor")?;
    let _guard = crate::release_support::ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    run_prepared(&services)
}

/// Run the Java floor cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact,
/// and the probed tools (including the validated
/// wrong-version Ruff counter-proof) in `services`, plus this
/// suite's scratch namespace. The pinned Java toolchain named
/// by the checkout's `tools/java-floor.lock` is resolved and
/// probed here as well. Failure classification is unchanged:
/// `Err` is infrastructure, a returned suite with failures is
/// evidence mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    checked_java_toolchain(&services.root)?;
    let mut suite = Suite::new("java-floor");
    java_floor_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}

/// Resolve the Java toolchain pinned by this checkout's
/// `tools/java-floor.lock` against the process environment
/// and the default Maven local repository. Any failure is
/// infrastructure: the fixture base carries the same pin, so
/// a suite environment without it could never run a case.
pub(crate) fn checked_java_toolchain(root: &Path) -> Result<JavaToolchain, String> {
    let pin_text = tracked_text_path(root, "tools/java-floor.lock")?;
    let pin = parse_java_pin_lock(&pin_text)
        .map_err(|err| format!("could not parse the pinned Java toolchain lock: {err}"))?;
    JavaToolchain::resolve(&pin)
        .map_err(|err| format!("pinned Java toolchain could not be resolved: {err}"))
}

fn tracked_text_path(root: &Path, rel: &str) -> Result<String, String> {
    let bytes = crate::release_support::read_tracked(root, rel)?;
    String::from_utf8(bytes).map_err(|_| format!("tracked file {rel} is not valid UTF-8"))
}

/// Build the fixture base in `repo`: the shared tracked
/// catalog and pins, then the Java-only `.swe/policy.toml`
/// replacing the Python-floor one, the Java pin lock, the
/// Java fixture workflow on its own workflow path, the root
/// POM, and the tracked Java sources (the api/core/util chain
/// and the measured test). The Python background files the
/// shared base also writes stay undeclared: no Python floor is
/// opted in here, so no Python leg runs over Java heads.
pub(crate) fn write_java_floor_base(services: &Services, repo: &GitRepo) -> Result<(), String> {
    crate::python_floor::write_floor_base(services, repo)?;
    repo.write(
        ".swe/policy.toml",
        &tracked(services, "fixtures/java-floor/base/.swe/policy.toml")?,
    )?;
    repo.write(
        "tools/java-floor.lock",
        &tracked(services, "tools/java-floor.lock")?,
    )?;
    repo.write(
        ".github/workflows/fixture-java-stage.yml",
        &tracked(
            services,
            "fixtures/java-floor/base/.github/workflows/fixture-java-stage.yml",
        )?,
    )?;
    repo.write(
        "pom.xml",
        &tracked(services, "fixtures/java-floor/base/pom.xml")?,
    )?;
    for rel in BASE_FILES {
        repo.write(
            rel,
            &tracked(services, &format!("fixtures/java-floor/base/{rel}"))?,
        )?;
    }
    Ok(())
}

/// Build the joint fixture base in `repo`: the Python+Rust
/// floor background (tracked catalog and pins, both fixture
/// workflows, the import-graph modules, the green Python and
/// Rust stage backgrounds), then the three-language
/// `.swe/policy.toml` declaring the Python, Rust, and Java
/// floors under one base policy, the Java pin lock, the Java
/// fixture workflow on its own path, the root POM, and the
/// tracked Java sources beside the Python and Rust trees.
pub(crate) fn write_joint_floor_base(services: &Services, repo: &GitRepo) -> Result<(), String> {
    crate::rust_floor::write_rust_floor_base(services, repo)?;
    repo.write(
        ".swe/policy.toml",
        &tracked(services, "fixtures/java-floor/joint/base/.swe/policy.toml")?,
    )?;
    repo.write(
        "tools/java-floor.lock",
        &tracked(services, "tools/java-floor.lock")?,
    )?;
    repo.write(
        ".github/workflows/fixture-java-stage.yml",
        &tracked(
            services,
            "fixtures/java-floor/base/.github/workflows/fixture-java-stage.yml",
        )?,
    )?;
    repo.write(
        "pom.xml",
        &tracked(services, "fixtures/java-floor/base/pom.xml")?,
    )?;
    for rel in BASE_FILES {
        repo.write(
            rel,
            &tracked(services, &format!("fixtures/java-floor/base/{rel}"))?,
        )?;
    }
    Ok(())
}

/// Assert one Java coverage row is covered: exact rule and
/// language, no gaps, and the requested/covered target sets
/// the caller names (the graph row requests and covers head
/// edge paths, the collection row requests and covers the
/// `module:`/`profile:` scope tokens, and the suppression row
/// requests and covers the changed Java files).
pub(crate) fn assert_java_row_covered(
    suite: &mut Suite,
    report: &Value,
    rule: &str,
    requested: &[&str],
    covered: &[&str],
) {
    let row = crate::python_floor::coverage_row(report, rule, "java");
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
    let mut expected_requested: Vec<String> = requested.iter().map(|s| s.to_string()).collect();
    expected_requested.sort();
    let mut expected_covered: Vec<String> = covered.iter().map(|s| s.to_string()).collect();
    expected_covered.sort();
    let ok = row.is_some_and(|row| {
        let mut actual_requested = strings(row, "requested");
        actual_requested.sort();
        let mut actual_covered = strings(row, "covered");
        actual_covered.sort();
        row.get("status").and_then(Value::as_str) == Some("covered")
            && row
                .get("gaps")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            && actual_requested == expected_requested
            && actual_covered == expected_covered
    });
    suite.check(
        &format!("doctor-java-{rule}-covered"),
        ok,
        &format!(
            "expected covered java {rule} row requested={requested:?} covered={covered:?}; \
             rows: {}",
            report.get("rows").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert the named tool produced no run at all: an undeclared
/// floor must not be inferred from files in the diff.
pub(crate) fn assert_no_run(suite: &mut Suite, name: &str, report: &Value, tool: &str) {
    suite.check(
        &format!("{name}-no-{tool}-run"),
        run_by_tool(report, tool).is_none(),
        &format!(
            "expected no {tool} run; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// The pinned Surefire version token, for exact collection
/// run version assertions.
pub(crate) fn java_surefire_version(services: &Services) -> Result<String, String> {
    Ok(checked_java_toolchain(&services.root)?
        .surefire_version()
        .to_string())
}

/// The probed pinned JDK version token, for exact run version
/// assertions.
pub(crate) fn java_jdk_version(services: &Services) -> Result<String, String> {
    Ok(checked_java_toolchain(&services.root)?
        .jdk_version()
        .to_string())
}
