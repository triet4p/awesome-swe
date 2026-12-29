use super::*;
use crate::planning::obligations::{
    AxisIdentity, ChangeSetSource, ContextSource, Deadline, LedgerChangedSet, LedgerIdentity,
    ObligationScope, ObligationSource, Provenanced, RevisionId, SourceKind,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use swe_context::scope_diff::{self, ScopeStatus};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestRepo {
    root: PathBuf,
}

impl TestRepo {
    fn new() -> Self {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(".tmp")
            .join(format!(
                "aw-swe-impact-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
        fs::create_dir_all(&root).expect("create workspace fixture repo");
        let repo = Self { root };
        repo.git(&["init", "-q", "--initial-branch=main", "."]);
        repo.git(&["config", "user.email", "test@example.com"]);
        repo.git(&["config", "user.name", "Test"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    fn git(&self, args: &[&str]) -> Vec<u8> {
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.root);
        for variable in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            command.env_remove(variable);
        }
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(args);
        let output = command.output().expect("run git fixture command");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().expect("fixture path has parent"))
            .expect("create fixture parent");
        fs::write(path, content).expect("write fixture file");
    }

    fn remove(&self, relative: &str) {
        fs::remove_file(self.root.join(relative)).expect("remove fixture file");
    }

    fn rename(&self, from: &str, to: &str) {
        let destination = self.root.join(to);
        fs::create_dir_all(destination.parent().expect("fixture path has parent"))
            .expect("create fixture parent");
        fs::rename(self.root.join(from), destination).expect("rename fixture file");
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        String::from_utf8(self.git(&["rev-parse", "HEAD"]))
            .expect("commit id is UTF-8")
            .trim()
            .to_string()
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn ledger_for(diff: &ScopeDiff, requested: Vec<String>) -> ObligationLedger {
    let mut path_statuses = BTreeMap::new();
    for entry in diff.entries() {
        for path in entry.paths() {
            path_statuses.insert(path.to_string(), entry.status);
        }
    }
    let paths = path_statuses.keys().cloned().collect::<Vec<_>>();
    let python_targets = path_statuses
        .iter()
        .filter_map(|(path, status)| {
            (path.ends_with(".py")
                && matches!(
                    status,
                    ScopeStatus::Added | ScopeStatus::Modified | ScopeStatus::TypeChanged
                ))
            .then_some(path.clone())
        })
        .collect();
    let base = RevisionId(diff.base_oid().to_string());
    let head = RevisionId(diff.head_oid().to_string());
    ObligationLedger {
        phase: crate::planning::obligations::LedgerPhase::BeforeExecution,
        identity: LedgerIdentity {
            repository: None,
            worktree: None,
            view: None,
            base: Some(Provenanced {
                value: base.clone(),
                source: ContextSource::GitMetadata,
            }),
            head: Some(Provenanced {
                value: head.clone(),
                source: ContextSource::GitMetadata,
            }),
            scope_ref: None,
            work_id: None,
            attempt_id: None,
        },
        changed_set: LedgerChangedSet::Complete {
            paths,
            python_targets,
            path_statuses,
            source: ChangeSetSource::GitTreeDiff,
            base: base.clone(),
            head,
            view: None,
        },
        obligations: vec![Obligation {
            rule_id: Some("F-api".into()),
            version: Some(1),
            rule_kind: Some("python".into()),
            axis: Some(AxisIdentity {
                language: "python".into(),
                rule_id: "F-api".into(),
                verifier: "python-import-check".into(),
            }),
            source: ObligationSource {
                kind: SourceKind::BaseAuthority,
                locator: "F-api".into(),
                revision: Some(base),
                scope_ref: None,
            },
            view: None,
            candidate: Some(RevisionId(diff.head_oid().to_string())),
            scope: ObligationScope::Targets(requested),
            applicability: Applicability::Applicable,
            class: ObligationClass::Required,
            consumer: Default::default(),
            deadline: Deadline::BeforeExecution,
            explanation: "required Python fixture obligation".into(),
        }],
        unresolved: Vec::new(),
        contract_facts: Vec::new(),
    }
}

fn scope(
    granularity: ScopeGranularity,
    roots: &[&str],
    widening: WideningPermission,
) -> VerifierScope {
    VerifierScope {
        obligation_index: 0,
        verifier: "python-import-check".into(),
        granularity,
        language: Some("python".into()),
        roots: roots.iter().map(|root| (*root).to_string()).collect(),
        narrowing_proof: NarrowingProof::VerifierContract,
        consumer_coverage_proof: ConsumerCoverageProof::CompleteForDeclaredRoots,
        widening,
    }
}

fn diff(repo: &TestRepo, base: &str, head: &str) -> ScopeDiff {
    scope_diff::collect_trees(&repo.root, base, head).expect("collect fixture scope diff")
}

fn targets(impact: &ObligationImpact<'_>) -> BTreeSet<ScopeTarget> {
    match &impact.selection {
        ScopeSelection::Original => panic!("expected concrete impact targets"),
        ScopeSelection::Targets(targets) => targets.iter().cloned().collect(),
    }
}

#[test]
fn f_api_change_includes_unchanged_reverse_consumer() {
    let repo = TestRepo::new();
    repo.write("src/api.py", "def value():\n    return 1\n");
    repo.write("src/consumer.py", "from api import value\n");
    let base = repo.commit("base API and consumer");
    repo.write("src/api.py", "def value():\n    return 2\n");
    let head = repo.commit("change API");
    let diff = diff(&repo, &base, &head);
    let ledger = ledger_for(&diff, vec!["src/api.py".into()]);
    let verifier_scopes = [scope(
        ScopeGranularity::DependencyClosure,
        &["src"],
        WideningPermission::None,
    )];

    let plan = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &verifier_scopes,
    });

    assert!(plan.gaps.is_empty());
    assert_eq!(
        plan.obligations[0].disposition,
        ImpactDisposition::GraphClosure
    );
    let selected = targets(&plan.obligations[0]);
    assert!(selected.contains(&ScopeTarget::Target("src/api.py".into())));
    assert!(selected.contains(&ScopeTarget::File("src/api.py".into())));
    assert!(selected.contains(&ScopeTarget::File("src/consumer.py".into())));
    assert_eq!(
        plan.obligations[0].roots[0].graph,
        GraphCompleteness {
            base: GraphSideState::Complete,
            head: GraphSideState::Complete,
        }
    );
}

#[test]
fn unindexed_cross_root_dynamic_consumer_requires_widen_or_gap() {
    let repo = TestRepo::new();
    repo.write("src/api.py", "def value():\n    return 1\n");
    repo.write("outside/static_consumer.py", "from api import value\n");
    repo.write(
        "outside/dynamic_consumer.py",
        "import importlib\n\ndef load():\n    return importlib.import_module(\"api\")\n",
    );
    let base = repo.commit("base provider and dynamic consumer");
    repo.write("src/api.py", "def value():\n    return 2\n");
    let head = repo.commit("change provider");
    let diff = diff(&repo, &base, &head);
    let ledger = ledger_for(&diff, vec!["src/api.py".into()]);

    let mut whole_tree_scope = scope(
        ScopeGranularity::DependencyClosure,
        &["src"],
        WideningPermission::WholeTree,
    );
    whole_tree_scope.consumer_coverage_proof = ConsumerCoverageProof::Unproven;
    let whole_tree_scopes = [whole_tree_scope];
    let widened = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &whole_tree_scopes,
    });

    assert_eq!(
        widened.obligations[0].selection,
        ScopeSelection::Targets(vec![ScopeTarget::WholeTree])
    );
    assert_eq!(
        widened.obligations[0].roots[0].graph.base,
        GraphSideState::Complete
    );
    assert_eq!(
        widened.obligations[0].roots[0].graph.head,
        GraphSideState::Complete
    );
    assert!(matches!(
        &widened.obligations[0].roots[0].consumer_coverage,
        ConsumerCoverageState::Unproven { .. }
    ));
    for consumer in ["outside/static_consumer.py", "outside/dynamic_consumer.py"] {
        assert!(
            !widened.obligations[0].roots[0]
                .targets
                .contains(&consumer.to_string())
        );
    }

    let mut no_permission_scope = scope(
        ScopeGranularity::DependencyClosure,
        &["src"],
        WideningPermission::None,
    );
    no_permission_scope.consumer_coverage_proof = ConsumerCoverageProof::Unproven;
    let no_permission_scopes = [no_permission_scope];
    let gap = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &no_permission_scopes,
    });
    assert!(matches!(
        &gap.gaps[0].reason,
        GapReason::ConsumerCoverageUnproven { .. }
    ));
    assert!(matches!(
        &gap.obligations[0].selection,
        ScopeSelection::Original
    ));
}

