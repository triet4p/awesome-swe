//! Native `cargo metadata` resolution: package IDs, workspace
//! membership, and the crate dependency region for one snapshot.
//!
//! Cargo is resolved once from `PATH` (or taken as an already
//! verified executable), probed with `--version`, and that same
//! executable runs `cargo metadata --format-version 1 --offline`
//! by argv under the snapshot root: never a shell, never a
//! fallback after a version mismatch. A pinned entry point
//! requires the exact version token; the executable entry point
//! records the observed version for a caller-verified executable.
//!
//! Requested scope is the caller-declared profile (features plus
//! optional `--filter-platform`), built from the trusted Rust
//! floor declaration so this leaf needs no policy dependency.
//!
//! Crate dependency region only, never the module import graph;
//! failure kinds stay distinct from a valid small workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::ruff::{absolutize, normalize_snapshot_path, snippet};

/// Declared fixture profile: features (empty = Cargo defaults,
/// never all) and an optional target triple.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RustMetadataScope {
    pub features: Vec<String>,
    pub target: Option<String>,
}

impl RustMetadataScope {
    pub fn new(features: Vec<String>, target: Option<String>) -> Self {
        Self { features, target }
    }

    /// Build from a declared Rust floor's `features`/`target` parts.
    pub fn from_floor_parts(features: &[String], target: Option<&str>) -> Self {
        Self {
            features: features.to_vec(),
            target: target.map(str::to_string),
        }
    }

    /// Deterministic requested-scope tokens: `feature:<name>` per
    /// declared feature (or `features:cargo-default`), then
    /// `target:<triple>` or `target:any`.
    pub fn requested_tokens(&self) -> Vec<String> {
        let mut tokens: Vec<String> = self
            .declared_features()
            .iter()
            .map(|f| format!("feature:{f}"))
            .collect();
        if tokens.is_empty() {
            tokens.push("features:cargo-default".to_string());
        }
        tokens.push(match &self.target {
            Some(target) => format!("target:{target}"),
            None => "target:any".to_string(),
        });
        tokens
    }

    fn declared_features(&self) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        self.features
            .iter()
            .map(String::as_str)
            .filter(|f| seen.insert(*f))
            .collect()
    }

    fn validate(&self) -> Result<(), String> {
        for feature in self.declared_features() {
            if !is_feature_name(feature) {
                return Err(format!("invalid Cargo feature name '{feature}'"));
            }
        }
        if let Some(target) = &self.target
            && !is_target_triple(target)
        {
            return Err(format!("invalid rustc target triple '{target}'"));
        }
        Ok(())
    }
}

fn is_feature_name(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(f) if f.is_ascii_alphanumeric() || f == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn is_target_triple(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.contains('-')
        && value.split('-').all(|part| !part.is_empty())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Outcome of one metadata run. The failure variants stay distinct
/// so callers never read a broken resolution as a small workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RustMetadataRunStatus {
    /// Exit 0, payload valid and consistent.
    Completed,
    /// No executable on the given `PATH`, or it vanished pre-probe.
    MissingTool,
    /// `--version` failed or differed from the pin.
    VersionMismatch,
    /// Cargo exited nonzero; any payload is not trusted.
    NonzeroExit,
    /// Exit 0 but payload is not complete format-version-1 JSON.
    Malformed,
    /// Bad profile, no resolve graph, wrong root, or outside member.
    UnknownScope,
    /// Spawn failure, empty pin, or termination without exit code.
    Failed,
}

impl RustMetadataRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::MissingTool => "missing_tool",
            Self::VersionMismatch => "version_mismatch",
            Self::NonzeroExit => "nonzero_exit",
            Self::Malformed => "malformed",
            Self::UnknownScope => "unknown_scope",
            Self::Failed => "failed",
        }
    }
}

/// One resolved package (`id` verbatim). `manifest_path` is
/// snapshot-relative POSIX, or `None` outside the snapshot
/// (registry/git deps); members always carry `Some` when done.
/// `features`/`dependencies` are the resolve graph under the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustPackage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub manifest_path: Option<String>,
    pub is_workspace_member: bool,
    pub features: Vec<String>,
    pub dependencies: Vec<String>,
}

/// The resolved package graph of one completed run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustWorkspace {
    pub member_ids: Vec<String>,
    pub packages: Vec<RustPackage>,
    pub covered_manifests: Vec<String>,
}

impl RustWorkspace {
    pub fn package_by_id(&self, id: &str) -> Option<&RustPackage> {
        self.packages.iter().find(|p| p.id == id)
    }

