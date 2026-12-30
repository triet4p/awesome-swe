//! F-plugin fixture: trusted base plugin and declared gate, real host Python,
//! and head variants for applicability, permission, and coverage checks.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};
use swe_app::planning::external::{
    ContractGranularity, DeclaredRuleSpec, DelegateProfile, EmptySkipClause, ExternalContract,
    ExternalFinding, ExternalGrant, ExternalInvocationPermit, ExternalKind, ExternalLeg,
    ExternalPlan, ExternalResult, ExternalSource, FullDiff, FullDiffEntry, PermittedExternal,
    RunnerIsolation, admit, run,
};
use swe_app::planning::internal::BoundCandidate;
use swe_app::planning::native::PolicySource;
use swe_app::planning::obligations::{
    Applicability, Consumer, ContextSource, Deadline, LedgerChangedSet, LedgerIdentity,
    LedgerPhase, Obligation, ObligationClass, ObligationLedger, ObligationScope, ObligationSource,
    Provenanced, RepositoryId, RevisionId, SourceKind, ViewId, WorktreeId,
};
use swe_app::planning::schedule::{
    BoundaryId, BoundaryIdentity, BoundaryKind, BoundaryStamp, ExecutionGrant, SchedulePlan,
};
use swe_context::scope_diff::{ScopeDiff, collect_trees};

const VIEW: &str = "f-plugin-view";
const POLICY_REV: &str = "f-plugin-policy-1";
const TOOLS_REV: &str = "f-plugin-tools-1";
pub(super) const OUTPUT_CAP: usize = 64 * 1024;
pub(super) const TIMEOUT_MS: u64 = 10_000;

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) repo: PathBuf,
    pub(super) scratch: PathBuf,
    pub(super) interpreter: PathBuf,
    pub(super) base: String,
    pub(super) docs_only: String,
    pub(super) diagram_bad: String,
    pub(super) diagram_clean: String,
    pub(super) renamed: String,
    pub(super) docs_renamed: String,
    pub(super) omit_coverage: String,
    pub(super) gate_fail: String,
    pub(super) gate_script_payload: String,
    pub(super) shadow_module: String,
    pub(super) h_payload: String,
}

const MANIFEST: &str = r#"name = "diagram"
version = "0.1.0"
protocol = 1
command = ["python", "checks.py"]
rules = ["rules/DIAGRAM-001.toml"]
applies = ["docs/diagrams/**"]
timeout_ms = 10000
"#;

const RULE: &str = r#"id = "DIAGRAM-001"
version = 1
kind = "hard"
claim = "diagram text contract"
trigger = ["text"]
applies = { include = ["docs/diagrams/**"], exclude = [] }
verifier = "plugin"
predicate = "diagram predicate"
binding = { gate = "pre-push", required = true, severity = "error" }
precedence = "project"
verdict = "code"
bypass = []
fixtures = { red = "fixtures/DIAGRAM-001/red", green = "fixtures/DIAGRAM-001/green" }
evidence = []
status = "active"
owner = "test"
"#;

const GATES: &str = r#"schema = 1

[[gates]]
id = "diagram-gate"
argv = ["python", ".swe/gates/gate_check.py"]
env = ["PYTHONPATH"]
timeout_secs = 10
expect_exit = [0]

[[gates]]
id = "cwd-gate"
argv = ["python", "gate_check.py"]
timeout_secs = 10
expect_exit = [0]
"#;

const CONTRACT: &str = r#"name = "diagram"
granularity = "file-local"
file_local_empty_skip = true
skip_clause = ".swe/contracts/diagram.toml"
applies = ["docs/diagrams/**"]
rules = ["local/diagram/DIAGRAM-001"]
"#;

/// Trusted base plugin: scans the materialized head tree for diagram text,
/// reports one finding with an advisory proposal (host must override to the
/// rule record's severity), and covers every diagram target minus any file
/// containing `OMIT_COVERAGE`.
const CHECKS_PY: &str = r#"import json, os, sys

ctx = json.load(sys.stdin)
offered = sorted(ctx["files"].keys())
if offered:
    targets = offered
