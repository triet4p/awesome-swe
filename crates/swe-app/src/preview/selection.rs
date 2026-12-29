//! Selection explanation on the same applicability seam as v1 checks.
//!
//! Facts come from the single authority resolved by [`super::authority`],
//! the shared pure selectors in [`crate::applicability`], the per-floor
//! fact loaders, and the built-in suppression predicate. Nothing here
//! calls `check_protected`, `run_coverage`, a native tool, or a
//! consumer; the output is a full inventory of planned, selected,
//! skipped, gap, and undetermined rules — never a pass, blocked,
//! covered, or pull-request verdict.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use facts::{collect_metas, gather, plan_axes};

use serde::Serialize;
use swe_check::suppression::{self as broad_suppression, ChangedLineRange, SuppressionBinding};
use swe_context::discovery::MixedInventoryStatus;
use swe_context::git::ChangedPythonFile;
use swe_registry::{
    Kind, RuleRecord, Status, VERIFIER_ABSOLUTE_PATHS, VERIFIER_BUDGET, VERIFIER_COMMIT_BUDGET,
    VERIFIER_EDGE_POLICY, VERIFIER_GRANTS, VERIFIER_IMPORT_CYCLES, VERIFIER_PIN,
    VERIFIER_SCHEMA_DESCRIPTION, VERIFIER_SCOPE, VERIFIER_SEAM, VERIFIER_STAGE_MAPPING,
    VERIFIER_STALE_NOQA, VERIFIER_SUPPRESSION, VERIFIER_TRACKED_PATHS,
};

use crate::applicability::{self, BindingsApplicability};
use crate::coverage::AxisBinding;
use crate::preview::authority::AuthorityResolution;
use crate::suppression_run::SUPPRESSION_TOOL;

mod facts;
mod next_step;
pub mod profile;
#[cfg(test)]
mod tests;
mod view;

const PREVIEW_LIMIT: &str = "preview lists planned targets and gaps from base facts only; it runs no gate, tool, or consumer and yields no verdict";
const BUILTIN_VERIFIERS: &[&str] = &[
    VERIFIER_SUPPRESSION,
    VERIFIER_SCOPE,
    VERIFIER_GRANTS,
    VERIFIER_PIN,
    VERIFIER_BUDGET,
    VERIFIER_IMPORT_CYCLES,
    VERIFIER_STAGE_MAPPING,
    VERIFIER_STALE_NOQA,
    VERIFIER_EDGE_POLICY,
    VERIFIER_COMMIT_BUDGET,
    VERIFIER_ABSOLUTE_PATHS,
    VERIFIER_TRACKED_PATHS,
    VERIFIER_SCHEMA_DESCRIPTION,
    VERIFIER_SEAM,
];

/// Selection state of one rule or planned axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionState {
    Selected,
    SkippedNotApplicable,
    Gap,
    Undetermined,
}

impl SelectionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Selected => "selected",
            Self::SkippedNotApplicable => "skipped-not-applicable",
            Self::Gap => "gap",
            Self::Undetermined => "undetermined",
        }
    }
}

/// Roadmap chapter 06 logical role of a knowledge unit. These roles
/// are derived from v1 record fields and never stored in a v1 record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LogicalRole {
    Deterministic,
    Native,
    Heuristic,
    Semantic,
    ProceduralSkill,
    Protocol,
}

impl LogicalRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deterministic => "deterministic",
            Self::Native => "native",
            Self::Heuristic => "heuristic",
            Self::Semantic => "semantic",
            Self::ProceduralSkill => "procedural-skill",
            Self::Protocol => "protocol",
        }
    }
}

/// Whether an observed empty set is real or the result of missing data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FactGrounding {
    RealEmpty,
    #[default]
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

/// What kind of detector or adapter backs a rule in this binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectorKind {
    BuiltIn,
    NativeAdapter,
    SignalOnly,
    ExternalConsumer,
    None,
}

/// Pure observation of the built-in broad-suppression predicate over
/// changed Python lines, without creating a finding or a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateSignal {
    BroadSuppressionToken,
    StringLiteralOnly,
    SpecificSuppressionToken,
    NoSignal,
    Unreadable,
}

