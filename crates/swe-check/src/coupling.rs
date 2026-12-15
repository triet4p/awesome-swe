//! Coupling counts over one declared direct-edge graph.
//!
//! The counting unit is the directed node pair `(from, to)`,
//! matching the declared-edge facts this measurement reuses:
//! repeated declarations of one pair (another line, another
//! provenance record) collapse to one pair before counting.
//! Classification of a node into its declared boundary belongs to
//! an [`EdgePolicyView`]; this module invents no boundary and no
//! edge. Every indexed node must classify into a declared
//! boundary, and the caller must state that the supplied graph is
//! complete for its declared scope, before any number is
//! reported: missing boundary, incomplete graph, or an
//! unclassifiable node yields [`CouplingOutcome::Undefined`],
//! never a fabricated zero.
//!
//! Module coupling is reported per declared boundary. `ca` is
//! the number of distinct source nodes outside the boundary with
//! a direct edge into it, `ce` is the number of distinct target
//! nodes outside the boundary that its nodes directly depend on,
//! and instability is `ce / (ca + ce)`, undefined when that
//! denominator is zero. Edges inside one boundary count for
//! neither side. File fan-out is reported per source file: the
//! number of distinct direct target nodes declared from that
//! file, internal targets included.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::edge_policy::{EdgeDeclaration, EdgeGraph, EdgePolicyView};

/// Maximum number of files in a fan-out ranking.
pub const TOP_LIMIT: usize = 20;

/// One indexed graph node and the repository-relative file that
/// declares its outgoing edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CouplingNode<'a> {
    pub id: &'a str,
    pub file: &'a str,
}

/// Coupling for one declared boundary (module).
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleCoupling {
    /// Declared boundary name.
    pub boundary: String,
    /// Distinct outside source nodes with a direct edge in.
    pub ca: usize,
    /// Distinct outside target nodes directly depended on.
    pub ce: usize,
    /// Fan-in: identical to `ca`, reported under both names.
    pub fan_in: usize,
    /// `ce / (ca + ce)`, or `None` when both counts are zero.
    pub instability: Option<f64>,
}

/// Direct fan-out of one source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFanout {
    pub file: String,
    pub fan_out: usize,
}

/// Observed coupling over one complete declared graph.
#[derive(Debug, Clone, PartialEq)]
pub struct CouplingReport {
    pub graph: EdgeGraph,
    /// One row per declared boundary, in boundary-name order.
    pub modules: Vec<ModuleCoupling>,
    /// Fan-out value to number of files with that fan-out,
    /// including value zero when such files were indexed.
    pub histogram: BTreeMap<usize, usize>,
    /// Highest fan-out files, at most [`TOP_LIMIT`] rows:
    /// fan-out descending, then file path ascending.
    pub top: Vec<FileFanout>,
}

/// Why no coupling number is reported for a graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CouplingUndefined {
    /// The caller declared no boundary for this graph.
    MissingBoundary { graph: EdgeGraph },
    /// The supplied graph is not a complete sample of its scope.
    PartialGraph { graph: EdgeGraph },
    /// A node belongs to no (or several) declared boundary.
    UnclassifiedNode {
        graph: EdgeGraph,
        node: String,
        reason: String,
    },
    /// A node classified into a boundary that was not declared
    /// in the boundary list supplied with the measurement.
    UndeclaredBoundary {
        graph: EdgeGraph,
        node: String,
        boundary: String,
    },
    /// An edge endpoint is not one of the indexed nodes.
    EdgeEndpointNotIndexed { graph: EdgeGraph, node: String },
    /// The node list itself is malformed, e.g. a repeated node.
    InvalidInput { graph: EdgeGraph, reason: String },
}

