//! Declared-boundary evaluation of direct graph edges.
//!
//! The caller supplies the direct edges present at head and a
//! borrowed policy view over the declared topology. This module is
//! pure: it reads no repository and invents no edges. Every
//! supplied edge is judged, including edges unchanged since the
//! base side — there is no base input and no new-edge-only
//! semantics here. An explicit deny beats an allow for the same
//! directed boundary pair; without an allow the edge is denied,
//! including an edge inside one boundary, which needs an explicit
//! self-pair allow to pass. Classification of a node into its
//! boundary belongs to the policy view, so the selector rules of
//! each graph stay with the view and this one predicate serves
//! every graph. One finding is produced per directed node pair,
//! evidenced at the earliest declaration by path, line, then
//! column. Transitive paths and edges never supplied produce no
//! findings.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

/// Which declared graph an edge or finding belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EdgeGraph {
    /// Python module graph under a declared import root.
    Python,
    /// Cargo workspace manifest graph.
    Cargo,
}

impl EdgeGraph {
    /// Stable lowercase name used in diagnostics.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Cargo => "cargo",
        }
    }
}

/// Typed rule binding supplied by the caller from the rule catalog:
/// the id and severity stamped on every finding this predicate
/// produces. The predicate itself owns no rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgePolicyBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// One direct edge present at head: node `from` declares an edge
/// to node `to` at `path` (`line`/`column` to
/// `end_line`/`end_column`, 1-based) in that side's source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeDeclaration<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub path: &'a str,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

impl<'a> EdgeDeclaration<'a> {
    pub fn new(from: &'a str, to: &'a str, path: &'a str, line: u32, column: u32) -> Self {
        Self {
            from,
            to,
            path,
            line,
            column,
            end_line: line,
            end_column: column,
        }
    }

    fn location_key(&self) -> (&'a str, u32, u32, u32, u32) {
        (
            self.path,
            self.line,
            self.column,
            self.end_line,
            self.end_column,
        )
    }
}

/// Why an edge was denied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    /// The directed boundary pair appears in the deny list.
    ExplicitDeny,
    /// The directed boundary pair appears in no allow entry.
    NotAllowed,
}

impl DenyReason {
    /// Stable lowercase wording used in diagnostics.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ExplicitDeny => "explicit deny",
            Self::NotAllowed => "not allowed",
        }
    }
}

/// One denied directed edge, evidenced at its earliest declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgePolicyFinding {
    pub rule_id: String,
    pub severity: String,
    pub graph: EdgeGraph,
    /// Source node of the denied edge.
    pub from: String,
    /// Target node of the denied edge.
    pub to: String,
    /// Boundary the source node belongs to.
    pub from_boundary: String,
    /// Boundary the target node belongs to.
    pub to_boundary: String,
    pub reason: DenyReason,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub message: String,
}

/// Why an edge could not be judged. A classification failure is an
/// error for the caller to surface as an incomplete check, never a
/// fabricated finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgePolicyError {
    /// A node name is malformed for the graph: `(graph, node, reason)`.
    InvalidNode {
        graph: EdgeGraph,
        node: String,
        reason: String,
    },
    /// No declared selector matches the node: `(graph, node)`.
    UnclassifiedNode { graph: EdgeGraph, node: String },
    /// More than one boundary matches the node: `(graph, node, IDs)`.
    AmbiguousNode {
        graph: EdgeGraph,
        node: String,
        boundaries: Vec<String>,
    },
}

impl fmt::Display for EdgePolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidNode {
                graph,
                node,
                reason,
            } => write!(
                f,
                "[edge_policy.{}] bad node {node:?}: {reason}",
                graph.as_str()
            ),
            Self::UnclassifiedNode { graph, node } => write!(
                f,
                "[edge_policy.{}] node {node:?} belongs to no boundary",
                graph.as_str()
            ),
            Self::AmbiguousNode {
                graph,
                node,
                boundaries,
            } => write!(
                f,
                "[edge_policy.{}] node {node:?} matches multiple boundaries {boundaries:?}",
                graph.as_str()
            ),
        }
    }
}