/// Synthetic semantic facts supplied by a caller for semantic preview;
/// preview never invokes a consumer or fabricates installed-history
/// content from these signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SemanticSignals {
    pub valid_retry_call_count: bool,
    pub out_of_graph_consumer: bool,
}

/// Preview-only metadata derived from a v1 [`RuleRecord`] or supplied
/// synthetically for a semantic knowledge unit. It is deliberately not
/// a v1 record kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewRuleMeta {
    pub rule_id: String,
    pub version: u64,
    pub status: Status,
    pub owner: String,
    pub superseded_by: Option<String>,
    pub logical_role: LogicalRole,
    pub detector: DetectorKind,
    pub verifier: String,
    pub trigger: Vec<String>,
    pub applies_include: Vec<String>,
    pub applies_exclude: Vec<String>,
    pub gate: Option<String>,
    pub required: bool,
    pub severity: String,
    pub language: String,
    pub locator: String,
    /// Version of the evidence being considered for reuse, if any.
    pub evidence_version: Option<u64>,
    pub semantic_signals: SemanticSignals,
}

impl PreviewRuleMeta {
    /// Map a v1 catalog record to its logical role and detector without
    /// changing the v1 record or its kind enum.
    pub fn from_record(locator: &str, record: &RuleRecord) -> Self {
        let logical_role = match record.kind {
            Kind::Protocol => LogicalRole::Protocol,
            Kind::Skill => LogicalRole::ProceduralSkill,
            Kind::Hard | Kind::Advisory => {
                if record.verifier.starts_with("native:") {
                    LogicalRole::Native
                } else if BUILTIN_VERIFIERS.contains(&record.verifier.as_str()) {
                    LogicalRole::Deterministic
                } else {
                    LogicalRole::Heuristic
                }
            }
        };
        let detector = match logical_role {
            LogicalRole::Native => DetectorKind::NativeAdapter,
            LogicalRole::Deterministic => {
                if BUILTIN_VERIFIERS.contains(&record.verifier.as_str()) {
                    DetectorKind::BuiltIn
                } else {
                    DetectorKind::None
                }
            }
            LogicalRole::Heuristic => DetectorKind::SignalOnly,
            LogicalRole::Protocol | LogicalRole::ProceduralSkill | LogicalRole::Semantic => {
                DetectorKind::ExternalConsumer
            }
        };
        Self {
            rule_id: record.id.clone(),
            version: record.version,
            status: record.status,
            owner: record.owner.clone(),
            superseded_by: record.superseded_by.clone(),
            logical_role,
            detector,
            verifier: record.verifier.clone(),
            trigger: record.trigger.clone(),
            applies_include: record.applies.include.clone(),
            applies_exclude: record.applies.exclude.clone(),
            gate: record.binding.gate.clone(),
            required: record.binding.required,
            severity: record.binding.severity.clone(),
            language: language_for_applies(&record.applies.include),
            locator: locator.to_string(),
            evidence_version: None,
            semantic_signals: SemanticSignals::default(),
        }
    }

    pub fn blocking(&self) -> bool {
        self.required || self.severity == "error"
    }

    pub fn binding_resolves(&self) -> bool {
        self.gate
            .as_deref()
            .is_some_and(|gate| !gate.trim().is_empty())
    }
}

fn language_for_applies(include: &[String]) -> String {
    if include.iter().any(|p| p.contains(".py")) {
        "python".to_string()
    } else if include.iter().any(|p| p.contains(".rs")) {
        "rust".to_string()
    } else if include.iter().any(|p| p.contains(".java")) {
        "java".to_string()
    } else if include
        .iter()
        .any(|p| p.contains(".cpp") || p.contains(".cc"))
    {
        "cpp".to_string()
    } else {
        "all".to_string()
    }
}

/// Floor declaration and extraction facts for one language.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FloorFacts {
    pub declared: bool,
    pub floor_bound: bool,
    pub floor_detail: Option<String>,
    pub stage_mapping: Option<String>,
}

