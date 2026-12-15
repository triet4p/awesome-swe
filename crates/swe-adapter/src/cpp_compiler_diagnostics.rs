//! Native compiler diagnostics for C++ translation units.
//!
//! Every affected translation unit of the declared scope runs
//! under each compile context the scope requested for it: the
//! probed compiler stored in that validated context, with the
//! context's effective arguments and `-fsyntax-only` added last,
//! so the context's flags decide what compiles and no object or
//! preprocessed output is ever produced. A translation unit
//! requested under two configurations runs twice, once per
//! context, because defines or search paths that differ between
//! configurations can change whether the unit compiles at all.
//! Nothing is written and nothing is auto-fixed.
//!
//! Diagnostics are classified from the compiler's parsed
//! diagnostic lines, never from its raw exit code alone: a
//! completed run whose errors and warnings are all attributed
//! is complete, with those diagnostics as findings; anything
//! the output cannot explain — an exit with no matching error,
//! an error under a zero exit, a diagnostic outside the snapshot
//! source root, unreadable output, a context whose compiler is
//! not the probed executable, or an incomplete scope — is
//! `Incomplete` and never reads as clean. Supplementary `note:`
//! lines carry no finding of their own. Diagnostics measured
//! before an incomplete stop are retained as measurements, but
//! no coverage is credited for an incomplete evaluation. This
//! leg claims no rule binding and no credit for any other
//! native conclusion.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path};
use std::process::{Command, Stdio};

use crate::cpp_compile_db::{CppCompileDatabase, resolve_against, strip_verbatim};
use crate::cpp_scope::{CppAffectedTu, CppCompletedScope, CppScopeResolution, CppScopeStatus};
use crate::cpp_toolchain::CppToolchain;
use crate::ruff::snippet;

/// Completeness of one compiler evaluation over a scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CppCompilerStatus {
    /// Every requested context compiled and its diagnostics
    /// were classified, clean or not.
    Complete,
    /// Some part of the scope could not be measured. The
    /// absence of diagnostics here proves nothing.
    Incomplete,
}

impl CppCompilerStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Incomplete => "incomplete",
        }
    }
}

/// One compiler diagnostic in the measured scope: its reported
/// repo-relative path and 1-based position, the severity as
/// reported (`error`, `warning`, or `fatal error`), the message
/// without its trailing warning-group bracket, that bracket's
/// content when present, and every unit that requested the
/// translation unit under this configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppCompilerDiagnostic {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub severity: String,
    pub message: String,
    pub code: Option<String>,
    pub units: Vec<String>,
    pub config_signature: String,
}

/// Result of one compiler evaluation. `diagnostics` holds the
/// diagnostics measured before any incomplete stop;
/// `checked_tus` holds every requested translation unit whose
/// context run was classified. `completed_scopes` credits
/// coverage only on `Complete`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppCompilerEvaluation {
    pub status: CppCompilerStatus,
    pub diagnostics: Vec<CppCompilerDiagnostic>,
    pub checked_tus: Vec<CppAffectedTu>,
    pub completed_scopes: Vec<CppCompletedScope>,
    pub reason: Option<String>,
}

impl CppCompilerEvaluation {
    pub fn is_complete(&self) -> bool {
        self.status == CppCompilerStatus::Complete
    }

    fn incomplete(
        reason: String,
        diagnostics: Vec<CppCompilerDiagnostic>,
        checked_tus: Vec<CppAffectedTu>,
    ) -> Self {
        Self {
            status: CppCompilerStatus::Incomplete,
            diagnostics,
            checked_tus,
            completed_scopes: Vec::new(),
            reason: Some(reason),
        }
    }
}

/// One selected context with every unit that requested its
/// translation unit under its configuration.
struct Selected<'a> {
    ctx: &'a crate::cpp_compile_db::CompileContext,
    units: BTreeSet<String>,
}

