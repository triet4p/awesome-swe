//! Fixture-local author test for one plugin directory.
//!
//! `plugin test <dir>` is an explicit author command, not a
//! protected check: it loads the manifest, rule records, and code
//! from the directory the caller named, copies them into scratch
//! storage, and spawns the copy. That directory is trusted code
//! running with the caller's privileges; nothing about this local
//! load grants the base-tree trust the protected check requires
//! before it executes a plugin.
//!
//! Scenarios come from the declared active rules themselves. A
//! rule record with complete `fixtures` paths runs two turns:
//! the green tree with an empty changed set (its rule must not
//! fire there) and the red tree with the tree-to-tree diff against
//! green as the changed set. A plugin whose rules carry no
//! complete fixtures runs one turn over an empty tree. Either
//! way the host computes the offered `files` from the scenario
//! tree and the manifest `applies` patterns, exactly as the
//! protected lifecycle does, and every source byte stays in the
//! author's directory: scenarios and plugin code are exercised
//! only from materialized scratch copies.
//!
//! Each scenario runs twice from a fresh copy. Both turns go
//! through the same turn validation the protected check uses
//! (wire errors, undeclared rules, duplicate or missing runs,
//! coverage, timeout, host severity), the two results must
//! canonicalize identically, every declared rule must complete
//! in every turn, and the fixture tree is snapshotted around
//! each spawn: a file the plugin creates, modifies, or deletes
//! there fails the test. That observation covers the fixture
//! tree only; this is not a sandbox and cannot see, let alone
//! stop, I/O elsewhere.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use swe_model::RunStatus;
use swe_policy::scope::{glob_matches, validate_posix_path};
use swe_verifier::manifest::parse_manifest;
use swe_verifier::wire::{ChangedFile, ChangedStatus, PluginFileInfo, PluginResult};

use super::plugin_bundle::{
    BundleFile, BundleRule, PluginBundle, PluginBundleError, create_scratch_dir, materialize,
    resolve_arg,
};
use super::plugin_lifecycle::{
    DeclaredRule, build_context, declared_rule, evaluate_turn, expected_paths, lang_of,
    python_imports, sha256_hex,
};
use super::plugin_spawn::{TurnOutcome, spawn_turn};

/// The author-test verdict: `exit_code` 0 means every scenario
/// passed, 1 means the plugin failed an author check, and 2
/// means the test itself could not run (usage-side load failures
/// and spawn failures outrank author-check failures). `notes`
/// are informational lines for stdout; `diagnostics` are the
/// failure reasons, already carrying their stable codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginTestOutcome {
    pub exit_code: u8,
    pub notes: Vec<String>,
    pub diagnostics: Vec<String>,
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Scenario {
    label: String,
    green_rule: Option<String>,
    tree: BTreeMap<String, Vec<u8>>,
    changed: Vec<ChangedFile>,
}