/// Pure facts fed to [`classify`]. Every field comes from a read-only
/// selector, authority lane, or per-floor fact loader.
#[derive(Debug, Clone)]
pub struct SelectionFacts {
    pub grounding: FactGrounding,
    pub changed_paths: Vec<String>,
    pub python_targets: Vec<String>,
    pub protected_proposals: Vec<String>,
    pub profile_proposals: Vec<String>,
    pub applicability: BindingsApplicability,
    pub scope_requested: bool,
    pub catalog_effective: bool,
    pub pin_effective: bool,
    pub expected_ruff_version: Option<String>,
    pub authority_gaps: Vec<String>,
    pub required_binding_missing: BTreeSet<String>,
    pub axis_bindings: BTreeMap<String, AxisBinding>,
    pub declared_languages: BTreeSet<String>,
    pub floors: BTreeMap<String, FloorFacts>,
    pub stage_mapping: Option<String>,
    pub predicate_signal: PredicateSignal,
    pub mixed_status: Option<MixedInventoryStatus>,
    pub mixed_packages: Vec<String>,
    pub mixed_inventory_unavailable: bool,
}

impl Default for SelectionFacts {
    fn default() -> Self {
        Self {
            grounding: FactGrounding::MissingData,
            changed_paths: Vec::new(),
            python_targets: Vec::new(),
            protected_proposals: Vec::new(),
            profile_proposals: Vec::new(),
            applicability: BindingsApplicability::default(),
            scope_requested: false,
            catalog_effective: false,
            pin_effective: false,
            expected_ruff_version: None,
            authority_gaps: Vec::new(),
            required_binding_missing: BTreeSet::new(),
            axis_bindings: BTreeMap::new(),
            declared_languages: BTreeSet::new(),
            floors: BTreeMap::new(),
            stage_mapping: None,
            predicate_signal: PredicateSignal::NoSignal,
            mixed_status: None,
            mixed_packages: Vec::new(),
            mixed_inventory_unavailable: false,
        }
    }
}

impl SelectionFacts {
    pub fn docs_only(&self) -> bool {
        self.grounding == FactGrounding::RealEmpty
            && applicability::docs_only_change(&self.changed_paths)
    }
}

/// One rule in the complete preview inventory, including skipped rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelectionRow {
    pub rule_id: String,
    pub version: u64,
    pub status: String,
    pub owner: String,
    pub superseded_by: Option<String>,
    pub logical_role: LogicalRole,
    pub detector: DetectorKind,
    pub verifier: String,
    pub language: String,
    pub state: SelectionState,
    pub blocking: bool,
    pub reasons: Vec<String>,
    pub locator: Option<String>,
    pub next_step: String,
}

/// One planned floor axis using coverage axis names and the
/// `requested`/`gaps` meanings, with no covered claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlannedAxis {
    pub language: String,
    pub rule_id: String,
    pub verifier: String,
    pub requested: Vec<String>,
    pub gaps: Vec<String>,
    pub state: SelectionState,
}

/// Complete preview selection explanation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelectionExplanation {
    pub mode: String,
    pub base_oid: Option<String>,
    pub head_oid: Option<String>,
    pub grounding: FactGrounding,
    pub changed_paths: Vec<String>,
    pub python_targets: Vec<String>,
    pub protected_proposals: Vec<String>,
    pub profile_proposals: Vec<String>,
    pub grants_protected_gate: bool,
    pub inventory: Vec<SelectionRow>,
    pub planned_axes: Vec<PlannedAxis>,
    pub mixed_packages: Vec<String>,
    pub undetermined: Vec<String>,
    pub conflicts: Vec<String>,
    pub rejected_proposals: Vec<String>,
    pub limits: Vec<String>,
    pub profile: profile::ProfileView,
}

fn row(meta: &PreviewRuleMeta, state: SelectionState, reasons: Vec<String>) -> SelectionRow {
    let next_step = next_step::for_row(meta, state, &reasons);
    SelectionRow {
        rule_id: meta.rule_id.clone(),
        version: meta.version,
        status: meta.status.as_str().to_string(),
        owner: meta.owner.clone(),
        superseded_by: meta.superseded_by.clone(),
        logical_role: meta.logical_role,
        detector: meta.detector,
        verifier: meta.verifier.clone(),
        language: meta.language.clone(),
        state,
        blocking: meta.blocking()
            && !matches!(
                state,
                SelectionState::SkippedNotApplicable | SelectionState::Undetermined
            ),
        reasons,
        locator: Some(meta.locator.clone()),
        next_step,
    }
}

