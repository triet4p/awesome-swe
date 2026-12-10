//! Exception-grant reference and expiry validation.
//!
//! A grant is only ever checked as data. This module never reads
//! approval content, never records a disposition, and never accepts
//! or applies a grant: the caller supplies the catalog view, one
//! snapshot clock for the whole run, and a lookup that answers only
//! whether a path is a regular blob in the chosen snapshot.
//! Existence of the approval reference file proves nothing about who
//! approved anything; a human reviewer keeps disposition.

use crate::scope::{glob_matches, validate_posix_path};

/// `rule` does not name an active catalog record, the approval
/// reference does not resolve, the target is outside the named
/// record's scope, or a path is not an exact in-repo POSIX path.
pub const CODE_INVALID_REFERENCE: &str = "invalid-grant-reference";
/// The grant is expired at the snapshot clock, or its target no
/// longer exists in the snapshot.
pub const CODE_STALE: &str = "stale-grant";

/// One shape-valid grant, as plain data supplied by the caller.
/// `valid_until_epoch_seconds` is the first epoch second at which
/// the grant is expired (end of the expiry UTC day for a bare date,
/// the expiry instant for a timestamp).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant<'a> {
    pub index: usize,
    pub rule: &'a str,
    pub target: &'a str,
    pub approval: &'a str,
    pub valid_until_epoch_seconds: i64,
}
/// The caller's catalog view of one record: its id, whether it is
/// active, and the scope patterns a grant target must fall inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogRule {
    pub id: String,
    pub active: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

/// What a snapshot path is: a regular blob is the only kind a grant
/// reference may name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobKind {
    Regular,
    NonRegular,
}

/// Snapshot lookup supplied by the caller. `None` means the path is
/// absent from the snapshot; the answer never comes from a worktree.
pub trait GrantSnapshot {
    fn blob_kind(&self, path: &str) -> Option<BlobKind>;
}

/// One reference/expiry problem, located by grant index and field
/// (`rule`, `target`, `approval`, or `expiry`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantIssue {
    pub code: &'static str,
    pub index: usize,
    pub field: &'static str,
    pub rule: String,
    pub message: String,
}

/// Validation outcome: every problem found, plus the indexes of
/// grants with no problems. One bad grant never hides another's
/// problems, and a valid grant is data-valid only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrantOutcome {
    pub issues: Vec<GrantIssue>,
    pub valid: Vec<usize>,
}

/// An exact repo-relative POSIX path: no glob, URL, drive, or
/// traversal form, and no empty/`.`/`..` component.
fn is_exact_path(path: &str) -> bool {
    validate_posix_path(path).is_ok() && !path.contains(['*', '?', '[']) && !path.starts_with(':')
}

