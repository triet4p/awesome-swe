//! Read-only selection explanation formatting for discovery preview.
//!
//! Caller-mapped view of the full rule inventory (including skipped
//! rules) and the planned per-floor axes. Formatting only: the caller
//! supplies the states and reasons derived from facts and the single
//! authority; this module never reads a catalog, a check report, or a
//! tool, and never derives a pass, blocked, covered, or pull-request
//! verdict from the listed targets.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod validation;
pub use validation::{ValidationError, validate_v1};

/// Exact preview schema identifier and its major version (1).
pub const SCHEMA: &str = "aw-swe-preview/1";

/// Selection state of one catalog rule or planned axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    #[serde(default)]
    pub next_step: String,
}

/// One planned floor axis using the coverage axis names and the
/// `requested`/`gaps` meanings without claiming covered evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxisView {
    pub language: String,
    pub rule_id: String,
    pub verifier: String,
    pub requested: Vec<String>,
    pub gaps: Vec<String>,
    pub state: ExplanationState,
}

/// Complete caller-mapped preview explanation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    pub suggested_profile: Option<String>,
    pub suggested_profile_reason: Option<String>,
    pub default_profile_in_use: Option<String>,
    pub profile_state: Option<String>,
    pub profile_declared: Option<String>,
    pub profile_diagnostic: Option<String>,
}

/// Serialize a preview explanation as one JSON object.
pub fn to_json(view: &ExplanationView) -> Result<String, String> {
    serde_json::to_string(view).map_err(|err| err.to_string())
}

/// Versioned read-only preview report. The schema field carries the
/// major version; an unknown major is rejected before fields are
/// interpreted. Forward-compatible additive data belongs only in
/// `extensions`, whose keys v1 consumers ignore. Unknown fields
/// anywhere else are rejected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewReport {
    pub schema: String,
    pub explanation: ExplanationView,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

/// Serialize a versioned preview report as one JSON object.
pub fn to_report_json(report: &PreviewReport) -> Result<String, String> {
    serde_json::to_string(report).map_err(|err| err.to_string())
}

