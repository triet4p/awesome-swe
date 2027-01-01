//! `aw-swe plan`: headless shadow-plan formation and opt-in execution.
//!
//! Default plan formation consumes typed authority/selection facts and
//! runs no verifier, tool probe, plugin, or model. `--execute` only requests
//! an execution shadow on a bound base/head pair; the caller grants the
//! tool executable and permissions through a JSON spec outside the
//! candidate head. The flag itself is never a grant, and candidate
//! PATH/cwd are never used.

use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod execute;
mod ledger;
mod snapshot_digest;

use sha2::{Digest as _, Sha256};
use swe_app::preview::authority::{AuthorityMode, AuthorityRequest};
use swe_report::plan::{self, BoundaryName, ExecutionStatus};

const MAX_SPEC_BYTES: u64 = 64 * 1024;

#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    root: PathBuf,
    base: Option<String>,
    head: Option<String>,
    boundary: BoundaryName,
    json: bool,
    execute: bool,
    runner_spec: Option<PathBuf>,
    verification_state: Option<PathBuf>,
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64)
        && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn parse(args: &[OsString]) -> Result<crate::Command, String> {
    if args.len() == 1 && crate::is_help_token(args.first()) {
        return Ok(crate::Command::HelpFor(crate::usage::Section::Plan));
    }
    let mut root: Option<String> = None;
    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut boundary: Option<String> = None;
    let mut json = false;
    let mut execute = false;
    let mut runner_spec: Option<String> = None;
    let mut verification_state: Option<String> = None;

    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err("invalid argument in `plan`".to_string());
        };
        match arg {
            "--root" => {
                crate::take_once(&mut root, "--root")?;
                root = Some(crate::value_at(args, index + 1, "--root")?);
                index += 1;
            }
            "--base" => {
                crate::take_once(&mut base, "--base")?;
                base = Some(crate::value_at(args, index + 1, "--base")?);
                index += 1;
            }
            "--head" => {
                crate::take_once(&mut head, "--head")?;
                head = Some(crate::value_at(args, index + 1, "--head")?);
                index += 1;
            }
            "--boundary" => {
                crate::take_once(&mut boundary, "--boundary")?;
                boundary = Some(crate::value_at(args, index + 1, "--boundary")?);
                index += 1;
            }
            "--json" => {
                if json {
                    return Err("repeated `--json`".to_string());
                }
                json = true;
            }
            "--execute" => {
                if execute {
                    return Err("repeated `--execute`".to_string());
                }
                execute = true;
            }
            "--runner-spec" => {
                crate::take_once(&mut runner_spec, "--runner-spec")?;
                runner_spec = Some(crate::value_at(args, index + 1, "--runner-spec")?);
                index += 1;
            }
            "--verification-state" => {
                crate::take_once(&mut verification_state, "--verification-state")?;
                verification_state =
                    Some(crate::value_at(args, index + 1, "--verification-state")?);
                index += 1;
            }
            _ => return Err(format!("unknown `plan` option: {arg}")),
        }
        index += 1;
    }
    let root = root.ok_or_else(|| "`plan` requires --root <dir>".to_string())?;
    let boundary = BoundaryName::parse(
        &boundary.ok_or_else(|| "`plan` requires --boundary <name>".to_string())?,
    )
    .ok_or_else(|| "invalid `plan` boundary".to_string())?;
    if !execute && runner_spec.is_some() {
        return Err("`--runner-spec` requires --execute".to_string());
    }
    if !execute && verification_state.is_some() {
        return Err("`--verification-state` requires --execute".to_string());
    }
    Ok(crate::Command::Plan(Args {
        root: PathBuf::from(root),
        base,
        head,
        boundary,
        json,
        execute,
        runner_spec: runner_spec.map(PathBuf::from),
        verification_state: verification_state.map(PathBuf::from),
    }))
}

