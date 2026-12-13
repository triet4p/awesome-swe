use super::*;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::mapping::mapping_parts;
use swe_adapter::java_native::JavaNativeRunStatus;
use swe_adapter::java_test::JavaTestRun;
use swe_adapter::java_toolchain::{JavaProbeStatus, JavaToolchainError};
use swe_check::import_cycles::ImportCycleFinding;
use swe_model::Verdict;
use swe_policy::java_floor::{JavaFloor, MappingOutcome, MappingVerdict};

fn binding(rule_id: &str) -> BindingInfo {
    BindingInfo {
        rule_id: rule_id.to_string(),
        severity: "error".to_string(),
        version: "1".to_string(),
    }
}

const VALID_POLICY: &str = "\
[java_floor]
project = \"services\"
profiles = [\"integration\"]
pin_lock = \"tools/java-floor.lock\"
workflow = \".github/workflows/java-stage.yml\"
job = \"test\"
step = \"surefire\"

[java_floor.graph]
source_roots = [\"services/api/src/main/java\", \"services/core/src/main/java\"]

[[java_floor.graph.slice]]
name = \"api\"
packages = [\"com.example.api\"]

[[java_floor.graph.slice]]
name = \"core\"
packages = [\"com.example.core\"]

[java_floor.stage]
id = \"unit\"
";

const WORKFLOW_MATCH: &str = "\
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: surefire
        run: mvn -pl api surefire:test
";

fn floor() -> JavaFloor {
    parse_policy(VALID_POLICY)
        .expect("valid policy parses")
        .expect("floor enabled")
}

fn test_run(
    module: &str,
    status: JavaNativeRunStatus,
    total: Option<usize>,
    failures: usize,
    errors: usize,
    skipped: usize,
) -> JavaTestRun {
    JavaTestRun {
        status,
        version: Some("3.5.6".to_string()),
        native_exit: Some(0),
        stage_id: "unit".to_string(),
        job: "test".to_string(),
        step: "surefire".to_string(),
        requested: vec![format!("module:{module}")],
        module: module.to_string(),
        selection: None,
        profiles: vec!["integration".to_string()],
        invocation: vec!["mvn".to_string()],
        classes: Vec::new(),
        total_tests: total,
        failures: Some(failures),
        errors: Some(errors),
        skipped: Some(skipped),
        reason: (status != JavaNativeRunStatus::Completed).then(|| "not completed".to_string()),
    }
}

#[test]
fn pin_failure_is_cfg002_and_distinguishes_missing_from_mismatch() {
    let pin = binding("CFG-002");
    for (status, expected) in [
        (JavaProbeStatus::MissingTool, RunStatus::MissingTool),
        (JavaProbeStatus::VersionMismatch, RunStatus::VersionMismatch),
        (JavaProbeStatus::MissingComponent, RunStatus::Failed),
    ] {
        let err = JavaToolchainError {
            status,
            tool: Some("jdk"),
            observed: Some("25.0.1".to_string()),
            reason: "probe detail".to_string(),
        };
        let (found, run, reason) = pin_failure_parts(&err, &pin, "tools/java-floor.lock");
        assert_eq!(found.rule_id, "CFG-002");
        assert_eq!(found.severity, "error");
        assert_eq!(found.path, "tools/java-floor.lock");
        assert_eq!(run.status, expected);
        assert!(run.required);
        assert_eq!(run.rules, ["CFG-002"]);
        assert!(reason.contains(status.as_str()), "{reason}");
    }
}

#[test]
fn collection_module_outcome_distinguishes_zero_skipped_failed_and_failing() {
    let stage = binding("TST-006");
    let floor = floor();

    let zero = test_run(
        "services/api",
        JavaNativeRunStatus::Completed,
        Some(0),
        0,
        0,
        0,
    );
    let (found, completed) = module_outcome(&zero, &floor, &stage);
    assert!(completed);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule_id, "TST-006");
    assert!(found[0].message.contains("zero tests"), "{found:?}");

    let skipped_only = test_run(
        "services/api",
        JavaNativeRunStatus::Completed,
        Some(4),
        0,
        0,
        4,
    );
    let (found, completed) = module_outcome(&skipped_only, &floor, &stage);
    assert!(completed);
    assert_eq!(found.len(), 1);
    assert!(found[0].message.contains("zero executed"), "{found:?}");

    let clean = test_run(
        "services/api",
        JavaNativeRunStatus::Completed,
        Some(3),
        0,
        0,
        1,
    );
    let (found, completed) = module_outcome(&clean, &floor, &stage);
    assert!(completed);
    assert!(found.is_empty(), "{found:?}");

    let failing = test_run(
        "services/api",
        JavaNativeRunStatus::Completed,
        Some(3),
        1,
        0,
        0,
    );
    let (found, completed) = module_outcome(&failing, &floor, &stage);
    assert!(completed);
    assert_eq!(found.len(), 1);
    assert!(found[0].message.contains("failing tests"), "{found:?}");

    let failed = test_run("services/api", JavaNativeRunStatus::Failed, None, 0, 0, 0);
    let (found, completed) = module_outcome(&failed, &floor, &stage);
    assert!(!completed);
    assert!(found.is_empty(), "a failed run is never a measured zero");
}

#[test]
fn collection_parts_credit_only_completed_units_and_keep_zero_finding() {
    let stage = binding("TST-006");
    let floor = floor();
    let resolution = JavaScopeResolution {
        status: swe_adapter::java_scope::JavaScopeStatus::Completed,
        project: "services".to_string(),
        profiles: vec!["integration".to_string()],
        requested: vec![
            "module:services/api".to_string(),
            "module:services/core".to_string(),
            "profile:integration".to_string(),
        ],
        affected_modules: vec!["services/api".to_string(), "services/core".to_string()],
        seed_modules: vec!["services/api".to_string()],
        reason: None,
    };
    let runs = vec![
        test_run(
            "services/api",
            JavaNativeRunStatus::Completed,
            Some(0),
            0,
            0,
            0,
        ),
        test_run("services/core", JavaNativeRunStatus::Failed, None, 0, 0, 0),
    ];
    let (found, run, reason, completed) = collection_parts(&runs, &resolution, &floor, &stage);
    assert!(!completed);
    assert_eq!(
        found.len(),
        1,
        "the measured zero survives beside the failure"
    );
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.targets, ["module:services/api"]);
    assert!(reason.expect("incomplete reason").contains("services/core"));
}

#[test]
fn suppression_parts_block_broad_form_and_keep_findings_beside_errors() {
    let binding = binding("SUP-001");
    let changed = vec![ChangedLineRange::new(1, 1)];
    let files = vec![
        (
            "A.java".to_string(),
            b"@SuppressWarnings(\"all\")\nclass A {}\n".to_vec(),
            changed.clone(),
        ),
        (
            "B.java".to_string(),
            b"@SuppressWarnings(\"unchecked\")\nclass B {}\n".to_vec(),
            changed.clone(),
        ),
        (
            "C.java".to_string(),
            b"@SuppressWarnings(\n".to_vec(),
            changed,
        ),
    ];
    let (found, run, reason) = suppression_parts(&files, &binding);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rule_id, "SUP-001");
    assert_eq!(found[0].path, "A.java");
    assert_eq!(
        run.status,
        RunStatus::Failed,
        "one bad file incompletes the leg"
    );
    assert!(reason.expect("reason").contains("C.java"));
}

#[test]
fn cycle_parts_map_complete_findings_and_incomplete_without_claims() {
    let binding = binding("DEP-001");
    let covered = vec!["services/api/src/main/java/com/example/api/A.java".to_string()];

    let complete = JavaGraphEvaluation {
        status: JavaGraphStatus::Complete,
        findings: vec![ImportCycleFinding {
            rule_id: "DEP-001".to_string(),
            severity: "error".to_string(),
            path: covered[0].clone(),
            line: 3,
            column: 1,
            end_line: 3,
            end_column: 8,
            from: "api".to_string(),
            to: "core".to_string(),
            cycle: vec!["api".to_string(), "core".to_string(), "api".to_string()],
            message: "new import creates a cycle: api -> core -> api".to_string(),
        }],
        reason: None,
    };
    let (found, run, reason) = cycle_parts(&complete, &binding, &covered);
    assert!(reason.is_none());
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.targets, covered);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].line, 3);
    assert!(found[0].message.contains("api -> core -> api"));

    let incomplete = JavaGraphEvaluation {
        status: JavaGraphStatus::Incomplete,
        findings: Vec::new(),
        reason: Some("base graph incomplete: no package".to_string()),
    };
    let (found, run, reason) = cycle_parts(&incomplete, &binding, &covered);
    assert!(found.is_empty());
    assert_eq!(run.status, RunStatus::Failed);
    assert!(reason.expect("reason").contains("incomplete"));
}

