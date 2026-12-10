//! Scope-registry gate suite.
//!
//! Builds `aw-swe` from this checkout, builds small real Git fixture
//! repositories, and runs the real binary over the scope, doctor,
//! pin, grant, transition, and counter cases. Every case asserts its
//! exit code plus the JSON evidence (findings, runs, diagnostics,
//! replays, counters), not just an exit status.
//!
//! Exit codes: 0 when every assertion matched, 1 when an assertion
//! or evidence mismatched (including a drifted generated docs file),
//! 2 when a case could not be built or run at all (missing Git, a
//! missing or wrong pinned Ruff, a missing wrong-version Ruff for
//! the pin case, a failed build, or a fixture that cannot be
//! committed). A CLI case that exits with its expected code --
//! including expected negative exits 1 and 2 -- never fails the
//! suite by itself.
//!
//! The shared build, child-process, scratch-repository, and
//! assertion harness lives in `release_support`; this module owns
//! only the scope-registry suite wiring and its shipped-catalog
//! drift gate.

use std::fs;
use std::path::Path;

use swe_adapter::ruff::RUFF_VERSION;

use crate::docs;
use crate::release_support::{
    Services, Suite, build_aw_swe, probe_version, resolve_tool, unique_scratch_root,
    wrong_version_ruff,
};
use crate::scope_registry_cases;

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "scope-registry: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("scope-registry: FAILED {failure}");
            }
            eprintln!(
                "scope-registry: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("scope-registry: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let git_exe = resolve_tool("git")
        .ok_or_else(|| "git not found on PATH; the gate requires Git".to_string())?;
    let pinned_ruff = resolve_tool("ruff")
        .ok_or("pinned Ruff not found on PATH; install the pinned Ruff and put it first on PATH")?;
    probe_version(&pinned_ruff, &format!("ruff {RUFF_VERSION}"))?;
    let wrong_ruff = wrong_version_ruff(&pinned_ruff)?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("scope-registry")?;
    let _guard = crate::release_support::ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let services = Services {
        root: root.clone(),
        aw_exe,
        git_exe,
        pinned_ruff_exe: pinned_ruff,
        wrong_ruff_exe: wrong_ruff,
        scratch_root: scratch_root.clone(),
    };

    let mut suite = Suite::new("scope-registry");
    check_shipped_catalog(&mut suite, &root, &scratch_root)?;
    scope_registry_cases::scope_cases(&mut suite, &services)?;
    crate::doctor_cases::doctor_cases(&mut suite, &services)?;
    Ok(suite)
}

// ---------------------------------------------------------------------
// Shipped catalog and generated-docs drift gate.

fn check_shipped_catalog(
    suite: &mut Suite,
    root: &Path,
    scratch_root: &Path,
) -> Result<(), String> {
    let embedded_names: Vec<&str> = swe_registry::embedded_catalog()
        .iter()
        .map(|(name, _)| *name)
        .collect();
    suite.check(
        "catalog-shipped-embedded",
        embedded_names.contains(&"SUP-001.toml") && embedded_names.contains(&"SCP-001.toml"),
        &format!("embedded catalog: {embedded_names:?}"),
    );

    let rules_dir = root.join("rules");
    let mut on_disk: Vec<String> = Vec::new();
    match fs::read_dir(&rules_dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                if entry.path().extension().is_some_and(|ext| ext == "toml") {
                    on_disk.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        Err(err) => suite.failures.push(format!(
            "catalog-shipped-on-disk: could not list {}: {err}",
            rules_dir.display()
        )),
    }
    on_disk.sort();
    suite.check(
        "catalog-shipped-on-disk",
        on_disk.iter().any(|name| name == "SUP-001.toml")
            && on_disk.iter().any(|name| name == "SCP-001.toml"),
        &format!("rules on disk: {on_disk:?}"),
    );

    // Generated docs must byte-match a fresh render of the embedded
    // catalog. Missing or drifted docs are an evidence mismatch (1).
    let rendered = docs::render_catalog()?;
    let target = docs::target_path(root);
    match docs::check_path(&target, &rendered) {
        Ok(true) => suite.check("docs-rules-byte-match", true, ""),
        Ok(false) => suite.check(
            "docs-rules-byte-match",
            false,
            &format!(
                "{} differs from a fresh render; regenerate with `cargo xtask docs rules`",
                target.display()
            ),
        ),
        Err(err) => suite.check("docs-rules-byte-match", false, &err),
    }

    // Drift-injected copy: the check must report drift and leave the
    // file byte-for-byte alone (report, never self-heal).
    let drift_path = scratch_root.join("docs-drift.md");
    let mut drifted = rendered.clone();
    if drifted.is_empty() {
        return Err("rendered catalog is empty".to_string());
    }
    drifted[0] = if drifted[0] == b'#' { b'!' } else { b'#' };
    fs::write(&drift_path, &drifted)
        .map_err(|err| format!("could not write drifted docs copy: {err}"))?;
    let before =
        fs::read(&drift_path).map_err(|err| format!("could not read drifted docs copy: {err}"))?;
    match docs::check_path(&drift_path, &rendered) {
        Ok(drift) => {
            suite.check(
                "docs-drift-reported",
                !drift,
                "drifted copy unexpectedly matched the fresh render",
            );
            let after = fs::read(&drift_path)
                .map_err(|err| format!("could not re-read drifted docs copy: {err}"))?;
            suite.check(
                "docs-drift-not-healed",
                after == before,
                "the drift check modified the file it was checking",
            );
        }
        Err(err) => suite.check("docs-drift-reported", false, &err),
    }
    Ok(())
}
