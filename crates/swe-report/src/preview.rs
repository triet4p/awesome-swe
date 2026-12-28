//! Read-only selection explanation formatting for discovery preview.
//!
//! Caller-mapped view of the full rule inventory (including skipped
//! rules) and the planned per-floor axes. Formatting only: the caller
//! supplies the states and reasons derived from facts and the single
//! authority; this module never reads a catalog, a check report, or a
//! tool, and never derives a pass, blocked, covered, or pull-request
//! verdict from the listed targets.

use serde::Serialize;

/// Selection state of one catalog rule or planned axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplanationState {
    Selected,
    SkippedNotApplicable,
    Gap,
    Undetermined,
}

impl ExplanationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Selected => "selected",
            Self::SkippedNotApplicable => "skipped-not-applicable",
            Self::Gap => "gap",
            Self::Undetermined => "undetermined",
        }
    }
}

/// Whether an observed empty set is real or the result of missing data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FactGrounding {
    RealEmpty,
    MissingData,
}

impl FactGrounding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RealEmpty => "real-empty",
            Self::MissingData => "missing-data",
        }
    }
}

/// One rule in the complete preview inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RowView {
    pub rule_id: String,
    pub version: u64,
    pub status: String,
    pub owner: String,
    pub superseded_by: Option<String>,
    pub logical_role: String,
    pub verifier: String,
    pub language: String,
    pub state: ExplanationState,
    pub blocking: bool,
    pub reasons: Vec<String>,
    pub locator: Option<String>,
}

/// One planned floor axis using the coverage axis names and the
/// `requested`/`gaps` meanings without claiming covered evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AxisView {
    pub language: String,
    pub rule_id: String,
    pub verifier: String,
    pub requested: Vec<String>,
    pub gaps: Vec<String>,
    pub state: ExplanationState,
}

/// Complete caller-mapped preview explanation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExplanationView {
    pub mode: String,
    pub base_oid: Option<String>,
    pub head_oid: Option<String>,
    pub grounding: FactGrounding,
    pub changed_paths: Vec<String>,
    pub python_targets: Vec<String>,
    pub protected_proposals: Vec<String>,
    pub profile_proposals: Vec<String>,
    pub grants_protected_gate: bool,
    pub inventory: Vec<RowView>,
    pub planned_axes: Vec<AxisView>,
    pub mixed_packages: Vec<String>,
    pub undetermined: Vec<String>,
    pub conflicts: Vec<String>,
    pub rejected_proposals: Vec<String>,
    pub limits: Vec<String>,
}

/// Serialize a preview explanation as one JSON object.
pub fn to_json(view: &ExplanationView) -> Result<String, String> {
    serde_json::to_string(view).map_err(|err| err.to_string())
}

/// Render the same explanation as plain text, listing every rule in
/// the inventory including skipped and undetermined rows.
pub fn to_text(view: &ExplanationView) -> String {
    let mut out = format!("mode: {}\nfacts: {}\n", view.mode, view.grounding.as_str());
    if let Some(base) = &view.base_oid {
        out.push_str(&format!("base: {base}\n"));
    }
    if let Some(head) = &view.head_oid {
        out.push_str(&format!("head: {head}\n"));
    }
    out.push_str(&format!(
        "changed_paths: {}\npython_targets: {}\n",
        join_or_none(&view.changed_paths),
        join_or_none(&view.python_targets)
    ));
    out.push_str(&format!(
        "protected_proposals: {}\nprofile_proposals: {}\n",
        join_or_none(&view.protected_proposals),
        join_or_none(&view.profile_proposals)
    ));
    out.push_str(&format!(
        "grants_protected_gate: {}\n",
        view.grants_protected_gate
    ));

    if view.inventory.is_empty() {
        out.push_str("inventory: none\n");
    } else {
        out.push_str("inventory:\n");
        for row in &view.inventory {
            out.push_str(&format!(
                "  {} v{} status={} role={} language={} state={} blocking={}",
                row.rule_id,
                row.version,
                row.status,
                row.logical_role,
                row.language,
                row.state.as_str(),
                row.blocking
            ));
            if let Some(superseded_by) = &row.superseded_by {
                out.push_str(&format!(" superseded_by={superseded_by}"));
            }
            if let Some(locator) = &row.locator {
                out.push_str(&format!(" locator={locator}"));
            }
            out.push('\n');
            for reason in &row.reasons {
                out.push_str(&format!("    reason: {reason}\n"));
            }
        }
    }

    if view.planned_axes.is_empty() {
        out.push_str("planned_axes: none\n");
    } else {
        out.push_str("planned_axes:\n");
        for axis in &view.planned_axes {
            out.push_str(&format!(
                "  {}:{} state={} requested={} gaps={}\n",
                axis.language,
                axis.rule_id,
                axis.state.as_str(),
                join_or_none(&axis.requested),
                join_or_none(&axis.gaps)
            ));
        }
    }

    out.push_str(&format!(
        "mixed_packages: {}\n",
        join_or_none(&view.mixed_packages)
    ));
    out.push_str(&format!(
        "undetermined: {}\n",
        join_or_none(&view.undetermined)
    ));
    out.push_str(&format!("conflicts: {}\n", join_or_none(&view.conflicts)));
    out.push_str(&format!(
        "rejected_proposals: {}\n",
        join_or_none(&view.rejected_proposals)
    ));
    out.push_str(&format!("limits: {}\n", join_or_none(&view.limits)));
    out
}

