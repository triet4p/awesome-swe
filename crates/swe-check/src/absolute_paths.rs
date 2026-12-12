//! Declared absolute-path forms over newly added head content.
//!
//! The caller supplies the declared forms and deployment allows
//! (bound from the base policy), the rule binding, and one input
//! per changed regular file: its repo-relative POSIX path, exact
//! head bytes, and the head-side line ranges that are new relative
//! to the base pairing. This module is pure: it reads no files and
//! invents no paths, forms, or ranges. Only the declared forms are
//! searched for — an absolute path matching no declared prefix is
//! never reported. Only lines inside a supplied new range are
//! scanned, so unchanged lines and pure renames (empty ranges)
//! stay silent, while a file new to the scope arrives with
//! whole-file ranges and is scanned in full.
//!
//! A declared prefix is a rooted literal: POSIX-absolute
//! (`/home/alice/`, matched byte-for-byte, `/` only) or a Windows
//! drive path (`C:/Users/alice/` or `C:\Users\alice\`). Drive
//! matching is OS-independent: `/` and `\` are interchangeable
//! separators in both the declaration and the scanned text, and
//! the drive letter is ASCII-case-insensitive; every other
//! segment compares exactly. A match must sit at a segment
//! boundary on both sides: the character before it may not be a
//! path character (alphanumeric or one of `_.-/\\~`), which keeps
//! URLs, relative paths, and longer tokens from matching, and
//! the character after the matched prefix may not continue the
//! final segment, which keeps near-prefixes such as
//! `/home/alice2` or `/home/alice.txt` from matching.
//!
//! A deployment allow suppresses a match only as an exact
//! triple: the same form, the exact source path, and the exact
//! literal token found in the text (compared after the same
//! separator normalization, with no trailing separator). A
//! near-miss literal, the same literal in another source file,
//! or a directory token under an allowed file still fires.
//!
//! Findings carry the source path, line, column, rule id, and
//! form id — never the matched token, the declared prefix, or
//! the source line. One finding is produced per file, line, and
//! form, at the first non-allowed occurrence. Content that is
//! not text (invalid UTF-8 or containing a NUL) is skipped here;
//! signalling an in-scope undecodable target as incomplete
//! belongs to the caller, which owns the scope.

use std::borrow::Cow;

use crate::file_budget::is_text_blob;

/// Typed rule binding supplied by the caller from the rule catalog:
/// the id and severity stamped on every finding this evaluator
/// produces. The predicate itself owns no rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbsolutePathBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// One declared absolute-path form, bound by the caller from the
/// base declaration: a unique id, the repo-relative POSIX globs
/// the form applies to, and the rooted literal prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbsoluteFormInput {
    pub id: String,
    pub paths: Vec<String>,
    pub prefix: String,
}

/// One exact deployment allow: a single literal path in a single
/// source path may use the form it is bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentAllowInput {
    pub form: String,
    pub path: String,
    pub literal: String,
}

/// A contiguous span of new head lines (1-based start, line count),
/// mirroring the head-side ranges of the shared content delta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRange {
    pub start: u32,
    pub count: u32,
}

impl LineRange {
    fn contains(&self, line: u32) -> bool {
        line >= self.start && line < self.start.saturating_add(self.count)
    }
}

/// One changed regular file as fed to this evaluator: exact head
/// bytes plus the head-side ranges new relative to the base. A
/// pure rename carries empty ranges and scans nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbsolutePathFileInput {
    pub path: String,
    pub content: Vec<u8>,
    pub new_ranges: Vec<LineRange>,
}

/// One declared-form match on a new line. Carries location and
/// form identity only; the matched literal is never stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbsolutePathFinding {
    pub rule_id: String,
    pub severity: String,
    pub path: String,
    pub line: u32,
    /// 1-based character column of the match start.
    pub column: u32,
    pub form_id: String,
    pub message: String,
}

