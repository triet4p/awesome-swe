//! Declared gate execution for `check --protected-inputs --gates`.
//!
//! The manifest is read at the base commit through the protected
//! snapshot, never from the head tree or the worktree. Each gate
//! runs directly (no shell) in a freshly materialized head
//! snapshot with its working directory at the snapshot root. The
//! gate program is resolved outside that snapshot, output capture
//! is byte-bounded, and a timeout kills the whole process tree at
//! the deadline. Only a scrubbed output digest reaches the report;
//! raw output never does.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use swe_model::GateResult;

use crate::CheckOutcome;
use crate::base_bindings;
use crate::catalog_lock::{LOCK_PATH, parse_lock};
use crate::gate_spawn::run_bounded;
use crate::protected_inputs::ReviewInput;
use crate::protected_inputs::plugin_bundle::create_head_view;
use crate::protected_inputs::plugin_spawn::resolve_bare_interpreter;
use crate::tree_materialize::materialize_tree_at_oid;

/// Repository-relative path of the declared gates manifest.
pub(crate) const GATES_PATH: &str = "gates.toml";

/// Default per-gate timeout when the manifest sets none.
const DEFAULT_TIMEOUT_SECS: u64 = 300;
/// Hard ceiling applied to every manifest timeout.
const MAX_TIMEOUT_SECS: u64 = 600;
/// One validated gate declaration from the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GateDef {
    pub(crate) id: String,
    pub(crate) argv: Vec<String>,
    pub(crate) timeout_secs: u64,
    pub(crate) env: Vec<String>,
    pub(crate) expect_exit: Vec<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GatesToml {
    schema: Option<i64>,
    gates: Option<Vec<GateToml>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GateToml {
    id: String,
    argv: Vec<String>,
    timeout_secs: Option<u64>,
    env: Option<Vec<String>>,
    expect_exit: Option<Vec<i32>>,
}

fn valid_gate_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Parse and validate gates manifest text (schema v1). Timeouts
/// above the hard ceiling are clamped to it, never honored as-is.
pub(crate) fn parse_manifest(text: &str) -> Result<Vec<GateDef>, String> {
    let parsed: GatesToml =
        toml::from_str(text).map_err(|err| format!("invalid gates manifest: {err}"))?;
    if parsed.schema != Some(1) {
        return Err(format!(
            "unsupported gates schema {:?} (expected 1)",
            parsed.schema
        ));
    }
    let Some(gates) = parsed.gates else {
        return Err("gates manifest declares no [[gates]] entries".to_string());
    };
    let mut seen: Vec<String> = Vec::new();
    let mut defs = Vec::with_capacity(gates.len());
    for (index, gate) in gates.into_iter().enumerate() {
        let label = if gate.id.is_empty() {
            format!("gate at index {index}")
        } else {
            format!("gate {:?} at index {index}", gate.id)
        };
        if !valid_gate_id(&gate.id) {
            return Err(format!("{label} has an invalid id"));
        }
        if seen.contains(&gate.id) {
            return Err(format!("duplicate gate id {:?}", gate.id));
        }
        seen.push(gate.id.clone());
        if gate.argv.is_empty() || gate.argv[0].is_empty() {
            return Err(format!("{label} declares an empty argv"));
        }
        let timeout_secs = gate.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
        if timeout_secs == 0 {
            return Err(format!("{label} declares timeout_secs = 0"));
        }
        let env = gate.env.unwrap_or_default();
        for name in &env {
            if !valid_env_name(name) {
                return Err(format!("{label} declares an invalid env name {name:?}"));
            }
        }
        let expect_exit = gate.expect_exit.unwrap_or_else(|| vec![0]);
        if expect_exit.is_empty() || expect_exit.iter().any(|code| !(0..=255).contains(code)) {
            return Err(format!(
                "{label} declares expect_exit outside the valid exit range"
            ));
        }
        defs.push(GateDef {
            id: gate.id,
            argv: gate.argv,
            timeout_secs: timeout_secs.min(MAX_TIMEOUT_SECS),
            env,
            expect_exit,
        });
    }
    Ok(defs)
}

/// Replace absolute snapshot-root paths (in either separator
/// style) with `<root>` and normalize CR line endings, so two
/// runs of one gate digest alike. The input is decoded lossily;
/// the digest covers only this scrubbed form.
pub(crate) fn scrub_output(bytes: &[u8], roots: &[PathBuf]) -> String {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut variants: Vec<String> = Vec::new();
    for root in roots {
        for candidate in [
            root.display().to_string(),
            root.to_string_lossy().into_owned(),
        ] {
            if !candidate.is_empty() && !variants.contains(&candidate) {
                variants.push(candidate);
            }
        }
        if let Ok(canonical) = root.canonicalize() {
            for candidate in [
                canonical.display().to_string(),
                canonical.to_string_lossy().into_owned(),
            ] {
                if !candidate.is_empty() && !variants.contains(&candidate) {
                    variants.push(candidate);
                }
            }
        }
    }
    variants.sort_by_key(|variant| std::cmp::Reverse(variant.len()));
    let mut scrubbed = text;
    for variant in &variants {
        scrubbed = scrubbed.replace(variant.as_str(), "<root>");
        let slashed = variant.replace('\\', "/");
        if slashed != *variant {
            scrubbed = scrubbed.replace(&slashed, "<root>");
        }
    }
    scrubbed.replace("\r\n", "\n").replace('\r', "\n")
}

/// Sha256 hex digest over the scrubbed stdout followed by the
/// scrubbed stderr of one gate execution.
pub(crate) fn output_digest(stdout: &[u8], stderr: &[u8], roots: &[PathBuf]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(scrub_output(stdout, roots).as_bytes());
    hasher.update(scrub_output(stderr, roots).as_bytes());
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn inside_snapshot(path: &Path, snapshot: &Path) -> bool {
    if path == snapshot || path.starts_with(snapshot) {
        return true;
    }
    if let (Ok(canonical_path), Ok(canonical_snapshot)) =
        (path.canonicalize(), snapshot.canonicalize())
    {
        return canonical_path == canonical_snapshot
            || canonical_path.starts_with(&canonical_snapshot);
    }
    false
}

fn filtered_path_var(path_var: &OsStr, snapshot: &Path) -> OsString {
    let kept: Vec<PathBuf> = std::env::split_paths(path_var)
        .filter(|dir| {
            dir.is_absolute() && !dir.as_os_str().is_empty() && !inside_snapshot(dir, snapshot)
        })
        .collect();
    std::env::join_paths(kept).unwrap_or_default()
}

fn is_ruff_argv0(arg0: &str) -> bool {
    let Some(name) = Path::new(arg0).file_name() else {
        return false;
    };
    let lowered = name.to_string_lossy().to_ascii_lowercase();
    lowered.strip_suffix(".exe").unwrap_or(&lowered) == "ruff"
}

/// Resolve a gate program. A bare name resolves on the caller
/// `PATH` through absolute entries outside the snapshot; an
/// absolute path must name a file outside the snapshot; a
/// relative path-like name is refused, so a candidate-planted
/// `./tool` can never run. Errors carry a reason code.
fn resolve_gate_program(
    arg0: &str,
    snapshot: &Path,
    path_var: Option<&OsStr>,
) -> Result<PathBuf, (String, String)> {
    if arg0.contains('/') || arg0.contains('\\') {
        let path = Path::new(arg0);
        if !path.is_absolute() || inside_snapshot(path, snapshot) {
            return Err((
                "invalid_argv0".to_string(),
                format!(
                    "argv[0] {arg0:?} is a snapshot-relative or in-snapshot path; \
                     gate programs resolve outside the snapshot"
                ),
            ));
        }
        if !path.is_file() {
            return Err((
                "missing_binary".to_string(),
                format!("argv[0] {arg0:?} does not name an existing file"),
            ));
        }
        return Ok(path.to_path_buf());
    }
    match resolve_bare_interpreter(arg0, snapshot, path_var) {
        Some(path) if inside_snapshot(&path, snapshot) => Err((
            "invalid_argv0".to_string(),
            format!("argv[0] {arg0:?} resolved inside the snapshot"),
        )),
        Some(path) => Ok(path),
        None => Err((
            "missing_binary".to_string(),
            format!("argv[0] {arg0:?} not found on PATH outside the snapshot"),
        )),
    }
}

struct GateRunContext<'a> {
    cwd: &'a Path,
    base_oid: &'a str,
    head_oid: &'a str,
    path_var: Option<&'a OsStr>,
    caller_env: &'a dyn Fn(&str) -> Option<OsString>,
    ruff_expectation: Option<&'a Result<String, String>>,
}

type GateOutcome = (GateResult, Option<String>);

#[allow(clippy::too_many_arguments)]
fn gate_outcome(
    gate: &GateDef,
    started: Instant,
    status: &str,
    reason_code: &str,
    exit: Option<i32>,
    output_sha256: Option<String>,
    truncated: bool,
    reason: Option<String>,
) -> GateOutcome {
    (
        GateResult {
            id: gate.id.clone(),
            status: status.to_string(),
            exit,
            reason_code: reason_code.to_string(),
            output_sha256,
            output_truncated: truncated,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        },
        reason,
    )
}

fn incomplete(gate: &GateDef, started: Instant, reason_code: &str, detail: String) -> GateOutcome {
    let reason = format!("gate {}: {detail}", gate.id);
    gate_outcome(
        gate,
        started,
        "incomplete",
        reason_code,
        None,
        None,
        false,
        Some(reason),
    )
}

fn gate_envs(gate: &GateDef, snapshot: &Path, ctx: &GateRunContext<'_>) -> Vec<(String, OsString)> {
    let mut envs: Vec<(String, OsString)> = Vec::new();
    if let Some(path_var) = ctx.path_var {
        envs.push(("PATH".to_string(), filtered_path_var(path_var, snapshot)));
    }
    #[cfg(windows)]
    if let Some(pathext) = (ctx.caller_env)("PATHEXT") {
        envs.push(("PATHEXT".to_string(), pathext));
    }
    for name in &gate.env {
        if name == "PATH" || envs.iter().any(|(existing, _)| existing == name) {
            continue;
        }
        if let Some(value) = (ctx.caller_env)(name) {
            envs.push((name.clone(), value));
        }
    }
    envs
}

/// Classify the captured Ruff probe through the adapter's own
/// probe classification; the version parsing lives in exactly
/// one place. The bounded runner supplies the deadline and the
/// process-tree kill, the classifier decides match or mismatch.
fn ruff_pin_failure(
    gate: &GateDef,
    ctx: &GateRunContext<'_>,
    program: &Path,
    snapshot: &Path,
    envs: &[(String, OsString)],
    timeout: Duration,
) -> Option<String> {
    let expectation = ctx.ruff_expectation?;
    let expected = match expectation {
        Ok(version) => version,
        Err(detail) => {
            return Some(format!(
                "Ruff pin cannot be read from {LOCK_PATH} at base {}: {detail}",
                ctx.base_oid
            ));
        }
    };
    let run = run_bounded(program, &["--version".to_string()], snapshot, envs, timeout);
    if run.timed_out {
        return Some(format!(
            "Ruff version probe timed out after {}s (expected {expected} from {LOCK_PATH})",
            gate.timeout_secs
        ));
    }
    if let Some(failure) = &run.spawn_failure {
        return Some(format!(
            "Ruff version probe could not start: {}",
            failure.message
        ));
    }
    match swe_adapter::ruff::classify_probe_output(
        expected,
        run.exit_code,
        &run.stdout,
        &run.stderr,
    ) {
        Ok(_) => None,
        Err(failure) => Some(format!(
            "Ruff pin mismatch: expected {expected} from {LOCK_PATH} at base {}, \
             observed {}: {}",
            ctx.base_oid,
            failure.observed_version.as_deref().unwrap_or("<none>"),
            failure.reason
        )),
    }
}

fn run_one_gate(ctx: &GateRunContext<'_>, gate: &GateDef) -> GateOutcome {
    let started = Instant::now();
    let timeout = Duration::from_secs(gate.timeout_secs);
    let view = match create_head_view() {
        Ok(view) => view,
        Err(err) => {
            return incomplete(
                gate,
                started,
                "snapshot_failed",
                format!("cannot create the head snapshot: {err}"),
            );
        }
    };
    let snapshot = view.0.clone();
    let (arg0, args) = gate.argv.split_first().expect("validated non-empty argv");
    let program = match resolve_gate_program(arg0, &snapshot, ctx.path_var) {
        Ok(program) => program,
        Err((reason_code, detail)) => {
            return incomplete(gate, started, &reason_code, detail);
        }
    };
    let envs = gate_envs(gate, &snapshot, ctx);
    if is_ruff_argv0(arg0)
        && let Some(detail) = ruff_pin_failure(gate, ctx, &program, &snapshot, &envs, timeout)
    {
        return incomplete(gate, started, "pin_mismatch", detail);
    }
    if let Err(err) = materialize_tree_at_oid(ctx.cwd, ctx.head_oid, &snapshot) {
        return incomplete(
            gate,
            started,
            "snapshot_failed",
            format!("cannot materialize the head snapshot: {err}"),
        );
    }
    let run = run_bounded(&program, args, &snapshot, &envs, timeout);
    let roots = vec![snapshot.clone()];
    if let Some(failure) = &run.spawn_failure {
        let code = if failure.not_found {
            "missing_binary"
        } else {
            "spawn_failed"
        };
        return incomplete(
            gate,
            started,
            code,
            format!("gate program could not start: {}", failure.message),
        );
    }
    let digest = output_digest(&run.stdout, &run.stderr, &roots);
    if run.timed_out {
        let detail = format!(
            "gate timed out after {}s; its process tree was killed",
            gate.timeout_secs
        );
        return gate_outcome(
            gate,
            started,
            "incomplete",
            "timeout",
            None,
            Some(digest),
            run.truncated,
            Some(format!("gate {}: {detail}", gate.id)),
        );
    }
    match run.exit_code {
        Some(code) if gate.expect_exit.contains(&code) => gate_outcome(
            gate,
            started,
            "pass",
            "ok",
            Some(code),
            Some(digest),
            run.truncated,
            None,
        ),
        Some(1) => gate_outcome(
            gate,
            started,
            "failed",
            "exit_failed",
            Some(1),
            Some(digest),
            run.truncated,
            None,
        ),
        other => {
            let detail = format!(
                "gate exit {other:?} is not classified (expected one of {:?})",
                gate.expect_exit
            );
            gate_outcome(
                gate,
                started,
                "incomplete",
                "unclassified_exit",
                other,
                Some(digest),
                run.truncated,
                Some(format!("gate {}: {detail}", gate.id)),
            )
        }
    }
}

/// The Ruff version pinned in the lock at the base, when a lock
/// is present there: `None` means no lock (no pin tie-in in this
/// schema version); `Some(Err)` means a present lock could not
/// supply a version, which fails closed naming the lock.
fn lock_ruff_expectation(cwd: &Path, base_oid: &str) -> Option<Result<String, String>> {
    match base_bindings::read_regular_text_optional(cwd, base_oid, LOCK_PATH) {
        Ok(None) => None,
        Ok(Some(text)) => match parse_lock(&text) {
            Ok(parsed) => Some(
                parsed
                    .ruff_version
                    .ok_or_else(|| "missing [tools.ruff] version".to_string()),
            ),
            Err(err) => Some(Err(format!("malformed lock: {err}"))),
        },
        Err(err) => Some(Err(err.to_string())),
    }
}

/// Run every declared gate once, in declaration order, against
/// freshly materialized head snapshots. The manifest is read at
/// the base commit only. Returns the per-gate results and the
/// incompleteness reasons (failed gates contribute no reason:
/// their blocked verdict comes from the gates section itself).
pub(crate) fn run_gates_at(
    cwd: &Path,
    base_oid: &str,
    head_oid: &str,
    path_var: Option<&OsStr>,
    caller_env: &dyn Fn(&str) -> Option<OsString>,
) -> (Vec<GateResult>, Vec<String>) {
    let text = match base_bindings::read_regular_text_optional(cwd, base_oid, GATES_PATH) {
        Ok(Some(text)) => text,
        Ok(None) => {
            return (
                Vec::new(),
                vec![format!(
                    "{GATES_PATH} missing at base {base_oid}: \
                         --gates requires a gates manifest at the base"
                )],
            );
        }
        Err(err) => {
            return (
                Vec::new(),
                vec![format!(
                    "cannot use the gates manifest at base {base_oid}: {err}"
                )],
            );
        }
    };
    let gates = match parse_manifest(&text) {
        Ok(gates) => gates,
        Err(err) => {
            return (
                Vec::new(),
                vec![format!("{GATES_PATH} at base {base_oid}: {err}")],
            );
        }
    };
    let expectation = lock_ruff_expectation(cwd, base_oid);
    let ctx = GateRunContext {
        cwd,
        base_oid,
        head_oid,
        path_var,
        caller_env,
        ruff_expectation: expectation.as_ref(),
    };
    let mut results = Vec::with_capacity(gates.len());
    let mut reasons = Vec::new();
    for gate in &gates {
        let (result, reason) = run_one_gate(&ctx, gate);
        if let Some(reason) = reason {
            reasons.push(reason);
        }
        results.push(result);
    }
    (results, reasons)
}

/// [`crate::protected_inputs::check_protected`] with declared
/// gates. Without `gates` the protected outcome is returned
/// untouched, byte-identical to the un-gated check. With gates,
/// the base manifest runs over materialized head snapshots and
/// the verdict is re-derived over the gates section: a failed
/// gate blocks, an incomplete gate (or an unusable manifest)
/// makes the check incomplete, and findings already measured
/// stay recorded either way.
pub fn check_protected_with_gates(
    cwd: &Path,
    base: &str,
    head: &str,
    scope_request: Option<crate::scope::ScopeRequest<'_>>,
    review: ReviewInput<'_>,
    gates: bool,
) -> CheckOutcome {
    let mut outcome =
        crate::protected_inputs::check_protected(cwd, base, head, scope_request, review);
    if !gates {
        return outcome;
    }
    let (Some(base_oid), Some(head_oid)) = (
        outcome.report.base().map(str::to_string),
        outcome.report.head().map(str::to_string),
    ) else {
        outcome.report = outcome.report.merge_parts(
            Vec::new(),
            Vec::new(),
            &[
                "gates: cannot run declared gates because the base/head pair \
                 did not resolve"
                    .to_string(),
            ],
        );
        outcome.report = outcome.report.with_gates(Vec::new());
        return outcome;
    };
    let (results, reasons) = run_gates_at(
        cwd,
        &base_oid,
        &head_oid,
        std::env::var_os("PATH").as_deref(),
        &|name| std::env::var_os(name),
    );
    if !reasons.is_empty() {
        outcome.report = outcome.report.merge_parts(Vec::new(), Vec::new(), &reasons);
    }
    outcome.report = outcome.report.with_gates(results);
    outcome
}

/// [`check_protected_with_gates`] from the repository containing
/// the current directory.
pub fn check_protected_with_gates_current(
    base: &str,
    head: &str,
    scope_request: Option<crate::scope::ScopeRequest<'_>>,
    review: ReviewInput<'_>,
    gates: bool,
) -> CheckOutcome {
    match std::env::current_dir() {
        Ok(cwd) => check_protected_with_gates(&cwd, base, head, scope_request, review, gates),
        Err(err) => {
            let mut outcome =
                crate::protected_inputs::check_protected_current(base, head, scope_request, review);
            if gates {
                outcome.report = outcome.report.with_gates(Vec::new());
            }
            let _ = err;
            outcome
        }
    }
}

#[cfg(test)]
#[path = "gates_tests.rs"]
mod tests;
