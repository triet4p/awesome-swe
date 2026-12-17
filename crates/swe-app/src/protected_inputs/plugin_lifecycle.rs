//! Plugin lifecycle for the protected check: trusted bundles are
//! spawned under a host deadline, their results are validated
//! against the rules the base snapshot declared, and the surviving
//! findings, runs, and counters merge into the one report.
//!
//! Authority matches the bundle loader: discovery, manifests, rule
//! records, and executable code all come from the base commit
//! through [`super::plugin_bundle`], held alive in a
//! [`super::plugin_bundle::TrustedPlugins`] across every spawn.
//! A plugin present only at head or in the worktree contributes
//! nothing. The host computes the changed set and the `files`
//! map matching each plugin's `applies` patterns; the plugin
//! never chooses its own requested scope. Spawn working
//! directory and context `repo` are a scratch materialization of
//! the whole head tree: the plugin reads offered content and any
//! unchanged repository file it consults from that tree, never
//! from the candidate working tree, so an uncommitted edit cannot
//! change the verdict for the named head. Code paths in the
//! resolved argv point at the materialized bundle, and a bare
//! interpreter name is resolved on the host `PATH` with candidate
//! entries (and relative entries) skipped, never from the
//! candidate tree.
//!
//! Trust rules for one plugin turn: a finding survives only when
//! its rule was declared at the base, the result had no wire
//! errors, and that rule's run completed with coverage covering
//! every offered path the rule applies to. Structural failures
//! (invalid output, undeclared rule, duplicate runs, invalid
//! coverage, timeout, spawn failure, non-zero exit) fail the
//! affected required runs and add an incompleteness reason, so
//! the merged verdict is `2` while valid findings from other
//! rules and plugins stay recorded (incompleteness outranks a
//! blocker, never hides it). Severity is always the host
//! binding severity from the rule record; a plugin proposal to
//! lower it has no effect. With no trusted bundles the outcome
//! is empty and the calling check is unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sha2::{Digest, Sha256};
use swe_context::git::{self, SnapshotBlobKind};
use swe_context::scope_diff::{ScopeDiff, ScopeStatus};
use swe_model::counters::RuleCounters;
use swe_model::{Finding, Run, RunStatus};
use swe_policy::scope::glob_matches;
use swe_registry::{RuleRecord, Status, parse_record};
use swe_verifier::wire::{
    ChangedFile, ChangedStatus, PROTOCOL_MAJOR, PluginContext, PluginFileInfo, PluginPolicy,
    PluginRunStatus,
};

use super::plugin_bundle::{BundleRule, PluginBundle, create_head_view, load_plugin_bundles};
use super::plugin_spawn::{TurnOutcome, spawn_turn};
use crate::tree_materialize::materialize_tree_at_oid;
use crate::{BindingInfo, counter_row};

/// One declared plugin rule: its namespaced id and the record the
/// host took from the base snapshot.
#[derive(Debug, Clone)]
pub(crate) struct DeclaredRule {
    pub(crate) namespaced: String,
    pub(crate) record: RuleRecord,
}

/// The plugin leg mapped into report vocabulary, ready to merge
/// into a check outcome. Empty means no trusted plugin ran and
/// the caller changes nothing.
#[derive(Debug, Default, Clone)]
pub(crate) struct PluginOutcome {
    pub(crate) findings: Vec<Finding>,
    pub(crate) runs: Vec<Run>,
    pub(crate) counters: Vec<RuleCounters>,
    pub(crate) warnings: Vec<String>,
    pub(crate) reasons: Vec<String>,
}

