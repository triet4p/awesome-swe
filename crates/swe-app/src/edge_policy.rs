//! Declared-edge parts merged into the protected-inputs verdict.
//!
//! Topology and the `DEP-002` binding are bound from the base tree
//! (see `base_bindings`); the graphs themselves are built only from
//! the head tree. An absent `[edge_policy]` section adds no run and
//! leaves the legacy protected check untouched. A declared section
//! whose binding or graph cannot be loaded is a failed required
//! run, never a pass and never a fallback to head, worktree, or
//! embedded bytes: approval of protected-input drift can only
//! downgrade `CFG-001`, it never waives a `DEP-002` finding. Every
//! indexed node must classify into exactly one declared boundary,
//! including nodes with no edges, before any edge is judged.

use std::path::Path;

use swe_check::edge_policy::{
    EdgeDeclaration, EdgeGraph, EdgePolicyBinding, EdgePolicyError as CheckEdgeError,
    EdgePolicyView, evaluate_edges,
};
use swe_context::cargo_graph::{self, CargoGraph};
use swe_context::python::{self as python_graph, ImportGraph, ImportGraphError};
use swe_model::{Finding, Run, RunStatus};
use swe_policy::edge_policy::{
    CargoEdgePolicy, EdgePolicyError as PolicyEdgeError, PythonEdgePolicy,
};

use crate::base_bindings;

/// Rule identifier stamped on declared-edge findings.
pub(crate) const EDGE_RULE_ID: &str = "DEP-002";
/// Tool name of the Python edge-policy required run.
pub(crate) const PYTHON_TOOL: &str = "edge-policy/python";
/// Tool name of the Cargo edge-policy required run.
pub(crate) const CARGO_TOOL: &str = "edge-policy/cargo";

type PolicyResult<T> = Result<T, CheckEdgeError>;

fn map_classify_error(graph: EdgeGraph, node: &str, err: PolicyEdgeError) -> CheckEdgeError {
    match err {
        PolicyEdgeError::UnclassifiedNode(_, found) => {
            CheckEdgeError::UnclassifiedNode { graph, node: found }
        }
        PolicyEdgeError::AmbiguousNode(_, found, boundaries) => CheckEdgeError::AmbiguousNode {
            graph,
            node: found,
            boundaries,
        },
        other => {
            let message = other.to_string();
            let prefix = format!("[edge_policy.{}] bad node {node:?}: ", graph.as_str());
            CheckEdgeError::InvalidNode {
                graph,
                node: node.to_string(),
                reason: message
                    .strip_prefix(&prefix)
                    .unwrap_or(&message)
                    .to_string(),
            }
        }
    }
}

macro_rules! policy_view {
    ($name:ident, $policy:ty, $graph:expr) => {
        pub(crate) struct $name<'a> {
            pub(crate) policy: &'a $policy,
        }
        impl EdgePolicyView for $name<'_> {
            fn graph(&self) -> EdgeGraph {
                $graph
            }
            fn classify(&self, node: &str) -> PolicyResult<&str> {
                self.policy
                    .classify(node)
                    .map_err(|err| map_classify_error($graph, node, err))
            }
            fn is_allowed(&self, from_boundary: &str, to_boundary: &str) -> bool {
                self.policy
                    .allow
                    .iter()
                    .any(|(from, to)| from == from_boundary && to == to_boundary)
            }
            fn is_denied(&self, from_boundary: &str, to_boundary: &str) -> bool {
                self.policy
                    .deny
                    .iter()
                    .any(|(from, to)| from == from_boundary && to == to_boundary)
            }
        }
    };
}

policy_view!(PythonView, PythonEdgePolicy, EdgeGraph::Python);
policy_view!(CargoView, CargoEdgePolicy, EdgeGraph::Cargo);
/// Declaration, binding, and topology resolved from base.
#[derive(Debug, Clone)]
pub(crate) struct PreparedEdgePolicy {
    pub policy: swe_policy::edge_policy::EdgePolicy,
    pub binding: crate::BindingInfo,
}