pub(crate) fn run(args: &Args) -> ExitCode {
    let root = match std::fs::canonicalize(&args.root) {
        Ok(path) if path.is_dir() => path,
        _ => {
            eprintln!("error: plan invalid_root");
            return ExitCode::from(2);
        }
    };
    let pair = match (&args.base, &args.head) {
        (Some(base), Some(head)) => Some((base.as_str(), head.as_str())),
        (None, None) => None,
        _ => {
            eprintln!("error: plan invalid_base_head_pair");
            return ExitCode::from(2);
        }
    };
    if let Some((base, head)) = pair
        && (!is_full_oid(base) || !is_full_oid(head))
    {
        eprintln!("error: plan malformed_oid");
        return ExitCode::from(2);
    }
    if args.execute && pair.is_none() {
        eprintln!("error: plan missing_base_head_binding");
        return ExitCode::from(2);
    }
    let verification_state = match args.verification_state.as_deref() {
        Some(dir) => match std::fs::canonicalize(dir) {
            Ok(path) if path.is_dir() => Some(path),
            _ => {
                eprintln!("error: plan invalid_verification_state");
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    let mode = match pair {
        Some((base, head)) => AuthorityMode::BaseHead {
            base,
            head: Some(head),
            sources: Vec::new(),
        },
        None => AuthorityMode::Local {
            directory: Some(root.as_path()),
            sources: Vec::new(),
        },
    };
    let authority = swe_app::preview::authority::resolve(AuthorityRequest {
        root: root.as_path(),
        mode,
        ruff_applicable: pair.is_some(),
        scope_ref: None,
    });
    if pair.is_some() && (authority.base_oid.is_none() || authority.head_oid.is_none()) {
        eprintln!("error: plan unresolved_base_head");
        return ExitCode::from(2);
    }
    let grant_result = if args.execute {
        let (base, head) = pair.expect("checked above");
        Some(load_grant(&root, args, base, head))
    } else {
        None
    };
    let grant_ok = grant_result
        .as_ref()
        .and_then(|result| result.as_ref().ok());
    let plan_grant = grant_ok.map(|grant| ledger::PlanGrant {
        native: grant.spec.permissions.native,
        external: grant.spec.permissions.external,
        toolchain_revision: grant.spec.runner.version.clone(),
    });
    let scopes: Vec<plan::CallerVerifierScope> = grant_ok
        .map(|grant| grant.spec.scopes.clone())
        .unwrap_or_default();
    let batch_paths: Vec<String> = grant_ok
        .and_then(|grant| grant.spec.batch.as_ref())
        .map(|batch| batch.dirty_paths.clone())
        .filter(|paths| !paths.is_empty())
        .unwrap_or_default();
    let external_rules: Vec<String> = grant_ok
        .and_then(|grant| grant.spec.external.as_ref())
        .map(|external| {
            external
                .contracts
                .iter()
                .flat_map(|contract| contract.declared_rules.clone())
                .collect()
        })
        .unwrap_or_default();
    let explanation = swe_app::preview::selection::explain(&root, &authority, false).view();
    let (mut report, core) = ledger::derive_core(ledger::PlanInputs {
        root: &root,
        boundary: args.boundary,
        authority: &authority,
        explanation: &explanation,
        bound_pair: pair.is_some(),
        grant: plan_grant.as_ref(),
        scopes: &scopes,
        batch_paths: (!batch_paths.is_empty()).then_some(batch_paths.as_slice()),
        external_rules: &external_rules,
    });

    let state_view = verification_state
        .as_ref()
        .map(|root| plan::VerificationStateView {
            enabled: true,
            state_root: root.to_string_lossy().to_string(),
            identity_version: swe_app::planning::run_identity::RUN_IDENTITY_VERSION,
            record_schema_version: swe_app::planning::run_store::RUN_STORE_SCHEMA_VERSION,
        });
    let mut exit_code = ExitCode::from(0);
    if let Some(grant_result) = grant_result {
        let (base, head) = pair.expect("checked above");
        let outcome = match grant_result {
            Ok(grant) => execute::execute(execute::ExecuteInputs {
                boundary: args.boundary,
                base,
                head,
                grant: &grant,
                report: &report,
                core,
                verification_state: verification_state.as_deref(),
            }),
            Err(reason) => {
                eprintln!("error: plan {reason}");
                let cold = plan::ActualView {
                    schema: plan::ACTUAL_SCHEMA.to_string(),
                    grant_id: "0".repeat(64),
                    status: ExecutionStatus::Incomplete,
                    boundary: args.boundary,
                    base_oid: Some(base.to_string()),
                    head_oid: Some(head.to_string()),
                    authority: plan::EXECUTION_AUTHORITY.to_string(),
                    runner: plan::RunnerIdentity {
                        name: "caller_runner".to_string(),
                        version: "filtered".to_string(),
                        digest: None,
                        process_count: 0,
                        materialized_count: 0,
                    },
                    executed: Vec::new(),
                    findings: Vec::new(),
                    required_incomplete: Vec::new(),
                    reasons: vec![reason.to_string(), "required_incomplete".to_string()],
                };
                match state_view.clone() {
                    Some(state) => execute::ExecuteOutcome::Verification(Box::new(
                        plan::miss_gap_report(&report, &cold, state),
                    )),
                    None => execute::ExecuteOutcome::V1(Box::new(cold)),
                }
            }
        };
        match outcome {
            execute::ExecuteOutcome::V1(actual) => {
                exit_code = match actual.status {
                    ExecutionStatus::Pass => ExitCode::from(0),
                    ExecutionStatus::Blocked => ExitCode::from(1),
                    ExecutionStatus::Incomplete => ExitCode::from(2),
                };
                report.actual = Some(*actual);
            }
            execute::ExecuteOutcome::Verification(mut verification) => {
                exit_code = match verification.actual.status {
                    ExecutionStatus::Pass => ExitCode::from(0),
                    ExecutionStatus::Blocked => ExitCode::from(1),
                    ExecutionStatus::Incomplete => ExitCode::from(2),
                };
                if let Some(state) = state_view.clone() {
                    verification.actual.verification_state = state;
                }
                let json = match plan::to_verification_json(&verification) {
                    Ok(json) => json,
                    Err(_) => {
                        eprintln!("error: plan output_format_failure");
                        return ExitCode::from(2);
                    }
                };
                if plan::validate_verification_v1(&json).as_ref() != Ok(&verification) {
                    eprintln!("error: plan invalid_plan_report");
                    return ExitCode::from(2);
                }
                if args.json {
                    println!("{json}");
                } else {
                    print!("{}", plan::to_verification_text(&verification));
                }
                return exit_code;
            }
        }
    }

    let json = match plan::to_report_json(&report) {
        Ok(json) => json,
        Err(_) => {
            eprintln!("error: plan output_format_failure");
            return ExitCode::from(2);
        }
    };
    if plan::validate_v1(&json).as_ref() != Ok(&report) {
        eprintln!("error: plan invalid_plan_report");
        return ExitCode::from(2);
    }
    if args.json {
        println!("{json}");
    } else {
        print!("{}", plan::to_report_text(&report));
    }
    exit_code
}

pub(super) struct Grant {
    pub(super) spec: plan::RunnerSpec,
    pub(super) executable: PathBuf,
    pub(super) tool_root: PathBuf,
    pub(super) external_tool_root: Option<PathBuf>,
    pub(super) cwd: PathBuf,
    pub(super) digest: Option<String>,
    pub(super) grant_id: String,
}

fn load_grant(root: &Path, args: &Args, base: &str, head: &str) -> Result<Grant, &'static str> {
    let spec_arg = args.runner_spec.as_deref().ok_or("missing_runner_spec")?;
    let spec_path = std::fs::canonicalize(spec_arg).map_err(|_| "unreadable_runner_spec")?;
    if !spec_path.is_file() || is_inside(&spec_path, root) {
        return Err("runner_spec_inside_candidate");
    }
    let bytes = std::fs::read(&spec_path).map_err(|_| "unreadable_runner_spec")?;
    if bytes.len() as u64 > MAX_SPEC_BYTES {
        return Err("runner_spec_oversized");
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "malformed_runner_spec")?;
    let spec = plan::validate_runner_spec(text, args.boundary, base, head)?;

    let executable =
        std::fs::canonicalize(&spec.runner.executable).map_err(|_| "unbound_runner_executable")?;
    if !executable.is_file() || is_inside(&executable, root) {
        return Err("runner_executable_inside_candidate");
    }
    let digest = match spec.runner.digest.as_deref() {
        Some(expected) => {
            let actual = file_digest(&executable).map_err(|_| "runner_digest_failure")?;
            if actual != expected {
                return Err("digest_mismatch");
            }
            Some(actual)
        }
        None => None,
    };
    let cwd = match spec.scratch.as_deref() {
        Some(scratch) => {
            let path = std::fs::canonicalize(scratch).map_err(|_| "unbound_runner_scratch")?;
            if !path.is_dir() || is_inside(&path, root) {
                return Err("runner_scratch_inside_candidate");
            }
            path
        }
        None => spec_path
            .parent()
            .map(Path::to_path_buf)
            .ok_or("unbound_runner_scratch")?,
    };
    let tool_root = executable
        .parent()
        .map(Path::to_path_buf)
        .ok_or("unbound_runner_executable")?;
    if is_inside(&tool_root, root) {
        return Err("unbound_runner_executable");
    }
    if let Some(expected) = digest.as_deref()
        && file_digest(&executable).as_deref() != Ok(expected)
    {
        return Err("digest_mismatch");
    }
    let grant_id = ledger::hex(Sha256::digest(
        format!(
            "{}|{base}|{head}|{}|{}|{}|{}",
            spec.boundary.as_str(),
            spec.runner.version,
            digest.as_deref().unwrap_or("none"),
            spec.permissions.native,
            spec.permissions.external
        )
        .as_bytes(),
    ));
    let external_tool_root = validate_external_grant(&spec, root, &cwd)?;

    Ok(Grant {
        spec,
        executable,
        tool_root,
        external_tool_root,
        cwd,
        digest,
        grant_id,
    })
}

/// Verify caller-owned contract bytes and permitted executables live outside
/// the candidate root/scratch and match their declared SHA-256 digests.
fn validate_external_grant(
    spec: &plan::RunnerSpec,
    root: &Path,
    scratch: &Path,
) -> Result<Option<PathBuf>, &'static str> {
    let Some(external) = spec.external.as_ref() else {
        return Ok(None);
    };
    let mut tool_root: Option<PathBuf> = None;
    for contract in &external.contracts {
        let path = std::fs::canonicalize(&contract.contract_path)
            .map_err(|_| "unbound_external_contract")?;
        if is_inside(&path, root) || is_inside(&path, scratch) {
            return Err("unbound_external_contract");
        }
        if file_digest(&path).as_deref() != Ok(contract.digest.as_str()) {
            return Err("digest_mismatch");
        }
    }
    for permitted in &external.permitted {
        let path = std::fs::canonicalize(&permitted.executable)
            .map_err(|_| "unbound_external_executable")?;
        if is_inside(&path, root) || is_inside(&path, scratch) {
            return Err("unbound_external_executable");
        }
        if file_digest(&path).as_deref() != Ok(permitted.executable_digest.as_str()) {
            return Err("digest_mismatch");
        }
        let parent = path.parent().ok_or("unbound_external_executable")?;
        if let Some(previous) = &tool_root
            && previous != parent
        {
            return Err("unbound_external_executable");
        }
        tool_root = Some(parent.to_path_buf());
    }
    Ok(tool_root)
}

fn is_inside(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

pub(super) fn file_digest(path: &Path) -> Result<String, &'static str> {
    let mut file = std::fs::File::open(path).map_err(|_| "runner_digest_failure")?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let read = file.read(&mut buf).map_err(|_| "runner_digest_failure")?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(ledger::hex(hasher.finalize()))
}