/// Run the author test over the plugin directory at `dir`.
/// Never modifies anything under `dir`.
pub fn run_plugin_test(dir: &Path) -> PluginTestOutcome {
    let mut notes: Vec<String> = Vec::new();
    let mut diagnostics: Vec<String> = Vec::new();
    let mut failed_checks = false;
    let mut failed_setup = false;

    let setup_error = |err: PluginBundleError| PluginTestOutcome {
        exit_code: 2,
        notes: Vec::new(),
        diagnostics: vec![err.to_string()],
    };
    if !dir.is_dir() {
        return setup_error(PluginBundleError::new(
            "plugin-test-dir-invalid",
            Some(dir.display().to_string()),
            format!(
                "plugin directory {} is missing or not a directory",
                dir.display()
            ),
        ));
    }
    let scratch = match create_scratch_dir() {
        Ok(root) => Scratch(root),
        Err(err) => return setup_error(err),
    };
    let bundle = match load_local_plugin(dir, &scratch.0) {
        Ok(bundle) => bundle,
        Err(err) => return setup_error(err),
    };

    let mut declared_all: Vec<DeclaredRule> = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for rule in &bundle.rules {
        match declared_rule(&bundle, rule) {
            Ok(Some(rule_decl)) => {
                *counts.entry(rule_decl.namespaced.clone()).or_insert(0) += 1;
                declared_all.push(rule_decl);
            }
            Ok(None) => notes.push(format!(
                "note: plugin {} rule {} is not active; ignored",
                bundle.name, rule.repo_path
            )),
            Err(reason) => {
                failed_setup = true;
                diagnostics.push(reason);
            }
        }
    }
    let collided: BTreeSet<String> = counts
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(id, _)| id.clone())
        .collect();
    for id in &collided {
        failed_checks = true;
        diagnostics.push(format!(
            "plugin-id-collision: rule {id} is declared more than once in plugin {}",
            bundle.name
        ));
    }
    let declared: Vec<DeclaredRule> = declared_all
        .into_iter()
        .filter(|rule| !collided.contains(&rule.namespaced))
        .collect();
    if declared.is_empty() {
        if diagnostics.is_empty() {
            diagnostics.push(format!(
                "plugin-test-no-rules: plugin {} declares no active rules to test",
                bundle.name
            ));
        }
        return PluginTestOutcome {
            exit_code: if failed_setup { 2 } else { 1 },
            notes,
            diagnostics,
        };
    }

    let scenarios = match build_scenarios(dir, &declared) {
        Ok(scenarios) => scenarios,
        Err(err) => {
            diagnostics.push(err.to_string());
            return PluginTestOutcome {
                exit_code: 2,
                notes,
                diagnostics,
            };
        }
    };

    for (index, scenario) in scenarios.iter().enumerate() {
        let diagnostics_before = diagnostics.len();
        let scenario_setup_before = failed_setup;
        let mut canonicals: Vec<Option<String>> = Vec::new();
        for attempt in 1..=2usize {
            let repo_dir = scratch.0.join(format!("scenario-{index}-run{attempt}"));
            if let Err(err) = write_tree(&repo_dir, &scenario.tree) {
                diagnostics.push(err.to_string());
                failed_setup = true;
                break;
            }
            if let Err(err) = refresh_materialized(&bundle) {
                diagnostics.push(err.to_string());
                failed_setup = true;
                break;
            }
            let offered =
                offered_from_tree(&scenario.tree, &scenario.changed, &bundle.manifest.applies);
            let expected = expected_paths(&declared, &offered);
            let context = build_context(&repo_dir, "", &scenario.changed, &declared, &offered);
            let turn = spawn_turn(&bundle, &repo_dir, &context);
            let canonical = match &turn {
                TurnOutcome::Result { parsed, .. } => parsed.result.as_ref().map(canonical_result),
                _ => None,
            };
            let parts = evaluate_turn(&bundle, &declared, &expected, &offered, turn);
            let where_tag = format!("[scenario {} run {}]", scenario.label, attempt);
            for reason in &parts.reasons {
                if reason.starts_with("plugin-spawn-failed:") {
                    failed_setup = true;
                } else {
                    failed_checks = true;
                }
                diagnostics.push(format!("{reason} {where_tag}"));
            }
            for run in &parts.runs {
                if run.status != RunStatus::Completed {
                    failed_checks = true;
                    diagnostics.push(format!(
                        "plugin-run-incomplete: plugin {} rule {} is {:?}: {} {where_tag}",
                        bundle.name,
                        run.tool,
                        run.status,
                        run.reason.as_deref().unwrap_or_default()
                    ));
                }
            }
            if let Some(green_rule) = &scenario.green_rule
                && parts
                    .findings
                    .iter()
                    .any(|finding| &finding.rule_id == green_rule)
            {
                failed_checks = true;
                diagnostics.push(format!(
                    "plugin-fixture-green-finding: plugin {} rule {green_rule} fired on its green fixture {where_tag}",
                    bundle.name
                ));
            }
            for warning in &parts.warnings {
                notes.push(format!("warning: {warning} {where_tag}"));
            }
            match snapshot_dir(&repo_dir) {
                Ok(after) => {
                    let before = tree_snapshot(&scenario.tree);
                    let writes = snapshot_writes(&before, &after);
                    if !writes.is_empty() {
                        failed_checks = true;
                        diagnostics.push(format!(
                            "writes-file: plugin {} changed the fixture tree {where_tag}: {}",
                            bundle.name,
                            writes.join("; ")
                        ));
                    }
                }
                Err(err) => {
                    failed_setup = true;
                    diagnostics.push(err.to_string());
                }
            }
            canonicals.push(canonical);
        }
        if canonicals.len() == 2
            && let (Some(first), Some(second)) = (&canonicals[0], &canonicals[1])
            && first != second
        {
            failed_checks = true;
            diagnostics.push(format!(
                "plugin-nondeterministic: plugin {} produced different results across two identical runs [scenario {}]",
                bundle.name, scenario.label
            ));
        }
        if diagnostics.len() == diagnostics_before && failed_setup == scenario_setup_before {
            notes.push(format!(
                "ok: scenario {} (2 deterministic runs)",
                scenario.label
            ));
        }
    }

    let exit_code = if failed_setup {
        2
    } else if failed_checks {
        1
    } else {
        0
    };
    if exit_code == 0 {
        notes.push(format!(
            "plugin test passed: {} ({} declared rule(s), {} scenario(s) x 2 runs)",
            bundle.name,
            declared.len(),
            scenarios.len()
        ));
    }
    PluginTestOutcome {
        exit_code,
        notes,
        diagnostics,
    }
}

