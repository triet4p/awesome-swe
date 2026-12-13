//! Broad Java `@SuppressWarnings` annotations on changed lines.
//!
//! The caller supplies head content and the head line ranges that
//! were added or replaced. The content is tokenized, skipping
//! comments and treating string, text-block, and character literals
//! as single tokens, so annotation-shaped text inside them is never
//! a finding. Malformed tokens, unbalanced delimiters, or a
//! malformed annotation argument list are errors, never an empty
//! (clean) result.
//!
//! Only annotations named `SuppressWarnings` (simple or
//! fully qualified) are bound here, recognized by syntax rather
//! than import resolution. Tool-specific forms such as
//! `@SuppressFBWarnings` or `// NOPMD` comments are outside
//! this binding, and no stale-suppression audit is claimed.
//! Unicode escapes are translated before tokenizing, as in
//! Java itself, so an escaped spelling of the annotation name
//! or of a broad literal still counts, while an escaped
//! backslash does not start an escape.

use crate::suppression::ChangedLineRange;
use std::error::Error;
use std::fmt;

const MESSAGE: &str = "broad lint suppression; remove the underlying cause \
instead of only widening or adjusting the suppression, or narrow it \
to specific lints on the affected item";

/// Typed rule binding supplied by the caller from the rule catalog:
/// the id and severity stamped on every finding this predicate
/// produces. The predicate itself owns no rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JavaSuppressionBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// One broad-suppression finding on a changed line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaSuppressionFinding {
    pub rule_id: String,
    pub severity: String,
    /// Repository-relative path of the checked file.
    pub path: String,
    /// 1-based head line of the `@` starting the annotation.
    pub line: u32,
    /// 1-based character column of the `@` starting the annotation.
    pub column: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JavaSuppressionError {
    /// The head content could not be tokenized or its annotation
    /// argument syntax could not be read; the predicate did not
    /// finish.
    Parse { path: String, message: String },
    /// A changed-line range cannot be interpreted (1-based lines).
    InvalidRange {
        path: String,
        start: u32,
        count: u32,
    },
}

impl fmt::Display for JavaSuppressionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse { path, message } => {
                write!(f, "could not parse Java source in {path}: {message}")
            }
            Self::InvalidRange { path, start, count } => write!(
                f,
                "invalid changed-line range in {path}: start {start}, count {count}"
            ),
        }
    }
}

impl Error for JavaSuppressionError {}

/// Check `content` (head side) for broad `@SuppressWarnings`
/// annotations whose span intersects `changed_lines`, stamping
/// findings with `binding`.
///
/// Supported element syntaxes are the scalar form
/// (`@SuppressWarnings("all")`), the array form
/// (`@SuppressWarnings({"all", "unchecked"})`), and both with an
/// explicit element name (`value = "all"`, `value = {...}`).
/// Adjacent string literals joined with `+` are evaluated as one
/// name. A suppression is broad when it names no specific lint:
/// the bare form with no argument list, `@SuppressWarnings()`, an
/// empty array, or a literal name that is `all` (case-insensitive),
/// `*`, or empty. A specific literal name such as `"deprecation"`
/// is not a finding. Non-literal element expressions (for example
/// constant references) are not resolved by this syntax-only
/// predicate and are not findings. Returns an error rather than an
/// empty result when tokenizing or reading an annotation fails.
pub fn check(
    path: &str,
    content: &str,
    changed_lines: &[ChangedLineRange],
    binding: &JavaSuppressionBinding<'_>,
) -> Result<Vec<JavaSuppressionFinding>, JavaSuppressionError> {
    for range in changed_lines {
        if range.start == 0 && range.count > 0 {
            return Err(JavaSuppressionError::InvalidRange {
                path: path.to_string(),
                start: range.start,
                count: range.count,
            });
        }
    }

    let parse = |message: String| JavaSuppressionError::Parse {
        path: path.to_string(),
        message,
    };
    let tokens = Lexer::new(content).tokenize().map_err(parse)?;
    validate_nesting(&tokens).map_err(parse)?;

    let mut findings = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        if symbol_at(&tokens, index) != Some('@') {
            index += 1;
            continue;
        }
        let at = &tokens[index];
        let (last_name, mut next) = annotation_name(&tokens, index + 1)
            .ok_or_else(|| parse("@ is not followed by an annotation name".to_string()))?;
        if last_name != "SuppressWarnings" {
            index = next;
            continue;
        }
        let (broad, end_line, after) = if symbol_at(&tokens, next) == Some('(') {
            let close = matching_paren(&tokens, next)
                .ok_or_else(|| parse("unterminated annotation argument list".to_string()))?;
            let broad = args_are_broad(&tokens[next + 1..close]).map_err(parse)?;
            next = close + 1;
            (broad, tokens[close].line, next)
        } else {
            // `@SuppressWarnings` with no argument list names
            // nothing specific.
            (true, at.line, next)
        };
        if broad && span_intersects(changed_lines, at.line, end_line) {
            findings.push(JavaSuppressionFinding {
                rule_id: binding.rule_id.to_string(),
                severity: binding.severity.to_string(),
                path: path.to_string(),
                line: at.line,
                column: at.column,
                message: MESSAGE.to_string(),
            });
        }
        index = after.max(index + 1);
    }
    Ok(findings)
}