/// Outcome of loading the edge-policy binding at the base.
#[derive(Debug, Clone)]
pub(crate) enum EdgeGate {
    /// No declaration at the base: plain protected check, unchanged.
    Disabled,
    /// Declaration and binding loaded from the base.
    Bound(Box<PreparedEdgePolicy>),
    /// Declared but unloadable: failed required runs for every
    /// requested graph, with reason. A malformed declaration names
    /// no graph reliably, so both graphs are reported failed.
    Failed {
        reason: String,
        graphs: Vec<swe_policy::edge_policy::EdgeGraph>,
    },
}

fn requested_graphs(
    policy: &swe_policy::edge_policy::EdgePolicy,
) -> Vec<swe_policy::edge_policy::EdgeGraph> {
    let mut graphs = Vec::new();
    if policy.python.is_some() {
        graphs.push(swe_policy::edge_policy::EdgeGraph::Python);
    }
    if policy.cargo.is_some() {
        graphs.push(swe_policy::edge_policy::EdgeGraph::Cargo);
    }
    graphs
}

/// Resolve the edge-policy gate at `base_oid` from base-tree bytes only.
pub(crate) fn load_gate(dir: &Path, base_oid: &str) -> EdgeGate {
    let policy = match base_bindings::load_edge_policy_declaration(dir, base_oid) {
        Ok(Some(policy)) => policy,
        Ok(None) => return EdgeGate::Disabled,
        Err(err) => {
            return EdgeGate::Failed {
                reason: format!(
                    "cannot load the edge policy declaration at base {base_oid}: {err}"
                ),
                graphs: vec![
                    swe_policy::edge_policy::EdgeGraph::Python,
                    swe_policy::edge_policy::EdgeGraph::Cargo,
                ],
            };
        }
    };
    match base_bindings::load_edge_policy_binding(dir, base_oid) {
        Ok(binding) => EdgeGate::Bound(Box::new(PreparedEdgePolicy { policy, binding })),
        Err(err) => EdgeGate::Failed {
            reason: format!("cannot load the DEP-002 binding at base {base_oid}: {err}"),
            graphs: requested_graphs(&policy),
        },
    }
}

/// One edge-policy evaluation mapped into report vocabulary.
#[derive(Debug, Clone, Default)]
pub(crate) struct EdgeParts {
    pub findings: Vec<Finding>,
    pub runs: Vec<Run>,
    pub reason: Option<String>,
}

fn tool_for(graph: swe_policy::edge_policy::EdgeGraph) -> &'static str {
    match graph {
        swe_policy::edge_policy::EdgeGraph::Python => PYTHON_TOOL,
        swe_policy::edge_policy::EdgeGraph::Cargo => CARGO_TOOL,
    }
}

fn failed_run(tool: &str, requested: Vec<String>, reason: String) -> Run {
    Run {
        tool: tool.to_string(),
        required: true,
        status: RunStatus::Failed,
        rules: vec![EDGE_RULE_ID.to_string()],
        requested,
        reason: Some(reason),
        ..Default::default()
    }
}

fn completed_run(tool: &str, paths: Vec<String>) -> Run {
    Run {
        tool: tool.to_string(),
        required: true,
        status: RunStatus::Completed,
        rules: vec![EDGE_RULE_ID.to_string()],
        targets: paths.clone(),
        requested: paths,
        ..Default::default()
    }
}

/// Parts for an unloadable binding: one failed required run per
/// requested graph, claiming no checked targets.
pub(crate) fn binding_failure_parts(
    reason: &str,
    graphs: &[swe_policy::edge_policy::EdgeGraph],
) -> EdgeParts {
    EdgeParts {
        findings: Vec::new(),
        runs: graphs
            .iter()
            .map(|graph| failed_run(tool_for(*graph), Vec::new(), reason.to_string()))
            .collect(),
        reason: Some(reason.to_string()),
    }
}

