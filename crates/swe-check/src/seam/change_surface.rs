//! Change surface per use case over an already-resolved diff.
//!
//! The counting unit is the distinct changed path: every path
//! the diff actually touches, both ends of a rename or copy and
//! deleted paths included, deduplicated across entries. The
//! caller supplies the diff entries resolved from the approved
//! base to the head plus the approved seam for the use case
//! named by the scope manifest; this module reads no files,
//! resolves no refs, expands no glob, and derives no allowlist.
//! An approved glob that matches nothing touched contributes
//! nothing: the surface counts touched paths only, never the
//! approved patterns themselves.
//!
//! Classification of each distinct touched path reuses the
//! seam order: an `exclude` match removes the path from the
//! seam judgement, a `deny` match wins over `allow`, and a path
//! matching no `allow` pattern is outside the seam. The counts
//! are report data only: this measurement produces no finding,
//! no counter, and no verdict, and it changes no exit status.
//!
//! A number is reported only when the use case and its seam
//! are both present and agree, the seam declares a non-empty
//! `allow`, and the caller states the diff is resolved. A
//! missing use case, a missing or mismatched seam, or an
//! unresolved diff yields [`ChangeSurfaceOutcome::Undefined`]
//! with the reason, never a fabricated zero. An observed zero
//! is a count inside [`ChangeSurfaceOutcome::Observed`] for a
//! resolved diff that touched nothing.

use std::collections::BTreeSet;
use std::fmt;

use super::glob_matches;

/// Kind of one diff entry, mirroring the name-status codes of
/// the resolved tree-to-tree diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
    TypeChanged,
}

impl ChangeKind {
    /// Single-letter code used by the diff for this kind.
    pub fn code(self) -> char {
        match self {
            ChangeKind::Added => 'A',
            ChangeKind::Deleted => 'D',
            ChangeKind::Modified => 'M',
            ChangeKind::Renamed => 'R',
            ChangeKind::Copied => 'C',
            ChangeKind::TypeChanged => 'T',
        }
    }

    /// Whether entries of this kind carry both a source and a
    /// destination path.
    pub fn two_ended(self) -> bool {
        matches!(self, ChangeKind::Renamed | ChangeKind::Copied)
    }
}

/// One resolved diff entry: its destination (or only) path and,
/// for a rename or copy, its source path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeEntry<'a> {
    pub kind: ChangeKind,
    /// Source path for renames/copies; `None` otherwise.
    pub old_path: Option<&'a str>,
    /// Destination path, or the only path; for a deletion this
    /// is the removed path.
    pub path: &'a str,
}

impl<'a> ChangeEntry<'a> {
    pub fn new(kind: ChangeKind, old_path: Option<&'a str>, path: &'a str) -> Self {
        Self {
            kind,
            old_path,
            path,
        }
    }

    /// Both ends of the entry: source first for rename/copy,
    /// otherwise the only path.
    pub fn paths(&self) -> impl Iterator<Item = &'a str> + '_ {
        [self.old_path, Some(self.path)].into_iter().flatten()
    }
}

/// The approved seam globs for one use case, as bound by the
/// caller from the approved snapshot. Structural approval of
/// the seam (slug shape, glob validity) belongs to the caller;
/// this measurement checks only that the seam names the same
/// use case and declares a non-empty `allow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UcSeam<'a> {
    pub uc: &'a str,
    pub allow: &'a [&'a str],
    pub deny: &'a [&'a str],
    pub exclude: &'a [&'a str],
}

/// Entry counts by diff kind. Every supplied entry is counted
/// once, so the fields sum to the entry count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeKindCounts {
    pub added: usize,
    pub deleted: usize,
    pub modified: usize,
    pub renamed: usize,
    pub copied: usize,
    pub type_changed: usize,
}

