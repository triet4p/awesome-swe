//! Native clang-tidy diagnostics for C++ translation units.
//!
//! Every affected translation unit of the declared scope runs
//! under each compile context the scope requested for it: the
//! probed `clang-tidy` replays the context's effective compiler
//! arguments after `--`, so the check runs under the same
//! defines, search paths, and language standard the build
//! used. The caller supplies one trusted configuration file by
//! absolute path — read from the trusted side of the
//! comparison, never discovered in the measured tree — and
//! every run passes it as `--config-file=<path>`, which
//! replaces `.clang-tidy` discovery entirely, so a similar
//! config sitting beside the sources (even a broken one)
//! cannot change the effective checks. This module never
//! searches for a configuration itself and never falls back to
//! one. No run passes a fix flag: the measured tree keeps its
//! exact bytes whether a file is clean or flagged.
//!
//! Findings are classified from the tool's parsed diagnostic
//! lines on stdout, never from its raw exit code alone. The
//! compiler diagnostics clang-tidy re-emits carry a
//! `clang-diagnostic-*` check name; those belong to the
//! compiler leg and are not tidy findings here, except that a
//! frontend error means the checks never ran on that unit and
//! makes the evaluation incomplete. A completed run is
//! complete when its exit agrees with its tidy findings —
//! zero with warnings only, failing only with a
//! warnings-as-errors finding (or an ignored promoted
//! frontend warning) to explain it — and anything else, a
//! failing exit with nothing to explain it, an error finding
//! under a zero exit, a finding outside the snapshot source
//! root, unreadable output, or an incomplete scope, is
//! `Incomplete` and never reads as clean. Header findings
//! appear only when the trusted configuration's own header
//! filter admits them; this leg sets no filter of its own.
//! Diagnostics measured before an incomplete stop are retained
//! as measurements, but no coverage is credited for an
//! incomplete evaluation. This leg is independent of the
//! compiler leg: a unit the compiler accepts can still be
//! flagged here, and a compiler warning this leg re-emits does
//! not become a tidy finding.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};
use std::process::{Command, Stdio};

use crate::cpp_compile_db::{CppCompileDatabase, resolve_against, strip_verbatim};
use crate::cpp_scope::{CppAffectedTu, CppCompletedScope, CppScopeResolution, CppScopeStatus};
use crate::cpp_toolchain::CppToolchain;
use crate::ruff::snippet;

/// Completeness of one clang-tidy evaluation over a scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CppTidyStatus {
    /// Every requested context ran clang-tidy and its findings
    /// were classified, flagged or not.
    Complete,
    /// Some part of the scope could not be measured. The
    /// absence of findings here proves nothing.
    Incomplete,
}

impl CppTidyStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Incomplete => "incomplete",
        }
    }
}

/// One clang-tidy finding in the measured scope: its reported
/// repo-relative path and 1-based position, the severity
/// (`warning`, or `error` when the trusted configuration
/// promotes the check), the message without its trailing
/// check bracket, the check name without any
/// warnings-as-errors suffix, and every unit that requested
/// the translation unit under this configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppTidyDiagnostic {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub severity: String,
    pub message: String,
    pub check: String,
    pub units: Vec<String>,
    pub config_signature: String,
}

/// Result of one clang-tidy evaluation. `diagnostics` holds
/// the findings measured before any incomplete stop;
/// `checked_tus` holds every requested translation unit whose
/// context run was classified. `completed_scopes` credits
/// coverage only on `Complete`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppTidyEvaluation {
    pub status: CppTidyStatus,
    pub diagnostics: Vec<CppTidyDiagnostic>,
    pub checked_tus: Vec<CppAffectedTu>,
    pub completed_scopes: Vec<CppCompletedScope>,
    pub reason: Option<String>,
}

impl CppTidyEvaluation {
    pub fn is_complete(&self) -> bool {
        self.status == CppTidyStatus::Complete
    }

