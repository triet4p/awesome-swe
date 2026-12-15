//! Use-case seam over an already-resolved changed-path set.
//!
//! The caller supplies every changed path — both ends of a
//! rename or copy, deleted paths included — plus the `allow`,
//! `deny`, and `exclude` globs of the approved seam, all bound from
//! the caller. This module is pure: it reads no files, resolves no
//! refs, and follows no links. Whether a seam is approved is the
//! caller's decision; this predicate only narrows further.
//!
//! Per path, in order: an `exclude` match removes the path from
//! the seam check entirely; a `deny` match then blocks even when
//! `allow` also matches; a path matching no `allow` pattern
//! blocks as outside the seam. Nothing is exempt by implication:
//! config, lockfile, and CI paths are judged like any other path,
//! and a generated-looking path is skipped only when an explicit
//! `exclude` pattern matches it. Exclusion here never disables
//! any other check the caller runs over the same path set.
//!
//! Patterns are case-sensitive repo-relative POSIX globs under
//! the shared scope semantics: `*` never crosses `/` and a
//! whole-segment `**` does. Invalid patterns or paths never
//! match, so an invalid changed path falls through to the
//! outside-seam finding rather than passing silently.

pub mod change_surface;

use std::collections::HashSet;

/// Typed rule binding supplied by the caller from the rule catalog:
/// the id and severity stamped on every finding this evaluator
/// produces. The predicate itself owns no rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeamBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// Why one changed path was blocked by the seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeamFindingKind {
    /// The path matched a `deny` pattern; deny wins over `allow`.
    Denied,
    /// The path matched no `allow` pattern.
    OutsideSeam,
}

impl SeamFindingKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Denied => "denied",
            Self::OutsideSeam => "outside-seam",
        }
    }
}

/// One changed path blocked by the seam. `pattern` is the first
/// matching `deny` glob for a denied path, and `None` for a path
/// that matched no `allow` pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeamFinding {
    pub rule_id: String,
    pub severity: String,
    pub path: String,
    pub kind: SeamFindingKind,
    pub pattern: Option<String>,
    pub message: String,
}