/// Judge one changed file against every declared form whose
/// globs cover its path, returning findings in line order (and,
/// within a line, declaration order of the forms).
pub fn check_file(
    input: &AbsolutePathFileInput,
    forms: &[AbsoluteFormInput],
    deployment_allow: &[DeploymentAllowInput],
    binding: &AbsolutePathBinding<'_>,
) -> Vec<AbsolutePathFinding> {
    let prepared: Vec<PreparedForm<'_>> = forms
        .iter()
        .filter(|form| {
            form.paths
                .iter()
                .any(|glob| glob_matches(glob, &input.path))
        })
        .filter_map(PreparedForm::parse)
        .collect();
    if prepared.is_empty() || input.new_ranges.is_empty() || !is_text_blob(&input.content) {
        return Vec::new();
    }
    let Ok(text) = std::str::from_utf8(&input.content) else {
        return Vec::new();
    };
    let has_drive = prepared.iter().any(|form| form.is_drive);
    let mut findings = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line_no = (index as u32).saturating_add(1);
        if !input.new_ranges.iter().any(|range| range.contains(line_no)) {
            continue;
        }
        // Drive matching folds `\` to `/` (same byte length, so
        // offsets and columns are unaffected); build that view
        // once per line, only when a drive form applies.
        let drive_line: Cow<'_, str> = if has_drive && line.contains('\\') {
            Cow::Owned(line.replace('\\', "/"))
        } else {
            Cow::Borrowed(line)
        };
        for form in &prepared {
            let haystack: &str = if form.is_drive { &drive_line } else { line };
            if let Some(column) = form.first_denied_column(haystack, &input.path, deployment_allow)
            {
                findings.push(AbsolutePathFinding {
                    rule_id: binding.rule_id.to_string(),
                    severity: binding.severity.to_string(),
                    path: input.path.clone(),
                    line: line_no,
                    column,
                    form_id: form.form.id.clone(),
                    message: format!(
                        "absolute-path: declared form {:?} matched at {}:{line_no}",
                        form.form.id, input.path
                    ),
                });
            }
        }
    }
    findings
}

/// Judge every changed file, keeping findings in input order.
pub fn check_files(
    inputs: &[AbsolutePathFileInput],
    forms: &[AbsoluteFormInput],
    deployment_allow: &[DeploymentAllowInput],
    binding: &AbsolutePathBinding<'_>,
) -> Vec<AbsolutePathFinding> {
    inputs
        .iter()
        .flat_map(|input| check_file(input, forms, deployment_allow, binding))
        .collect()
}

/// A declared prefix reduced to its matchable core: trailing
/// separators removed, drive separators normalized to `/`, and
/// the drive letter lowercased. `None` when the declared prefix
/// is not a rooted literal of a supported kind; such a form
/// never matches.
struct PreparedForm<'a> {
    form: &'a AbsoluteFormInput,
    core: String,
    is_drive: bool,
}

impl<'a> PreparedForm<'a> {
    fn parse(form: &'a AbsoluteFormInput) -> Option<Self> {
        let prefix = form.prefix.as_str();
        let bytes = prefix.as_bytes();
        let is_drive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'/' || bytes[2] == b'\\');
        if is_drive {
            // Separators fold to `/`; only the drive letter folds
            // case, every other segment stays exact.
            let normalized = prefix.trim_end_matches(['/', '\\']).replace('\\', "/");
            let mut bytes = normalized.into_bytes();
            bytes[0] = bytes[0].to_ascii_lowercase();
            let core = String::from_utf8(bytes).ok()?;
            return Some(Self {
                form,
                core,
                is_drive: true,
            });
        }
        if prefix.starts_with('/') && !prefix.contains('\\') {
            let core = prefix.trim_end_matches('/').to_string();
            if core.len() > 1 {
                return Some(Self {
                    form,
                    core,
                    is_drive: false,
                });
            }
        }
        None
    }

    /// Column (1-based, in characters) of the first occurrence of
    /// this form on `haystack` that no deployment allow covers.
    /// For drive forms the caller passes the separator-folded
    /// view of the line; offsets match the original line.
    fn first_denied_column(
        &self,
        haystack: &str,
        source_path: &str,
        deployment_allow: &[DeploymentAllowInput],
    ) -> Option<u32> {
        for start in occurrences(haystack, &self.core, self.is_drive) {
            if !left_boundary_ok(haystack, start)
                || !right_boundary_ok(haystack, start + self.core.len())
            {
                continue;
            }
            if self.is_allowed(haystack, start, source_path, deployment_allow) {
                continue;
            }
            return Some((haystack[..start].chars().count() as u32).saturating_add(1));
        }
        None
    }

    fn is_allowed(
        &self,
        haystack: &str,
        start: usize,
        source_path: &str,
        deployment_allow: &[DeploymentAllowInput],
    ) -> bool {
        let token = token_at(haystack, start);
        if token.is_empty() {
            return false;
        }
        let token = normalize_literal(token.trim_end_matches('/'), self.is_drive);
        deployment_allow.iter().any(|allow| {
            allow.form == self.form.id
                && allow.path == source_path
                && normalize_literal(&allow.literal, self.is_drive).trim_end_matches('/')
                    == token.trim_end_matches('/')
        })
    }
}

