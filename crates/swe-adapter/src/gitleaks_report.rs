//! Native Gitleaks JSON report decoding and run evaluation.
//!
//! Only allowlisted fields are read: `RuleID`, `File`, and the four
//! span coordinates. `Match` and `Secret` are accepted only when
//! present-and-redacted and are never retained; every other field
//! — description, entropy, fingerprint, snippet — is skipped
//! without being stored, so no native payload text can leak into a
//! run, a reason, or a debug rendering. Malformed reports decode
//! to a bare `Err(())`.
//!
//! [`evaluate`] then validates the whole report against the
//! scanned input before any old-match filtering: an undeclared
//! detector, an unmappable file, or an invalid span fails the run
//! with a fixed reason.

use super::{GitleaksFinding, GitleaksRun, GitleaksRunStatus, GitleaksTarget, REDACTED};

/// One native match reduced to its allowlisted fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NativeMatch {
    pub(crate) rule_id: String,
    pub(crate) file: String,
    pub(crate) start_line: u32,
    pub(crate) end_line: u32,
    pub(crate) start_column: u32,
    pub(crate) end_column: u32,
}

/// Host-assigned neutral scratch filename for target `index`:
/// never a candidate basename, so no candidate metadata reaches
/// the native tool.
pub(crate) fn neutral_name(index: usize) -> String {
    format!("blob{index:04}")
}

/// Decide a run from one finished scan process. Pure, so the
/// exit/report contract is testable without spawning anything.
pub(crate) fn evaluate(
    exit_code: Option<i32>,
    stdout: &[u8],
    timed_out: bool,
    version: String,
    targets: &[GitleaksTarget],
    rule_ids: &[String],
    scan_root_text: &str,
) -> GitleaksRun {
    let target_strings: Vec<String> = targets.iter().map(|t| t.path.clone()).collect();
    let rule_strings: Vec<String> = rule_ids.to_vec();
    let failed = |native_exit, reason: &'static str| GitleaksRun {
        status: GitleaksRunStatus::Failed,
        version: Some(version.clone()),
        native_exit,
        targets: target_strings.clone(),
        rule_ids: rule_strings.clone(),
        findings: Vec::new(),
        old_matches: 0,
        reason: Some(reason.to_string()),
    };
    if timed_out {
        return failed(None, "Gitleaks scan timed out");
    }
    match exit_code {
        Some(0) | Some(23) => {}
        Some(_) => return failed(exit_code, "Gitleaks scan exited unexpectedly"),
        None => return failed(None, "Gitleaks scan gave no exit code"),
    }
    let matches = match parse_report(stdout) {
        Ok(matches) => matches,
        Err(()) => return failed(exit_code, "Gitleaks report was invalid"),
    };
    if (exit_code == Some(0)) != matches.is_empty() {
        return failed(exit_code, "Gitleaks exit code and report disagree");
    }
    let root = scan_root_text.trim_end_matches('/');
    let mut findings = Vec::new();
    let mut old_matches = 0usize;
    for matched in &matches {
        if !rule_strings.iter().any(|id| id == &matched.rule_id) {
            return failed(exit_code, "Gitleaks reported an undeclared detector");
        }
        let Some(index) = target_index(&matched.file, root, targets.len()) else {
            return failed(
                exit_code,
                "Gitleaks reported a match outside the scanned input",
            );
        };
        let target = &targets[index];
        if !valid_span(matched, target) {
            return failed(exit_code, "Gitleaks reported an invalid match span");
        }
        let is_new = target.whole_file
            || target
                .new_ranges
                .iter()
                .any(|r| r.intersects(matched.start_line, matched.end_line));
        if is_new {
            findings.push(GitleaksFinding {
                rule_id: matched.rule_id.clone(),
                path: target.path.clone(),
                start_line: matched.start_line,
                end_line: matched.end_line,
                start_column: matched.start_column,
                end_column: matched.end_column,
                redacted: REDACTED,
            });
        } else {
            old_matches += 1;
        }
    }
    GitleaksRun {
        status: GitleaksRunStatus::Completed,
        version: Some(version),
        native_exit: exit_code,
        targets: target_strings,
        rule_ids: rule_strings,
        findings,
        old_matches,
        reason: None,
    }
}