/// Load one plugin from a local directory: same manifest and
/// command-arg trust rules as the base-tree loader, but the
/// bytes come from `dir` and land under `scratch/plugin/`. The
/// manifest name is authoritative for the rule namespace; the
/// directory's own name is not required to match it, because an
/// author may point the command at any directory.
fn load_local_plugin(dir: &Path, scratch: &Path) -> Result<PluginBundle, PluginBundleError> {
    let manifest_fs = dir.join("plugin.toml");
    if !manifest_fs.is_file() {
        return Err(PluginBundleError::new(
            "plugin-missing",
            Some("plugin.toml".to_string()),
            format!("plugin directory {} holds no plugin.toml", dir.display()),
        ));
    }
    let manifest_bytes = fs::read(&manifest_fs).map_err(|err| {
        PluginBundleError::new(
            "plugin-unreadable",
            Some("plugin.toml".to_string()),
            format!("cannot read plugin.toml: {err}"),
        )
    })?;
    let manifest_text = String::from_utf8(manifest_bytes).map_err(|_| {
        PluginBundleError::new(
            "plugin-manifest-invalid",
            Some("plugin.toml".to_string()),
            "plugin.toml is not valid UTF-8".to_string(),
        )
    })?;
    let parsed = parse_manifest(&manifest_text);
    if parsed.has_errors() {
        let detail = parsed
            .diagnostics
            .iter()
            .filter(|diag| diag.is_error())
            .map(|diag| format!("{}: {}", diag.code, diag.message))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(PluginBundleError::new(
            "plugin-manifest-invalid",
            Some("plugin.toml".to_string()),
            format!("plugin.toml is invalid: {detail}"),
        ));
    }
    let manifest = parsed.manifest.ok_or_else(|| {
        PluginBundleError::new(
            "plugin-manifest-invalid",
            Some("plugin.toml".to_string()),
            "plugin.toml could not be parsed",
        )
    })?;

    let collected = collect_files(dir)?;
    let mut files: Vec<BundleFile> = Vec::with_capacity(collected.len());
    for entry in &collected {
        if validate_posix_path(&entry.rel).is_err() {
            return Err(PluginBundleError::new(
                "plugin-path-invalid",
                Some(entry.rel.clone()),
                format!("{:?} is not a normalized relative path", entry.rel),
            ));
        }
        let content = fs::read(&entry.path).map_err(|err| {
            PluginBundleError::new(
                "plugin-unreadable",
                Some(entry.rel.clone()),
                format!("cannot read {}: {err}", entry.rel),
            )
        })?;
        files.push(BundleFile {
            repo_path: entry.rel.clone(),
            plugin_rel: entry.rel.clone(),
            content,
            materialized: join_rel(&scratch.join("plugin"), &entry.rel),
            executable: entry.executable,
        });
    }
    files.sort_by(|left, right| left.repo_path.cmp(&right.repo_path));

    let mut rules: Vec<BundleRule> = Vec::with_capacity(manifest.rules.len());
    for rule in &manifest.rules {
        let Some(file) = files.iter().find(|file| &file.plugin_rel == rule) else {
            return Err(PluginBundleError::new(
                "plugin-missing",
                Some(rule.clone()),
                format!("declared rule {rule:?} is missing in the plugin directory"),
            ));
        };
        rules.push(BundleRule {
            repo_path: file.repo_path.clone(),
            plugin_rel: file.plugin_rel.clone(),
            content: file.content.clone(),
        });
    }

    let mut resolved_command: Vec<String> = Vec::with_capacity(manifest.command.len());
    for (position, arg) in manifest.command.iter().enumerate() {
        resolved_command.push(resolve_arg(&manifest.name, &files, arg, position)?);
    }

    let bundle = PluginBundle::from_parts(
        manifest.name.clone(),
        manifest.name.clone(),
        "plugin.toml".to_string(),
        manifest,
        files,
        rules,
        resolved_command,
    );
    refresh_materialized(&bundle)?;
    Ok(bundle)
}