    pub fn package_by_manifest_path(&self, manifest_path: &str) -> Option<&RustPackage> {
        self.packages
            .iter()
            .find(|p| p.manifest_path.as_deref() == Some(manifest_path))
    }

    /// Seeds plus transitive dependents, by package ID. Unmatched
    /// inputs are reported in `unresolved`, never dropped.
    pub fn impact_for_package_ids(&self, package_ids: &[&str]) -> RustImpact {
        let (seeds, unresolved) = self.seed_ids(package_ids, false);
        self.impact(seeds, unresolved)
    }

    /// Same impact, seeded by snapshot-relative manifest paths.
    pub fn impact_for_manifest_paths(&self, manifest_paths: &[&str]) -> RustImpact {
        let (seeds, unresolved) = self.seed_ids(manifest_paths, true);
        self.impact(seeds, unresolved)
    }

    fn seed_ids(&self, inputs: &[&str], paths: bool) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut seeds = BTreeSet::new();
        let mut unresolved = BTreeSet::new();
        for input in inputs {
            let found = if paths {
                self.package_by_manifest_path(input).map(|p| p.id.clone())
            } else {
                self.package_by_id(input).map(|p| p.id.clone())
            };
            match found {
                Some(id) => {
                    seeds.insert(id);
                }
                None => {
                    unresolved.insert((*input).to_string());
                }
            }
        }
        (seeds, unresolved)
    }

    fn impact(&self, seeds: BTreeSet<String>, unresolved: BTreeSet<String>) -> RustImpact {
        let mut dependents: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for package in &self.packages {
            for dependency in &package.dependencies {
                dependents
                    .entry(dependency.as_str())
                    .or_default()
                    .insert(package.id.as_str());
            }
        }
        let mut affected = seeds.clone();
        let mut stack: Vec<String> = seeds.iter().cloned().collect();
        while let Some(id) = stack.pop() {
            if let Some(next) = dependents.get(id.as_str()) {
                for dependent in next {
                    if affected.insert((*dependent).to_string()) {
                        stack.push((*dependent).to_string());
                    }
                }
            }
        }
        let affected_members = affected
            .iter()
            .filter_map(|id| self.package_by_id(id))
            .filter(|p| p.is_workspace_member)
            .filter_map(|p| p.manifest_path.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        RustImpact {
            affected: affected.into_iter().collect(),
            seeds: seeds.into_iter().collect(),
            affected_members,
            unresolved: unresolved.into_iter().collect(),
        }
    }
}

/// Crate region affected by changed packages and their dependents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustImpact {
    pub seeds: Vec<String>,
    pub affected: Vec<String>,
    pub affected_members: Vec<String>,
    pub unresolved: Vec<String>,
}

/// Result of one run. `workspace`/`covered` exist only on
/// `Completed`; `requested` always states the scope asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustMetadataRun {
    pub status: RustMetadataRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    pub requested: Vec<String>,
    pub covered: Vec<String>,
    pub workspace: Option<RustWorkspace>,
    pub reason: Option<String>,
}

impl RustMetadataRun {
    pub fn is_completed(&self) -> bool {
        self.status == RustMetadataRunStatus::Completed
    }
}

fn failed_run(
    status: RustMetadataRunStatus,
    version: Option<String>,
    requested: Vec<String>,
    reason: String,
) -> RustMetadataRun {
    RustMetadataRun {
        status,
        version,
        native_exit: None,
        requested,
        covered: Vec::new(),
        workspace: None,
        reason: Some(reason),
    }
}

/// Resolve Cargo from the process `PATH`, probe it against
/// `expected_version`, and run metadata under `snapshot_root`.
pub fn run(
    snapshot_root: &Path,
    scope: &RustMetadataScope,
    expected_version: &str,
) -> RustMetadataRun {
    let entries: Vec<PathBuf> = env::var_os("PATH")
        .map(|v| env::split_paths(&v).collect())
        .unwrap_or_default();
    run_with_path_entries(&entries, expected_version, snapshot_root, scope)
}