#[test]
fn mapping_violation_is_a_finding_only_once_collection_completed() {
    let stage = binding("TST-006");
    let floor = floor();
    let violation = MappingOutcome {
        verdict: MappingVerdict::Violation,
        issue: None,
        detail: Some("declared job \"test\" absent".to_string()),
    };
    let (found, reason) = mapping_parts(&violation, &floor, &stage, true);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule_id, "TST-006");
    assert_eq!(found[0].path, floor.workflow);
    assert!(reason.is_none());

    let (found, reason) = mapping_parts(&violation, &floor, &stage, false);
    assert!(found.is_empty());
    assert!(reason.is_none());

    let incomplete = MappingOutcome {
        verdict: MappingVerdict::Incomplete,
        issue: None,
        detail: Some("invalid workflow YAML".to_string()),
    };
    let (found, reason) = mapping_parts(&incomplete, &floor, &stage, true);
    assert!(found.is_empty());
    assert!(reason.expect("reason").contains("stage mapping incomplete"));
}

#[test]
fn merge_keeps_two_over_one_over_zero_with_independent_evidence() {
    let pin = binding("CFG-002");
    let err = JavaToolchainError {
        status: JavaProbeStatus::VersionMismatch,
        tool: Some("maven"),
        observed: Some("3.9.8".to_string()),
        reason: "probed version differs".to_string(),
    };
    let (pin_finding, pin_run, pin_reason) = pin_failure_parts(&err, &pin, "tools/java-floor.lock");

    let cycle_binding = binding("DEP-001");
    let evaluation = JavaGraphEvaluation {
        status: JavaGraphStatus::Complete,
        findings: vec![ImportCycleFinding {
            rule_id: "DEP-001".to_string(),
            severity: "error".to_string(),
            path: "A.java".to_string(),
            line: 1,
            column: 1,
            end_line: 1,
            end_column: 5,
            from: "api".to_string(),
            to: "core".to_string(),
            cycle: vec!["api".to_string(), "core".to_string(), "api".to_string()],
            message: "new import creates a cycle".to_string(),
        }],
        reason: None,
    };
    let (cycle_findings, cycle_run, _) =
        cycle_parts(&evaluation, &cycle_binding, &["A.java".to_string()]);

    let base = Report::new(None, None, Vec::new(), Vec::new(), None);
    let merged = base.merge_parts(
        vec![pin_finding, cycle_findings[0].clone()],
        vec![pin_run, cycle_run.clone()],
        &[pin_reason],
    );
    assert_eq!(merged.verdict(), Verdict::Incomplete);
    assert_eq!(merged.findings().len(), 2, "both measured findings survive");

    let blocked = Report::new(None, None, Vec::new(), Vec::new(), None).merge_parts(
        cycle_findings,
        vec![cycle_run],
        &[],
    );
    assert_eq!(blocked.verdict(), Verdict::Blocked);

    let clean_run = Run {
        tool: PIN_TOOL.to_string(),
        required: true,
        status: RunStatus::Completed,
        ..Default::default()
    };
    let clean = Report::new(None, None, Vec::new(), Vec::new(), None).merge_parts(
        Vec::new(),
        vec![clean_run],
        &[],
    );
    assert_eq!(clean.verdict(), Verdict::Pass);
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestRepo {
    root: PathBuf,
}

impl TestRepo {
    fn new() -> Self {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-java-floor-gate-{}-{counter}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create test repo");
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("run git");
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "test@example.invalid"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "commit.gpgsign", "false"]);
        Self { root }
    }

    fn commit(&self, files: &[(&str, &str)]) -> String {
        for (path, content) in files {
            let dest = self.root.join(path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&dest, content).expect("write file");
        }
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&self.root)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("run git");
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["add", "-A"]);
        run(&["commit", "-q", "--allow-empty", "-m", "test"]);
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("rev-parse");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn gate_repo(files: &[(&str, &str)]) -> (TestRepo, String, String) {
    let repo = TestRepo::new();
    let oid = repo.commit(files);
    (repo, oid.clone(), oid)
}

