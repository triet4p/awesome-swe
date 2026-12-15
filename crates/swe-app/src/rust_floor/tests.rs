use super::mapping::{MappingOutcome, evaluate_mapping, mapping_parts};
use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_adapter::cargo_test::CargoTestTarget;
use swe_adapter::rust_metadata::RustMetadataRunStatus;
use swe_context::git;
use swe_model::Verdict;

fn binding(rule_id: &str) -> BindingInfo {
    BindingInfo {
        rule_id: rule_id.to_string(),
        severity: ERROR.to_string(),
        version: "1".to_string(),
    }
}

fn floor() -> RustFloor {
    RustFloor {
        graph_roots: vec!["crates/example/src".to_string()],
        workflow: ".github/workflows/stage.yml".to_string(),
        job: "test".to_string(),
        step: "cargo-test".to_string(),
        features: vec!["serde".to_string()],
        target: None,
        stage: swe_policy::rust_floor::RustFloorStage {
            id: "unit".to_string(),
        },
    }
}

fn finding_fixture(rule_id: &str, path: &str, line: u32, message: &str) -> Finding {
    Finding {
        rule_id: rule_id.to_string(),
        severity: ERROR.to_string(),
        path: path.to_string(),
        line,
        column: 1,
        message: message.to_string(),
    }
}

fn completed_run() -> Run {
    Run {
        tool: "ruff".to_string(),
        required: true,
        status: RunStatus::Completed,
        rules: vec!["F401".to_string()],
        targets: vec!["sample.py".to_string()],
        ..Default::default()
    }
}

fn report(findings: Vec<Finding>, run: Run) -> Report {
    Report::new(
        Some("1111111111111111111111111111111111111111".to_string()),
        Some("2222222222222222222222222222222222222222".to_string()),
        findings,
        vec![run],
        None,
    )
}

#[test]
fn metadata_failure_maps_to_failed_keeping_adapter_status() {
    let run = RustMetadataRun {
        status: RustMetadataRunStatus::NonzeroExit,
        version: Some("1.100.0".to_string()),
        native_exit: Some(101),
        requested: vec!["feature:serde".to_string(), "target:any".to_string()],
        covered: vec!["Cargo.toml".to_string()],
        workspace: None,
        reason: Some("cargo metadata exited 101".to_string()),
    };
    let (mapped, why) = metadata_parts(&run);
    assert_eq!(mapped.status, RunStatus::Failed);
    assert!(mapped.required);
    assert!(mapped.targets.is_empty(), "failed run covers nothing");
    assert_eq!(mapped.requested, run.requested);
    let why = why.expect("failure carries a reason");
    assert!(
        why.starts_with("nonzero_exit:") && why.contains("cargo metadata exited 101"),
        "adapter status kept in reason: {why}"
    );
    assert_eq!(mapped.reason.as_deref(), Some(why.as_str()));
}

#[test]
fn toolchain_failure_is_a_cfg002_finding_with_incomplete_run() {
    let err = RustToolchainError {
        status: RustNativeRunStatus::VersionMismatch,
        observed: Some("1.99.0".to_string()),
        reason: "cargo version differs from the pin".to_string(),
    };
    let (found, run, why) = pin_failure_parts(&err, &binding("CFG-002"));
    assert_eq!(found.rule_id, "CFG-002");
    assert_eq!(found.path, "rust-toolchain.toml");
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.rules, vec!["CFG-002".to_string()]);
    assert_eq!(run.version.as_deref(), Some("1.99.0"));
    assert!(why.contains("version_mismatch"), "status kept: {why}");
}

#[test]
fn collection_distinguishes_measured_zero_from_failure() {
    let stage = binding("TST-006");
    let zero = CargoTestRun {
        status: RustNativeRunStatus::Completed,
        version: Some("1.100.0".to_string()),
        native_exit: Some(0),
        stage_id: "unit".to_string(),
        job: "test".to_string(),
        step: "cargo-test".to_string(),
        requested: vec!["stage:unit".to_string()],
        required_targets: Vec::new(),
        targets: vec![CargoTestTarget {
            source: "src/lib.rs".to_string(),
            tests: Vec::new(),
            benchmarks: Vec::new(),
        }],
        total_tests: Some(0),
        reason: None,
    };
    let (found, mapped, why) = collection_parts(&zero, &floor(), &stage);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule_id, "TST-006");
    assert_eq!(mapped.status, RunStatus::Completed);
    assert!(why.is_none());

    let mut failed = zero;
    failed.status = RustNativeRunStatus::Failed;
    failed.total_tests = None;
    failed.targets = Vec::new();
    failed.reason = Some("collection payload unreadable".to_string());
    let (found, mapped, why) = collection_parts(&failed, &floor(), &stage);
    assert!(found.is_empty(), "a failure must never read as zero");
    assert_eq!(mapped.status, RunStatus::Failed);
    assert!(mapped.targets.is_empty());
    let why = why.expect("failure reason");
    assert!(
        why.starts_with("failed:") && why.contains("unreadable"),
        "{why}"
    );
}

