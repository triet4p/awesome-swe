//! Authority resolution tests over locked fixture variants.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_adapter::ruff::RUFF_VERSION;
use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

use crate::base_bindings;
use crate::catalog_init::{CatalogSelection, init_catalog};
use crate::catalog_lock::{self, LOCK_PATH};

use super::base::EXPECTED_BINDINGS;
use super::*;

mod variants;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

const LEGACY_PIN: &str = "9.9.9";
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
            "aw-swe-authority-test-{}-{counter}-{nanos}",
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

    /// Locked base: vendored catalog and lock from `catalog init`, a
    /// contrary legacy Ruff pin, and a declared Python floor.
    fn locked_base(&self) -> String {
        init_catalog(&self.root, &CatalogSelection::All, false, "1.0.4").expect("catalog init");
        self.write(
            &format!("tools/ruff.lock"),
            &format!("ruff = \"{LEGACY_PIN}\"\n"),
        );
        self.write(POLICY_PATH, FLOOR_POLICY);
        self.write(FLOOR_LOCK_PATH, FLOOR_LOCK);
        self.write("sample.py", "VALUE = 1\n");
        self.commit("B")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn request<'a>(fixture: &'a Fixture, base: &'a str, head: Option<&'a str>) -> AuthorityRequest<'a> {
    AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::BaseHead {
            base,
            head,
            sources: Vec::new(),
        },
        ruff_applicable: true,
        scope_ref: None,
    }
}

fn lock_digest(fixture: &Fixture) -> String {
    let text = fs::read_to_string(fixture.root.join(LOCK_PATH)).expect("read lock");
    catalog_lock::parse_lock(&text)
        .expect("parse lock")
        .catalog_digest
        .expect("catalog digest")
}

fn rule_text(id: &str, verifier: &str, precedence: &str, severity: &str, required: bool) -> String {
    format!(
        "id = \"{id}\"\n\
         version = 1\n\
         kind = \"hard\"\n\
         claim = \"{id} claim\"\n\
         trigger = [\"git\"]\n\
         applies = {{ include = [\"**\"], exclude = [] }}\n\
         verifier = \"{verifier}\"\n\
         predicate = \"canary-{id}-predicate\"\n\
         binding = {{ gate = \"CI\", required = {required}, severity = \"{severity}\" }}\n\
         precedence = \"{precedence}\"\n\
         verdict = \"code\"\n\
         bypass = []\n\
         fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
         evidence = []\n\
         status = \"active\"\n\
         owner = \"aw-swe\"\n"
    )
}

fn refresh_lock(fixture: &Fixture) {
    let files = catalog_lock::read_inventory(&fixture.root.join("rules")).expect("inventory");
    let digest = catalog_lock::digest(&files);
    fixture.write(
        LOCK_PATH,
        &catalog_lock::render("1.0.4", &digest, files.len()),
    );
}

#[test]
fn valid_lock_wins_over_contrary_legacy_pin() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    let digest = lock_digest(&fixture);
    let res = resolve(request(&fixture, &base, None));

    assert_eq!(res.mode, "base_head");
    assert_eq!(res.base_oid.as_deref(), Some(base.as_str()));
    assert_eq!(res.lock_status.as_deref(), Some("matched"));
    assert_eq!(res.expected_ruff_version.as_deref(), Some(RUFF_VERSION));
    assert!(!res.grants_protected_gate);

    let catalog = &res.lanes[&LaneKind::Catalog];
    assert_eq!(
        catalog.status,
        LaneStatus::Effective,
        "{:?} conflicts={:?}",
        catalog,
        res.conflicts
    );
    assert_eq!(catalog.revision.as_deref(), Some(base.as_str()));
    assert_eq!(catalog.digest.as_deref(), Some(digest.as_str()));
    assert_eq!(res.expected_bindings.len(), EXPECTED_BINDINGS.len());
    assert!(res.records.len() >= EXPECTED_BINDINGS.len());
    assert_eq!(res.catalog_locators.len(), res.records.len());

    let pin = &res.lanes[&LaneKind::Pin];
    assert_eq!(pin.status, LaneStatus::Effective);
    assert_eq!(pin.locator.as_deref(), Some(LOCK_PATH));
    assert_eq!(pin.revision.as_deref(), Some(base.as_str()));
    assert_eq!(pin.digest.as_deref(), Some(digest.as_str()));
    assert_eq!(
        pin.effective.as_deref(),
        Some(format!("ruff >= {RUFF_VERSION}").as_str())
    );
    assert!(
        pin.rejected_proposals.iter().any(|p| {
            p.locator == LEGACY_RUFF_LOCK
                && p.reason.contains(LOCK_PATH)
                && p.reason.contains(LEGACY_PIN)
        }),
        "{:?}",
        pin.rejected_proposals
    );

    let policy = &res.lanes[&LaneKind::Policy];
    assert_eq!(policy.status, LaneStatus::Effective);
    assert_eq!(policy.revision.as_deref(), Some(base.as_str()));
    assert_eq!(
        res.floor_summary.as_deref(),
        Some("python_floor stage unit (src -> typed)")
    );
    assert_eq!(res.lanes[&LaneKind::Scope].status, LaneStatus::NotSelected);
}