/// Every byte start where `core` occurs in `haystack`. For drive
/// forms the leading letter matches ASCII-case-insensitively;
/// the search then keys on the remainder of the core.
fn occurrences(haystack: &str, core: &str, is_drive: bool) -> Vec<usize> {
    let mut starts = Vec::new();
    if core.is_empty() || core.len() > haystack.len() {
        return starts;
    }
    if !is_drive {
        let mut from = 0;
        while let Some(found) = haystack[from..].find(core) {
            let start = from + found;
            starts.push(start);
            from = start + core.len();
        }
        return starts;
    }
    let Some(rest) = core.get(1..) else {
        return starts;
    };
    let mut from = 1;
    while let Some(found) = haystack[from..].find(rest) {
        let letter = from + found - 1;
        if haystack.as_bytes()[letter].eq_ignore_ascii_case(&core.as_bytes()[0]) {
            starts.push(letter);
        }
        from = letter + core.len();
    }
    starts
}

/// The character before a match must not continue a larger path
/// token: alphanumerics and `_.-/\\~` join path segments, so a
/// match behind one belongs to a URL, a relative path, or a
/// longer token rather than standing at a segment boundary.
fn left_boundary_ok(line: &str, start: usize) -> bool {
    match line[..start].chars().next_back() {
        None => true,
        Some(prev) => {
            !prev.is_alphanumeric() && !matches!(prev, '_' | '.' | '-' | '/' | '\\' | '~')
        }
    }
}

/// The character after the matched prefix must end the final
/// segment: a separator or a token delimiter passes; a character
/// that continues the segment (alphanumeric or one of `._-~:\\@%+`)
/// makes the match a near-prefix of a different path.
fn right_boundary_ok(haystack: &str, end: usize) -> bool {
    match haystack[end..].chars().next() {
        None => true,
        Some(next) => {
            next == '/'
                || (!next.is_alphanumeric()
                    && !matches!(next, '_' | '.' | '-' | '~' | ':' | '\\' | '@' | '%' | '+'))
        }
    }
}

/// The maximal path token starting at a match: characters up to
/// the next whitespace, quote, or bracket punctuation. Used only
/// for exact deployment-allow comparison; never reported.
fn token_at(haystack: &str, start: usize) -> &str {
    let end = haystack[start..]
        .find(|c: char| {
            c.is_whitespace()
                || c.is_control()
                || matches!(
                    c,
                    '"' | '\''
                        | '`'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | '<'
                        | '>'
                        | ','
                        | ';'
                        | '|'
                )
        })
        .map_or(haystack.len(), |offset| start + offset);
    &haystack[start..end]
}

/// Normalize a deployment literal for comparison under the same
/// rules as a declared prefix of its form kind: drive separators
/// fold to `/` and the drive letter folds case; POSIX literals
/// compare exactly.
fn normalize_literal(literal: &str, is_drive: bool) -> Cow<'_, str> {
    if !is_drive {
        return Cow::Borrowed(literal);
    }
    let mut normalized = literal.replace('\\', "/").into_bytes();
    if normalized.len() >= 2 && normalized[1] == b':' {
        normalized[0] = normalized[0].to_ascii_lowercase();
    }
    Cow::Owned(String::from_utf8(normalized).unwrap_or_else(|_| literal.to_string()))
}