/// Compile every requested context of `scope` with its stored
/// probed compiler. The database supplies the snapshot source
/// root reported paths attribute under and the compile context
/// each run replays.
pub fn check_compiler(
    toolchain: &CppToolchain,
    database: &CppCompileDatabase,
    scope: &CppScopeResolution,
) -> CppCompilerEvaluation {
    if scope.status == CppScopeStatus::Incomplete {
        return CppCompilerEvaluation::incomplete(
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
        return CppCompilerEvaluation::incomplete(
            "no affected translation units to measure".to_string(),
            Vec::new(),
            Vec::new(),
        );
    }
    let selected = match select_contexts(database, scope) {
        Ok(selected) => selected,
        Err(reason) => return CppCompilerEvaluation::incomplete(reason, Vec::new(), Vec::new()),
    };

    let root = database.source_root();
    let mut diagnostics: Vec<CppCompilerDiagnostic> = Vec::new();
    let mut checked_tus: Vec<CppAffectedTu> = Vec::new();
    for ((source, signature), selection) in &selected {
        let ctx = selection.ctx;
        if !ctx.source_file.is_file() {
            return CppCompilerEvaluation::incomplete(
                format!("translation unit '{source}' cannot be measured in this snapshot"),
                diagnostics,
                checked_tus,
            );
        }
        // The validated context stores the probed executable;
        // anything else is not the tool that was verified and
        // must not be spawned under this leg's authority.
        if ctx.compiler != *toolchain.clang_executable()
            && ctx.compiler != *toolchain.clangxx_executable()
        {
            return CppCompilerEvaluation::incomplete(
                format!(
                    "compile context for '{source}' does not name a probed compiler executable"
                ),
                diagnostics,
                checked_tus,
            );
        }
        let mut argv = ctx.downstream_arguments();
        argv.pop();
        argv.push(OsString::from("-fsyntax-only"));
        argv.push(OsString::from("-fdiagnostics-color=never"));
        argv.push(ctx.source_file.as_os_str().to_os_string());
        let spawned = Command::new(&argv[0])
            .args(&argv[1..])
            .current_dir(&ctx.directory)
            .stdin(Stdio::null())
            .output();
        let output = match spawned {
            Ok(output) => output,
            Err(err) => {
                return CppCompilerEvaluation::incomplete(
                    format!("could not start the probed compiler for '{source}': {err}"),
                    diagnostics,
                    checked_tus,
                );
            }
        };
        match classify_compiler_run(output.status.code(), &output.stderr, root, &ctx.directory) {
            Ok(raw) => {
                for diag in raw {
                    diagnostics.push(CppCompilerDiagnostic {
                        path: diag.path,
                        line: diag.line,
                        column: diag.column,
                        severity: diag.severity,
                        message: diag.message,
                        code: diag.code,
                        units: selection.units.iter().cloned().collect(),
                        config_signature: signature.clone(),
                    });
                }
            }
            Err(reason) => {
                return CppCompilerEvaluation::incomplete(
                    format!("compiler run for '{source}' could not be classified: {reason}"),
                    diagnostics,
                    checked_tus,
                );
            }
        }
        for unit in &selection.units {
            checked_tus.push(CppAffectedTu {
                source: source.clone(),
                unit: unit.clone(),
                config_signature: signature.clone(),
            });
        }
    }

    let pairs: BTreeSet<(String, String)> = scope
        .affected_tus
        .iter()
        .map(|tu| (tu.unit.clone(), tu.config_signature.clone()))
        .collect();
    CppCompilerEvaluation {
        status: CppCompilerStatus::Complete,
        diagnostics,
        checked_tus,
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

/// The context for every requested (source, configuration)
/// pair, in the database's order, with the requesting units
/// accumulated. A requested pair with no context in the
/// database is an error, never a silently smaller scope.
fn select_contexts<'a>(
    database: &'a CppCompileDatabase,
    scope: &CppScopeResolution,
) -> Result<BTreeMap<(String, String), Selected<'a>>, String> {
    let root = database.source_root();
    let mut selected: BTreeMap<(String, String), Selected<'a>> = BTreeMap::new();
    for tu in &scope.affected_tus {
        let key = (tu.source.clone(), tu.config_signature.clone());
        if !selected.contains_key(&key) {
            let ctx = database
                .entries()
                .iter()
                .find(|ctx| {
                    ctx.config_signature == tu.config_signature
                        && repo_relative(root, &ctx.source_file).as_deref()
                            == Some(tu.source.as_str())
                })
                .ok_or_else(|| {
                    format!(
                        "translation unit '{}' has no compile context ({}) in this snapshot",
                        tu.source, tu.config_signature
                    )
                })?;
            selected.insert(
                key.clone(),
                Selected {
                    ctx,
                    units: BTreeSet::new(),
                },
            );
        }
        selected
            .get_mut(&key)
            .expect("selected context just inserted")
            .units
            .insert(tu.unit.clone());
    }
    Ok(selected)
}

/// Outcome of classifying one finished compiler run.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawDiagnostic {
    path: String,
    line: u32,
    column: u32,
    severity: String,
    message: String,
    code: Option<String>,
}

