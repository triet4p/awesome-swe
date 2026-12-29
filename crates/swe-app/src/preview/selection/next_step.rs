//! Actionable recovery step for one preview inventory row.
//!
//! Derived only from the row's state and filtered reasons; never runs a
//! tool, grants approval, or changes an approved obligation.

use super::{PreviewRuleMeta, SelectionState};

/// Actionable recovery step for one row. Selected and skipped rows
/// state no action; gap and undetermined rows always carry a step that
/// points at the missing evidence, invalid authority or approval needed.
pub(super) fn for_row(meta: &PreviewRuleMeta, state: SelectionState, reasons: &[String]) -> String {
    match state {
        SelectionState::Selected | SelectionState::SkippedNotApplicable => String::new(),
        SelectionState::Gap | SelectionState::Undetermined => {
            let text = reasons.join(" ");
            if text.contains("mixed package inventory could not be discovered") {
                return "Authorize a readable Git worktree root and rerun `aw-swe preview --root <dir>`; an empty `mixed_packages` with this reason means unknown, not zero".to_string();
            }
            if text.contains("insufficient facts")
                || text.contains("base and head full OIDs")
                || text.contains("cannot diff")
                || text.contains("content unreadable")
            {
                return "Rerun `aw-swe preview --root <dir> --base <full-base-oid> --head <full-head-oid>` with readable full-OID commits; missing facts are never treated as not applicable".to_string();
            }
            if text.contains("no effective single catalog authority") || text.contains("conflict") {
                return "Resolve the competing or invalid catalog/policy sources listed in `conflicts` and `rejected_proposals`, then rerun preview; conflicting sources have no winner".to_string();
            }
            if text.contains("draft status") {
                return format!(
                    "Keep `{}` in draft until an active binding is approved; do not rely on it for selection",
                    meta.rule_id
                );
            }
            if text.contains("evidence from version") {
                return format!(
                    "Re-establish version-{} evidence for `{}` before relying on it",
                    meta.version, meta.rule_id
                );
            }
            if text.contains("binding")
                || text.contains("pin")
                || text.contains("floor")
                || text.contains("stage mapping")
            {
                return format!(
                    "Resolve the missing or invalid {}/floor fact at the approved base, then rerun `aw-swe preview --root <dir> --base <full-base-oid> --head <full-head-oid>`; do not lower approved obligations",
                    meta.verifier
                );
            }
            format!(
                "Review `reasons` for `{}`, supply the missing facts or approved source, then rerun `aw-swe preview --root <dir> --base <full-base-oid> --head <full-head-oid>`",
                meta.rule_id
            )
        }
    }
}