/// Observed change surface for one use case over one diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSurfaceReport {
    pub uc: String,
    /// Distinct touched paths in ascending order: both ends of
    /// every rename/copy, deletions included, duplicates once.
    pub touched_paths: Vec<String>,
    /// Number of distinct touched paths.
    pub touched_count: usize,
    /// Number of diff entries supplied, renames/copies counted
    /// once per entry regardless of their two ends.
    pub entry_count: usize,
    pub by_kind: ChangeKindCounts,
    /// Distinct touched paths inside the seam: matching an
    /// `allow` glob, matching no `deny` glob, and not excluded.
    pub inside_seam: usize,
    /// Distinct touched paths matching a `deny` glob and not
    /// excluded; deny wins over allow.
    pub denied: usize,
    /// Distinct touched paths matching no `allow` glob and
    /// neither excluded nor denied.
    pub outside_seam: usize,
    /// Distinct touched paths removed from the seam judgement
    /// by an `exclude` glob. They are still touched paths and
    /// still counted in `touched_count`.
    pub excluded: usize,
}

/// Why no change-surface number is reported for a use case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeSurfaceUndefined {
    /// The scope manifest declares no use case, so there is no
    /// use case to attribute touched paths to.
    MissingUc,
    /// The use case is declared but no approved seam was
    /// supplied for it.
    MissingSeam { uc: String },
    /// The supplied seam belongs to a different use case.
    SeamUcMismatch { uc: String, seam_uc: String },
    /// The supplied seam is structurally unusable for
    /// measurement, e.g. it declares no `allow` glob.
    InvalidSeam { uc: String, reason: String },
    /// The caller did not state that the diff was resolved.
    UnresolvedDiff { uc: String },
    /// The supplied entries are malformed, e.g. an empty or
    /// non-relative path, or the wrong path count for the kind.
    InvalidInput { uc: String, reason: String },
}

impl fmt::Display for ChangeSurfaceUndefined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingUc => write!(f, "no use case declared for change surface"),
            Self::MissingSeam { uc } => {
                write!(f, "use case {uc:?} has no approved seam for change surface")
            }
            Self::SeamUcMismatch { uc, seam_uc } => write!(
                f,
                "seam for use case {seam_uc:?} does not match declared use case {uc:?}"
            ),
            Self::InvalidSeam { uc, reason } => {
                write!(f, "invalid seam for use case {uc:?}: {reason}")
            }
            Self::UnresolvedDiff { uc } => {
                write!(f, "diff for use case {uc:?} is not resolved")
            }
            Self::InvalidInput { uc, reason } => {
                write!(f, "invalid change input for use case {uc:?}: {reason}")
            }
        }
    }
}

impl std::error::Error for ChangeSurfaceUndefined {}

/// Either the measured change surface, or the reason it is
/// undefined. The two states are never conflated: an observed
/// zero is a number inside [`ChangeSurfaceOutcome::Observed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeSurfaceOutcome {
    Observed(ChangeSurfaceReport),
    Undefined(ChangeSurfaceUndefined),
}

