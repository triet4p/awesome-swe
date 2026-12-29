//! F-api fixture and real host tool discovery for `planner_native` tests.

use std::path::{Path, PathBuf};
use std::process::Command;

use swe_adapter::bounded::BoundedPolicy;
use swe_adapter::python::{PYRIGHT_VERSION, PYTEST_VERSION, bounded};
use swe_adapter::ruff::RUFF_VERSION;
use swe_app::planning::internal::BoundCandidate;
use swe_app::planning::native::{
    ArgvBinding, ConfigBinding, CwdBinding, EnvBinding, NativeAdmissionRequest, NativeGrant,
    NativeInvocationPermit, NativeLeg, NativePlan, NativeResult, NativeSide, NativeTool,
    OutputBound, PolicySource, ToolPolicy, ToolSelection, VersionContract, admit, run,
};
use swe_app::planning::obligations::{
    Applicability, Consumer, ContextSource, Deadline, LedgerChangedSet, LedgerIdentity,
    LedgerPhase, Obligation, ObligationClass, ObligationLedger, ObligationScope, ObligationSource,
    Provenanced, RepositoryId, RevisionId, SourceKind, ViewId, WorktreeId,
};
use swe_app::planning::schedule::{
    BoundaryId, BoundaryIdentity, BoundaryKind, BoundaryStamp, ExecutionGrant, SchedulePlan,
};

pub(super) const POLICY_TIMEOUT_MS: u64 = 120_000;
pub(super) const OUTPUT_CAP: usize = 64 * 1024;
const VIEW: &str = "f-api-view";

pub(super) struct RealTools {
    pub(super) ruff_dir: PathBuf,
    pub(super) ruff_version: String,
    pub(super) pyright_dir: PathBuf,
    pub(super) pyright_version: String,
    pub(super) interpreter: PathBuf,
    pub(super) pytest_version: String,
    pub(super) tool_root: PathBuf,
}

fn bounded_policy() -> BoundedPolicy {
    BoundedPolicy {
        timeout: std::time::Duration::from_millis(POLICY_TIMEOUT_MS),
        output_cap_bytes: OUTPUT_CAP,
    }
}

fn path_entries() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default()
}

pub(super) fn real_tools() -> RealTools {
    let entries = path_entries();
    let policy = bounded_policy();
    let probed_ruff = bounded::probe_ruff(&entries, RUFF_VERSION, &policy).unwrap_or_else(|err| {
        panic!(
            "INSUFFICIENT HOST TOOL: real Ruff {RUFF_VERSION} unavailable: {}",
            err.reason
        )
    });
    let probed_pyright =
        bounded::probe_pyright(&entries, PYRIGHT_VERSION, &policy).unwrap_or_else(|err| {
            panic!(
                "INSUFFICIENT HOST TOOL: real Pyright {PYRIGHT_VERSION} unavailable: {}",
                err.reason
            )
        });
    let interpreter = std::env::var_os("AW_SWE_PYTHON")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            entries.iter().find_map(|dir| {
                for name in ["python.exe", "python"] {
                    let candidate = dir.join(name);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
                None
            })
        })
        .unwrap_or_else(|| {
            panic!("INSUFFICIENT HOST TOOL: no runner-provided Python interpreter found")
        });
    let probe_staging =
        std::env::temp_dir().join(format!("aw-swe-native-probe-{}", std::process::id()));
    let pytest_version =
        bounded::probe_collection(&interpreter, &probe_staging, PYTEST_VERSION, &policy)
            .unwrap_or_else(|err| {
                panic!(
                    "INSUFFICIENT HOST TOOL: real pytest {PYTEST_VERSION} unavailable: {}",
                    err.reason
                )
            });
    let _ = std::fs::remove_dir_all(&probe_staging);
    let ruff_dir = probed_ruff.executable.parent().unwrap().to_path_buf();
    let pyright_dir = probed_pyright.executable.parent().unwrap().to_path_buf();
    let python_dir = interpreter.parent().unwrap().to_path_buf();
    let tool_root = common_root(&[&ruff_dir, &pyright_dir, &python_dir]);
    eprintln!(
        "REAL TOOLS: ruff={} ({}) pyright={} ({}) pytest={} interpreter={}",
        probed_ruff.version,
        probed_ruff.executable.display(),
        probed_pyright.version,
        probed_pyright.executable.display(),
        pytest_version,
        interpreter.display(),
    );
    RealTools {
        ruff_dir,
        ruff_version: probed_ruff.version,
        pyright_dir,
        pyright_version: probed_pyright.version,
        interpreter,
        pytest_version,
        tool_root,
    }
}