/// Pure classification of one rule against caller-supplied facts.
/// Order matters: lifecycle and missing data outrank applicability,
/// and an unresolved authority never yields a selected or skipped row.
pub fn classify(meta: &PreviewRuleMeta, facts: &SelectionFacts) -> SelectionRow {
    if matches!(meta.status, Status::Dead | Status::Deprecated) {
        return row(
            meta,
            SelectionState::SkippedNotApplicable,
            vec![format!(
                "lifecycle status {} is terminal; not activated",
                meta.status.as_str()
            )],
        );
    }
    if let Some(superseded_by) = &meta.superseded_by {
        return row(
            meta,
            SelectionState::SkippedNotApplicable,
            vec![format!(
                "superseded by {superseded_by}; old-version evidence is not reused"
            )],
        );
    }
    if meta.status == Status::Draft {
        return row(
            meta,
            SelectionState::Undetermined,
            vec!["draft status has no active binding".to_string()],
        );
    }
    if let Some(evidence_version) = meta.evidence_version
        && evidence_version != meta.version
    {
        return row(
            meta,
            SelectionState::Undetermined,
            vec![format!(
                "evidence from version {evidence_version} cannot be reused for version {}",
                meta.version
            )],
        );
    }
    if facts.grounding == FactGrounding::MissingData {
        let mut reasons = vec!["insufficient facts; emptiness is not proven".to_string()];
        reasons.extend(facts.authority_gaps.clone());
        return row(meta, SelectionState::Undetermined, reasons);
    }
    if !facts.catalog_effective {
        return row(
            meta,
            SelectionState::Undetermined,
            vec!["no effective single catalog authority; proposals are not selected".to_string()],
        );
    }

    match meta.logical_role {
        LogicalRole::Semantic => {
            let mut reasons = vec![
                "semantic guidance only; no detector or consumer invoked".to_string(),
                "path match alone never becomes a finding".to_string(),
            ];
            if meta.semantic_signals.valid_retry_call_count {
                reasons.push(
                    "call-count assertion may be a retry contract; neutral signal, no blocker"
                        .to_string(),
                );
            }
            if meta.semantic_signals.out_of_graph_consumer {
                reasons.push("consumer outside the observable graph; no conclusion".to_string());
            }
            return row(meta, SelectionState::SkippedNotApplicable, reasons);
        }
        LogicalRole::ProceduralSkill => {
            return row(
                meta,
                SelectionState::SkippedNotApplicable,
                vec![
                    "procedural skill provides neutral guidance only; no detector or blocker"
                        .to_string(),
                    "no installed-history content is fabricated".to_string(),
                ],
            );
        }
        LogicalRole::Protocol => {
            return row(
                meta,
                SelectionState::SkippedNotApplicable,
                vec!["grant/protocol shape is shape only, not approval".to_string()],
            );
        }
        LogicalRole::Deterministic | LogicalRole::Native | LogicalRole::Heuristic => {}
    }

    if facts.docs_only() {
        return row(
            meta,
            SelectionState::SkippedNotApplicable,
            vec!["docs-only change activates no file-local detector or blocker".to_string()],
        );
    }
    if matches!(
        meta.verifier.as_str(),
        VERIFIER_SUPPRESSION | VERIFIER_PIN | VERIFIER_BUDGET | VERIFIER_SCOPE
    ) && !facts
        .applicability
        .required_verifiers()
        .contains(&meta.verifier.as_str())
    {
        return row(
            meta,
            SelectionState::SkippedNotApplicable,
            vec![if facts.applicability.scope() {
                "scope predicate requested; verifier not required for this pair".to_string()
            } else {
                "no explicit scope request; scope predicate is not applicable".to_string()
            }],
        );
    }
    if meta
        .trigger
        .iter()
        .any(|t| t.eq_ignore_ascii_case("python"))
        && facts.python_targets.is_empty()
    {
        return row(
            meta,
            SelectionState::SkippedNotApplicable,
            vec!["python trigger with no changed .py target".to_string()],
        );
    }
    let targets: &[String] = if meta.language == "python" {
        &facts.python_targets
    } else {
        &facts.changed_paths
    };
    if !targets
        .iter()
        .any(|path| applicability::path_applies(&meta.applies_include, &meta.applies_exclude, path))
    {
        return row(
            meta,
            SelectionState::SkippedNotApplicable,
            vec!["applies include/exclude does not match changed targets".to_string()],
        );
    }
    if matches!(
        meta.detector,
        DetectorKind::None | DetectorKind::SignalOnly | DetectorKind::ExternalConsumer
    ) {
        return row(
            meta,
            SelectionState::SkippedNotApplicable,
            vec![
                "no detector or adapter bound; path match alone never becomes a finding"
                    .to_string(),
            ],
        );
    }

    if !meta.binding_resolves() {
        let state = if meta.blocking() {
            SelectionState::Gap
        } else {
            SelectionState::SkippedNotApplicable
        };
        return row(
            meta,
            state,
            vec![if meta.blocking() {
                "required binding unresolved at base".to_string()
            } else {
                "optional binding unresolved; not a blocker".to_string()
            }],
        );
    }
    if facts.required_binding_missing.contains(&meta.verifier) {
        return row(
            meta,
            SelectionState::Gap,
            vec![format!(
                "required binding missing or invalid at base for {}",
                meta.verifier
            )],
        );
    }
    if meta.logical_role == LogicalRole::Native
        && (facts.expected_ruff_version.is_none()
            || !facts.pin_effective
            || facts.required_binding_missing.contains(VERIFIER_PIN))
    {
        let state = if meta.blocking() {
            SelectionState::Gap
        } else {
            SelectionState::SkippedNotApplicable
        };
        return row(
            meta,
            state,
            vec!["trigger matched but native tool pin/binding insufficient at base".to_string()],
        );
    }
    if let Some(floor) = facts.floors.get(&meta.language) {
        let mut reasons = Vec::new();
        if !floor.floor_bound {
            reasons.push(floor.floor_detail.clone().unwrap_or_else(|| {
                format!("{} floor declared but not bound at base", meta.language)
            }));
        }
        // Stage-mapping failures belong only to the stage axis/rule,
        // matching coverage.rs; they never gate independent legs such
        // as the SUP-001 built-in suppression predicate.
        if meta.verifier == VERIFIER_STAGE_MAPPING
            && let Some(mapping) = &floor.stage_mapping
            && mapping != "matched"
        {
            reasons.push(format!("stage mapping {mapping}"));
        }
        if !reasons.is_empty() {
            return row(meta, SelectionState::Gap, reasons);
        }
    }
    let axis_key = format!("{}:{}", meta.language, meta.rule_id);
    if let Some(binding) = facts.axis_bindings.get(&axis_key)
        && !binding.valid
    {
        return row(
            meta,
            SelectionState::Gap,
            vec![
                binding
                    .detail
                    .clone()
                    .unwrap_or_else(|| "floor axis binding missing or invalid at base".to_string()),
            ],
        );
    }

    let mut reasons =
        vec!["trigger and applies match; planned leg has a detector and binding".to_string()];
    let mut state = SelectionState::Selected;
    if !meta.blocking() {
        reasons.push("optional/advisory binding; never a hard blocker".to_string());
    }
    if meta.verifier == VERIFIER_SUPPRESSION {
        reasons.push(format!(
            "own built-in suppression leg ({SUPPRESSION_TOOL}), independent of the native Ruff leg"
        ));
        match facts.predicate_signal {
            PredicateSignal::BroadSuppressionToken => reasons.push(
                "built-in predicate observes a broad suppression token on a changed line"
                    .to_string(),
            ),
            PredicateSignal::StringLiteralOnly => reasons.push(
                "string-literal '# noqa' is not a comment token; no suppression signal".to_string(),
            ),
            PredicateSignal::SpecificSuppressionToken => reasons.push(
                "specific rule-code suppression; broad-suppression predicate does not fire"
                    .to_string(),
            ),
            PredicateSignal::NoSignal => {
                reasons.push("no broad-suppression token on changed lines".to_string());
            }
            PredicateSignal::Unreadable => {
                state = SelectionState::Undetermined;
                reasons.push("changed Python content unreadable for the built-in predicate".into());
            }
        }
    }
    row(meta, state, reasons)
}

