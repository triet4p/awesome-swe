//! Discriminating tests for scope applicability, non-Python code changes, and declared floor gaps.

use super::*;
use crate::coverage;
use swe_registry::VERIFIER_STAGE_MAPPING;

#[test]
fn non_python_code_changes_are_not_docs_only_and_gate_declared_floors() {
    assert!(!applicability::docs_only_change(&[
        "tools/worker/src/lib.rs".to_string()
    ]));
    assert!(!applicability::docs_only_change(&[
        "services/main.java".to_string()
    ]));
    assert!(!applicability::docs_only_change(&[
        "src/main.cpp".to_string()
    ]));
    assert!(applicability::docs_only_change(&[
        "README.md".to_string(),
        "docs/guide.txt".to_string()
    ]));

    for (path, language, ext, detail) in [
        (
            "tools/worker/src/lib.rs",
            "rust",
            ".rs",
            "cannot load the Rust toolchain pin at base",
        ),
        (
            "services/main.java",
            "java",
            ".java",
            "java floor declared but not bound at base",
        ),
        (
            "src/main.cpp",
            "cpp",
            ".cpp",
            "cpp floor declared but not bound at base",
        ),
    ] {
        let mut facts = SelectionFacts {
            grounding: FactGrounding::RealEmpty,
            changed_paths: vec![path.to_string()],
            catalog_effective: true,
            pin_effective: true,
            expected_ruff_version: Some("0.11.13".to_string()),
            ..SelectionFacts::default()
        };
        assert!(!facts.docs_only(), "{path}");
        facts.declared_languages.insert(language.to_string());
        facts.floors.insert(
            language.to_string(),
            FloorFacts {
                declared: true,
                floor_bound: false,
                floor_detail: Some(detail.to_string()),
                stage_mapping: None,
            },
        );
        let mut candidate = meta("LANG-001", "check:selected-leg");
        candidate.language = language.to_string();
        candidate.trigger = vec!["git".to_string()];
        candidate.applies_include = vec![format!("**/*{ext}")];
        let classified = classify(&candidate, &facts);
        assert_eq!(classified.state, SelectionState::Gap, "{language}");
        assert!(
            classified.reasons.iter().any(|r| r.contains(detail)),
            "{language}: {:?}",
            classified.reasons
        );
        let axes = super::facts::plan_axes(&facts);
        assert!(
            axes.iter().any(|axis| axis.language == language
                && axis.gaps.iter().any(|gap| gap.contains(detail))),
            "{language}: {axes:?}"
        );
        let python = classify(&meta("SUP-001", VERIFIER_SUPPRESSION), &facts);
        assert_eq!(
            python.state,
            SelectionState::SkippedNotApplicable,
            "{language}"
        );
    }
}

#[test]
fn scope_request_controls_scope_predicate_selection() {
    let mut scope = meta("SCP-001", VERIFIER_SCOPE);
    scope.language = "all".to_string();
    scope.trigger = vec!["git".to_string()];
    scope.applies_include = vec!["**".to_string()];
    let without_request = classify(&scope, &python_facts(&["sample.py"]));
    assert_eq!(without_request.state, SelectionState::SkippedNotApplicable);
    assert!(
        without_request
            .reasons
            .iter()
            .any(|r| r.contains("no explicit scope request"))
    );

    let mut with_request = python_facts(&["sample.py"]);
    with_request.applicability = BindingsApplicability::new(true, true);
    with_request.scope_requested = true;
    let selected = classify(&scope, &with_request);
    assert_eq!(selected.state, SelectionState::Selected);
    assert!(selected.blocking);

    let fixture = Fixture::new();
    let base = fixture.locked_base();
    fixture.write("allowed/sample.py", "VALUE = 2\n");
    let head = fixture.commit("H scoped python");
    let scope_ref = "a".repeat(40);
    let authority = resolve(AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::BaseHead {
            base: &base,
            head: Some(&head),
            sources: Vec::new(),
        },
        ruff_applicable: true,
        scope_ref: Some(&scope_ref),
    });
    let explanation = explain(&fixture.root, &authority, true);
    assert!(
        row(&explanation, "SCP-001").state != SelectionState::SkippedNotApplicable,
        "{:?}",
        row(&explanation, "SCP-001").reasons
    );
    assert_eq!(
        explanation.python_targets,
        vec!["allowed/sample.py".to_string()]
    );
}

