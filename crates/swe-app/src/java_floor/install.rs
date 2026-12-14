//! Reactor install step for multi-module Java stage collection.

use std::path::Path;
use std::time::Duration;

use swe_adapter::java_scope::JavaScopeResolution;
use swe_adapter::java_test::run_reactor_install;
use swe_adapter::java_toolchain::JavaToolchain;
use swe_model::{Run, RunStatus};
use swe_policy::java_floor::JavaFloor;

use super::{leg, reactor_selector};

const INSTALL_TOOL: &str = "maven-install";
const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);

/// Install the affected reactor projects when the declared
/// project has more than one included module; a single-module
/// project needs no sibling resolution step. Returns whether
/// the install failed, after recording its run.
pub(crate) fn install_upstream(
    toolchain: &JavaToolchain,
    model: &Result<swe_adapter::java_scope::JavaProjectModel, String>,
    resolution: &JavaScopeResolution,
    floor: &JavaFloor,
    head_root: &Path,
    runs: &mut Vec<Run>,
    reasons: &mut Vec<String>,
) -> bool {
    let Ok(model) = model else {
        return false;
    };
    let profile_refs: Vec<&str> = floor.profiles.iter().map(String::as_str).collect();
    if model.included_modules(&profile_refs).len() <= 1 {
        return false;
    }
    let selectors: Vec<String> = resolution
        .affected_modules
        .iter()
        .filter_map(|module| reactor_selector(&floor.project, module))
        .collect();
    if selectors.is_empty() {
        return false;
    }
    let install = run_reactor_install(
        toolchain,
        head_root,
        &floor.project,
        &selectors,
        &floor.profiles,
        INSTALL_TIMEOUT,
    );
    let mut mapped = leg(
        INSTALL_TOOL,
        if install.is_completed() {
            RunStatus::Completed
        } else {
            RunStatus::Failed
        },
        Vec::new(),
    );
    mapped.requested = resolution.requested.clone();
    mapped.version = install.version.clone();
    mapped.native_exit = install.native_exit;
    if !install.is_completed() {
        let why = format!(
            "java reactor install incomplete ({}): {}",
            install.status.as_str(),
            install.reason.as_deref().unwrap_or("run did not complete")
        );
        mapped.reason = Some(why.clone());
        runs.push(mapped);
        reasons.push(why);
        return true;
    }
    runs.push(mapped);
    false
}