/// Judge each changed path against the seam globs, returning one
/// finding per blocked path in input order. Duplicates are judged
/// once. Excluded paths produce no finding; every other path must
/// match `allow` and match no `deny` pattern.
pub fn check_seam(
    changed_paths: &[impl AsRef<str>],
    allow: &[impl AsRef<str>],
    deny: &[impl AsRef<str>],
    exclude: &[impl AsRef<str>],
    binding: &SeamBinding<'_>,
) -> Vec<SeamFinding> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut findings = Vec::new();
    for changed in changed_paths {
        let path = changed.as_ref();
        if !seen.insert(path) {
            continue;
        }
        // Exclusion is consulted first: an excluded path is
        // removed from the seam check, whatever else matches.
        if exclude
            .iter()
            .any(|pattern| glob_matches(pattern.as_ref(), path))
        {
            continue;
        }
        // Deny wins over allow: a denied path blocks even when an
        // allow pattern matches it too.
        if let Some(pattern) = deny
            .iter()
            .map(|pattern| pattern.as_ref())
            .find(|pattern| glob_matches(pattern, path))
        {
            findings.push(SeamFinding {
                rule_id: binding.rule_id.to_string(),
                severity: binding.severity.to_string(),
                path: path.to_string(),
                kind: SeamFindingKind::Denied,
                pattern: Some(pattern.to_string()),
                message: format!("seam: path {path:?} matches denied pattern {pattern:?}"),
            });
            continue;
        }
        if !allow
            .iter()
            .any(|pattern| glob_matches(pattern.as_ref(), path))
        {
            findings.push(SeamFinding {
                rule_id: binding.rule_id.to_string(),
                severity: binding.severity.to_string(),
                path: path.to_string(),
                kind: SeamFindingKind::OutsideSeam,
                pattern: None,
                message: format!("seam: path {path:?} is outside the seam"),
            });
        }
    }
    findings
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

    fn binding() -> SeamBinding<'static> {
        SeamBinding {
            rule_id: "SCP-004",
            severity: "error",
        }
    }

    fn judge(
        changed: impl AsRef<[&'static str]>,
        allow: impl AsRef<[&'static str]>,
        deny: impl AsRef<[&'static str]>,
        exclude: impl AsRef<[&'static str]>,
    ) -> Vec<SeamFinding> {
        check_seam(
            changed.as_ref(),
            allow.as_ref(),
            deny.as_ref(),
            exclude.as_ref(),
            &binding(),
        )
    }

    fn verdicts(findings: &[SeamFinding]) -> Vec<(&str, SeamFindingKind, Option<&str>)> {
        findings
            .iter()
            .map(|finding| {
                (
                    finding.path.as_str(),
                    finding.kind,
                    finding.pattern.as_deref(),
                )
            })
            .collect()
    }

    #[test]
    fn deny_inside_allow_blocks_with_the_deny_pattern() {
        let findings = judge(
            ["src/core/lexer.rs", "src/parser/ok.rs"],
            ["src/**"],
            ["src/core/**"],
            [] as [&str; 0],
        );
        assert_eq!(
            verdicts(&findings),
            vec![(
                "src/core/lexer.rs",
                SeamFindingKind::Denied,
                Some("src/core/**")
            )]
        );
        assert_eq!(findings[0].rule_id, "SCP-004");
        assert_eq!(findings[0].severity, "error");
        assert_eq!(findings[0].kind.code(), "denied");
    }

    #[test]
    fn outside_seam_blocks_while_valid_neighbours_pass() {
        let findings = judge(
            [
                "src/parser/ok.rs",
                "src/parser-next/near.rs",
                "Src/parser/case.rs",
                "docs/outside.rs",
            ],
            ["src/parser/**"],
            [] as [&str; 0],
            [] as [&str; 0],
        );
        assert_eq!(
            verdicts(&findings),
            vec![
                (
                    "src/parser-next/near.rs",
                    SeamFindingKind::OutsideSeam,
                    None
                ),
                ("Src/parser/case.rs", SeamFindingKind::OutsideSeam, None),
                ("docs/outside.rs", SeamFindingKind::OutsideSeam, None),
            ]
        );
        assert_eq!(findings[0].kind.code(), "outside-seam");
    }

    #[test]
    fn excluded_paths_are_skipped_even_when_denied_or_outside() {
        let findings = judge(
            [
                "src/gen/output.rs",
                "build/out.rs",
                "src/parser/ok.rs",
                "notes.snap",
            ],
            ["src/parser/**"],
            ["src/gen/**"],
            ["src/gen/**", "build/**", "**/*.snap"],
        );
        assert!(
            findings.is_empty(),
            "excluded paths never fire: {findings:?}"
        );
    }

    #[test]
    fn generated_looking_path_without_exclude_still_blocks() {
        let findings = judge(
            ["target/debug/build/out.rs"],
            ["src/parser/**"],
            [] as [&str; 0],
            [] as [&str; 0],
        );
        assert_eq!(
            verdicts(&findings),
            vec![(
                "target/debug/build/out.rs",
                SeamFindingKind::OutsideSeam,
                None
            )]
        );
    }

    #[test]
    fn rename_and_copy_ends_are_each_judged() {
        // Both ends allowed: a rename inside the seam passes.
        let clean = judge(
            ["src/parser/old.rs", "src/parser/new.rs"],
            ["src/parser/**"],
            [] as [&str; 0],
            [] as [&str; 0],
        );
        assert!(clean.is_empty());

        // Copy into a denied tree: the finding lands on that end,
        // and the allowed source end is not dropped or blamed.
        let copied = judge(
            ["src/parser/ok.rs", "src/core/secret.rs"],
            ["src/**"],
            ["src/core/**"],
            [] as [&str; 0],
        );
        assert_eq!(
            verdicts(&copied),
            vec![(
                "src/core/secret.rs",
                SeamFindingKind::Denied,
                Some("src/core/**")
            )]
        );

        // Rename out of a denied source: the source end still
        // fires; moving a path never launders its origin.
        let renamed = judge(
            ["src/core/secret.rs", "src/parser/ok.rs"],
            ["src/**"],
            ["src/core/**"],
            [] as [&str; 0],
        );
        assert_eq!(
            verdicts(&renamed),
            vec![(
                "src/core/secret.rs",
                SeamFindingKind::Denied,
                Some("src/core/**")
            )]
        );
    }

    #[test]
    fn config_lock_and_ci_paths_get_no_implicit_exemption() {
        let changed = [
            ".github/workflows/ci.yml",
            "Cargo.lock",
            ".swe/scope/task.toml",
        ];
        let findings = judge(changed, ["src/**"], [] as [&str; 0], [] as [&str; 0]);
        assert_eq!(
            verdicts(&findings),
            vec![
                (
                    ".github/workflows/ci.yml",
                    SeamFindingKind::OutsideSeam,
                    None
                ),
                ("Cargo.lock", SeamFindingKind::OutsideSeam, None),
                (".swe/scope/task.toml", SeamFindingKind::OutsideSeam, None),
            ]
        );

        // The same CI path passes only when explicitly allowed.
        let allowed = judge(
            changed,
            ["src/**", ".github/**"],
            [] as [&str; 0],
            [] as [&str; 0],
        );
        assert_eq!(
            verdicts(&allowed),
            vec![
                ("Cargo.lock", SeamFindingKind::OutsideSeam, None),
                (".swe/scope/task.toml", SeamFindingKind::OutsideSeam, None),
            ]
        );
    }

    #[test]
    fn duplicates_are_judged_once_in_input_order() {
        let findings = judge(
            ["docs/a.rs", "docs/a.rs", "src/parser/ok.rs", "docs/b.rs"],
            ["src/parser/**"],
            [] as [&str; 0],
            [] as [&str; 0],
        );
        assert_eq!(
            verdicts(&findings),
            vec![
                ("docs/a.rs", SeamFindingKind::OutsideSeam, None),
                ("docs/b.rs", SeamFindingKind::OutsideSeam, None),
            ]
        );
    }

    #[test]
    fn invalid_path_never_matches_and_blocks_as_outside() {
        let findings = judge(["../escape.rs"], ["**"], [] as [&str; 0], [] as [&str; 0]);
        assert_eq!(
            verdicts(&findings),
            vec![("../escape.rs", SeamFindingKind::OutsideSeam, None)]
        );
    }
}