#[test]
fn complete_graph_without_narrowing_proof_widens_or_gaps() {
    let repo = TestRepo::new();
    repo.write("src/api.py", "def value():\n    return 1\n");
    repo.write("src/consumer.py", "from api import value\n");
    let base = repo.commit("base API and consumer");
    repo.write("src/api.py", "def value():\n    return 2\n");
    let head = repo.commit("change API");
    let diff = diff(&repo, &base, &head);
    let ledger = ledger_for(&diff, vec!["src/api.py".into()]);

    let mut unproven = scope(
        ScopeGranularity::DependencyClosure,
        &["src"],
        WideningPermission::DeclaredRoot,
    );
    unproven.narrowing_proof = NarrowingProof::Unproven;
    let verifier_scopes = [unproven];
    let widened = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &verifier_scopes,
    });

    assert_eq!(
        widened.obligations[0].disposition,
        ImpactDisposition::Widened
    );
    let selected = targets(&widened.obligations[0]);
    assert!(selected.contains(&ScopeTarget::Root("src".into())));
    assert!(selected.contains(&ScopeTarget::Target("src/api.py".into())));
    assert_eq!(
        widened.obligations[0].roots[0].graph,
        GraphCompleteness {
            base: GraphSideState::Complete,
            head: GraphSideState::Complete,
        }
    );

    let mut no_permission = scope(
        ScopeGranularity::DependencyClosure,
        &["src"],
        WideningPermission::None,
    );
    no_permission.narrowing_proof = NarrowingProof::Unproven;
    let verifier_scopes = [no_permission];
    let gap = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &verifier_scopes,
    });
    assert_eq!(gap.obligations[0].disposition, ImpactDisposition::Gap);
    assert!(matches!(
        &gap.gaps[0].reason,
        GapReason::NarrowingUnproven { .. }
    ));
    assert!(matches!(
        &gap.obligations[0].selection,
        ScopeSelection::Original
    ));
}

