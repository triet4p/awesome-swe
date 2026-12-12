//! Per-commit added-line budget over measured history.
//!
//! The caller supplies each commit's full OID and added text-line
//! count, measured against its first parent. Thresholds and the
//! severity of each band are pinned here, never supplied by the
//! caller or the checked change: up to and including
//! [`CLEAN_MAX_ADDED`] a commit is clean, above it up to and
//! including [`ADVISORY_MAX_ADDED`] a commit produces an
//! `advisory` finding — the non-blocking severity of the shared
//! report model — and beyond that one `error` finding. The budget
//! is per commit, never a total over the range: many small commits
//! stay clean however large their sum, and a later revert does not
//! erase an oversize commit already measured. Findings carry the
//! repository itself (`.`) as their location, since a history
//! commit has no file or line in the checked head.

/// Highest added-line count that stays clean.
pub const CLEAN_MAX_ADDED: u64 = 800;
/// Highest added-line count that is only advisory.
pub const ADVISORY_MAX_ADDED: u64 = 2000;
/// Severity stamped on findings in the advisory band: reported,
/// never blocking on its own.
pub const ADVISORY_SEVERITY: &str = "advisory";
/// Severity stamped on findings over the advisory band.
pub const ERROR_SEVERITY: &str = "error";
/// Repository-level location for a history commit, which has no
/// file or line in the checked head tree.
pub const REPO_LOCATION: &str = ".";

/// Typed rule binding supplied by the caller from the rule catalog.
/// Only the rule id comes from the binding; thresholds and
/// severities are pinned by this evaluator (see module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitBudgetBinding<'a> {
    pub rule_id: &'a str,
}

/// One measured history commit: its full OID as reported, and the
/// text lines it added against its first parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitBudgetInput {
    pub oid: String,
    pub added_lines: u64,
}

/// One over-budget commit. The location is always the repository
/// itself; the offending commit is identified by OID in the
/// message, never by a head file or line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitBudgetFinding {
    pub rule_id: String,
    pub severity: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Judge one measured commit, returning a finding when its added
/// lines exceed the clean band.
pub fn check_commit(
    input: &CommitBudgetInput,
    binding: &CommitBudgetBinding<'_>,
) -> Option<CommitBudgetFinding> {
    let added = input.added_lines;
    let (severity, message) = if added <= CLEAN_MAX_ADDED {
        return None;
    } else if added <= ADVISORY_MAX_ADDED {
        (
            ADVISORY_SEVERITY,
            format!(
                "commit-budget: commit {} added {added} text lines, over the \
                 {CLEAN_MAX_ADDED}-line per-commit budget (advisory up to \
                 {ADVISORY_MAX_ADDED} lines)",
                input.oid
            ),
        )
    } else {
        (
            ERROR_SEVERITY,
            format!(
                "commit-budget: commit {} added {added} text lines, over the \
                 {ADVISORY_MAX_ADDED}-line per-commit limit ({CLEAN_MAX_ADDED} \
                 lines clean, {ADVISORY_MAX_ADDED} advisory)",
                input.oid
            ),
        )
    };
    Some(CommitBudgetFinding {
        rule_id: binding.rule_id.to_string(),
        severity: severity.to_string(),
        path: REPO_LOCATION.to_string(),
        line: 1,
        column: 1,
        message,
    })
}

/// Judge every measured commit in input order, keeping only the
/// commits that exceed the clean band. Commits are judged one by
/// one; their counts are never summed into a range total.
pub fn check_commits(
    inputs: &[CommitBudgetInput],
    binding: &CommitBudgetBinding<'_>,
) -> Vec<CommitBudgetFinding> {
    inputs
        .iter()
        .filter_map(|input| check_commit(input, binding))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> CommitBudgetBinding<'static> {
        CommitBudgetBinding { rule_id: "SCP-002" }
    }

    fn input(oid: &str, added_lines: u64) -> CommitBudgetInput {
        CommitBudgetInput {
            oid: oid.to_string(),
            added_lines,
        }
    }

    fn oid(char: char) -> String {
        char.to_string().repeat(40)
    }

    #[test]
    fn clean_band_includes_zero_and_the_800_boundary() {
        assert!(check_commit(&input(&oid('a'), 0), &binding()).is_none());
        assert!(check_commit(&input(&oid('a'), 799), &binding()).is_none());
        assert!(check_commit(&input(&oid('a'), 800), &binding()).is_none());
    }

    #[test]
    fn advisory_band_covers_801_through_2000_inclusive() {
        for added in [801, 2000] {
            let fired =
                check_commit(&input(&oid('b'), added), &binding()).expect("advisory band fires");
            assert_eq!(fired.rule_id, "SCP-002");
            assert_eq!(fired.severity, "advisory");
            assert_eq!(fired.path, ".");
            assert_eq!(fired.line, 1);
            assert_eq!(fired.column, 1);
            assert!(fired.message.contains(&oid('b')), "{}", fired.message);
            assert!(
                fired.message.contains(&added.to_string()),
                "{}",
                fired.message
            );
            assert!(fired.message.contains("800"), "{}", fired.message);
            assert!(fired.message.contains("2000"), "{}", fired.message);
        }
    }

    #[test]
    fn error_band_starts_at_2001() {
        let fired = check_commit(&input(&oid('c'), 2001), &binding()).expect("2001 fires");
        assert_eq!(fired.severity, "error");
        assert_eq!(fired.path, ".");
        assert!(fired.message.contains(&oid('c')), "{}", fired.message);
        assert!(fired.message.contains("2001"), "{}", fired.message);
        assert!(fired.message.contains("800"), "{}", fired.message);
        assert!(fired.message.contains("2000"), "{}", fired.message);
    }

    #[test]
    fn small_commits_totalling_over_the_limit_are_not_blocked() {
        // Three 700-line commits total 2100 added lines yet every
        // commit is inside the clean band: no finding at all.
        let clean = vec![
            input(&oid('d'), 700),
            input(&oid('e'), 700),
            input(&oid('f'), 700),
        ];
        assert!(check_commits(&clean, &binding()).is_empty());
        // Two 1100-line commits total 2200: advisories only, the
        // range total never becomes an error.
        let advisory = vec![input(&oid('d'), 1100), input(&oid('e'), 1100)];
        let findings = check_commits(&advisory, &binding());
        assert_eq!(findings.len(), 2);
        assert!(findings.iter().all(|f| f.severity == "advisory"));
    }

    #[test]
    fn oversize_commit_fires_with_its_oid_even_when_later_reverted() {
        // The revert commit itself adds nothing, but the oversize
        // commit before it still fires under its own OID.
        let inputs = vec![input(&oid('9'), 2001), input(&oid('8'), 0)];
        let findings = check_commits(&inputs, &binding());
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, "error");
        assert!(
            findings[0].message.contains(&oid('9')),
            "{}",
            findings[0].message
        );
        assert!(
            !findings[0].message.contains(&oid('8')),
            "{}",
            findings[0].message
        );
    }

    #[test]
    fn findings_keep_input_order_and_skip_clean_commits() {
        let inputs = vec![
            input(&oid('1'), 10),
            input(&oid('2'), 5000),
            input(&oid('3'), 900),
        ];
        let findings = check_commits(&inputs, &binding());
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].severity, "error");
        assert!(findings[0].message.contains(&oid('2')));
        assert_eq!(findings[1].severity, "advisory");
        assert!(findings[1].message.contains(&oid('3')));
    }
}