#[test]
fn gate_is_disabled_without_base_opt_in_and_head_cannot_enable_it() {
    let repo = TestRepo::new();
    let base = repo.commit(&[("src/Main.java", "class Main {}\n")]);
    assert!(
        matches!(load_gate(&repo.root, &base), FloorGate::Disabled),
        "no base opt-in stays disabled"
    );
    let head = repo.commit(&[
        (".swe/policy.toml", VALID_POLICY),
        (
            "tools/java-floor.lock",
            include_str!("../../../../tools/java-floor.lock"),
        ),
        (".github/workflows/java-stage.yml", WORKFLOW_MATCH),
        (
            "rules/DEP-001.toml",
            include_str!("../../../../rules/DEP-001.toml"),
        ),
        (
            "rules/TST-006.toml",
            include_str!("../../../../rules/TST-006.toml"),
        ),
        (
            "rules/SUP-001.toml",
            include_str!("../../../../rules/SUP-001.toml"),
        ),
        (
            "rules/CFG-002.toml",
            include_str!("../../../../rules/CFG-002.toml"),
        ),
    ]);
    assert!(
        matches!(load_gate(&repo.root, &base), FloorGate::Disabled),
        "the head copy never reaches the binding"
    );
    assert!(
        matches!(load_gate(&repo.root, &head), FloorGate::Bound(_)),
        "the same declaration binds when it is the base"
    );
}