impl fmt::Display for CouplingUndefined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingBoundary { graph } => {
                write!(f, "[{graph:?}] no declared boundary for coupling")
            }
            Self::PartialGraph { graph } => {
                write!(f, "[{graph:?}] graph is not a complete sample")
            }
            Self::UnclassifiedNode {
                graph,
                node,
                reason,
            } => write!(f, "[{graph:?}] node {node:?} unclassified: {reason}"),
            Self::UndeclaredBoundary {
                graph,
                node,
                boundary,
            } => write!(
                f,
                "[{graph:?}] node {node:?} classified into undeclared boundary {boundary:?}"
            ),
            Self::EdgeEndpointNotIndexed { graph, node } => {
                write!(f, "[{graph:?}] edge endpoint {node:?} is not indexed")
            }
            Self::InvalidInput { graph, reason } => {
                write!(f, "[{graph:?}] invalid coupling input: {reason}")
            }
        }
    }
}

impl std::error::Error for CouplingUndefined {}

/// Either measured coupling, or the reason it is undefined.
/// The two states are never conflated: an observed zero is a
/// number inside [`CouplingOutcome::Observed`].
#[derive(Debug, Clone, PartialEq)]
pub enum CouplingOutcome {
    Observed(CouplingReport),
    Undefined(CouplingUndefined),
}

