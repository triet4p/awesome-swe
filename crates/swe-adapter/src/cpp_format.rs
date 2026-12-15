//! Native clang-format checking for C++ sources.
//!
//! The probed `clang-format` from the verified toolchain runs
//! check-only (`--dry-run --Werror`) over the scope's affected
//! translation units, by argv only, with stdin closed. No run
//! passes `-i` and no file is ever written: the measured tree
//! keeps its exact bytes whether a file is clean or drifted.
//!
//! Style authority is explicit. The caller supplies one trusted
//! style file by absolute path — read from the trusted side of
//! the comparison, never discovered in the measured tree — and
//! every run passes it as `--style=file:<path>`. An explicit
//! style file replaces `.clang-format` discovery entirely, so a
//! similar config sitting beside the sources (even a broken
//! one) cannot change the effective style of the check. This
//! module never searches for a style file itself and never
//! falls back to one.
//!
//! Drift is classified from the tool's violation lines, not
//! from its raw exit code: a completed run whose violations
//! name the measured file is drift at that file's repo-relative
//! path; a completed silent run is clean. Anything else — a
//! missing or relative style path, an unreadable target, a
//! spawn failure, an unclassifiable diagnostic, an incomplete
//! scope, or an empty affected set — is `Incomplete` and never
//! reads as clean. Diagnostics measured before an incomplete
//! stop are retained as measurements, but no coverage is
//! credited for an incomplete evaluation. Formatting runs are
//! independent of compile configurations, so each affected
//! translation unit runs once and its diagnostic carries every
//! unit that requested it. This leg claims no rule binding and
//! no credit for suppression or graph conclusions.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::cpp_compile_db::CppCompileDatabase;
use crate::cpp_scope::{CppCompletedScope, CppScopeResolution, CppScopeStatus};
use crate::cpp_toolchain::CppToolchain;
use crate::ruff::snippet;

/// Completeness of one format evaluation over a scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CppFormatStatus {
    /// Every affected translation unit was classified clean or
    /// drifted under the trusted style.
    Complete,
    /// Some part of the scope could not be measured. The
    /// absence of diagnostics here proves nothing.
    Incomplete,
}

impl CppFormatStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Incomplete => "incomplete",
        }
    }
}

/// One drifted file in the measured scope: its repo-relative
/// path, the first violation's 1-based position, and every
/// affected unit that requested the translation unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppFormatDiagnostic {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub units: Vec<String>,
}

/// Result of one format evaluation. `diagnostics` holds the
/// drifts measured before any incomplete stop; `checked_paths`
/// holds every repo-relative path classified clean or drifted.
/// `completed_scopes` credits coverage only on `Complete`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppFormatEvaluation {
    pub status: CppFormatStatus,
    pub diagnostics: Vec<CppFormatDiagnostic>,
    pub checked_paths: Vec<String>,
    pub completed_scopes: Vec<CppCompletedScope>,
    pub reason: Option<String>,
}

impl CppFormatEvaluation {
    pub fn is_complete(&self) -> bool {
        self.status == CppFormatStatus::Complete
    }

    fn incomplete(
        reason: String,
        diagnostics: Vec<CppFormatDiagnostic>,
        checked_paths: Vec<String>,
    ) -> Self {
        Self {
            status: CppFormatStatus::Incomplete,
            diagnostics,
            checked_paths,
            completed_scopes: Vec::new(),
            reason: Some(reason),
        }
    }
}

