//! Aggregate release-check suite.
//!
//! Runs the pilot, scope-registry, pilot-policy, protected-inputs,
//! python-floor, edge-policy, change-hygiene, and
//! schema-description case groups in that order, each exactly
//! once, over one shared setup: tools are resolved, probed, and
//! validated once at aggregate preflight, `aw-swe` is built once
//! through the shared harness, and each group gets its own scratch
//! namespace under one aggregate scratch root. Groups are called
//! through their prepared entries only; this coordinator never
//! chains a standalone suite, invokes nested Cargo, or runs
//! candidate code.
//!
//! Exit codes: 0 only when every group executed and every case
//! matched its expected evidence; 1 when a group ran but evidence
//! mismatched; 2 when preflight, build, namespace setup, or a
//! case that could not be built or run at all failed. After a
//! successful shared setup, a failing group does not stop the
//! remaining independent groups, and infrastructure failure
//! outranks evidence mismatch: a mixed result is never reported
//! as exit 1, and a missing tool or counter-proof is never
//! reported as a pass or a skip.

use std::fs;

use crate::docs;
use crate::python_floor::{checked_gitleaks, checked_pyright, checked_python};
use crate::release_support::{
    ScratchGuard, Suite, build_aw_swe, checked_tools, services_for, unique_scratch_root,
};
use crate::{
    change_hygiene, edge_policy, pilot, pilot_policy, protected_inputs, python_floor,
    schema_description, scope_registry,
};