#[test]
fn broken_lock_with_ruff_applicable_never_falls_back_to_legacy_pin() {
    let digest = "0".repeat(64);
    for (label, lock) in [
        ("malformed", "[broken\n".to_string()),
        (
            "missing-version",
            format!(
                "schema = 1\naw_swe = \"1.0.4\"\n\n[catalog]\ndigest = \"{digest}\"\nfiles = 4\n"
            ),
        ),
        ("digest-mismatch", catalog_lock::render("1.0.4", &digest, 4)),
    ] {
        let fixture = Fixture::new();
        let _ = fixture.locked_base();
        fixture.write(LOCK_PATH, &lock);
        let base = fixture.commit("B broken lock");
        let res = resolve(request(&fixture, &base, None));
        let pin = &res.lanes[&LaneKind::Pin];
        assert_eq!(pin.status, LaneStatus::Gap, "{label}: {:?}", pin);
        assert_eq!(pin.locator.as_deref(), Some(LOCK_PATH));
        assert_eq!(pin.revision.as_deref(), Some(base.as_str()));
        assert_eq!(res.expected_ruff_version, None, "{label}");
        assert_ne!(res.lock_status.as_deref(), Some("matched"), "{label}");
        assert_eq!(
            res.lanes[&LaneKind::Catalog].status,
            LaneStatus::Gap,
            "{label}"
        );
        assert!(
            pin.rejected_proposals
                .iter()
                .any(|p| p.locator == LEGACY_RUFF_LOCK && p.reason.contains("legacy pin")),
            "{label}: {:?}",
            pin.rejected_proposals
        );
        assert!(
            res.rejected_proposals
                .iter()
                .any(|p| p.locator == LEGACY_RUFF_LOCK),
            "{label}: no legacy fallback recorded"
        );
    }
}

#[test]
fn absent_lock_takes_the_legitimate_legacy_pin_path() {
    let fixture = Fixture::new();
    let _ = fixture.locked_base();
    fixture.remove(LOCK_PATH);
    let base = fixture.commit("B without lock");
    let res = resolve(request(&fixture, &base, None));

    assert_eq!(res.lock_status.as_deref(), Some("absent"));
    assert_eq!(res.expected_ruff_version.as_deref(), Some(LEGACY_PIN));
    let pin = &res.lanes[&LaneKind::Pin];
    assert_eq!(pin.status, LaneStatus::Effective);
    assert_eq!(pin.locator.as_deref(), Some(LEGACY_RUFF_LOCK));
    assert_eq!(pin.revision.as_deref(), Some(base.as_str()));
    assert!(
        pin.effective
            .as_deref()
            .unwrap_or_default()
            .contains(LEGACY_PIN)
    );
    assert_eq!(res.lanes[&LaneKind::Catalog].status, LaneStatus::Effective);
    assert!(res.lanes[&LaneKind::Catalog].digest.is_some());
}

