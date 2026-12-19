//! Approved-scope wiring: create manifests in a worktree and judge
//! changed paths against a manifest read from an explicitly approved
//! commit. The candidate's own copy of a manifest is never consulted;
//! the scope reference is resolved and read at its own commit, and the
//! diff is tree-to-tree between resolved commits, so worktree state
//! cannot affect the outcome.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_context::git::{repo_root, resolve_commit};
use swe_context::scope_diff::{ScopeDiffError, collect as scope_collect};
use swe_model::counters::RuleCounters;
use swe_model::{Finding, Run, RunStatus};
use swe_policy::scope::{
    FindingKind, IncompleteReason, ScopeCheck, ScopeFinding, ScopeManifest, ScopeVerdict, evaluate,
    plan_section_hash, validate_posix_path, write_manifest_new,
};
use swe_registry::VERIFIER_SCOPE;

use crate::BindingInfo;
use crate::counter_row;
use crate::seam_check::{
    SEAM_COUNTER_VERSION, SEAM_RULE_ID, SEAM_WIDENED_COUNTER_ID, SeamOutcome, evaluate_seam_leg,
};

/// A requested scope evaluation: the task whose manifest is read at
/// `scope_ref`, an explicitly approved commit supplied by the caller.
#[derive(Debug, Clone, Copy)]
pub struct ScopeRequest<'a> {
    pub task: &'a str,
    pub scope_ref: &'a str,
}

/// Result of evaluating scope against an approved manifest.
/// `incomplete_code` is the stable machine-readable reason
/// (`no-scope`, `bad-base`, `stale`, `invalid-manifest`,
/// `invalid-input`, `no-seam`, `invalid-seam`, `seam-same-ref`,
/// ...) when the evaluation did not complete. When the approved
/// manifest declares a `uc`, `seam_uc` names it and `seam_findings`
/// holds the trusted-seam leg over the same changed paths; both
/// stay empty when no `uc` applies. `seam_widened` is true only
/// for an approved seam widening granted by a reasoned extension.
/// An incomplete scope evaluation dominates the seam leg: callers
/// surface no seam findings while `incomplete_code` is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeRunOutcome {
    pub task: String,
    pub verdict: ScopeVerdict,
    pub findings: Vec<ScopeFinding>,
    pub warnings: Vec<String>,
    pub incomplete_code: Option<String>,
    pub detail: String,
    pub base_oid: Option<String>,
    pub head_oid: Option<String>,
    pub changed_paths: Vec<String>,
    pub seam_uc: Option<String>,
    pub seam_findings: Vec<swe_check::seam::SeamFinding>,
    pub seam_widened: bool,
}

impl ScopeRunOutcome {
    fn incomplete(
        task: &str,
        code: &str,
        detail: String,
        base_oid: Option<String>,
        head_oid: Option<String>,
    ) -> Self {
        Self {
            task: task.to_string(),
            verdict: ScopeVerdict::Incomplete,
            findings: Vec::new(),
            warnings: Vec::new(),
            incomplete_code: Some(code.to_string()),
            detail,
            base_oid,
            head_oid,
            changed_paths: Vec::new(),
            seam_uc: None,
            seam_findings: Vec::new(),
            seam_widened: false,
        }
    }
}

/// Parameters for creating a new scope manifest in a worktree.
#[derive(Debug, Clone)]
pub struct ScopeInitRequest {
    pub task: String,
    /// Base rev; resolved to a full commit OID and stored.
    pub base: String,
    /// Repository-relative plan path; the hashed section is read at base.
    pub plan: String,
    /// Unique plan heading text.
    pub section: String,
    pub allow: Vec<String>,
    pub forbid: Vec<String>,
    pub criteria: Vec<String>,
    pub uc: Option<String>,
}

/// A created manifest: where it was written and non-blocking warning
/// codes (for example `scope-after-fact` when HEAD had already
/// advanced past the base at creation time).
#[derive(Debug, Clone)]
pub struct ScopeInitOutcome {
    pub path: PathBuf,
    pub manifest_path: String,
    pub warnings: Vec<String>,
}

