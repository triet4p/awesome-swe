//! Lexer and declaration parser for the Java graph profile.
//!
//! Tokens skip comments, string and character literals, and
//! text blocks, so import-looking text in them never becomes a
//! declaration. The parser reads one file's package, imports,
//! and top-level type names, plus fully-qualified dotted
//! references outside those declarations. Anything malformed
//! is an error the caller maps to an incomplete graph; a file
//! without a package declaration is outside the profile.

use std::fmt;

/// Why one file did not parse into the graph profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SourceParseError {
    Message(String),
    MissingPackage,
}

impl fmt::Display for SourceParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message(reason) => write!(f, "{reason}"),
            Self::MissingPackage => write!(f, "no package declaration"),
        }
    }
}

impl std::error::Error for SourceParseError {}

fn message(reason: impl Into<String>) -> SourceParseError {
    SourceParseError::Message(reason.into())
}

pub(crate) fn is_java_ident(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => {
            (first.is_alphabetic() || first == '_' || first == '$')
                && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        }
        None => false,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Word(String),
    Symbol(char),
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    line: u32,
    column: u32,
    end_column: u32,
}

impl Token {
    fn word(&self) -> Option<&str> {
        match &self.kind {
            TokenKind::Word(text) if is_java_ident(text) => Some(text),
            _ => None,
        }
    }

    fn is_word(&self, expected: &str) -> bool {
        self.word() == Some(expected)
    }

    fn is_symbol(&self, expected: char) -> bool {
        self.kind == TokenKind::Symbol(expected)
    }
}

struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: u32,
    column: u32,
}

impl Lexer {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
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

    fn skip_quoted(&mut self, quote: char) -> Result<(), String> {
        self.bump();
        loop {
            match self.bump() {
                None | Some('\n') | Some('\r') => {
                    return Err(format!(
                        "unterminated {} literal",
                        if quote == '"' { "string" } else { "character" }
                    ));
                }
                Some('\\') => {
                    if self.bump().is_none() {
                        return Err("unterminated escape in literal".to_string());
                    }
                }
                Some(c) if c == quote => return Ok(()),
                Some(_) => {}
            }
        }
    }

