//! Aggregate release-check suite.
//!
//! Runs the pilot, scope-registry, and pilot-policy case groups in
//! that order, each exactly once, over one shared setup: tools are
//! resolved and probed once (including the wrong-version Ruff
//! counter-proof the policy cases require), `aw-swe` is built once
//! through the shared harness, and each group gets its own scratch
//! namespace under one aggregate scratch root.
//!
//! Exit codes: 0 only when every group executed and every case
//! matched its expected evidence; 1 when a group ran but evidence
//! mismatched; 2 when usage of the shared setup failed or a case
//! could not be built or run at all. Infrastructure failure
//! outranks evidence mismatch: a missing counter-proof or an
//! unbuildable fixture is never reported as a pass or a skip.

use std::fs;

use crate::release_support::{
    ScratchGuard, build_aw_swe, checked_tools, services_for, unique_scratch_root,
};
use crate::{docs, pilot, pilot_policy, scope_registry};

/// Run all three case groups once; see the module docs for exits.
pub fn run() -> i32 {
    let root = docs::workspace_root();
    let tools = match checked_tools(true) {
        Ok(tools) => tools,
        Err(err) => {
            eprintln!("r1: infrastructure failure: {err}");
            return 2;
        }
    };
    let wrong_ruff = match tools.wrong_ruff_exe.clone() {
        Some(exe) => exe,
        None => {
            eprintln!(
                "r1: infrastructure failure: wrong-version Ruff was not validated during preflight"
            );
            return 2;
        }
    };
    let aw_exe = match build_aw_swe(&root) {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("r1: infrastructure failure: {err}");
            return 2;
        }
    };
    let scratch_root = match unique_scratch_root("r1") {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("r1: infrastructure failure: {err}");
            return 2;
        }
    };
    let _guard = ScratchGuard::new(scratch_root.clone());
    if let Err(err) = fs::create_dir_all(&scratch_root) {
        eprintln!("r1: infrastructure failure: could not create scratch dir: {err}");
        return 2;
    }

    let mut infrastructure: Vec<String> = Vec::new();
    let mut mismatches: Vec<String> = Vec::new();

    // Pilot group: its standalone suite reports infrastructure
    // trouble as exit 1, but in the aggregate a case that could
    // not be built or run is infrastructure (exit 2 below), while
    // a returned failure list is evidence mismatch (exit 1).
    match namespace(&scratch_root, "pilot")
        .and_then(|dir| pilot::run_prepared(&aw_exe, &tools.git_exe, &tools.pinned_ruff_exe, &dir))
    {
        Ok(failures) if failures.is_empty() => {
            println!("pilot: ok (all cases executed and matched)");
        }
        Ok(failures) => {
            for failure in &failures {
                eprintln!("pilot: FAILED {failure}");
                mismatches.push(format!("pilot: {failure}"));
            }
            eprintln!("pilot: {} case(s) failed", failures.len());
        }
        Err(err) => {
            eprintln!("r1: pilot infrastructure failure: {err}");
            infrastructure.push(format!("pilot: {err}"));
        }
    }

    // Scope-registry group, over the same built artifact and tools.
    match namespace(&scratch_root, "scope-registry").and_then(|dir| {
        let services = services_for(
            root.clone(),
            aw_exe.clone(),
            &tools,
            wrong_ruff.clone(),
            dir,
        );
        scope_registry::run_prepared(&services)
    }) {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "scope-registry: ok ({} checks executed and matched)",
                suite.checks()
            );
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("scope-registry: FAILED {failure}");
                mismatches.push(format!("scope-registry: {failure}"));
            }
            eprintln!(
                "scope-registry: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
        }
        Err(err) => {
            eprintln!("r1: scope-registry infrastructure failure: {err}");
            infrastructure.push(format!("scope-registry: {err}"));
        }
    }

    // Pilot-policy group, over the same built artifact and tools.
    match namespace(&scratch_root, "pilot-policy").and_then(|dir| {
        let services = services_for(
            root.clone(),
            aw_exe.clone(),
            &tools,
            wrong_ruff.clone(),
            dir,
        );
        pilot_policy::run_prepared(&services)
    }) {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "pilot-policy: ok ({} checks executed and matched)",
                suite.checks()
            );
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("pilot-policy: FAILED {failure}");
                mismatches.push(format!("pilot-policy: {failure}"));
            }
            eprintln!(
                "pilot-policy: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
        }
        Err(err) => {
            eprintln!("r1: pilot-policy infrastructure failure: {err}");
            infrastructure.push(format!("pilot-policy: {err}"));
        }
    }

    if !infrastructure.is_empty() {
        eprintln!(
            "r1: infrastructure failure: {} case group(s) could not be built or run",
            infrastructure.len()
        );
        return 2;
    }
    if !mismatches.is_empty() {
        eprintln!(
            "r1: {} evidence mismatch(es) across the pilot, scope-registry, and pilot-policy groups",
            mismatches.len()
        );
        return 1;
    }
    println!("r1: ok (pilot, scope-registry, pilot-policy executed and matched)");
    0
}

/// Create and return one suite's scratch namespace under the
/// aggregate scratch root.
fn namespace(base: &std::path::Path, name: &str) -> Result<std::path::PathBuf, String> {
    let dir = base.join(name);
    fs::create_dir_all(&dir).map_err(|err| format!("could not create scratch dir: {err}"))?;
    Ok(dir)
}