#[test]
fn declared_floor_gaps_and_stage_mapping_are_visible() {
    let mut facts = SelectionFacts {
        grounding: FactGrounding::RealEmpty,
        changed_paths: vec!["sample.py".to_string()],
        python_targets: vec!["sample.py".to_string()],
        applicability: BindingsApplicability::new(true, false),
        catalog_effective: true,
        pin_effective: true,
        expected_ruff_version: Some("0.11.13".to_string()),
        ..SelectionFacts::default()
    };
    facts.declared_languages.insert("python".to_string());
    facts.floors.insert(
        "python".to_string(),
        FloorFacts {
            declared: true,
            floor_bound: false,
            floor_detail: Some("cannot load the Python floor declaration at base".to_string()),
            stage_mapping: None,
        },
    );
    facts.declared_languages.insert("rust".to_string());
    facts.floors.insert(
        "rust".to_string(),
        FloorFacts {
            declared: true,
            floor_bound: true,
            floor_detail: None,
            stage_mapping: Some("violation: step run mismatch".to_string()),
        },
    );
    let sup = classify(&meta("SUP-001", VERIFIER_SUPPRESSION), &facts);
    assert_eq!(sup.state, SelectionState::Gap);
    assert!(
        sup.reasons
            .iter()
            .any(|r| r.contains("cannot load the Python floor"))
    );
    let axes = super::facts::plan_axes(&facts);
    assert!(axes.iter().any(|axis| {
        axis.language == "python"
            && axis
                .gaps
                .iter()
                .any(|gap| gap.contains("cannot load the Python floor"))
    }));
    assert!(axes.iter().any(|axis| {
        axis.language == "rust"
            && axis.rule_id == "TST-006"
            && axis
                .gaps
                .iter()
                .any(|gap| gap.contains("stage mapping violation"))
    }));
    assert!(
        axes.iter()
            .filter(|axis| axis.language == "rust" && axis.rule_id != "TST-006")
            .all(|axis| !axis.gaps.iter().any(|gap| gap.contains("stage mapping")))
    );
}

fn applicable_axes_facts(languages: &[&str]) -> SelectionFacts {
    let mut facts = SelectionFacts {
        grounding: FactGrounding::RealEmpty,
        changed_paths: vec![
            "sample.py".to_string(),
            "tools/worker/src/lib.rs".to_string(),
        ],
        python_targets: vec!["sample.py".to_string()],
        applicability: BindingsApplicability::new(true, false),
        catalog_effective: true,
        pin_effective: true,
        expected_ruff_version: Some("0.11.13".to_string()),
        ..SelectionFacts::default()
    };
    for language in languages {
        facts.declared_languages.insert((*language).to_string());
        facts.floors.insert(
            (*language).to_string(),
            FloorFacts {
                declared: true,
                floor_bound: true,
                floor_detail: None,
                stage_mapping: Some("matched".to_string()),
            },
        );
    }
    for axis in coverage::axis_specs() {
        facts.axis_bindings.insert(
            format!("{}:{}", axis.language.as_str(), axis.id),
            AxisBinding {
                valid: true,
                detail: None,
            },
        );
    }
    facts
}

#[test]
fn stage_mapping_failure_gaps_only_the_stage_axis_and_rule() {
    let mut facts = applicable_axes_facts(&["python", "rust"]);
    facts
        .floors
        .get_mut("python")
        .expect("python floor")
        .stage_mapping = Some("violation: runs pytest -q, expected python -m pytest".to_string());

    let axes = super::facts::plan_axes(&facts);
    assert_eq!(
        axes.iter()
            .filter(|a| a.gaps.iter().any(|g| g.contains("stage mapping")))
            .count(),
        1
    );
    let stage = axes
        .iter()
        .find(|a| a.language == "python" && a.rule_id == "TST-006")
        .expect("stage axis");
    assert_eq!(stage.state, SelectionState::Gap);
    assert!(
        stage
            .gaps
            .iter()
            .any(|g| g.contains("stage mapping violation"))
    );
    for axis in &axes {
        if axis.language == "python" && axis.rule_id == "TST-006" {
            continue;
        }
        assert_eq!(axis.state, SelectionState::Selected, "{:?}", axis);
        assert!(
            !axis.gaps.iter().any(|g| g.contains("stage mapping")),
            "{:?}",
            axis
        );
    }

    let sup = classify(&meta("SUP-001", VERIFIER_SUPPRESSION), &facts);
    assert_eq!(sup.state, SelectionState::Selected, "{:?}", sup.reasons);
    assert!(!sup.reasons.iter().any(|r| r.contains("stage mapping")));
    let mut stage_rule = meta("TST-006", VERIFIER_STAGE_MAPPING);
    stage_rule.language = "python".to_string();
    let stage_classified = classify(&stage_rule, &facts);
    assert_eq!(stage_classified.state, SelectionState::Gap);
    assert!(
        stage_classified
            .reasons
            .iter()
            .any(|r| r.contains("stage mapping violation"))
    );
}

