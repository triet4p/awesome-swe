//! Broad C++ `NOLINT` suppression comments on changed lines.
//!
//! The caller supplies head content and the head line ranges that
//! were added or replaced. The content is lexed as C++ tokens, so
//! only real comment tokens are considered: directive-shaped text
//! inside string, raw-string, or character literals, and ordinary
//! identifiers, are never findings. Malformed literals or comments
//! are errors, never an empty (clean) result. Line splicing (a
//! backslash at end of line) is removed before tokenizing, as in
//! C++ translation, while positions stay physical.
//!
//! Directive forms recognized in a comment body, matching what
//! clang-tidy honors: `NOLINT`, `NOLINTNEXTLINE`, and
//! `NOLINTBEGIN`, each optionally followed immediately by an
//! attached parenthesized check list, plus the `NOLINTEND` block
//! terminator. The directive may appear anywhere in the comment
//! body, is case-sensitive, and needs a token boundary after the
//! name. A form is broad when it has no attached list, an
//! attached list with an unterminated parenthesis, or a list
//! containing `*`; an attached non-empty list of specific check
//! names (including globs such as `readability-*`) is named and
//! is not a finding. An empty attached list names no checks and
//! clang-tidy does not treat it as a suppression directive at
//! all, so it is not a finding either. A parenthesized list
//! separated from the name by a space is trailing comment text
//! after a bare directive. `NOLINTEND` only closes a block and
//! is never itself a finding.
//!
//! Every finding is anchored at the physical line and column of
//! the broad directive itself, and is reported only when that
//! line is a changed line. In particular a broad `NOLINTBEGIN`
//! is anchored at the `NOLINTBEGIN` line (like a file-wide
//! directive anchored to its own line), not at lines inside the
//! block it opens, and a `NOLINTNEXTLINE` is anchored at its own
//! line, not the line it covers. At most one finding is produced
//! per comment, at its first broad directive. This predicate
//! claims no stale-suppression audit.

use crate::suppression::ChangedLineRange;
use std::error::Error;
use std::fmt;

const MESSAGE: &str = "broad lint suppression; remove the underlying cause \
instead of only widening or adjusting the suppression, or narrow it \
to specific checks on the affected line";

/// Typed rule binding supplied by the caller from the rule catalog:
/// the id and severity stamped on every finding this predicate
/// produces. The predicate itself owns no rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CppSuppressionBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// One broad-suppression finding anchored at a directive on a
/// changed line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppSuppressionFinding {
    pub rule_id: String,
    pub severity: String,
    /// Repository-relative path of the checked file.
    pub path: String,
    /// 1-based head line of the suppression directive.
    pub line: u32,
    /// 1-based character column of the directive name.
    pub column: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CppSuppressionError {
    /// The head content could not be lexed; the predicate did not finish.
    Parse { path: String, message: String },
    /// A changed-line range cannot be interpreted (1-based lines).
    InvalidRange {
        path: String,
        start: u32,
        count: u32,
    },
}

impl fmt::Display for CppSuppressionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse { path, message } => {
                write!(f, "could not parse C++ source in {path}: {message}")
            }
            Self::InvalidRange { path, start, count } => write!(
                f,
                "invalid changed-line range in {path}: start {start}, count {count}"
            ),
        }
    }
}

impl Error for CppSuppressionError {}

/// Check `content` (head side) for broad `NOLINT` suppression
/// directives in real comments whose own line falls in
/// `changed_lines`, stamping findings with `binding`.
///
/// Returns an error rather than an empty result when lexing fails.
pub fn check(
    path: &str,
    content: &str,
    changed_lines: &[ChangedLineRange],
    binding: &CppSuppressionBinding<'_>,
) -> Result<Vec<CppSuppressionFinding>, CppSuppressionError> {
    for range in changed_lines {
        if range.start == 0 && range.count > 0 {
            return Err(CppSuppressionError::InvalidRange {
                path: path.to_string(),
                start: range.start,
                count: range.count,
            });
        }
    }

    let parse = |message: String| CppSuppressionError::Parse {
        path: path.to_string(),
        message,
    };
    let chars = logical_chars(content);
    let comments = Lexer::new(&chars).tokenize().map_err(parse)?;

    let mut findings = Vec::new();
    for comment in &comments {
        let Some((line, column)) = first_broad_directive(&chars, comment) else {
            continue;
        };
        if !changed_lines.iter().any(|range| range.contains(line)) {
            continue;
        }
        findings.push(CppSuppressionFinding {
            rule_id: binding.rule_id.to_string(),
            severity: binding.severity.to_string(),
            path: path.to_string(),
            line,
            column,
            message: MESSAGE.to_string(),
        });
    }
    Ok(findings)
}

/// One comment token: the half-open range of logical characters
/// forming its body (without the comment markers).
#[derive(Debug, Clone, Copy)]
struct Comment {
    body_start: usize,
    body_end: usize,
}

#[derive(Debug, Clone, Copy)]
struct LogicalChar {
    ch: char,
    line: u32,
    column: u32,
}