/// Run every trusted plugin at `base_oid` over the tree-to-tree
/// diff `base_oid`..`head_oid` and map the turns into report
/// parts. The loaded bundles (and their materialized files) stay
/// alive until every spawn has finished.
pub(crate) fn run_plugins(
    cwd: &Path,
    base_oid: &str,
    head_oid: &str,
    diff: &ScopeDiff,
) -> PluginOutcome {
    let mut outcome = PluginOutcome::default();
    let trusted = match load_plugin_bundles(cwd, base_oid) {
        Ok(trusted) => trusted,
        Err(err) => {
            outcome.reasons.push(err.to_string());
            return outcome;
        }
    };
    if trusted.bundles.is_empty() {
        return outcome;
    }
    let changed: Vec<ChangedFile> = diff
        .entries()
        .map(|entry| ChangedFile {
            status: map_status(entry.status),
            path: entry.path.to_string(),
            old_path: entry.old_path.map(str::to_string),
        })
        .collect();

    let mut per_plugin: Vec<Vec<DeclaredRule>> = Vec::with_capacity(trusted.bundles.len());
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for bundle in &trusted.bundles {
        let mut declared = Vec::new();
        for rule in &bundle.rules {
            match declared_rule(bundle, rule) {
                Ok(Some(rule_decl)) => {
                    *counts.entry(rule_decl.namespaced.clone()).or_insert(0) += 1;
                    declared.push(rule_decl);
                }
                Ok(None) => outcome.warnings.push(format!(
                    "plugin {} rule {} is not active at base {base_oid}; ignored",
                    bundle.name, rule.repo_path
                )),
                Err(reason) => outcome.reasons.push(reason),
            }
        }
        per_plugin.push(declared);
    }
    let collided: BTreeSet<String> = counts
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(id, _)| id.clone())
        .collect();
    for id in &collided {
        outcome.reasons.push(format!(
            "plugin-id-collision: rule {id} is declared more than once at base {base_oid}"
        ));
    }

    for (index, bundle) in trusted.bundles.iter().enumerate() {
        let declared: Vec<DeclaredRule> = per_plugin[index]
            .iter()
            .filter(|rule| !collided.contains(&rule.namespaced))
            .cloned()
            .collect();
        if declared.is_empty() {
            continue;
        }
        let (offered, offered_reasons) = offered_files(
            cwd,
            head_oid,
            &changed,
            &bundle.manifest.applies,
            &bundle.name,
        );
        outcome.reasons.extend(offered_reasons);
        let expected = expected_paths(&declared, &offered);
        let head_view = match create_head_view() {
            Ok(view) => view,
            Err(reason) => {
                fail_plugin(&mut outcome, &declared, &expected, reason);
                continue;
            }
        };
        if let Err(err) = materialize_tree_at_oid(cwd, head_oid, &head_view.0) {
            let reason = format!(
                "plugin-head-view: plugin {} cannot judge head {head_oid} from a materialized tree: {err}",
                bundle.name
            );
            fail_plugin(&mut outcome, &declared, &expected, reason);
            continue;
        }
        let context = build_context(&head_view.0, base_oid, &changed, &declared, &offered);
        let turn = spawn_turn(bundle, &head_view.0, &context);
        let parts = evaluate_turn(bundle, &declared, &expected, &offered, turn);
        outcome.findings.extend(parts.findings);
        outcome.runs.extend(parts.runs);
        outcome.counters.extend(parts.counters);
        outcome.warnings.extend(parts.warnings);
        outcome.reasons.extend(parts.reasons);
    }

    outcome.findings.sort_by(|left, right| {
        (
            &left.rule_id,
            &left.path,
            left.line,
            left.column,
            &left.severity,
            &left.message,
        )
            .cmp(&(
                &right.rule_id,
                &right.path,
                right.line,
                right.column,
                &right.severity,
                &right.message,
            ))
    });
    outcome.findings.dedup();
    outcome
}

fn map_status(status: ScopeStatus) -> ChangedStatus {
    match status {
        ScopeStatus::Added => ChangedStatus::Added,
        ScopeStatus::Copied => ChangedStatus::Copied,
        ScopeStatus::Deleted => ChangedStatus::Deleted,
        ScopeStatus::Modified => ChangedStatus::Modified,
        ScopeStatus::Renamed => ChangedStatus::Renamed,
        ScopeStatus::TypeChanged => ChangedStatus::TypeChanged,
    }
}

