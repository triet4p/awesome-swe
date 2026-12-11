//! Declared-edge gate suite.
//!
//! Builds `aw-swe` from this checkout, builds real Git fixture
//! repositories whose base declares an `[edge_policy]` topology
//! (tracked catalog and pins, tracked fixture bytes), and runs
//! the real binary in protected-inputs mode and in
//! `doctor --coverage` mode over real base/head pairs. Heads are
//! assembled from the tracked base/red/green overlays, changing
//! only the predicate under proof, and every case asserts its exit
//! code plus the JSON evidence: exact findings, runs, and
//! coverage rows. The Python graph is proved over the Python
//! floor fixture background; the Cargo graph is proved over a
//! scratch copy of this workspace's own tracked manifests and
//! dogfood policy, never over an illustrative workspace.
//!
//! Exit codes: 0 when every assertion matched, 1 when the binary
//! ran but its exit or payload mismatched, 2 when a case could
//! not be built or run at all (missing Git or Ruff, an unset or
//! invalid `AW_SWE_TEST_WRONG_RUFF`, an unprovisioned pinned
//! Pyright or Python interpreter, a failed build or spawn, or a
//! fixture that cannot be committed). A CLI case that exits with
//! its expected code -- including expected negative exits 1 and 2
//! -- never fails the suite by itself. This suite calls only its
//! own cases through the prepared entry; it does not chain older
//! gates or invoke nested Cargo.

use std::fs;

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
                "edge-policy: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("edge-policy: FAILED {failure}");
            }
            eprintln!(
                "edge-policy: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("edge-policy: infrastructure failure: {err}");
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
    let scratch_root = unique_scratch_root("edge-policy")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let mut services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    services.pyright_exe = Some(pyright_exe);
    services.python_exe = Some(python_exe);
    run_prepared(&services)
}

/// Run the declared-edge cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact, the
/// probed tools (including the validated Pyright executable and
/// Python interpreter), and this suite's scratch namespace in
/// `services`. Failure classification is unchanged: `Err` is
/// infrastructure, a returned suite with failures is evidence
/// mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    if services.pyright_exe.is_none() || services.python_exe.is_none() {
        return Err(
            "pinned Pyright and the Python interpreter were not validated during preflight"
                .to_string(),
        );
    }
    let mut suite = Suite::new("edge-policy");
    crate::edge_policy_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}
