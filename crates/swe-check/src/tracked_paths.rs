//! Denied tracked destinations over resolved base/head membership.
//!
//! The caller supplies the names of every entry in the resolved
//! base tree and every entry in the resolved head tree, the
//! declared `tracked_deny` globs, and the declared exact
//! `shipped_paths`, all bound from the base policy. This module is
//! pure: it reads no files, follows no links, and recurses into
//! nothing. An addition is a destination path present in the head
//! tree but absent from the base tree, whatever change produced
//! it — a plain add, a copy destination, and a rename destination
//! all count, because for each of them the destination name is new
//! in the head tree. The source of a rename is absent from the
//! head tree, so moving a path out of a denied tree never fires;
//! a deletion is likewise absent and never fires; a modified or
//! type-changed path that was already tracked is present in both
//! trees and never fires. A file that exists only untracked in a
//! worktree is in neither resolved tree, so it is never listed
//! here and never fires.
//!
//! Every Git entry is judged by name alone: regular files,
//! symlinks, and gitlinks alike. How an entry got its name — a
//! `.gitignore` rule, its content or header, its extension — never
//! excuses it, and the kind of the entry never decides either.
//!
//! `tracked_deny` patterns are case-sensitive repo-relative POSIX
//! globs under the shared scope semantics: `*` never crosses `/`
//! and a whole-segment `**` does. An exact `shipped_paths` entry
//! wins over a deny match for that one path only: it is a literal
//! POSIX path, never a glob or a directory allow, so a near-name
//! sibling still fires, and the suppression applies only inside
//! this evaluator — it is not consulted by any other evaluator.
//! Invalid patterns or paths never match.
//!
//! Findings carry the destination path, the rule id, and the first
//! matching deny pattern, in head-tree input order, one per new
//! path.

use std::collections::HashSet;

/// Typed rule binding supplied by the caller from the rule catalog:
/// the id and severity stamped on every finding this evaluator
/// produces. The predicate itself owns no rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackedPathBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// One denied newly tracked destination. The location is the
/// destination path itself, at line and column 1, since the
/// offence is the path's presence in the head tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedPathFinding {
    pub rule_id: String,
    pub severity: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Judge newly tracked head destinations against the denied
