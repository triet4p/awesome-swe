use super::*;

use swe_adapter::cpp_scope::CppCompletedScope;
use swe_adapter::cpp_test_collection::CppTestCollectionStatus;
use swe_adapter::cpp_toolchain::CppProbeStatus;
use swe_check::suppression::ChangedLineRange;
use swe_context::change_content::ChangeContentEntry;
use swe_model::Verdict;
use swe_policy::cpp_floor::parse_policy;

fn binding(rule_id: &str) -> BindingInfo {
    BindingInfo {
        rule_id: rule_id.to_string(),
        severity: "error".to_string(),
        version: "1".to_string(),
    }
}

const PROFILE: &str = "\
[cpp_floor]
project = \"native\"
recipe = \"native/CMakeLists.txt\"
pin_lock = \"tools/cpp-floor.lock\"
style_file = \"native/.clang-format\"
tidy_config = \"native/.clang-tidy\"
workflow = \".github/workflows/cpp-stage.yml\"
job = \"test\"
step = \"ctest\"

[[cpp_floor.unit]]
id = \"core\"
directories = [\"native/core\"]

[cpp_floor.stage]
id = \"unit\"
";

const WORKFLOW_MATCH: &str = "\
name: cpp
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: ctest
        run: ctest --test-dir build
";

const WORKFLOW_WRONG_STEP: &str = "\
name: cpp
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: other
        run: ctest --test-dir build
";

fn floor() -> CppFloor {
    parse_policy(PROFILE)
        .expect("valid profile parses")
        .expect("floor enabled")
}

#[test]
fn pin_failure_is_cfg002_and_distinguishes_missing_from_mismatch() {
    let pin = binding("CFG-002");
    for (status, expected) in [
        (CppProbeStatus::MissingTool, RunStatus::MissingTool),
        (CppProbeStatus::VersionMismatch, RunStatus::VersionMismatch),
        (CppProbeStatus::Failed, RunStatus::Failed),
    ] {
        let err = CppToolchainError {
            status,
            tool: Some("clang"),
            observed: Some("0.0.0".to_string()),
            reason: "probe detail".to_string(),
        };
        let (found, run, reason) = pin_failure_parts(&err, &pin, "tools/cpp-floor.lock");
        assert_eq!(found.rule_id, "CFG-002");
        assert_eq!(found.severity, "error");
        assert_eq!(found.path, "tools/cpp-floor.lock");
        assert_eq!(run.status, expected);
        assert!(run.required);
        assert_eq!(run.rules, ["CFG-002"]);
        assert!(reason.contains(status.as_str()), "{reason}");
    }
}

fn collection(
    status: CppTestCollectionStatus,
    tests: usize,
    reason: Option<&str>,
) -> CppTestCollection {
    let complete = status == CppTestCollectionStatus::Complete;
    CppTestCollection {
        status,
        version: Some("4.1.3".to_string()),
        native_exit: Some(0),
        stage_id: "unit".to_string(),
        job: "test".to_string(),
        step: "ctest".to_string(),
        requested: vec!["unit:core".to_string()],
        unit: "core".to_string(),
        config_signature: "cfg".to_string(),
        build_tree: "build".to_string(),
        build_config: None,
        test_regex: None,
        label_regex: None,
        invocation: vec!["ctest".to_string()],
        tests: (0..tests)
            .map(|index| swe_adapter::cpp_test_collection::CppCollectedTest {
                name: format!("t{index}"),
                command: vec!["true".to_string()],
                labels: Vec::new(),
                config: None,
            })
            .collect(),
        completed_scopes: if complete {
            vec![CppCompletedScope {
                unit: "core".to_string(),
                config_signature: "cfg".to_string(),
            }]
        } else {
            Vec::new()
        },
        reason: reason.map(str::to_string),
    }
}

fn scope_with(unit: &str, config: &str) -> CppScopeResolution {
    CppScopeResolution {
        status: CppScopeStatus::Completed,
        requested: vec![format!("unit:{unit}"), "config:cfg".to_string()],
        affected_units: vec![unit.to_string()],
        seed_units: vec![unit.to_string()],
        configs: vec![config.to_string()],
        affected_tus: vec![swe_adapter::cpp_scope::CppAffectedTu {
            source: "native/core/main.cpp".to_string(),
            unit: unit.to_string(),
            config_signature: config.to_string(),
        }],
        reason: None,
    }
}

fn pairs() -> Vec<(String, String)> {
    vec![("core".to_string(), "cfg".to_string())]
}

#[test]
fn collection_zero_is_a_finding_but_incomplete_is_not() {
    let stage = binding("TST-006");
    let scope = scope_with("core", "cfg");
    let declared = floor();

    let zero = collection(CppTestCollectionStatus::Complete, 0, None);
    let (findings, run, why, completed) = collection_parts(
        std::slice::from_ref(&zero),
        &pairs(),
        &scope,
        &declared,
        &stage,
    );
    assert!(completed);
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(why, None);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id, "TST-006");
    assert_eq!(findings[0].path, declared.workflow);
    assert!(
        findings[0].message.contains("collected zero tests"),
        "{}",
        findings[0].message
    );
    assert!(
        run.targets.contains(&"unit:core".to_string())
            && run.targets.iter().any(|token| token.starts_with("config:")),
        "covered targets credit the completed pair: {:?}",
        run.targets
    );

    let blocked = collection(
        CppTestCollectionStatus::Incomplete,
        0,
        Some("stale build tree"),
    );
    let (findings, run, why, completed) = collection_parts(
        std::slice::from_ref(&blocked),
        &pairs(),
        &scope,
        &declared,
        &stage,
    );
    assert!(!completed);
    assert_eq!(run.status, RunStatus::Failed);
    assert!(findings.is_empty(), "incomplete must never read as zero");
    assert!(why.expect("reason").contains("stale build tree"));

    let stocked = collection(CppTestCollectionStatus::Complete, 2, None);
    let (findings, run, _, completed) = collection_parts(
        std::slice::from_ref(&stocked),
        &pairs(),
        &scope,
        &declared,
        &stage,
    );
    assert!(completed);
    assert_eq!(run.status, RunStatus::Completed);
    assert!(findings.is_empty());
}