#[test]
fn type_root_contract_is_never_trimmed_by_import_reachability() {
    let repo = TestRepo::new();
    repo.write("src/api.py", "def value():\n    return 1\n");
    repo.write("src/unrelated.py", "def helper():\n    return 2\n");
    let base = repo.commit("base root");
    repo.write("src/api.py", "def value():\n    return 3\n");
    let head = repo.commit("change one file");
    let diff = diff(&repo, &base, &head);
    let ledger = ledger_for(&diff, vec!["src/api.py".into()]);
    let verifier_scopes = [scope(
        ScopeGranularity::TypeRoot,
        &["src"],
        WideningPermission::None,
    )];

    let plan = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &verifier_scopes,
    });

    assert!(plan.gaps.is_empty());
    assert_eq!(plan.obligations[0].disposition, ImpactDisposition::TypeRoot);
    let selected = targets(&plan.obligations[0]);
    assert!(selected.contains(&ScopeTarget::Root("src".into())));
    assert!(selected.contains(&ScopeTarget::Target("src/api.py".into())));
    assert!(plan.obligations[0].roots.is_empty());
}

#[test]
fn missing_graph_widens_or_keeps_obligation_with_gap_by_permission() {
    let repo = TestRepo::new();
    repo.write("src/api.py", "def value():\n    return 1\n");
    let base = repo.commit("valid base");
    repo.write("src/broken.py", "def broken(:\n    pass\n");
    let head = repo.commit("malformed Python source");
    let diff = diff(&repo, &base, &head);
    let ledger = ledger_for(&diff, vec!["src/api.py".into()]);
    let widen_scopes = [scope(
        ScopeGranularity::DependencyClosure,
        &["src"],
        WideningPermission::DeclaredRoot,
    )];

    let widened = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &widen_scopes,
    });
    assert!(widened.gaps.is_empty());
    assert_eq!(
        widened.obligations[0].disposition,
        ImpactDisposition::Widened
    );
    let selected = targets(&widened.obligations[0]);
    assert!(selected.contains(&ScopeTarget::Root("src".into())));
    assert!(selected.contains(&ScopeTarget::Target("src/api.py".into())));
    assert!(matches!(
        &widened.obligations[0].roots[0].graph.head,
        GraphSideState::Failed { .. }
    ));

    let gap_scopes = [scope(
        ScopeGranularity::DependencyClosure,
        &["src"],
        WideningPermission::None,
    )];
    let gap = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &gap_scopes,
    });
    assert_eq!(gap.obligations[0].disposition, ImpactDisposition::Gap);
    assert!(matches!(
        &gap.obligations[0].selection,
        ScopeSelection::Original
    ));
    assert_eq!(
        gap.obligations[0].obligation.scope,
        ObligationScope::Targets(vec!["src/api.py".into()])
    );
    assert!(matches!(
        &gap.gaps[0].reason,
        GapReason::GraphIncomplete { .. }
    ));
    assert!(matches!(
        &gap.obligations[0].roots[0].disposition,
        RootDisposition::Gap { .. }
    ));
}