#[test]
fn missing_base_record_is_not_patched_from_head_or_embedded() {
    let fixture = Fixture::new();
    let _ = fixture.locked_base();
    fixture.remove("rules/CFG-002.toml");
    refresh_lock(&fixture);
    let base = fixture.commit("B missing CFG-002");
    // H has the record and an added embedded-equivalent rule; neither may patch B.
    fixture.write(
        "rules/CFG-002.toml",
        &rule_text("CFG-002", VERIFIER_PIN, "floor", "error", true),
    );
    let head = fixture.commit("H adds CFG-002");
    let res = resolve(request(&fixture, &base, Some(&head)));

    assert_eq!(res.lanes[&LaneKind::Catalog].status, LaneStatus::Effective);
    assert_eq!(res.expected_bindings.len(), EXPECTED_BINDINGS.len() - 1);
    assert!(res.expected_bindings.iter().all(|b| b.rule_id != "CFG-002"));
    assert!(
        res.records.iter().all(|r| r.rule_id != "CFG-002"),
        "{:?}",
        res.records
    );
    assert!(
        res.lanes[&LaneKind::Catalog]
            .rejected_proposals
            .iter()
            .any(|p| {
                p.locator == "rules/CFG-002.toml" && p.reason.contains("unavailable at base")
            }),
        "{:?}",
        res.lanes[&LaneKind::Catalog].rejected_proposals
    );
    let diff = res.head_diff.expect("head diff");
    assert!(
        diff.protected_proposals
            .contains(&"rules/CFG-002.toml".to_string())
    );
    assert!(
        diff.rejected_proposals
            .iter()
            .any(|p| p.locator == "rules/CFG-002.toml")
    );
    assert!(
        res.proposal_records.is_empty(),
        "embedded catalog never patches B"
    );
}

#[test]
fn head_and_worktree_downgrades_keep_base_floor_and_pin() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    let base_lock_version = RUFF_VERSION;
    let base_sup =
        fs::read_to_string(fixture.root.join("rules/SUP-001.toml")).expect("base SUP-001");

    // H downgrades policy, required binding, lock pin and profile intent.
    fixture.write(POLICY_PATH, "enabled = false\n");
    fixture.write(
        "rules/SUP-001.toml",
        &base_sup
            .replace("required = true", "required = false")
            .replace("severity = \"error\"", "severity = \"warning\""),
    );
    fixture.write(
        LOCK_PATH,
        &catalog_lock::render("1.0.4", &"0".repeat(64), 4).replace(
            &format!("version = \"{base_lock_version}\""),
            "version = \"0.0.1\"",
        ),
    );
    fixture.write(".swe/config.toml", "profile = \"lightweight\"\n");
    let head = fixture.commit("H downgrades authority");

    // Dirty worktree additionally edits policy and catalog bytes.
    fixture.write(POLICY_PATH, "enabled = false\n# worktree proposal\n");
    fixture.write(
        "rules/SUP-001.toml",
        &rule_text("SUP-001", VERIFIER_SUPPRESSION, "default", "warning", false),
    );

    let res = resolve(request(&fixture, &base, Some(&head)));
    assert_eq!(res.base_oid.as_deref(), Some(base.as_str()));
    assert_eq!(res.head_oid.as_deref(), Some(head.as_str()));
    assert_eq!(
        res.floor_summary.as_deref(),
        Some("python_floor stage unit (src -> typed)")
    );
    assert_eq!(
        base_bindings::load_floor_declaration(&fixture.root, &base)
            .expect("v1 floor loads")
            .expect("floor declared"),
        res.floor.expect("authority exposes base floor")
    );
    assert_eq!(res.expected_ruff_version.as_deref(), Some(RUFF_VERSION));
    assert_eq!(res.lanes[&LaneKind::Pin].status, LaneStatus::Effective);
    assert_eq!(res.lanes[&LaneKind::Policy].status, LaneStatus::Effective);
    assert_eq!(res.lanes[&LaneKind::Catalog].status, LaneStatus::Effective);
    let sup = res
        .records
        .iter()
        .find(|r| r.rule_id == "SUP-001")
        .expect("B SUP-001");
    assert_eq!(sup.severity, "error");
    assert_eq!(sup.precedence, "floor");

    let diff = res.head_diff.expect("head diff");
    for path in [
        POLICY_PATH,
        "rules/SUP-001.toml",
        LOCK_PATH,
        ".swe/config.toml",
    ] {
        assert!(
            diff.changed_paths.contains(&path.to_string()),
            "missing {path}"
        );
    }
    assert!(diff.protected_proposals.contains(&POLICY_PATH.to_string()));
    assert!(diff.protected_proposals.contains(&LOCK_PATH.to_string()));
    assert!(
        diff.protected_proposals
            .contains(&"rules/SUP-001.toml".to_string())
    );
    assert_eq!(diff.profile_proposals, vec![".swe/config.toml".to_string()]);
    assert!(diff.non_drop_reason.contains(&base));
    assert!(diff.non_drop_reason.contains("CFG-001"));
    assert!(
        res.rejected_proposals
            .iter()
            .any(|p| p.locator == POLICY_PATH && p.reason.contains("CFG-001 drift")),
        "{:?}",
        res.rejected_proposals
    );
    assert!(
        res.rejected_proposals
            .iter()
            .any(|p| p.locator == ".swe/config.toml" && p.reason.contains("profile intent")),
        "{:?}",
        res.rejected_proposals
    );
    assert!(
        res.rejected_proposals
            .iter()
            .any(|p| p.locator == POLICY_PATH && p.reason.contains("worktree bytes never replace")),
        "{:?}",
        res.rejected_proposals
    );
    assert!(
        res.rejected_proposals
            .iter()
            .any(|p| p.locator == "rules/SUP-001.toml"
                && p.reason.contains("worktree bytes never replace")),
        "{:?}",
        res.rejected_proposals
    );
}