/// Render the same explanation as plain text, prefixed by its schema
/// version and listing every rule including skipped and undetermined rows.
pub fn to_report_text(report: &PreviewReport) -> String {
    format!(
        "schema: {}\n{}",
        report.schema,
        to_text(&report.explanation)
    )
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
    if view.suggested_profile.is_some() {
        out.push_str(&format!(
            "suggested_profile: {}\nsuggested_profile_reason: {}\ndefault_profile_in_use: {}\nprofile_state: {}\nprofile_declared: {}\nprofile_diagnostic: {}\n",
            view.suggested_profile.as_deref().unwrap_or("none"),
            view.suggested_profile_reason.as_deref().unwrap_or("none"),
            view.default_profile_in_use.as_deref().unwrap_or("none"),
            view.profile_state.as_deref().unwrap_or("none"),
            optional_or_none(view.profile_declared.as_deref()),
            optional_or_none(view.profile_diagnostic.as_deref()),
        ));
    }

    if view.inventory.is_empty() {
        out.push_str("inventory: none\n");
    } else {
        out.push_str("inventory:\n");
        for row in &view.inventory {
            out.push_str(&format!(
                "  {} v{} status={} role={} language={} state={} blocking={} owner={} verifier={}",
                row.rule_id,
                row.version,
                row.status,
                row.logical_role,
                row.language,
                row.state.as_str(),
                row.blocking,
                row.owner,
                row.verifier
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
            out.push_str(&format!(
                "    next_step: {}\n",
                if row.next_step.is_empty() {
                    "none".to_string()
                } else {
                    row.next_step.clone()
                }
            ));
        }
    }

    if view.planned_axes.is_empty() {
        out.push_str("planned_axes: none\n");
    } else {
        out.push_str("planned_axes:\n");
        for axis in &view.planned_axes {
            out.push_str(&format!(
                "  {}:{} state={} requested={} gaps={} verifier={}\n",
                axis.language,
                axis.rule_id,
                axis.state.as_str(),
                join_or_none(&axis.requested),
                join_or_none(&axis.gaps),
                axis.verifier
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

fn optional_or_none(text: Option<&str>) -> &str {
    text.unwrap_or("none")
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
            next_step: match state {
                ExplanationState::Selected | ExplanationState::SkippedNotApplicable => {
                    String::new()
                }
                ExplanationState::Gap | ExplanationState::Undetermined => {
                    "Resolve the missing or invalid source, then rerun preview".to_string()
                }
            },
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
            suggested_profile: Some("lightweight".to_string()),
            suggested_profile_reason: Some(
                "no effective catalog; `.swe/config.toml` is absent".to_string(),
            ),
            default_profile_in_use: Some("balanced".to_string()),
            profile_state: Some("suggested".to_string()),
            profile_declared: None,
            profile_diagnostic: None,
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

    fn report_json() -> String {
        to_report_json(&PreviewReport {
            schema: SCHEMA.to_string(),
            explanation: view(),
            extensions: BTreeMap::new(),
        })
        .expect("serialize report")
    }

    #[test]
    fn report_validation_accepts_v1_and_ignores_unknown_extension_keys() {
        let parsed = validate_v1(&report_json()).expect("valid v1 report");
        assert_eq!(parsed.schema, SCHEMA);
        assert_eq!(parsed.explanation.inventory.len(), 3);

        let mut value: Value = serde_json::from_str(&report_json()).expect("parse report");
        value["extensions"] = serde_json::json!({"future.consumer_hint": "ignored"});
        let parsed = validate_v1(&value.to_string()).expect("optional extension ignored");
        assert_eq!(parsed.explanation.grounding, FactGrounding::RealEmpty);
    }

    #[test]
    fn report_validation_rejects_unknown_major_and_unknown_fields() {
        let mut value: Value = serde_json::from_str(&report_json()).expect("parse report");
        value["schema"] = Value::from("aw-swe-preview/2");
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::UnknownMajor(
                "aw-swe-preview/2".to_string()
            ))
        );

        let mut value: Value = serde_json::from_str(&report_json()).expect("parse report");
        value["extra"] = Value::from("unexpected");
        assert!(matches!(
            validate_v1(&value.to_string()),
            Err(ValidationError::UnknownField(_))
        ));

        let mut value: Value = serde_json::from_str(&report_json()).expect("parse report");
        value["explanation"]["inventory"][0]["extra"] = Value::from("unexpected");
        assert!(matches!(
            validate_v1(&value.to_string()),
            Err(ValidationError::UnknownField(_))
        ));

        let mut value: Value = serde_json::from_str(&report_json()).expect("parse report");
        value.as_object_mut().expect("object").remove("explanation");
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::MissingField("explanation"))
        );
    }

    #[test]
    fn report_text_starts_with_schema_and_keeps_explanation() {
        let text = to_report_text(&validate_v1(&report_json()).expect("valid v1 report"));
        assert!(text.starts_with("schema: aw-swe-preview/1\n"), "{text}");
        assert!(text.contains("state=skipped-not-applicable"), "{text}");
        assert!(!text.contains("verdict:"), "{text}");
    }

    #[test]
    fn text_carries_profile_state_and_row_next_steps() {
        let mut sample = view();
        sample.profile_state = Some("invalid".to_string());
        sample.profile_diagnostic =
            Some("invalid .swe/config.toml at `profile`: UnknownValue".to_string());
        let text = to_text(&sample);
        assert!(text.contains("suggested_profile: lightweight\n"), "{text}");
        assert!(
            text.contains("default_profile_in_use: balanced\n"),
            "{text}"
        );
        assert!(text.contains("profile_state: invalid\n"), "{text}");
        assert!(text.contains("profile_declared: none\n"), "{text}");
        assert!(
            text.contains(
                "profile_diagnostic: invalid .swe/config.toml at `profile`: UnknownValue\n"
            ),
            "{text}"
        );
        assert!(text.contains("    next_step: none\n"), "{text}");
        assert_eq!(
            text.matches("    next_step: Resolve the missing").count(),
            2
        );
    }

    #[test]
    fn text_carries_row_owner_and_verifier_and_axis_verifier() {
        let mut sample = view();
        sample.inventory[0].owner = "rule-owners".to_string();
        sample.inventory[0].verifier = "check:suppression/bare".to_string();
        sample.planned_axes[0].verifier = "check:suppression/bare".to_string();
        let text = to_text(&sample);
        assert!(
            text.contains("owner=rule-owners verifier=check:suppression/bare"),
            "{text}"
        );
        assert!(
            text.contains("gaps=no changed Python target verifier=check:suppression/bare"),
            "{text}"
        );
    }

    #[test]
    fn validation_rejects_noncanonical_schema_enums_and_extension_bounds() {
        let base: Value = serde_json::from_str(&report_json()).expect("parse report");
        let mut value = base.clone();
        value["schema"] = Value::from("aw-swe-preview/01");
        assert!(matches!(
            validate_v1(&value.to_string()),
            Err(ValidationError::UnknownMajor(_))
        ));

        let mut value = base.clone();
        value["explanation"]["mode"] = Value::from("custom");
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::InvalidValue("mode"))
        );

        let mut value = base.clone();
        value["explanation"]["grants_protected_gate"] = Value::Bool(true);
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::InvalidValue("grants_protected_gate"))
        );

        let mut value = base.clone();
        value["explanation"]["base_oid"] = Value::from("HEAD");
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::InvalidValue("base_oid"))
        );

        let mut value = base.clone();
        value["explanation"]["inventory"][0]["status"] = Value::from("unknown");
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::InvalidValue("status"))
        );

        let mut value = base.clone();
        value["explanation"]["inventory"][0]["logical_role"] = Value::from("unknown");
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::InvalidValue("logical_role"))
        );

        let mut value = base.clone();
        value["explanation"]["inventory"][0]
            .as_object_mut()
            .expect("row object")
            .remove("locator");
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::MissingField("locator"))
        );

        let mut value = base.clone();
        value["extensions"] = serde_json::json!({});
        let extensions = value["extensions"]
            .as_object_mut()
            .expect("extensions object");
        for index in 0..17 {
            extensions.insert(format!("ext{index}"), Value::from(index));
        }
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::InvalidValue("extensions"))
        );

        let mut value = base;
        value["extensions"] = serde_json::json!({".leading_punctuation": 1});
        assert_eq!(
            validate_v1(&value.to_string()),
            Err(ValidationError::InvalidValue("extensions"))
        );
    }

    fn raw_version_json(literal: &str) -> String {
        let base = report_json();
        assert!(base.contains("\"version\":1,"), "{base}");
        base.replacen("\"version\":1,", &format!("\"version\":{literal},"), 1)
    }

    #[test]
    fn validation_uses_exact_u64_version_bounds_from_raw_input() {
        for (literal, expected) in [
            ("0", 0_u64),
            ("9223372036854775808", 9223372036854775808_u64),
            ("18446744073709551615", u64::MAX),
        ] {
            let parsed = validate_v1(&raw_version_json(literal)).expect("u64 version");
            assert_eq!(
                parsed.explanation.inventory[0].version, expected,
                "{literal}"
            );
        }
        for literal in ["18446744073709551616", "-1"] {
            assert_eq!(
                validate_v1(&raw_version_json(literal)),
                Err(ValidationError::InvalidValue("version")),
                "{literal}"
            );
        }
    }

    #[test]
    fn validation_uses_exact_raw_lexemes_for_integral_float_versions() {
        for (literal, expected) in [
            ("1.0", 1_u64),
            ("9007199254740992.0", 9007199254740992_u64),
            ("9007199254740993.0", 9007199254740993_u64),
            ("9007199254740994.0", 9007199254740994_u64),
            ("18446744073709551615.0", u64::MAX),
            ("1e2", 100_u64),
            ("-0", 0_u64),
            ("-0.0", 0_u64),
            ("0e21", 0_u64),
            ("0.0e-5", 0_u64),
        ] {
            let parsed = validate_v1(&raw_version_json(literal)).expect("exact integral version");
            assert_eq!(
                parsed.explanation.inventory[0].version, expected,
                "{literal}"
            );
        }
        for literal in [
            "1.00000000000000001",
            "1.5",
            "1e20",
            "18446744073709551616.0",
            "-1.0",
            "-0.5",
            "1e-1",
        ] {
            assert_eq!(
                validate_v1(&raw_version_json(literal)),
                Err(ValidationError::InvalidValue("version")),
                "{literal}"
            );
        }
    }

    #[test]
    fn validation_normalizes_duplicate_row_versions_with_last_wins() {
        let base = report_json();
        let key = "\"version\":1,";

        let first = base.replacen(key, "\"version\":1,\"version\":2,", 1);
        let parsed = validate_v1(&first).expect("duplicate first-row version");
        assert_eq!(parsed.explanation.inventory[0].version, 2);
        assert_eq!(parsed.explanation.inventory[1].version, 1);
        assert_eq!(parsed.explanation.inventory[2].version, 1);

        let split = base.find(key).expect("first version key") + key.len();
        let (head, tail) = base.split_at(split);
        let later = format!(
            "{head}{}",
            tail.replacen(key, "\"version\":1,\"version\":9007199254740993.0,", 1)
        );
        let parsed = validate_v1(&later).expect("duplicate later-row version");
        assert_eq!(parsed.explanation.inventory[0].version, 1);
        assert_eq!(parsed.explanation.inventory[1].version, 9007199254740993);
        assert_eq!(parsed.explanation.inventory[2].version, 1);

        let escaped = base.replacen(key, "\"version\":2,\"vers\\u0069on\":3,", 1);
        let parsed = validate_v1(&escaped).expect("escaped duplicate row version");
        assert_eq!(parsed.explanation.inventory[0].version, 3);
        assert_eq!(parsed.explanation.inventory[1].version, 1);
    }

    #[test]
    fn validation_binds_version_lexemes_structurally() {
        let base = raw_version_json("9007199254740993.0");
        let with_extensions = base.replacen(
            "{\"schema\"",
            "{\"extensions\":{\"version\":999},\"schema\"",
            1,
        );
        assert_eq!(
            validate_v1(&with_extensions)
                .expect("root extensions do not substitute row version")
                .explanation
                .inventory[0]
                .version,
            9007199254740993
        );

        let escaped = base.replacen(
            "\"version\":9007199254740993.0,",
            "\"vers\\u0069on\":9007199254740993.0,",
            1,
        );
        assert_eq!(
            validate_v1(&escaped)
                .expect("escaped row key is recognized")
                .explanation
                .inventory[0]
                .version,
            9007199254740993
        );

        let nested = base.replacen(
            "\"rule_id\":\"SUP-001\",",
            "\"rule_id\":\"SUP-001\",\"extensions\":{\"version\":999},",
            1,
        );
        assert_eq!(
            validate_v1(&nested),
            Err(ValidationError::UnknownField("extensions".to_string()))
        );
    }
}