/// Flatten `content` into logical characters: every newline
/// sequence (`\n`, `\r\n`, `\r`) becomes one `\n`, and a
/// backslash immediately before a newline sequence (a line
/// splice) is dropped together with that newline. Positions
/// remain the physical line/column of each surviving character.
fn logical_chars(content: &str) -> Vec<LogicalChar> {
    let raw: Vec<char> = content.chars().collect();
    let mut out = Vec::with_capacity(raw.len());
    let mut line = 1u32;
    let mut column = 1u32;
    let mut index = 0;
    while index < raw.len() {
        let c = raw[index];
        let is_newline = c == '\n' || c == '\r';
        if c == '\\'
            && raw
                .get(index + 1)
                .is_some_and(|next| *next == '\n' || *next == '\r')
        {
            // Line splice: drop the backslash and the newline.
            index += 1;
            if raw[index] == '\r' && raw.get(index + 1) == Some(&'\n') {
                index += 1;
            }
            index += 1;
            line += 1;
            column = 1;
            continue;
        }
        if is_newline {
            out.push(LogicalChar {
                ch: '\n',
                line,
                column,
            });
            if c == '\r' && raw.get(index + 1) == Some(&'\n') {
                index += 1;
            }
            index += 1;
            line += 1;
            column = 1;
            continue;
        }
        out.push(LogicalChar {
            ch: c,
            line,
            column,
        });
        column += 1;
        index += 1;
    }
    out
}