fn common_root(paths: &[&Path]) -> PathBuf {
    let mut root = PathBuf::new();
    let components: Vec<Vec<String>> = paths
        .iter()
        .map(|path| {
            path.components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    let shortest = components.iter().map(Vec::len).min().unwrap_or(0);
    for depth in 0..shortest {
        let candidate = &components[0][depth];
        if components.iter().all(|parts| &parts[depth] == candidate) {
            root.push(candidate);
        } else {
            break;
        }
    }
    root
}

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) repo: PathBuf,
    pub(super) scratch: PathBuf,
    pub(super) base: String,
    pub(super) broken: String,
    pub(super) fixed: String,
    pub(super) graph_broken: String,
}

impl Fixture {
    pub(super) fn new(label: &str) -> Self {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        let root = workspace
            .join(".tmp")
            .join(format!("planner-native-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let scratch = root.join("scratch");
        std::fs::create_dir_all(&repo).expect("fixture repo");
        git(&repo, &["init", "-q"]);
        git(&repo, &["config", "user.email", "planner@fixture.test"]);
        git(&repo, &["config", "user.name", "Planner Fixture"]);

        std::fs::create_dir_all(repo.join("docs")).expect("docs dir");
        std::fs::create_dir_all(repo.join("pkg")).expect("pkg dir");
        let provider_base = "def get() -> int:\n    return 1\n";
        let provider_broken = "import os\n\n\ndef get() -> str:\n    return \"1\"\n";
        let provider_fixed = "def get() -> str:\n    return \"1\"\n";
        let consumer_base = "from .provider import get\n\n\ndef total() -> int:\n    value: int = get()\n    return value + 1\n";
        let consumer_fixed = "from .provider import get\n\n\ndef total() -> int:\n    value: int = int(get())\n    return value + 1\n";
        let doctest = ">>> 1 + 1\n2\n";

        write(&repo, "pkg/__init__.py", "");
        write(&repo, "pkg/provider.py", provider_base);
        write(&repo, "pkg/consumer.py", consumer_base);
        write(&repo, "docs/doctest.txt", doctest);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "base"]);
        let base = oid(&repo);

        write(&repo, "pkg/provider.py", provider_broken);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "head-broken"]);
        let broken = oid(&repo);

        write(&repo, "pkg/provider.py", provider_fixed);
        write(&repo, "pkg/consumer.py", consumer_fixed);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "head-fixed"]);
        let fixed = oid(&repo);
        git(&repo, &["checkout", "-q", &broken]);
        write(&repo, "pkg/broken_syntax.py", "def broken(:\n");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "head-graph-broken"]);
        let graph_broken = oid(&repo);
        git(&repo, &["checkout", "-q", &broken]);

        Self {
            root,
            repo,
            scratch,
            base,
            broken,
            fixed,
            graph_broken,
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
                    value: RepositoryId::from("f-api"),
                    source: ContextSource::GitMetadata,
                }),
                worktree: Some(Provenanced {
                    value: WorktreeId::from("f-api-wt"),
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
                rule_id: Some("PYRIGHT-STRICT".into()),
                version: Some(1),
                rule_kind: Some("typecheck".into()),
                axis: None,
                source: ObligationSource {
                    kind: SourceKind::BaseAuthority,
                    locator: "policy/python.toml".into(),
                    revision: Some(candidate.base.clone()),
                    scope_ref: None,
                },
                view: Some(candidate.view.clone()),
                candidate: Some(candidate.head.clone()),
                scope: ObligationScope::Targets(vec!["pkg/provider.py".into()]),
                applicability: Applicability::Applicable,
                class: ObligationClass::Required,
                consumer: Consumer {
                    gate: Some("aw-swe-gate".into()),
                    delegated_to: None,
                },
                deadline: Deadline::BeforeExecution,
                explanation: "full type-root check from trusted policy".into(),
            }],
            unresolved: Vec::new(),
            contract_facts: Vec::new(),
        }
    }

    pub(super) fn grant(&self, tools: &RealTools, candidate: &BoundCandidate) -> NativeGrant {
        let schedule = self.schedule(candidate);
        NativeGrant {
            source: PolicySource::TrustedPolicy,
            execution: Some(ExecutionGrant {
                owner: "caller".into(),
                policy_revision: "f-api-policy-1".into(),
                toolchain_revision: "f-api-tools-1".into(),
            }),
            invocation: Some(NativeInvocationPermit {
                owner: "caller".into(),
                policy_revision: "f-api-policy-1".into(),
                toolchain_revision: "f-api-tools-1".into(),
                permitted_tools: vec![
                    NativeTool::RuffLintFormat,
                    NativeTool::PyrightTyped,
                    NativeTool::PytestTextCollection,
                ],
            }),
            boundary: Some(schedule.boundary),
            cwd: self.repo.clone(),
            tool_root: tools.tool_root.clone(),
            scratch_root: self.scratch.clone(),
        }
    }

    pub(super) fn schedule(&self, candidate: &BoundCandidate) -> SchedulePlan {
        SchedulePlan {
            boundary: BoundaryStamp {
                id: BoundaryId {
                    sequence: 7,
                    label: "f-api-handoff".into(),
                },
                kind: BoundaryKind::Handoff,
                new_trigger: false,
                identity: BoundaryIdentity {
                    ledger: self.ledger(candidate).identity,
                    batch_key: None,
                    batch: None,
                    snapshot: None,
                },
                policy_revision: "f-api-policy-1".into(),
                toolchain_revision: "f-api-tools-1".into(),
                snapshot: None,
            },
            actions: Vec::new(),
            required_incomplete: Vec::new(),
            plan_gaps: Vec::new(),
        }
    }

    fn policy(&self, tools: &RealTools, tool: NativeTool) -> ToolPolicy {
        ToolPolicy {
            source: PolicySource::TrustedPolicy,
            tool,
            selection: match tool {
                NativeTool::PytestTextCollection => {
                    ToolSelection::Interpreter(tools.interpreter.clone())
                }
                NativeTool::RuffLintFormat => {
                    ToolSelection::OrderedPath(vec![tools.ruff_dir.clone()])
                }
                NativeTool::PyrightTyped => {
                    ToolSelection::OrderedPath(vec![tools.pyright_dir.clone()])
                }
            },
            version: match tool {
                NativeTool::RuffLintFormat => VersionContract::Minimum(RUFF_VERSION.into()),
                NativeTool::PyrightTyped => VersionContract::Exact(tools.pyright_version.clone()),
                NativeTool::PytestTextCollection => {
                    VersionContract::Exact(tools.pytest_version.clone())
                }
            },
            config: ConfigBinding::AdapterIsolated,
            env: EnvBinding::AdapterScrubbed,
            cwd: CwdBinding::SnapshotRoot,
            argv: ArgvBinding::AdapterFixed,
            output_bound: OutputBound {
                timeout_millis: POLICY_TIMEOUT_MS,
                max_output_bytes: OUTPUT_CAP,
            },
        }
    }

    pub(super) fn leg(&self, tools: &RealTools, tool: NativeTool) -> NativeLeg {
        NativeLeg {
            obligation_index: 0,
            tool,
            side: NativeSide::Head,
            policy: self.policy(tools, tool),
            requested: match tool {
                NativeTool::RuffLintFormat => {
                    vec!["pkg/provider.py".into(), "pkg/consumer.py".into()]
                }
                NativeTool::PytestTextCollection => {
                    vec!["docs/doctest.txt".into(), "pkg/provider.py".into()]
                }
                NativeTool::PyrightTyped => Vec::new(),
            },
            type_root: (tool == NativeTool::PyrightTyped).then(|| "pkg".into()),
        }
    }

    pub(super) fn admit_and_run(
        &self,
        _tools: &RealTools,
        candidate: &BoundCandidate,
        grant: &NativeGrant,
        legs: &[NativeLeg],
    ) -> (NativePlan, NativeResult) {
        let ledger = self.ledger(candidate);
        let schedule = self.schedule(candidate);
        let plan = admit(NativeAdmissionRequest {
            ledger: &ledger,
            candidate: candidate.clone(),
            grant,
            schedule: Some(&schedule),
            legs,
            other_incomplete: &[],
        });
        let result = run(swe_app::planning::native::NativeRunRequest {
            plan: &plan,
            ledger: &ledger,
            grant,
            schedule: Some(&schedule),
        });
        (plan, result)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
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
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .stdin(std::process::Stdio::null());
    let output = command.output().expect("git rev-parse");
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

pub(super) fn observation<'a>(
    result: &'a NativeResult,
    tool: NativeTool,
) -> &'a swe_app::planning::native::NativeObservation {
    result
        .observations
        .iter()
        .find(|entry| entry.tool == tool)
        .unwrap_or_else(|| {
            panic!(
                "missing observation for {tool:?}: {:?}",
                result.observations
            )
        })
}