/// globs, returning one finding per new path that matches a deny
/// pattern and is not exactly shipped, in head input order.
pub fn check_tracked_paths(
    base_paths: &[impl AsRef<str>],
    head_paths: &[impl AsRef<str>],
    tracked_deny: &[impl AsRef<str>],
    shipped_paths: &[impl AsRef<str>],
    binding: &TrackedPathBinding<'_>,
) -> Vec<TrackedPathFinding> {
    let base: HashSet<&str> = base_paths.iter().map(|path| path.as_ref()).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut findings = Vec::new();
    for head in head_paths {
        let path = head.as_ref();
        // Present in the base tree (already tracked, edited, or
        // type-changed) or already judged: not an addition.
        if base.contains(path) || !seen.insert(path) {
            continue;
        }
        // An exact shipped path wins over the deny list here and
        // nowhere else; the entry is a literal, never a glob.
        if shipped_paths.iter().any(|shipped| shipped.as_ref() == path) {
            continue;
        }
        let Some(pattern) = tracked_deny
            .iter()
            .map(|pattern| pattern.as_ref())
            .find(|pattern| glob_matches(pattern, path))
        else {
            continue;
        };
        findings.push(TrackedPathFinding {
            rule_id: binding.rule_id.to_string(),
            severity: binding.severity.to_string(),
            path: path.to_string(),
            line: 1,
            column: 1,
            message: format!(
                "tracked-path: newly tracked path {path:?} matches denied pattern {pattern:?}"
            ),
        });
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

    fn binding() -> TrackedPathBinding<'static> {
        TrackedPathBinding {
            rule_id: "HYG-004",
            severity: "error",
        }
    }

    fn paths(findings: &[TrackedPathFinding]) -> Vec<&str> {
        findings
            .iter()
            .map(|finding| finding.path.as_str())
            .collect()
    }

    #[test]
    fn new_tracked_path_in_denied_tree_fires_with_destination() {
        let findings = check_tracked_paths(
            &["src/app.txt"],
            &["src/app.txt", "build/local.txt"],
            &["build/**"],
            &[] as &[&str],
            &binding(),
        );
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.rule_id, "HYG-004");
        assert_eq!(finding.severity, "error");
        assert_eq!(finding.path, "build/local.txt");
        assert_eq!(finding.line, 1);
        assert_eq!(finding.column, 1);
        assert!(
            finding.message.contains("build/local.txt"),
            "{}",
            finding.message
        );
        assert!(finding.message.contains("build/**"), "{}", finding.message);
    }

    #[test]
    fn rename_and_copy_destinations_into_deny_fire_source_never_does() {
        // Rename: the source name leaves the head tree and the
        // destination name is new in it, so the destination fires.
        let renamed = check_tracked_paths(
            &["scratch/local.txt", "src/app.txt"],
            &["src/app.txt", "build/local.txt"],
            &["build/**"],
            &[] as &[&str],
            &binding(),
        );
        assert_eq!(paths(&renamed), ["build/local.txt"]);
        assert!(
            !renamed[0].message.contains("scratch/local.txt"),
            "{}",
            renamed[0].message
        );

        // Copy: the source stays tracked and stays silent; only
        // the new destination fires, exactly once.
        let copied = check_tracked_paths(
            &["scratch/local.txt"],
            &["scratch/local.txt", "build/local.txt"],
            &["build/**"],
            &[] as &[&str],
            &binding(),
        );
        assert_eq!(paths(&copied), ["build/local.txt"]);
    }

    #[test]
    fn shipped_artifact_in_same_denied_tree_is_green() {
        let findings = check_tracked_paths(
            &["src/app.txt"],
            &["src/app.txt", "build/shipped.txt"],
            &["build/**"],
            &["build/shipped.txt"],
            &binding(),
        );
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn shipped_allow_suppresses_only_its_exact_path() {
        // The exact shipped path is silent while a second denied
        // addition in the same call still fires: the allow covers
        // one path, not the tree or the call.
        let findings = check_tracked_paths(
            &[] as &[&str],
            &["build/shipped.txt", "build/local.txt"],
            &["build/**"],
            &["build/shipped.txt"],
            &binding(),
        );
        assert_eq!(paths(&findings), ["build/local.txt"]);

        // A shipped entry is a literal, never a glob: a wildcard
        // entry allows nothing.
        let globbed = check_tracked_paths(
            &[] as &[&str],
            &["build/local.txt"],
            &["build/**"],
            &["build/*.txt"],
            &binding(),
        );
        assert_eq!(paths(&globbed), ["build/local.txt"]);

        // Exact means case-sensitive too: a case variant of the
        // shipped path is a different path and still fires.
        let cased = check_tracked_paths(
            &[] as &[&str],
            &["build/Shipped.txt"],
            &["build/**"],
            &["build/shipped.txt"],
            &binding(),
        );
        assert_eq!(paths(&cased), ["build/Shipped.txt"]);
    }

    #[test]
    fn near_name_sibling_of_shipped_path_still_fires() {
        for sibling in ["build/shipped.txt.bak", "build/shipped2.txt"] {
            let findings = check_tracked_paths(
                &[] as &[&str],
                &[sibling],
                &["build/**"],
                &["build/shipped.txt"],
                &binding(),
            );
            assert_eq!(paths(&findings), [sibling]);
        }
    }

    #[test]
    fn deletion_rename_out_edit_and_untracked_never_fire() {
        let deny = &["build/**"];
        let shipped = &[] as &[&str];

        // Deletion: the denied path is absent from the head tree.
        assert!(
            check_tracked_paths(
                &["build/old.txt", "src/app.txt"],
                &["src/app.txt"],
                deny,
                shipped,
                &binding(),
            )
            .is_empty()
        );

        // Rename out of the denied tree: the destination is
        // outside the deny patterns and the source is gone.
        assert!(
            check_tracked_paths(
                &["build/old.txt"],
                &["notes/old.txt"],
                deny,
                shipped,
                &binding(),
            )
            .is_empty()
        );

        // Edit (or type-change) of an already tracked denied
        // path: present in both trees, so not an addition.
        assert!(
            check_tracked_paths(
                &["build/local.txt"],
                &["build/local.txt"],
                deny,
                shipped,
                &binding(),
            )
            .is_empty()
        );

        // Untracked: a worktree-only file is in neither resolved
        // tree, so the caller never lists it in the head tree and
        // identical memberships stay silent.
        assert!(
            check_tracked_paths(
                &["src/app.txt"],
                &["src/app.txt"],
                deny,
                shipped,
                &binding(),
            )
            .is_empty()
        );
    }

    #[test]
    fn every_git_entry_kind_is_judged_by_name_alone() {
        // The caller lists every head-tree entry by name — a
        // symlink, a gitlink, a binary-extension file, and a file
        // a `.gitignore` would cover are all just new names here,
        // and each fires on its name alone.
        let findings = check_tracked_paths(
            &[] as &[&str],
            &[
                "build/link",
                "build/submodule",
                "build/data.bin",
                "build/ignored.log",
            ],
            &["build/**"],
            &[] as &[&str],
            &binding(),
        );
        assert_eq!(
            paths(&findings),
            [
                "build/link",
                "build/submodule",
                "build/data.bin",
                "build/ignored.log"
            ]
        );
    }

    #[test]
    fn deny_globs_are_case_sensitive_anchored_and_segment_bounded() {
        // Case differs, the tree merely shares a prefix, the
        // pattern is anchored at the repo root, and a trailing
        // `/**` needs a segment below it: none of these fire.
        for path in [
            "Build/local.txt",
            "build2/local.txt",
            "src/build/local.txt",
            "build",
        ] {
            let findings = check_tracked_paths(
                &[] as &[&str],
                &[path],
                &["build/**"],
                &[] as &[&str],
                &binding(),
            );
            assert!(findings.is_empty(), "{path}: {findings:?}");
        }

        // `*` stays inside one segment, with a positive control
        // proving the same pattern is alive.
        assert!(
            check_tracked_paths(
                &[] as &[&str],
                &["build/sub/local.txt"],
                &["build/*.txt"],
                &[] as &[&str],
                &binding(),
            )
            .is_empty()
        );
        let fired = check_tracked_paths(
            &[] as &[&str],
            &["build/local.txt"],
            &["build/*.txt"],
            &[] as &[&str],
            &binding(),
        );
        assert_eq!(paths(&fired), ["build/local.txt"]);
    }

    #[test]
    fn findings_keep_head_order_once_per_path_and_invalid_names_never_match() {
        let findings = check_tracked_paths(
            &[] as &[&str],
            &[
                "build/b.txt",
                "build/a.txt",
                "build/b.txt",
                "../build/c.txt",
                "build//d.txt",
            ],
            &["build/**"],
            &[] as &[&str],
            &binding(),
        );
        assert_eq!(paths(&findings), ["build/b.txt", "build/a.txt"]);

        // An invalid deny pattern (a `**` inside a segment)
        // matches nothing.
        assert!(
            check_tracked_paths(
                &[] as &[&str],
                &["build/a.txt"],
                &["build/**x"],
                &[] as &[&str],
                &binding(),
            )
            .is_empty()
        );

        // No deny patterns at all: nothing can fire.
        assert!(
            check_tracked_paths(
                &[] as &[&str],
                &["build/a.txt"],
                &[] as &[&str],
                &[] as &[&str],
                &binding(),
            )
            .is_empty()
        );
    }
}