#[test]
fn equal_authority_sources_conflict_with_both_locators_independently_of_order() {
    let a = SourceInput {
        locator: "fixture-a.toml".to_string(),
        text: &rule_text("SUP-001", VERIFIER_SUPPRESSION, "floor", "error", true),
    };
    let b = SourceInput {
        locator: "fixture-b.toml".to_string(),
        text: &rule_text("CFG-002", VERIFIER_PIN, "floor", "error", true),
    };
    let forward = resolve(AuthorityRequest {
        root: Path::new("."),
        mode: AuthorityMode::Local {
            directory: None,
            sources: vec![a.clone(), b.clone()],
        },
        ruff_applicable: true,
        scope_ref: None,
    });
    let reverse = resolve(AuthorityRequest {
        root: Path::new("."),
        mode: AuthorityMode::Local {
            directory: None,
            sources: vec![b, a],
        },
        ruff_applicable: true,
        scope_ref: None,
    });
    assert_eq!(forward, reverse, "conflict must be order-independent");
    assert_eq!(
        forward.lanes[&LaneKind::Catalog].status,
        LaneStatus::Conflict
    );
    assert!(forward.records.is_empty(), "competing sources never union");
    assert_eq!(forward.conflicts.len(), 1);
    assert_eq!(
        forward.conflicts[0].locators,
        vec!["fixture-a.toml".to_string(), "fixture-b.toml".to_string()]
    );
    assert!(!forward.grants_protected_gate);

    // Duplicate id inside the selected base snapshot: both locators, no winner.
    for reverse_write in [false, true] {
        let fixture = Fixture::new();
        fixture.locked_base();
        let original =
            fs::read_to_string(fixture.root.join("rules/SUP-001.toml")).expect("SUP-001");
        let mut dup = rule_text("SUP-001", VERIFIER_SUPPRESSION, "default", "warning", false);
        dup = dup.replace(
            "applies = { include = [\"**\"], exclude = [] }",
            "applies = { include = [\"docs/**\"], exclude = [] }",
        );
        if reverse_write {
            fixture.write("rules/SUP-001.toml", &dup);
            fixture.write("rules/Z-DUP.toml", &original);
        } else {
            fixture.write("rules/Z-DUP.toml", &dup);
            fixture.write("rules/SUP-001.toml", &original);
        }
        fixture.remove(LOCK_PATH);
        let base = fixture.commit("B duplicate rule id");
        let res = resolve(request(&fixture, &base, None));
        assert_eq!(res.lanes[&LaneKind::Catalog].status, LaneStatus::Conflict);
        assert!(res.records.is_empty(), "duplicate id has no catalog winner");
        let conflict = res
            .conflicts
            .iter()
            .find(|c| c.locators.contains(&"rules/Z-DUP.toml".to_string()))
            .expect("conflict names duplicate locators");
        assert_eq!(
            conflict.locators,
            vec![
                "rules/SUP-001.toml".to_string(),
                "rules/Z-DUP.toml".to_string()
            ]
        );
    }

    // Caller-supplied equal-authority source competing with B inventory.
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    let extra = rule_text("EXTRA-001", VERIFIER_SCOPE, "floor", "error", true);
    let res = resolve(AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::BaseHead {
            base: &base,
            head: None,
            sources: vec![SourceInput {
                locator: "caller-extra.toml".to_string(),
                text: &extra,
            }],
        },
        ruff_applicable: true,
        scope_ref: None,
    });
    assert_eq!(res.lanes[&LaneKind::Catalog].status, LaneStatus::Conflict);
    assert!(res.records.is_empty());
    assert!(res.conflicts.iter().any(|c| c.locators.len() > 1
        && c.locators.contains(&"caller-extra.toml".to_string())
        && c.locators.contains(&"rules/SUP-001.toml".to_string())));
}