/// Create `.swe/scope/<task>.toml` in the repository containing `cwd`.
/// Never overwrites an existing manifest. Every allow/forbid glob
/// must match at least one path existing at the resolved base, or
/// have a non-empty literal prefix (the segments before its first
/// wildcard segment) that an existing base path equals or lies under;
/// the literal manifest path is added to `allow` as the single
/// bootstrap exception.
pub fn init_manifest(cwd: &Path, request: &ScopeInitRequest) -> Result<ScopeInitOutcome, String> {
    let root = repo_root(cwd).map_err(|e| e.to_string())?;
    let base_oid =
        resolve_commit(&root, &request.base).map_err(|e| format!("cannot resolve base: {e}"))?;
    let head_oid = resolve_commit(&root, "HEAD").ok();
    let plan_text = show_text(&root, &base_oid, &request.plan)
        .ok_or_else(|| format!("cannot read plan {:?} at base {}", request.plan, base_oid))?;
    let plan_hash = plan_section_hash(&plan_text, &request.section).map_err(|e| e.to_string())?;

    let bootstrap = format!(".swe/scope/{}.toml", request.task);
    let mut allow = request.allow.clone();
    if !allow.iter().any(|g| g == &bootstrap) {
        allow.push(bootstrap.clone());
    }
    let manifest = ScopeManifest {
        task: request.task.clone(),
        base: base_oid.clone(),
        created_at: rfc3339_now_utc(),
        plan: request.plan.clone(),
        section: request.section.clone(),
        plan_hash,
        allow,
        forbid: request.forbid.clone(),
        criteria: request.criteria.clone(),
        uc: request.uc.clone(),
        extensions: Vec::new(),
    };
    let existing = tree_paths(&root, &base_oid)?;
    let existing_refs: Vec<&str> = existing.iter().map(String::as_str).collect();
    manifest
        .validate(&existing_refs)
        .map_err(|e| e.to_string())?;
    let path = write_manifest_new(&root, &manifest).map_err(|e| e.to_string())?;

    let mut warnings = Vec::new();
    if let Some(head) = &head_oid
        && head != &base_oid
    {
        warnings.push("scope-after-fact".to_string());
    }
    Ok(ScopeInitOutcome {
        path,
        manifest_path: manifest.manifest_path(),
        warnings,
    })
}