/// [`run`] over explicit `PATH` entries. The first Cargo candidate
/// is probed once; a mismatch never retries another candidate.
pub fn run_with_path_entries(
    entries: &[PathBuf],
    expected_version: &str,
    snapshot_root: &Path,
    scope: &RustMetadataScope,
) -> RustMetadataRun {
    let requested = scope.requested_tokens();
    if let Some(run) = scope_failure(scope, requested.clone()) {
        return run;
    }
    if expected_version.trim().is_empty() {
        return failed_run(
            RustMetadataRunStatus::Failed,
            None,
            requested,
            "expected Cargo version is empty; a metadata run needs a pinned version".to_string(),
        );
    }
    let Some(executable) = resolve_in(entries) else {
        return failed_run(
            RustMetadataRunStatus::MissingTool,
            None,
            requested,
            format!(
                "pinned Cargo {expected_version} not found on PATH ({}); install it",
                executable_name()
            ),
        );
    };
    run_core(
        &executable,
        Some(expected_version),
        snapshot_root,
        scope,
        requested,
    )
}

/// Run with an already-verified executable: still probe-probed to
/// record the observed version, but never re-pinned or replaced.
pub fn run_with_executable(
    executable: &Path,
    snapshot_root: &Path,
    scope: &RustMetadataScope,
) -> RustMetadataRun {
    let requested = scope.requested_tokens();
    if let Some(run) = scope_failure(scope, requested.clone()) {
        return run;
    }
    run_core(executable, None, snapshot_root, scope, requested)
}

fn scope_failure(scope: &RustMetadataScope, requested: Vec<String>) -> Option<RustMetadataRun> {
    scope.validate().err().map(|reason| {
        failed_run(
            RustMetadataRunStatus::UnknownScope,
            None,
            requested,
            format!("invalid requested Rust scope: {reason}"),
        )
    })
}

fn run_core(
    executable: &Path,
    expected: Option<&str>,
    snapshot_root: &Path,
    scope: &RustMetadataScope,
    requested: Vec<String>,
) -> RustMetadataRun {
    let version = match probe_executable(executable, expected) {
        Ok(version) => version,
        Err(f) => return failed_run(f.status, f.observed, requested, f.reason),
    };
    execute_metadata(executable, version, snapshot_root, scope, requested)
}

pub(crate) fn executable_name() -> &'static str {
    if cfg!(windows) { "cargo.exe" } else { "cargo" }
}

/// First `<entry>/<executable>` that is a regular file, absolutized.
pub(crate) fn resolve_in(entries: &[PathBuf]) -> Option<PathBuf> {
    for entry in entries {
        let candidate = entry.join(executable_name());
        if !candidate.is_file() {
            continue;
        }
        if candidate.is_absolute() {
            return Some(candidate);
        }
        if let Ok(absolute) = fs::canonicalize(&candidate) {
            return Some(absolute);
        }
        if let Ok(cwd) = env::current_dir() {
            return Some(cwd.join(&candidate));
        }
        return Some(candidate);
    }
    None
}

#[derive(Debug)]
struct ProbeFailure {
    status: RustMetadataRunStatus,
    observed: Option<String>,
    reason: String,
}

fn probe_executable(executable: &Path, expected: Option<&str>) -> Result<String, ProbeFailure> {
    let fail = |status, observed, reason| ProbeFailure {
        status,
        observed,
        reason,
    };
    let output = match Command::new(executable)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
    {
        Ok(output) => output,
        Err(err) => {
            let status = if err.kind() == io::ErrorKind::NotFound {
                RustMetadataRunStatus::MissingTool
            } else {
                RustMetadataRunStatus::Failed
            };
            let reason = format!("could not start Cargo at {}: {err}", executable.display());
            return Err(fail(status, None, reason));
        }
    };
    let bad_status = expected.map_or(RustMetadataRunStatus::Failed, |_| {
        RustMetadataRunStatus::VersionMismatch
    });
    let text = String::from_utf8_lossy(&output.stdout);
    let err_text = snippet(&String::from_utf8_lossy(&output.stderr));
    if output.status.code() != Some(0) {
        return Err(fail(
            bad_status,
            parse_version_output(&text),
            format!(
                "Cargo --version did not succeed (exit {:?}); stdout: {}; stderr: {err_text}",
                output.status.code(),
                snippet(&text)
            ),
        ));
    }
    let Some(observed) = parse_version_output(&text) else {
        return Err(fail(
            bad_status,
            None,
            format!(
                "could not read a Cargo version from --version output; stdout: {}; \
                 stderr: {err_text}",
                snippet(&text)
            ),
        ));
    };
    if let Some(expected) = expected
        && observed != expected
    {
        return Err(fail(
            RustMetadataRunStatus::VersionMismatch,
            Some(observed.clone()),
            format!(
                "Cargo version {observed} on PATH does not match pinned version \
                 {expected}; install Cargo {expected} from the trusted toolchain"
            ),
        ));
    }
    Ok(observed)
}

