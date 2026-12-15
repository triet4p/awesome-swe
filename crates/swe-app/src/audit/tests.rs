use super::*;
use std::fs;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use swe_check::coupling::{CouplingOutcome, CouplingReport, CouplingUndefined};
use swe_check::edge_policy::EdgeGraph;
use swe_check::seam::change_surface::{ChangeSurfaceOutcome, ChangeSurfaceUndefined};
use swe_model::seam::Seam;
use swe_policy::scope::{ScopeManifest, plan_section_hash, seam_to_toml_string};
use swe_registry::VERIFIER_EDGE_POLICY;

use crate::scope::ScopeRequest;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestRepo {
    root: std::path::PathBuf,
}

impl TestRepo {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("aw-swe-audit-{}-{n}", std::process::id()));
        fs::create_dir_all(&root).expect("create repo");
        let repo = TestRepo { root };
        for args in [
            &["init", "-q", "--initial-branch=main", "."][..],
            &["config", "user.email", "t@example.com"][..],
            &["config", "user.name", "Test"][..],
            &["config", "commit.gpgsign", "false"][..],
            &["config", "core.autocrlf", "false"][..],
        ] {
            repo.git(args);
        }
        repo
    }

    fn git(&self, args: &[&str]) -> Vec<u8> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.root);
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            cmd.env_remove(name);
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .args(args);
        let out = cmd.output().expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn write(&self, path: &str, content: &str) {
        let dest = self.root.join(path);
        fs::create_dir_all(dest.parent().expect("parent")).expect("mkdir");
        fs::write(dest, content).expect("write file");
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        String::from_utf8_lossy(&self.git(&["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const PLAN: &str = "# Plan\n\n## Task scope\n\nDo the thing.\n";
const TASK: &str = "task-audit";
const UC: &str = "audit-fixture";
const MANIFEST_PATH: &str = ".swe/scope/task-audit.toml";
const SEAM_PATH: &str = ".swe/seams/audit-fixture.toml";

const PYTHON_POLICY: &str = r#"
[edge_policy.python]
import_root = "src"
boundaries = { alpha = ["a1"], beta = ["b1", "new"], gamma = ["g1"] }
allow = [["alpha", "alpha"], ["alpha", "beta"], ["beta", "beta"], ["gamma", "gamma"], ["gamma", "beta"]]
deny = []
"#;

fn dep002_record() -> String {
    format!(
        "id = \"DEP-002\"\nversion = 1\nkind = \"hard\"\nclaim = \"edge claim\"\ntrigger = [\"git\"]\n\
         applies = {{ include = [\"**\"], exclude = [] }}\nverifier = \"{VERIFIER_EDGE_POLICY}\"\npredicate = \"edge predicate\"\n\
         binding = {{ gate = \"CI\", required = true, severity = \"error\" }}\nprecedence = \"floor\"\n\
         verdict = \"code\"\nbypass = []\nfixtures = {{ red = \"fixtures/DEP-002/red\", green = \"fixtures/DEP-002/green\" }}\n\
         evidence = []\nstatus = \"active\"\nowner = \"aw-swe\"\n"
    )
}

fn manifest_text(base: &str) -> String {
    let manifest = ScopeManifest {
        task: TASK.into(),
        base: base.to_string(),
        created_at: "2026-01-02T03:04:05Z".into(),
        plan: "docs/plan.md".into(),
        section: "Task scope".into(),
        plan_hash: plan_section_hash(PLAN, "Task scope").expect("plan hash"),
        allow: vec![
            "src/**".into(),
            "docs/**".into(),
            MANIFEST_PATH.into(),
            SEAM_PATH.into(),
        ],
        forbid: vec!["src/restricted/**".into()],
        criteria: Vec::new(),
        uc: Some(UC.into()),
        extensions: Vec::new(),
    };
    manifest.to_toml_string().expect("manifest serializes")
}

fn seam_text() -> String {
    let seam = Seam {
        uc: UC.into(),
        allow: vec!["src/**".into(), ".swe/**".into(), "docs/**".into()],
        deny: Vec::new(),
        exclude: Vec::new(),
        derived_from: None,
    };
    seam_to_toml_string(&seam).expect("seam serializes")
}

/// Base (plan, bound python policy, sources), an approved commit
/// (manifest + seam), a low-coupling head, and a high-coupling
/// head whose changed-path set over the base is identical.
struct Fixture {
    repo: TestRepo,
    base: String,
    approved: String,
    low: String,
    high: String,
}

fn fixture() -> Fixture {
    let repo = TestRepo::new();
    repo.write("docs/plan.md", PLAN);
    repo.write("docs/old.md", "old\n");
    repo.write("rules/DEP-002.toml", &dep002_record());
    repo.write(".swe/policy.toml", PYTHON_POLICY);
    repo.write("src/a1.py", "value = 1\n");
    repo.write("src/b1.py", "value = 2\n");
    repo.write("src/g1.py", "import b1\nvalue = b1\n");
    let base = repo.commit("base");
    repo.write(MANIFEST_PATH, &manifest_text(&base));
    repo.write(SEAM_PATH, &seam_text());
    let approved = repo.commit("approved scope");
    repo.write("src/a1.py", "value = 10\n");
    repo.write("src/new.py", "value = 5\n");
    repo.git(&["mv", "docs/old.md", "docs/new.md"]);
    let low = repo.commit("low coupling head");
    repo.write("src/a1.py", "import b1\nvalue = b1\n");
    let high = repo.commit("high coupling head");
    Fixture {
        repo,
        base,
        approved,
        low,
        high,
    }
}

fn scope_request<'a>(approved: &'a str) -> ScopeRequest<'a> {
    ScopeRequest {
        task: TASK,
        scope_ref: approved,
    }
}

fn observed_python(outcome: &CouplingOutcome) -> &CouplingReport {
    match outcome {
        CouplingOutcome::Observed(report) => {
            assert_eq!(report.graph, EdgeGraph::Python);
            report
        }
        other => panic!("expected observed python coupling, got {other:?}"),
    }
}

#[test]
fn observed_coupling_and_change_surface_over_real_git() {
    let fx = fixture();
    let report = audit(
        &fx.repo.root,
        &fx.base,
        Some(&fx.low),
        Some(scope_request(&fx.approved)),
    )
    .expect("audit runs");
    assert_eq!(report.base_oid, fx.base);
    assert_eq!(report.head_oid, fx.low);
    assert_eq!(report.coupling.len(), 2);

    let python = observed_python(&report.coupling[0]);
    let module = |name: &str| {
        python
            .modules
            .iter()
            .find(|row| row.boundary == name)
            .unwrap_or_else(|| panic!("module {name}"))
    };
    // alpha is isolated at the low head: an observed zero, with
    // instability undefined because ca + ce is zero.
    let alpha = module("alpha");
    assert_eq!((alpha.ca, alpha.ce, alpha.fan_in), (0, 0, 0));
    assert_eq!(alpha.instability, None);
    let beta = module("beta");
    assert_eq!((beta.ca, beta.ce, beta.fan_in), (1, 0, 1));
    assert_eq!(beta.instability, Some(0.0));
    let gamma = module("gamma");
    assert_eq!((gamma.ca, gamma.ce, gamma.fan_in), (0, 1, 0));
    assert_eq!(gamma.instability, Some(1.0));
    assert_eq!(python.histogram.get(&0), Some(&3));
    assert_eq!(python.histogram.get(&1), Some(&1));
    assert_eq!(python.top.len(), 4);
    assert_eq!(python.top[0].file, "src/g1.py");
    assert_eq!(python.top[0].fan_out, 1);

    assert_eq!(
        report.coupling[1],
        CouplingOutcome::Undefined(CouplingUndefined::MissingBoundary {
            graph: EdgeGraph::Cargo,
        })
    );

    match &report.change_surface {
        ChangeSurfaceOutcome::Observed(surface) => {
            assert_eq!(surface.uc, UC);
            assert_eq!(surface.touched_count, 6);
            assert_eq!(surface.entry_count, 5);
            assert_eq!(surface.by_kind.added, 3);
            assert_eq!(surface.by_kind.modified, 1);
            assert_eq!(surface.by_kind.renamed, 1);
            assert_eq!(surface.by_kind.deleted, 0);
            assert_eq!(surface.inside_seam, 6);
            assert_eq!(surface.denied, 0);
            assert_eq!(surface.outside_seam, 0);
            assert_eq!(surface.excluded, 0);
            // Both ends of the rename are touched paths.
            assert!(surface.touched_paths.iter().any(|p| p == "docs/old.md"));
            assert!(surface.touched_paths.iter().any(|p| p == "docs/new.md"));
        }
        other => panic!("expected observed change surface, got {other:?}"),
    }
}

#[test]
fn coupling_increase_and_audit_leave_required_check_unchanged() {
    let fx = fixture();
    let request = scope_request(&fx.approved);
    let before = crate::check_with_scope(
        &fx.repo.root,
        &fx.base,
        Some(&fx.low),
        Some(ScopeRequest {
            task: TASK,
            scope_ref: request.scope_ref,
        }),
    );

    let low_report = audit(
        &fx.repo.root,
        &fx.base,
        Some(&fx.low),
        Some(ScopeRequest {
            task: TASK,
            scope_ref: request.scope_ref,
        }),
    )
    .expect("audit low");
    let high_report = audit(
        &fx.repo.root,
        &fx.base,
        Some(&fx.high),
        Some(ScopeRequest {
            task: TASK,
            scope_ref: request.scope_ref,
        }),
    )
    .expect("audit high");
    let low_alpha = observed_python(&low_report.coupling[0])
        .modules
        .iter()
        .find(|row| row.boundary == "alpha")
        .expect("alpha low")
        .clone();
    let high_alpha = observed_python(&high_report.coupling[0])
        .modules
        .iter()
        .find(|row| row.boundary == "alpha")
        .expect("alpha high")
        .clone();
    assert_eq!(low_alpha.ce, 0);
    assert_eq!(high_alpha.ce, 1);
    assert_eq!(high_alpha.instability, Some(1.0));

    // Same input, check before and after the audits: identical.
    let after = crate::check_with_scope(
        &fx.repo.root,
        &fx.base,
        Some(&fx.low),
        Some(ScopeRequest {
            task: TASK,
            scope_ref: request.scope_ref,
        }),
    );
    assert_eq!(before, after);

    // The high-coupling head touches the same path set over the
    // base, so the required verdict, findings, and counters are
    // the same even though the measured coupling rose.
    let high_check = crate::check_with_scope(
        &fx.repo.root,
        &fx.base,
        Some(&fx.high),
        Some(ScopeRequest {
            task: TASK,
            scope_ref: request.scope_ref,
        }),
    );
    assert_eq!(high_check.report.verdict(), before.report.verdict());
    assert_eq!(high_check.report.findings(), before.report.findings());
    assert_eq!(high_check.counters, before.counters);
}

#[test]
fn missing_facts_are_undefined_never_zero() {
    let repo = TestRepo::new();
    repo.write("src/x.py", "value = 1\n");
    let base = repo.commit("base");
    repo.write("src/x.py", "value = 2\n");
    repo.commit("head");

    let before = crate::check(&repo.root, &base, None);
    let report = audit(&repo.root, &base, None, None).expect("audit runs");
    assert_eq!(
        report.coupling[0],
        CouplingOutcome::Undefined(CouplingUndefined::MissingBoundary {
            graph: EdgeGraph::Python,
        })
    );
    assert_eq!(
        report.coupling[1],
        CouplingOutcome::Undefined(CouplingUndefined::MissingBoundary {
            graph: EdgeGraph::Cargo,
        })
    );
    assert_eq!(
        report.change_surface,
        ChangeSurfaceOutcome::Undefined(ChangeSurfaceUndefined::MissingUc)
    );
    let after = crate::check(&repo.root, &base, None);
    assert_eq!(before, after);
}

#[test]
fn observed_zero_change_surface_is_not_undefined() {
    let fx = fixture();
    let report = audit(
        &fx.repo.root,
        &fx.base,
        Some(&fx.base),
        Some(scope_request(&fx.approved)),
    )
    .expect("audit runs");
    match &report.change_surface {
        ChangeSurfaceOutcome::Observed(surface) => {
            assert_eq!(surface.touched_count, 0);
            assert_eq!(surface.entry_count, 0);
            assert!(surface.touched_paths.is_empty());
        }
        other => panic!("expected observed zero, got {other:?}"),
    }
}

#[test]
fn unresolvable_input_is_an_error_not_a_metric() {
    let fx = fixture();
    let err = audit(&fx.repo.root, "no-such-ref", None, None).expect_err("bad base");
    assert!(err.contains("cannot resolve base"), "{err}");

    // A changed base that is not the manifest base is rejected,
    // mirroring the scope contract, instead of measured.
    let err = audit(
        &fx.repo.root,
        &fx.approved,
        Some(&fx.low),
        Some(scope_request(&fx.approved)),
    )
    .expect_err("base mismatch");
    assert!(
        err.contains("does not match approved manifest base"),
        "{err}"
    );

    let err = audit(
        &fx.repo.root,
        &fx.base,
        Some(&fx.low),
        Some(ScopeRequest {
            task: "task-missing",
            scope_ref: &fx.approved,
        }),
    )
    .expect_err("missing manifest");
    assert!(err.contains("no approved scope manifest"), "{err}");
}