fn refresh_materialized(bundle: &PluginBundle) -> Result<(), PluginBundleError> {
    for file in &bundle.files {
        materialize(file)?;
    }
    Ok(())
}

fn build_scenarios(
    dir: &Path,
    declared: &[DeclaredRule],
) -> Result<Vec<Scenario>, PluginBundleError> {
    let mut scenarios: Vec<Scenario> = Vec::new();
    for rule in declared {
        let fixtures = &rule.record.fixtures;
        let (Some(green), Some(red)) = (&fixtures.green, &fixtures.red) else {
            continue;
        };
        for rel in [green, red] {
            if validate_posix_path(rel).is_err() {
                return Err(PluginBundleError::new(
                    "plugin-fixture-invalid",
                    Some(rel.clone()),
                    format!(
                        "fixture path {rel:?} for rule {} is not a normalized relative path",
                        rule.record.id
                    ),
                ));
            }
        }
        let green_tree = read_tree(&dir.join(green), green)?;
        let red_tree = read_tree(&dir.join(red), red)?;
        let changed = diff_trees(&green_tree, &red_tree);
        scenarios.push(Scenario {
            label: format!("{}/green", rule.record.id),
            green_rule: Some(rule.namespaced.clone()),
            tree: green_tree,
            changed: Vec::new(),
        });
        scenarios.push(Scenario {
            label: format!("{}/red", rule.record.id),
            green_rule: None,
            changed,
            tree: red_tree,
        });
    }
    if scenarios.is_empty() {
        scenarios.push(Scenario {
            label: "empty".to_string(),
            green_rule: None,
            tree: BTreeMap::new(),
            changed: Vec::new(),
        });
    }
    Ok(scenarios)
}

fn diff_trees(
    green: &BTreeMap<String, Vec<u8>>,
    red: &BTreeMap<String, Vec<u8>>,
) -> Vec<ChangedFile> {
    let mut changed: Vec<ChangedFile> = Vec::new();
    for (path, content) in red {
        let status = match green.get(path) {
            None => ChangedStatus::Added,
            Some(before) if before != content => ChangedStatus::Modified,
            Some(_) => continue,
        };
        changed.push(ChangedFile {
            status,
            path: path.clone(),
            old_path: None,
        });
    }
    for path in green.keys() {
        if !red.contains_key(path) {
            changed.push(ChangedFile {
                status: ChangedStatus::Deleted,
                path: path.clone(),
                old_path: None,
            });
        }
    }
    changed.sort_by(|left, right| left.path.cmp(&right.path));
    changed
}