/// Map a native report file path back to a target index through
/// the neutral scratch names. Pure string work on `/`-normalized
/// paths so the mapping is identical on every host OS.
fn target_index(file: &str, scan_root_text: &str, target_count: usize) -> Option<usize> {
    let normalized = file.replace('\\', "/").to_lowercase();
    let root = scan_root_text.to_lowercase();
    let rest = normalized.strip_prefix(&root)?.strip_prefix('/')?;
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    (0..target_count).find(|index| neutral_name(*index) == rest)
}

fn valid_span(matched: &NativeMatch, target: &GitleaksTarget) -> bool {
    matched.start_line >= 1
        && matched.end_line >= matched.start_line
        && matched.end_line <= line_count(&target.content)
        && matched.start_column >= 1
        && matched.end_column >= 1
        && (matched.end_line > matched.start_line || matched.end_column >= matched.start_column)
}

fn line_count(content: &[u8]) -> u32 {
    let newlines = content.iter().filter(|b| **b == b'\n').count();
    let lines = newlines + usize::from(!content.is_empty() && content.last() != Some(&b'\n'));
    u32::try_from(lines).unwrap_or(u32::MAX)
}

/// Parse a Gitleaks JSON report from the child's stdout pipe. An
/// empty or whitespace-only report and `[]` both decode to no
/// matches; agreement with the native exit is [`evaluate`]'s call.
pub(crate) fn parse_report(stdout: &[u8]) -> Result<Vec<NativeMatch>, ()> {
    let text = std::str::from_utf8(stdout).map_err(|_| ())?;
    let mut cursor = Cursor::new(text);
    cursor.skip_ws();
    if cursor.at_end() {
        return Ok(Vec::new());
    }
    let matches = cursor.array_of_matches()?;
    cursor.skip_ws();
    if !cursor.at_end() {
        return Err(());
    }
    Ok(matches)
}