/// Pure predicate observation over changed Python files, sharing the
/// exact built-in predicate used by protected checks. It produces a
/// signal only, never a finding or run verdict.
pub fn predicate_signal(files: &[ChangedPythonFile]) -> PredicateSignal {
    if files.is_empty() {
        return PredicateSignal::NoSignal;
    }
    let binding = SuppressionBinding {
        rule_id: "SUP-001",
        severity: "error",
    };
    let mut unreadable = false;
    let mut broad = false;
    let mut specific = false;
    let mut noqa_text = false;
    for file in files {
        let ranges: Vec<ChangedLineRange> = file
            .head_ranges
            .iter()
            .map(|range| ChangedLineRange::new(range.start, range.count))
            .collect();
        match broad_suppression::check(&file.path, &file.content, &ranges, &binding) {
            Ok(findings) if !findings.is_empty() => broad = true,
            Ok(_) => {}
            Err(_) => unreadable = true,
        }
        for line in changed_lines_text(&file.content, &ranges) {
            let lower = line.to_ascii_lowercase();
            if let Some(pos) = lower.find("# noqa") {
                noqa_text = true;
                let after = lower[pos + "# noqa".len()..].trim_start();
                if after.starts_with(':') && !after[1..].trim().is_empty() {
                    specific = true;
                }
            }
        }
    }
    if broad {
        PredicateSignal::BroadSuppressionToken
    } else if unreadable {
        PredicateSignal::Unreadable
    } else if specific {
        PredicateSignal::SpecificSuppressionToken
    } else if noqa_text {
        PredicateSignal::StringLiteralOnly
    } else {
        PredicateSignal::NoSignal
    }
}