fn span_intersects(ranges: &[ChangedLineRange], start_line: u32, end_line: u32) -> bool {
    ranges.iter().any(|range| {
        range.count > 0
            && start_line < range.start.saturating_add(range.count)
            && range.start <= end_line
    })
}

/// Parse a dotted annotation name starting at `start`; returns the
/// last segment and the index just past the name.
fn annotation_name(tokens: &[Token], start: usize) -> Option<(String, usize)> {
    let mut last = word_at(tokens, start)?.to_string();
    let mut index = start + 1;
    while symbol_at(tokens, index) == Some('.') {
        let Some(segment) = word_at(tokens, index + 1) else {
            break;
        };
        last = segment.to_string();
        index += 2;
    }
    Some((last, index))
}

fn matching_paren(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match symbol(token) {
            Some('(') => depth += 1,
            Some(')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether a `@SuppressWarnings` argument token list names no
/// specific lint.
fn args_are_broad(inner: &[Token]) -> Result<bool, String> {
    if inner.is_empty() {
        return Ok(true);
    }
    let mut index = 0;
    if word_at(inner, 0) == Some("value") && symbol_at(inner, 1) == Some('=') {
        index = 2;
        if index >= inner.len() {
            return Err("missing element value after `value =`".to_string());
        }
    } else if symbol_at(inner, 1) == Some('=') {
        return Err("unsupported SuppressWarnings element name; only `value` exists".to_string());
    }

    let mut elements: Vec<Option<String>> = Vec::new();
    if symbol_at(inner, index) == Some('{') {
        index += 1;
        loop {
            if index >= inner.len() {
                return Err("unterminated SuppressWarnings array".to_string());
            }
            if symbol_at(inner, index) == Some('}') {
                index += 1;
                break;
            }
            let before = index;
            elements.push(parse_element(inner, &mut index)?);
            if index == before {
                return Err("missing element in SuppressWarnings array".to_string());
            }
            match symbol_at(inner, index) {
                Some(',') => index += 1,
                Some('}') => {
                    index += 1;
                    break;
                }
                _ => {
                    return Err("expected `,` or `}` in SuppressWarnings array".to_string());
                }
            }
        }
        if index != inner.len() {
            return Err("unexpected tokens after SuppressWarnings value".to_string());
        }
    } else {
        elements.push(parse_element(inner, &mut index)?);
        if index != inner.len() {
            return Err("unexpected tokens after SuppressWarnings value".to_string());
        }
    }
    Ok(elements.is_empty()
        || elements
            .iter()
            .any(|element| element.as_deref().is_some_and(is_broad_name)))
}

/// Parse one element value: a string literal (possibly joined with
/// `+` to further literals) yields its decoded name; any other
/// expression is consumed without a literal value.
fn parse_element(inner: &[Token], index: &mut usize) -> Result<Option<String>, String> {
    let Some(first) = string_at(inner, *index) else {
        consume_expression(inner, index);
        return Ok(None);
    };
    let mut value = first.to_string();
    *index += 1;
    while symbol_at(inner, *index) == Some('+') {
        match string_at(inner, *index + 1) {
            Some(part) => {
                value.push_str(part);
                *index += 2;
            }
            None => {
                consume_expression(inner, index);
                return Ok(None);
            }
        }
    }
    Ok(Some(value))
}

/// Consume a non-literal element expression up to (but not past) a
/// top-level `,` or the closing `}` of an enclosing array.
fn consume_expression(inner: &[Token], index: &mut usize) {
    let mut stack: Vec<char> = Vec::new();
    while let Some(token) = inner.get(*index) {
        let Some(sym) = symbol(token) else {
            *index += 1;
            continue;
        };
        if stack.is_empty() && (sym == ',' || sym == '}') {
            return;
        }
        match sym {
            '(' | '{' | '[' => stack.push(sym),
            ')' if stack.last() == Some(&'(') => {
                stack.pop();
            }
            '}' if stack.last() == Some(&'{') => {
                stack.pop();
            }
            ']' if stack.last() == Some(&'[') => {
                stack.pop();
            }
            _ => {}
        }
        *index += 1;
    }
}

fn is_broad_name(name: &str) -> bool {
    let name = name.trim();
    name.is_empty() || name == "*" || name.eq_ignore_ascii_case("all")
}

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Word(String),
    Str(String),
    CharLiteral,
    Symbol(char),
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    line: u32,
    column: u32,
}

fn word_at(tokens: &[Token], index: usize) -> Option<&str> {
    match tokens.get(index) {
        Some(Token {
            kind: TokenKind::Word(word),
            ..
        }) => Some(word),
        _ => None,
    }
}

fn string_at(tokens: &[Token], index: usize) -> Option<&str> {
    match tokens.get(index) {
        Some(Token {
            kind: TokenKind::Str(text),
            ..
        }) => Some(text),
        _ => None,
    }
}

fn symbol(token: &Token) -> Option<char> {
    match token.kind {
        TokenKind::Symbol(sym) => Some(sym),
        _ => None,
    }
}

fn symbol_at(tokens: &[Token], index: usize) -> Option<char> {
    tokens.get(index).and_then(symbol)
}

fn validate_nesting(tokens: &[Token]) -> Result<(), String> {
    let mut stack: Vec<char> = Vec::new();
    for token in tokens {
        let Some(sym) = symbol(token) else {
            continue;
        };
        match sym {
            '(' | '{' | '[' => stack.push(sym),
            ')' | '}' | ']' => {
                let expected = match sym {
                    ')' => '(',
                    '}' => '{',
                    _ => '[',
                };
                if stack.pop() != Some(expected) {
                    return Err(format!("unbalanced `{sym}` at line {}", token.line));
                }
            }
            _ => {}
        }
    }
    if let Some(open) = stack.last() {
        return Err(format!("unterminated `{open}` delimiter"));
    }
    Ok(())
}

struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: u32,
    column: u32,
}

/// Translate `\uXXXX` escapes (with one or more `u`) appearing
/// after an eligible backslash: one preceded by an even number
/// of contiguous backslashes in the input. Invalid escapes are
/// left untouched for the lexer to reject or tokenize literally.
fn translate_unicode_escapes(chars: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(chars.len());
    let mut index = 0;
    let mut preceding_backslashes = 0usize;
    while index < chars.len() {
        let c = chars[index];
        if c == '\\'
            && preceding_backslashes.is_multiple_of(2)
            && chars.get(index + 1) == Some(&'u')
        {
            let mut end = index + 1;
            while chars.get(end) == Some(&'u') {
                end += 1;
            }
            let translated = chars.get(end..end + 4).and_then(|digits| {
                digits
                    .iter()
                    .try_fold(0u32, |value, digit| {
                        digit.to_digit(16).map(|digit| value * 16 + digit)
                    })
                    .and_then(char::from_u32)
            });
            if let Some(translated) = translated {
                out.push(translated);
                index = end + 4;
                preceding_backslashes = 0;
                continue;
            }
        }
        out.push(c);
        preceding_backslashes = if c == '\\' {
            preceding_backslashes + 1
        } else {
            0
        };
        index += 1;
    }
    out
}

impl Lexer {
    fn new(text: &str) -> Self {
        Self {
            chars: translate_unicode_escapes(&text.chars().collect::<Vec<char>>()),
            pos: 0,
            line: 1,
            column: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        match c {
            '\r' => {
                if self.peek() == Some('\n') {
                    self.pos += 1;
                }
                self.line += 1;
                self.column = 1;
            }
            '\n' => {
                self.line += 1;
                self.column = 1;
            }
            _ => self.column += 1,
        }
        Some(c)
    }

    fn skip_line_comment(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' || c == '\r' {
                return;
            }
            self.bump();
        }
    }

    fn skip_block_comment(&mut self) -> Result<(), String> {
        self.bump();
        self.bump();
        loop {
            match self.peek() {
                None => return Err("unterminated block comment".to_string()),
                Some('*') if self.peek_at(1) == Some('/') => {
                    self.bump();
                    self.bump();
                    return Ok(());
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    /// Decode the escape following a backslash already consumed by
    /// the caller via `bump` on the backslash itself.
    fn read_escape(&mut self) -> Result<char, String> {
        let Some(c) = self.bump() else {
            return Err("unterminated escape in literal".to_string());
        };
        match c {
            'b' => Ok('\u{8}'),
            't' => Ok('\t'),
            'n' => Ok('\n'),
            'f' => Ok('\u{c}'),
            'r' => Ok('\r'),
            '"' => Ok('"'),
            '\'' => Ok('\''),
            '\\' => Ok('\\'),
            'u' => {
                while self.peek() == Some('u') {
                    self.bump();
                }
                let mut value: u32 = 0;
                for _ in 0..4 {
                    let Some(digit) = self.bump() else {
                        return Err("unterminated unicode escape".to_string());
                    };
                    let Some(digit) = digit.to_digit(16) else {
                        return Err("invalid unicode escape in literal".to_string());
                    };
                    value = value * 16 + digit;
                }
                char::from_u32(value).ok_or_else(|| "invalid unicode escape".to_string())
            }
            '0'..='7' => {
                let mut value = c.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    match self.peek() {
                        Some(next @ '0'..='7') => {
                            value = value * 8 + next.to_digit(8).unwrap_or(0);
                            self.bump();
                        }
                        _ => break,
                    }
                }
                char::from_u32(value).ok_or_else(|| "invalid octal escape".to_string())
            }
            other => Err(format!("invalid escape sequence `\\{other}`")),
        }
    }

    fn lex_string(&mut self) -> Result<String, String> {
        self.bump();
        let mut text = String::new();
        loop {
            match self.bump() {
                None | Some('\n') | Some('\r') => {
                    return Err("unterminated string literal".to_string());
                }
                Some('\\') => text.push(self.read_escape()?),
                Some('"') => return Ok(text),
                Some(c) => text.push(c),
            }
        }
    }

    fn lex_char_literal(&mut self) -> Result<(), String> {
        self.bump();
        loop {
            match self.bump() {
                None | Some('\n') | Some('\r') => {
                    return Err("unterminated character literal".to_string());
                }
                Some('\\') => {
                    self.read_escape()?;
                }
                Some('\'') => return Ok(()),
                Some(_) => {}
            }
        }
    }

    fn lex_text_block(&mut self) -> Result<String, String> {
        self.bump();
        self.bump();
        self.bump();
        let mut text = String::new();
        loop {
            match self.peek() {
                None => return Err("unterminated text block".to_string()),
                Some('\\') => {
                    self.bump();
                    match self.peek() {
                        Some('\n') => {
                            self.bump();
                        }
                        Some('\r') => {
                            self.bump();
                        }
                        _ => text.push(self.read_escape()?),
                    }
                }
                Some('"') if self.peek_at(1) == Some('"') && self.peek_at(2) == Some('"') => {
                    self.bump();
                    self.bump();
                    self.bump();
                    return Ok(text);
                }
                Some(_) => {
                    let c = self.bump().unwrap_or_default();
                    text.push(c);
                }
            }
        }
    }

    fn tokenize(&mut self) -> Result<Vec<Token>, String> {
        let mut tokens = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return Ok(tokens);
            };
            if c.is_whitespace() {
                self.bump();
                continue;
            }
            if c == '/' && self.peek_at(1) == Some('/') {
                self.skip_line_comment();
                continue;
            }
            if c == '/' && self.peek_at(1) == Some('*') {
                self.skip_block_comment()?;
                continue;
            }
            let line = self.line;
            let column = self.column;
            if c == '"' && self.peek_at(1) == Some('"') && self.peek_at(2) == Some('"') {
                let text = self.lex_text_block()?;
                tokens.push(Token {
                    kind: TokenKind::Str(text),
                    line,
                    column,
                });
                continue;
            }
            if c == '"' {
                let text = self.lex_string()?;
                tokens.push(Token {
                    kind: TokenKind::Str(text),
                    line,
                    column,
                });
                continue;
            }
            if c == '\'' {
                self.lex_char_literal()?;
                tokens.push(Token {
                    kind: TokenKind::CharLiteral,
                    line,
                    column,
                });
                continue;
            }
            if c.is_alphabetic() || c == '_' || c == '$' || c.is_ascii_digit() {
                let mut text = String::new();
                while let Some(next) = self.peek() {
                    if next.is_alphanumeric() || next == '_' || next == '$' {
                        text.push(next);
                        self.bump();
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    kind: TokenKind::Word(text),
                    line,
                    column,
                });
            } else {
                self.bump();
                tokens.push(Token {
                    kind: TokenKind::Symbol(c),
                    line,
                    column,
                });
            }
        }
    }
}

#[cfg(test)]
#[path = "java_suppression_tests.rs"]
mod tests;
