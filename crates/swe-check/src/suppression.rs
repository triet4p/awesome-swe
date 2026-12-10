//! Broad Python suppression comments on changed lines.
//!
//! The caller supplies head content and the head line ranges that were
//! added or replaced. Only real comment tokens on those lines are
//! considered, so markers inside strings are never findings. A lexer or
//! metadata failure is an error, never an empty (clean) result.

use rustpython_parser::{Mode, Tok, lexer};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

const EMBEDDED_RULE: &str = include_str!("../../../rules/SUP-001.toml");

const MESSAGE: &str = "broad lint suppression; remove the underlying cause \
instead of only widening or adjusting the suppression, or narrow it \
to specific rule codes on the affected line";

/// A contiguous range of added or replaced lines on the head side,
/// with 1-based line numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChangedLineRange {
    /// First head line of the range (1-based).
    pub start: u32,
    /// Number of head lines in the range.
    pub count: u32,
}

impl ChangedLineRange {
    pub const fn new(start: u32, count: u32) -> Self {
        Self { start, count }
    }

    pub fn contains(&self, line: u32) -> bool {
        line >= self.start && line < self.start.saturating_add(self.count)
    }
}

/// One broad-suppression finding on a changed line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuppressionFinding {
    pub rule_id: String,
    pub severity: String,
    /// Repository-relative path of the checked file.
    pub path: String,
    /// 1-based head line of the suppression comment.
    pub line: u32,
    /// 1-based character column of the `#` starting the comment.
    pub column: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuppressionError {
    /// The embedded rule metadata does not match the expected shape
    /// or routing values, so no binding can be trusted.
    InvalidRuleMetadata(String),
    /// The head content could not be lexed; the predicate did not finish.
    Lexer { path: String, message: String },
    /// A changed-line range cannot be interpreted (1-based lines).
    InvalidRange {
        path: String,
        start: u32,
        count: u32,
    },
}

impl fmt::Display for SuppressionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRuleMetadata(message) => {
                write!(f, "invalid embedded rule metadata: {message}")
            }
            Self::Lexer { path, message } => {
                write!(f, "could not lex Python source in {path}: {message}")
            }
            Self::InvalidRange { path, start, count } => write!(
                f,
                "invalid changed-line range in {path}: start {start}, count {count}"
            ),
        }
    }
}

impl Error for SuppressionError {}

struct RuleMetadata {
    id: String,
    severity: String,
}

fn metadata_error(message: impl Into<String>) -> SuppressionError {
    SuppressionError::InvalidRuleMetadata(message.into())
}

/// Parse the embedded rule file under the narrow schema this binding
/// uses: six string keys, no duplicates, and fixed routing values.
/// Unknown keys or any deviation reject the whole binding.
fn parse_rule_metadata(text: &str) -> Result<RuleMetadata, SuppressionError> {
    const KEYS: [&str; 6] = ["id", "title", "axis", "language", "severity", "verifier"];
    const ROUTING: [(&str, &str); 5] = [
        ("id", "SUP-001"),
        ("axis", "legibility"),
        ("language", "python"),
        ("severity", "error"),
        ("verifier", "built-in"),
    ];

    let mut values: BTreeMap<String, String> = BTreeMap::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || metadata_error(format!("line {}: expected `key = \"value\"`", index + 1));
        let (key, value) = line.split_once('=').ok_or_else(bad)?;
        let key = key.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        {
            return Err(bad());
        }
        let value = parse_toml_string(value.trim()).ok_or_else(bad)?;
        if values.insert(key.to_string(), value).is_some() {
            return Err(metadata_error(format!("duplicate key `{key}`")));
        }
    }
    for key in values.keys() {
        if !KEYS.contains(&key.as_str()) {
            return Err(metadata_error(format!("unknown key `{key}`")));
        }
    }
    for key in KEYS {
        if !values.contains_key(key) {
            return Err(metadata_error(format!("missing key `{key}`")));
        }
    }
    for (key, expected) in ROUTING {
        if values[key] != expected {
            return Err(metadata_error(format!(
                "key `{key}` must be `{expected}`, found `{}`",
                values[key]
            )));
        }
    }
    if values["title"].trim().is_empty() {
        return Err(metadata_error("key `title` must not be empty"));
    }
    Ok(RuleMetadata {
        id: values.remove("id").unwrap_or_default(),
        severity: values.remove("severity").unwrap_or_default(),
    })
}

