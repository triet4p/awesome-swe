//! C++ floor declaration seam over the protected check.
//!
//! Opt-in, scope/boundary, recipe/pin references, trusted
//! build-config files, and the stage mapping are bound from
//! the base tree only (see `swe_policy::cpp_floor`); a
//! head-side policy, pin, workflow, recipe, or config change
//! can neither enable the floor nor relax a binding made
//! here. This seam owns the declaration authority: a bound
//! declaration is consumed by the `legs` submodule, which
//! runs the required native and rule legs over the head
//! snapshot and merges them into the same report, while a
//! declared-but-unloadable floor is a failed required
//! binding run instead of a silent pass.
//!
//! Every reference the base declaration names is also
//! protected drift: when the head changes a referenced path,
//! the existing protected-inputs disposition judges that
//! change, and the effective inputs stay the base ones.

use std::path::Path;

use swe_adapter::cpp_toolchain::{CppToolchainPin, parse_cpp_pin_lock};
use swe_context::git::Changeset;
use swe_context::scope_diff::ScopeDiff;
use swe_model::Report;
use swe_policy::cpp_floor::{CppFloor, parse_policy};

use crate::BindingInfo;
use crate::base_bindings::{read_regular_text, read_regular_text_optional};
use crate::rust_floor::load_language_binding;

pub(crate) mod legs;

/// Tool name stamped on the required declaration-binding run.
pub(crate) const BINDING_TOOL: &str = "cpp-floor:binding";

/// Catalog bindings for the C++ axes, resolved at the base:
/// one existing rule record per axis (`DEP-001`, `TST-006`,
/// `SUP-001`, `CFG-002`), taking id, severity, and version
/// from the record at the base. No record is altered for
/// this binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CppBindings {
    pub cycle: BindingInfo,
    pub stage: BindingInfo,
    pub suppression: BindingInfo,
    pub pin: BindingInfo,
}

fn load_bindings(dir: &Path, base_oid: &str) -> Result<CppBindings, String> {
    // The `(rule_id, language)` resolver for this floor: each
    // axis takes its existing catalog record at the base. Only
    // id, severity, and version are bound here.
    let one = |path: &str, id: &str| load_language_binding(dir, base_oid, path, id);
    Ok(CppBindings {
        cycle: one("rules/DEP-001.toml", "DEP-001")?,
        stage: one("rules/TST-006.toml", "TST-006")?,
        suppression: one("rules/SUP-001.toml", "SUP-001")?,
        pin: one("rules/CFG-002.toml", "CFG-002")?,
    })
}

/// Declaration, pin, workflow text, and catalog bindings
/// resolved from the base tree. The workflow text is the
/// base text at the declared path, or `None` when that path
/// is absent there; the legs judge the mapping over it.
#[derive(Debug, Clone)]
pub(crate) struct PreparedFloor {
    pub floor: CppFloor,
    pub pin: CppToolchainPin,
    pub workflow: Option<String>,
    pub bindings: CppBindings,
}

/// Outcome of loading the C++ floor declaration at the base.
#[derive(Debug, Clone)]
pub(crate) enum FloorGate {
    /// No `[cpp_floor]` declaration at the base: unchanged check.
    Disabled,
    /// Declaration, pin, workflow, and every named reference
    /// loaded at base.
    Bound(Box<PreparedFloor>),
    /// Declared but unloadable: required incomplete, with reason.
    Failed(String),
}