#[test]
fn precedence_ranks_only_within_the_catalog_domain() {
    let fixture = Fixture::new();
    let _ = fixture.locked_base();
    // Lower two expected rules below SUP-001's floor tier, then refresh the lock.
    for (path, id, verifier, prec) in [
        ("rules/CFG-002.toml", "CFG-002", VERIFIER_PIN, "project"),
        ("rules/DEP-004.toml", "DEP-004", VERIFIER_BUDGET, "default"),
    ] {
        let text = rule_text(id, verifier, prec, "error", true);
        fixture.write(path, &text);
    }
    fixture.write(
        "rules/SUP-001.toml",
        &rule_text("SUP-001", VERIFIER_SUPPRESSION, "floor", "error", true),
    );
    refresh_lock(&fixture);
    let base = fixture.commit("B ranked precedence");
    let res = resolve(request(&fixture, &base, None));

    assert_eq!(res.lanes[&LaneKind::Catalog].status, LaneStatus::Effective);
    let precedence = res.precedence.expect("precedence ranking");
    let rank_of = |id: &str| {
        precedence
            .ranked
            .iter()
            .position(|r| r == id)
            .expect("ranked")
    };
    assert!(
        rank_of("SUP-001") < rank_of("CFG-002"),
        "{:?}",
        precedence.ranked
    );
    assert!(
        rank_of("CFG-002") < rank_of("DEP-004"),
        "{:?}",
        precedence.ranked
    );
    assert!(precedence.winners.contains(&"SUP-001".to_string()));
    assert!(
        precedence.conflicts.is_empty(),
        "{:?}",
        precedence.conflicts
    );
    assert!(
        !precedence
            .ranked
            .iter()
            .any(|id| id.contains("base") || id.contains("head"))
    );
}