/// Case-sensitive portable glob match under the shared scope
/// semantics: `*` never crosses `/`, a whole-segment `**` does
/// (a trailing `/**` needs at least one segment below it).
/// Invalid patterns or paths never match.
fn glob_matches(pattern: &str, path: &str) -> bool {
    if !valid_glob(pattern) || !valid_posix_path(path) {
        return false;
    }
    let pat: Vec<&str> = pattern.split('/').collect();
    let segs: Vec<&str> = path.split('/').collect();
    match_segments(&pat, &segs)
}

fn valid_glob(pattern: &str) -> bool {
    valid_posix_path(pattern)
        && !pattern
            .split('/')
            .any(|seg| seg.contains("**") && seg != "**")
}

fn valid_posix_path(path: &str) -> bool {
    if path.is_empty()
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path.starts_with('/')
    {
        return false;
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return false;
    }
    !path
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
    let Some((head, rest)) = pat.split_first() else {
        return path.is_empty();
    };
    if *head == "**" {
        if rest.is_empty() {
            return !path.is_empty();
        }
        return (0..=path.len()).any(|skip| match_segments(rest, &path[skip..]));
    }
    let Some((first, path_rest)) = path.split_first() else {
        return false;
    };
    segment_matches(head.as_bytes(), first.as_bytes()) && match_segments(rest, path_rest)
}