fn offered_from_tree(
    tree: &BTreeMap<String, Vec<u8>>,
    changed: &[ChangedFile],
    patterns: &[String],
) -> BTreeMap<String, PluginFileInfo> {
    let mut offered = BTreeMap::new();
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
        let Some(content) = tree.get(&file.path) else {
            continue;
        };
        let lang = lang_of(&file.path);
        offered.insert(
            file.path.clone(),
            PluginFileInfo {
                imports: if lang == "python" {
                    python_imports(content)
                } else {
                    Vec::new()
                },
                lang,
                size: content.len() as u64,
                hash: sha256_hex(content),
            },
        );
    }
    offered
}

fn canonical_result(result: &PluginResult) -> String {
    let mut normalized = result.clone();
    normalized
        .findings
        .sort_by_key(|finding| format!("{finding:?}"));
    for run in &mut normalized.runs {
        run.covered.sort();
    }
    normalized.runs.sort_by_key(|run| format!("{run:?}"));
    serde_json::to_string(&normalized).unwrap_or_default()
}

struct CollectedFile {
    rel: String,
    path: PathBuf,
    executable: bool,
}

/// Every regular file below `root`, sorted, with `.git` and
/// `__pycache__` directories skipped (they are never bundle or
/// fixture content). Symlinks and non-regular entries fail the
/// load closed, mirroring the base-tree loader.
fn collect_files(root: &Path) -> Result<Vec<CollectedFile>, PluginBundleError> {
    let mut out: Vec<CollectedFile> = Vec::new();
    collect_into(root, String::new(), &mut out)?;
    out.sort_by(|left, right| left.rel.cmp(&right.rel));
    Ok(out)
}