#[test]
fn gate_fails_incomplete_for_invalid_declaration_or_missing_pin() {
    let (repo, oid, _) = gate_repo(&[
        (".swe/policy.toml", "[java_floor]\nproject = \"services\"\n"),
        (
            "tools/java-floor.lock",
            include_str!("../../../../tools/java-floor.lock"),
        ),
    ]);
    match load_gate(&repo.root, &oid) {
        FloorGate::Failed(reason) => {
            assert!(reason.contains("Java floor declaration"), "{reason}")
        }
        other => panic!("present-but-invalid declaration is incomplete, got {other:?}"),
    }

    let (repo, oid, _) = gate_repo(&[(".swe/policy.toml", VALID_POLICY)]);
    match load_gate(&repo.root, &oid) {
        FloorGate::Failed(reason) => {
            assert!(reason.contains("Java toolchain pin"), "{reason}")
        }
        other => panic!("missing pin at base must fail the gate, got {other:?}"),
    }
}

#[test]
fn gate_binds_valid_base_declaration_with_catalog_records() {
    let (repo, oid, _) = gate_repo(&[
        (".swe/policy.toml", VALID_POLICY),
        (
            "tools/java-floor.lock",
            include_str!("../../../../tools/java-floor.lock"),
        ),
        (".github/workflows/java-stage.yml", WORKFLOW_MATCH),
        (
            "rules/DEP-001.toml",
            include_str!("../../../../rules/DEP-001.toml"),
        ),
        (
            "rules/TST-006.toml",
            include_str!("../../../../rules/TST-006.toml"),
        ),
        (
            "rules/SUP-001.toml",
            include_str!("../../../../rules/SUP-001.toml"),
        ),
        (
            "rules/CFG-002.toml",
            include_str!("../../../../rules/CFG-002.toml"),
        ),
    ]);
    match load_gate(&repo.root, &oid) {
        FloorGate::Bound(prepared) => {
            assert_eq!(prepared.bindings.cycle.rule_id, "DEP-001");
            assert_eq!(prepared.bindings.stage.rule_id, "TST-006");
            assert_eq!(prepared.bindings.suppression.rule_id, "SUP-001");
            assert_eq!(prepared.bindings.pin.rule_id, "CFG-002");
            assert_eq!(prepared.workflow.as_deref(), Some(WORKFLOW_MATCH));
        }
        other => panic!("expected a bound gate, got {other:?}"),
    }
}