    fn incomplete(
        reason: String,
        diagnostics: Vec<CppTidyDiagnostic>,
        checked_tus: Vec<CppAffectedTu>,
    ) -> Self {
        Self {
            status: CppTidyStatus::Incomplete,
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

/// Run clang-tidy over every requested context of `scope`
/// under the caller's trusted configuration file. The database
/// supplies the snapshot source root findings attribute under
/// and the compile context each run replays.
pub fn check_tidy(
    toolchain: &CppToolchain,
    database: &CppCompileDatabase,
    scope: &CppScopeResolution,
    trusted_config: &Path,
) -> CppTidyEvaluation {
    if scope.status == CppScopeStatus::Incomplete {
        return CppTidyEvaluation::incomplete(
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
        return CppTidyEvaluation::incomplete(
            "no affected translation units to measure".to_string(),
            Vec::new(),
            Vec::new(),
        );
    }
    if !trusted_config.is_absolute() {
        return CppTidyEvaluation::incomplete(
            format!(
                "trusted configuration path '{}' is not absolute; check authority must not depend on the working directory",
                trusted_config.display()
            ),
            Vec::new(),
            Vec::new(),
        );
    }
    match fs::metadata(trusted_config) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return CppTidyEvaluation::incomplete(
                format!(
                    "trusted configuration path '{}' is not a file",
                    trusted_config.display()
                ),
                Vec::new(),
                Vec::new(),
            );
        }
        Err(err) => {
            return CppTidyEvaluation::incomplete(
                format!(
                    "trusted configuration '{}' cannot be read: {err}",
                    trusted_config.display()
                ),
                Vec::new(),
                Vec::new(),
            );
        }
    }
    let selected = match select_contexts(database, scope) {
        Ok(selected) => selected,
        Err(reason) => return CppTidyEvaluation::incomplete(reason, Vec::new(), Vec::new()),
    };

    let root = database.source_root();
    let config_arg = format!("--config-file={}", trusted_config.display());
    let mut diagnostics: Vec<CppTidyDiagnostic> = Vec::new();
    let mut checked_tus: Vec<CppAffectedTu> = Vec::new();
    for ((source, signature), selection) in &selected {
        let ctx = selection.ctx;
        if !ctx.source_file.is_file() {
            return CppTidyEvaluation::incomplete(
                format!("translation unit '{source}' cannot be measured in this snapshot"),
                diagnostics,
                checked_tus,
            );
        }
        let spawned = Command::new(toolchain.clang_tidy_executable())
            .arg("--quiet")
            .arg(&config_arg)
            .arg(&ctx.source_file)
            .arg("--")
            .args(&ctx.arguments)
            .arg("-fsyntax-only")
            .arg("-fdiagnostics-color=never")
            .current_dir(&ctx.directory)
            .stdin(Stdio::null())
            .output();
        let output = match spawned {
            Ok(output) => output,
            Err(err) => {
                return CppTidyEvaluation::incomplete(
                    format!("could not start clang-tidy for '{source}': {err}"),
                    diagnostics,
                    checked_tus,
                );
            }
        };
        match classify_tidy_run(
            output.status.code(),
            &output.stdout,
            &output.stderr,
            root,
            &ctx.directory,
        ) {
            Ok(raw) => {
                for diag in raw {
                    diagnostics.push(CppTidyDiagnostic {
                        path: diag.path,
                        line: diag.line,
                        column: diag.column,
                        severity: diag.severity,
                        message: diag.message,
                        check: diag.check,
                        units: selection.units.iter().cloned().collect(),
                        config_signature: signature.clone(),
                    });
                }
            }
            Err(reason) => {
                return CppTidyEvaluation::incomplete(
                    format!("clang-tidy run for '{source}' could not be classified: {reason}"),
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
    CppTidyEvaluation {
        status: CppTidyStatus::Complete,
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

/// The check name clang-tidy gives a frontend error it
/// re-emits; seeing it means compilation failed under the
/// check run, so no check result for that unit is observable.
const FRONTEND_ERROR_CHECK: &str = "clang-diagnostic-error";
/// Prefix of every check name clang-tidy gives a re-emitted
/// frontend diagnostic.
const FRONTEND_CHECK_PREFIX: &str = "clang-diagnostic-";
/// Suffix appended to the bracket when the trusted
/// configuration promotes a finding to an error.
const WARNINGS_AS_ERRORS_SUFFIX: &str = ",-warnings-as-errors";

/// Outcome of classifying one finished clang-tidy run.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawDiagnostic {
    path: String,
    line: u32,
    column: u32,
    severity: String,
    message: String,
    check: String,
}

/// Decide tidy findings from one finished run's exit and
/// output. Pure, so exit/output agreement is testable without
/// spawning anything. Re-emitted frontend warnings are not
/// tidy findings, but a frontend error (or the tool reporting
/// it could not process the unit) means the checks did not
/// observably run and is unclassifiable. A zero exit agrees
/// only with warning findings; a failing exit needs an error
/// finding, or an ignored promoted frontend warning, to
/// explain it; anything else is unclassifiable rather than
/// guessed.
fn classify_tidy_run(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    source_root: &Path,
    directory: &Path,
) -> Result<Vec<RawDiagnostic>, String> {
    if String::from_utf8_lossy(stderr).contains("Error while processing") {
        return Err(format!(
            "clang-tidy could not process the unit: {}",
            snippet(&String::from_utf8_lossy(stderr))
        ));
    }
    let text = std::str::from_utf8(stdout)
        .map_err(|err| format!("clang-tidy stdout is not valid UTF-8: {err}"))?;
    let mut findings: Vec<RawDiagnostic> = Vec::new();
    let mut has_error_finding = false;
    let mut has_promoted_frontend = false;
    let mut unclassifiable: Option<String> = None;
    for line in text.lines() {
        let Some(parsed) = parse_diagnostic_line(line) else {
            continue;
        };
        let ParsedLine {
            reported,
            line_no,
            column,
            severity,
            message,
            check,
        } = parsed;
        if severity == "note" {
            continue;
        }
        let Some(check) = check else {
            unclassifiable = Some(format!(
                "diagnostic without a check name: {}",
                snippet(line)
            ));
            continue;
        };
        if check == FRONTEND_ERROR_CHECK {
            unclassifiable = Some(format!(
                "compilation failed under clang-tidy: {}",
                snippet(line)
            ));
            continue;
        }
        if check.starts_with(FRONTEND_CHECK_PREFIX) {
            if severity == "error" {
                has_promoted_frontend = true;
            }
            continue;
        }
        let Some(path) = attribute_path(&reported, source_root, directory) else {
            unclassifiable = Some(format!(
                "finding at '{reported}' is outside the snapshot source root"
            ));
            continue;
        };
        if severity == "error" {
            has_error_finding = true;
        }
        findings.push(RawDiagnostic {
            path,
            line: line_no,
            column,
            severity: severity.to_string(),
            message,
            check,
        });
    }
    if let Some(reason) = unclassifiable {
        return Err(reason);
    }
    match (exit_code, has_error_finding, has_promoted_frontend) {
        (Some(0), false, false) => Ok(findings),
        (Some(1), true, _) | (Some(1), _, true) => Ok(findings),
        _ => Err(format!(
            "exit {exit_code:?} does not agree with {} finding(s): {}",
            findings.len(),
            snippet(text)
        )),
    }
}

/// One parsed clang-tidy diagnostic line; `check` is `None`
/// when the trailing bracket is missing or malformed.
struct ParsedLine {
    reported: String,
    line_no: u32,
    column: u32,
    severity: &'static str,
    message: String,
    check: Option<String>,
}

/// Parse one `<path>:<line>:<column>: <severity>: <rest>`
/// line whose rest ends in a `[check]` bracket. Severity
/// markers are tried in turn and the head before the marker
/// must end in two numeric fields, so excerpt lines the tool
/// echoes (which can themselves contain `: warning: `) are
/// never mistaken for diagnostics.
fn parse_diagnostic_line(line: &str) -> Option<ParsedLine> {
    for severity in ["error", "warning", "note"] {
        let marker = format!(": {severity}: ");
        let Some(index) = line.find(&marker) else {
            continue;
        };
        let Some((reported, line_no, column)) = split_head(&line[..index]) else {
            continue;
        };
        // Excerpt lines carry a ` | ` gutter before the echoed
        // source text; a head containing one is echoed source,
        // not a reported path, whatever else it contains.
        if reported.contains(" | ") {
            continue;
        }
        let rest = &line[index + marker.len()..];
        let (message, check) = split_check(rest);
        return Some(ParsedLine {
            reported: reported.to_string(),
            line_no,
            column,
            severity,
            message,
            check,
        });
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

/// Split the trailing `[check]` bracket off a diagnostic
/// message, dropping a warnings-as-errors suffix from the
/// check name. Only identifier-shaped check names count;
/// anything else is not a check bracket.
fn split_check(message: &str) -> (String, Option<String>) {
    if let Some(rest) = message.strip_suffix(']')
        && let Some(index) = rest.rfind(" [")
    {
        let raw = &rest[index + 2..];
        let name = raw.strip_suffix(WARNINGS_AS_ERRORS_SUFFIX).unwrap_or(raw);
        if is_check_name(name) {
            return (rest[..index].trim_end().to_string(), Some(name.to_string()));
        }
    }
    (message.trim_end().to_string(), None)
}

fn is_check_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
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
#[path = "cpp_tidy_diagnostics_tests.rs"]
mod tests;