fn collect_into(
    dir: &Path,
    prefix: String,
    out: &mut Vec<CollectedFile>,
) -> Result<(), PluginBundleError> {
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)
        .and_then(|read| read.collect::<Result<Vec<_>, _>>())
        .map_err(|err| {
            PluginBundleError::new(
                "plugin-unreadable",
                Some(if prefix.is_empty() {
                    dir.display().to_string()
                } else {
                    prefix.clone()
                }),
                format!("cannot list {}: {err}", dir.display()),
            )
        })?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let file_type = entry.file_type().map_err(|err| {
            PluginBundleError::new(
                "plugin-unreadable",
                Some(rel.clone()),
                format!("cannot stat {rel:?}: {err}"),
            )
        })?;
        if file_type.is_symlink() {
            return Err(PluginBundleError::new(
                "plugin-nonregular",
                Some(rel.clone()),
                format!("{rel:?} is a symlink; the author test reads regular files only"),
            ));
        }
        if file_type.is_dir() {
            if name == ".git" || name == "__pycache__" {
                continue;
            }
            collect_into(&entry.path(), rel, out)?;
        } else if file_type.is_file() {
            out.push(CollectedFile {
                rel,
                path: entry.path(),
                executable: is_executable(&entry),
            });
        } else {
            return Err(PluginBundleError::new(
                "plugin-nonregular",
                Some(rel.clone()),
                format!("{rel:?} is not a regular file"),
            ));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn is_executable(entry: &fs::DirEntry) -> bool {
    use std::os::unix::fs::PermissionsExt;
    entry
        .metadata()
        .map(|meta| meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(_entry: &fs::DirEntry) -> bool {
    false
}

fn join_rel(root: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

fn read_tree(
    root: &Path,
    rel_display: &str,
) -> Result<BTreeMap<String, Vec<u8>>, PluginBundleError> {
    if !root.is_dir() {
        return Err(PluginBundleError::new(
            "plugin-fixture-missing",
            Some(rel_display.to_string()),
            format!("fixture tree {rel_display:?} is missing or not a directory"),
        ));
    }
    let collected = collect_files(root).map_err(|mut err| {
        if err.path.is_none() {
            err.path = Some(rel_display.to_string());
        }
        err
    })?;
    let mut tree: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for entry in &collected {
        let content = fs::read(&entry.path).map_err(|err| {
            PluginBundleError::new(
                "plugin-unreadable",
                Some(format!("{rel_display}/{}", entry.rel)),
                format!("cannot read fixture file {:?}: {err}", entry.rel),
            )
        })?;
        tree.insert(entry.rel.clone(), content);
    }
    Ok(tree)
}

fn write_tree(root: &Path, tree: &BTreeMap<String, Vec<u8>>) -> Result<(), PluginBundleError> {
    fs::create_dir_all(root).map_err(|err| {
        PluginBundleError::new(
            "plugin-scratch",
            None,
            format!("cannot create {}: {err}", root.display()),
        )
    })?;
    for (rel, content) in tree {
        let dest = join_rel(root, rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                PluginBundleError::new(
                    "plugin-scratch",
                    Some(rel.clone()),
                    format!("cannot create {}: {err}", parent.display()),
                )
            })?;
        }
        fs::write(&dest, content).map_err(|err| {
            PluginBundleError::new(
                "plugin-scratch",
                Some(rel.clone()),
                format!("cannot write {}: {err}", dest.display()),
            )
        })?;
    }
    Ok(())
}

fn tree_snapshot(tree: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, String> {
    tree.iter()
        .map(|(rel, content)| (rel.clone(), sha256_hex(content)))
        .collect()
}

/// Hash snapshot of every entry below `root`. Regular files map
/// to their content hash; symlinks and other non-regular entries
/// map to a kind marker so creating one still reads as a write.
fn snapshot_dir(root: &Path) -> Result<BTreeMap<String, String>, PluginBundleError> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    snapshot_into(root, String::new(), &mut out)?;
    Ok(out)
}

fn snapshot_into(
    dir: &Path,
    prefix: String,
    out: &mut BTreeMap<String, String>,
) -> Result<(), PluginBundleError> {
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)
        .and_then(|read| read.collect::<Result<Vec<_>, _>>())
        .map_err(|err| {
            PluginBundleError::new(
                "plugin-unreadable",
                Some(prefix.clone()),
                format!("cannot list {}: {err}", dir.display()),
            )
        })?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{}", entry.file_name().to_string_lossy())
        };
        let file_type = entry.file_type().map_err(|err| {
            PluginBundleError::new(
                "plugin-unreadable",
                Some(rel.clone()),
                format!("cannot stat {rel:?}: {err}"),
            )
        })?;
        if file_type.is_dir() {
            snapshot_into(&entry.path(), rel, out)?;
        } else if file_type.is_file() {
            let content = fs::read(entry.path()).map_err(|err| {
                PluginBundleError::new(
                    "plugin-unreadable",
                    Some(rel.clone()),
                    format!("cannot read {rel:?}: {err}"),
                )
            })?;
            out.insert(rel, sha256_hex(&content));
        } else if file_type.is_symlink() {
            out.insert(rel, "nonregular:symlink".to_string());
        } else {
            out.insert(rel, "nonregular:other".to_string());
        }
    }
    Ok(())
}

fn snapshot_writes(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut created: Vec<String> = Vec::new();
    let mut modified: Vec<String> = Vec::new();
    let mut deleted: Vec<String> = Vec::new();
    for (path, hash) in after {
        match before.get(path) {
            None => created.push(path.clone()),
            Some(old) if old != hash => modified.push(path.clone()),
            _ => {}
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            deleted.push(path.clone());
        }
    }
    let mut sections: Vec<String> = Vec::new();
    if !created.is_empty() {
        sections.push(format!("created {}", created.join(", ")));
    }
    if !modified.is_empty() {
        sections.push(format!("modified {}", modified.join(", ")));
    }
    if !deleted.is_empty() {
        sections.push(format!("deleted {}", deleted.join(", ")));
    }
    sections
}

#[cfg(test)]
#[path = "plugin_test_tests.rs"]
mod tests;