/// Parse one shipped rule record into its declared namespaced
/// rule. `Ok(None)` is a parsed but non-active record the host
/// ignores; `Err` is a reason the whole plugin leg is incomplete.
pub(crate) fn declared_rule(
    bundle: &PluginBundle,
    rule: &BundleRule,
) -> Result<Option<DeclaredRule>, String> {
    let invalid = |detail: String| {
        format!(
            "plugin-rule-invalid: plugin {} rule {:?}: {detail}",
            bundle.name, rule.repo_path
        )
    };
    let text = String::from_utf8(rule.content.clone())
        .map_err(|_| invalid("not valid UTF-8".to_string()))?;
    let parsed = parse_record(rule.repo_path.clone(), &text);
    if parsed.diagnostics.iter().any(|diag| diag.is_error()) {
        let detail = parsed
            .diagnostics
            .iter()
            .filter(|diag| diag.is_error())
            .map(|diag| format!("{}: {}", diag.code, diag.message))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(invalid(detail));
    }
    let record = parsed
        .record
        .ok_or_else(|| invalid("no record parsed".to_string()))?;
    if record.status != Status::Active {
        return Ok(None);
    }
    if !valid_rule_segment(&record.id) {
        return Err(invalid(format!(
            "rule id {:?} cannot be namespaced under local/{}/",
            record.id, bundle.name
        )));
    }
    Ok(Some(DeclaredRule {
        namespaced: format!("local/{}/{}", bundle.name, record.id),
        record,
    }))
}

/// Catalog-style token after `local/<name>/`, mirroring the wire
/// contract's rule segment shape.
fn valid_rule_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 64
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && segment
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
}

fn bound_required(record: &RuleRecord) -> bool {
    record.binding.required && record.binding.resolves()
}

/// Changed paths (present at head) matching any of the plugin's
/// `applies` patterns, with host-computed file info from the
/// head tree. Deletions offer nothing; their change still rides
/// in the context `changed` list. A matching path whose head
/// blob is unreadable, missing, or non-regular is an
/// incompleteness reason, never a silent skip.
fn offered_files(
    cwd: &Path,
    head_oid: &str,
    changed: &[ChangedFile],
    patterns: &[String],
    plugin_name: &str,
) -> (BTreeMap<String, PluginFileInfo>, Vec<String>) {
    let mut offered = BTreeMap::new();
    let mut reasons = Vec::new();
    for file in changed {
        if file.status == ChangedStatus::Deleted {
            continue;
        }
        if !patterns
            .iter()
            .any(|pattern| glob_matches(pattern, &file.path))
        {
            continue;
        }
        let blob = match git::read_snapshot_blob_at_oid(cwd, head_oid, &file.path) {
            Ok(Some(blob)) => blob,
            Ok(None) => {
                reasons.push(format!(
                    "plugin-head-missing: plugin {plugin_name} cannot judge {}: missing at head {head_oid}",
                    file.path
                ));
                continue;
            }
            Err(err) => {
                reasons.push(format!(
                    "plugin-head-unreadable: plugin {plugin_name} cannot judge {} at head {head_oid}: {err}",
                    file.path
                ));
                continue;
            }
        };
        if blob.kind != SnapshotBlobKind::Regular {
            reasons.push(format!(
                "plugin-head-nonregular: plugin {plugin_name} cannot judge {} at head {head_oid}: not a regular file",
                file.path
            ));
            continue;
        }
        let lang = lang_of(&file.path);
        let info = PluginFileInfo {
            imports: if lang == "python" {
                python_imports(&blob.content)
            } else {
                Vec::new()
            },
            lang,
            size: blob.content.len() as u64,
            hash: sha256_hex(&blob.content),
        };
        offered.insert(file.path.clone(), info);
    }
    (offered, reasons)
}

pub(crate) fn expected_paths(
    declared: &[DeclaredRule],
    offered: &BTreeMap<String, PluginFileInfo>,
) -> BTreeMap<String, Vec<String>> {
    declared
        .iter()
        .map(|rule| (rule.namespaced.clone(), expected_for(&rule.record, offered)))
        .collect()
}

/// Offered paths the rule record itself applies to: inside
/// `applies.include`, outside `applies.exclude`.
fn expected_for(record: &RuleRecord, offered: &BTreeMap<String, PluginFileInfo>) -> Vec<String> {
    offered
        .keys()
        .filter(|path| {
            record
                .applies
                .include
                .iter()
                .any(|pattern| glob_matches(pattern, path))
                && !record
                    .applies
                    .exclude
                    .iter()
                    .any(|pattern| glob_matches(pattern, path))
        })
        .cloned()
        .collect()
}