/// The literal a fully redacted native `Match`/`Secret` carries.
const REDACTED_LITERAL: &str = "REDACTED";

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn at_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Result<u8, ()> {
        self.bytes.get(self.pos).copied().ok_or(())
    }

    fn expect(&mut self, byte: u8) -> Result<(), ()> {
        if self.peek()? == byte {
            self.pos += 1;
            Ok(())
        } else {
            Err(())
        }
    }

    /// After a value: consume `,` (more follow) or the closing byte.
    fn next_or_done(&mut self, close: u8) -> Result<bool, ()> {
        self.skip_ws();
        match self.peek()? {
            b',' => {
                self.pos += 1;
                self.skip_ws();
                Ok(true)
            }
            byte if byte == close => {
                self.pos += 1;
                Ok(false)
            }
            _ => Err(()),
        }
    }

    fn literal(&mut self, text: &str) -> Result<(), ()> {
        if self.bytes[self.pos..].starts_with(text.as_bytes()) {
            self.pos += text.len();
            Ok(())
        } else {
            Err(())
        }
    }

    /// Raw JSON number token, validated by the consumer.
    fn number_raw(&mut self) -> Result<&'a str, ()> {
        let start = self.pos;
        while self.pos < self.bytes.len()
            && matches!(
                self.bytes[self.pos],
                b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
            )
        {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(());
        }
        std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| ())
    }

    /// A JSON number that must be a plain unsigned integer token:
    /// no sign, fraction, exponent, or leading zero, fitting `u32`.
    fn unsigned(&mut self) -> Result<u32, ()> {
        let token = self.number_raw()?;
        if token.is_empty()
            || !token.bytes().all(|b| b.is_ascii_digit())
            || (token.len() > 1 && token.starts_with('0'))
        {
            return Err(());
        }
        token.parse().map_err(|_| ())
    }

    fn string(&mut self) -> Result<String, ()> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            match self.peek()? {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    self.escape(&mut out)?;
                }
                0x00..=0x1F => return Err(()),
                _ => {
                    let rest = std::str::from_utf8(&self.bytes[self.pos..]).map_err(|_| ())?;
                    let ch = rest.chars().next().ok_or(())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<(), ()> {
        match self.peek()? {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{0008}'),
            b'f' => out.push('\u{000C}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                self.pos += 1;
                let first = self.hex4()?;
                if (0xD800..0xDC00).contains(&first) {
                    if !self.bytes[self.pos..].starts_with(b"\\u") {
                        return Err(());
                    }
                    self.pos += 2;
                    let second = self.hex4()?;
                    if !(0xDC00..0xE000).contains(&second) {
                        return Err(());
                    }
                    let combined = 0x1_0000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                    out.push(char::from_u32(combined).ok_or(())?);
                } else if (0xDC00..0xE000).contains(&first) {
                    return Err(());
                } else {
                    out.push(char::from_u32(first).ok_or(())?);
                }
                return Ok(());
            }
            _ => return Err(()),
        }
        self.pos += 1;
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, ()> {
        let mut value = 0u32;
        for _ in 0..4 {
            let byte = self.peek()?;
            let digit = (byte as char).to_digit(16).ok_or(())?;
            value = value * 16 + digit;
            self.pos += 1;
        }
        Ok(value)
    }

    /// Skip one JSON value without retaining any of it.
    fn skip_value(&mut self, depth: usize) -> Result<(), ()> {
        if depth > 64 {
            return Err(());
        }
        self.skip_ws();
        match self.peek()? {
            b'"' => {
                self.string()?;
                Ok(())
            }
            b'{' => {
                self.pos += 1;
                self.skip_ws();
                if self.peek()? == b'}' {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_ws();
                    self.string()?;
                    self.skip_ws();
                    self.expect(b':')?;
                    self.skip_value(depth + 1)?;
                    if !self.next_or_done(b'}')? {
                        return Ok(());
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                self.skip_ws();
                if self.peek()? == b']' {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    if !self.next_or_done(b']')? {
                        return Ok(());
                    }
                }
            }
            b't' => self.literal("true"),
            b'f' => self.literal("false"),
            b'n' => self.literal("null"),
            _ => {
                self.number_raw()?;
                Ok(())
            }
        }
    }

    fn array_of_matches(&mut self) -> Result<Vec<NativeMatch>, ()> {
        self.expect(b'[')?;
        self.skip_ws();
        let mut matches = Vec::new();
        if self.peek()? == b']' {
            self.pos += 1;
            return Ok(matches);
        }
        loop {
            matches.push(self.match_object()?);
            if !self.next_or_done(b']')? {
                return Ok(matches);
            }
        }
    }

    fn match_object(&mut self) -> Result<NativeMatch, ()> {
        self.expect(b'{')?;
        self.skip_ws();
        let mut rule_id: Option<String> = None;
        let mut file: Option<String> = None;
        let mut start_line: Option<u32> = None;
        let mut end_line: Option<u32> = None;
        let mut start_column: Option<u32> = None;
        let mut end_column: Option<u32> = None;
        let mut match_seen = false;
        let mut secret_seen = false;
        if self.peek()? == b'}' {
            self.pos += 1;
            return Err(());
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            self.skip_ws();
            self.expect(b':')?;
            self.skip_ws();
            match key.as_str() {
                "RuleID" => {
                    let value = self.string()?;
                    if rule_id.replace(value).is_some() {
                        return Err(());
                    }
                }
                "File" => {
                    let value = self.string()?;
                    if file.replace(value).is_some() {
                        return Err(());
                    }
                }
                "StartLine" => {
                    let value = self.unsigned()?;
                    if start_line.replace(value).is_some() {
                        return Err(());
                    }
                }
                "EndLine" => {
                    let value = self.unsigned()?;
                    if end_line.replace(value).is_some() {
                        return Err(());
                    }
                }
                "StartColumn" => {
                    let value = self.unsigned()?;
                    if start_column.replace(value).is_some() {
                        return Err(());
                    }
                }
                "EndColumn" => {
                    let value = self.unsigned()?;
                    if end_column.replace(value).is_some() {
                        return Err(());
                    }
                }
                // Accepted only fully redacted, never retained.
                "Match" if !match_seen => {
                    match_seen = true;
                    if self.string()? != REDACTED_LITERAL {
                        return Err(());
                    }
                }
                "Secret" if !secret_seen => {
                    secret_seen = true;
                    if self.string()? != REDACTED_LITERAL {
                        return Err(());
                    }
                }
                _ => self.skip_value(0)?,
            }
            if !self.next_or_done(b'}')? {
                break;
            }
        }
        Ok(NativeMatch {
            rule_id: rule_id.ok_or(())?,
            file: file.ok_or(())?,
            start_line: start_line.ok_or(())?,
            end_line: end_line.ok_or(())?,
            start_column: start_column.ok_or(())?,
            end_column: end_column.ok_or(())?,
        })
    }
}