/// Evaluate the approved scope for `request.task` at `head_rev`
/// (default `HEAD` when the caller passes it). `candidate_base` is the
/// resolved-base candidate for `check --changed` flows; `None` means
/// the manifest's own base. A candidate that does not resolve, is not
/// a merge-base with the head, or differs from the manifest base is
/// `bad-base`; the base is never silently replaced.
pub fn evaluate_scope(
    cwd: &Path,
    request: &ScopeRequest<'_>,
    head_rev: &str,
    candidate_base: Option<&str>,
) -> ScopeRunOutcome {
    let task = request.task;
    let root = match repo_root(cwd) {
        Ok(root) => root,
        Err(e) => {
            return ScopeRunOutcome::incomplete(
                task,
                "invalid-input",
                format!("cannot resolve repository root: {e}"),
                None,
                None,
            );
        }
    };
    let head_oid = match resolve_commit(&root, head_rev) {
        Ok(oid) => oid,
        Err(e) => {
            return ScopeRunOutcome::incomplete(
                task,
                "unresolvable-head",
                format!("cannot resolve head {head_rev:?}: {e}"),
                None,
                None,
            );
        }
    };

    let scope_oid = match resolve_commit(&root, request.scope_ref) {
        Ok(oid) => oid,
        Err(e) => {
            return ScopeRunOutcome::incomplete(
                task,
                "no-scope",
                format!(
                    "cannot resolve approved scope ref {:?}: {e}",
                    request.scope_ref
                ),
                None,
                Some(head_oid),
            );
        }
    };
    let manifest_path = format!(".swe/scope/{task}.toml");
    let Some(manifest_bytes) = show_bytes(&root, &scope_oid, &manifest_path) else {
        return ScopeRunOutcome::incomplete(
            task,
            "no-scope",
            format!(
                "no approved scope manifest at {manifest_path} in scope ref {}",
                request.scope_ref
            ),
            None,
            Some(head_oid),
        );
    };
    let manifest_text = match String::from_utf8(manifest_bytes) {
        Ok(text) => text,
        Err(_) => {
            return ScopeRunOutcome::incomplete(
                task,
                "invalid-manifest",
                format!("approved scope manifest {manifest_path} is not UTF-8"),
                None,
                Some(head_oid),
            );
        }
    };
    let manifest = match ScopeManifest::parse(&manifest_text) {
        Ok(manifest) => manifest,
        Err(e) => {
            return ScopeRunOutcome::incomplete(
                task,
                "invalid-manifest",
                format!("approved scope manifest is invalid: {e}"),
                None,
                Some(head_oid),
            );
        }
    };
    let warnings: Vec<String> = manifest
        .warnings()
        .iter()
        .map(|w| w.code().to_string())
        .collect();
    let base_report = Some(manifest.base.clone());

    // Resolve the base candidate. Without `--changed`, the candidate
    // is the manifest base itself, which must exist as a commit.
    let candidate_oid: Option<String> = match candidate_base {
        Some(rev) => resolve_commit(&root, rev).ok(),
        None => resolve_commit(&root, &manifest.base)
            .ok()
            .filter(|oid| oid == &manifest.base),
    };

    let (resolved_for_evaluate, changed_paths): (Option<String>, Vec<String>) = match &candidate_oid
    {
        None => (None, Vec::new()),
        Some(base) => match scope_collect(&root, base, &head_oid) {
            Ok(diff) => (
                Some(diff.base_oid().to_string()),
                diff.paths().map(str::to_string).collect(),
            ),
            Err(ScopeDiffError::NotMergeBase { .. })
            | Err(ScopeDiffError::UnresolvableBase { .. }) => (None, Vec::new()),
            Err(ScopeDiffError::UnresolvableHead { rev, .. }) => {
                return ScopeRunOutcome::incomplete(
                    task,
                    "unresolvable-head",
                    format!("cannot resolve head {rev:?}"),
                    base_report,
                    Some(head_oid),
                );
            }
            Err(other) => {
                return ScopeRunOutcome::incomplete(
                    task,
                    "invalid-input",
                    format!("cannot collect changed paths: {other}"),
                    base_report,
                    Some(head_oid),
                );
            }
        },
    };

    let current_plan = show_text(&root, &head_oid, &manifest.plan);
    // One collected diff feeds both legs: the seam predicate runs
    // over the same changed paths, with the seam read at the
    // approved scope commit only (never at head or the worktree).
    let seam_outcome = evaluate_seam_leg(&root, &scope_oid, &head_oid, &manifest, &changed_paths);
    let seam_checked = matches!(seam_outcome, SeamOutcome::Ran { .. });

    let path_refs: Vec<&str> = changed_paths.iter().map(String::as_str).collect();
    let outcome = evaluate(ScopeCheck {
        manifest: Some(&manifest),
        resolved_base: resolved_for_evaluate.as_deref(),
        current_plan: current_plan.as_deref(),
        changed_paths: &path_refs,
        seam_checked,
    });

    let (incomplete_code, detail) = match outcome.incomplete {
        None => (None, String::new()),
        Some(IncompleteReason::NoSeam) => {
            // An invalid changed path is a scope-side incompleteness
            // and dominates the seam code; otherwise the seam leg's
            // own reason (`no-seam`, `invalid-seam`, ...) stands.
            match changed_paths
                .iter()
                .find_map(|path| validate_posix_path(path).err().map(|e| (path, e)))
            {
                Some((path, err)) => (
                    Some("invalid-input".to_string()),
                    format!("invalid changed path {path:?}: {err}"),
                ),
                None => match &seam_outcome {
                    SeamOutcome::Incomplete { code, detail } => {
                        (Some((*code).to_string()), detail.clone())
                    }
                    _ => (
                        Some("no-seam".to_string()),
                        outcome.detail.clone().unwrap_or_default(),
                    ),
                },
            }
        }
        Some(reason) => (
            Some(reason.code().to_string()),
            outcome.detail.clone().unwrap_or_default(),
        ),
    };
    let (seam_findings, seam_widened) = match &seam_outcome {
        SeamOutcome::Ran { findings, widened } => (findings.clone(), *widened),
        _ => (Vec::new(), false),
    };

    ScopeRunOutcome {
        task: task.to_string(),
        verdict: outcome.verdict,
        findings: outcome.findings,
        warnings,
        incomplete_code,
        detail,
        base_oid: base_report,
        head_oid: Some(head_oid),
        changed_paths,
        seam_uc: manifest.uc.clone(),
        seam_findings,
        seam_widened,
    }
}