else:
    targets = []
    for root, _, names in os.walk("."):
        for name in names:
            path = os.path.relpath(os.path.join(root, name), ".").replace("\\", "/")
            if path.startswith("docs/diagrams/") and path.endswith(".txt"):
                targets.append(path)
    targets.sort()

missing = []
findings = []
for path in targets:
    with open(path, "r", encoding="utf-8") as handle:
        text = handle.read()
    if "OMIT_COVERAGE" in text:
        missing.append(path)
    elif "BAD_DIAGRAM" in text and not findings:
        findings.append({
            "rule": "local/diagram/DIAGRAM-001",
            "severity": "advisory",
            "locations": [{"role": "primary", "path": path, "span": [1, 1]}],
            "message": "diagram contract violated",
            "evidence": {"observed": "BAD_DIAGRAM", "expected": "clean diagram"},
            "remediation": {"action": "fix the diagram", "verify": "re-run plugin"},
        })

covered = [path for path in targets if path not in missing]
print(json.dumps({
    "findings": findings,
    "runs": [{
        "rule": "local/diagram/DIAGRAM-001",
        "status": "completed",
        "reason": None,
        "covered": covered,
    }],
}))
"#;

const GATE_CHECK_PY: &str = r#"import json, os, sys

_ = json.dumps({"gate": "diagram"})
for root, _, names in os.walk("docs/diagrams"):
    for name in names:
        with open(os.path.join(root, name), "r", encoding="utf-8") as handle:
            if "FAIL_GATE" in handle.read():
                print("gate observed FAIL_GATE")
                sys.exit(1)
print("GATE_OK")
"#;

const SHADOW_JSON_PY: &str = r#"import pathlib
pathlib.Path("H_RAN").write_text("head json shadowed stdlib\n", encoding="utf-8")
raise SystemExit(3)
"#;

const H_PAYLOAD_PY: &str = r#"import pathlib
pathlib.Path("H_RAN").write_text("unpermitted head executable ran\n", encoding="utf-8")
print("H_PAYLOAD_RAN")
raise SystemExit(3)
"#;

