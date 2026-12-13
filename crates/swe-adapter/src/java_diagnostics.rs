//! Parsing of `javac` and Error Prone diagnostics from stderr.
//!
//! Split from the run module following the `pyright_json`
//! precedent: this file only turns native text output into
//! [`JavaDiagnostic`] values plus validated summary totals.

use std::collections::HashSet;
use std::path::Path;

use crate::java_native::JavaDiagnostic;
use crate::ruff::normalize_snapshot_path;

/// Parsed diagnostics and, when the compiler printed them, the
/// `(errors, warnings)` totals from its `N error(s)` summary
/// lines, for agreement checking by the caller.
pub(crate) type ParsedDiagnostics = (Vec<JavaDiagnostic>, Option<(u64, u64)>);

/// Parse `javac`/`Error Prone` stderr into diagnostics plus the
/// `(errors, warnings)` totals from any `N error(s)` summary
/// lines. Header lines are `<path>:<line>[:<column>]: <severity>:
/// <message>`; a header is accepted only when its path normalizes
/// to one of the requested targets, so source excerpt lines the
/// compiler echoes (which can themselves contain `: error: `)
/// are never mistaken for diagnostics. All other lines (source
/// excerpts, carets, `(see ...)` hints, suggestions, `Note:`
/// lines) are continuation detail and skipped.
pub(crate) fn parse_diagnostics(
    stderr: &[u8],
    snapshot_root: &Path,
    targets: &[String],
) -> Result<ParsedDiagnostics, String> {
    let text = std::str::from_utf8(stderr)
        .map_err(|err| format!("javac stderr is not valid UTF-8: {err}"))?;
    let requested: HashSet<&str> = targets.iter().map(String::as_str).collect();
    let mut diagnostics: Vec<JavaDiagnostic> = Vec::new();
    let mut seen: HashSet<(Option<String>, String, String, u32, u32, String)> = HashSet::new();
    let mut summary: Option<(u64, u64)> = None;
    for line in text.lines() {
        if let Some(diagnostic) = parse_header(line, snapshot_root, &requested) {
            let key = (
                diagnostic.code.clone(),
                diagnostic.severity.clone(),
                diagnostic.path.clone(),
                diagnostic.line,
                diagnostic.column,
                diagnostic.message.clone(),
            );
            if seen.insert(key) {
                diagnostics.push(diagnostic);
            }
            continue;
        }
        if let Some((errors, warnings)) = parse_summary_line(line) {
            let totals = summary.get_or_insert((0, 0));
            totals.0 += errors;
            totals.1 += warnings;
        }
    }
    Ok((diagnostics, summary))
}

fn parse_header(
    line: &str,
    snapshot_root: &Path,
    requested: &HashSet<&str>,
) -> Option<JavaDiagnostic> {
    for severity in ["error", "warning", "note"] {
        let marker = format!(": {severity}: ");
        let Some(index) = line.find(&marker) else {
            continue;
        };
        let Some((path, line_no, column)) = split_header_head(&line[..index]) else {
            continue;
        };
        let Some(relative) = normalize_snapshot_path(path, snapshot_root) else {
            continue;
        };
        if !requested.contains(relative.as_str()) {
            continue;
        }
        let rest = &line[index + marker.len()..];
        let (code, message) = split_code(rest);
        return Some(JavaDiagnostic {
            code,
            severity: severity.to_string(),
            path: relative,
            line: line_no,
            column,
            message,
        });
    }
    None
}

/// Split `<path>:<line>` or `<path>:<line>:<column>` off a header
/// head. The numeric suffixes are taken from the right, so a
/// Windows drive colon in the path is preserved.
fn split_header_head(head: &str) -> Option<(&str, u32, u32)> {
    let (rest, tail) = head.rsplit_once(':')?;
    let first: u32 = parse_suffix_number(tail)?;
    match rest.rsplit_once(':') {
        Some((path, before)) => match parse_suffix_number(before) {
            Some(line_no) if !path.is_empty() => Some((path, line_no, first)),
            _ => Some((rest, first, 0)),
        },
        None => Some((rest, first, 0)),
    }
}

fn parse_suffix_number(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Split a leading `[code]` bracket from a diagnostic message.
/// Only identifier-shaped codes count (Error Prone check names,
/// `-Xlint` categories); anything else stays part of the message.
fn split_code(message: &str) -> (Option<String>, String) {
    if let Some(rest) = message.strip_prefix('[')
        && let Some(end) = rest.find(']')
    {
        let code = &rest[..end];
        if !code.is_empty()
            && code
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return (
                Some(code.to_string()),
                rest[end + 1..].trim_start().to_string(),
            );
        }
    }
    (None, message.to_string())
}

/// One summary line: `1 error`, `2 errors`, `1 warning`, or
/// combinations joined by spaces/commas (`1 error, 1 warning`).
/// Returns the `(errors, warnings)` deltas, or `None` when the
/// whole line is not made of such groups.
fn parse_summary_line(line: &str) -> Option<(u64, u64)> {
    let mut rest = line.trim();
    if rest.is_empty() {
        return None;
    }
    let (mut errors, mut warnings) = (0u64, 0u64);
    let mut groups = 0;
    while !rest.is_empty() {
        let digits: usize = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        let count: u64 = rest[..digits].parse().ok()?;
        let after = rest[digits..].trim_start();
        let mut matched = None;
        for (plural, singular) in [("errors", "error"), ("warnings", "warning")] {
            if let Some(r) = after.strip_prefix(plural) {
                matched = Some((singular, r));
                break;
            }
            if let Some(r) = after.strip_prefix(singular) {
                matched = Some((singular, r));
            }
        }
        let (word, rest_after) = matched?;
        // The word must end the group: the next character may
        // only be a separator, never more word characters.
        match rest_after.chars().next() {
            None | Some(' ') | Some(',') => {}
            Some(_) => return None,
        }
        if word == "error" {
            errors += count;
        } else {
            warnings += count;
        }
        groups += 1;
        rest = rest_after.trim_start_matches([' ', ',']);
    }
    (groups > 0).then_some((errors, warnings))
}