/// One scope evaluation mapped into report vocabulary. When the
/// approved manifest declares a `uc`, the trusted seam leg joins
/// the same parts as its own required run and counter; with no
/// `uc` there is no seam leg. An incomplete evaluation (scope or
/// seam) forces verdict 2 and suppresses findings from both legs.
#[derive(Debug, Clone)]
pub(crate) struct ScopeParts {
    pub(crate) findings: Vec<Finding>,
    pub(crate) run: Run,
    pub(crate) seam: Option<SeamParts>,
    pub(crate) reason: Option<String>,
    pub(crate) counter: Option<RuleCounters>,
    pub(crate) warnings: Vec<String>,
}

impl ScopeParts {
    /// Scope run followed by the seam run, when a seam leg applies.
    pub(crate) fn runs(&self) -> Vec<Run> {
        std::iter::once(self.run.clone())
            .chain(self.seam.iter().map(|seam| seam.run.clone()))
            .collect()
    }

    /// Scope counter followed by the seam counter and, for a
    /// granted widening, the `seam-widened` counter row.
    pub(crate) fn counters(&self) -> Vec<RuleCounters> {
        self.counter
            .iter()
            .chain(self.seam.iter().map(|seam| &seam.counter))
            .chain(
                self.seam
                    .iter()
                    .flat_map(|seam| seam.widened_counter.iter()),
            )
            .cloned()
            .collect()
    }
}

/// The seam leg mapped into report vocabulary: its required run
/// and counter, plus its findings (empty while incomplete) and,
/// for a granted widening, the `seam-widened` counter row.
#[derive(Debug, Clone)]
pub(crate) struct SeamParts {
    pub(crate) run: Run,
    pub(crate) counter: RuleCounters,
    pub(crate) widened_counter: Option<RuleCounters>,
}

/// Result of mapping the seam leg for one scope evaluation.
pub(crate) struct SeamLegParts {
    pub(crate) findings: Vec<Finding>,
    pub(crate) parts: Option<SeamParts>,
    /// True only for a granted widening on a complete evaluation.
    pub(crate) widened: bool,
}

/// Map the seam leg of `eval` into report vocabulary. No leg at
/// all when the manifest declares no `uc`; while `incomplete`
/// (scope- or seam-side) the run fails with the dominating
/// `code`/`detail` and no findings surface.
fn seam_leg_parts(
    eval: &ScopeRunOutcome,
    incomplete: bool,
    code: &str,
    detail: &str,
) -> SeamLegParts {
    let Some(uc) = &eval.seam_uc else {
        return SeamLegParts {
            findings: Vec::new(),
            parts: None,
            widened: false,
        };
    };
    let findings = if incomplete {
        Vec::new()
    } else {
        let seam_path = swe_model::seam::Seam::seam_path(uc);
        eval.seam_findings
            .iter()
            .map(|finding| Finding {
                rule_id: finding.rule_id.clone(),
                severity: finding.severity.clone(),
                path: finding.path.clone(),
                line: 1,
                column: 1,
                message: format!("{} (seam {seam_path}, uc {uc})", finding.message),
            })
            .collect()
    };
    let run = Run {
        tool: format!("seam:{uc}"),
        required: true,
        status: if incomplete {
            RunStatus::Failed
        } else {
            RunStatus::Completed
        },
        rules: vec![SEAM_RULE_ID.to_string()],
        targets: eval.changed_paths.clone(),
        requested: Vec::new(),
        unsupported: Vec::new(),
        version: None,
        native_exit: None,
        reason: incomplete.then(|| format!("{code}: {detail}")),
    };
    let mut counter = RuleCounters::new(
        SEAM_RULE_ID.to_string(),
        crate::COUNTER_PROJECT,
        SEAM_COUNTER_VERSION.to_string(),
    );
    counter.applicable = 1;
    counter.executed = if incomplete { 0 } else { 1 };
    counter.fired = if incomplete {
        0
    } else {
        eval.seam_findings.len() as u64
    };
    let widened = !incomplete && eval.seam_widened;
    let widened_counter = widened.then(|| {
        let mut row = RuleCounters::new(
            SEAM_WIDENED_COUNTER_ID.to_string(),
            crate::COUNTER_PROJECT,
            SEAM_COUNTER_VERSION.to_string(),
        );
        row.applicable = 1;
        row.executed = 1;
        row.fired = 1;
        row
    });
    SeamLegParts {
        findings,
        parts: Some(SeamParts {
            run,
            counter,
            widened_counter,
        }),
        widened,
    }
}

