//! Mapping from the selection explanation into the formatter-owned
//! preview view. No derivation of verdicts, findings, or coverage.

use swe_report::preview as report_preview;

use super::{FactGrounding, SelectionExplanation, SelectionState};

impl SelectionExplanation {
    /// Map into the formatter-owned preview view.
    pub fn view(&self) -> report_preview::ExplanationView {
        let state = |state: SelectionState| match state {
            SelectionState::Selected => report_preview::ExplanationState::Selected,
            SelectionState::SkippedNotApplicable => {
                report_preview::ExplanationState::SkippedNotApplicable
            }
            SelectionState::Gap => report_preview::ExplanationState::Gap,
            SelectionState::Undetermined => report_preview::ExplanationState::Undetermined,
        };
        let grounding = match self.grounding {
            FactGrounding::RealEmpty => report_preview::FactGrounding::RealEmpty,
            FactGrounding::MissingData => report_preview::FactGrounding::MissingData,
        };
        report_preview::ExplanationView {
            mode: self.mode.clone(),
            base_oid: self.base_oid.clone(),
            head_oid: self.head_oid.clone(),
            grounding,
            changed_paths: self.changed_paths.clone(),
            python_targets: self.python_targets.clone(),
            protected_proposals: self.protected_proposals.clone(),
            profile_proposals: self.profile_proposals.clone(),
            grants_protected_gate: self.grants_protected_gate,
            mixed_packages: self.mixed_packages.clone(),
            inventory: self
                .inventory
                .iter()
                .map(|row| report_preview::RowView {
                    rule_id: row.rule_id.clone(),
                    version: row.version,
                    status: row.status.clone(),
                    owner: row.owner.clone(),
                    superseded_by: row.superseded_by.clone(),
                    logical_role: row.logical_role.as_str().to_string(),
                    verifier: row.verifier.clone(),
                    language: row.language.clone(),
                    state: state(row.state),
                    blocking: row.blocking,
                    reasons: row.reasons.clone(),
                    locator: row.locator.clone(),
                    next_step: row.next_step.clone(),
                })
                .collect(),
            planned_axes: self
                .planned_axes
                .iter()
                .map(|axis| report_preview::AxisView {
                    language: axis.language.clone(),
                    rule_id: axis.rule_id.clone(),
                    verifier: axis.verifier.clone(),
                    requested: axis.requested.clone(),
                    gaps: axis.gaps.clone(),
                    state: state(axis.state),
                })
                .collect(),
            undetermined: self.undetermined.clone(),
            conflicts: self.conflicts.clone(),
            rejected_proposals: self.rejected_proposals.clone(),
            limits: self.limits.clone(),
            suggested_profile: Some(self.profile.suggested_profile.clone()),
            suggested_profile_reason: Some(self.profile.suggested_profile_reason.clone()),
            default_profile_in_use: Some(self.profile.default_profile_in_use.clone()),
            profile_state: Some(self.profile.profile_state.as_str().to_string()),
            profile_declared: self.profile.profile_declared.clone(),
            profile_diagnostic: self.profile.profile_diagnostic.clone(),
        }
    }
}
