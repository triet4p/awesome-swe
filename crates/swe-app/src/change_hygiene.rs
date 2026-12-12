//! Change-hygiene parts merged into the protected-inputs verdict.
//!
//! A `[change_hygiene]` subsection in the base `.swe/policy.toml` opts
//! the protected check into the per-commit budget, declared absolute-path
//! forms, the pinned secret scan, and denied tracked destinations.
//! Declaration, bindings, and (for a declared secret scope) the scanner
//! pin are bound from the base tree only. No subsection leaves the plain
//! verdict unchanged and acquires no scanner; an unloadable declared
//! binding is one failed required run. Each applicable leg adds one
//! required run and its findings.

use std::path::Path;

use swe_adapter::gitleaks::{
    self, GitleaksLineRange as SRange, GitleaksRun as GRun, GitleaksRunStatus,
    GitleaksTarget as STarget,
};
use swe_check::absolute_paths::{
    AbsoluteFormInput as FormIn, AbsolutePathBinding as AbsBind, AbsolutePathFileInput as FileIn,
    DeploymentAllowInput as AllowIn, LineRange, check_file,
};
use swe_check::commit_budget::{CommitBudgetBinding, CommitBudgetInput as BudgetIn, check_commits};
use swe_check::file_budget::is_text_blob;
use swe_check::tracked_paths::{TrackedPathBinding as TrackedBind, check_tracked_paths};
use swe_context::change_content::{self, ChangeContentEntry};
use swe_context::commit_stats;
use swe_context::scope_diff::{ScopeDiff, ScopeStatus};
use swe_model::{Finding, Report, Run, RunStatus};
use swe_policy::change_hygiene::ChangeHygiene;
use swe_policy::scope::glob_matches;

use swe_registry::{
    VERIFIER_ABSOLUTE_PATHS, VERIFIER_COMMIT_BUDGET, VERIFIER_SECRET_SCAN, VERIFIER_TRACKED_PATHS,
};

use crate::BindingInfo;
use crate::base_bindings::{
    BaseBindingsError, ExpectedBinding, failure, load_strict_binding, read_regular_text,
    read_regular_text_optional,
};
use crate::scope::snapshot_scratch_dir;

pub(crate) const COMMIT_BUDGET_TOOL: &str = "commit-budget";
pub(crate) const ABSOLUTE_PATHS_TOOL: &str = "absolute-paths";
pub(crate) const SECRET_SCAN_TOOL: &str = "gitleaks";
pub(crate) const TRACKED_PATHS_TOOL: &str = "tracked-paths";
pub(crate) const BINDING_TOOL: &str = "change-hygiene:binding";
const HYGIENE_RULES: [&str; 4] = ["SCP-002", "HYG-001", "HYG-002", "HYG-004"];