fn parse_toml_string(text: &str) -> Option<String> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            return None;
        }
        if c == '\\' {
            match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                _ => return None,
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// Check `content` (head side) for broad suppression comments whose
/// line falls in `changed_lines`.
///
/// Bare `# noqa`, `# noqa:` with no codes, wildcard codes (`ALL`, `*`),
/// and file-wide `# ruff: noqa` / `# flake8: noqa` directives are
/// findings. A specific code list such as `# noqa: F401` is not.
/// Returns an error rather than an empty result when lexing fails.
pub fn check(
    path: &str,
    content: &str,
    changed_lines: &[ChangedLineRange],
) -> Result<Vec<SuppressionFinding>, SuppressionError> {
    let rule = parse_rule_metadata(EMBEDDED_RULE)?;
    for range in changed_lines {
        if range.start == 0 && range.count > 0 {
            return Err(SuppressionError::InvalidRange {
                path: path.to_string(),
                start: range.start,
                count: range.count,
            });
        }
    }
    if !changed_lines.iter().any(|range| range.count > 0) {
        return Ok(Vec::new());
    }

    let line_starts = line_start_offsets(content);
    let mut findings = Vec::new();
    for token in lexer::lex(content, Mode::Module) {
        let (token, range) = token.map_err(|err| SuppressionError::Lexer {
            path: path.to_string(),
            message: format!("{err:?}"),
        })?;
        let Tok::Comment(comment) = token else {
            continue;
        };
        if !is_broad_suppression(&comment) {
            continue;
        }
        let (line, column) = line_column(content, &line_starts, range.start().to_usize());
        if !changed_lines.iter().any(|r| r.contains(line)) {
            continue;
        }
        findings.push(SuppressionFinding {
            rule_id: rule.id.clone(),
            severity: rule.severity.clone(),
            path: path.to_string(),
            line,
            column,
            message: MESSAGE.to_string(),
        });
    }
    Ok(findings)
}

fn line_start_offsets(content: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, c) in content.char_indices() {
        if c == '\n' {
            starts.push(index + c.len_utf8());
        }
    }
    starts
}

fn line_column(content: &str, starts: &[usize], offset: usize) -> (u32, u32) {
    let line_index = match starts.binary_search(&offset) {
        Ok(index) => index,
        Err(index) => index - 1,
    };
    let line_start = starts[line_index];
    let column = content[line_start..offset.min(content.len())]
        .chars()
        .count();
    ((line_index + 1) as u32, (column + 1) as u32)
}

fn is_token_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Strip a case-insensitive `noqa` head followed by a token boundary.
fn strip_noqa_marker(text: &str) -> Option<&str> {
    let head = text.get(..4)?;
    if !head.eq_ignore_ascii_case("noqa") {
        return None;
    }
    let rest = &text[4..];
    if rest.chars().next().is_some_and(is_token_continue) {
        return None;
    }
    Some(rest)
}