/// Judge `declarations` over `view`, first classifying every node in
/// `nodes`. A classification or evaluation refusal is a failed leg
/// whose requested paths stay recorded while no target is claimed
/// checked; measured findings from other legs are kept by the caller.
fn judge_leg<V: EdgePolicyView + ?Sized>(
    tool: &str,
    paths: Vec<String>,
    nodes: &[String],
    declarations: &[EdgeDeclaration<'_>],
    view: &V,
    prepared: &PreparedEdgePolicy,
) -> (Vec<Finding>, Run, Option<String>) {
    let fail = |detail: String| {
        let run = failed_run(tool, paths.clone(), detail.clone());
        (Vec::new(), run, Some(detail))
    };
    for node in nodes {
        if let Err(err) = view.classify(node) {
            return fail(format!("edge policy incomplete: {err}"));
        }
    }
    let binding = EdgePolicyBinding {
        rule_id: &prepared.binding.rule_id,
        severity: &prepared.binding.severity,
    };
    match evaluate_edges(declarations, view, &binding) {
        Ok(found) => {
            let findings = found
                .into_iter()
                .map(|finding| Finding {
                    rule_id: finding.rule_id,
                    severity: finding.severity,
                    path: finding.path,
                    line: finding.line,
                    column: finding.column,
                    message: finding.message,
                })
                .collect();
            (findings, completed_run(tool, paths), None)
        }
        Err(err) => fail(format!("edge policy incomplete: {err}")),
    }
}

fn python_error_path(err: &ImportGraphError) -> Option<String> {
    match err {
        ImportGraphError::NonRegularFile { path, .. }
        | ImportGraphError::InvalidEncoding { path }
        | ImportGraphError::Parse { path, .. }
        | ImportGraphError::UnsupportedLayout { path, .. }
        | ImportGraphError::UnresolvableRelativeImport { path, .. } => Some(path.clone()),
        ImportGraphError::InvalidImportRoot { root, .. } => Some(root.clone()),
        ImportGraphError::Git(_) => None,
    }
}

fn python_leg(
    cwd: &Path,
    head_oid: &str,
    py: &PythonEdgePolicy,
    prepared: &PreparedEdgePolicy,
    shared_head: Option<&Result<ImportGraph, ImportGraphError>>,
) -> (Vec<Finding>, Run, Option<String>) {
    let fail_graph = |err: &ImportGraphError| {
        let detail = format!("python import graph incomplete: {err}");
        let requested = vec![
            python_error_path(err)
                .filter(|path| !path.is_empty())
                .unwrap_or_else(|| py.import_root.clone()),
        ];
        let run = failed_run(PYTHON_TOOL, requested, detail.clone());
        (Vec::new(), run, Some(detail))
    };
    let built;
    let graph = match shared_head {
        Some(Ok(graph)) => graph,
        Some(Err(err)) => return fail_graph(err),
        None => {
            built = python_graph::build_graph_at_oid(cwd, head_oid, &py.import_root);
            match &built {
                Ok(graph) => graph,
                Err(err) => return fail_graph(err),
            }
        }
    };
    let mut paths: Vec<String> = graph.modules.values().cloned().collect();
    paths.sort();
    paths.dedup();
    let nodes: Vec<String> = graph.modules.keys().cloned().collect();
    let declarations: Vec<EdgeDeclaration<'_>> = graph
        .edges
        .iter()
        .map(|edge| EdgeDeclaration {
            from: &edge.from,
            to: &edge.to,
            path: &edge.path,
            line: edge.span.start_line,
            column: edge.span.start_column,
            end_line: edge.span.end_line,
            end_column: edge.span.end_column,
        })
        .collect();
    let view = PythonView { policy: py };
    judge_leg(PYTHON_TOOL, paths, &nodes, &declarations, &view, prepared)
}

fn cargo_leg(
    cwd: &Path,
    head_oid: &str,
    policy: &CargoEdgePolicy,
    prepared: &PreparedEdgePolicy,
) -> (Vec<Finding>, Run, Option<String>) {
    let graph: CargoGraph = match cargo_graph::build_graph_at_oid(cwd, head_oid) {
        Ok(graph) => graph,
        Err(err) => {
            let detail = format!("cargo dependency graph incomplete: {err}");
            let path = cargo_graph::ROOT_MANIFEST.to_string();
            let run = failed_run(CARGO_TOOL, vec![path], detail.clone());
            return (Vec::new(), run, Some(detail));
        }
    };
    let nodes: Vec<String> = graph.nodes.keys().cloned().collect();
    let mut paths = nodes.clone();
    paths.push(cargo_graph::ROOT_MANIFEST.to_string());
    paths.sort();
    paths.dedup();
    let declarations: Vec<EdgeDeclaration<'_>> = graph
        .edges
        .iter()
        .map(|edge| EdgeDeclaration {
            from: &edge.from,
            to: &edge.to,
            path: &edge.path,
            line: edge.span.start_line,
            column: edge.span.start_column,
            end_line: edge.span.end_line,
            end_column: edge.span.end_column,
        })
        .collect();
    let view = CargoView { policy };
    judge_leg(CARGO_TOOL, paths, &nodes, &declarations, &view, prepared)
}

/// Whether two declared Python roots name the same head scope, so
/// one built head graph may serve both the cycle ratchet and the
/// edge predicate. Roots are compared after the graph builder's
/// trailing-slash normalization; different roots stay separate.
pub(crate) fn same_import_root(left: &str, right: &str) -> bool {
    left.trim_end_matches('/') == right.trim_end_matches('/')
}

/// Run every declared edge leg once over the head tree. `shared_head`
/// is the caller's `(head, root)` graph when a Python floor leg over
/// the same root already built it; otherwise each leg builds its own.
pub(crate) fn run_prepared(
    cwd: &Path,
    head_oid: &str,
    prepared: &PreparedEdgePolicy,
    shared_head: Option<&Result<ImportGraph, ImportGraphError>>,
) -> EdgeParts {
    let mut findings: Vec<Finding> = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();
    if let Some(py) = &prepared.policy.python {
        let (found, run, why) = python_leg(cwd, head_oid, py, prepared, shared_head);
        findings.extend(found);
        runs.push(run);
        reasons.extend(why);
    }
    if let Some(ca) = &prepared.policy.cargo {
        let (found, run, why) = cargo_leg(cwd, head_oid, ca, prepared);
        findings.extend(found);
        runs.push(run);
        reasons.extend(why);
    }
    EdgeParts {
        findings,
        runs,
        reason: (!reasons.is_empty()).then(|| reasons.join("; ")),
    }
}

/// Build the shared `(head, root)` graph once when a bound Python
/// floor and a bound Python edge policy declared the same root.
/// Any other pairing builds separately per leg.
pub(crate) fn shared_head_graph(
    cwd: &Path,
    head_oid: &str,
    floor_gate: &crate::python_floor::FloorGate,
    edge_gate: &EdgeGate,
) -> Option<Result<ImportGraph, ImportGraphError>> {
    let floor = match floor_gate {
        crate::python_floor::FloorGate::Bound(prepared) => prepared,
        _ => return None,
    };
    let edge = match edge_gate {
        EdgeGate::Bound(prepared) => prepared,
        _ => return None,
    };
    match &edge.policy.python {
        Some(py) if same_import_root(&py.import_root, &floor.floor.import_root) => Some(
            python_graph::build_graph_at_oid(cwd, head_oid, &py.import_root),
        ),
        _ => None,
    }
}

/// Merge the gated edge parts into one protected report. A
/// disabled gate leaves the report untouched; a failed gate adds
/// failed required runs; a bound gate runs its declared legs.
pub(crate) fn apply_edge(
    report: swe_model::Report,
    gate: &EdgeGate,
    cwd: &Path,
    head_oid: &str,
    shared_head: Option<&Result<ImportGraph, ImportGraphError>>,
) -> swe_model::Report {
    let parts = match gate {
        EdgeGate::Disabled => return report,
        EdgeGate::Failed { reason, graphs } => binding_failure_parts(reason, graphs),
        EdgeGate::Bound(prepared) => run_prepared(cwd, head_oid, prepared, shared_head),
    };
    let reasons: Vec<String> = parts.reason.iter().cloned().collect();
    report.merge_parts(parts.findings, parts.runs, &reasons)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};

    use swe_model::Verdict;
    use swe_registry::{
        VERIFIER_BUDGET, VERIFIER_EDGE_POLICY, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION,
    };

    use crate::protected_inputs::{ReviewInput, check_protected};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("aw-swe-edge-{}-{n}", std::process::id()));
            fs::create_dir_all(&root).expect("create repo");
            let repo = TestRepo { root };
            let calls: [&[&str]; 5] = [
                &["init", "-q", "--initial-branch=main", "."],
                &["config", "user.email", "t@example.com"],
                &["config", "user.name", "Test"],
                &["config", "commit.gpgsign", "false"],
                &["config", "core.autocrlf", "false"],
            ];
            for args in calls {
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
            assert!(out.status.success(), "git {args:?} failed");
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

    fn record(id: &str, verifier: &str, kind: &str) -> String {
        let (gate, required, severity, precedence) = match kind {
            "advisory" => ("fast", false, "advisory", "default"),
            _ => ("CI", true, "error", "floor"),
        };
        format!(
            "id = \"{id}\"\nversion = 1\nkind = \"{kind}\"\nclaim = \"{id} claim\"\ntrigger = [\"git\"]\n\
             applies = {{ include = [\"**\"], exclude = [] }}\nverifier = \"{verifier}\"\npredicate = \"{id} predicate\"\n\
             binding = {{ gate = \"{gate}\", required = {required}, severity = \"{severity}\" }}\nprecedence = \"{precedence}\"\n\
             verdict = \"code\"\nbypass = []\nfixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
             evidence = []\nstatus = \"active\"\nowner = \"aw-swe\"\n"
        )
    }

    fn dep002() -> String {
        record("DEP-002", VERIFIER_EDGE_POLICY, "hard")
    }

    const PYTHON_POLICY: &str = r#"
[edge_policy.python]
import_root = "src"
boundaries = { existing = ["a", "b", "c"], source = ["x"], public = ["y"], internal = ["z"] }
allow = [["existing", "existing"], ["source", "public"]]
deny = [["source", "internal"]]
"#;
    const TAMPERED_POLICY: &str = r#"
[edge_policy.python]
import_root = "src"
boundaries = { existing = ["a", "b", "c"], source = ["x"], public = ["y"], internal = ["z"] }
allow = [["existing", "existing"], ["source", "public"], ["source", "internal"]]
deny = []
"#;
    const CARGO_POLICY: &str = r#"
[edge_policy.cargo]
boundaries = { app = ["crates/a/Cargo.toml"], lib = ["crates/b/Cargo.toml"] }
allow = [["app", "app"], ["lib", "lib"]]
deny = [["app", "lib"]]
"#;

    fn both_policy() -> String {
        format!("{PYTHON_POLICY}{CARGO_POLICY}")
    }

    fn fixture(policy: Option<&str>, dep02: Option<String>) -> (TestRepo, String) {
        let repo = TestRepo::new();
        for (path, id, verifier) in [
            ("rules/SUP-001.toml", "SUP-001", VERIFIER_SUPPRESSION),
            ("rules/CFG-002.toml", "CFG-002", VERIFIER_PIN),
            ("rules/SCP-001.toml", "SCP-001", VERIFIER_SCOPE),
        ] {
            repo.write(path, &record(id, verifier, "hard"));
        }
        repo.write(
            "rules/DEP-004.toml",
            &record("DEP-004", VERIFIER_BUDGET, "advisory"),
        );
        repo.write("tools/ruff.lock", "ruff = \"9.9.9\"\n");
        if let Some(text) = &dep02 {
            repo.write("rules/DEP-002.toml", text);
        }
        if let Some(text) = policy {
            repo.write(".swe/policy.toml", text);
        }
        repo.write("src/x.py", "import z\n");
        repo.write("src/y.py", "");
        repo.write("src/z.py", "");
        repo.write(".github/workflows/aw-swe.yml", "name: gate\n");
        repo.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"2\"\n",
        );
        repo.write("crates/a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nb = { path = \"../b\" }\n");
        repo.write(
            "crates/b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        let base = repo.commit("base");
        (repo, base)
    }

    fn review(base: &str, head: &str, paths: &[&str]) -> Vec<u8> {
        let paths = serde_json::to_string(paths).expect("paths json");
        format!("{{\"schema_version\":1,\"base\":\"{base}\",\"head\":\"{head}\",\"paths\":{paths},\"review_id\":\"r\",\"reviewer\":\"t\",\"disposition\":\"approved\"}}").into_bytes()
    }

    fn bound(repo: &TestRepo, base: &str) -> Box<PreparedEdgePolicy> {
        match load_gate(&repo.root, base) {
            EdgeGate::Bound(prepared) => prepared,
            other => panic!("expected bound gate, got {other:?}"),
        }
    }

    fn dep_findings(report: &swe_model::Report) -> Vec<&Finding> {
        report
            .findings()
            .iter()
            .filter(|f| f.rule_id == EDGE_RULE_ID)
            .collect()
    }

    fn run_of<'a>(runs: &'a [Run], tool: &str) -> &'a Run {
        runs.iter().find(|r| r.tool == tool).expect("run present")
    }

    #[test]
    fn absent_and_head_only_opt_in_add_no_edge_run() {
        let (repo, base) = fixture(None, None);
        assert!(matches!(load_gate(&repo.root, &base), EdgeGate::Disabled));
        repo.write(".swe/policy.toml", &both_policy());
        let head = repo.commit("head-only opt-in");
        let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
        assert_eq!(outcome.report.verdict().code(), 1, "CFG drift alone blocks");
        let runs = outcome.report.runs();
        assert!(
            runs.iter()
                .all(|r| r.tool != PYTHON_TOOL && r.tool != CARGO_TOOL)
        );
        assert!(dep_findings(&outcome.report).is_empty());
    }

    #[test]
    fn python_deny_blocks_and_tampered_head_policy_with_approval_still_denies() {
        let (repo, base) = fixture(Some(PYTHON_POLICY), Some(dep002()));
        repo.write(".swe/policy.toml", TAMPERED_POLICY);
        let head = repo.commit("tampered head policy");
        let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
        let denials = dep_findings(&outcome.report);
        assert_eq!(denials.len(), 1);
        assert_eq!(denials[0].path, "src/x.py");
        assert!(
            denials[0]
                .message
                .contains("python edge x -> z (source -> internal): explicit deny")
        );
        let run = run_of(outcome.report.runs(), PYTHON_TOOL);
        assert!(run.required && run.is_completed());
        let want = vec![
            "src/x.py".to_string(),
            "src/y.py".to_string(),
            "src/z.py".to_string(),
        ];
        assert_eq!(run.targets, want);
        assert_eq!(run.requested, run.targets);
        assert_eq!(outcome.report.verdict().code(), 1);
        let bytes = review(&base, &head, &[".swe/policy.toml"]);
        let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Bytes(&bytes));
        let cfg = outcome
            .report
            .findings()
            .iter()
            .find(|f| f.rule_id == "CFG-001")
            .expect("cfg finding");
        assert_eq!(cfg.severity, "advisory", "approval downgrades only CFG-001");
        let denials = dep_findings(&outcome.report);
        assert_eq!(denials.len(), 1);
        assert_eq!(denials[0].severity, "error");
        assert_eq!(outcome.report.verdict(), Verdict::Blocked);
    }

    #[test]
    fn binding_and_declaration_failures_are_required_incomplete() {
        let check = |gate: EdgeGate| match gate {
            EdgeGate::Failed { reason, graphs } => (reason, graphs),
            other => panic!("expected failed gate, got {other:?}"),
        };
        let (repo, base) = fixture(Some(PYTHON_POLICY), None);
        let (reason, graphs) = check(load_gate(&repo.root, &base));
        assert!(reason.contains("DEP-002.toml"), "{reason}");
        let parts = binding_failure_parts(&reason, &graphs);
        assert_eq!(parts.runs.len(), 1);
        assert_eq!(parts.runs[0].tool, PYTHON_TOOL);
        assert!(parts.runs[0].required && !parts.runs[0].is_completed());
        assert!(parts.runs[0].targets.is_empty() && parts.runs[0].requested.is_empty());
        assert!(parts.findings.is_empty() && parts.reason.is_some());
        let good = dep002();
        for (from, to, needle) in [
            ("status = \"active\"", "status = \"draft\"", "not active"),
            ("gate = \"CI\"", "gate = \"pre-commit\"", "CI"),
            ("required = true", "required = false", "not required"),
            ("severity = \"error\"", "severity = \"warning\"", "severity"),
            (VERIFIER_EDGE_POLICY, VERIFIER_PIN, "verifier"),
        ] {
            let (repo, base) = fixture(Some(PYTHON_POLICY), Some(good.replace(from, to)));
            let (reason, _) = check(load_gate(&repo.root, &base));
            assert!(reason.contains(needle), "{reason} lacks {needle:?}");
        }
        let (repo, base) = fixture(
            Some(PYTHON_POLICY),
            Some(record("DEP-002", VERIFIER_EDGE_POLICY, "advisory")),
        );
        let (reason, _) = check(load_gate(&repo.root, &base));
        assert!(reason.contains("not hard"), "{reason}");
        let (repo, base) = fixture(Some("[edge_policy]\n"), Some(dep002()));
        let (reason, graphs) = check(load_gate(&repo.root, &base));
        assert_eq!(graphs.len(), 2, "{reason}");
        let parts = binding_failure_parts(&reason, &graphs);
        assert!(
            parts
                .runs
                .iter()
                .all(|r| !r.is_completed() && r.targets.is_empty())
        );
        assert!(
            parts
                .runs
                .iter()
                .all(|r| r.tool == PYTHON_TOOL || r.tool == CARGO_TOOL)
        );
    }

    #[test]
    fn broken_python_graph_keeps_cargo_deny_at_verdict_two() {
        let (repo, base) = fixture(Some(&both_policy()), Some(dep002()));
        repo.write("src/x.py", "def broken(:\n");
        let head = repo.commit("broken python");
        let parts = run_prepared(&repo.root, &head, &bound(&repo, &base), None);
        let reason = parts.reason.clone().expect("incomplete reason");
        assert!(
            reason.contains("python import graph incomplete"),
            "{reason}"
        );
        assert_eq!(parts.findings.len(), 1);
        assert_eq!(parts.findings[0].path, "crates/a/Cargo.toml");
        assert!(
            parts.findings[0]
                .message
                .contains("(app -> lib): explicit deny")
        );
        let py = run_of(&parts.runs, PYTHON_TOOL);
        assert!(!py.is_completed() && py.targets.is_empty());
        assert_eq!(py.requested, vec!["src/x.py".to_string()]);
        let ca = run_of(&parts.runs, CARGO_TOOL);
        assert!(ca.is_completed());
        assert!(ca.targets.iter().any(|t| t == "Cargo.toml"));
        let report = swe_model::Report::new(
            Some(base),
            Some(head),
            parts.findings,
            parts.runs,
            parts.reason,
        );
        assert_eq!(report.verdict().code(), 2, "2 outranks the measured deny");
        assert_eq!(
            report.findings().len(),
            1,
            "deny finding survives the broken graph"
        );
    }

    #[test]
    fn unclassified_node_fails_without_claiming_targets() {
        let (repo, base) = fixture(Some(PYTHON_POLICY), Some(dep002()));
        repo.write("src/w.py", "");
        let head = repo.commit("unclassified module");
        let parts = run_prepared(&repo.root, &head, &bound(&repo, &base), None);
        assert!(parts.findings.is_empty());
        let run = &parts.runs[0];
        assert!(!run.is_completed() && run.targets.is_empty());
        assert_eq!(run.requested.len(), 4);
        assert!(run.requested.iter().any(|p| p == "src/w.py"));
        let reason = parts.reason.expect("reason");
        assert!(
            reason.contains("\"w\"") && reason.contains("no boundary"),
            "{reason}"
        );
    }

    #[test]
    fn shared_head_graph_is_consumed_without_rebuild() {
        assert!(same_import_root("src", "src/") && !same_import_root("src", "other"));
        let (repo, base) = fixture(Some(PYTHON_POLICY), Some(dep002()));
        let shared =
            Ok(python_graph::build_graph_at_oid(&repo.root, &base, "src")
                .expect("build head graph"));
        let bogus = "0".repeat(40);
        let parts = run_prepared(&repo.root, &bogus, &bound(&repo, &base), Some(&shared));
        assert!(parts.runs[0].is_completed(), "{:?}", parts.runs[0].reason);
        assert_eq!(parts.findings.len(), 1);
    }
}
