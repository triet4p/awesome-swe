//! Rust floor gate suite.
//!
//! Builds `aw-swe` from this checkout, builds a real Git fixture
//! repository whose base declares both floors in its tracked
//! `.swe/policy.toml` — the Python floor on its workflow and the
//! Rust floor on a different workflow path, so stage findings
//! stay attributable per language — and runs the real binary in
//! protected-inputs mode and in `doctor --coverage` mode over
//! real base/head pairs. The Rust side is one root package whose
//! declared graph root, feature profile, stage job/step, and
//! toolchain pin come from the base; heads change only the
//! predicate under proof, and every case asserts its exit code
//! plus the JSON evidence: exact findings, runs, versions, and
//! coverage rows. A head that declares a floor the base does not
//! gains no Rust legs, and a base that declares neither floor
//! contributes no coverage rows.
//!
//! Exit codes: 0 when every assertion matched, 1 when the binary
//! ran but its exit or payload mismatched, 2 when a case could
//! not be built or run at all (missing Git, pinned Ruff, Pyright,
//! or Python interpreter, an unset or invalid
//! `AW_SWE_TEST_WRONG_RUFF`, an unresolvable pinned Rust
//! toolchain or a missing rustfmt/Clippy component, a failed
//! build or spawn, or a fixture that cannot be committed). A
//! CLI case that exits with its expected code -- including
//! expected negative exits 1 and 2 -- never fails the suite by
//! itself. This suite calls only its own cases through the
//! prepared entry; it does not chain the older gates or invoke
//! nested Cargo beyond the product's own native Rust legs.

use std::fs;
use std::path::Path;

use serde_json::Value;
use swe_adapter::rust_toolchain::{RustToolchain, parse_toolchain_pin};

use crate::docs;
use crate::python_floor::{checked_pyright, checked_python, tracked};
use crate::release_support::{
    GitRepo, Services, Suite, build_aw_swe, checked_tools, run_by_tool, services_for,
    unique_scratch_root,
};

/// Fixture-relative paths the base writer copies into the
/// scratch repository, mirroring the tracked fixture layout at
/// the repository root.
const BASE_FILES: &[&str] = &[
    "Cargo.toml",
    ".github/workflows/fixture-rust-stage.yml",
    "src/lib.rs",
    "src/a.rs",
    "src/b.rs",
    "src/c.rs",
    "tests/fixture_test.rs",
];

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "rust-floor: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("rust-floor: FAILED {failure}");
            }
            eprintln!(
                "rust-floor: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("rust-floor: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let tools = checked_tools(true)?;
    let pyright_exe = checked_pyright()?;
    let python_exe = checked_python()?;
    checked_rust_toolchain(&root)?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("rust-floor")?;
    let _guard = crate::release_support::ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let mut services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    services.pyright_exe = Some(pyright_exe);
    services.python_exe = Some(python_exe);
    run_prepared(&services)
}

/// Run the Rust floor cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact, the
/// probed tools (including the validated Pyright executable,
/// Python interpreter, and wrong-version Ruff counter-proof),
/// and this suite's scratch namespace in `services`. The pinned
/// Rust toolchain named by the checkout's `rust-toolchain.toml`
/// is resolved and probed here as well. Failure classification
/// is unchanged: `Err` is infrastructure, a returned suite with
/// failures is evidence mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    if services.pyright_exe.is_none() || services.python_exe.is_none() {
        return Err(
            "pinned Pyright and the Python interpreter were not validated during preflight"
                .to_string(),
        );
    }
    checked_rust_toolchain(&services.root)?;
    let mut suite = Suite::new("rust-floor");
    crate::rust_floor_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}

/// Resolve the toolchain pinned by this checkout's
/// `rust-toolchain.toml` and require the rustfmt and Clippy
/// components beside it. Any failure is infrastructure: the
/// fixture base carries the same pin, so a suite environment
/// without it could never run a case.
pub(crate) fn checked_rust_toolchain(root: &Path) -> Result<RustToolchain, String> {
    let pin_text = tracked_text_path(root, "rust-toolchain.toml")?;
    let pin = parse_toolchain_pin(&pin_text)
        .map_err(|err| format!("could not parse the pinned Rust toolchain: {err}"))?;
    let toolchain = RustToolchain::resolve(&pin)
        .map_err(|err| format!("pinned Rust toolchain could not be resolved: {err}"))?;
    let missing: Vec<&str> = [
        ("rustfmt", &toolchain.rustfmt),
        ("cargo-fmt", &toolchain.cargo_fmt),
        ("cargo-clippy", &toolchain.cargo_clippy),
        ("clippy-driver", &toolchain.clippy_driver),
    ]
    .iter()
    .filter(|(_, exe)| exe.is_none())
    .map(|(name, _)| *name)
    .collect();
    if !missing.is_empty() {
        return Err(format!(
            "pinned Rust toolchain {} is missing component(s) {}; \
             install the trusted toolchain",
            toolchain.version(),
            missing.join(", ")
        ));
    }
    Ok(toolchain)
}

fn tracked_text_path(root: &Path, rel: &str) -> Result<String, String> {
    let bytes = crate::release_support::read_tracked(root, rel)?;
    String::from_utf8(bytes).map_err(|_| format!("tracked file {rel} is not valid UTF-8"))
}

/// Build the fixture base in `repo`: the Python floor base (the
/// tracked catalog and pins, the Python fixture policy and
/// workflow, the import-graph modules, and the green stage
/// background), then the two-language `.swe/policy.toml`
/// replacing the Python-only one, the Rust fixture workflow on
/// its own workflow path, the checkout's toolchain pin, and the
/// tracked Rust package (manifest, graph modules, and the
/// feature-gated collection tests).
pub(crate) fn write_rust_floor_base(services: &Services, repo: &GitRepo) -> Result<(), String> {
    crate::python_floor::write_floor_base(services, repo)?;
    repo.write(
        ".swe/policy.toml",
        &tracked(services, "fixtures/rust-floor/base/.swe/policy.toml")?,
    )?;
    repo.write(
        "rust-toolchain.toml",
        &tracked(services, "rust-toolchain.toml")?,
    )?;
    for rel in BASE_FILES {
        repo.write(
            rel,
            &tracked(services, &format!("fixtures/rust-floor/base/{rel}"))?,
        )?;
    }
    Ok(())
}

/// Assert one Rust coverage row is covered: exact rule and
/// language, no gaps, and the requested/covered target sets the
/// caller names (the collection row requests stage/job/step and
/// profile tokens and covers test source paths, so its caller
/// passes tokens for `requested` and sources for `covered`).
pub(crate) fn assert_rust_row_covered(
    suite: &mut Suite,
    report: &Value,
    rule: &str,
    requested: &[&str],
    covered: &[&str],
) {
    let row = crate::python_floor::coverage_row(report, rule, "rust");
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
        &format!("doctor-rust-{rule}-covered"),
        ok,
        &format!(
            "expected covered rust {rule} row requested={requested:?} covered={covered:?}; \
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

/// The probed pinned toolchain's version token, for exact run
/// version assertions.
pub(crate) fn rust_version(services: &Services) -> Result<String, String> {
    Ok(checked_rust_toolchain(&services.root)?
        .version()
        .to_string())
}