/// Measure coupling over `edges` for one declared graph.
///
/// `boundaries` is the caller's declared boundary list (`None`
/// when the graph has no declared boundary); `nodes` is every
/// indexed node of the graph, including isolated ones; `complete`
/// states that the supplied edges are the whole direct graph for
/// the declared scope, not a partial sample.
///
pub fn measure_coupling<P: EdgePolicyView + ?Sized>(
    boundaries: Option<&[String]>,
    nodes: &[CouplingNode<'_>],
    edges: &[EdgeDeclaration<'_>],
    view: &P,
    complete: bool,
) -> CouplingOutcome {
    let graph = view.graph();
    let undefined = |reason: CouplingUndefined| CouplingOutcome::Undefined(reason);

    let Some(declared_list) = boundaries else {
        return undefined(CouplingUndefined::MissingBoundary { graph });
    };
    if !complete {
        return undefined(CouplingUndefined::PartialGraph { graph });
    }
    let declared: BTreeSet<&str> = declared_list.iter().map(String::as_str).collect();

    let mut node_boundary: BTreeMap<&str, &str> = BTreeMap::new();
    let mut node_file: BTreeMap<&str, &str> = BTreeMap::new();
    for node in nodes {
        if node.id.is_empty() || node.file.is_empty() {
            return undefined(CouplingUndefined::InvalidInput {
                graph,
                reason: format!(
                    "node {:?} and file {:?} must both be non-empty",
                    node.id, node.file
                ),
            });
        }
        if node_boundary.contains_key(node.id) {
            return undefined(CouplingUndefined::InvalidInput {
                graph,
                reason: format!("duplicate indexed node {:?}", node.id),
            });
        }
        let boundary = match view.classify(node.id) {
            Ok(boundary) => boundary,
            Err(err) => {
                return undefined(CouplingUndefined::UnclassifiedNode {
                    graph,
                    node: node.id.to_string(),
                    reason: err.to_string(),
                });
            }
        };
        if !declared.contains(boundary) {
            return undefined(CouplingUndefined::UndeclaredBoundary {
                graph,
                node: node.id.to_string(),
                boundary: boundary.to_string(),
            });
        }
        node_boundary.insert(node.id, boundary);
        node_file.insert(node.id, node.file);
    }

    // Counting unit: one directed node pair, however many
    // declarations evidence it.
    let pairs: BTreeSet<(&str, &str)> = edges.iter().map(|edge| (edge.from, edge.to)).collect();
    for &(from, to) in &pairs {
        for endpoint in [from, to] {
            if !node_boundary.contains_key(endpoint) {
                return undefined(CouplingUndefined::EdgeEndpointNotIndexed {
                    graph,
                    node: endpoint.to_string(),
                });
            }
        }
    }

    let mut incoming: BTreeMap<&str, BTreeSet<&str>> = declared
        .iter()
        .map(|name| (*name, BTreeSet::new()))
        .collect();
    let mut outgoing: BTreeMap<&str, BTreeSet<&str>> = declared
        .iter()
        .map(|name| (*name, BTreeSet::new()))
        .collect();
    let mut targets_by_file: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for node in nodes {
        targets_by_file.entry(node.file).or_default();
    }
    for &(from, to) in &pairs {
        let from_boundary = node_boundary[from];
        let to_boundary = node_boundary[to];
        if from_boundary != to_boundary {
            outgoing
                .get_mut(from_boundary)
                .expect("classified boundary is declared")
                .insert(to);
            incoming
                .get_mut(to_boundary)
                .expect("classified boundary is declared")
                .insert(from);
        }
        targets_by_file
            .get_mut(node_file[from])
            .expect("source node file is indexed")
            .insert(to);
    }

    let modules: Vec<ModuleCoupling> = declared
        .iter()
        .map(|boundary| {
            let ca = incoming[*boundary].len();
            let ce = outgoing[*boundary].len();
            let instability = if ca + ce == 0 {
                None
            } else {
                Some(ce as f64 / (ca + ce) as f64)
            };
            ModuleCoupling {
                boundary: (*boundary).to_string(),
                ca,
                ce,
                fan_in: ca,
                instability,
            }
        })
        .collect();

    let mut fanouts: Vec<FileFanout> = targets_by_file
        .iter()
        .map(|(file, targets)| FileFanout {
            file: (*file).to_string(),
            fan_out: targets.len(),
        })
        .collect();
    let mut histogram: BTreeMap<usize, usize> = BTreeMap::new();
    for fanout in &fanouts {
        *histogram.entry(fanout.fan_out).or_default() += 1;
    }
    fanouts.sort_by(|a, b| {
        Reverse(a.fan_out)
            .cmp(&Reverse(b.fan_out))
            .then_with(|| a.file.cmp(&b.file))
    });
    fanouts.truncate(TOP_LIMIT);

    CouplingOutcome::Observed(CouplingReport {
        graph,
        modules,
        histogram,
        top: fanouts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edge_policy::EdgePolicyError;
    use std::collections::BTreeMap;

    /// Exact node-to-boundary view: classification stays with the
    /// view, as in the declared-edge evaluator.
    struct TestView {
        map: BTreeMap<String, String>,
    }

    impl TestView {
        fn new(pairs: &[(&str, &str)]) -> Self {
            Self {
                map: pairs
                    .iter()
                    .map(|(node, boundary)| (node.to_string(), boundary.to_string()))
                    .collect(),
            }
        }
    }

    impl EdgePolicyView for TestView {
        fn graph(&self) -> EdgeGraph {
            EdgeGraph::Python
        }

        fn classify(&self, node: &str) -> Result<&str, EdgePolicyError> {
            self.map.get(node).map(String::as_str).ok_or_else(|| {
                EdgePolicyError::UnclassifiedNode {
                    graph: EdgeGraph::Python,
                    node: node.to_string(),
                }
            })
        }

        fn is_allowed(&self, _from: &str, _to: &str) -> bool {
            true
        }

        fn is_denied(&self, _from: &str, _to: &str) -> bool {
            false
        }
    }

    fn edge<'a>(from: &'a str, to: &'a str, path: &'a str, line: u32) -> EdgeDeclaration<'a> {
        EdgeDeclaration::new(from, to, path, line, 1)
    }

    struct Fixture {
        boundaries: Vec<String>,
        nodes: Vec<CouplingNode<'static>>,
        edges: Vec<EdgeDeclaration<'static>>,
        view: TestView,
    }

    /// alpha: a1, a2; beta: b1, b2; gamma: g1; isolated: iso.
    /// Edges: a1->b1, a1->b2 (declared twice), a2->b1,
    /// a1->a2 (inside alpha), b1->g1, b2->g1. No edge leaves
    /// gamma or iso, and no edge returns to alpha.
    fn fixture() -> Fixture {
        Fixture {
            boundaries: ["alpha", "beta", "gamma", "isolated"]
                .into_iter()
                .map(str::to_string)
                .collect(),
            nodes: vec![
                CouplingNode {
                    id: "a1",
                    file: "src/alpha/a1.py",
                },
                CouplingNode {
                    id: "a2",
                    file: "src/alpha/a2.py",
                },
                CouplingNode {
                    id: "b1",
                    file: "src/beta/b1.py",
                },
                CouplingNode {
                    id: "b2",
                    file: "src/beta/b2.py",
                },
                CouplingNode {
                    id: "g1",
                    file: "src/gamma/g1.py",
                },
                CouplingNode {
                    id: "iso",
                    file: "src/isolated/iso.py",
                },
            ],
            edges: vec![
                edge("a1", "b1", "src/alpha/a1.py", 1),
                edge("a1", "b2", "src/alpha/a1.py", 2),
                edge("a1", "b2", "src/alpha/a1.py", 9),
                edge("a2", "b1", "src/alpha/a2.py", 1),
                edge("a1", "a2", "src/alpha/a1.py", 3),
                edge("b1", "g1", "src/beta/b1.py", 1),
                edge("b2", "g1", "src/beta/b2.py", 1),
            ],
            view: TestView::new(&[
                ("a1", "alpha"),
                ("a2", "alpha"),
                ("b1", "beta"),
                ("b2", "beta"),
                ("g1", "gamma"),
                ("iso", "isolated"),
            ]),
        }
    }

    fn observed(outcome: CouplingOutcome) -> CouplingReport {
        match outcome {
            CouplingOutcome::Observed(report) => report,
            CouplingOutcome::Undefined(reason) => panic!("expected observed, got {reason}"),
        }
    }

    #[test]
    fn asymmetric_internal_and_isolated_hand_counts() {
        let fx = fixture();
        let report = observed(measure_coupling(
            Some(&fx.boundaries),
            &fx.nodes,
            &fx.edges,
            &fx.view,
            true,
        ));
        assert_eq!(report.graph, EdgeGraph::Python);
        // Hand counts: internal a1->a2 excluded from module
        // coupling; the repeated a1->b2 declaration counts once.
        assert_eq!(
            report.modules,
            vec![
                ModuleCoupling {
                    boundary: "alpha".to_string(),
                    ca: 0,
                    ce: 2,
                    fan_in: 0,
                    instability: Some(1.0),
                },
                ModuleCoupling {
                    boundary: "beta".to_string(),
                    ca: 2,
                    ce: 1,
                    fan_in: 2,
                    instability: Some(1.0 / 3.0),
                },
                ModuleCoupling {
                    boundary: "gamma".to_string(),
                    ca: 2,
                    ce: 0,
                    fan_in: 2,
                    instability: Some(0.0),
                },
                ModuleCoupling {
                    boundary: "isolated".to_string(),
                    ca: 0,
                    ce: 0,
                    fan_in: 0,
                    instability: None,
                },
            ]
        );
        // File fan-out counts distinct direct targets, internal
        // included: a1 has {b1, b2, a2}; g1 and iso are real zeros.
        let expected_histogram: BTreeMap<usize, usize> =
            [(0, 2), (1, 3), (3, 1)].into_iter().collect();
        assert_eq!(report.histogram, expected_histogram);
        assert_eq!(
            report.top,
            vec![
                FileFanout {
                    file: "src/alpha/a1.py".to_string(),
                    fan_out: 3
                },
                FileFanout {
                    file: "src/alpha/a2.py".to_string(),
                    fan_out: 1
                },
                FileFanout {
                    file: "src/beta/b1.py".to_string(),
                    fan_out: 1
                },
                FileFanout {
                    file: "src/beta/b2.py".to_string(),
                    fan_out: 1
                },
                FileFanout {
                    file: "src/gamma/g1.py".to_string(),
                    fan_out: 0
                },
                FileFanout {
                    file: "src/isolated/iso.py".to_string(),
                    fan_out: 0
                },
            ]
        );
    }

    #[test]
    fn record_order_does_not_change_the_measurement() {
        let fx = fixture();
        let base = measure_coupling(Some(&fx.boundaries), &fx.nodes, &fx.edges, &fx.view, true);
        let mut nodes = fx.nodes.clone();
        nodes.reverse();
        let mut edges = fx.edges.clone();
        edges.reverse();
        let shuffled = measure_coupling(Some(&fx.boundaries), &nodes, &edges, &fx.view, true);
        assert_eq!(shuffled, base);
    }

    #[test]
    fn missing_partial_and_unclassified_are_undefined_not_zero() {
        let fx = fixture();
        assert_eq!(
            measure_coupling(None, &fx.nodes, &fx.edges, &fx.view, true),
            CouplingOutcome::Undefined(CouplingUndefined::MissingBoundary {
                graph: EdgeGraph::Python
            })
        );
        assert_eq!(
            measure_coupling(Some(&fx.boundaries), &fx.nodes, &fx.edges, &fx.view, false),
            CouplingOutcome::Undefined(CouplingUndefined::PartialGraph {
                graph: EdgeGraph::Python
            })
        );

        let mut view = fx.view;
        view.map.remove("iso");
        match measure_coupling(Some(&fx.boundaries), &fx.nodes, &fx.edges, &view, true) {
            CouplingOutcome::Undefined(CouplingUndefined::UnclassifiedNode { node, .. }) => {
                assert_eq!(node, "iso");
            }
            other => panic!("expected unclassified undefined, got {other:?}"),
        }

        let view = TestView::new(&[
            ("a1", "alpha"),
            ("a2", "alpha"),
            ("b1", "beta"),
            ("b2", "beta"),
            ("g1", "gamma"),
            ("iso", "isolated"),
            ("ghost", "gamma"),
        ]);
        let mut edges = fx.edges.clone();
        edges.push(edge("g1", "ghost", "src/gamma/g1.py", 1));
        assert_eq!(
            measure_coupling(Some(&fx.boundaries), &fx.nodes, &edges, &view, true),
            CouplingOutcome::Undefined(CouplingUndefined::EdgeEndpointNotIndexed {
                graph: EdgeGraph::Python,
                node: "ghost".to_string(),
            })
        );
    }

    #[test]
    fn empty_complete_graph_is_observed_zero_population() {
        let view = TestView::new(&[]);
        let report = observed(measure_coupling(
            Some(&["alpha".to_string()]),
            &[],
            &[],
            &view,
            true,
        ));
        assert_eq!(report.modules.len(), 1);
        assert_eq!(report.modules[0].ca, 0);
        assert_eq!(report.modules[0].ce, 0);
        assert_eq!(report.modules[0].instability, None);
        assert!(report.histogram.is_empty());
        assert!(report.top.is_empty());
    }

    #[test]
    fn top_twenty_truncates_with_stable_tie_break() {
        let mut ids: Vec<String> = (0..25).map(|i| format!("s{i:02}")).collect();
        ids.push("t".to_string());
        let files: Vec<String> = ids.iter().map(|id| format!("src/{id}.py")).collect();
        let nodes: Vec<CouplingNode<'_>> = ids
            .iter()
            .zip(&files)
            .map(|(id, file)| CouplingNode { id, file })
            .collect();
        let pairs: Vec<(String, String)> = ids[..25]
            .iter()
            .map(|id| (id.clone(), "t".to_string()))
            .collect();
        let mut view_map: Vec<(String, String)> = ids[..25]
            .iter()
            .map(|id| (id.clone(), "many".to_string()))
            .collect();
        view_map.push(("t".to_string(), "target".to_string()));
        let view = TestView {
            map: view_map.into_iter().collect(),
        };
        let edges: Vec<EdgeDeclaration<'_>> = pairs
            .iter()
            .zip(ids.iter())
            .map(|((from, to), _)| {
                let file = &files[ids.iter().position(|id| id == from).expect("source id")];
                EdgeDeclaration::new(from, to, file, 1, 1)
            })
            .collect();
        let boundaries = ["many".to_string(), "target".to_string()];
        let report = observed(measure_coupling(
            Some(&boundaries),
            &nodes,
            &edges,
            &view,
            true,
        ));
        assert_eq!(report.top.len(), TOP_LIMIT);
        assert_eq!(report.top[0].file, "src/s00.py");
        assert_eq!(report.top[19].file, "src/s19.py");
        assert!(!report.top.iter().any(|row| row.file == "src/s20.py"));
        assert_eq!(report.histogram.get(&1), Some(&25));
    }
}