/// Measure the change surface for one use case.
///
/// `uc` is the use case declared by the approved scope manifest
/// (`None` when it declares none); `seam` is the approved seam
/// bound for that use case (`None` when no seam is present in
/// the approved snapshot); `entries` are the resolved diff
/// entries between the approved base and the head; `resolved`
/// states that `entries` are the whole resolved diff for that
/// range, not a partial sample.
pub fn measure_change_surface(
    uc: Option<&str>,
    seam: Option<UcSeam<'_>>,
    entries: &[ChangeEntry<'_>],
    resolved: bool,
) -> ChangeSurfaceOutcome {
    let undefined = ChangeSurfaceOutcome::Undefined;

    let Some(uc) = uc else {
        return undefined(ChangeSurfaceUndefined::MissingUc);
    };
    if uc.is_empty() {
        return undefined(ChangeSurfaceUndefined::InvalidInput {
            uc: uc.to_string(),
            reason: "use case slug must be non-empty".to_string(),
        });
    }
    let Some(seam) = seam else {
        return undefined(ChangeSurfaceUndefined::MissingSeam { uc: uc.to_string() });
    };
    if seam.uc != uc {
        return undefined(ChangeSurfaceUndefined::SeamUcMismatch {
            uc: uc.to_string(),
            seam_uc: seam.uc.to_string(),
        });
    }
    if seam.allow.is_empty() {
        return undefined(ChangeSurfaceUndefined::InvalidSeam {
            uc: uc.to_string(),
            reason: "allow must not be empty".to_string(),
        });
    }
    if !resolved {
        return undefined(ChangeSurfaceUndefined::UnresolvedDiff { uc: uc.to_string() });
    }

    let mut by_kind = ChangeKindCounts::default();
    let mut touched: BTreeSet<&str> = BTreeSet::new();
    for entry in entries {
        let invalid = |reason: String| {
            undefined(ChangeSurfaceUndefined::InvalidInput {
                uc: uc.to_string(),
                reason,
            })
        };
        match (entry.kind.two_ended(), entry.old_path) {
            (true, None) => {
                return invalid(format!(
                    "{:?} entry for {:?} has no source path",
                    entry.kind, entry.path
                ));
            }
            (true, Some(old)) if old == entry.path => {
                return invalid(format!(
                    "{:?} entry source and destination are both {:?}",
                    entry.kind, entry.path
                ));
            }
            (false, Some(old)) => {
                return invalid(format!(
                    "{:?} entry for {:?} carries source path {:?}",
                    entry.kind, entry.path, old
                ));
            }
            _ => {}
        }
        for path in entry.paths() {
            if !is_resolved_path(path) {
                return invalid(format!("path {path:?} is not a resolved relative path"));
            }
            touched.insert(path);
        }
        match entry.kind {
            ChangeKind::Added => by_kind.added += 1,
            ChangeKind::Deleted => by_kind.deleted += 1,
            ChangeKind::Modified => by_kind.modified += 1,
            ChangeKind::Renamed => by_kind.renamed += 1,
            ChangeKind::Copied => by_kind.copied += 1,
            ChangeKind::TypeChanged => by_kind.type_changed += 1,
        }
    }

    // Seam disposition partitions the distinct touched paths,
    // in the same order the seam predicate consults its lists:
    // exclude first, then deny, then allow.
    let (mut inside_seam, mut denied, mut outside_seam, mut excluded) = (0, 0, 0, 0);
    for path in &touched {
        if seam
            .exclude
            .iter()
            .any(|pattern| glob_matches(pattern, path))
        {
            excluded += 1;
        } else if seam.deny.iter().any(|pattern| glob_matches(pattern, path)) {
            denied += 1;
        } else if seam.allow.iter().any(|pattern| glob_matches(pattern, path)) {
            inside_seam += 1;
        } else {
            outside_seam += 1;
        }
    }

    ChangeSurfaceOutcome::Observed(ChangeSurfaceReport {
        uc: uc.to_string(),
        touched_count: touched.len(),
        touched_paths: touched.iter().map(|path| (*path).to_string()).collect(),
        entry_count: entries.len(),
        by_kind,
        inside_seam,
        denied,
        outside_seam,
        excluded,
    })
}

/// Whether a touched path is a normalized repo-relative POSIX
/// path, the form the resolved diff produces. Malformed paths
/// never reach classification: the measurement is undefined
/// instead of silently counting them as outside the seam.
fn is_resolved_path(path: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    const UC: &str = "add-parser-variant";
    const ALLOW: &[&str] = &["src/parser/**", "src/lexer/**"];
    const DENY: &[&str] = &["src/parser/generated/**"];
    const EXCLUDE: &[&str] = &["src/parser/gen-files/**"];

    fn seam() -> UcSeam<'static> {
        UcSeam {
            uc: UC,
            allow: ALLOW,
            deny: DENY,
            exclude: EXCLUDE,
        }
    }

    fn entry<'a>(kind: ChangeKind, old_path: Option<&'a str>, path: &'a str) -> ChangeEntry<'a> {
        ChangeEntry::new(kind, old_path, path)
    }

    fn modified(path: &'static str) -> ChangeEntry<'static> {
        entry(ChangeKind::Modified, None, path)
    }

    fn observed(outcome: ChangeSurfaceOutcome) -> ChangeSurfaceReport {
        match outcome {
            ChangeSurfaceOutcome::Observed(report) => report,
            ChangeSurfaceOutcome::Undefined(reason) => panic!("expected observed, got {reason}"),
        }
    }

    /// Same seam, small touched set: only two of the paths the
    /// allow globs could match are actually touched.
    fn small_entries() -> Vec<ChangeEntry<'static>> {
        vec![
            modified("src/parser/ast.py"),
            entry(ChangeKind::Added, None, "src/lexer/token.py"),
        ]
    }

    /// Same seam, larger touched set, overlapping the small set
    /// in one path and adding a rename, a copy whose source is
    /// already touched, a deletion, and one path in each seam
    /// disposition outside `inside`.
    fn large_entries() -> Vec<ChangeEntry<'static>> {
        vec![
            modified("src/parser/ast.py"),
            entry(
                ChangeKind::Renamed,
                Some("src/parser/old_name.py"),
                "src/parser/new_name.py",
            ),
            entry(ChangeKind::Deleted, None, "src/lexer/legacy.py"),
            entry(
                ChangeKind::Copied,
                Some("src/parser/ast.py"),
                "src/parser/ast_copy.py",
            ),
            modified("src/parser/generated/out.py"),
            modified("src/other/outside.py"),
            modified("src/parser/gen-files/note.py"),
        ]
    }

    #[test]
    fn same_seam_different_touched_sets_give_different_surfaces() {
        let small = observed(measure_change_surface(
            Some(UC),
            Some(seam()),
            &small_entries(),
            true,
        ));
        assert_eq!(small.uc, UC);
        assert_eq!(small.touched_count, 2);
        assert_eq!(small.entry_count, 2);
        assert_eq!(
            small.touched_paths,
            ["src/lexer/token.py", "src/parser/ast.py"]
        );
        assert_eq!(
            small.by_kind,
            ChangeKindCounts {
                added: 1,
                modified: 1,
                ..ChangeKindCounts::default()
            }
        );
        assert_eq!(
            (
                small.inside_seam,
                small.denied,
                small.outside_seam,
                small.excluded
            ),
            (2, 0, 0, 0)
        );

        let large = observed(measure_change_surface(
            Some(UC),
            Some(seam()),
            &large_entries(),
            true,
        ));
        // Hand count: 7 entries; the copy source repeats an
        // already-touched path, so 8 distinct touched paths.
        assert_eq!(large.entry_count, 7);
        assert_eq!(large.touched_count, 8);
        assert_eq!(
            large.touched_paths,
            [
                "src/lexer/legacy.py",
                "src/other/outside.py",
                "src/parser/ast.py",
                "src/parser/ast_copy.py",
                "src/parser/gen-files/note.py",
                "src/parser/generated/out.py",
                "src/parser/new_name.py",
                "src/parser/old_name.py",
            ]
        );
        assert_eq!(
            large.by_kind,
            ChangeKindCounts {
                deleted: 1,
                modified: 4,
                renamed: 1,
                copied: 1,
                ..ChangeKindCounts::default()
            }
        );
        // Partition of the 8 distinct paths: the rename and the
        // deletion are inside the seam like the modifications;
        // generated/ is denied even though allow matches it;
        // gen-files/ is excluded; other/ is outside.
        assert_eq!(
            (
                large.inside_seam,
                large.denied,
                large.outside_seam,
                large.excluded
            ),
            (5, 1, 1, 1)
        );
        assert_eq!(
            large.inside_seam + large.denied + large.outside_seam + large.excluded,
            large.touched_count
        );
        // The allowlist is identical for both measurements and
        // appears nowhere in either surface: only touched
        // paths were counted.
        assert_ne!(small.touched_count, large.touched_count);
    }

    #[test]
    fn rename_counts_both_ends_and_delete_counts_its_path() {
        let entries = vec![
            entry(
                ChangeKind::Renamed,
                Some("src/parser/before.py"),
                "src/parser/after.py",
            ),
            entry(ChangeKind::Deleted, None, "src/parser/gone.py"),
        ];
        let report = observed(measure_change_surface(
            Some(UC),
            Some(seam()),
            &entries,
            true,
        ));
        assert_eq!(report.entry_count, 2);
        assert_eq!(report.touched_count, 3);
        assert_eq!(
            report.touched_paths,
            [
                "src/parser/after.py",
                "src/parser/before.py",
                "src/parser/gone.py"
            ]
        );
        assert_eq!(report.by_kind.renamed, 1);
        assert_eq!(report.by_kind.deleted, 1);
        assert_eq!(report.inside_seam, 3);
    }

    #[test]
    fn entry_order_does_not_change_the_measurement() {
        let base = measure_change_surface(Some(UC), Some(seam()), &large_entries(), true);
        let mut reversed = large_entries();
        reversed.reverse();
        assert_eq!(
            measure_change_surface(Some(UC), Some(seam()), &reversed, true),
            base
        );
    }

    #[test]
    fn missing_uc_missing_seam_mismatch_and_unresolved_are_undefined_not_zero() {
        let entries = small_entries();
        assert_eq!(
            measure_change_surface(None, Some(seam()), &entries, true),
            ChangeSurfaceOutcome::Undefined(ChangeSurfaceUndefined::MissingUc)
        );
        assert_eq!(
            measure_change_surface(Some(UC), None, &entries, true),
            ChangeSurfaceOutcome::Undefined(ChangeSurfaceUndefined::MissingSeam {
                uc: UC.to_string()
            })
        );
        let wrong = UcSeam {
            uc: "other-variant",
            ..seam()
        };
        assert_eq!(
            measure_change_surface(Some(UC), Some(wrong), &entries, true),
            ChangeSurfaceOutcome::Undefined(ChangeSurfaceUndefined::SeamUcMismatch {
                uc: UC.to_string(),
                seam_uc: "other-variant".to_string()
            })
        );
        assert_eq!(
            measure_change_surface(Some(UC), Some(seam()), &entries, false),
            ChangeSurfaceOutcome::Undefined(ChangeSurfaceUndefined::UnresolvedDiff {
                uc: UC.to_string()
            })
        );
        let empty_allow = UcSeam {
            allow: &[],
            ..seam()
        };
        assert_eq!(
            measure_change_surface(Some(UC), Some(empty_allow), &entries, true),
            ChangeSurfaceOutcome::Undefined(ChangeSurfaceUndefined::InvalidSeam {
                uc: UC.to_string(),
                reason: "allow must not be empty".to_string()
            })
        );
    }

    #[test]
    fn malformed_entries_are_undefined_not_counted() {
        for entries in [
            vec![modified("../escape.py")],
            vec![modified("/abs.py")],
            vec![entry(ChangeKind::Modified, None, "")],
            vec![entry(
                ChangeKind::Modified,
                Some("src/parser/ast.py"),
                "src/parser/x.py",
            )],
            vec![entry(ChangeKind::Renamed, None, "src/parser/x.py")],
            vec![entry(
                ChangeKind::Renamed,
                Some("src/parser/x.py"),
                "src/parser/x.py",
            )],
        ] {
            match measure_change_surface(Some(UC), Some(seam()), &entries, true) {
                ChangeSurfaceOutcome::Undefined(ChangeSurfaceUndefined::InvalidInput {
                    uc,
                    ..
                }) => {
                    assert_eq!(uc, UC);
                }
                other => panic!("expected invalid-input undefined, got {other:?}"),
            }
        }
    }

    #[test]
    fn empty_resolved_diff_is_an_observed_zero() {
        let report = observed(measure_change_surface(Some(UC), Some(seam()), &[], true));
        assert_eq!(report.touched_count, 0);
        assert_eq!(report.entry_count, 0);
        assert!(report.touched_paths.is_empty());
        assert_eq!(report.by_kind, ChangeKindCounts::default());
        assert_eq!(
            (
                report.inside_seam,
                report.denied,
                report.outside_seam,
                report.excluded
            ),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn touched_outside_seam_is_observed_with_zero_inside() {
        let entries = vec![modified("src/other/outside.py")];
        let report = observed(measure_change_surface(
            Some(UC),
            Some(seam()),
            &entries,
            true,
        ));
        assert_eq!(report.touched_count, 1);
        assert_eq!(report.inside_seam, 0);
        assert_eq!(report.outside_seam, 1);
    }
}
