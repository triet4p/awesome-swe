//! Schema-description gate suite.
//!
//! Builds `aw-swe` from this checkout, builds real Git fixture
//! repositories whose base declares the Python floor and opts a
//! JSON Schema artifact in through `[schema_description]`, and
//! runs the real binary in protected-inputs mode and in
//! `doctor --coverage` mode over real base/head pairs sharing one
//! base. Heads are independent commits from that base, assembled
//! from the tracked red/green schema artifacts and a clean Python
//! edit reused from the floor fixtures, changing only the
//! predicate under proof. The harness invokes only the built
//! `aw-swe` artifact by absolute path; it never runs nested Cargo
//! and never executes candidate code. The schema-description
//! check is not a Python floor axis: doctor coverage still
//! proves exactly the three floor axes.
//!
//! Exit codes: 0 when every assertion matched, 1 when the binary
//! ran but its exit or payload mismatched, 2 when a case could
//! not be built or run at all (missing Git, Ruff, Pyright, or
//! Python tooling, an unset or invalid
//! `AW_SWE_TEST_WRONG_RUFF`, a failed build or spawn, or a
//! fixture that cannot be committed). A CLI case that exits with
//! its expected code -- including expected negative exits 1 and
//! 2 -- never fails the suite by itself. This suite calls only
//! its own cases through the prepared entry; it does not chain
//! another suite.

use std::fs;
use std::path::Path;

use crate::docs;
use crate::python_floor::{checked_pyright, checked_python};
use crate::release_support::{
    ScratchGuard, Services, Suite, build_aw_swe, checked_tools, services_for, unique_scratch_root,
};

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "schema-description: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("schema-description: FAILED {failure}");
            }
            eprintln!(
                "schema-description: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("schema-description: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let tools = checked_tools(true)?;
    let pyright_exe = checked_pyright()?;
    let python_exe = checked_python()?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("schema-description")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    run_prepared(&services, &pyright_exe, &python_exe)
}

/// Run the schema-description cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact, the
/// probed Git and Ruff tools, and this suite's scratch namespace
/// in `services`, plus the already-resolved Pyright executable
/// and Python interpreter paths separately. The resolved paths
/// are passed in rather than stored on the shared services, so a
/// later aggregate caller can prepare the shared services once
/// and hand each group its own validated tool paths. Failure
/// classification is unchanged: `Err` is infrastructure, a
/// returned suite with failures is evidence mismatch.
pub(crate) fn run_prepared(
    services: &Services,
    pyright_exe: &Path,
    python_exe: &Path,
) -> Result<Suite, String> {
    if !pyright_exe.is_file() || !python_exe.is_file() {
        return Err(format!(
            "validated Pyright ({}) and Python interpreter ({}) must be \
             existing files; resolve and probe them during preflight first",
            pyright_exe.display(),
            python_exe.display()
        ));
    }
    let mut suite = Suite::new("schema-description");
    crate::schema_description_cases::run_cases(&mut suite, services, pyright_exe, python_exe)?;
    Ok(suite)
}