pub(crate) fn build_context(
    repo_root: &Path,
    base_oid: &str,
    changed: &[ChangedFile],
    declared: &[DeclaredRule],
    offered: &BTreeMap<String, PluginFileInfo>,
) -> PluginContext {
    let bindings: BTreeMap<String, String> = declared
        .iter()
        .filter_map(|rule| {
            rule.record
                .binding
                .gate
                .as_ref()
                .filter(|gate| !gate.trim().is_empty())
                .map(|gate| (rule.namespaced.clone(), gate.clone()))
        })
        .collect();
    PluginContext {
        protocol: PROTOCOL_MAJOR,
        repo: repo_root.to_string_lossy().into_owned(),
        base: base_oid.to_string(),
        changed: changed.to_vec(),
        policy: PluginPolicy { bindings },
        files: offered.clone(),
    }
}

pub(crate) fn lang_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() => match ext.to_ascii_lowercase().as_str() {
            "py" => "python",
            "rs" => "rust",
            "toml" => "toml",
            "md" => "markdown",
            "json" => "json",
            "yaml" | "yml" => "yaml",
            "txt" => "text",
            _ => "text",
        }
        .to_string(),
        _ => "text".to_string(),
    }
}

pub(crate) fn python_imports(content: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(content);
    let mut imports = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("import ") {
            for part in rest.split(',') {
                if let Some(name) = part.split_whitespace().next()
                    && !name.is_empty()
                {
                    imports.insert(name.to_string());
                }
            }
        } else if let Some(rest) = trimmed.strip_prefix("from ")
            && let Some(name) = rest.split_whitespace().next()
        {
            let module = name.trim_start_matches('.');
            if !module.is_empty() {
                imports.insert(module.to_string());
            }
        }
    }
    imports.into_iter().collect()
}