/// Decide findings from one finished run's exit and stderr.
/// Pure, so exit/output agreement is testable without spawning
/// anything. A zero exit with no errors is complete (warnings
/// are findings); a failing exit needs at least one error or
/// fatal-error diagnostic to explain it; anything else —
/// including a diagnostic that cannot be attributed inside the
/// snapshot source root — is unclassifiable rather than guessed.
fn classify_compiler_run(
    exit_code: Option<i32>,
    stderr: &[u8],
    source_root: &Path,
    directory: &Path,
) -> Result<Vec<RawDiagnostic>, String> {
    let text = std::str::from_utf8(stderr)
        .map_err(|err| format!("compiler stderr is not valid UTF-8: {err}"))?;
    let mut diagnostics: Vec<RawDiagnostic> = Vec::new();
    for line in text.lines() {
        let Some((reported, line_no, column, severity, rest)) = parse_diagnostic_line(line) else {
            continue;
        };
        if severity == "note" {
            continue;
        }
        let Some(path) = attribute_path(&reported, source_root, directory) else {
            return Err(format!(
                "diagnostic at '{reported}' is outside the snapshot source root"
            ));
        };
        let (message, code) = split_code(rest);
        diagnostics.push(RawDiagnostic {
            path,
            line: line_no,
            column,
            severity: severity.to_string(),
            message,
            code,
        });
    }
    let has_error = diagnostics.iter().any(|diag| diag.severity != "warning");
    match (exit_code, has_error) {
        (Some(0), false) => Ok(diagnostics),
        (Some(1), true) => Ok(diagnostics),
        _ => Err(format!(
            "exit {exit_code:?} does not agree with {} diagnostic(s): {}",
            diagnostics.len(),
            snippet(text)
        )),
    }
}

/// Parse one `<path>:<line>:<column>: <severity>: <rest>` line.
/// Severity markers are tried in turn and the head before the
/// marker must end in two numeric fields, so excerpt lines the
/// compiler echoes (which can themselves contain `: error: `)
/// are never mistaken for diagnostics.
fn parse_diagnostic_line(line: &str) -> Option<(String, u32, u32, &'static str, &str)> {
    for severity in ["error", "warning", "fatal error", "note"] {
        let marker = format!(": {severity}: ");
        let Some(index) = line.find(&marker) else {
            continue;
        };
        let Some((path, line_no, column)) = split_head(&line[..index]) else {
            continue;
        };
        // Excerpt lines carry a ` | ` gutter before the echoed
        // source text; a head containing one is echoed source,
        // not a reported path, whatever else it contains.
        if path.contains(" | ") {
            continue;
        }
        return Some((
            path.to_string(),
            line_no,
            column,
            severity,
            &line[index + marker.len()..],
        ));
    }
    None
}

/// Split `<path>:<line>:<column>` off a header head from the
/// right, so a Windows drive colon in the path is preserved.
fn split_head(head: &str) -> Option<(&str, u32, u32)> {
    let (rest, column) = head.rsplit_once(':')?;
    let column: u32 = column.parse().ok()?;
    let (path, line_no) = rest.rsplit_once(':')?;
    let line_no: u32 = line_no.parse().ok()?;
    if path.is_empty() {
        return None;
    }
    Some((path, line_no, column))
}

/// Split a trailing `[-Wgroup]` bracket off a diagnostic
/// message. Only a bracket with no spaces inside counts as a
/// code; anything else stays part of the message.
fn split_code(message: &str) -> (String, Option<String>) {
    if let Some(rest) = message.strip_suffix(']')
        && let Some(index) = rest.rfind(" [")
    {
        let code = &rest[index + 2..];
        if !code.is_empty() && !code.contains([' ', '[', ']']) {
            return (rest[..index].trim_end().to_string(), Some(code.to_string()));
        }
    }
    (message.trim_end().to_string(), None)
}

/// The repo-relative POSIX path of a reported path, resolved
/// against the context directory when relative. A path that
/// lands outside the source root cannot be attributed and is
/// rejected, never guessed.
fn attribute_path(reported: &str, source_root: &Path, directory: &Path) -> Option<String> {
    let joined = resolve_against(directory, Path::new(reported));
    let absolute = fs::canonicalize(&joined)
        .map(strip_verbatim)
        .unwrap_or(joined);
    let relative = absolute.strip_prefix(source_root).ok()?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_string()),
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// The repo-relative POSIX form of an in-boundary source file.
fn repo_relative(source_root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(source_root).ok()?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_string()),
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

#[cfg(test)]
#[path = "cpp_compiler_diagnostics_tests.rs"]
mod tests;
