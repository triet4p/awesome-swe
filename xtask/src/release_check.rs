//! Aggregate release-check suites.
//!
//! The eight-group aggregate runs the pilot, scope-registry,
//! pilot-policy, protected-inputs, python-floor, edge-policy,
//! change-hygiene, and schema-description case groups in that
//! order. The ten-group aggregate runs those eight groups in the
//! same order, then the rust-floor and seam groups. The
//! thirteen-group aggregate runs those ten groups in the same
//! order, then the plugin-v1, skills-install, and
//! skills-content groups. The fourteen-group aggregate runs
//! those thirteen groups in the same order, then the
//! java-floor group. The fifteen-group aggregate runs those
//! fourteen groups in the same order, then the cpp-floor
//! group. Each group runs exactly once over one
//! shared setup: tools are resolved, probed, and validated once
//! at aggregate preflight (the ten-group aggregate also
//! validates the pinned Rust toolchain there, the
//! thirteen-group aggregate also validates the plugin Python
//! interpreter there, the fourteen-group aggregate also
//! validates the pinned Java toolchain there, and the
//! fifteen-group aggregate also validates the pinned C++
//! toolchain there), `aw-swe` is
//! built once through the shared harness, and each group gets
//! its own scratch namespace under
//! one aggregate scratch root. Groups are called through their
//! prepared entries only; this coordinator never chains a
//! standalone suite, invokes nested Cargo, or runs candidate
//! code.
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

use crate::cpp_floor::checked_cpp_toolchain;
use crate::docs;
use crate::java_floor::checked_java_toolchain;
use crate::python_floor::{checked_gitleaks, checked_pyright, checked_python};
use crate::release_support::{
    ScratchGuard, Suite, build_aw_swe, checked_tools, services_for, unique_scratch_root,
};
use crate::rust_floor::checked_rust_toolchain;
use crate::{
    change_hygiene, cpp_floor, edge_policy, java_floor, pilot, pilot_policy, plugin_v1,
    protected_inputs, python_floor, rust_floor, schema_description, scope_registry, seam,
    skills_content, skills_install,
};

/// Run the eight case groups once; see the module docs for exits.
pub fn run() -> i32 {
    run_aggregate(false, false, false, false)
}

/// Run all ten case groups once; see the module docs for exits.
pub fn run_r3() -> i32 {
    run_aggregate(true, false, false, false)
}

/// Run all thirteen case groups once; see the module docs for exits.
pub fn run_r4() -> i32 {
    run_aggregate(true, true, false, false)
}

/// Run all fourteen case groups once; see the module docs for exits.
pub fn run_r5() -> i32 {
    run_aggregate(true, true, true, false)
}

/// Run all fifteen case groups once; see the module docs for exits.
pub fn run_r6() -> i32 {
    run_aggregate(true, true, true, true)
}