    fn skip_text_block(&mut self) -> Result<(), String> {
        self.bump();
        self.bump();
        self.bump();
        loop {
            match self.peek() {
                None => return Err("unterminated text block".to_string()),
                Some('\\') => {
                    self.bump();
                    self.bump();
                }
                Some('"') if self.peek_at(1) == Some('"') && self.peek_at(2) == Some('"') => {
                    self.bump();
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
            if c == '"' && self.peek_at(1) == Some('"') && self.peek_at(2) == Some('"') {
                self.skip_text_block()?;
                continue;
            }
            if c == '"' || c == '\'' {
                self.skip_quoted(c)?;
                continue;
            }
            let line = self.line;
            let column = self.column;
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
                    end_column: self.column,
                });
            } else {
                self.bump();
                tokens.push(Token {
                    kind: TokenKind::Symbol(c),
                    line,
                    column,
                    end_column: self.column,
                });
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RawImport {
    pub(crate) is_static: bool,
    pub(crate) wildcard: bool,
    pub(crate) name: String,
    pub(crate) line: u32,
    pub(crate) column: u32,
    pub(crate) end_line: u32,
    pub(crate) end_column: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct RawFile {
    pub(crate) package: String,
    pub(crate) type_names: Vec<String>,
    pub(crate) imports: Vec<RawImport>,
    /// Fully-qualified dotted references outside package and
    /// import declarations: `(dotted name, line, column,
    /// end_line, end_column)`.
    pub(crate) references: Vec<(String, u32, u32, u32, u32)>,
}

/// Parse a dotted name starting at token `start`; returns the
/// joined name, whether a trailing `.*` was consumed, and the
/// index just past the name.
fn parse_dotted_name(
    tokens: &[Token],
    mut index: usize,
    allow_wildcard: bool,
) -> Option<(String, bool, usize)> {
    let mut segments: Vec<String> = Vec::new();
    let mut wildcard = false;
    loop {
        let segment = tokens.get(index)?.word()?.to_string();
        segments.push(segment);
        index += 1;
        if tokens.get(index).is_some_and(|t| t.is_symbol('.')) {
            match tokens.get(index + 1) {
                Some(next) if next.is_symbol('*') && allow_wildcard => {
                    wildcard = true;
                    index += 2;
                    break;
                }
                Some(next) if next.word().is_some() => index += 1,
                _ => return None,
            }
        } else {
            break;
        }
    }
    Some((segments.join("."), wildcard, index))
}

/// Whether the token after a type name can continue a top-level
/// type declaration (`class Foo {`, `class Foo<T>`, `record
/// Foo(`, `class Foo permits ...`).
fn is_type_leader(tokens: &[Token], name_index: usize) -> bool {
    match tokens.get(name_index + 1) {
        Some(token) if token.is_symbol('{') || token.is_symbol('<') || token.is_symbol('(') => true,
        Some(token) => matches!(token.word(), Some("extends" | "implements" | "permits")),
        None => false,
    }
}

pub(crate) fn parse_file(text: &str) -> Result<RawFile, SourceParseError> {
    let tokens = Lexer::new(text).tokenize().map_err(message)?;
    let mut package: Option<String> = None;
    let mut type_names: Vec<String> = Vec::new();
    let mut imports: Vec<RawImport> = Vec::new();
    // Token-index ranges of package/import declarations, kept
    // out of the fully-qualified reference scan.
    let mut excluded: Vec<(usize, usize)> = Vec::new();
    let mut depth: i32 = 0;
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.is_symbol('{') {
            depth += 1;
            index += 1;
            continue;
        }
        if token.is_symbol('}') {
            depth -= 1;
            if depth < 0 {
                return Err(message("unbalanced '}'"));
            }
            index += 1;
            continue;
        }
        if depth != 0 {
            index += 1;
            continue;
        }
        if token.is_word("package") {
            if package.is_some() {
                return Err(message("duplicate package declaration"));
            }
            if !imports.is_empty() || !type_names.is_empty() {
                return Err(message("package declaration after imports or types"));
            }
            let Some((name, wildcard, next)) = parse_dotted_name(&tokens, index + 1, false) else {
                return Err(message("malformed package declaration"));
            };
            if wildcard || !tokens.get(next).is_some_and(|t| t.is_symbol(';')) {
                return Err(message("malformed package declaration"));
            }
            excluded.push((index, next));
            package = Some(name);
            index = next + 1;
            continue;
        }
        if token.is_word("import") {
            if !type_names.is_empty() {
                return Err(message("import declaration after a type declaration"));
            }
            let start_line = token.line;
            let start_column = token.column;
            let mut cursor = index + 1;
            let is_static = tokens.get(cursor).is_some_and(|t| t.is_word("static"));
            if is_static {
                cursor += 1;
            }
            let Some((name, wildcard, next)) = parse_dotted_name(&tokens, cursor, true) else {
                return Err(message("malformed import declaration"));
            };
            let Some(semi) = tokens.get(next).filter(|t| t.is_symbol(';')) else {
                return Err(message("import declaration without ';'"));
            };
            excluded.push((index, next));
            imports.push(RawImport {
                is_static,
                wildcard,
                name,
                line: start_line,
                column: start_column,
                end_line: semi.line,
                end_column: semi.end_column,
            });
            index = next + 1;
            continue;
        }
        // Top-level type declaration: keyword followed by a type
        // name and a declaration leader. `.class` literals and
        // annotation usages are excluded by the neighbours.
        let prev_is_dot = index > 0 && tokens[index - 1].is_symbol('.');
        let prev_is_at = index > 0 && tokens[index - 1].is_symbol('@');
        let keyword = token.word().unwrap_or_default();
        let is_type_keyword = matches!(keyword, "class" | "interface" | "enum" | "record")
            && !prev_is_dot
            && !prev_is_at;
        let is_annotation_decl = token.is_symbol('@')
            && tokens
                .get(index + 1)
                .is_some_and(|t| t.is_word("interface"));
        if is_type_keyword || is_annotation_decl {
            let name_index = if is_annotation_decl {
                index + 2
            } else {
                index + 1
            };
            if let Some(name) = tokens.get(name_index).and_then(|t| t.word())
                && is_type_leader(&tokens, name_index)
            {
                type_names.push(name.to_string());
            }
        }
        index += 1;
    }
    if depth != 0 {
        return Err(message("unbalanced '{'"));
    }
    let Some(package) = package else {
        return Err(SourceParseError::MissingPackage);
    };
    // Fully-qualified references: maximal dotted identifier
    // sequences, outside package and import declarations.
    let mut references = Vec::new();
    let in_excluded = |at: usize| excluded.iter().any(|(lo, hi)| at >= *lo && at <= *hi);
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at].word().is_none() || in_excluded(at) {
            at += 1;
            continue;
        }
        let mut segments = vec![tokens[at].word().expect("checked").to_string()];
        let mut cursor = at;
        while tokens.get(cursor + 1).is_some_and(|t| t.is_symbol('.'))
            && tokens.get(cursor + 2).and_then(|t| t.word()).is_some()
        {
            segments.push(tokens[cursor + 2].word().expect("checked").to_string());
            cursor += 2;
        }
        if segments.len() >= 2 {
            references.push((
                segments.join("."),
                tokens[at].line,
                tokens[at].column,
                tokens[cursor].line,
                tokens[cursor].end_column,
            ));
            at = cursor + 1;
        } else {
            at += 1;
        }
    }
    Ok(RawFile {
        package,
        type_names,
        imports,
        references,
    })
}