/// Validate grant references and expiry against the catalog view,
/// the snapshot lookup, and one fixed clock (`now_epoch_seconds`
/// for the whole run). Collects every problem; a grant is valid
/// only when it produced none.
pub fn validate_grants(
    grants: &[Grant<'_>],
    catalog: &[CatalogRule],
    snapshot: &dyn GrantSnapshot,
    now_epoch_seconds: i64,
) -> GrantOutcome {
    let mut outcome = GrantOutcome::default();
    for grant in grants {
        let before = outcome.issues.len();
        let issue = |code: &'static str,
                     field: &'static str,
                     message: String,
                     outcome: &mut GrantOutcome| {
            outcome.issues.push(GrantIssue {
                code,
                index: grant.index,
                field,
                rule: grant.rule.to_string(),
                message,
            });
        };

        let record = catalog.iter().find(|r| r.id == grant.rule);
        let active_record = match record {
            Some(r) if r.active => Some(r),
            Some(_) => {
                issue(
                    CODE_INVALID_REFERENCE,
                    "rule",
                    format!("grant rule {:?} is not an active catalog rule", grant.rule),
                    &mut outcome,
                );
                None
            }
            None => {
                issue(
                    CODE_INVALID_REFERENCE,
                    "rule",
                    format!("grant rule {:?} is not in the catalog", grant.rule),
                    &mut outcome,
                );
                None
            }
        };

        if !is_exact_path(grant.target) {
            issue(
                CODE_INVALID_REFERENCE,
                "target",
                format!(
                    "grant target {:?} is not an exact repo-relative POSIX path",
                    grant.target
                ),
                &mut outcome,
            );
        } else {
            if let Some(record) = active_record {
                let in_scope = record.include.iter().any(|p| glob_matches(p, grant.target))
                    && !record.exclude.iter().any(|p| glob_matches(p, grant.target));
                if !in_scope {
                    issue(
                        CODE_INVALID_REFERENCE,
                        "target",
                        format!(
                            "grant target {:?} is outside the scope of rule {:?}",
                            grant.target, grant.rule
                        ),
                        &mut outcome,
                    );
                }
            }
            match snapshot.blob_kind(grant.target) {
                Some(BlobKind::Regular) => {}
                Some(BlobKind::NonRegular) => issue(
                    CODE_INVALID_REFERENCE,
                    "target",
                    format!(
                        "grant target {:?} is not a regular file in the snapshot",
                        grant.target
                    ),
                    &mut outcome,
                ),
                None => issue(
                    CODE_STALE,
                    "target",
                    format!(
                        "grant target {:?} no longer exists in the snapshot",
                        grant.target
                    ),
                    &mut outcome,
                ),
            }
        }

        if !is_exact_path(grant.approval) {
            issue(
                CODE_INVALID_REFERENCE,
                "approval",
                format!(
                    "grant approval {:?} is not an exact repo-relative POSIX path",
                    grant.approval
                ),
                &mut outcome,
            );
        } else {
            match snapshot.blob_kind(grant.approval) {
                Some(BlobKind::Regular) => {}
                Some(BlobKind::NonRegular) => issue(
                    CODE_INVALID_REFERENCE,
                    "approval",
                    format!(
                        "grant approval {:?} is not a regular file in the snapshot",
                        grant.approval
                    ),
                    &mut outcome,
                ),
                None => issue(
                    CODE_INVALID_REFERENCE,
                    "approval",
                    format!(
                        "grant approval {:?} does not exist in the snapshot",
                        grant.approval
                    ),
                    &mut outcome,
                ),
            }
        }

        if now_epoch_seconds >= grant.valid_until_epoch_seconds {
            issue(
                CODE_STALE,
                "expiry",
                format!(
                    "grant for rule {:?} expired at epoch {} (snapshot clock {})",
                    grant.rule, grant.valid_until_epoch_seconds, now_epoch_seconds
                ),
                &mut outcome,
            );
        }

        if outcome.issues.len() == before {
            outcome.valid.push(grant.index);
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct FakeSnapshot {
        entries: BTreeMap<String, BlobKind>,
    }

    impl GrantSnapshot for FakeSnapshot {
        fn blob_kind(&self, path: &str) -> Option<BlobKind> {
            self.entries.get(path).copied()
        }
    }

    fn catalog() -> Vec<CatalogRule> {
        vec![
            CatalogRule {
                id: "SUP-001".to_string(),
                active: true,
                include: vec!["**/*.py".to_string()],
                exclude: Vec::new(),
            },
            CatalogRule {
                id: "OLD-1".to_string(),
                active: false,
                include: vec!["**/*.py".to_string()],
                exclude: Vec::new(),
            },
        ]
    }

    fn snapshot() -> FakeSnapshot {
        FakeSnapshot {
            entries: [
                ("src/x.py".to_string(), BlobKind::Regular),
                ("reviews/ref.md".to_string(), BlobKind::Regular),
                ("src/link.py".to_string(), BlobKind::NonRegular),
                ("docs/readme.md".to_string(), BlobKind::Regular),
            ]
            .into_iter()
            .collect(),
        }
    }

    fn grant(index: usize) -> Grant<'static> {
        Grant {
            index,
            rule: "SUP-001",
            target: "src/x.py",
            approval: "reviews/ref.md",
            valid_until_epoch_seconds: 2_000_000,
        }
    }

    fn codes(outcome: &GrantOutcome) -> Vec<(&'static str, &'static str)> {
        outcome
            .issues
            .iter()
            .map(|issue| (issue.code, issue.field))
            .collect()
    }

    #[test]
    fn grant_valid_until_end_of_utc_day_and_expires_at_the_bound() {
        // A bare-date grant's bound is the next UTC midnight: one
        // second before it the grant is still valid, at it expired.
        let bound = 2 * 86_400;
        let mut day_grant = grant(0);
        day_grant.valid_until_epoch_seconds = bound;
        let before = validate_grants(&[day_grant], &catalog(), &snapshot(), bound - 1);
        assert_eq!(before.valid, vec![0], "{before:?}");
        let at = validate_grants(&[day_grant], &catalog(), &snapshot(), bound);
        assert_eq!(codes(&at), vec![(CODE_STALE, "expiry")], "{at:?}");
    }

    #[test]
    fn grant_two_offsets_for_one_instant_expire_together() {
        // Both offsets denote the same instant, hence the same bound
        // and the same verdict at that instant.
        let bound = 1_000_000;
        let mut a = grant(0);
        a.valid_until_epoch_seconds = bound;
        let mut b = grant(1);
        b.valid_until_epoch_seconds = bound;
        let at = validate_grants(&[a, b], &catalog(), &snapshot(), bound);
        assert_eq!(
            codes(&at),
            vec![(CODE_STALE, "expiry"), (CODE_STALE, "expiry")],
            "{at:?}"
        );
        assert!(at.valid.is_empty());
    }

    #[test]
    fn grant_unknown_and_inactive_rules_are_reference_errors() {
        let mut unknown = grant(0);
        unknown.rule = "NOPE-9";
        let mut inactive = grant(1);
        inactive.rule = "OLD-1";
        let outcome = validate_grants(&[unknown, inactive], &catalog(), &snapshot(), 0);
        assert_eq!(
            codes(&outcome),
            vec![
                (CODE_INVALID_REFERENCE, "rule"),
                (CODE_INVALID_REFERENCE, "rule")
            ],
            "{outcome:?}"
        );
        assert!(outcome.valid.is_empty());
    }

    #[test]
    fn grant_dead_approval_and_bad_approval_paths_are_reference_errors() {
        let mut dead = grant(0);
        dead.approval = "reviews/gone.md";
        let mut traversal = grant(1);
        traversal.approval = "../ref.md";
        let mut link = grant(2);
        link.approval = "src/link.py";
        let outcome = validate_grants(&[dead, traversal, link], &catalog(), &snapshot(), 0);
        assert_eq!(
            codes(&outcome),
            vec![
                (CODE_INVALID_REFERENCE, "approval"),
                (CODE_INVALID_REFERENCE, "approval"),
                (CODE_INVALID_REFERENCE, "approval"),
            ],
            "{outcome:?}"
        );
    }

    #[test]
    fn grant_target_scope_existence_and_form_are_checked() {
        let mut outside = grant(0);
        outside.target = "docs/readme.md";
        let mut vanished = grant(1);
        vanished.target = "src/gone.py";
        let mut traversal = grant(2);
        traversal.target = "../x.py";
        let mut glob = grant(3);
        glob.target = "src/*.py";
        let mut link = grant(4);
        link.target = "src/link.py";
        let outcome = validate_grants(
            &[outside, vanished, traversal, glob, link],
            &catalog(),
            &snapshot(),
            0,
        );
        assert_eq!(
            codes(&outcome),
            vec![
                (CODE_INVALID_REFERENCE, "target"),
                (CODE_STALE, "target"),
                (CODE_INVALID_REFERENCE, "target"),
                (CODE_INVALID_REFERENCE, "target"),
                (CODE_INVALID_REFERENCE, "target"),
            ],
            "{outcome:?}"
        );
    }

    #[test]
    fn grant_one_bad_record_does_not_hide_another() {
        let mut bad = grant(0);
        bad.valid_until_epoch_seconds = 10;
        let good = grant(1);
        let outcome = validate_grants(&[bad, good], &catalog(), &snapshot(), 100);
        assert_eq!(outcome.valid, vec![1], "{outcome:?}");
        assert_eq!(codes(&outcome), vec![(CODE_STALE, "expiry")]);
        assert_eq!(outcome.issues[0].index, 0);
        assert_eq!(outcome.issues[0].rule, "SUP-001");
    }
}