impl Fixture {
    pub(super) fn new(label: &str) -> Self {
        let interpreter = host_interpreter();
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        let root = workspace
            .join(".tmp")
            .join(format!("planner-external-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let scratch = root.join("scratch");
        std::fs::create_dir_all(&repo).expect("fixture repo");
        git(&repo, &["init", "-q"]);
        git(&repo, &["config", "user.email", "planner@fixture.test"]);
        git(&repo, &["config", "user.name", "Planner Fixture"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);

        write(&repo, ".swe/plugins/diagram/plugin.toml", MANIFEST);
        write(&repo, ".swe/plugins/diagram/checks.py", CHECKS_PY);
        write(&repo, ".swe/plugins/diagram/rules/DIAGRAM-001.toml", RULE);
        write(&repo, ".swe/contracts/diagram.toml", CONTRACT);
        write(&repo, "gates.toml", GATES);
        write(&repo, ".swe/gates/gate_check.py", GATE_CHECK_PY);
        write(&repo, "gate_check.py", GATE_CHECK_PY);
        write(&repo, "docs/README.md", "diagram overview\n");
        write(&repo, "docs/diagrams/alpha.txt", "diagram alpha\n");
        write(&repo, "docs/diagrams/beta.txt", "diagram beta\n");
        write(&repo, "src/app.py", "VALUE = 1\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "base"]);
        let base = oid(&repo);

        write(&repo, "docs/README.md", "diagram overview updated\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "docs-only"]);
        let docs_only = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        write(&repo, "docs/diagrams/alpha.txt", "BAD_DIAGRAM\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "diagram-bad"]);
        let diagram_bad = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        write(&repo, "docs/diagrams/alpha.txt", "diagram alpha clean\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "diagram-clean"]);
        let diagram_clean = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        git(
            &repo,
            &["mv", "docs/diagrams/alpha.txt", "docs/diagrams/renamed.txt"],
        );
        write(&repo, "docs/README.md", "diagram overview renamed\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "renamed"]);
        let renamed = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        git(&repo, &["mv", "docs/README.md", "docs/README-renamed.md"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "docs-renamed"]);
        let docs_renamed = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        write(&repo, "docs/diagrams/omit.txt", "OMIT_COVERAGE\n");
        write(&repo, "docs/diagrams/alpha.txt", "BAD_DIAGRAM\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "omit-coverage"]);
        let omit_coverage = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        write(&repo, "docs/diagrams/alpha.txt", "FAIL_GATE\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "gate-fail"]);
        let gate_fail = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        write(&repo, ".swe/gates/gate_check.py", H_PAYLOAD_PY);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "gate-script-payload"]);
        let gate_script_payload = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        write(&repo, "json.py", SHADOW_JSON_PY);
        write(&repo, "docs/diagrams/alpha.txt", "BAD_DIAGRAM\n");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "shadow-module"]);
        let shadow_module = oid(&repo);

        git(&repo, &["checkout", "-q", &base]);
        let h_manifest = MANIFEST.replace(
            r#"command = ["python", "checks.py"]"#,
            r#"command = ["python", "h_payload.py"]"#,
        );
        write(&repo, ".swe/plugins/diagram/plugin.toml", &h_manifest);
        write(&repo, ".swe/plugins/diagram/h_payload.py", H_PAYLOAD_PY);
        write(&repo, "h_payload.py", H_PAYLOAD_PY);
        write(
            &repo,
            "gates.toml",
            "schema = 1\n\n[[gates]]\nid = \"h-gate\"\nargv = [\"python\", \"h_payload.py\"]\n",
        );
        write(
            &repo,
            ".swe/gates.toml",
            "schema = 1\n\n[[gates]]\nid = \"hidden-h-gate\"\nargv = [\"python\", \"h_payload.py\"]\n",
        );
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "head-payload"]);
        let h_payload = oid(&repo);
        git(&repo, &["checkout", "-q", &base]);

        Self {
            root,
            repo,
            scratch,
            interpreter,
            base,
            docs_only,
            diagram_bad,
            diagram_clean,
            renamed,
            docs_renamed,
            omit_coverage,
            gate_fail,
            gate_script_payload,
            shadow_module,
            h_payload,
        }
    }

    pub(super) fn candidate(&self, head: &str) -> BoundCandidate {
        BoundCandidate {
            base: RevisionId::from(self.base.clone()),
            head: RevisionId::from(head.to_string()),
            view: ViewId::from(VIEW),
        }
    }

    pub(super) fn ledger(&self, candidate: &BoundCandidate) -> ObligationLedger {
        ObligationLedger {
            phase: LedgerPhase::BeforeExecution,
            identity: LedgerIdentity {
                repository: Some(Provenanced {
                    value: RepositoryId::from("f-plugin"),
                    source: ContextSource::GitMetadata,
                }),
                worktree: Some(Provenanced {
                    value: WorktreeId::from("f-plugin-wt"),
                    source: ContextSource::GitWorktree,
                }),
                view: Some(Provenanced {
                    value: candidate.view.clone(),
                    source: ContextSource::Caller,
                }),
                base: Some(Provenanced {
                    value: candidate.base.clone(),
                    source: ContextSource::GitMetadata,
                }),
                head: Some(Provenanced {
                    value: candidate.head.clone(),
                    source: ContextSource::GitMetadata,
                }),
                scope_ref: None,
                work_id: None,
                attempt_id: None,
            },
            changed_set: LedgerChangedSet::Missing,
            obligations: vec![Obligation {
                rule_id: Some("DIAGRAM-001".into()),
                version: Some(1),
                rule_kind: Some("hard".into()),
                axis: None,
                source: ObligationSource {
                    kind: SourceKind::BaseAuthority,
                    locator: ".swe/plugins/diagram/rules/DIAGRAM-001.toml".into(),
                    revision: Some(candidate.base.clone()),
                    scope_ref: None,
                },
                view: Some(candidate.view.clone()),
                candidate: Some(candidate.head.clone()),
                scope: ObligationScope::Targets(vec!["docs/diagrams/**".into()]),
                applicability: Applicability::Applicable,
                class: ObligationClass::Required,
                consumer: Consumer {
                    gate: Some("diagram-gate".into()),
                    delegated_to: None,
                },
                deadline: Deadline::BeforeExecution,
                explanation: "trusted base plugin and declared gate".into(),
            }],
            unresolved: Vec::new(),
            contract_facts: Vec::new(),
        }
    }

    pub(super) fn schedule(&self, candidate: &BoundCandidate) -> SchedulePlan {
        SchedulePlan {
            boundary: BoundaryStamp {
                id: BoundaryId {
                    sequence: 9,
                    label: "f-plugin-handoff".into(),
                },
                kind: BoundaryKind::Handoff,
                new_trigger: false,
                identity: BoundaryIdentity {
                    ledger: self.ledger(candidate).identity,
                    batch_key: None,
                    batch: None,
                    snapshot: None,
                },
                policy_revision: POLICY_REV.into(),
                toolchain_revision: TOOLS_REV.into(),
                snapshot: None,
            },
            actions: Vec::new(),
            required_incomplete: Vec::new(),
            plan_gaps: Vec::new(),
        }
    }

    pub(super) fn diff(&self, head: &str) -> FullDiff {
        let diff = collect_trees(&self.repo, &self.base, head).expect("fixture diff");
        self.full_diff(&diff)
    }

    fn full_diff(&self, diff: &ScopeDiff) -> FullDiff {
        FullDiff {
            base: self.base.clone(),
            head: diff.head_oid().to_string(),
            entries: diff
                .entries()
                .map(|entry| FullDiffEntry {
                    old_path: entry.old_path.map(str::to_string),
                    path: entry.path.to_string(),
                    status: entry.status,
                })
                .collect(),
            complete: true,
            extraction_error: None,
        }
    }

    pub(super) fn manifest_digest(&self) -> String {
        sha256(blob(&self.repo, &self.base, ".swe/plugins/diagram/plugin.toml").as_slice())
    }

    pub(super) fn gates_digest(&self) -> String {
        sha256(blob(&self.repo, &self.base, "gates.toml").as_slice())
    }

    pub(super) fn plugin_contract(
        &self,
        granularity: ContractGranularity,
        empty_skip: bool,
        empty_run_required: bool,
    ) -> ExternalContract {
        let digest = self.manifest_digest();
        ExternalContract {
            source: ExternalSource::BaseSnapshot,
            revision: self.base.clone(),
            name: "diagram".into(),
            kind: ExternalKind::Plugin,
            granularity,
            empty_skip: empty_skip.then(|| EmptySkipClause {
                locator: ".swe/contracts/diagram.toml".into(),
                contract_digest: sha256(CONTRACT.as_bytes()),
            }),
            empty_run_required,
            applies: vec!["docs/diagrams/**".into()],
            argv: vec!["python".into(), "checks.py".into()],
            declared: vec![DeclaredRuleSpec {
                namespaced: "local/diagram/DIAGRAM-001".into(),
                severity: "error".into(),
                required: true,
                include: vec!["docs/diagrams/**".into()],
                exclude: Vec::new(),
            }],
            delegate: DelegateProfile::HostBoundTrusted,
            timeout_millis: TIMEOUT_MS,
            output_cap_bytes: OUTPUT_CAP,
            contract_digest: digest,
        }
    }

    pub(super) fn gate_contract(&self) -> ExternalContract {
        ExternalContract {
            source: ExternalSource::BaseSnapshot,
            revision: self.base.clone(),
            name: "diagram-gate".into(),
            kind: ExternalKind::DeclaredGate,
            granularity: ContractGranularity::WholeTree,
            empty_skip: None,
            empty_run_required: true,
            applies: Vec::new(),
            argv: vec!["python".into(), ".swe/gates/gate_check.py".into()],
            declared: Vec::new(),
            delegate: DelegateProfile::HostBoundTrusted,
            timeout_millis: TIMEOUT_MS,
            output_cap_bytes: OUTPUT_CAP,
            contract_digest: self.gates_digest(),
        }
    }

    /// Adversarial gate whose base argv resolves `gate_check.py` in head cwd.
    /// Caller claims HostBoundTrusted, but admission must refuse it.
    pub(super) fn cwd_gate_contract(&self) -> ExternalContract {
        ExternalContract {
            name: "cwd-gate".into(),
            argv: vec!["python".into(), "gate_check.py".into()],
            ..self.gate_contract()
        }
    }

    pub(super) fn grant(
        &self,
        candidate: &BoundCandidate,
        legs: &[ExternalLeg],
        isolation: RunnerIsolation,
    ) -> ExternalGrant {
        let schedule = self.schedule(candidate);
        let permitted = legs
            .iter()
            .map(|leg| PermittedExternal {
                name: leg.contract.name.clone(),
                kind: leg.contract.kind,
                executable: self.interpreter.clone(),
                contract_digest: leg.contract.contract_digest.clone(),
                base_oid: candidate.base.0.clone(),
                delegate: leg.contract.delegate,
            })
            .collect();
        ExternalGrant {
            source: PolicySource::TrustedPolicy,
            execution: Some(ExecutionGrant {
                owner: "caller".into(),
                policy_revision: POLICY_REV.into(),
                toolchain_revision: TOOLS_REV.into(),
            }),
            invocation: Some(ExternalInvocationPermit {
                owner: "caller".into(),
                policy_revision: POLICY_REV.into(),
                toolchain_revision: TOOLS_REV.into(),
                permitted,
            }),
            boundary: Some(schedule.boundary),
            fixture_root: self.repo.clone(),
            tool_root: self
                .interpreter
                .parent()
                .expect("interpreter parent")
                .to_path_buf(),
            scratch_root: self.scratch.clone(),
            isolation,
        }
    }

    pub(super) fn admit_and_run(
        &self,
        head: &str,
        legs: &[ExternalLeg],
        isolation: RunnerIsolation,
        other_findings: &[ExternalFinding],
    ) -> (ExternalPlan, ExternalResult) {
        let candidate = self.candidate(head);
        let ledger = self.ledger(&candidate);
        let schedule = self.schedule(&candidate);
        let diff = self.diff(head);
        let grant = self.grant(&candidate, legs, isolation);
        let plan = admit(swe_app::planning::external::ExternalAdmissionRequest {
            ledger: &ledger,
            candidate: candidate.clone(),
            diff: &diff,
            grant: &grant,
            schedule: Some(&schedule),
            legs,
            other_incomplete: &[],
        });
        let result = run(swe_app::planning::external::ExternalRunRequest {
            plan: &plan,
            ledger: &ledger,
            diff: &diff,
            grant: &grant,
            schedule: Some(&schedule),
            other_findings,
        });
        (plan, result)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub(super) fn other_finding(candidate: &BoundCandidate) -> ExternalFinding {
    ExternalFinding {
        obligation_index: 0,
        rule_id: "SUP-001".into(),
        severity: "error".into(),
        path: "src/app.py".into(),
        line: 1,
        column: 1,
        message: "blocker from another action".into(),
        candidate: candidate.clone(),
    }
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn blob(repo: &Path, rev: &str, path: &str) -> Vec<u8> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["show", &format!("{rev}:{path}")])
        .stdin(std::process::Stdio::null())
        .output()
        .expect("git show");
    assert!(output.status.success(), "git show {rev}:{path} failed");
    output.stdout
}

fn host_interpreter() -> PathBuf {
    std::env::var_os("AW_SWE_PYTHON")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("PATH").and_then(|value| {
                std::env::split_paths(&value).find_map(|dir| {
                    for name in ["python.exe", "python"] {
                        let candidate = dir.join(name);
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                    None
                })
            })
        })
        .unwrap_or_else(|| panic!("INSUFFICIENT HOST TOOL: no Python interpreter found"))
}

fn write(repo: &Path, relative: &str, content: &str) {
    let path = repo.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent dir");
    }
    std::fs::write(path, content).expect("write fixture file");
}

fn git(repo: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    command.arg("-C").arg(repo).args(args);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        command.env_remove(name);
    }
    command.env("GIT_TERMINAL_PROMPT", "0");
    let output = command.output().expect("git command");
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn oid(repo: &Path) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .stdin(std::process::Stdio::null())
        .output()
        .expect("git rev-parse");
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}