pub(crate) fn sha256_hex(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

fn failed_run(
    rule: &DeclaredRule,
    expected: &[String],
    reason: String,
    required: Option<bool>,
) -> Run {
    Run {
        tool: rule.namespaced.clone(),
        required: required.unwrap_or_else(|| bound_required(&rule.record)),
        status: RunStatus::Failed,
        rules: vec![rule.namespaced.clone()],
        targets: Vec::new(),
        requested: expected.to_vec(),
        unsupported: Vec::new(),
        version: None,
        native_exit: None,
        reason: Some(reason),
    }
}

fn rule_counter(rule: &DeclaredRule, applicable: u64, executed: u64, fired: u64) -> RuleCounters {
    counter_row(
        &BindingInfo {
            rule_id: rule.namespaced.clone(),
            severity: rule.record.binding.severity.clone(),
            version: rule.record.version.to_string(),
        },
        applicable,
        executed,
        fired,
    )
}

/// Fail every declared rule of one plugin (never spawned).
fn fail_plugin(
    outcome: &mut PluginOutcome,
    declared: &[DeclaredRule],
    expected: &BTreeMap<String, Vec<String>>,
    reason: String,
) {
    let mut parts = PluginOutcome::default();
    fail_all_rules(&mut parts, declared, expected, reason.clone());
    outcome.runs.extend(parts.runs);
    outcome.counters.extend(parts.counters);
    outcome.reasons.push(reason);
}

fn fail_all_rules(
    parts: &mut PluginOutcome,
    declared: &[DeclaredRule],
    expected: &BTreeMap<String, Vec<String>>,
    reason: String,
) {
    for rule in declared {
        let exp = &expected[&rule.namespaced];
        parts.runs.push(failed_run(rule, exp, reason.clone(), None));
        parts
            .counters
            .push(rule_counter(rule, exp.len() as u64, 0, 0));
    }
}

/// Validate one plugin turn into report parts. Pure over the
/// spawn outcome, so the trust rules are testable with synthetic
/// results and no process.
pub(crate) fn evaluate_turn(
    bundle: &PluginBundle,
    declared: &[DeclaredRule],
    expected: &BTreeMap<String, Vec<String>>,
    offered: &BTreeMap<String, PluginFileInfo>,
    turn: TurnOutcome,
) -> PluginOutcome {
    let mut parts = PluginOutcome::default();
    let name = &bundle.name;
    let (parsed, stderr) = match turn {
        TurnOutcome::Result { parsed, stderr } => (parsed, stderr),
        TurnOutcome::Timeout => {
            let reason = format!(
                "plugin-timeout: plugin {name} exceeded its {} ms budget",
                bundle.manifest.timeout_ms
            );
            parts.reasons.push(reason.clone());
            fail_all_rules(&mut parts, declared, expected, reason);
            return parts;
        }
        TurnOutcome::SpawnFailed(detail) => {
            let reason = format!("plugin-spawn-failed: plugin {name}: {detail}");
            parts.reasons.push(reason.clone());
            fail_all_rules(&mut parts, declared, expected, reason);
            return parts;
        }
        TurnOutcome::Exited { code, stderr } => {
            let snippet: String = stderr.trim().chars().take(400).collect();
            let reason = format!(
                "plugin-exited: plugin {name} exited {code:?} instead of emitting its result; stderr: {snippet}"
            );
            parts.reasons.push(reason.clone());
            fail_all_rules(&mut parts, declared, expected, reason);
            return parts;
        }
        TurnOutcome::Unfinished => {
            let reason =
                format!("plugin-output-invalid: plugin {name} output pipes did not finish");
            parts.reasons.push(reason.clone());
            fail_all_rules(&mut parts, declared, expected, reason);
            return parts;
        }
    };

    for diag in parsed.diagnostics.iter().filter(|diag| !diag.is_error()) {
        parts.warnings.push(format!(
            "plugin {name}: {} at {}: {}",
            diag.code,
            diag.path.as_deref().unwrap_or("-"),
            diag.message
        ));
    }
    for line in stderr.lines().take(20) {
        if !line.trim().is_empty() {
            parts.warnings.push(format!("plugin {name} stderr: {line}"));
        }
    }

    if parsed.has_errors() || parsed.result.is_none() {
        let detail = parsed
            .diagnostics
            .iter()
            .filter(|diag| diag.is_error())
            .map(|diag| format!("{}: {}", diag.code, diag.message))
            .collect::<Vec<_>>()
            .join("; ");
        let detail = if detail.is_empty() {
            "no result value".to_string()
        } else {
            detail
        };
        let reason = format!("plugin-output-invalid: plugin {name}: {detail}");
        parts.reasons.push(reason.clone());
        fail_all_rules(&mut parts, declared, expected, reason);
        return parts;
    }
    let result = parsed.result.expect("no errors implies a result value");

    let declared_ids: BTreeSet<&str> = declared
        .iter()
        .map(|rule| rule.namespaced.as_str())
        .collect();
    let mut undeclared: BTreeSet<String> = BTreeSet::new();
    for finding in &result.findings {
        if !declared_ids.contains(finding.rule.as_str()) {
            undeclared.insert(finding.rule.clone());
        }
    }
    for run in &result.runs {
        if !declared_ids.contains(run.rule.as_str()) {
            undeclared.insert(run.rule.clone());
        }
    }
    if !undeclared.is_empty() {
        parts.reasons.push(format!(
            "plugin-undeclared-rule: plugin {name} emitted undeclared rule(s): {}",
            undeclared.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }

    let mut runs_by: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, run) in result.runs.iter().enumerate() {
        if declared_ids.contains(run.rule.as_str()) {
            runs_by.entry(run.rule.clone()).or_default().push(index);
        }
    }
    let duplicated: BTreeSet<String> = runs_by
        .iter()
        .filter(|(_, indexes)| indexes.len() > 1)
        .map(|(id, _)| id.clone())
        .collect();
    if !duplicated.is_empty() {
        parts.reasons.push(format!(
            "plugin-output-invalid: plugin {name} emitted duplicate runs for: {}",
            duplicated.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    let offered_keys: BTreeSet<&str> = offered.keys().map(String::as_str).collect();

    for rule in declared {
        let exp = &expected[&rule.namespaced];
        if duplicated.contains(&rule.namespaced) {
            let reason = format!(
                "plugin-output-invalid: duplicate runs for {}",
                rule.namespaced
            );
            parts.runs.push(failed_run(rule, exp, reason, None));
            parts
                .counters
                .push(rule_counter(rule, exp.len() as u64, 0, 0));
            continue;
        }
        let Some(&run_index) = runs_by
            .get(&rule.namespaced)
            .and_then(|indexes| indexes.first())
        else {
            if bound_required(&rule.record) {
                parts.reasons.push(format!(
                    "required-run-missing: plugin {name} produced no run for {}",
                    rule.namespaced
                ));
            }
            parts.runs.push(failed_run(
                rule,
                exp,
                "required-run-missing".to_string(),
                None,
            ));
            parts
                .counters
                .push(rule_counter(rule, exp.len() as u64, 0, 0));
            continue;
        };
        let run = &result.runs[run_index];
        match run.status {
            PluginRunStatus::Completed => {
                let covered_set: BTreeSet<&str> = run.covered.iter().map(String::as_str).collect();
                let mut problems: Vec<String> = Vec::new();
                if covered_set.len() != run.covered.len() {
                    problems.push("duplicate covered paths".to_string());
                }
                let outside: Vec<&str> = covered_set
                    .iter()
                    .copied()
                    .filter(|path| !offered_keys.contains(path))
                    .collect();
                if !outside.is_empty() {
                    problems.push(format!(
                        "covered paths outside the offered files: {}",
                        outside.join(", ")
                    ));
                }
                let missing: Vec<&str> = exp
                    .iter()
                    .map(String::as_str)
                    .filter(|path| !covered_set.contains(path))
                    .collect();
                if !missing.is_empty() {
                    problems.push(format!(
                        "completed run did not cover: {}",
                        missing.join(", ")
                    ));
                }
                if !problems.is_empty() {
                    let reason = format!(
                        "plugin-coverage-invalid: plugin {name} rule {}: {}",
                        rule.namespaced,
                        problems.join("; ")
                    );
                    parts.reasons.push(reason.clone());
                    parts.runs.push(failed_run(rule, exp, reason, None));
                    parts
                        .counters
                        .push(rule_counter(rule, exp.len() as u64, 0, 0));
                    continue;
                }
                let mut targets = run.covered.clone();
                targets.sort();
                targets.dedup();
                parts.runs.push(Run {
                    tool: rule.namespaced.clone(),
                    required: bound_required(&rule.record),
                    status: RunStatus::Completed,
                    rules: vec![rule.namespaced.clone()],
                    targets,
                    requested: Vec::new(),
                    unsupported: Vec::new(),
                    version: None,
                    native_exit: None,
                    reason: None,
                });
                let mut fired = 0u64;
                for finding in result.findings.iter().filter(|f| f.rule == rule.namespaced) {
                    fired += 1;
                    let message = format!(
                        "{} Observed: {} Expected: {} Fix: {} Verify: {}",
                        finding.message,
                        finding.evidence.observed,
                        finding.evidence.expected,
                        finding.remediation.action,
                        finding.remediation.verify
                    );
                    for location in &finding.locations {
                        parts.findings.push(Finding {
                            rule_id: rule.namespaced.clone(),
                            severity: rule.record.binding.severity.clone(),
                            path: location.path.clone(),
                            line: location.span[0],
                            column: 1,
                            message: message.clone(),
                        });
                    }
                }
                parts.counters.push(rule_counter(
                    rule,
                    exp.len() as u64,
                    exp.len() as u64,
                    fired,
                ));
            }
            PluginRunStatus::Skipped => {
                let reason_text = run.reason.clone().unwrap_or_default();
                let required = bound_required(&rule.record) && !exp.is_empty();
                parts.runs.push(failed_run(
                    rule,
                    exp,
                    format!("plugin skipped: {reason_text}"),
                    Some(required),
                ));
                if result.findings.iter().any(|f| f.rule == rule.namespaced) {
                    parts.reasons.push(format!(
                        "plugin-output-invalid: plugin {name} emitted findings for skipped rule {}",
                        rule.namespaced
                    ));
                }
                parts
                    .counters
                    .push(rule_counter(rule, exp.len() as u64, 0, 0));
            }
            PluginRunStatus::Timeout => {
                let reason_text = run.reason.clone().unwrap_or_default();
                if bound_required(&rule.record) {
                    parts.reasons.push(format!(
                        "plugin-timeout: plugin {name} reported a timeout for {}: {reason_text}",
                        rule.namespaced
                    ));
                }
                parts.runs.push(failed_run(
                    rule,
                    exp,
                    format!("plugin reported timeout: {reason_text}"),
                    None,
                ));
                parts
                    .counters
                    .push(rule_counter(rule, exp.len() as u64, 0, 0));
            }
        }
    }
    parts
}

#[cfg(test)]
#[path = "plugin_lifecycle_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "plugin_lifecycle_head_tests.rs"]
mod head_tests;