/// Run all eight case groups once; see the module docs for exits.
pub fn run() -> i32 {
    let root = docs::workspace_root();
    let tools = match checked_tools(true) {
        Ok(tools) => tools,
        Err(err) => {
            eprintln!("r2: infrastructure failure: {err}");
            return 2;
        }
    };
    let pyright_exe = match checked_pyright() {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("r2: infrastructure failure: {err}");
            return 2;
        }
    };
    let python_exe = match checked_python() {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("r2: infrastructure failure: {err}");
            return 2;
        }
    };
    let gitleaks_exe = match checked_gitleaks() {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("r2: infrastructure failure: {err}");
            return 2;
        }
    };
    let wrong_ruff = match tools.wrong_ruff_exe.clone() {
        Some(exe) => exe,
        None => {
            eprintln!(
                "r2: infrastructure failure: wrong-version Ruff was not validated during preflight"
            );
            return 2;
        }
    };
    let aw_exe = match build_aw_swe(&root) {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("r2: infrastructure failure: {err}");
            return 2;
        }
    };
    let scratch_root = match unique_scratch_root("r2") {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("r2: infrastructure failure: {err}");
            return 2;
        }
    };
    let _guard = ScratchGuard::new(scratch_root.clone());
    if let Err(err) = fs::create_dir_all(&scratch_root) {
        eprintln!("r2: infrastructure failure: could not create scratch dir: {err}");
        return 2;
    }

    let mut infrastructure: Vec<String> = Vec::new();
    let mut mismatches: Vec<String> = Vec::new();

    // Pilot group: its standalone suite reports infrastructure
    // trouble as exit 1, but in the aggregate a case that could
    // not be built or run is infrastructure (exit 2 below), while
    // a returned failure list is evidence mismatch (exit 1).
    record_pilot(
        "pilot",
        namespace(&scratch_root, "pilot").and_then(|dir| {
            pilot::run_prepared(&aw_exe, &tools.git_exe, &tools.pinned_ruff_exe, &dir)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    // Scope-registry group, over the same built artifact and tools.
    record_suite(
        "scope-registry",
        namespace(&scratch_root, "scope-registry").and_then(|dir| {
            let services = services_for(
                root.clone(),
                aw_exe.clone(),
                &tools,
                wrong_ruff.clone(),
                dir,
            );
            scope_registry::run_prepared(&services)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    // Pilot-policy group, over the same built artifact and tools.
    record_suite(
        "pilot-policy",
        namespace(&scratch_root, "pilot-policy").and_then(|dir| {
            let services = services_for(
                root.clone(),
                aw_exe.clone(),
                &tools,
                wrong_ruff.clone(),
                dir,
            );
            pilot_policy::run_prepared(&services)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    // Protected-inputs group, over the same built artifact and tools.
    record_suite(
        "protected-inputs",
        namespace(&scratch_root, "protected-inputs").and_then(|dir| {
            let services = services_for(
                root.clone(),
                aw_exe.clone(),
                &tools,
                wrong_ruff.clone(),
                dir,
            );
            protected_inputs::run_prepared(&services)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    // Python-floor group: the shared services carry the floor
    // tool paths validated during aggregate preflight.
    record_suite(
        "python-floor",
        namespace(&scratch_root, "python-floor").and_then(|dir| {
            let mut services = services_for(
                root.clone(),
                aw_exe.clone(),
                &tools,
                wrong_ruff.clone(),
                dir,
            );
            services.pyright_exe = Some(pyright_exe.clone());
            services.python_exe = Some(python_exe.clone());
            python_floor::run_prepared(&services)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    // Edge-policy group: same shared floor fields as its
    // standalone caller supplies.
    record_suite(
        "edge-policy",
        namespace(&scratch_root, "edge-policy").and_then(|dir| {
            let mut services = services_for(
                root.clone(),
                aw_exe.clone(),
                &tools,
                wrong_ruff.clone(),
                dir,
            );
            services.pyright_exe = Some(pyright_exe.clone());
            services.python_exe = Some(python_exe.clone());
            edge_policy::run_prepared(&services)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    // Change-hygiene group: the validated paths are handed over
    // explicitly, as its standalone caller supplies them.
    record_suite(
        "change-hygiene",
        namespace(&scratch_root, "change-hygiene").and_then(|dir| {
            let services = services_for(
                root.clone(),
                aw_exe.clone(),
                &tools,
                wrong_ruff.clone(),
                dir,
            );
            change_hygiene::run_prepared(&services, &gitleaks_exe, &pyright_exe, &python_exe)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    // Schema-description group: the same explicit validated paths.
    record_suite(
        "schema-description",
        namespace(&scratch_root, "schema-description").and_then(|dir| {
            let services = services_for(
                root.clone(),
                aw_exe.clone(),
                &tools,
                wrong_ruff.clone(),
                dir,
            );
            schema_description::run_prepared(&services, &pyright_exe, &python_exe)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    if !infrastructure.is_empty() {
        eprintln!(
            "r2: infrastructure failure: {} case group(s) could not be built or run",
            infrastructure.len()
        );
        return 2;
    }
    if !mismatches.is_empty() {
        eprintln!(
            "r2: {} evidence mismatch(es) across the pilot, scope-registry, pilot-policy, \
             protected-inputs, python-floor, edge-policy, change-hygiene, and \
             schema-description groups",
            mismatches.len()
        );
        return 1;
    }
    println!(
        "r2: ok (pilot, scope-registry, pilot-policy, protected-inputs, python-floor, \
         edge-policy, change-hygiene, schema-description executed and matched)"
    );
    0
}

/// Record one prepared suite-group outcome under its label: an
/// empty failure list is a pass, a non-empty list is evidence
/// mismatch, and `Err` is infrastructure. Failures are reported
/// with group attribution and collected for the aggregate
/// verdict; this never stops the remaining groups.
fn record_suite(
    label: &str,
    result: Result<Suite, String>,
    infrastructure: &mut Vec<String>,
    mismatches: &mut Vec<String>,
) {
    match result {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "{label}: ok ({} checks executed and matched)",
                suite.checks()
            );
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("{label}: FAILED {failure}");
                mismatches.push(format!("{label}: {failure}"));
            }
            eprintln!(
                "{label}: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
        }
        Err(err) => {
            eprintln!("r2: {label} infrastructure failure: {err}");
            infrastructure.push(format!("{label}: {err}"));
        }
    }
}

/// Record the pilot group, whose prepared entry returns its
/// failure list directly instead of a suite result.
fn record_pilot(
    label: &str,
    result: Result<Vec<String>, String>,
    infrastructure: &mut Vec<String>,
    mismatches: &mut Vec<String>,
) {
    match result {
        Ok(failures) if failures.is_empty() => {
            println!("{label}: ok (all cases executed and matched)");
        }
        Ok(failures) => {
            for failure in &failures {
                eprintln!("{label}: FAILED {failure}");
                mismatches.push(format!("{label}: {failure}"));
            }
            eprintln!("{label}: {} case(s) failed", failures.len());
        }
        Err(err) => {
            eprintln!("r2: {label} infrastructure failure: {err}");
            infrastructure.push(format!("{label}: {err}"));
        }
    }
}

/// Create and return one group's scratch namespace under the
/// aggregate scratch root.
fn namespace(base: &std::path::Path, name: &str) -> Result<std::path::PathBuf, String> {
    let dir = base.join(name);
    fs::create_dir_all(&dir).map_err(|err| format!("could not create scratch dir: {err}"))?;
    Ok(dir)
}