#[test]
fn mapping_violation_fires_only_once_collection_completed() {
    let stage = binding("TST-006");
    let declared = floor();

    let (findings, why) = mapping_parts(&declared, Some(WORKFLOW_WRONG_STEP), &stage, true);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id, "TST-006");
    assert_eq!(findings[0].path, declared.workflow);
    assert_eq!(why, None);

    let (findings, why) = mapping_parts(&declared, Some(WORKFLOW_WRONG_STEP), &stage, false);
    assert!(findings.is_empty());
    assert_eq!(why, None);

    let (findings, why) = mapping_parts(&declared, Some(WORKFLOW_MATCH), &stage, true);
    assert!(findings.is_empty());
    assert_eq!(why, None);

    let (findings, why) = mapping_parts(&declared, Some("jobs: [unclosed"), &stage, true);
    assert!(findings.is_empty());
    assert!(
        why.expect("incomplete reason")
            .contains("stage mapping incomplete"),
    );
}

#[test]
fn suppression_errors_keep_measured_findings() {
    let sup = binding("SUP-001");
    let bad_utf8 = "native/core/bad.cpp".to_string();
    let good = "native/core/good.cpp".to_string();
    let files = vec![
        (
            bad_utf8.clone(),
            vec![0xff, 0xfe, b'\n'],
            vec![ChangedLineRange::new(1, 1)],
        ),
        (
            good.clone(),
            b"int answer() {\n  return 42;  // NOLINT\n}\n".to_vec(),
            vec![ChangedLineRange::new(2, 1)],
        ),
        (
            "native/core/named.cpp".to_string(),
            b"int other() {\n  return 1;  // NOLINT(readability-identifier-naming)\n}\n".to_vec(),
            vec![ChangedLineRange::new(2, 1)],
        ),
    ];
    let (findings, run, why) = suppression_parts(&files, &sup);
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.required);
    let why = why.expect("incomplete reason");
    assert!(why.contains("cpp suppression check incomplete"), "{why}");
    assert!(why.contains(&bad_utf8), "{why}");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id, "SUP-001");
    assert_eq!(findings[0].path, good);
    assert_eq!((findings[0].line, findings[0].column), (2, 18));
}

#[test]
fn suppression_leg_skips_non_cpp_and_deleted_files() {
    let sup = binding("SUP-001");
    let mut deleted = ChangeContentEntry {
        status: swe_context::scope_diff::ScopeStatus::Deleted,
        score: None,
        old_path: None,
        path: "native/core/main.cpp".to_string(),
        head_mode: None,
        kind: change_content_kind_deleted(),
        content: Vec::new(),
        new_ranges: Vec::new(),
    };
    deleted.content = b"int x;  // NOLINT\n".to_vec();
    let entries = vec![
        deleted,
        ChangeContentEntry {
            status: swe_context::scope_diff::ScopeStatus::Added,
            score: None,
            old_path: None,
            path: "notes.txt".to_string(),
            head_mode: Some("100644".to_string()),
            kind: change_content_kind_regular(),
            content: b"// NOLINT\n".to_vec(),
            new_ranges: vec![swe_context::git::HeadLineRange { start: 1, count: 1 }],
        },
    ];
    let (findings, run, why) = suppression_leg(&entries, &sup);
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(why, None);
    assert!(findings.is_empty());
    assert!(run.targets.is_empty());
}

fn change_content_kind_regular() -> swe_context::change_content::ChangeContentKind {
    swe_context::change_content::ChangeContentKind::Regular
}

fn change_content_kind_deleted() -> swe_context::change_content::ChangeContentKind {
    swe_context::change_content::ChangeContentKind::Deleted
}

#[test]
fn incomplete_reason_wins_over_measured_finding_at_merge() {
    // The report derivation is the child's exit precedence:
    // a measured blocker stays recorded beside the reason
    // that makes the verdict incomplete (2 > 1 > 0).
    let mut report = Report::new(
        None,
        None,
        vec![finding(
            "SUP-001",
            "error",
            "native/core/main.cpp",
            2,
            15,
            "broad suppression".to_string(),
        )],
        vec![leg(
            SUPPRESSION_TOOL,
            RunStatus::Completed,
            vec!["SUP-001".into()],
        )],
        None,
    );
    assert_eq!(report.verdict(), Verdict::Blocked);
    let (run, reason) = failed_leg(
        PIN_TOOL,
        vec!["CFG-002".to_string()],
        Vec::new(),
        "pin incomplete".to_string(),
    );
    report = report.merge_parts(Vec::new(), vec![run], std::slice::from_ref(&reason));
    assert_eq!(report.verdict(), Verdict::Incomplete);
    let kept = report
        .findings()
        .iter()
        .find(|item| item.rule_id == "SUP-001")
        .expect("measured finding kept");
    assert_eq!(kept.path, "native/core/main.cpp");
}