impl Error for EdgePolicyError {}

pub type Result<T, E = EdgePolicyError> = std::result::Result<T, E>;

/// Borrowed view over one declared topology, supplied by the
/// caller. Classification stays with the view — exact manifest
/// paths for one graph, dot-segment module prefixes for another —
/// while the deny/allow predicate below is shared. Implementations
/// must answer for their own graph only.
pub trait EdgePolicyView {
    fn graph(&self) -> EdgeGraph;
    /// The one boundary `node` belongs to.
    fn classify(&self, node: &str) -> Result<&str>;
    fn is_allowed(&self, from_boundary: &str, to_boundary: &str) -> bool;
    fn is_denied(&self, from_boundary: &str, to_boundary: &str) -> bool;
}

fn judge<P: EdgePolicyView + ?Sized>(
    edge: &EdgeDeclaration<'_>,
    policy: &P,
    binding: &EdgePolicyBinding<'_>,
) -> Result<Option<EdgePolicyFinding>> {
    let graph = policy.graph();
    for node in [edge.from, edge.to] {
        if node.is_empty() {
            return Err(EdgePolicyError::InvalidNode {
                graph,
                node: node.into(),
                reason: "empty node name".into(),
            });
        }
    }
    let from_boundary = policy.classify(edge.from)?;
    let to_boundary = policy.classify(edge.to)?;
    let reason = if policy.is_denied(from_boundary, to_boundary) {
        Some(DenyReason::ExplicitDeny)
    } else if policy.is_allowed(from_boundary, to_boundary) {
        None
    } else {
        Some(DenyReason::NotAllowed)
    };
    let Some(reason) = reason else {
        return Ok(None);
    };
    Ok(Some(EdgePolicyFinding {
        rule_id: binding.rule_id.into(),
        severity: binding.severity.into(),
        graph,
        from: edge.from.into(),
        to: edge.to.into(),
        from_boundary: from_boundary.into(),
        to_boundary: to_boundary.into(),
        reason,
        path: edge.path.into(),
        line: edge.line,
        column: edge.column,
        end_line: edge.end_line,
        end_column: edge.end_column,
        message: format!(
            "{} edge {} -> {} ({} -> {}): {}",
            graph.as_str(),
            edge.from,
            edge.to,
            from_boundary,
            to_boundary,
            reason.as_str()
        ),
    }))
}

/// Judge one direct edge: `Ok(None)` when allowed, one finding
/// when denied.
pub fn evaluate_edge<P: EdgePolicyView + ?Sized>(
    edge: &EdgeDeclaration<'_>,
    policy: &P,
    binding: &EdgePolicyBinding<'_>,
) -> Result<Option<EdgePolicyFinding>> {
    judge(edge, policy, binding)
}