fn trim_blank_start(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

/// Whether a recognised `noqa` head (already stripped) is broad:
/// bare (no colon), a colon with no codes, or a wildcard code.
fn is_broad_after_marker(after: &str) -> bool {
    let rest = trim_blank_start(after);
    let Some(codes) = rest.strip_prefix(':') else {
        return true;
    };
    let codes = codes.split('#').next().unwrap_or("");
    let mut any_code = false;
    for token in codes.split([',', ' ', '\t']) {
        let token = token.trim_matches(|c: char| matches!(c, '.' | ';' | ':' | '!' | '?'));
        if token.is_empty() {
            continue;
        }
        any_code = true;
        if token == "*" || token.eq_ignore_ascii_case("all") {
            return true;
        }
    }
    !any_code
}

/// Whether a comment token is a broad suppression directive.
fn is_broad_suppression(comment: &str) -> bool {
    let Some(body) = comment.strip_prefix('#') else {
        return false;
    };
    let body = trim_blank_start(body);

    // File-wide directives apply to the whole file, so any recognised
    // `ruff: noqa` / `flake8: noqa` form is broad.
    for tool in ["ruff", "flake8"] {
        let Some(rest) = strip_ascii_ci_prefix(body, tool) else {
            continue;
        };
        let rest = trim_blank_start(rest);
        let Some(rest) = rest.strip_prefix(':') else {
            continue;
        };
        let rest = trim_blank_start(rest);
        if strip_noqa_marker(rest).is_some() {
            return true;
        }
    }

    let Some(after) = strip_noqa_marker(body) else {
        return false;
    };
    is_broad_after_marker(after)
}

fn strip_ascii_ci_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_ranges(
        source: &str,
        ranges: &[(u32, u32)],
    ) -> Result<Vec<SuppressionFinding>, SuppressionError> {
        let ranges: Vec<ChangedLineRange> = ranges
            .iter()
            .map(|&(start, count)| ChangedLineRange::new(start, count))
            .collect();
        check("sample.py", source, &ranges)
    }

    fn flagged_lines(source: &str, ranges: &[(u32, u32)]) -> Vec<u32> {
        check_ranges(source, ranges)
            .expect("predicate should finish")
            .iter()
            .map(|finding| finding.line)
            .collect()
    }

    #[test]
    fn bare_noqa_on_new_line_is_flagged_at_comment_position() {
        let source = "import os  # noqa\nVALUE = 2\n";
        let findings = check_ranges(source, &[(1, 1)]).expect("predicate should finish");
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.rule_id, "SUP-001");
        assert_eq!(finding.severity, "error");
        assert_eq!(finding.path, "sample.py");
        assert_eq!(finding.line, 1);
        // `import os` is 9 chars plus two spaces: `#` is column 12.
        assert_eq!(finding.column, 12);
        assert!(finding.message.contains("remove the underlying cause"));
    }

    #[test]
    fn suppression_on_unchanged_line_is_not_flagged() {
        let source = "import os  # noqa\nVALUE = 2\n";
        assert_eq!(flagged_lines(source, &[(2, 1)]), Vec::<u32>::new());
        assert_eq!(flagged_lines(source, &[]), Vec::<u32>::new());
        assert_eq!(flagged_lines(source, &[(1, 0)]), Vec::<u32>::new());
    }

    #[test]
    fn marker_inside_strings_is_not_flagged() {
        let source = "s = '# noqa'\n\
                      t = \"# noqa: *\"\n\
                      u = '''\nimport os  # noqa\n'''\n\
                      VALUE = 2\n";
        assert_eq!(flagged_lines(source, &[(1, 6)]), Vec::<u32>::new());
    }

    #[test]
    fn rule_specific_codes_are_not_flagged() {
        let source = "import os  # noqa: F401\nVALUE = 2  # noqa: F401, E501\n";
        assert_eq!(flagged_lines(source, &[(1, 2)]), Vec::<u32>::new());
    }

    #[test]
    fn wildcard_and_empty_code_forms_are_flagged() {
        for comment in [
            "# noqa: ALL",
            "# noqa: all",
            "# noqa: *",
            "# noqa: F401, ALL",
            "# noqa:",
            "# noqa:   ",
            "# noqa:,",
            "# NOQA",
            "#NoQA",
        ] {
            let source = format!("import os  {comment}\n");
            assert_eq!(
                flagged_lines(&source, &[(1, 1)]),
                vec![1],
                "comment should be flagged: {comment}"
            );
        }
    }

    #[test]
    fn file_wide_directives_are_flagged() {
        for comment in [
            "# ruff: noqa",
            "# flake8: noqa",
            "# RUFF: NOQA",
            "# ruff:noqa",
            "# ruff: noqa: *",
            "# ruff: noqa: F401",
            "# flake8: noqa: ALL",
        ] {
            let source = format!("import os\n{comment}\nVALUE = 2\n");
            assert_eq!(
                flagged_lines(&source, &[(2, 1)]),
                vec![2],
                "comment should be flagged: {comment}"
            );
        }
    }

    #[test]
    fn lookalike_and_mention_comments_are_not_flagged() {
        for comment in [
            "# noqaa",
            "# noqa_stub",
            "# xnoqa",
            "# the noqa directive is broad",
            "# TODO: remove the noqa trap",
            "# ruff: noqaa",
            "# ruff: something",
        ] {
            let source = format!("import os  {comment}\n");
            assert_eq!(
                flagged_lines(&source, &[(1, 1)]),
                Vec::<u32>::new(),
                "comment should not be flagged: {comment}"
            );
        }
    }

    #[test]
    fn bare_noqa_with_trailing_reason_is_flagged() {
        let source = "import os  # noqa because the import is re-exported\n";
        assert_eq!(flagged_lines(source, &[(1, 1)]), vec![1]);
    }

    #[test]
    fn multiple_changed_ranges_each_contribute() {
        let source = "import os  # noqa\nVALUE = 2\nimport sys  # noqa: *\n";
        assert_eq!(flagged_lines(source, &[(1, 1), (3, 1)]), vec![1, 3]);
        assert_eq!(flagged_lines(source, &[(3, 1)]), vec![3]);
    }

    #[test]
    fn lexer_error_is_unfinished_not_clean() {
        let source = "VALUE = 'unterminated\n";
        let result = check_ranges(source, &[(1, 1)]);
        assert!(
            matches!(result, Err(SuppressionError::Lexer { .. })),
            "lexer failure must error, got: {result:?}"
        );
    }

    #[test]
    fn invalid_range_start_is_an_error() {
        let result = check_ranges("VALUE = 2\n", &[(0, 1)]);
        assert!(matches!(result, Err(SuppressionError::InvalidRange { .. })));
    }

    #[test]
    fn embedded_metadata_matches_routing_schema() {
        let rule = parse_rule_metadata(EMBEDDED_RULE).expect("embedded rule must validate");
        assert_eq!(rule.id, "SUP-001");
        assert_eq!(rule.severity, "error");
    }

    #[test]
    fn metadata_validation_rejects_bad_routing_and_unknown_keys() {
        let wrong_severity = EMBEDDED_RULE.replace("\"error\"", "\"warning\"");
        assert!(matches!(
            parse_rule_metadata(&wrong_severity),
            Err(SuppressionError::InvalidRuleMetadata(_))
        ));

        let unknown_key = format!("{EMBEDDED_RULE}extra = \"x\"\n");
        assert!(matches!(
            parse_rule_metadata(&unknown_key),
            Err(SuppressionError::InvalidRuleMetadata(_))
        ));

        let missing_title = EMBEDDED_RULE.replace(
            "title = \"Require specific Python lint suppressions\"\n",
            "",
        );
        assert!(matches!(
            parse_rule_metadata(&missing_title),
            Err(SuppressionError::InvalidRuleMetadata(_))
        ));
    }
}