fn run_aggregate(
    include_rust_groups: bool,
    include_plugin_groups: bool,
    include_java_group: bool,
    include_cpp_group: bool,
) -> i32 {
    let aggregate = if include_cpp_group {
        "r6"
    } else if include_java_group {
        "r5"
    } else if include_plugin_groups {
        "r4"
    } else if include_rust_groups {
        "r3"
    } else {
        "r2"
    };
    let root = docs::workspace_root();
    let tools = match checked_tools(true) {
        Ok(tools) => tools,
        Err(err) => {
            eprintln!("{aggregate}: infrastructure failure: {err}");
            return 2;
        }
    };
    let pyright_exe = match checked_pyright() {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("{aggregate}: infrastructure failure: {err}");
            return 2;
        }
    };
    let python_exe = match checked_python() {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("{aggregate}: infrastructure failure: {err}");
            return 2;
        }
    };
    let gitleaks_exe = match checked_gitleaks() {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("{aggregate}: infrastructure failure: {err}");
            return 2;
        }
    };
    if include_rust_groups {
        match checked_rust_toolchain(&root) {
            Ok(_) => {}
            Err(err) => {
                eprintln!("{aggregate}: infrastructure failure: {err}");
                return 2;
            }
        }
    }
    let plugin_python_exe = if include_plugin_groups {
        match plugin_v1::checked_plugin_python() {
            Ok(exe) => Some(exe),
            Err(err) => {
                eprintln!("{aggregate}: infrastructure failure: {err}");
                return 2;
            }
        }
    } else {
        None
    };
    if include_java_group {
        match checked_java_toolchain(&root) {
            Ok(_) => {}
            Err(err) => {
                eprintln!("{aggregate}: infrastructure failure: {err}");
                return 2;
            }
        }
    }
    if include_cpp_group {
        match checked_cpp_toolchain(&root) {
            Ok(_) => {}
            Err(err) => {
                eprintln!("{aggregate}: infrastructure failure: {err}");
                return 2;
            }
        }
    }
    let wrong_ruff = match tools.wrong_ruff_exe.clone() {
        Some(exe) => exe,
        None => {
            eprintln!(
                "{aggregate}: infrastructure failure: wrong-version Ruff was not validated during preflight"
            );
            return 2;
        }
    };
    let aw_exe = match build_aw_swe(&root) {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("{aggregate}: infrastructure failure: {err}");
            return 2;
        }
    };
    let scratch_root = match unique_scratch_root(aggregate) {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("{aggregate}: infrastructure failure: {err}");
            return 2;
        }
    };
    let _guard = ScratchGuard::new(scratch_root.clone());
    if let Err(err) = fs::create_dir_all(&scratch_root) {
        eprintln!("{aggregate}: infrastructure failure: could not create scratch dir: {err}");
        return 2;
    }

    let mut infrastructure: Vec<String> = Vec::new();
    let mut mismatches: Vec<String> = Vec::new();

    // Pilot group: its standalone suite reports infrastructure
    // trouble as exit 1, but in the aggregate a case that could
    // not be built or run is infrastructure (exit 2 below), while
    // a returned failure list is evidence mismatch (exit 1).
    record_pilot(
        aggregate,
        "pilot",
        namespace(&scratch_root, "pilot").and_then(|dir| {
            pilot::run_prepared(&aw_exe, &tools.git_exe, &tools.pinned_ruff_exe, &dir)
        }),
        &mut infrastructure,
        &mut mismatches,
    );

    // Scope-registry group, over the same built artifact and tools.
    record_suite(
        aggregate,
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
        aggregate,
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
        aggregate,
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
        aggregate,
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
        aggregate,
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
        aggregate,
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
        aggregate,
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

    if include_rust_groups {
        // Rust-floor group: same shared floor fields as its
        // standalone caller supplies.
        record_suite(
            aggregate,
            "rust-floor",
            namespace(&scratch_root, "rust-floor").and_then(|dir| {
                let mut services = services_for(
                    root.clone(),
                    aw_exe.clone(),
                    &tools,
                    wrong_ruff.clone(),
                    dir,
                );
                services.pyright_exe = Some(pyright_exe.clone());
                services.python_exe = Some(python_exe.clone());
                rust_floor::run_prepared(&services)
            }),
            &mut infrastructure,
            &mut mismatches,
        );

        // Seam group: same shared floor fields as its standalone
        // caller supplies.
        record_suite(
            aggregate,
            "seam",
            namespace(&scratch_root, "seam").and_then(|dir| {
                let mut services = services_for(
                    root.clone(),
                    aw_exe.clone(),
                    &tools,
                    wrong_ruff.clone(),
                    dir,
                );
                services.pyright_exe = Some(pyright_exe.clone());
                services.python_exe = Some(python_exe.clone());
                seam::run_prepared(&services)
            }),
            &mut infrastructure,
            &mut mismatches,
        );
    }

    if include_plugin_groups {
        // Plugin-v1 group: the shared services carry the plugin
        // interpreter validated during aggregate preflight, as
        // its standalone caller supplies it.
        record_suite(
            aggregate,
            "plugin-v1",
            namespace(&scratch_root, "plugin-v1").and_then(|dir| {
                let mut services = services_for(
                    root.clone(),
                    aw_exe.clone(),
                    &tools,
                    wrong_ruff.clone(),
                    dir,
                );
                services.python_exe = plugin_python_exe.clone();
                plugin_v1::run_prepared(&services)
            }),
            &mut infrastructure,
            &mut mismatches,
        );

        // Skills-install group, over the same built artifact.
        record_suite(
            aggregate,
            "skills-install",
            namespace(&scratch_root, "skills-install")
                .and_then(|dir| skills_install::run_prepared(&aw_exe, &root, &dir)),
            &mut infrastructure,
            &mut mismatches,
        );

        // Skills-content group, over the same built artifact.
        record_suite(
            aggregate,
            "skills-content",
            namespace(&scratch_root, "skills-content")
                .and_then(|dir| skills_content::run_prepared(&aw_exe, &root, &dir)),
            &mut infrastructure,
            &mut mismatches,
        );
    }

    if include_java_group {
        // Java-floor group: the pinned Java toolchain was
        // validated during aggregate preflight, as its
        // standalone caller supplies it.
        record_suite(
            aggregate,
            "java-floor",
            namespace(&scratch_root, "java-floor").and_then(|dir| {
                let services = services_for(
                    root.clone(),
                    aw_exe.clone(),
                    &tools,
                    wrong_ruff.clone(),
                    dir,
                );
                java_floor::run_prepared(&services)
            }),
            &mut infrastructure,
            &mut mismatches,
        );
    }

    if include_cpp_group {
        // Cpp-floor group: the pinned C++ toolchain was
        // validated during aggregate preflight, as its
        // standalone caller supplies it.
        record_suite(
            aggregate,
            "cpp-floor",
            namespace(&scratch_root, "cpp-floor").and_then(|dir| {
                let services = services_for(
                    root.clone(),
                    aw_exe.clone(),
                    &tools,
                    wrong_ruff.clone(),
                    dir,
                );
                cpp_floor::run_prepared(&services)
            }),
            &mut infrastructure,
            &mut mismatches,
        );
    }

    if !infrastructure.is_empty() {
        eprintln!(
            "{aggregate}: infrastructure failure: {} case group(s) could not be built or run",
            infrastructure.len()
        );
        return 2;
    }
    let group_list = if include_cpp_group {
        "pilot, scope-registry, pilot-policy, protected-inputs, python-floor, \
         edge-policy, change-hygiene, schema-description, rust-floor, seam, \
         plugin-v1, skills-install, skills-content, java-floor, and cpp-floor"
    } else if include_java_group {
        "pilot, scope-registry, pilot-policy, protected-inputs, python-floor, \
         edge-policy, change-hygiene, schema-description, rust-floor, seam, \
         plugin-v1, skills-install, skills-content, and java-floor"
    } else if include_plugin_groups {
        "pilot, scope-registry, pilot-policy, protected-inputs, python-floor, \
         edge-policy, change-hygiene, schema-description, rust-floor, seam, \
         plugin-v1, skills-install, and skills-content"
    } else if include_rust_groups {
        "pilot, scope-registry, pilot-policy, protected-inputs, python-floor, \
         edge-policy, change-hygiene, schema-description, rust-floor, and seam"
    } else {
        "pilot, scope-registry, pilot-policy, protected-inputs, python-floor, \
         edge-policy, change-hygiene, and schema-description"
    };
    if !mismatches.is_empty() {
        eprintln!(
            "{aggregate}: {} evidence mismatch(es) across the {group_list} groups",
            mismatches.len()
        );
        return 1;
    }
    println!("{aggregate}: ok ({group_list} executed and matched)");
    0
}

/// Record one prepared suite-group outcome under its label: an
/// empty failure list is a pass, a non-empty list is evidence
/// mismatch, and `Err` is infrastructure. Failures are reported
/// with group attribution and collected for the aggregate
/// verdict; this never stops the remaining groups.
fn record_suite(
    aggregate: &str,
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
            eprintln!("{aggregate}: {label} infrastructure failure: {err}");
            infrastructure.push(format!("{label}: {err}"));
        }
    }
}

/// Record the pilot group, whose prepared entry returns its
/// failure list directly instead of a suite result.
fn record_pilot(
    aggregate: &str,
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
            eprintln!("{aggregate}: {label} infrastructure failure: {err}");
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
