//! Selection explanation tests over locked, mixed, and synthetic facts.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_context::git::{ChangedPythonFile, HeadLineRange};
use swe_registry::{
    Kind, Precedence, RuleRecord, Status, VERIFIER_BUDGET, VERIFIER_GRANTS, VERIFIER_PIN,
    VERIFIER_SUPPRESSION,
};

use crate::catalog_init::{CatalogSelection, init_catalog};
use crate::catalog_lock::{self, LOCK_PATH};
use crate::preview::authority::{AuthorityMode, AuthorityRequest, resolve};

use super::*;

mod gating;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

const FLOOR_POLICY: &str = "enabled = true\n\
[python_floor]\n\
import_root = \"src\"\n\
type_root = \"typed\"\n\
workflow = \".github/workflows/fixture-stage.yml\"\n\
job = \"test\"\n\
step = \"pytest\"\n\
[python_floor.stage]\n\
id = \"unit\"\n\
paths = [\"tests/test_stage.txt\"]\n";
const FLOOR_LOCK: &str = "pyright = \"1.1.400\"\npytest = \"8.3.5\"\n";

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = PathBuf::from(".tmp").join(format!(
            "aw-swe-selection-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create fixture dir");
        let fixture = Fixture { root };
        fixture.git(&["init", "-q", "--initial-branch=main", "."]);
        fixture.git(&["config", "user.email", "test@example.com"]);
        fixture.git(&["config", "user.name", "Test"]);
        fixture.git(&["config", "commit.gpgsign", "false"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture
    }

    fn git(&self, args: &[&str]) -> Vec<u8> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.root);
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            cmd.env_remove(name);
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.stdin(Stdio::null());
        cmd.args(args);
        let output = cmd
            .spawn()
            .expect("spawn git")
            .wait_with_output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn write(&self, relative: &str, content: &str) {
        let dest = self.root.join(relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(dest, content).expect("write fixture file");
    }

    fn remove(&self, relative: &str) {
        fs::remove_file(self.root.join(relative)).expect("remove fixture file");
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        String::from_utf8_lossy(&self.git(&["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    }

    fn locked_base(&self) -> String {
        init_catalog(&self.root, &CatalogSelection::All, false, "1.0.4").expect("catalog init");
        self.write(".swe/policy.toml", FLOOR_POLICY);
        self.write("tools/python-floor.lock", FLOOR_LOCK);
        self.write(
            ".github/workflows/fixture-stage.yml",
            "name: fixture-stage\non: push\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - id: pytest\n        run: python -m pytest --doctest-glob=test_*.txt tests/test_stage.txt\n",
        );
        self.write("sample.py", "VALUE = 1\n");
        self.commit("B")
    }

    fn explain(&self, base: &str, head: Option<&str>) -> SelectionExplanation {
        let req = AuthorityRequest {
            root: &self.root,
            mode: AuthorityMode::BaseHead {
                base,
                head,
                sources: Vec::new(),
            },
            ruff_applicable: true,
            scope_ref: None,
        };
        let authority = resolve(req);
        explain(&self.root, &authority, false)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn row<'a>(explanation: &'a SelectionExplanation, rule_id: &str) -> &'a SelectionRow {
    explanation
        .inventory
        .iter()
        .find(|row| row.rule_id == rule_id)
        .unwrap_or_else(|| {
            panic!(
                "missing row {rule_id} in {:?}",
                explanation
                    .inventory
                    .iter()
                    .map(|r| &r.rule_id)
                    .collect::<Vec<_>>()
            )
        })
}

fn meta(id: &str, verifier: &str) -> PreviewRuleMeta {
    PreviewRuleMeta {
        rule_id: id.to_string(),
        version: 1,
        status: Status::Active,
        owner: "aw-swe".to_string(),
        superseded_by: None,
        logical_role: LogicalRole::Deterministic,
        detector: DetectorKind::BuiltIn,
        verifier: verifier.to_string(),
        trigger: vec!["python".to_string()],
        applies_include: vec!["**/*.py".to_string()],
        applies_exclude: Vec::new(),
        gate: Some("pre-commit".to_string()),
        required: true,
        severity: "error".to_string(),
        language: "python".to_string(),
        locator: format!("rules/{id}.toml"),
        evidence_version: None,
        semantic_signals: SemanticSignals::default(),
    }
}

fn python_facts(python_targets: &[&str]) -> SelectionFacts {
    SelectionFacts {
        grounding: FactGrounding::RealEmpty,
        changed_paths: python_targets.iter().map(|p| (*p).to_string()).collect(),
        python_targets: python_targets.iter().map(|p| (*p).to_string()).collect(),
        applicability: BindingsApplicability::new(!python_targets.is_empty(), false),
        catalog_effective: true,
        pin_effective: true,
        expected_ruff_version: Some("0.11.13".to_string()),
        ..SelectionFacts::default()
    }
}

fn changed_python(content: &str) -> ChangedPythonFile {
    ChangedPythonFile {
        path: "sample.py".to_string(),
        content: content.to_string(),
        head_ranges: vec![HeadLineRange { start: 1, count: 1 }],
    }
}

#[test]
fn python_to_docs_only_swap_changes_selection_without_verdict_claims() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    fixture.write("sample.py", "import os  # noqa\nVALUE = 2\n");
    let python_head = fixture.commit("H python");
    let with_python = fixture.explain(&base, Some(&python_head));
    assert_eq!(with_python.grounding, FactGrounding::RealEmpty);
    assert_eq!(with_python.python_targets, vec!["sample.py".to_string()]);
    assert_eq!(
        row(&with_python, "SUP-001").state,
        SelectionState::Selected,
        "{:?}",
        row(&with_python, "SUP-001").reasons
    );
    assert!(
        row(&with_python, "SUP-001")
            .reasons
            .iter()
            .any(|r| r.contains("broad suppression token"))
    );
    assert_eq!(row(&with_python, "CFG-002").state, SelectionState::Selected);
    assert!(!with_python.grants_protected_gate);

    let text = swe_report::preview::to_text(&with_python.view());
    let json = swe_report::preview::to_json(&with_python.view()).expect("serialize");
    assert!(!text.contains("covered"), "{text}");
    assert!(!text.contains("verdict:"), "{text}");
    assert!(!json.contains("covered"), "{json}");

    fixture.write("sample.py", "VALUE = 1\n");
    fixture.write("README.md", "docs only\n");
    let docs_head = fixture.commit("H docs-only");
    let with_docs = fixture.explain(&base, Some(&docs_head));
    assert_eq!(with_docs.grounding, FactGrounding::RealEmpty);
    assert!(with_docs.python_targets.is_empty());
    assert_eq!(with_docs.changed_paths, vec!["README.md".to_string()]);
    assert_eq!(
        row(&with_docs, "SUP-001").state,
        SelectionState::SkippedNotApplicable
    );
    assert!(
        row(&with_docs, "SUP-001")
            .reasons
            .iter()
            .any(|r| r.contains("docs-only change activates no file-local detector"))
    );
    assert_eq!(
        row(&with_docs, "CFG-002").state,
        SelectionState::SkippedNotApplicable
    );
    assert!(
        with_docs
            .inventory
            .iter()
            .all(|row| row.state != SelectionState::Selected)
    );
    assert!(
        with_docs
            .planned_axes
            .iter()
            .all(|axis| axis.state == SelectionState::SkippedNotApplicable)
    );
}

#[test]
fn mixed_head_keeps_language_legs_separate_and_never_borrows_coverage() {
    let fixture = Fixture::new();
    fixture.write("services/api/pyproject.toml", "[project]\nname = \"api\"\n");
    fixture.write("services/api/sample.py", "VALUE = 1\n");
    fixture.write(
        "tools/worker/Cargo.toml",
        "[package]\nname = \"worker\"\nversion = \"0.1.0\"\n",
    );
    fixture.write("tools/worker/src/lib.rs", "pub fn go() {}\n");
    fixture.write(
        "web/package.json",
        "{\"scripts\":{\"check\":\"echo canary\"}}\n",
    );
    let base = fixture.locked_base();
    fixture.write("services/api/sample.py", "import os  # noqa\nVALUE = 2\n");
    fixture.write("tools/worker/src/lib.rs", "pub fn go() { let _ = 1; }\n");
    let head = fixture.commit("H mixed");
    let explanation = fixture.explain(&base, Some(&head));
    assert_eq!(explanation.grounding, FactGrounding::RealEmpty);
    assert_eq!(
        explanation.python_targets,
        vec!["services/api/sample.py".to_string()]
    );
    let languages: BTreeSet<&str> = explanation
        .planned_axes
        .iter()
        .map(|axis| axis.language.as_str())
        .collect();
    assert!(languages.contains("python"), "{languages:?}");
    assert!(!languages.contains("javascript"), "{languages:?}");
    assert!(
        explanation
            .mixed_packages
            .iter()
            .any(|pkg| pkg.contains("web")),
        "mixed packages: {:?}",
        explanation.mixed_packages
    );
    assert!(
        row(&explanation, "SUP-001")
            .reasons
            .iter()
            .any(|r| r.contains("own built-in suppression leg"))
    );
    assert!(!swe_report::preview::to_text(&explanation.view()).contains("covered"));
}

#[test]
fn required_missing_at_base_is_gap_not_skipped() {
    let fixture = Fixture::new();
    let _base = fixture.locked_base();
    fixture.remove("rules/SUP-001.toml");
    let files = catalog_lock::read_inventory(&fixture.root.join("rules")).expect("inventory");
    let digest = catalog_lock::digest(&files);
    fixture.write(
        LOCK_PATH,
        &catalog_lock::render("1.0.4", &digest, files.len()),
    );
    let incomplete_base = fixture.commit("B missing required record");
    fixture.write("sample.py", "VALUE = 2\n");
    let head = fixture.commit("H python");
    let explanation = fixture.explain(&incomplete_base, Some(&head));
    let sup = row(&explanation, "SUP-001");
    assert_eq!(sup.state, SelectionState::Gap, "{:?}", sup.reasons);
    assert!(
        sup.reasons
            .iter()
            .any(|r| r.contains("required binding missing"))
    );
}

#[test]
fn real_empty_and_missing_data_are_distinct() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    fixture.write("README.md", "docs\n");
    let head = fixture.commit("H docs");
    let real_empty = fixture.explain(&base, Some(&head));
    assert_eq!(real_empty.grounding, FactGrounding::RealEmpty);
    assert!(
        real_empty.undetermined.is_empty(),
        "{:?}",
        real_empty.undetermined
    );

    let missing = fixture.explain("HEAD", Some(&head));
    assert_eq!(missing.grounding, FactGrounding::MissingData);
    assert!(
        missing
            .inventory
            .iter()
            .all(|row| row.state == SelectionState::Undetermined)
    );
    assert!(!missing.undetermined.is_empty());
    let text = swe_report::preview::to_text(&missing.view());
    assert!(text.contains("facts: missing-data"), "{text}");
}

#[test]
fn sup001_own_leg_is_independent_of_native_ruff_leg() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    fixture.write("sample.py", "import os  # noqa\nVALUE = 2\n");
    let head = fixture.commit("H red");
    let explanation = fixture.explain(&base, Some(&head));
    assert_eq!(row(&explanation, "SUP-001").state, SelectionState::Selected);
    assert_eq!(row(&explanation, "CFG-002").state, SelectionState::Selected);
    assert!(
        row(&explanation, "SUP-001")
            .reasons
            .iter()
            .any(|r| r.contains(SUPPRESSION_TOOL))
    );

    // Break only the native Ruff pin binding while keeping the lock
    // and catalog digest certified: the native leg becomes a gap
    // while SUP-001's own predicate leg still has its base binding
    // and changed lines.
    fixture.remove("rules/CFG-002.toml");
    let files = catalog_lock::read_inventory(&fixture.root.join("rules")).expect("inventory");
    let digest = catalog_lock::digest(&files);
    fixture.write(
        LOCK_PATH,
        &catalog_lock::render("1.0.4", &digest, files.len()),
    );
    let broken_base = fixture.commit("B missing native pin binding");
    fixture.write("sample.py", "import sys  # noqa\nVALUE = 3\n");
    let red_head = fixture.commit("H red on broken native binding");
    let explanation = fixture.explain(&broken_base, Some(&red_head));
    assert_eq!(row(&explanation, "SUP-001").state, SelectionState::Selected);
    assert_eq!(row(&explanation, "CFG-002").state, SelectionState::Gap);
    assert_eq!(row(&explanation, "SUP-003").state, SelectionState::Gap);
}

#[test]
fn predicate_signal_distinguishes_string_literal_specific_stale_and_broad() {
    assert_eq!(
        predicate_signal(&[changed_python("text = \"# noqa\"\n")]),
        PredicateSignal::StringLiteralOnly
    );
    assert_eq!(
        predicate_signal(&[changed_python("import os  # noqa: F401\n")]),
        PredicateSignal::SpecificSuppressionToken
    );
    assert_eq!(
        predicate_signal(&[changed_python("VALUE = 2  # noqa: F401\n")]),
        PredicateSignal::SpecificSuppressionToken
    );
    assert_eq!(
        predicate_signal(&[changed_python("import os  # noqa\n")]),
        PredicateSignal::BroadSuppressionToken
    );
    assert_eq!(
        predicate_signal(&[changed_python("VALUE = 2\n")]),
        PredicateSignal::NoSignal
    );
}

#[test]
fn optional_and_advisory_rules_never_become_hard_blockers() {
    let mut advisory = meta("DEP-004", VERIFIER_BUDGET);
    advisory.required = false;
    advisory.severity = "advisory".to_string();
    let selected = classify(&advisory, &python_facts(&["sample.py"]));
    assert_eq!(selected.state, SelectionState::Selected);
    assert!(!selected.blocking);
    assert!(
        selected
            .reasons
            .iter()
            .any(|r| r.contains("never a hard blocker"))
    );

    advisory.gate = None;
    let skipped = classify(&advisory, &python_facts(&["sample.py"]));
    assert_eq!(skipped.state, SelectionState::SkippedNotApplicable);

    let mut required = meta("SUP-001", VERIFIER_SUPPRESSION);
    required.gate = None;
    let gap = classify(&required, &python_facts(&["sample.py"]));
    assert_eq!(gap.state, SelectionState::Gap);
}

#[test]
fn lifecycle_version_and_deprecation_never_reuse_old_evidence() {
    let facts = python_facts(&["sample.py"]);
    for status in [Status::Deprecated, Status::Dead] {
        let mut m = meta("OLD-001", VERIFIER_SUPPRESSION);
        m.status = status;
        let classified = classify(&m, &facts);
        assert_eq!(classified.state, SelectionState::SkippedNotApplicable);
        assert!(classified.reasons.iter().any(|r| r.contains("terminal")));
    }
    let mut superseded = meta("OLD-002", VERIFIER_SUPPRESSION);
    superseded.superseded_by = Some("NEW-002".to_string());
    let classified = classify(&superseded, &facts);
    assert_eq!(classified.state, SelectionState::SkippedNotApplicable);
    assert!(
        classified
            .reasons
            .iter()
            .any(|r| r.contains("superseded by NEW-002"))
    );

    let mut draft = meta("NEW-003", VERIFIER_SUPPRESSION);
    draft.status = Status::Draft;
    assert_eq!(classify(&draft, &facts).state, SelectionState::Undetermined);

    let mut bumped = meta("SUP-001", VERIFIER_SUPPRESSION);
    bumped.version = 2;
    bumped.evidence_version = Some(1);
    let classified = classify(&bumped, &facts);
    assert_eq!(classified.state, SelectionState::Undetermined);
    assert!(
        classified
            .reasons
            .iter()
            .any(|r| r.contains("version 1 cannot be reused"))
    );
}

#[test]
fn synthetic_semantic_and_skill_metadata_never_activate_detector_or_consumer() {
    let mut semantic = meta("TST-003", "review:semantic/test-assertion");
    semantic.logical_role = LogicalRole::Semantic;
    semantic.detector = DetectorKind::ExternalConsumer;
    semantic.semantic_signals = SemanticSignals {
        valid_retry_call_count: true,
        out_of_graph_consumer: true,
    };
    let facts = python_facts(&["tests/test_retry.py"]);
    let classified = classify(&semantic, &facts);
    assert_eq!(classified.state, SelectionState::SkippedNotApplicable);
    assert!(!classified.blocking);
    assert!(
        classified
            .reasons
            .iter()
            .any(|r| r.contains("retry contract"))
    );
    assert!(
        classified
            .reasons
            .iter()
            .any(|r| r.contains("outside the observable graph"))
    );
    assert!(
        classified
            .reasons
            .iter()
            .any(|r| r.contains("no detector or consumer invoked"))
    );
    assert!(!classified.reasons.iter().any(|r| r.contains("installed")));

    let mut docs_facts = facts.clone();
    docs_facts.python_targets.clear();
    docs_facts.changed_paths = vec!["docs/guide.md".to_string()];
    assert_eq!(
        classify(&semantic, &docs_facts).state,
        SelectionState::SkippedNotApplicable
    );

    let mut skill = meta("SKL-001", "skill:api-compat");
    skill.logical_role = LogicalRole::ProceduralSkill;
    skill.detector = DetectorKind::ExternalConsumer;
    let skill_row = classify(&skill, &facts);
    assert_eq!(skill_row.state, SelectionState::SkippedNotApplicable);
    assert!(
        skill_row
            .reasons
            .iter()
            .any(|r| r.contains("no installed-history content"))
    );

    let mut grant = meta("GRT-001", VERIFIER_GRANTS);
    grant.logical_role = LogicalRole::Protocol;
    let grant_row = classify(&grant, &facts);
    assert_eq!(grant_row.state, SelectionState::SkippedNotApplicable);
    assert!(
        grant_row
            .reasons
            .iter()
            .any(|r| r.contains("shape is shape only, not approval"))
    );
}

#[test]
fn head_proposals_never_replace_base_authority_or_grant_a_gate() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    fixture.write("rules/SUP-001.toml", "status = \"deprecated\"\n");
    fixture.write(".swe/config.toml", "profile = \"strict\"\n");
    fixture.write("sample.py", "VALUE = 2\n");
    let head = fixture.commit("H proposals");
    let explanation = fixture.explain(&base, Some(&head));
    assert_eq!(row(&explanation, "SUP-001").state, SelectionState::Selected);
    assert!(!explanation.grants_protected_gate);
    assert!(
        explanation
            .protected_proposals
            .contains(&"rules/SUP-001.toml".to_string())
    );
    assert!(
        explanation
            .profile_proposals
            .contains(&".swe/config.toml".to_string())
    );
    assert!(
        explanation
            .rejected_proposals
            .iter()
            .any(|r| r.contains("CFG-001 drift"))
    );
}

#[test]
fn rule_record_maps_to_logical_roles_without_v2_kind() {
    let record = |kind: Kind, verifier: &str| RuleRecord {
        id: "X-001".to_string(),
        version: 1,
        kind,
        claim: "claim".to_string(),
        trigger: vec!["git".to_string()],
        applies: swe_registry::Applies {
            include: vec!["**/*.py".to_string()],
            exclude: Vec::new(),
        },
        verifier: verifier.to_string(),
        predicate: "predicate".to_string(),
        binding: swe_registry::Binding {
            gate: Some("CI".to_string()),
            required: true,
            severity: "error".to_string(),
        },
        precedence: Precedence::Floor,
        verdict: kind.expected_verdict(),
        consumer: None,
        bypass: Vec::new(),
        fixtures: swe_registry::Fixtures::default(),
        evidence: Vec::new(),
        status: Status::Active,
        owner: "aw-swe".to_string(),
        superseded_by: None,
    };
    assert_eq!(
        PreviewRuleMeta::from_record("rules/X.toml", &record(Kind::Hard, VERIFIER_SUPPRESSION))
            .logical_role,
        LogicalRole::Deterministic
    );
    assert_eq!(
        PreviewRuleMeta::from_record("rules/X.toml", &record(Kind::Hard, VERIFIER_PIN))
            .logical_role,
        LogicalRole::Native
    );
    assert_eq!(
        PreviewRuleMeta::from_record("rules/X.toml", &record(Kind::Hard, "custom:signal"))
            .logical_role,
        LogicalRole::Heuristic
    );
    assert_eq!(
        PreviewRuleMeta::from_record("rules/X.toml", &record(Kind::Protocol, "protocol:receipt"))
            .logical_role,
        LogicalRole::Protocol
    );
    assert_eq!(
        PreviewRuleMeta::from_record("rules/X.toml", &record(Kind::Skill, "skill:guide"))
            .logical_role,
        LogicalRole::ProceduralSkill
    );
}