#[derive(Debug, Clone)]
pub(crate) struct PreparedHygiene {
    pub policy: ChangeHygiene,
    pub bindings: HygieneBindings,
    pub gitleaks_pin: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum HygieneGate {
    Disabled,
    Bound(Box<PreparedHygiene>),
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HygieneParts {
    pub findings: Vec<Finding>,
    pub runs: Vec<Run>,
    pub reason: Option<String>,
}

macro_rules! finding {
    ($found:expr) => {
        Finding {
            rule_id: $found.rule_id,
            severity: $found.severity,
            path: $found.path,
            line: $found.line,
            column: $found.column,
            message: $found.message,
        }
    };
}

fn failed_parts(tool: &str, rule_id: &str, reason: String) -> HygieneParts {
    HygieneParts {
        findings: Vec::new(),
        runs: vec![Run {
            tool: tool.to_string(),
            required: true,
            status: RunStatus::Failed,
            rules: vec![rule_id.to_string()],
            reason: Some(reason.clone()),
            ..Default::default()
        }],
        reason: Some(reason),
    }
}

fn done(found: Vec<Finding>, tool: &str, rule: &str, checked: Vec<String>) -> HygieneParts {
    HygieneParts {
        findings: found,
        runs: vec![Run {
            tool: tool.to_string(),
            required: true,
            status: RunStatus::Completed,
            rules: vec![rule.to_string()],
            targets: checked.clone(),
            requested: checked,
            ..Default::default()
        }],
        reason: None,
    }
}

const COMMIT_BUDGET: ExpectedBinding = ExpectedBinding {
    path: "rules/SCP-002.toml",
    id: "SCP-002",
    verifier: VERIFIER_COMMIT_BUDGET,
};
const ABSOLUTE_PATHS: ExpectedBinding = ExpectedBinding {
    path: "rules/HYG-001.toml",
    id: "HYG-001",
    verifier: VERIFIER_ABSOLUTE_PATHS,
};
const SECRET_SCAN: ExpectedBinding = ExpectedBinding {
    path: "rules/HYG-002.toml",
    id: "HYG-002",
    verifier: VERIFIER_SECRET_SCAN,
};
const TRACKED_PATHS: ExpectedBinding = ExpectedBinding {
    path: "rules/HYG-004.toml",
    id: "HYG-004",
    verifier: VERIFIER_TRACKED_PATHS,
};

/// The effective change-hygiene bindings loaded from one resolved
/// base commit: one catalog binding per hygiene rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HygieneBindings {
    pub(crate) commit_budget: BindingInfo,
    pub(crate) absolute_paths: BindingInfo,
    pub(crate) secret_scan: BindingInfo,
    pub(crate) tracked_paths: BindingInfo,
}

/// Load the declared change-hygiene subsection from
/// `.swe/policy.toml` at the base. No regular policy blob, or no
/// `[change_hygiene]` subsection in it, leaves hygiene disabled
/// (`Ok(None)`); a declared but malformed subsection is an error
/// the caller records as incomplete. Head and worktree policy
/// bytes never contribute.
pub(crate) fn load_hygiene_declaration(
    dir: &Path,
    base_oid: &str,
) -> Result<Option<swe_policy::change_hygiene::ChangeHygiene>, BaseBindingsError> {
    let Some(text) =
        read_regular_text_optional(dir, base_oid, swe_policy::python_floor::POLICY_PATH)?
    else {
        return Ok(None);
    };
    swe_policy::change_hygiene::parse_policy(&text)
        .map_err(|err| failure(swe_policy::python_floor::POLICY_PATH, err.to_string()))
}

/// Load the Gitleaks pin from `tools/gitleaks.lock` at the base. A
/// missing, non-regular, or malformed lock is an error; no
/// embedded version is consulted as a fallback.
pub(crate) fn load_gitleaks_pin(dir: &Path, base_oid: &str) -> Result<String, BaseBindingsError> {
    let text = read_regular_text(dir, base_oid, swe_policy::change_hygiene::GITLEAKS_PIN_PATH)?;
    swe_adapter::gitleaks::version_from_lock(&text).ok_or_else(|| {
        failure(
            swe_policy::change_hygiene::GITLEAKS_PIN_PATH,
            format!("no quoted Gitleaks version pinned at base {base_oid}"),
        )
    })
}

/// Load all four hygiene catalog bindings at the base. Any missing
/// or invalid record fails the whole load; nothing is taken from
/// the head tree, the worktree, or the embedded catalog.
pub(crate) fn load_hygiene_bindings(
    dir: &Path,
    base_oid: &str,
) -> Result<HygieneBindings, BaseBindingsError> {
    Ok(HygieneBindings {
        commit_budget: load_strict_binding(dir, base_oid, &COMMIT_BUDGET)?,
        absolute_paths: load_strict_binding(dir, base_oid, &ABSOLUTE_PATHS)?,
        secret_scan: load_strict_binding(dir, base_oid, &SECRET_SCAN)?,
        tracked_paths: load_strict_binding(dir, base_oid, &TRACKED_PATHS)?,
    })
}
/// Resolve the hygiene gate at `base_oid` from base-tree bytes only.
pub(crate) fn load_gate(dir: &Path, base_oid: &str) -> HygieneGate {
    let fail = |err: String| {
        HygieneGate::Failed(format!(
            "cannot load the change hygiene binding at base {base_oid}: {err}"
        ))
    };
    let policy = match load_hygiene_declaration(dir, base_oid) {
        Ok(Some(policy)) => policy,
        Ok(None) => return HygieneGate::Disabled,
        Err(err) => return fail(err.to_string()),
    };
    let bindings = match load_hygiene_bindings(dir, base_oid) {
        Ok(bindings) => bindings,
        Err(err) => return fail(err.to_string()),
    };
    let pin = if policy.secret_paths.is_empty() {
        None
    } else {
        match load_gitleaks_pin(dir, base_oid) {
            Ok(pin) => Some(pin),
            Err(err) => return fail(err.to_string()),
        }
    };
    HygieneGate::Bound(Box::new(PreparedHygiene {
        policy,
        bindings,
        gitleaks_pin: pin,
    }))
}

/// Parts for an unloadable binding: one failed required run.
pub(crate) fn binding_failure_parts(reason: &str) -> HygieneParts {
    HygieneParts {
        findings: Vec::new(),
        runs: vec![Run {
            tool: BINDING_TOOL.to_string(),
            required: true,
            status: RunStatus::Failed,
            rules: HYGIENE_RULES.map(str::to_string).to_vec(),
            reason: Some(reason.to_string()),
            ..Default::default()
        }],
        reason: Some(reason.to_string()),
    }
}

/// Measure `base..head` once per commit against the budget thresholds.
fn commit_budget_leg(
    dir: &Path,
    base: &str,
    head: &str,
    prepared: &PreparedHygiene,
) -> HygieneParts {
    let binding = &prepared.bindings.commit_budget;
    match commit_stats::collect(dir, base, head) {
        Err(err) => failed_parts(
            COMMIT_BUDGET_TOOL,
            &binding.rule_id,
            format!("change hygiene commit-budget measurement failed: {err}"),
        ),
        Ok(stats) => {
            let inputs: Vec<BudgetIn> = stats
                .commits()
                .iter()
                .map(|stat| BudgetIn {
                    oid: stat.oid.clone(),
                    added_lines: stat.added_lines,
                })
                .collect();
            let bind = CommitBudgetBinding {
                rule_id: &binding.rule_id,
            };
            let findings = check_commits(&inputs, &bind)
                .into_iter()
                .map(|found| finding!(found))
                .collect();
            done(findings, COMMIT_BUDGET_TOOL, &binding.rule_id, Vec::new())
        }
    }
}

fn whole_ranges(content: &[u8]) -> Vec<LineRange> {
    let tail = usize::from(!content.is_empty() && content.last() != Some(&b'\n'));
    let lines = content.iter().filter(|byte| **byte == b'\n').count() + tail;
    if lines == 0 {
        Vec::new()
    } else {
        vec![LineRange {
            start: 1,
            count: u32::try_from(lines).unwrap_or(u32::MAX),
        }]
    }
}

fn in_scope(globs: &[String], path: &str) -> bool {
    globs.iter().any(|glob| glob_matches(glob, path))
}

/// Judge declared absolute-path forms over the shared content delta.
/// A copied file, or a rename entering any destination form's scope,
/// is judged over its whole content; other entries are judged on
/// their new lines. A pure rename inside one scope re-judges nothing.
fn absolute_paths_leg(content: &[ChangeContentEntry], prepared: &PreparedHygiene) -> HygieneParts {
    let binding = &prepared.bindings.absolute_paths;
    let policy = &prepared.policy;
    let forms: Vec<FormIn> = policy
        .absolute_forms
        .clone()
        .into_iter()
        .map(|f| FormIn {
            id: f.id,
            paths: f.paths,
            prefix: f.prefix,
        })
        .collect();
    let allows: Vec<AllowIn> = policy
        .deployment_allow
        .clone()
        .into_iter()
        .map(|a| AllowIn {
            form: a.form,
            path: a.path,
            literal: a.literal,
        })
        .collect();
    let bind = AbsBind {
        rule_id: &binding.rule_id,
        severity: &binding.severity,
    };
    let mut findings: Vec<Finding> = Vec::new();
    let mut undecodable: Vec<String> = Vec::new();
    for entry in content.iter().filter(|entry| entry.is_regular()) {
        if entry.status == ScopeStatus::Renamed && entry.old_path.is_none() {
            continue;
        }
        let old = entry.old_path.as_deref();
        let mut dest_any = false;
        let mut entered_any = false;
        for form in &forms {
            if !in_scope(&form.paths, &entry.path) {
                continue;
            }
            dest_any = true;
            if entry.status == ScopeStatus::Copied
                || (entry.status == ScopeStatus::Renamed
                    && old.is_some_and(|o| !in_scope(&form.paths, o)))
            {
                entered_any = true;
            }
        }
        if !dest_any {
            continue;
        }
        let mapped: Vec<LineRange> = entry
            .new_ranges
            .iter()
            .map(|r| LineRange {
                start: r.start,
                count: r.count,
            })
            .collect();
        let ranges = if entered_any {
            whole_ranges(&entry.content)
        } else {
            mapped
        };
        if ranges.is_empty() {
            continue;
        }
        if !is_text_blob(&entry.content) {
            undecodable.push(entry.path.clone());
            continue;
        }
        let input = FileIn {
            path: entry.path.clone(),
            content: entry.content.clone(),
            new_ranges: ranges,
        };
        findings.extend(
            check_file(&input, &forms, &allows, &bind)
                .into_iter()
                .map(|found| finding!(found)),
        );
    }
    if undecodable.is_empty() {
        done(findings, ABSOLUTE_PATHS_TOOL, &binding.rule_id, Vec::new())
    } else {
        let mut parts = failed_parts(
            ABSOLUTE_PATHS_TOOL,
            &binding.rule_id,
            format!(
                "absolute-path check incomplete: in-scope blob cannot be decoded: {}",
                undecodable.join(", ")
            ),
        );
        parts.findings = findings;
        parts
    }
}

/// Map one pinned scanner run: detector, path, and span only,
/// with the redaction marker; no secret text exists to copy out.
fn map_secret_run(run: &GRun, binding: &crate::BindingInfo) -> (Vec<Finding>, Run) {
    let status = match run.status {
        GitleaksRunStatus::Completed => RunStatus::Completed,
        GitleaksRunStatus::MissingTool => RunStatus::MissingTool,
        GitleaksRunStatus::VersionMismatch => RunStatus::VersionMismatch,
        GitleaksRunStatus::Failed => RunStatus::Failed,
    };
    let findings = run
        .findings
        .iter()
        .map(|found| Finding {
            rule_id: binding.rule_id.clone(),
            severity: binding.severity.clone(),
            path: found.path.clone(),
            line: found.start_line,
            column: found.start_column,
            message: format!(
                "secret-scan: detector {} matched {}:{}:{} ({})",
                found.rule_id, found.path, found.start_line, found.start_column, found.redacted
            ),
        })
        .collect();
    let mapped = Run {
        tool: SECRET_SCAN_TOOL.to_string(),
        required: true,
        status,
        rules: run.rule_ids.clone(),
        targets: run.targets.clone(),
        requested: run.targets.clone(),
        version: run.version.clone(),
        native_exit: run.native_exit,
        reason: run.reason.clone(),
        ..Default::default()
    };
    (findings, mapped)
}

/// Run the pinned scanner once over the secret-scope targets of the
/// shared content delta. No target builds no run at all; a non-text
/// blob inside the declared scope is incomplete, never filtered.
fn secret_scan_leg(
    content: &[ChangeContentEntry],
    prepared: &PreparedHygiene,
    root: &Path,
) -> HygieneParts {
    let binding = &prepared.bindings.secret_scan;
    let mut targets: Vec<STarget> = Vec::new();
    let mut unscannable: Vec<String> = Vec::new();
    for entry in content.iter().filter(|entry| entry.is_regular()) {
        if !in_scope(&prepared.policy.secret_paths, &entry.path) {
            continue;
        }
        let entered = matches!(entry.status, ScopeStatus::Added | ScopeStatus::Copied)
            || (entry.status == ScopeStatus::Renamed
                && entry
                    .old_path
                    .as_deref()
                    .is_some_and(|old| !in_scope(&prepared.policy.secret_paths, old)));
        if !entered && entry.new_ranges.is_empty() {
            continue;
        }
        if !is_text_blob(&entry.content) {
            unscannable.push(entry.path.clone());
            continue;
        }
        targets.push(STarget {
            path: entry.path.clone(),
            content: entry.content.clone(),
            new_ranges: entry
                .new_ranges
                .iter()
                .map(|r| SRange {
                    start: r.start,
                    count: r.count,
                })
                .collect(),
            whole_file: entered,
        });
    }
    let incomplete = (!unscannable.is_empty()).then(|| {
        format!(
            "secret scan incomplete: in-scope blob cannot be scanned: {}",
            unscannable.join(", ")
        )
    });
    if targets.is_empty() {
        return match incomplete {
            None => HygieneParts::default(),
            Some(reason) => failed_parts(SECRET_SCAN_TOOL, &binding.rule_id, reason),
        };
    }
    let pin = prepared
        .gitleaks_pin
        .as_deref()
        .expect("pin loaded with secret scope");
    let run = gitleaks::run_with_expected_version(
        pin,
        &snapshot_scratch_dir(root, "gitleaks"),
        &targets,
        &prepared.policy.secret_rule_ids,
    );
    let (findings, mut mapped) = map_secret_run(&run, binding);
    if let Some(reason) = &incomplete {
        mapped.status = RunStatus::Failed;
        mapped.reason = Some(match &mapped.reason {
            Some(adapter_reason) => format!("{reason}; {adapter_reason}"),
            None => reason.clone(),
        });
    }
    HygieneParts {
        findings,
        runs: vec![mapped],
        reason: incomplete,
    }
}

/// Judge newly tracked destinations from the shared scope diff:
/// only added, copied, and rename destinations can be new names.
fn tracked_paths_leg(diff: &ScopeDiff, prepared: &PreparedHygiene) -> HygieneParts {
    let binding = &prepared.bindings.tracked_paths;
    let mut base_names: Vec<String> = Vec::new();
    let mut destinations: Vec<String> = Vec::new();
    for entry in diff.entries() {
        match entry.status {
            ScopeStatus::Added => destinations.push(entry.path.to_string()),
            ScopeStatus::Copied | ScopeStatus::Renamed => {
                base_names.push(entry.old_path.unwrap_or(entry.path).to_string());
                destinations.push(entry.path.to_string());
            }
            _ => base_names.push(entry.path.to_string()),
        }
    }
    let bind = TrackedBind {
        rule_id: &binding.rule_id,
        severity: &binding.severity,
    };
    let findings = check_tracked_paths(
        &base_names,
        &destinations,
        &prepared.policy.tracked_deny,
        &prepared.policy.shipped_paths,
        &bind,
    )
    .into_iter()
    .map(|found| finding!(found))
    .collect();
    done(findings, TRACKED_PATHS_TOOL, &binding.rule_id, destinations)
}

/// Run every applicable hygiene leg once over the prepared base
/// binding; a leg failure never hides another leg's findings.
pub(crate) fn run_prepared(
    dir: &Path,
    base: &str,
    head: &str,
    diff: &ScopeDiff,
    snapshot_root: &Path,
    prepared: &PreparedHygiene,
) -> HygieneParts {
    let mut legs: Vec<HygieneParts> = vec![commit_budget_leg(dir, base, head, prepared)];
    match change_content::collect(dir, diff) {
        Ok(content) => {
            let entries: Vec<ChangeContentEntry> = content.entries().to_vec();
            if !prepared.policy.absolute_forms.is_empty() {
                legs.push(absolute_paths_leg(&entries, prepared));
            }
            if !prepared.policy.secret_paths.is_empty() {
                legs.push(secret_scan_leg(&entries, prepared, snapshot_root));
            }
        }
        Err(err) => {
            let reason = format!("content check incomplete: {err}");
            let bindings = &prepared.bindings;
            if !prepared.policy.absolute_forms.is_empty() {
                legs.push(failed_parts(
                    ABSOLUTE_PATHS_TOOL,
                    &bindings.absolute_paths.rule_id,
                    reason.clone(),
                ));
            }
            if !prepared.policy.secret_paths.is_empty() {
                legs.push(failed_parts(
                    SECRET_SCAN_TOOL,
                    &bindings.secret_scan.rule_id,
                    reason,
                ));
            }
        }
    }
    if !prepared.policy.tracked_deny.is_empty() {
        legs.push(tracked_paths_leg(diff, prepared));
    }
    let mut parts = HygieneParts::default();
    let mut reasons: Vec<String> = Vec::new();
    for leg in legs {
        parts.findings.extend(leg.findings);
        parts.runs.extend(leg.runs);
        reasons.extend(leg.reason);
    }
    parts.reason = (!reasons.is_empty()).then(|| reasons.join("; "));
    parts
}

/// Merge the gated hygiene parts into one protected report.
pub(crate) fn apply_hygiene(
    report: Report,
    gate: &HygieneGate,
    dir: &Path,
    base: &str,
    head: &str,
    diff: &ScopeDiff,
    root: &Path,
) -> Report {
    let parts = match gate {
        HygieneGate::Disabled => return report,
        HygieneGate::Failed(reason) => binding_failure_parts(reason),
        HygieneGate::Bound(prepared) => run_prepared(dir, base, head, diff, root, prepared),
    };
    let reasons: Vec<String> = parts.reason.iter().cloned().collect();
    report.merge_parts(parts.findings, parts.runs, &reasons)
}

#[cfg(test)]
mod tests;