/// Map one scope evaluation into report parts. `binding` is the
/// resolved catalog binding for the scope rule; without one the
/// evaluation is incomplete (`unbound`) even when it completed.
pub(crate) fn scope_parts(eval: &ScopeRunOutcome, binding: Option<&BindingInfo>) -> ScopeParts {
    let unbound = binding.is_none();
    let incomplete = unbound || eval.incomplete_code.is_some();
    let code: &str = if unbound {
        "unbound"
    } else {
        eval.incomplete_code.as_deref().unwrap_or_default()
    };
    let detail: String = if unbound {
        format!("no active catalog binding for {VERIFIER_SCOPE} resolves")
    } else {
        eval.detail.clone()
    };
    let fired = if incomplete {
        0
    } else {
        eval.findings.len() as u64
    };
    let mut findings: Vec<Finding> = if incomplete {
        Vec::new()
    } else {
        let info = binding.expect("bound when complete");
        eval.findings
            .iter()
            .map(|finding| Finding {
                rule_id: info.rule_id.clone(),
                severity: info.severity.clone(),
                path: finding.path.clone(),
                line: 1,
                column: 1,
                message: match finding.kind {
                    FindingKind::OutsideScope => format!(
                        "outside-scope: path {:?} is not covered by the approved scope \
                         for task {}; revert it or extend the approved manifest",
                        finding.path, eval.task
                    ),
                    FindingKind::ForbiddenPath => format!(
                        "forbidden-path: path {:?} is forbidden by the approved scope \
                         for task {}",
                        finding.path, eval.task
                    ),
                },
            })
            .collect()
    };
    let seam_leg = seam_leg_parts(eval, incomplete, code, &detail);
    findings.extend(seam_leg.findings);
    let run = Run {
        tool: format!("scope:{}", eval.task),
        required: true,
        status: if incomplete {
            RunStatus::Failed
        } else {
            RunStatus::Completed
        },
        rules: binding
            .map(|info| vec![info.rule_id.clone()])
            .unwrap_or_default(),
        targets: eval.changed_paths.clone(),
        requested: Vec::new(),
        unsupported: Vec::new(),
        version: None,
        native_exit: None,
        reason: incomplete.then(|| format!("{code}: {detail}")),
    };
    let mut warnings = eval.warnings.clone();
    if seam_leg.widened {
        warnings.push("seam-widened".to_string());
    }
    ScopeParts {
        findings,
        run,
        seam: seam_leg.parts,
        reason: incomplete.then(|| format!("scope:{} incomplete ({code}): {detail}", eval.task)),
        counter: binding.map(|info| counter_row(info, 1, if incomplete { 0 } else { 1 }, fired)),
        warnings,
    }
}

fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(root).args(args);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        command.env_remove(name);
    }
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.stdin(Stdio::null());
    let output = command
        .output()
        .map_err(|e| format!("cannot run git {}: {e}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

pub(crate) fn show_bytes(root: &Path, commit: &str, path: &str) -> Option<Vec<u8>> {
    git_bytes(root, &["show", &format!("{commit}:{path}")]).ok()
}

fn show_text(root: &Path, commit: &str, path: &str) -> Option<String> {
    String::from_utf8(show_bytes(root, commit, path)?).ok()
}

fn tree_paths(root: &Path, commit: &str) -> Result<Vec<String>, String> {
    let raw = git_bytes(root, &["ls-tree", "-r", "-z", "--name-only", commit])?;
    let mut paths = Vec::new();
    for chunk in raw.split(|byte| *byte == 0) {
        if chunk.is_empty() {
            continue;
        }
        paths.push(
            String::from_utf8(chunk.to_vec())
                .map_err(|_| "base tree contains a non-UTF-8 path".to_string())?,
        );
    }
    Ok(paths)
}

fn read_head_blob(cwd: &Path, head_oid: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
    let blob = swe_context::git::read_snapshot_blob_at_oid(cwd, head_oid, path)
        .map_err(|err| format!("cannot read {path:?} at head: {err}"))?;
    match blob {
        None => Ok(None),
        Some(blob) if blob.kind == swe_context::git::SnapshotBlobKind::Regular => {
            Ok(Some(blob.content))
        }
        Some(_) => Err(format!("{path:?} is not a regular file at head")),
    }
}

fn write_snapshot_file(snapshot_root: &Path, path: &str, content: &[u8]) -> Result<(), String> {
    let dest = snapshot_root.join(path);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|err| {
            format!(
                "cannot create snapshot directory {}: {err}",
                parent.display()
            )
        })?;
    }
    std::fs::write(&dest, content)
        .map_err(|err| format!("cannot write snapshot file {}: {err}", dest.display()))
}

/// Materialize the declared type root at head into the snapshot,
/// unchanged files included, from the resolved head tree only.
pub(crate) fn materialize_type_root(
    cwd: &Path,
    head_oid: &str,
    snapshot_root: &Path,
    type_root: &str,
) -> Result<(), String> {
    let root = repo_root(cwd).map_err(|err| err.to_string())?;
    let prefix = format!("{type_root}/");
    for path in tree_paths(&root, head_oid)? {
        let under_root = path == type_root || path.starts_with(&prefix);
        if under_root
            && (path.ends_with(".py") || path.ends_with(".pyi"))
            && let Some(content) = read_head_blob(cwd, head_oid, &path)?
        {
            write_snapshot_file(snapshot_root, &path, &content)?;
        }
    }
    let _ = std::fs::create_dir_all(snapshot_root.join(type_root));
    Ok(())
}

/// Materialize declared stage paths at head into the snapshot;
/// a declared path absent there is missing data.
pub(crate) fn materialize_stage_paths(
    cwd: &Path,
    head_oid: &str,
    snapshot_root: &Path,
    paths: &[String],
) -> Result<(), String> {
    for path in paths {
        match read_head_blob(cwd, head_oid, path)? {
            Some(content) => write_snapshot_file(snapshot_root, path, &content)?,
            None => return Err(format!("declared stage path {path:?} is absent at head")),
        }
    }
    Ok(())
}

/// A scratch directory beside the snapshot for host-built tool
/// config or staging owned by one check.
pub(crate) fn snapshot_scratch_dir(snapshot_root: &Path, name: &str) -> PathBuf {
    let dirname = format!(".aw-swe-{name}-{}", std::process::id());
    match snapshot_root.parent() {
        Some(parent) => parent.join(dirname),
        None => snapshot_root.join(dirname),
    }
}

/// Current UTC time as RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`).
fn rfc3339_now_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let secs_of_day = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
    )
}

/// Days since 1970-01-01 to a proleptic Gregorian (year, month, day).
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    // Howard Hinnant's civil-from-days algorithm.
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { y + 1 } else { y }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_now_is_rfc3339_shaped() {
        let text = rfc3339_now_utc();
        assert_eq!(text.len(), 20, "{text}");
        assert!(text.ends_with('Z'), "{text}");
        assert!(
            text.as_bytes()[4] == b'-' && text.as_bytes()[10] == b'T',
            "{text}"
        );
        // Round-trips through the manifest validator's UTC check via a
        // minimal manifest parse is covered by swe-policy tests; here
        // the shape alone is the contract this helper owes its caller.
    }

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(20_000), (2024, 10, 4));
    }
}