fn changed_lines_text<'a>(content: &'a str, ranges: &[ChangedLineRange]) -> Vec<&'a str> {
    let mut lines = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let line_no = (index + 1) as u32;
        if ranges.iter().any(|range| range.contains(line_no)) {
            lines.push(line);
        }
    }
    lines
}

/// Explain selection for one resolved authority and caller
/// authorization root. Uses only read-only Git and per-floor fact
/// loaders; never executes a gate, native tool, or consumer.
pub fn explain(
    root: &Path,
    authority: &AuthorityResolution,
    scope_requested: bool,
) -> SelectionExplanation {
    let (facts, base_oid) = gather(root, authority, scope_requested);
    let profile = profile::resolve(root, &facts);
    let metas = collect_metas(root, base_oid.as_deref(), authority, &facts);
    let inventory: Vec<SelectionRow> = metas.iter().map(|meta| classify(meta, &facts)).collect();
    let planned_axes = plan_axes(&facts);
    let mut undetermined: Vec<String> = inventory
        .iter()
        .filter(|row| row.state == SelectionState::Undetermined)
        .flat_map(|row| row.reasons.clone())
        .chain(profile.diagnostics.iter().cloned())
        .chain(
            facts
                .mixed_inventory_unavailable
                .then(|| facts::MIXED_INVENTORY_UNAVAILABLE.to_string()),
        )
        .collect();
    undetermined.sort();
    undetermined.dedup();
    SelectionExplanation {
        mode: authority.mode.to_string(),
        base_oid: authority.base_oid.clone(),
        head_oid: authority.head_oid.clone(),
        grounding: facts.grounding,
        changed_paths: facts.changed_paths.clone(),
        python_targets: facts.python_targets.clone(),
        protected_proposals: facts.protected_proposals.clone(),
        profile_proposals: facts.profile_proposals.clone(),
        grants_protected_gate: false,
        inventory,
        planned_axes,
        mixed_packages: facts.mixed_packages.clone(),
        undetermined,
        conflicts: authority
            .conflicts
            .iter()
            .map(|conflict| format!("{}: {}", conflict.locators.join(", "), conflict.reason))
            .collect(),
        rejected_proposals: authority
            .rejected_proposals
            .iter()
            .map(|rejected| format!("{}: {}", rejected.locator, rejected.reason))
            .collect(),
        limits: vec![PREVIEW_LIMIT.to_string()],
        profile,
    }
}