/// Judge every supplied direct edge, producing one finding per
/// directed node pair at its earliest declaration, in `(from, to)`
/// order. Repeated declarations of a pair collapse before judging.
pub fn evaluate_edges<P: EdgePolicyView + ?Sized>(
    edges: &[EdgeDeclaration<'_>],
    policy: &P,
    binding: &EdgePolicyBinding<'_>,
) -> Result<Vec<EdgePolicyFinding>> {
    let mut earliest: BTreeMap<(&str, &str), &EdgeDeclaration<'_>> = BTreeMap::new();
    for edge in edges {
        let key = (edge.from, edge.to);
        match earliest.get(&key) {
            Some(current) if (*current).location_key() <= edge.location_key() => {}
            _ => {
                earliest.insert(key, edge);
            }
        }
    }
    let mut findings = Vec::new();
    for edge in earliest.values() {
        if let Some(finding) = judge(edge, policy, binding)? {
            findings.push(finding);
        }
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> EdgePolicyBinding<'static> {
        EdgePolicyBinding {
            rule_id: "DEP-002",
            severity: "error",
        }
    }

    /// Test view: exact selectors, or dot-segment prefixes when
    /// `prefix` is set. Classification lives here, not in the
    /// evaluator.
    struct TestView {
        graph: EdgeGraph,
        prefix: bool,
        boundaries: Vec<(&'static str, Vec<&'static str>)>,
        allow: Vec<(&'static str, &'static str)>,
        deny: Vec<(&'static str, &'static str)>,
    }

    impl TestView {
        fn matches(&self, selector: &str, node: &str) -> bool {
            node == selector
                || (self.prefix
                    && node.len() > selector.len()
                    && node.starts_with(selector)
                    && node.as_bytes().get(selector.len()) == Some(&b'.'))
        }
    }

    impl EdgePolicyView for TestView {
        fn graph(&self) -> EdgeGraph {
            self.graph
        }

        fn classify(&self, node: &str) -> Result<&str> {
            let matched: Vec<&str> = self
                .boundaries
                .iter()
                .filter(|(_, selectors)| selectors.iter().any(|s| self.matches(s, node)))
                .map(|(id, _)| *id)
                .collect();
            match matched.as_slice() {
                [only] => Ok(only),
                [] => Err(EdgePolicyError::UnclassifiedNode {
                    graph: self.graph,
                    node: node.into(),
                }),
                many => Err(EdgePolicyError::AmbiguousNode {
                    graph: self.graph,
                    node: node.into(),
                    boundaries: many.iter().map(|id| id.to_string()).collect(),
                }),
            }
        }

        fn is_allowed(&self, from_boundary: &str, to_boundary: &str) -> bool {
            self.allow.contains(&(from_boundary, to_boundary))
        }

        fn is_denied(&self, from_boundary: &str, to_boundary: &str) -> bool {
            self.deny.contains(&(from_boundary, to_boundary))
        }
    }

    fn python_view() -> TestView {
        TestView {
            graph: EdgeGraph::Python,
            prefix: true,
            boundaries: vec![
                ("existing", vec!["a", "b", "c"]),
                ("source", vec!["x"]),
                ("public", vec!["y"]),
                ("internal", vec!["z"]),
            ],
            allow: vec![("existing", "existing"), ("source", "public")],
            deny: vec![("source", "internal")],
        }
    }

    fn edge<'a>(from: &'a str, to: &'a str, path: &'a str, line: u32) -> EdgeDeclaration<'a> {
        EdgeDeclaration::new(from, to, path, line, 1)
    }

    #[test]
    fn explicit_deny_beats_allow() {
        let mut view = python_view();
        view.allow.push(("source", "internal"));
        let mut denied = edge("x", "z", "src/x.py", 3);
        denied.end_column = 9;
        let finding = evaluate_edge(&denied, &view, &binding())
            .expect("edge judges")
            .expect("deny wins over allow");
        assert_eq!(finding.rule_id, "DEP-002");
        assert_eq!(finding.severity, "error");
        assert_eq!(finding.graph, EdgeGraph::Python);
        assert_eq!(finding.from, "x");
        assert_eq!(finding.to, "z");
        assert_eq!(finding.from_boundary, "source");
        assert_eq!(finding.to_boundary, "internal");
        assert_eq!(finding.reason, DenyReason::ExplicitDeny);
        assert_eq!(finding.reason.as_str(), "explicit deny");
        assert_eq!(finding.path, "src/x.py");
        assert_eq!(finding.line, 3);
        assert_eq!(finding.column, 1);
        assert_eq!(finding.end_line, 3);
        assert_eq!(finding.end_column, 9);
        assert_eq!(
            finding.message,
            "python edge x -> z (source -> internal): explicit deny"
        );
    }

    #[test]
    fn allowed_direction_is_clean_and_reverse_is_denied() {
        let view = python_view();
        let forward = edge("x", "y", "src/x.py", 1);
        assert!(
            evaluate_edge(&forward, &view, &binding())
                .expect("edge judges")
                .is_none(),
            "declared allow passes"
        );
        // Only source -> public is allowed; the reverse orientation
        // is unlisted and therefore denied.
        let reverse = edge("y", "x", "src/y.py", 1);
        let finding = evaluate_edge(&reverse, &view, &binding())
            .expect("edge judges")
            .expect("unlisted orientation is denied");
        assert_eq!(finding.reason, DenyReason::NotAllowed);
        assert_eq!(finding.reason.as_str(), "not allowed");
        assert_eq!(finding.from_boundary, "public");
        assert_eq!(finding.to_boundary, "source");
    }

    #[test]
    fn same_boundary_edge_needs_explicit_allow() {
        let mut view = python_view();
        view.allow.retain(|pair| *pair != ("existing", "existing"));
        let inside = edge("a", "b", "src/a.py", 1);
        let finding = evaluate_edge(&inside, &view, &binding())
            .expect("edge judges")
            .expect("same-boundary edge without allow is denied");
        assert_eq!(finding.reason, DenyReason::NotAllowed);
        assert_eq!(finding.from_boundary, "existing");
        assert_eq!(finding.to_boundary, "existing");

        let view = python_view();
        assert!(
            evaluate_edge(&inside, &view, &binding())
                .expect("edge judges")
                .is_none(),
            "explicit self-pair allow passes"
        );
    }

    #[test]
    fn unchanged_edge_is_still_blocked() {
        // The evaluator takes no base side: every supplied head
        // edge is judged, so a pre-existing denied edge blocks
        // exactly like a newly added one.
        let view = python_view();
        let old = edge("x", "z", "src/x.py", 7);
        let findings = evaluate_edges(&[old], &view, &binding()).expect("edges judge");
        assert_eq!(findings[0].line, 7);
    }

    #[test]
    fn one_finding_per_pair_at_earliest_declaration() {
        let view = python_view();
        let edges = vec![
            edge("x", "z", "src/x.py", 2),
            edge("x", "z", "src/a.py", 9),
            edge("x", "z", "src/x.py", 5),
        ];
        let findings = evaluate_edges(&edges, &view, &binding()).expect("edges judge");
        assert_eq!(findings.len(), 1, "one finding per directed pair");
        // Earliest by path first, then line: src/a.py precedes src/x.py.
        assert_eq!(findings[0].path, "src/a.py");
        assert_eq!(findings[0].line, 9);
    }

    #[test]
    fn only_supplied_direct_edges_are_judged() {
        let mut view = python_view();
        view.boundaries.push(("other", vec!["w"]));
        view.allow.push(("public", "other"));
        // x -> y -> w is allowed at every hop; no transitive
        // x -> w finding may be invented, and the denied x -> z
        // pair in the policy produces nothing while unsupplied.
        let chain = vec![edge("x", "y", "src/x.py", 1), edge("y", "w", "src/y.py", 1)];
        assert!(
            evaluate_edges(&chain, &view, &binding())
                .expect("edges judge")
                .is_empty(),
            "no transitive or external findings"
        );
        let direct = edge("x", "w", "src/x.py", 2);
        let findings = evaluate_edges(&[direct], &view, &binding()).expect("edges judge");
        assert_eq!(findings.len(), 1, "only the supplied direct edge is judged");
        assert_eq!(findings[0].reason, DenyReason::NotAllowed);
    }

    #[test]
    fn findings_are_sorted_by_directed_pair() {
        let mut view = python_view();
        view.deny.push(("public", "internal"));
        let edges = vec![edge("y", "z", "src/y.py", 1), edge("x", "z", "src/x.py", 1)];
        let findings = evaluate_edges(&edges, &view, &binding()).expect("edges judge");
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].from, "x");
        assert_eq!(findings[1].from, "y");
    }

    #[test]
    fn unclassified_node_is_an_error_not_a_finding() {
        let view = python_view();
        let stray = edge("x", "missing", "src/x.py", 1);
        let err =
            evaluate_edges(&[stray], &view, &binding()).expect_err("unclassified node must fail");
        assert_eq!(
            err,
            EdgePolicyError::UnclassifiedNode {
                graph: EdgeGraph::Python,
                node: "missing".into(),
            }
        );
        assert_eq!(
            err.to_string(),
            "[edge_policy.python] node \"missing\" belongs to no boundary"
        );
    }

    #[test]
    fn ambiguous_node_is_an_error() {
        let mut view = python_view();
        view.boundaries.push(("overlap", vec!["x"]));
        let contested = edge("x", "y", "src/x.py", 1);
        let err =
            evaluate_edge(&contested, &view, &binding()).expect_err("ambiguous node must fail");
        assert!(matches!(
            err,
            EdgePolicyError::AmbiguousNode { ref node, ref boundaries, .. }
                if node == "x" && boundaries == &vec!["source".to_string(), "overlap".to_string()]
        ));
    }

    #[test]
    fn empty_node_is_an_error() {
        let view = python_view();
        let empty = edge("", "y", "src/x.py", 1);
        let err = evaluate_edge(&empty, &view, &binding()).expect_err("empty node must fail");
        assert!(matches!(
            err,
            EdgePolicyError::InvalidNode { ref node, .. } if node.is_empty()
        ));
    }

    #[test]
    fn classification_matching_belongs_to_the_view() {
        // Prefix view: pkg.api matches pkg.api.deep but never
        // pkg.apis; the evaluator does no matching of its own.
        let mut view = python_view();
        view.boundaries = vec![("api", vec!["pkg.api"]), ("user", vec!["pkg.user"])];
        view.allow = vec![("user", "api")];
        view.deny = Vec::new();
        let deep = edge("pkg.user", "pkg.api.deep", "src/user.py", 1);
        assert!(
            evaluate_edge(&deep, &view, &binding())
                .expect("edge judges")
                .is_none(),
            "dot-segment prefix classifies into the allowed boundary"
        );
        let lookalike = edge("pkg.user", "pkg.apis", "src/user.py", 1);
        assert!(matches!(
            evaluate_edge(&lookalike, &view, &binding()),
            Err(EdgePolicyError::UnclassifiedNode { ref node, .. }) if node == "pkg.apis"
        ));
    }

    #[test]
    fn cargo_view_uses_the_same_predicate() {
        let view = TestView {
            graph: EdgeGraph::Cargo,
            prefix: false,
            boundaries: vec![
                ("check", vec!["crates/swe-check/Cargo.toml"]),
                ("model", vec!["crates/swe-model/Cargo.toml"]),
                ("adapter", vec!["crates/swe-adapter/Cargo.toml"]),
            ],
            allow: vec![("check", "model"), ("check", "adapter")],
            deny: vec![("check", "adapter")],
        };
        let allowed = edge(
            "crates/swe-check/Cargo.toml",
            "crates/swe-model/Cargo.toml",
            "crates/swe-check/Cargo.toml",
            12,
        );
        assert!(
            evaluate_edge(&allowed, &view, &binding())
                .expect("edge judges")
                .is_none()
        );
        let denied = edge(
            "crates/swe-check/Cargo.toml",
            "crates/swe-adapter/Cargo.toml",
            "crates/swe-check/Cargo.toml",
            13,
        );
        let finding = evaluate_edge(&denied, &view, &binding())
            .expect("edge judges")
            .expect("cargo deny wins over allow");
        assert_eq!(finding.graph, EdgeGraph::Cargo);
        assert_eq!(finding.reason, DenyReason::ExplicitDeny);
        assert_eq!(finding.from_boundary, "check");
        assert_eq!(finding.to_boundary, "adapter");
        assert_eq!(finding.line, 13);
        assert!(finding.message.starts_with("cargo edge "));
    }
}