fn edge(from: &str, to: &str, path: &str, line: u32, column: u32) -> RustModuleEdge {
    RustModuleEdge {
        from: from.to_string(),
        to: to.to_string(),
        path: path.to_string(),
        line,
        column,
        end_line: line,
        end_column: column + 4,
    }
}

#[test]
fn new_cycle_edge_maps_to_dep001_keeping_its_span() {
    let base = vec![edge("a", "b", "src/a.rs", 1, 1)];
    let head = vec![
        edge("a", "b", "src/a.rs", 1, 1),
        edge("b", "a", "src/b.rs", 3, 5),
    ];
    let found = cycle_findings(&base, &head, &binding("DEP-001")).expect("cycle check runs");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule_id, "DEP-001");
    assert_eq!(found[0].path, "src/b.rs");
    assert_eq!((found[0].line, found[0].column), (3, 5));
    assert!(
        found[0].message.contains("b -> a -> b"),
        "{}",
        found[0].message
    );

    // The same cycle already present at the base stays clean.
    let found = cycle_findings(&head, &head, &binding("DEP-001")).expect("cycle check runs");
    assert!(found.is_empty());
}

#[test]
fn suppression_leg_blocks_broad_form_and_keeps_findings_beside_a_bad_file() {
    let files: Vec<(String, Vec<u8>, Vec<ChangedLineRange>)> = vec![
        (
            "src/lib.rs".to_string(),
            b"#[allow(warnings)]\nfn f() {}\n".to_vec(),
            vec![ChangedLineRange::new(1, 1)],
        ),
        (
            "src/ok.rs".to_string(),
            b"#[allow(dead_code)]\nfn g() {}\n".to_vec(),
            vec![ChangedLineRange::new(1, 1)],
        ),
        (
            "src/bad.rs".to_string(),
            vec![0xff, 0xfe],
            vec![ChangedLineRange::new(1, 1)],
        ),
    ];
    let (found, run, why) = suppression_parts(&files, &binding("SUP-001"));
    assert_eq!(run.status, RunStatus::Failed);
    assert!(why.expect("incomplete reason").contains("src/bad.rs"));
    assert_eq!(found.len(), 1, "measured finding survives the bad file");
    assert_eq!(found[0].rule_id, "SUP-001");
    assert_eq!((found[0].path.as_str(), found[0].line), ("src/lib.rs", 1));
    assert!(run.targets.is_empty());
    assert_eq!(run.requested.len(), 3);
}

#[test]
fn suppression_leg_completed_without_broad_form() {
    let files: Vec<(String, Vec<u8>, Vec<ChangedLineRange>)> = vec![(
        "src/lib.rs".to_string(),
        b"fn f() { let s = \"#[allow(warnings)]\"; }\n#[allow(dead_code)]\nfn g() {}\n".to_vec(),
        vec![ChangedLineRange::new(1, 2)],
    )];
    let (found, run, why) = suppression_parts(&files, &binding("SUP-001"));
    assert!(found.is_empty());
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.targets, vec!["src/lib.rs".to_string()]);
    assert!(why.is_none());
}

const WORKFLOW_MATCH: &str = "\
name: stage
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: cargo-test
        run: cargo test --offline
";

const WORKFLOW_WRONG_STEP: &str = "\
name: stage
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: other-step
        run: cargo test --offline
";

#[test]
fn mapping_matches_declared_job_and_step_and_flags_mismatch() {
    let floor = floor();
    assert_eq!(
        evaluate_mapping(&floor, Some(WORKFLOW_MATCH)),
        MappingOutcome::Matched
    );
    match evaluate_mapping(&floor, Some(WORKFLOW_WRONG_STEP)) {
        MappingOutcome::Violation(detail) => assert!(detail.contains("cargo-test"), "{detail}"),
        other => panic!("expected violation, got {other:?}"),
    }
    const WORKFLOW_NO_RUN: &str = "\
name: stage
jobs:
  test:
    steps:
      - id: cargo-test
        uses: actions/checkout@v4
";
    match evaluate_mapping(&floor, Some(WORKFLOW_NO_RUN)) {
        MappingOutcome::Violation(detail) => assert!(detail.contains("no run"), "{detail}"),
        other => panic!("expected no-run violation, got {other:?}"),
    }
    match evaluate_mapping(&floor, Some("jobs: [unclosed")) {
        MappingOutcome::Incomplete(_) => {}
        other => panic!("expected incomplete, got {other:?}"),
    }
    // A mismatch is a measured finding only once collection
    // completed; before that the incomplete collection governs.
    let stage = binding("TST-006");
    let outcome = evaluate_mapping(&floor, Some(WORKFLOW_WRONG_STEP));
    let (found, why) = mapping_parts(&outcome, &floor, &stage, true);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule_id, "TST-006");
    assert_eq!(found[0].path, floor.workflow);
    assert!(why.is_none());
    let (found, why) = mapping_parts(&outcome, &floor, &stage, false);
    assert!(found.is_empty() && why.is_none());
}