#[test]
fn sup001_outcome_is_unchanged_by_stage_mapping_failure() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    fixture.write("sample.py", "import os  # noqa\nVALUE = 2\n");
    let head = fixture.commit("H python with valid mapping");
    let baseline = fixture.explain(&base, Some(&head));
    assert_eq!(row(&baseline, "SUP-001").state, SelectionState::Selected);
    assert_eq!(row(&baseline, "TST-006").state, SelectionState::Selected);

    // Keep the Python floor bound while breaking only the workflow
    // step mapping: SUP-001 must not inherit the stage-mapping gap.
    fixture.write(
        ".github/workflows/fixture-stage.yml",
        "name: fixture-stage\non: push\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - id: pytest\n        run: pytest -q\n",
    );
    let unmapped_base = fixture.commit("B stage mapping violation");
    fixture.write("sample.py", "import sys  # noqa\nVALUE = 3\n");
    let unmapped_head = fixture.commit("H python with mapping violation");
    let unmapped = fixture.explain(&unmapped_base, Some(&unmapped_head));

    let stage = row(&unmapped, "TST-006");
    assert_eq!(stage.state, SelectionState::Gap, "{:?}", stage.reasons);
    assert!(stage.reasons.iter().any(|r| r.contains("stage mapping")));

    let before = row(&baseline, "SUP-001");
    let after = row(&unmapped, "SUP-001");
    assert_eq!(after.state, before.state);
    assert_eq!(after.reasons, before.reasons);

    assert_eq!(
        axis(&unmapped, "python", "SUP-001").state,
        axis(&baseline, "python", "SUP-001").state
    );
    assert!(
        !axis(&unmapped, "python", "SUP-001")
            .gaps
            .iter()
            .any(|g| g.contains("stage mapping"))
    );
    assert!(
        axis(&unmapped, "python", "TST-006")
            .gaps
            .iter()
            .any(|g| g.contains("stage mapping"))
    );
}

fn axis<'a>(
    explanation: &'a SelectionExplanation,
    language: &str,
    rule_id: &str,
) -> &'a PlannedAxis {
    explanation
        .planned_axes
        .iter()
        .find(|axis| axis.language == language && axis.rule_id == rule_id)
        .unwrap_or_else(|| panic!("missing planned axis {language}:{rule_id}"))
}

#[test]
fn rust_suppression_axis_selects_or_gaps_without_same_language_catalog_row() {
    let mut facts = applicable_axes_facts(&["rust"]);
    facts.python_targets.clear();
    facts.changed_paths = vec!["tools/worker/src/lib.rs".to_string()];
    // No Rust SUP-001 catalog row is supplied: the canonical SUP-001
    // record is Python-bound, yet the Rust suppression axis has its
    // own binding and must never be silently skipped.
    let axes = super::facts::plan_axes(&facts);
    let rust_sup = axes
        .iter()
        .find(|a| a.language == "rust" && a.rule_id == "SUP-001")
        .expect("rust SUP-001 axis");
    assert_eq!(rust_sup.state, SelectionState::Selected, "{:?}", rust_sup);
    assert!(rust_sup.gaps.is_empty());
    assert_eq!(
        rust_sup.requested,
        vec!["tools/worker/src/lib.rs".to_string()]
    );

    facts.axis_bindings.insert(
        "rust:SUP-001".to_string(),
        AxisBinding {
            valid: false,
            detail: Some(
                "rules/SUP-001.toml: rust suppression binding missing at base".to_string(),
            ),
        },
    );
    let axes = super::facts::plan_axes(&facts);
    let rust_sup = axes
        .iter()
        .find(|a| a.language == "rust" && a.rule_id == "SUP-001")
        .expect("rust SUP-001 axis");
    assert_eq!(rust_sup.state, SelectionState::Gap, "{:?}", rust_sup);
    assert!(
        rust_sup
            .gaps
            .iter()
            .any(|g| g.contains("rust suppression binding missing"))
    );
}