#[test]
fn local_mode_embedded_proposal_and_valid_local_lock_never_grant_a_protected_gate() {
    let fixture = Fixture::new();
    fixture.locked_base();
    let proposal = resolve(AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::Local {
            directory: None,
            sources: Vec::new(),
        },
        ruff_applicable: true,
        scope_ref: None,
    });
    assert_eq!(proposal.mode, "local");
    assert_eq!(
        proposal.lanes[&LaneKind::Catalog].status,
        LaneStatus::Proposal
    );
    assert_eq!(
        proposal.lanes[&LaneKind::Catalog].locator.as_deref(),
        Some(EMBEDDED_LOCATOR)
    );
    assert!(proposal.records.is_empty());
    assert!(!proposal.proposal_records.is_empty());
    assert_eq!(
        proposal.lanes[&LaneKind::Pin].status,
        LaneStatus::NotSelected
    );
    assert!(!proposal.grants_protected_gate);

    let reference = resolve(AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::Local {
            directory: Some(&fixture.root),
            sources: Vec::new(),
        },
        ruff_applicable: true,
        scope_ref: None,
    });
    assert_eq!(
        reference.lanes[&LaneKind::Catalog].status,
        LaneStatus::Reference
    );
    assert_eq!(
        reference.lanes[&LaneKind::Pin].status,
        LaneStatus::Reference
    );
    assert_eq!(
        reference.expected_ruff_version.as_deref(),
        Some(RUFF_VERSION)
    );
    assert_eq!(
        reference.lanes[&LaneKind::Policy].status,
        LaneStatus::NotSelected
    );
    assert!(!reference.grants_protected_gate);
    assert!(
        reference
            .rejected_proposals
            .iter()
            .any(|p| p.locator == POLICY_PATH && p.reason.contains("never self-grants")),
        "{:?}",
        reference.rejected_proposals
    );

    // Local lock mismatch is a gap, with no fallback to the legacy pin.
    fixture.write(
        LOCK_PATH,
        &catalog_lock::render("1.0.4", &"0".repeat(64), 4),
    );
    let broken = resolve(AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::Local {
            directory: Some(&fixture.root),
            sources: Vec::new(),
        },
        ruff_applicable: true,
        scope_ref: None,
    });
    assert_eq!(broken.lanes[&LaneKind::Catalog].status, LaneStatus::Gap);
    assert_eq!(broken.lanes[&LaneKind::Pin].status, LaneStatus::Gap);
    assert_eq!(broken.expected_ruff_version, None);
    assert!(!broken.grants_protected_gate);
}

#[test]
fn scope_ref_is_used_only_when_caller_supplied_it() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    let none = resolve(request(&fixture, &base, None));
    assert_eq!(none.lanes[&LaneKind::Scope].status, LaneStatus::NotSelected);
    assert_eq!(none.scope_ref, None);

    let ref_scope = resolve(AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::BaseHead {
            base: &base,
            head: None,
            sources: Vec::new(),
        },
        ruff_applicable: true,
        scope_ref: Some("refs/heads/approved-scope"),
    });
    assert_eq!(
        ref_scope.lanes[&LaneKind::Scope].status,
        LaneStatus::Effective
    );
    assert_eq!(
        ref_scope.lanes[&LaneKind::Scope].locator.as_deref(),
        Some("refs/heads/approved-scope")
    );
    assert_eq!(ref_scope.lanes[&LaneKind::Scope].revision, None);

    let oid_scope = resolve(AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::BaseHead {
            base: &base,
            head: None,
            sources: Vec::new(),
        },
        ruff_applicable: true,
        scope_ref: Some(&base),
    });
    assert_eq!(
        oid_scope.lanes[&LaneKind::Scope].revision.as_deref(),
        Some(base.as_str())
    );
}

#[test]
fn non_full_oid_base_is_a_gap_and_never_reads_head_or_worktree() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    fixture.write(POLICY_PATH, "enabled = false\n");
    let res = resolve(request(&fixture, "HEAD", None));
    assert_eq!(res.base_oid, None);
    assert_eq!(res.lanes[&LaneKind::Catalog].status, LaneStatus::Gap);
    assert_eq!(res.lanes[&LaneKind::Pin].status, LaneStatus::Gap);
    assert_eq!(res.lanes[&LaneKind::Policy].status, LaneStatus::Gap);
    assert!(res.records.is_empty());
    assert_eq!(res.expected_ruff_version, None);
    assert_eq!(res.head_diff, None);
    assert!(res.rejected_proposals.iter().any(|p| p.locator == "HEAD"));
    assert!(res.rejected_proposals.iter().all(|p| p.locator != base));
}