/// Resolve the floor declaration at `base_oid` from base-tree
/// bytes only. Absence of the declaration is `Disabled`; a
/// present-but-invalid declaration, an unreadable pin, or a
/// named reference missing at the base is `Failed`. Head
/// bytes never contribute to any part of the binding.
pub(crate) fn load_gate(dir: &Path, base_oid: &str) -> FloorGate {
    let failed = |what: &str, err: String| {
        FloorGate::Failed(format!("cannot load the {what} at base {base_oid}: {err}"))
    };
    let policy = match read_regular_text_optional(dir, base_oid, swe_policy::cpp_floor::POLICY_PATH)
    {
        Ok(text) => text,
        Err(err) => return failed("C++ floor declaration", err.to_string()),
    };
    let Some(text) = policy else {
        return FloorGate::Disabled;
    };
    let floor = match parse_policy(&text) {
        Ok(Some(floor)) => floor,
        Ok(None) => return FloorGate::Disabled,
        Err(err) => return failed("C++ floor declaration", err.to_string()),
    };
    let pin_text = match read_regular_text(dir, base_oid, &floor.pin_lock) {
        Ok(text) => text,
        Err(err) => return failed("C++ toolchain pin", err.to_string()),
    };
    let pin = match parse_cpp_pin_lock(&pin_text) {
        Ok(pin) => pin,
        Err(err) => return failed("C++ toolchain pin", err.to_string()),
    };
    let workflow = match read_regular_text_optional(dir, base_oid, &floor.workflow) {
        Ok(workflow) => workflow,
        Err(err) => return failed("declared workflow", err.to_string()),
    };
    // The recipe and the trusted build-config files are
    // authority references: each must be readable at the base
    // for the declaration to bind. Their contents are consumed
    // from the base snapshot by the legs that run them.
    for (what, path) in [
        ("build recipe", &floor.recipe),
        ("style file", &floor.style_file),
        ("tidy config", &floor.tidy_config),
    ] {
        if let Err(err) = read_regular_text(dir, base_oid, path) {
            return failed(&format!("{what} reference {path:?}"), err.to_string());
        }
    }
    match load_bindings(dir, base_oid) {
        Ok(bindings) => FloorGate::Bound(Box::new(PreparedFloor {
            floor,
            pin,
            workflow,
            bindings,
        })),
        Err(err) => failed("C++ floor catalog bindings", err),
    }
}

/// Load the gate at `base_oid` and add every base-declared
/// reference the diff touches to `drift` (see
/// [`augment_drift`]); returns the gate for the later apply.
pub(crate) fn load_gate_and_augment<'a>(
    dir: &Path,
    base_oid: &str,
    changed_paths: impl IntoIterator<Item = &'a str>,
    drift: &mut Vec<String>,
) -> FloorGate {
    let gate = load_gate(dir, base_oid);
    augment_drift(&gate, changed_paths, drift);
    gate
}

/// Add every base-declared reference the diff touches to the
/// protected drift set, so the existing disposition judges
/// recipe, style, tidy-config, pin, and workflow changes
/// exactly like the paths that are always protected. A
/// disabled or failed gate adds nothing: absence names no
/// references, and an invalid declaration binds none.
pub(crate) fn augment_drift<'a>(
    gate: &FloorGate,
    changed_paths: impl IntoIterator<Item = &'a str>,
    drift: &mut Vec<String>,
) {
    let FloorGate::Bound(prepared) = gate else {
        return;
    };
    let references = prepared.floor.reference_paths();
    for path in changed_paths {
        if references.iter().any(|reference| reference == path)
            && !drift.iter().any(|existing| existing == path)
        {
            drift.push(path.to_string());
        }
    }
    drift.sort_unstable();
    drift.dedup();
}

/// Inputs of one C++ floor evaluation, grouped so the caller
/// site stays one binding.
pub(crate) struct CppFloorContext<'a> {
    pub(crate) cwd: &'a Path,
    pub(crate) base_oid: &'a str,
    pub(crate) changeset: &'a Changeset,
    pub(crate) diff: &'a ScopeDiff,
}

/// Group the protected-check inputs for [`apply_cpp_floor`].
pub(crate) fn context<'a>(
    cwd: &'a Path,
    base_oid: &'a str,
    changeset: &'a Changeset,
    diff: &'a ScopeDiff,
) -> CppFloorContext<'a> {
    CppFloorContext {
        cwd,
        base_oid,
        changeset,
        diff,
    }
}

/// Merge the gated C++ floor parts into one protected report.
/// `Disabled` changes nothing; `Failed` adds one failed
/// required binding run with its reason, so a
/// present-but-invalid declaration is incomplete rather than
/// indistinguishable from absence; `Bound` runs the legs.
pub(crate) fn apply_cpp_floor(
    report: Report,
    gate: &FloorGate,
    ctx: &CppFloorContext<'_>,
) -> Report {
    legs::apply_cpp_floor(report, gate, ctx)
}

#[cfg(test)]
mod tests;