struct Lexer<'a> {
    chars: &'a [LogicalChar],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(chars: &'a [LogicalChar]) -> Self {
        Self { chars, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).map(|c| c.ch)
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).map(|c| c.ch)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn tokenize(&mut self) -> Result<Vec<Comment>, String> {
        let mut comments = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return Ok(comments);
            };
            if c.is_whitespace() {
                self.bump();
                continue;
            }
            if c == '/' && self.peek_at(1) == Some('/') {
                comments.push(self.lex_line_comment());
                continue;
            }
            if c == '/' && self.peek_at(1) == Some('*') {
                comments.push(self.lex_block_comment()?);
                continue;
            }
            if c == '"' {
                self.lex_string_literal()?;
                continue;
            }
            if c == '\'' {
                self.lex_char_literal()?;
                continue;
            }
            if c.is_ascii_digit() {
                self.lex_number();
                continue;
            }
            if is_word_start(c) {
                self.lex_word_or_prefixed_literal()?;
                continue;
            }
            self.bump();
        }
    }

    fn lex_line_comment(&mut self) -> Comment {
        self.bump();
        self.bump();
        let body_start = self.pos;
        while let Some(c) = self.peek() {
            if c == '\n' {
                break;
            }
            self.bump();
        }
        Comment {
            body_start,
            body_end: self.pos,
        }
    }

    fn lex_block_comment(&mut self) -> Result<Comment, String> {
        self.bump();
        self.bump();
        let body_start = self.pos;
        loop {
            match self.peek() {
                None => return Err("unterminated block comment".to_string()),
                Some('*') if self.peek_at(1) == Some('/') => {
                    let body_end = self.pos;
                    self.bump();
                    self.bump();
                    return Ok(Comment {
                        body_start,
                        body_end,
                    });
                }
                Some(_) => {
                    self.bump();
                }
            }
        }
    }

    /// Consume the character after a backslash already consumed by
    /// the caller as the first character of an escape sequence.
    fn consume_escape(&mut self) -> Result<(), String> {
        match self.bump() {
            None | Some('\n') => Err("unterminated escape in literal".to_string()),
            Some(_) => Ok(()),
        }
    }

    fn lex_string_literal(&mut self) -> Result<(), String> {
        self.bump();
        loop {
            match self.bump() {
                None | Some('\n') => return Err("unterminated string literal".to_string()),
                Some('\\') => self.consume_escape()?,
                Some('"') => return Ok(()),
                Some(_) => {}
            }
        }
    }

    fn lex_char_literal(&mut self) -> Result<(), String> {
        self.bump();
        loop {
            match self.bump() {
                None | Some('\n') => {
                    return Err("unterminated character literal".to_string());
                }
                Some('\\') => self.consume_escape()?,
                Some('\'') => return Ok(()),
                Some(_) => {}
            }
        }
    }

    fn lex_raw_string_literal(&mut self, delimiter: &[char]) -> Result<(), String> {
        // The opening quote and delimiter are already consumed.
        loop {
            if self.peek() == Some(')') {
                let mut matched = true;
                for (offset, expected) in delimiter.iter().enumerate() {
                    if self.peek_at(1 + offset) != Some(*expected) {
                        matched = false;
                        break;
                    }
                }
                if matched && self.peek_at(1 + delimiter.len()) == Some('"') {
                    for _ in 0..delimiter.len() + 2 {
                        self.bump();
                    }
                    return Ok(());
                }
            }
            if self.bump().is_none() {
                return Err("unterminated raw string literal".to_string());
            }
        }
    }

    fn lex_number(&mut self) {
        // Consume a pp-number-shaped run so digit separators
        // (`1'000'000`) are not mistaken for a character literal.
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' || c == '\'' || c == '.' {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn lex_word_or_prefixed_literal(&mut self) -> Result<(), String> {
        let mut word = String::new();
        while let Some(c) = self.peek() {
            if is_word_continue(c) {
                word.push(c);
                self.bump();
            } else {
                break;
            }
        }
        if self.peek() != Some('"') && self.peek() != Some('\'') {
            return Ok(());
        }
        if let Some(prefix) = word.strip_suffix('R')
            && is_string_prefix(prefix)
            && self.peek() == Some('"')
        {
            self.bump();
            let mut delimiter: Vec<char> = Vec::new();
            loop {
                match self.peek() {
                    None | Some('\n') => {
                        return Err("unterminated raw string literal".to_string());
                    }
                    Some('(') => {
                        self.bump();
                        break;
                    }
                    Some(c) => {
                        delimiter.push(c);
                        self.bump();
                    }
                }
            }
            return self.lex_raw_string_literal(&delimiter);
        }
        if is_string_prefix(&word) {
            return match self.peek() {
                Some('"') => self.lex_string_literal(),
                _ => self.lex_char_literal(),
            };
        }
        Ok(())
    }
}

fn is_word_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_word_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_string_prefix(word: &str) -> bool {
    matches!(word, "" | "L" | "u" | "U" | "u8")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectiveForm {
    Nolint,
    NolintNextLine,
    NolintBegin,
    NolintEnd,
}

/// Longest directive name starting at `offset` in `body` with a
/// token boundary after it. No boundary is required before the
/// name, matching how the directive is found inside comment text.
fn directive_at(body: &[char], offset: usize) -> Option<(DirectiveForm, usize)> {
    const NAMES: [(&str, DirectiveForm); 4] = [
        ("NOLINTNEXTLINE", DirectiveForm::NolintNextLine),
        ("NOLINTBEGIN", DirectiveForm::NolintBegin),
        ("NOLINTEND", DirectiveForm::NolintEnd),
        ("NOLINT", DirectiveForm::Nolint),
    ];
    for (name, form) in NAMES {
        let name_chars: Vec<char> = name.chars().collect();
        if body.len() < offset + name_chars.len() {
            continue;
        }
        if body[offset..offset + name_chars.len()] != name_chars[..] {
            continue;
        }
        if let Some(next) = body.get(offset + name_chars.len())
            && is_word_continue(*next)
        {
            continue;
        }
        return Some((form, offset + name_chars.len()));
    }
    None
}

/// Physical (line, column) of the first broad directive in the
/// comment, if any. See the module docs for what counts as broad.
fn first_broad_directive(chars: &[LogicalChar], comment: &Comment) -> Option<(u32, u32)> {
    let body: Vec<char> = chars[comment.body_start..comment.body_end]
        .iter()
        .map(|c| c.ch)
        .collect();
    let mut index = 0;
    while index < body.len() {
        let Some((form, after_name)) = directive_at(&body, index) else {
            index += 1;
            continue;
        };
        if body.get(after_name) == Some(&'(') {
            match attached_list(&body, after_name) {
                // An unterminated list counts as a bare directive.
                ListOutcome::Unterminated => {
                    if form != DirectiveForm::NolintEnd {
                        return position_of(chars, comment, index);
                    }
                    index = after_name + 1;
                }
                ListOutcome::Closed {
                    entries,
                    past_close,
                } => {
                    if entries.is_empty() {
                        // clang-tidy does not treat `NAME()` as a
                        // suppression directive at all.
                        index = past_close;
                        continue;
                    }
                    let broad = entries.iter().any(|entry| entry == "*");
                    if broad && form != DirectiveForm::NolintEnd {
                        return position_of(chars, comment, index);
                    }
                    index = past_close;
                }
            }
        } else {
            // No attached list: a bare directive grants a broad
            // suppression whatever trailing comment text follows,
            // except the block terminator, which grants nothing.
            if form != DirectiveForm::NolintEnd {
                return position_of(chars, comment, index);
            }
            index = after_name;
        }
    }
    None
}

fn position_of(chars: &[LogicalChar], comment: &Comment, body_offset: usize) -> Option<(u32, u32)> {
    chars
        .get(comment.body_start + body_offset)
        .map(|c| (c.line, c.column))
}

enum ListOutcome {
    Unterminated,
    Closed {
        entries: Vec<String>,
        past_close: usize,
    },
}

/// Read the attached parenthesized list starting at `open`
/// (index of `(` in the body): its comma-separated trimmed
/// entries, and the index just past the closing `)`.
fn attached_list(body: &[char], open: usize) -> ListOutcome {
    let Some(close_offset) = body[open + 1..].iter().position(|c| *c == ')') else {
        return ListOutcome::Unterminated;
    };
    let close = open + 1 + close_offset;
    let inner: String = body[open + 1..close].iter().collect();
    let entries = inner
        .split(',')
        .map(|entry| entry.trim_matches([' ', '\t', '\n', '\r']).to_string())
        .filter(|entry| !entry.is_empty())
        .collect();
    ListOutcome::Closed {
        entries,
        past_close: close + 1,
    }
}

#[cfg(test)]
#[path = "cpp_suppression_tests.rs"]
mod tests;
