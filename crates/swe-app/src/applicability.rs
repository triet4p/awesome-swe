//! Pure applicability selectors shared by protected checks and read-only
//! preview. These functions read only caller-supplied path sets and
//! boolean facts: they never touch Git, the filesystem, tools, or a
//! catalog authority. Execution and preview therefore derive target
//! and binding applicability from one meaning.

use std::collections::BTreeSet;

use swe_context::scope_diff::{ScopeDiff, ScopeStatus};
use swe_policy::scope::{glob_matches, validate_posix_path};
use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

/// Which base-catalog bindings are required for one checked pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BindingsApplicability {
    pub python_targets: bool,
    pub scope_requested: bool,
}

impl BindingsApplicability {
    pub fn new(python_targets: bool, scope_requested: bool) -> Self {
        Self {
            python_targets,
            scope_requested,
        }
    }

    /// Built-in broad-suppression predicate over changed Python lines.
    pub fn suppression(&self) -> bool {
        self.python_targets
    }

    /// Native Ruff pin and stale-suppression leg over changed Python files.
    pub fn pin(&self) -> bool {
        self.python_targets
    }

    /// File-budget ratchet over changed Python files.
    pub fn budget(&self) -> bool {
        self.python_targets
    }

    /// Approved-scope predicate, required only under an explicit request.
    pub fn scope(&self) -> bool {
        self.scope_requested
    }

    /// Verifier routing keys whose bindings this applicability requires.
    pub fn required_verifiers(&self) -> &'static [&'static str] {
        match (self.python_targets, self.scope_requested) {
            (true, true) => &[
                VERIFIER_SUPPRESSION,
                VERIFIER_PIN,
                VERIFIER_BUDGET,
                VERIFIER_SCOPE,
            ],
            (true, false) => &[VERIFIER_SUPPRESSION, VERIFIER_PIN, VERIFIER_BUDGET],
            (false, true) => &[VERIFIER_SCOPE],
            (false, false) => &[],
        }
    }
}

/// Changed Python target paths from a tree-to-tree diff. Only added,
/// modified, and type-changed regular `.py` paths qualify, matching the
/// execution changeset's `--diff-filter=AMT` selection.
pub fn python_targets_from_diff(diff: &ScopeDiff) -> Vec<String> {
    let paths: BTreeSet<String> = diff
        .entries()
        .filter(|entry| {
            matches!(
                entry.status,
                ScopeStatus::Added | ScopeStatus::Modified | ScopeStatus::TypeChanged
            )
        })
        .map(|entry| entry.path)
        .filter(|path| path.ends_with(".py") && validate_posix_path(path).is_ok())
        .map(ToOwned::to_owned)
        .collect();
    paths.into_iter().collect()
}

/// Whether one changed path is documentation-only. Source, manifest,
/// policy, lock, and workflow paths are never documentation-only.
pub fn is_docs_only_path(path: &str) -> bool {
    if validate_posix_path(path).is_err() {
        return false;
    }
    path.rsplit('/').next().is_some_and(|name| {
        name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "md" | "markdown" | "rst" | "adoc" | "txt"
            )
        })
    })
}

/// Whether a non-empty changed path set consists solely of documentation.
pub fn docs_only_change(paths: &[String]) -> bool {
    !paths.is_empty() && paths.iter().all(|path| is_docs_only_path(path))
}

/// Whether `path` falls inside `include` and outside `exclude` under
/// the project's portable POSIX glob matcher. Invalid paths match nothing.
pub fn path_applies(include: &[String], exclude: &[String], path: &str) -> bool {
    if validate_posix_path(path).is_err() {
        return false;
    }
    include.iter().any(|pattern| glob_matches(pattern, path))
        && !exclude.iter().any(|pattern| glob_matches(pattern, path))
}