fn join_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, state: ExplanationState, reasons: &[&str]) -> RowView {
        RowView {
            rule_id: id.to_string(),
            version: 1,
            status: "active".to_string(),
            owner: "aw-swe".to_string(),
            superseded_by: None,
            logical_role: "deterministic".to_string(),
            verifier: "check:suppression/bare".to_string(),
            language: "python".to_string(),
            state,
            blocking: true,
            reasons: reasons.iter().map(|s| (*s).to_string()).collect(),
            locator: Some("rules/SUP-001.toml".to_string()),
        }
    }

    fn view() -> ExplanationView {
        ExplanationView {
            mode: "base_head".to_string(),
            base_oid: Some("a".repeat(40)),
            head_oid: Some("b".repeat(40)),
            grounding: FactGrounding::RealEmpty,
            changed_paths: vec!["README.md".to_string()],
            python_targets: Vec::new(),
            protected_proposals: Vec::new(),
            profile_proposals: Vec::new(),
            grants_protected_gate: false,
            mixed_packages: vec!["services/api (python)".to_string()],
            inventory: vec![
                row(
                    "SUP-001",
                    ExplanationState::SkippedNotApplicable,
                    &["docs-only change activates no file-local detector"],
                ),
                row(
                    "CFG-002",
                    ExplanationState::Gap,
                    &["required binding missing"],
                ),
                row(
                    "SEM-001",
                    ExplanationState::Undetermined,
                    &["no detector for semantic role"],
                ),
            ],
            planned_axes: vec![AxisView {
                language: "python".to_string(),
                rule_id: "SUP-001".to_string(),
                verifier: "check:suppression/bare".to_string(),
                requested: Vec::new(),
                gaps: vec!["no changed Python target".to_string()],
                state: ExplanationState::SkippedNotApplicable,
            }],
            undetermined: vec!["no detector for semantic role".to_string()],
            conflicts: Vec::new(),
            rejected_proposals: Vec::new(),
            limits: vec!["preview lists planned targets; it never runs a gate".to_string()],
        }
    }

    #[test]
    fn text_lists_skipped_gap_and_undetermined_without_verdict_claims() {
        let text = to_text(&view());
        assert!(text.contains("facts: real-empty"), "{text}");
        assert!(
            text.contains("SUP-001 v1 status=active role=deterministic language=python state=skipped-not-applicable"),
            "{text}"
        );
        assert!(text.contains("state=gap"), "{text}");
        assert!(text.contains("state=undetermined"), "{text}");
        assert!(text.contains("grants_protected_gate: false"), "{text}");
        assert!(text.contains("planned_axes:"), "{text}");
        assert!(!text.contains("covered"), "{text}");
        assert!(!text.contains("verdict:"), "{text}");
        assert!(!text.contains("pass"), "{text}");
    }

    #[test]
    fn json_preserves_full_inventory_and_never_claims_coverage() {
        let json = to_json(&view()).expect("serialize view");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(parsed["grounding"], "real_empty");
        assert_eq!(parsed["grants_protected_gate"], false);
        let inventory = parsed["inventory"].as_array().expect("inventory array");
        assert_eq!(inventory.len(), 3);
        assert_eq!(inventory[0]["state"], "skipped_not_applicable");
        assert_eq!(inventory[1]["state"], "gap");
        assert_eq!(inventory[2]["state"], "undetermined");
        assert!(!json.contains("covered"), "{json}");
        assert!(!json.contains("\"pr\""), "{json}");
    }
}