fn segment_matches(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let (mut star, mut retry) = (usize::MAX, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == b'*' || pattern[p] == text[t]) {
            if pattern[p] == b'*' {
                star = p;
                retry = t;
                p += 1;
            } else {
                p += 1;
                t += 1;
            }
        } else if star != usize::MAX {
            p = star + 1;
            retry += 1;
            t = retry;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|b| *b == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> AbsolutePathBinding<'static> {
        AbsolutePathBinding {
            rule_id: "HYG-001",
            severity: "error",
        }
    }

    fn form(id: &str, paths: &[&str], prefix: &str) -> AbsoluteFormInput {
        AbsoluteFormInput {
            id: id.to_string(),
            paths: paths.iter().map(|path| path.to_string()).collect(),
            prefix: prefix.to_string(),
        }
    }

    fn allow(form: &str, path: &str, literal: &str) -> DeploymentAllowInput {
        DeploymentAllowInput {
            form: form.to_string(),
            path: path.to_string(),
            literal: literal.to_string(),
        }
    }

    /// A changed file whose whole content is new (an add, or a
    /// rename/copy into scope paired from outside it).
    fn whole_file(path: &str, content: &str) -> AbsolutePathFileInput {
        let lines = content.lines().count() as u32;
        AbsolutePathFileInput {
            path: path.to_string(),
            content: content.as_bytes().to_vec(),
            new_ranges: vec![LineRange {
                start: 1,
                count: lines,
            }],
        }
    }

    fn on_lines(path: &str, content: &str, ranges: &[(u32, u32)]) -> AbsolutePathFileInput {
        AbsolutePathFileInput {
            path: path.to_string(),
            content: content.as_bytes().to_vec(),
            new_ranges: ranges
                .iter()
                .map(|(start, count)| LineRange {
                    start: *start,
                    count: *count,
                })
                .collect(),
        }
    }

    #[test]
    fn posix_form_fires_with_exact_location_and_never_echoes_the_token() {
        let forms = vec![form("home", &["config/**"], "/home/alice/")];
        let file = whole_file(
            "config/settings.toml",
            "title = \"clean\"\npath = \"/home/alice/secret.toml\"\n",
        );
        let findings = check_file(&file, &forms, &[], &binding());
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.rule_id, "HYG-001");
        assert_eq!(finding.severity, "error");
        assert_eq!(finding.path, "config/settings.toml");
        assert_eq!(finding.line, 2);
        // `path = "` is eight characters; the token starts ninth.
        assert_eq!(finding.column, 9);
        assert_eq!(finding.form_id, "home");
        let rendered = format!("{finding:?}");
        for leaked in ["/home/alice", "secret.toml"] {
            assert!(!finding.message.contains(leaked), "{}", finding.message);
            assert!(!rendered.contains(leaked), "{rendered}");
        }
    }

    #[test]
    fn posix_and_drive_forms_match_in_both_separator_spellings_on_any_os() {
        // The declared spellings may use either separator; the
        // scanned text may use the other. Matching is over the
        // literal text, never over OS path components.
        let posix = form("home", &["config/**"], "/home/alice/");
        let posix_file = whole_file("config/a.toml", "p = \"/home/alice/deep/x.toml\"\n");
        assert_eq!(
            check_file(&posix_file, std::slice::from_ref(&posix), &[], &binding()).len(),
            1
        );

        for declared in ["C:/Users/alice/", "C:\\Users\\alice\\"] {
            let drive = form("win-home", &["src/**"], declared);
            for text in [
                "p = \"C:/Users/alice/deep/x.txt\"",
                "p = \"C:\\Users\\alice\\deep\\x.txt\"",
                "p = \"c:/Users/alice/deep/x.txt\"",
            ] {
                let file = whole_file("src/main.txt", &format!("{text}\n"));
                let findings = check_file(&file, std::slice::from_ref(&drive), &[], &binding());
                assert_eq!(findings.len(), 1, "declared {declared:?} text {text:?}");
                assert_eq!(findings[0].form_id, "win-home");
                assert_eq!(findings[0].line, 1);
                assert!(
                    !findings[0].message.contains("alice"),
                    "{}",
                    findings[0].message
                );
            }
        }
    }

    #[test]
    fn deployment_allow_triple_wins_exactly_and_near_misses_still_fire() {
        let forms = vec![form("home", &["config/**"], "/home/alice/")];
        let allows = vec![allow(
            "home",
            "config/settings.toml",
            "/home/alice/deploy/settings.toml",
        )];
        // The exact triple: allowed.
        let exact = whole_file(
            "config/settings.toml",
            "path = \"/home/alice/deploy/settings.toml\"\n",
        );
        assert!(check_file(&exact, &forms, &allows, &binding()).is_empty());
        // Near-miss literal in the allowed source: still fires.
        let near = whole_file(
            "config/settings.toml",
            "path = \"/home/alice/deploy/settings.toml.bak\"\n",
        );
        assert_eq!(check_file(&near, &forms, &allows, &binding()).len(), 1);
        // The allowed literal in a different source file: fires.
        let elsewhere = whole_file(
            "config/other.toml",
            "path = \"/home/alice/deploy/settings.toml\"\n",
        );
        assert_eq!(check_file(&elsewhere, &forms, &allows, &binding()).len(), 1);
        // A directory token under the allowed file is not the
        // exact literal: fires.
        let directory = whole_file("config/settings.toml", "path = \"/home/alice/deploy/\"\n");
        assert_eq!(check_file(&directory, &forms, &allows, &binding()).len(), 1);
    }

    #[test]
    fn drive_deployment_allow_folds_only_the_drive_letter() {
        let forms = vec![form("win-home", &["config/**"], "C:\\Users\\alice\\")];
        let allows = vec![allow(
            "win-home",
            "config/settings.toml",
            "C:\\Users\\alice\\deploy\\settings.toml",
        )];
        // Exact declared literal and its drive-letter case variant,
        // in either separator spelling, are allowed.
        for text in [
            "p = 'C:\\Users\\alice\\deploy\\settings.toml'\n",
            "p = 'c:\\Users\\alice\\deploy\\settings.toml'\n",
            "p = 'C:/Users/alice/deploy/settings.toml'\n",
        ] {
            let file = whole_file("config/settings.toml", text);
            assert!(
                check_file(&file, &forms, &allows, &binding()).is_empty(),
                "{text}"
            );
        }
        // A different rest-of-token is not the exact literal: fires.
        let near = whole_file(
            "config/settings.toml",
            "p = 'C:\\Users\\alice\\deploy2\\settings.toml'\n",
        );
        assert_eq!(check_file(&near, &forms, &allows, &binding()).len(), 1);
    }

    #[test]
    fn url_relative_near_prefix_and_undeclared_paths_do_not_fire() {
        let forms = vec![
            form("home", &["config/**"], "/home/alice/"),
            form("win-home", &["config/**"], "C:\\Users\\alice\\"),
        ];
        let content = "\
            url = \"https://example.com/home/alice/x.toml\"\n\
            rel = \"docs/home/alice/x.toml\"\n\
            up = \"../home/alice/x.toml\"\n\
            dot = \"./home/alice/x.toml\"\n\
            bare = \"home/alice/x.toml\"\n\
            sibling = \"/home/alice2/x.toml\"\n\
            dashed = \"/home/alice-old/x.toml\"\n\
            suffixed = \"/home/alice.toml\"\n\
            joined = \"prefix/home/alice/x.toml\"\n\
            undeclared = \"/etc/passwd\"\n\
            windrive = \"XC:/Users/alice/x.txt\"\n\
            winsibling = \"C:/Users/alice2/x.txt\"\n\
            ";
        let file = whole_file("config/settings.toml", content);
        assert!(check_file(&file, &forms, &[], &binding()).is_empty());
    }

    #[test]
    fn unchanged_lines_and_empty_ranges_do_not_fire_new_lines_do() {
        let forms = vec![form("home", &["config/**"], "/home/alice")];
        let content =
            "clean = 1\npath = \"/home/alice/x.toml\"\nmore = 2\npath = \"/home/alice/y.toml\"\n";
        // Only the last line is new; the unchanged match on line 2
        // stays silent.
        let edited = on_lines("config/settings.toml", content, &[(4, 1)]);
        let findings = check_file(&edited, &forms, &[], &binding());
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line, 4);
        // A pure rename carries no new ranges: nothing re-fires.
        let renamed = on_lines("config/settings.toml", content, &[]);
        assert!(check_file(&renamed, &forms, &[], &binding()).is_empty());
        // Whole-file ranges (a file entering scope) scan it all.
        let entered = whole_file("config/settings.toml", content);
        assert_eq!(check_file(&entered, &forms, &[], &binding()).len(), 2);
    }

    #[test]
    fn out_of_scope_paths_and_nontext_content_do_not_fire() {
        let forms = vec![form("home", &["config/**"], "/home/alice/")];
        let outside = whole_file("docs/readme.md", "see /home/alice/x.md\n");
        assert!(check_file(&outside, &forms, &[], &binding()).is_empty());
        let sibling = whole_file("config2/settings.toml", "p = \"/home/alice/x\"\n");
        assert!(check_file(&sibling, &forms, &[], &binding()).is_empty());

        let mut binary = b"p = \"/home/alice/x\"\n".to_vec();
        binary.push(0);
        let nul = AbsolutePathFileInput {
            path: "config/settings.toml".to_string(),
            content: binary,
            new_ranges: vec![LineRange { start: 1, count: 1 }],
        };
        assert!(check_file(&nul, &forms, &[], &binding()).is_empty());

        let undecodable = AbsolutePathFileInput {
            path: "config/settings.toml".to_string(),
            content: vec![0xff, 0xfe, b'/', b'h'],
            new_ranges: vec![LineRange { start: 1, count: 1 }],
        };
        assert!(check_file(&undecodable, &forms, &[], &binding()).is_empty());
    }

    #[test]
    fn multiple_lines_and_forms_report_in_order_once_per_line_and_form() {
        let forms = vec![
            form("home", &["config/**"], "/home/alice/"),
            form("win-home", &["config/**"], "C:/Users/alice/"),
        ];
        // Two matches of one form on line 1 collapse to one
        // finding at the first; line 2 carries the drive form.
        let content =
            "a = \"/home/alice/one\" \"/home/alice/two\"\r\nb = \"C:\\Users\\alice\\three\"\n";
        let file = whole_file("config/settings.toml", content);
        let findings = check_files(&[file], &forms, &[], &binding());
        assert_eq!(findings.len(), 2);
        assert_eq!(
            (findings[0].line, findings[0].form_id.as_str()),
            (1, "home")
        );
        assert_eq!(findings[0].column, 6);
        assert_eq!(
            (findings[1].line, findings[1].form_id.as_str()),
            (2, "win-home")
        );
    }
}