/// Check every affected translation unit of `scope` with the
/// probed `clang-format` under the caller's trusted style file.
/// The database supplies the snapshot source root the scope's
/// repo-relative paths resolve under; compile contexts play no
/// part in formatting and are not consulted.
pub fn check_format(
    toolchain: &CppToolchain,
    database: &CppCompileDatabase,
    scope: &CppScopeResolution,
    trusted_style: &Path,
) -> CppFormatEvaluation {
    if scope.status == CppScopeStatus::Incomplete {
        return CppFormatEvaluation::incomplete(
            format!(
                "requested scope is incomplete: {}",
                scope
                    .reason
                    .clone()
                    .unwrap_or_else(|| "no reason recorded".to_string())
            ),
            Vec::new(),
            Vec::new(),
        );
    }
    if scope.affected_tus.is_empty() {
        return CppFormatEvaluation::incomplete(
            "no affected translation units to measure".to_string(),
            Vec::new(),
            Vec::new(),
        );
    }
    if !trusted_style.is_absolute() {
        return CppFormatEvaluation::incomplete(
            format!(
                "trusted style path '{}' is not absolute; style authority must not depend on the working directory",
                trusted_style.display()
            ),
            Vec::new(),
            Vec::new(),
        );
    }
    match fs::metadata(trusted_style) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return CppFormatEvaluation::incomplete(
                format!(
                    "trusted style path '{}' is not a file",
                    trusted_style.display()
                ),
                Vec::new(),
                Vec::new(),
            );
        }
        Err(err) => {
            return CppFormatEvaluation::incomplete(
                format!(
                    "trusted style '{}' cannot be read: {err}",
                    trusted_style.display()
                ),
                Vec::new(),
                Vec::new(),
            );
        }
    }

    // Each affected source runs once, however many units or
    // configurations requested it; the diagnostic keeps them all.
    let mut units_by_path: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for tu in &scope.affected_tus {
        units_by_path
            .entry(tu.source.clone())
            .or_default()
            .insert(tu.unit.clone());
        pairs.insert((tu.unit.clone(), tu.config_signature.clone()));
    }

    let root = database.source_root();
    let mut diagnostics: Vec<CppFormatDiagnostic> = Vec::new();
    let mut checked_paths: Vec<String> = Vec::new();
    for (source, units) in &units_by_path {
        let relative = match path_from_posix(source) {
            Some(path) => path,
            None => {
                return CppFormatEvaluation::incomplete(
                    format!("affected path '{source}' is not a normalized repo-relative path"),
                    diagnostics,
                    checked_paths,
                );
            }
        };
        let absolute = root.join(&relative);
        if !absolute.is_file() {
            return CppFormatEvaluation::incomplete(
                format!("affected file '{source}' cannot be measured in this snapshot"),
                diagnostics,
                checked_paths,
            );
        }
        let style_arg = format!("--style=file:{}", trusted_style.display());
        let spawned = Command::new(toolchain.clang_format_executable())
            .arg("--dry-run")
            .arg("--Werror")
            .arg(&style_arg)
            .arg("--")
            .arg(&absolute)
            .current_dir(root)
            .stdin(Stdio::null())
            .output();
        let output = match spawned {
            Ok(output) => output,
            Err(err) => {
                return CppFormatEvaluation::incomplete(
                    format!("could not start clang-format for '{source}': {err}"),
                    diagnostics,
                    checked_paths,
                );
            }
        };
        match classify_format_run(output.status.code(), &output.stderr, &absolute) {
            Ok(FormatClassification::Clean) => {}
            Ok(FormatClassification::Drift { line, column }) => {
                diagnostics.push(CppFormatDiagnostic {
                    path: source.clone(),
                    line,
                    column,
                    units: units.iter().cloned().collect(),
                });
            }
            Err(reason) => {
                return CppFormatEvaluation::incomplete(
                    format!("clang-format run for '{source}' could not be classified: {reason}"),
                    diagnostics,
                    checked_paths,
                );
            }
        }
        checked_paths.push(source.clone());
    }

    CppFormatEvaluation {
        status: CppFormatStatus::Complete,
        diagnostics,
        checked_paths,
        completed_scopes: pairs
            .into_iter()
            .map(|(unit, config_signature)| CppCompletedScope {
                unit,
                config_signature,
            })
            .collect(),
        reason: None,
    }
}

/// Outcome of classifying one finished `clang-format` run.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FormatClassification {
    Clean,
    Drift { line: u32, column: u32 },
}

/// The exact diagnostic suffix `--dry-run --Werror` emits for a
/// formatting violation.
const VIOLATION_SUFFIX: &str = " error: code should be clang-formatted [-Wclang-format-violations]";

/// Decide clean vs drift from one finished run's exit and
/// stderr. Pure, so exit/payload agreement is testable without
/// spawning anything. A silent exit 0 is clean; exit 1 whose
/// every diagnostic names the measured file as a formatting
/// violation is drift at the first violation; anything else is
/// unclassifiable rather than guessed.
fn classify_format_run(
    exit_code: Option<i32>,
    stderr: &[u8],
    expected_path: &Path,
) -> Result<FormatClassification, String> {
    let text = String::from_utf8_lossy(stderr);
    let prefix = format!("{}:", expected_path.display());
    let mut first: Option<(u32, u32)> = None;
    let mut other_error = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(&prefix)
            && let Some((line_no, column, suffix)) = parse_position(rest)
        {
            if suffix == VIOLATION_SUFFIX {
                if first.is_none() {
                    first = Some((line_no, column));
                }
            } else {
                other_error = true;
            }
            continue;
        }
        if line.contains(": error:") {
            other_error = true;
        }
    }
    match (exit_code, first, other_error) {
        (Some(0), None, false) if text.trim().is_empty() => Ok(FormatClassification::Clean),
        (Some(1), Some((line, column)), false) => Ok(FormatClassification::Drift { line, column }),
        _ => Err(format!("exit {exit_code:?} with output {}", snippet(&text))),
    }
}

/// Parse `<line>:<column>:<suffix>` following the file prefix.
fn parse_position(rest: &str) -> Option<(u32, u32, &str)> {
    let (line_text, rest) = rest.split_once(':')?;
    let (column_text, suffix) = rest.split_once(':')?;
    Some((line_text.parse().ok()?, column_text.parse().ok()?, suffix))
}

/// The repo-relative path as a filesystem path, rejecting any
/// spelling that could escape the snapshot root.
fn path_from_posix(rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') {
        return None;
    }
    let mut path = PathBuf::new();
    for segment in rel.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        path.push(segment);
    }
    Some(path)
}

#[cfg(test)]
#[path = "cpp_format_tests.rs"]
mod tests;