fn parse_version_output(text: &str) -> Option<String> {
    let mut tokens = text.lines().next()?.split_whitespace();
    (tokens.next()? == "cargo").then(|| tokens.next().map(ToString::to_string))?
}

fn execute_metadata(
    executable: &Path,
    version: String,
    snapshot_root: &Path,
    scope: &RustMetadataScope,
    requested: Vec<String>,
) -> RustMetadataRun {
    let root = absolutize(snapshot_root);
    let mut command = Command::new(executable);
    command
        .arg("metadata")
        .arg("--format-version")
        .arg("1")
        .arg("--offline")
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"));
    let features = scope.declared_features();
    if !features.is_empty() {
        command.arg("--features").arg(features.join(","));
    }
    if let Some(target) = &scope.target {
        command.arg("--filter-platform").arg(target);
    }
    match command.current_dir(&root).stdin(Stdio::null()).output() {
        Ok(output) => evaluate_output(
            output.status.code(),
            &output.stdout,
            &output.stderr,
            &root,
            requested,
            version,
        ),
        Err(err) => failed_run(
            RustMetadataRunStatus::Failed,
            Some(version),
            requested,
            format!("could not start Cargo metadata: {err}"),
        ),
    }
}

/// Pure exit/payload classification, testable without spawning.
fn evaluate_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    requested: Vec<String>,
    version: String,
) -> RustMetadataRun {
    let err_text = snippet(&String::from_utf8_lossy(stderr));
    let fail = |status, native_exit, reason: String| RustMetadataRun {
        status,
        version: Some(version.clone()),
        native_exit,
        requested: requested.clone(),
        covered: Vec::new(),
        workspace: None,
        reason: Some(reason),
    };
    if exit_code != Some(0) {
        let (status, reason) = match exit_code {
            Some(other) => (
                RustMetadataRunStatus::NonzeroExit,
                format!("Cargo metadata exited {other}; stderr: {err_text}"),
            ),
            _ => (
                RustMetadataRunStatus::Failed,
                format!("Cargo metadata gave no exit code; stderr: {err_text}"),
            ),
        };
        return fail(status, exit_code, reason);
    }
    let payload: MetadataPayload = match serde_json::from_slice(stdout) {
        Ok(payload) => payload,
        Err(err) => {
            return fail(
                RustMetadataRunStatus::Malformed,
                Some(0),
                format!(
                    "Cargo metadata exit 0 with invalid JSON payload: {err}; stderr: {err_text}"
                ),
            );
        }
    };
    match build_workspace(&payload, snapshot_root) {
        Ok(workspace) => RustMetadataRun {
            status: RustMetadataRunStatus::Completed,
            covered: workspace.covered_manifests.clone(),
            workspace: Some(workspace),
            version: Some(version),
            native_exit: Some(0),
            requested,
            reason: None,
        },
        Err(f) => fail(f.status, Some(0), f.reason),
    }
}

#[derive(Debug)]
struct BuildFailure {
    status: RustMetadataRunStatus,
    reason: String,
}

fn malformed(reason: impl Into<String>) -> BuildFailure {
    BuildFailure {
        status: RustMetadataRunStatus::Malformed,
        reason: reason.into(),
    }
}

fn unknown_scope(reason: impl Into<String>) -> BuildFailure {
    BuildFailure {
        status: RustMetadataRunStatus::UnknownScope,
        reason: reason.into(),
    }
}

/// Format-version-1 payload shape. Unknown Cargo fields are
/// ignored; missing or mistyped required fields fail decoding.
#[derive(Debug, Deserialize)]
struct MetadataPayload {
    version: u64,
    packages: Vec<PayloadPackage>,
    workspace_members: Vec<String>,
    workspace_root: String,
    resolve: Option<PayloadResolve>,
}

#[derive(Debug, Deserialize)]
struct PayloadPackage {
    id: String,
    name: String,
    version: String,
    manifest_path: String,
}

#[derive(Debug, Deserialize)]
struct PayloadResolve {
    nodes: Vec<PayloadNode>,
}

