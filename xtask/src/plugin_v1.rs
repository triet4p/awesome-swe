//! Plugin-v1 acceptance gate suite.
//!
//! Builds `aw-swe` from this checkout and judges real Git fixture
//! repositories whose base declares the tracked sample plugin
//! under `.swe/plugins/`: the project convention over unique,
//! duplicate, registry-only, and docs-only heads; the protected
//! base/head authority over plugin trees the head rewrites,
//! deletes, or adds; required plugin failures (invalid output,
//! timeout, undeclared rule, missing runs, wrong protocol,
//! invalid coverage, colliding declarations) beside a measured
//! blocker and a valid sibling; and the author test plus the
//! frozen template replay. Cases run in that order — convention
//! and policy, protected base/head, required protocol failures,
//! then author test and template — each in its own scratch
//! namespace, and a failing case never stops the remaining ones.
//!
//! Exit codes: 0 when every assertion matched, 1 when the binary
//! ran but its exit or payload mismatched (including a plugin
//! test that accepts a case it must reject), 2 when a case could
//! not be built or run at all (missing Git or pinned Ruff, an
//! unset or invalid wrong-version Ruff, a missing or invalid
//! interpreter preflight, a failed build or spawn, or a fixture
//! that cannot be committed). Infrastructure outranks evidence
//! mismatch through the shared coordinator classification: this
//! suite calls only its own cases through the prepared entry and
//! never chains a standalone suite or invokes nested Cargo.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::docs;
use crate::protected_inputs::check_protected_at;
use crate::release_support::{
    CmdOut, GitRepo, ScratchGuard, Services, Suite, base_command, build_aw_swe, checked_tools,
    resolve_tool, run_aw, services_for, unique_scratch_root,
};

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "plugin-v1: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("plugin-v1: FAILED {failure}");
            }
            eprintln!(
                "plugin-v1: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("plugin-v1: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    // The interpreter preflight runs first so a missing or invalid
    // interpreter is reported as exactly this suite's
    // infrastructure failure, never confused with a child outcome.
    let python_exe = checked_plugin_python()?;
    let tools = checked_tools(true)?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("plugin-v1")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let mut services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    services.python_exe = Some(python_exe);
    run_prepared(&services)
}

/// Run the plugin-v1 cases over shared setup: the caller supplies
/// the checkout root, the built `aw-swe` artifact, the probed
/// tools (including the validated interpreter and wrong-version
/// Ruff), and this suite's scratch namespace in `services`.
/// Nothing is built or probed again here. Failure classification
/// is unchanged: `Err` is infrastructure, a returned suite with
/// failures is evidence mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    if services.python_exe.is_none() {
        return Err("the plugin Python interpreter was not validated during preflight".to_string());
    }
    let mut suite = Suite::new("plugin-v1");
    crate::plugin_v1_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}

/// Resolve the interpreter every plugin fixture declares by its
/// bare name: `AW_SWE_PYTHON` when set (an existing absolute
/// path), otherwise `python` on `PATH`. The interpreter must
/// actually start, and its own directory must offer a bare
/// `python` executable, because plugin manifests name the
/// interpreter by that bare name. Any failure is infrastructure.
pub(crate) fn checked_plugin_python() -> Result<PathBuf, String> {
    let exe = match env::var_os("AW_SWE_PYTHON").filter(|value| !value.is_empty()) {
        Some(supplied) => {
            let exe = PathBuf::from(supplied);
            if !exe.is_absolute() || !exe.is_file() {
                return Err(format!(
                    "AW_SWE_PYTHON must name an existing absolute interpreter path: {}",
                    exe.display()
                ));
            }
            exe
        }
        None => resolve_tool("python").ok_or_else(|| {
            "no Python interpreter found: set AW_SWE_PYTHON to a provisioned \
             interpreter or put `python` on PATH; the plugin cases require one"
                .to_string()
        })?,
    };
    let output = base_command(&exe)
        .arg("--version")
        .output()
        .map_err(|err| format!("could not start Python probe at {}: {err}", exe.display()))?;
    if output.status.code() != Some(0) {
        return Err(format!(
            "Python probe at {} exited {:?}; expected a runnable interpreter",
            exe.display(),
            output.status.code()
        ));
    }
    let dir = exe
        .parent()
        .ok_or_else(|| format!("interpreter {} has no parent directory", exe.display()))?;
    let bare = ["python", "python.exe"]
        .iter()
        .any(|name| dir.join(name).is_file());
    if !bare {
        return Err(format!(
            "interpreter directory {} offers no bare `python` executable; \
             plugin manifests declare the interpreter by that name",
            dir.display()
        ));
    }
    Ok(exe)
}

/// The child `PATH` for `aw-swe` invocations: the validated
/// interpreter's directory first, then the inherited `PATH`, so
/// a plugin's bare `python` resolves to the provisioned
/// interpreter the host would find outside any candidate tree.
pub(crate) fn plugin_env(services: &Services) -> Vec<(&'static str, OsString)> {
    let interpreter = services
        .python_exe
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut paths = vec![interpreter];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let joined = env::join_paths(paths).unwrap_or_default();
    vec![("PATH", joined)]
}

/// Run the built binary in protected-inputs mode over one pair
/// with the plugin child environment. A spawn failure is
/// infrastructure; any exit it returns is evidence the calling
/// case asserts.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_at(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    stdin: Option<&[u8]>,
) -> Result<(i32, Option<Value>), String> {
    check_protected_at(
        suite,
        services,
        repo,
        name,
        base,
        head,
        &plugin_env(services),
        stdin,
    )
}

/// Run `aw-swe plugin test <dir>` over the plugin child
/// environment. A spawn failure is infrastructure; any exit it
/// returns is evidence the calling case asserts.
pub(crate) fn run_plugin_test(
    services: &Services,
    cwd: &Path,
    dir: &Path,
) -> Result<CmdOut, String> {
    let dir = dir
        .to_str()
        .ok_or_else(|| format!("plugin test dir is not valid UTF-8: {}", dir.display()))?;
    run_aw(
        services,
        cwd,
        &["plugin", "test", dir],
        &plugin_env(services),
    )
}