#[test]
fn rename_and_delete_use_both_tree_graphs_for_reverse_consumers() {
    let repo = TestRepo::new();
    repo.write("src/api.py", "def value():\n    return 1\n");
    repo.write("src/legacy.py", "from api import value\n");
    repo.write("src/gone.py", "def value():\n    return 2\n");
    repo.write("src/gone_consumer.py", "from gone import value\n");
    repo.write("src/client.py", "from new_api import value\n");
    let base = repo.commit("base import graph");
    repo.rename("src/api.py", "src/new_api.py");
    repo.remove("src/gone.py");
    let head = repo.commit("rename and delete modules");
    let diff = diff(&repo, &base, &head);
    assert!(
        diff.entries()
            .any(|entry| entry.status == ScopeStatus::Renamed)
    );
    assert!(
        diff.entries()
            .any(|entry| entry.status == ScopeStatus::Deleted)
    );
    let ledger = ledger_for(&diff, vec!["src/api.py".into(), "src/gone.py".into()]);
    let verifier_scopes = [scope(
        ScopeGranularity::DependencyClosure,
        &["src"],
        WideningPermission::None,
    )];

    let plan = derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: Some(&diff),
        repository: &repo.root,
        verifier_scopes: &verifier_scopes,
    });

    assert!(plan.gaps.is_empty());
    let selected = targets(&plan.obligations[0]);
    for path in [
        "src/api.py",
        "src/new_api.py",
        "src/gone.py",
        "src/legacy.py",
        "src/gone_consumer.py",
        "src/client.py",
    ] {
        assert!(
            selected.contains(&ScopeTarget::File(path.into())),
            "missing {path}"
        );
    }
    assert_eq!(
        plan.obligations[0].roots[0].graph.base,
        GraphSideState::Complete
    );
    assert_eq!(
        plan.obligations[0].roots[0].graph.head,
        GraphSideState::Complete
    );
}