#[derive(Debug, Deserialize)]
struct PayloadNode {
    id: String,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

fn root_key(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn roots_match(workspace_root: &str, snapshot_root: &Path) -> bool {
    if root_key(workspace_root) == root_key(&snapshot_root.to_string_lossy()) {
        return true;
    }
    matches!(
        (fs::canonicalize(workspace_root), fs::canonicalize(snapshot_root)),
        (Ok(a), Ok(b)) if root_key(&a.to_string_lossy()) == root_key(&b.to_string_lossy())
    )
}

/// Shape/consistency violations are malformed; a well-formed
/// payload unplaceable under the snapshot is unknown scope.
fn build_workspace(
    payload: &MetadataPayload,
    snapshot_root: &Path,
) -> Result<RustWorkspace, BuildFailure> {
    if payload.version != 1 {
        return Err(malformed(
            "cargo metadata payload has no format version 1 marker",
        ));
    }
    if payload.packages.is_empty() {
        return Err(malformed("cargo metadata payload lists no packages"));
    }
    let mut raw_by_id: BTreeMap<String, &PayloadPackage> = BTreeMap::new();
    for raw in &payload.packages {
        if [
            raw.id.as_str(),
            raw.name.as_str(),
            raw.version.as_str(),
            raw.manifest_path.as_str(),
        ]
        .iter()
        .any(|field| field.is_empty())
        {
            return Err(malformed("cargo metadata package entry has an empty field"));
        }
        if raw_by_id.insert(raw.id.clone(), raw).is_some() {
            return Err(malformed("cargo metadata payload repeats a package id"));
        }
    }
    if payload.workspace_members.is_empty() {
        return Err(malformed(
            "cargo metadata payload lists no workspace members",
        ));
    }
    let mut member_ids = BTreeSet::new();
    for id in &payload.workspace_members {
        if !raw_by_id.contains_key(id) {
            return Err(malformed(format!(
                "workspace member '{id}' is not among the packages"
            )));
        }
        if !member_ids.insert(id.clone()) {
            return Err(malformed(format!(
                "cargo metadata payload repeats member '{id}'"
            )));
        }
    }
    let workspace_root = &payload.workspace_root;
    if !roots_match(&workspace_root, snapshot_root) {
        return Err(unknown_scope(format!(
            "cargo metadata workspace root '{workspace_root}' is not the snapshot \
             root '{}'; the requested scope is unknown",
            snapshot_root.display()
        )));
    }
    let Some(resolve) = &payload.resolve else {
        return Err(unknown_scope(
            "cargo metadata returned no resolve graph; dependency scope is unknown",
        ));
    };
    let mut node_by_id: BTreeMap<String, &PayloadNode> = BTreeMap::new();
    for node in &resolve.nodes {
        if node.id.is_empty() || !raw_by_id.contains_key(&node.id) {
            return Err(malformed(format!(
                "cargo metadata resolve node '{}' is not among the packages",
                node.id
            )));
        }
        for dependency in &node.dependencies {
            if !raw_by_id.contains_key(dependency) {
                return Err(malformed(format!(
                    "resolve node '{}': dependency '{dependency}' is not a package",
                    node.id
                )));
            }
        }
        if node_by_id.insert(node.id.clone(), node).is_some() {
            return Err(malformed(format!(
                "cargo metadata resolve repeats node '{}'",
                node.id
            )));
        }
    }
    for id in raw_by_id.keys() {
        if !node_by_id.contains_key(id) {
            return Err(malformed(format!(
                "cargo metadata resolve graph omits package '{id}'"
            )));
        }
    }
    let mut packages = Vec::new();
    let mut covered = BTreeSet::new();
    for raw in raw_by_id.values() {
        let is_member = member_ids.contains(&raw.id);
        let manifest_path = normalize_snapshot_path(&raw.manifest_path, snapshot_root);
        if is_member && manifest_path.is_none() {
            return Err(unknown_scope(format!(
                "workspace member '{}' manifest '{}' lies outside the snapshot root",
                raw.id, raw.manifest_path
            )));
        }
        if is_member && let Some(relative) = &manifest_path {
            covered.insert(relative.clone());
        }
        let Some(node) = node_by_id.get(&raw.id) else {
            return Err(malformed(format!(
                "cargo metadata resolve graph omits package '{}'",
                raw.id
            )));
        };
        packages.push(RustPackage {
            id: raw.id.clone(),
            name: raw.name.clone(),
            version: raw.version.clone(),
            manifest_path,
            is_workspace_member: is_member,
            features: node
                .features
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            dependencies: node
                .dependencies
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
        });
    }
    Ok(RustWorkspace {
        member_ids: member_ids.into_iter().collect(),
        packages,
        covered_manifests: covered.into_iter().collect(),
    })
}

#[cfg(test)]
#[path = "rust_metadata_tests.rs"]
mod tests;