#[test]
fn merge_keeps_two_over_one_over_zero_with_independent_finding() {
    // The Failed/Disabled arms never read the changeset or the
    // diff, but the signature borrows both; supply a real empty
    // delta over a one-commit repo.
    let (repo, base_oid, head_oid) = gate_repo(&[]);
    let changeset =
        git::collect_resolved(&repo.root, &base_oid, &head_oid).expect("empty changeset");
    let diff = swe_context::scope_diff::collect_trees(&repo.root, &base_oid, &head_oid)
        .expect("empty diff");

    // An independent measured blocker plus an incomplete Rust
    // leg (metadata-style failure gate) stays verdict 2 and
    // keeps the finding.
    let blocked = report(
        vec![finding_fixture("SUP-001", "src/lib.rs", 1, "broad")],
        completed_run(),
    );
    let merged = apply_rust_floor(
        blocked.clone(),
        &FloorGate::Failed("metadata nonzero_exit".to_string()),
        &repo.root,
        &base_oid,
        &head_oid,
        &changeset,
        &diff,
    );
    assert_eq!(merged.verdict(), Verdict::Incomplete);
    assert_eq!(merged.verdict().code(), 2);
    assert!(merged.findings().iter().any(|f| f.rule_id == "SUP-001"));
    assert!(
        merged
            .runs()
            .iter()
            .any(|r| r.tool == BINDING_TOOL && r.required)
    );

    let clean = report(Vec::new(), completed_run());
    let merged = apply_rust_floor(
        clean,
        &FloorGate::Disabled,
        &repo.root,
        &base_oid,
        &head_oid,
        &changeset,
        &diff,
    );
    assert_eq!(merged.verdict().code(), 0);

    let merged = apply_rust_floor(
        blocked,
        &FloorGate::Disabled,
        &repo.root,
        &base_oid,
        &head_oid,
        &changeset,
        &diff,
    );
    assert_eq!(merged.verdict().code(), 1);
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
            "aw-swe-rust-floor-gate-{}-{counter}-{nanos}",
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

/// One-commit repo holding `files`; returns repo, base oid (the
/// commit), and the same oid as head so gate/diff reads work
/// over an empty delta.
fn gate_repo(files: &[(&str, &str)]) -> (TestRepo, String, String) {
    let repo = TestRepo::new();
    let oid = repo.commit(files);
    (repo, oid.clone(), oid)
}

const VALID_POLICY: &str = "\
[rust_floor]
graph_roots = [\"src\"]
workflow = \".github/workflows/stage.yml\"
job = \"test\"
step = \"cargo-test\"
features = []

[rust_floor.stage]
id = \"unit\"
";

const INVALID_POLICY: &str = "\
[rust_floor]
workflow = \".github/workflows/stage.yml\"
";

#[test]
fn gate_is_disabled_without_base_opt_in_and_head_cannot_enable_it() {
    // Base commit declares nothing; a later commit adds a full
    // declaration. Loading the gate at the base must stay
    // disabled: the head copy never reaches the binding.
    let repo = TestRepo::new();
    let base = repo.commit(&[("src/lib.rs", "pub fn f() {}\n")]);
    let _head = repo.commit(&[
        (".swe/policy.toml", VALID_POLICY),
        (
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"1.100.0\"\n",
        ),
    ]);
    assert!(
        matches!(load_gate(&repo.root, &base), FloorGate::Disabled),
        "head policy must not enable the floor"
    );
}

#[test]
fn gate_fails_incomplete_for_invalid_declaration_or_missing_pin() {
    let (repo, oid, _) = gate_repo(&[(".swe/policy.toml", INVALID_POLICY)]);
    assert!(
        matches!(load_gate(&repo.root, &oid), FloorGate::Failed(_)),
        "present-but-invalid declaration is incomplete, not disabled"
    );

    let (repo, oid, _) = gate_repo(&[(".swe/policy.toml", VALID_POLICY)]);
    match load_gate(&repo.root, &oid) {
        FloorGate::Failed(reason) => {
            assert!(reason.contains("rust-toolchain.toml"), "{reason}")
        }
        other => panic!("missing pin at base must fail the gate, got {other:?}"),
    }
}

#[test]
fn gate_binds_valid_base_declaration_with_catalog_records() {
    let (repo, oid, _) = gate_repo(&[
        (".swe/policy.toml", VALID_POLICY),
        (
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"1.100.0\"\ncomponents = [\"rustfmt\", \"clippy\"]\n",
        ),
        (".github/workflows/stage.yml", WORKFLOW_MATCH),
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
            assert_eq!(prepared.pin.channel, "1.100.0");
            assert_eq!(prepared.floor.stage.id, "unit");
        }
        other => panic!("expected a bound gate, got {other:?}"),
    }
}
