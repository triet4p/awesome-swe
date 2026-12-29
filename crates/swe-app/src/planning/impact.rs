//! Safe, verifier-specific impact selection from the obligation ledger.
//!
//! Only a verifier explicitly assigned Python dependency-closure granularity
//! uses the Python import graph. Other granularities remain distinct and are
//! never inferred from that graph. A missing or incomplete graph either widens
//! to an explicitly permitted root or keeps the original obligation with a gap.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use swe_context::python::{self, ImportGraph};
use swe_context::scope_diff::ScopeDiff;

use super::obligations::{
    Applicability, KnowledgeDomain, LedgerChangedSet, Obligation, ObligationClass,
    ObligationLedger, ObligationScope, UnresolvedPart,
};

/// The granularity a verifier has declared for its obligation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeGranularity {
    /// Changed lines are not available from `ScopeDiff`; retain the obligation.
    ChangedLines,
    /// File-local coverage; retain the verifier's supplied target contract.
    FileLocal,
    /// Reverse-consumer closure, supported only for Python import roots here.
    DependencyClosure,
    /// The complete declared root is the contract; never trim it by graph reachability.
    TypeRoot,
    /// The complete repository is required.
    WholeTree,
    /// A stage-scoped obligation, kept separate from source impact.
    Stage,
    /// A history-scoped obligation, kept separate from source impact.
    History,
    /// Candidate-review scope, kept separate from source impact.
    CandidateReview,
}

/// Permission available if a requested dependency graph cannot be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideningPermission {
    /// Keep the original obligation and report an incomplete impact.
    None,
    /// Caller policy establishes the declared root as a safe cover for this obligation.
    DeclaredRoot,
    /// The verifier may safely cover the whole repository.
    WholeTree,
}

/// Evidence that the verifier's own contract permits narrowing to import consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NarrowingProof {
    Unproven,
    VerifierContract,
}

/// Evidence that the per-root graph covers every relevant consumer, not just
/// imports that the static index resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumerCoverageProof {
    Unproven,
    /// The caller established that unindexed, dynamic, and cross-root consumers
    /// are represented or otherwise ruled out for all declared roots.
    CompleteForDeclaredRoots,
}

/// Resulting consumer-coverage state. Graph parsing alone is not coverage proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsumerCoverageState {
    ProvenForDeclaredRoots,
    Unproven { detail: String },
}

/// An explicit verifier-to-obligation contract supplied by the planner.
///
/// `obligation_index` is an index into the exact `ObligationLedger` passed to
/// [`derive`]. `language` and `roots` are consulted only for dependency closure
/// or full-root contracts; Python graph coverage never applies to another language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifierScope {
    pub obligation_index: usize,
    pub verifier: String,
    pub granularity: ScopeGranularity,
    pub language: Option<String>,
    pub roots: Vec<String>,
    pub narrowing_proof: NarrowingProof,
    pub consumer_coverage_proof: ConsumerCoverageProof,
    pub widening: WideningPermission,
}

/// A concrete target chosen without changing the ledger obligation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScopeTarget {
    Target(String),
    File(String),
    Root(String),
    WholeTree,
}

/// The scope selected for one obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeSelection {
    /// Keep the ledger's original `ObligationScope` unchanged.
    Original,
    /// Use the explicit targets here; an empty vector is a proven empty result.
    Targets(Vec<ScopeTarget>),
}

/// Successful indexing means the tree parsed, not that all consumers were found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphSideState {
    Complete,
    Failed { detail: String },
    Unavailable { detail: String },
}

/// Parse/index completeness is kept independently for base and head trees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphCompleteness {
    pub base: GraphSideState,
    pub head: GraphSideState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootDisposition {
    Closure,
    Widened { to: ScopeTarget, reason: String },
    Gap { reason: String },
}

/// Impact evidence for one declared Python import root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootImpact {
    pub root: String,
    pub graph: GraphCompleteness,
    pub consumer_coverage: ConsumerCoverageState,
    pub targets: Vec<String>,
    pub disposition: RootDisposition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GapReason {
    MissingVerifierScope,
    DuplicateVerifierScope,
    VerifierMismatch,
    UnknownApplicability,
    UnsupportedGraphLanguage { language: Option<String> },
    MissingImportRoots,
    ScopeDiffUnavailable,
    ScopeDiffMismatch,
    GraphIncomplete { roots: Vec<String> },
    ConsumerCoverageUnproven { roots: Vec<String> },
    NarrowingUnproven { roots: Vec<String> },
    UnsupportedScopeDomain { domain: KnowledgeDomain },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImpactGap {
    pub obligation_index: usize,
    pub reason: GapReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpactDisposition {
    Preserved,
    NotApplicable,
    GraphClosure,
    TypeRoot,
    WholeTree,
    Widened,
    Gap,
}

/// One ledger obligation and its independent impact result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationImpact<'a> {
    pub obligation_index: usize,
    pub obligation: &'a Obligation,
    pub granularity: Option<ScopeGranularity>,
    pub selection: ScopeSelection,
    pub roots: Vec<RootImpact>,
    pub disposition: ImpactDisposition,
}

/// Impact selection from one immutable obligation ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImpactPlan<'a> {
    pub obligations: Vec<ObligationImpact<'a>>,
    pub gaps: Vec<ImpactGap>,
    /// Existing ledger gaps remain visible to downstream planning.
    pub ledger_unresolved: &'a [UnresolvedPart],
}

/// Inputs for deriving a verifier-specific impact plan.
pub struct ImpactRequest<'a> {
    pub ledger: &'a ObligationLedger,
    pub scope_diff: Option<&'a ScopeDiff>,
    pub repository: &'a Path,
    pub verifier_scopes: &'a [VerifierScope],
}

/// Derive impact selections while retaining every original ledger obligation.
///
/// Scope-diff paths and graph roots are bound to the ledger's complete base/head
/// changed set before graph analysis. A failed graph never produces a partial
/// dependency closure: it widens as permitted or leaves the original scope with
/// an explicit gap.
pub fn derive<'a>(request: ImpactRequest<'a>) -> ImpactPlan<'a> {
    let diff_state = match request.scope_diff {
        None => DiffState::Unavailable(GapReason::ScopeDiffUnavailable),
        Some(diff) => match scope_diff_matches_ledger(request.ledger, diff) {
            Ok(()) => DiffState::Ready(diff),
            Err(reason) => DiffState::Unavailable(reason),
        },
    };
    let mut graph_cache = BTreeMap::<String, RootAnalysis>::new();
    let mut obligations = Vec::with_capacity(request.ledger.obligations.len());
    let mut gaps = Vec::new();

    for (obligation_index, obligation) in request.ledger.obligations.iter().enumerate() {
        if obligation.applicability == Applicability::NotApplicable {
            obligations.push(ObligationImpact {
                obligation_index,
                obligation,
                granularity: None,
                selection: ScopeSelection::Original,
                roots: Vec::new(),
                disposition: ImpactDisposition::NotApplicable,
            });
            continue;
        }
        if obligation.class != ObligationClass::Required {
            obligations.push(ObligationImpact {
                obligation_index,
                obligation,
                granularity: None,
                selection: ScopeSelection::Original,
                roots: Vec::new(),
                disposition: ImpactDisposition::Preserved,
            });
            continue;
        }
        if obligation.applicability == Applicability::Unknown {
            gaps.push(ImpactGap {
                obligation_index,
                reason: GapReason::UnknownApplicability,
            });
            obligations.push(gap_impact(obligation_index, obligation, None));
            continue;
        }

        let mut matching_scopes = request
            .verifier_scopes
            .iter()
            .filter(|scope| scope.obligation_index == obligation_index);
        let Some(scope) = matching_scopes.next() else {
            gaps.push(ImpactGap {
                obligation_index,
                reason: GapReason::MissingVerifierScope,
            });
            obligations.push(gap_impact(obligation_index, obligation, None));
            continue;
        };
        if matching_scopes.next().is_some() {
            gaps.push(ImpactGap {
                obligation_index,
                reason: GapReason::DuplicateVerifierScope,
            });
            obligations.push(gap_impact(
                obligation_index,
                obligation,
                Some(scope.granularity),
            ));
            continue;
        }
        if obligation
            .axis
            .as_ref()
            .is_some_and(|axis| axis.verifier != scope.verifier)
        {
            gaps.push(ImpactGap {
                obligation_index,
                reason: GapReason::VerifierMismatch,
            });
            obligations.push(gap_impact(
                obligation_index,
                obligation,
                Some(scope.granularity),
            ));
            continue;
        }

        match scope.granularity {
            ScopeGranularity::TypeRoot => {
                if let Some(domain) = unsupported_scope_domain(&obligation.scope) {
                    gaps.push(ImpactGap {
                        obligation_index,
                        reason: GapReason::UnsupportedScopeDomain { domain },
                    });
                    obligations.push(gap_impact(
                        obligation_index,
                        obligation,
                        Some(scope.granularity),
                    ));
                    continue;
                }
                let roots = unique_strings(&scope.roots);
                if roots.is_empty() {
                    gaps.push(ImpactGap {
                        obligation_index,
                        reason: GapReason::MissingImportRoots,
                    });
                    obligations.push(gap_impact(
                        obligation_index,
                        obligation,
                        Some(scope.granularity),
                    ));
                } else {
                    let mut selected = roots
                        .into_iter()
                        .map(ScopeTarget::Root)
                        .collect::<BTreeSet<_>>();
                    add_declared_targets(&obligation.scope, &mut selected);
                    obligations.push(ObligationImpact {
                        obligation_index,
                        obligation,
                        granularity: Some(scope.granularity),
                        selection: ScopeSelection::Targets(normalized_targets(selected)),
                        roots: Vec::new(),
                        disposition: ImpactDisposition::TypeRoot,
                    });
                }
            }
            ScopeGranularity::WholeTree => obligations.push(ObligationImpact {
                obligation_index,
                obligation,
                granularity: Some(scope.granularity),
                selection: ScopeSelection::Targets(vec![ScopeTarget::WholeTree]),
                roots: Vec::new(),
                disposition: ImpactDisposition::WholeTree,
            }),
            ScopeGranularity::DependencyClosure => {
                if let Some(domain) = unsupported_scope_domain(&obligation.scope) {
                    gaps.push(ImpactGap {
                        obligation_index,
                        reason: GapReason::UnsupportedScopeDomain { domain },
                    });
                    obligations.push(gap_impact(
                        obligation_index,
                        obligation,
                        Some(scope.granularity),
                    ));
                    continue;
                }
                if scope.language.as_deref() != Some("python") {
                    gaps.push(ImpactGap {
                        obligation_index,
                        reason: GapReason::UnsupportedGraphLanguage {
                            language: scope.language.clone(),
                        },
                    });
                    obligations.push(gap_impact(
                        obligation_index,
                        obligation,
                        Some(scope.granularity),
                    ));
                    continue;
                }
                let roots = unique_strings(&scope.roots);
                if roots.is_empty() {
                    gaps.push(ImpactGap {
                        obligation_index,
                        reason: GapReason::MissingImportRoots,
                    });
                    obligations.push(gap_impact(
                        obligation_index,
                        obligation,
                        Some(scope.granularity),
                    ));
                    continue;
                }

                let mut root_impacts = Vec::with_capacity(roots.len());
                let mut selected = BTreeSet::new();
                add_declared_targets(&obligation.scope, &mut selected);
                let mut failed_roots = Vec::new();
                let mut widened = false;
                for root in roots {
                    let analysis =
                        graph_cache
                            .entry(root.clone())
                            .or_insert_with(|| match &diff_state {
                                DiffState::Ready(diff) => {
                                    analyze_root(request.repository, diff, &root)
                                }
                                DiffState::Unavailable(reason) => {
                                    RootAnalysis::unavailable(reason.clone())
                                }
                            });
                    let (root_impact, root_targets) = resolve_root(
                        &root,
                        analysis,
                        scope.narrowing_proof,
                        scope.consumer_coverage_proof,
                        scope.widening,
                    );
                    if matches!(root_impact.disposition, RootDisposition::Gap { .. }) {
                        failed_roots.push(root.clone());
                    }
                    if matches!(root_impact.disposition, RootDisposition::Widened { .. }) {
                        widened = true;
                    }
                    selected.extend(root_targets);
                    root_impacts.push(root_impact);
                }

                if !failed_roots.is_empty() {
                    let reason = if root_impacts
                        .iter()
                        .any(|root| !graphs_complete(&root.graph))
                    {
                        GapReason::GraphIncomplete {
                            roots: failed_roots,
                        }
                    } else if root_impacts.iter().any(|root| {
                        matches!(
                            &root.consumer_coverage,
                            ConsumerCoverageState::Unproven { .. }
                        )
                    }) {
                        GapReason::ConsumerCoverageUnproven {
                            roots: failed_roots,
                        }
                    } else {
                        GapReason::NarrowingUnproven {
                            roots: failed_roots,
                        }
                    };
                    gaps.push(ImpactGap {
                        obligation_index,
                        reason,
                    });
                    obligations.push(ObligationImpact {
                        obligation_index,
                        obligation,
                        granularity: Some(scope.granularity),
                        // Do not use partial successful roots after a gap.
                        selection: ScopeSelection::Original,
                        roots: root_impacts,
                        disposition: ImpactDisposition::Gap,
                    });
                } else {
                    let targets = normalized_targets(selected);
                    obligations.push(ObligationImpact {
                        obligation_index,
                        obligation,
                        granularity: Some(scope.granularity),
                        selection: ScopeSelection::Targets(targets),
                        roots: root_impacts,
                        disposition: if widened {
                            ImpactDisposition::Widened
                        } else {
                            ImpactDisposition::GraphClosure
                        },
                    });
                }
            }
            ScopeGranularity::ChangedLines
            | ScopeGranularity::FileLocal
            | ScopeGranularity::Stage
            | ScopeGranularity::History
            | ScopeGranularity::CandidateReview => obligations.push(ObligationImpact {
                obligation_index,
                obligation,
                granularity: Some(scope.granularity),
                selection: ScopeSelection::Original,
                roots: Vec::new(),
                disposition: ImpactDisposition::Preserved,
            }),
        }
    }

    ImpactPlan {
        obligations,
        gaps,
        ledger_unresolved: &request.ledger.unresolved,
    }
}

fn gap_impact<'a>(
    obligation_index: usize,
    obligation: &'a Obligation,
    granularity: Option<ScopeGranularity>,
) -> ObligationImpact<'a> {
    ObligationImpact {
        obligation_index,
        obligation,
        granularity,
        selection: ScopeSelection::Original,
        roots: Vec::new(),
        disposition: ImpactDisposition::Gap,
    }
}

fn unsupported_scope_domain(scope: &ObligationScope) -> Option<KnowledgeDomain> {
    match scope {
        ObligationScope::Targets(_) | ObligationScope::Domain(KnowledgeDomain::PythonTargets) => {
            None
        }
        ObligationScope::Domain(domain) => Some(domain.clone()),
    }
}

fn add_declared_targets(scope: &ObligationScope, targets: &mut BTreeSet<ScopeTarget>) {
    if let ObligationScope::Targets(paths) = scope {
        targets.extend(paths.iter().cloned().map(ScopeTarget::Target));
    }
}

fn unique_strings(values: &[String]) -> Vec<String> {
    values
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn normalized_targets(targets: BTreeSet<ScopeTarget>) -> Vec<ScopeTarget> {
    if targets.contains(&ScopeTarget::WholeTree) {
        vec![ScopeTarget::WholeTree]
    } else {
        targets.into_iter().collect()
    }
}

enum DiffState<'a> {
    Ready(&'a ScopeDiff),
    Unavailable(GapReason),
}

fn scope_diff_matches_ledger(ledger: &ObligationLedger, diff: &ScopeDiff) -> Result<(), GapReason> {
    let LedgerChangedSet::Complete {
        paths, base, head, ..
    } = &ledger.changed_set
    else {
        return Err(GapReason::ScopeDiffUnavailable);
    };
    if base.0 != diff.base_oid()
        || head.0 != diff.head_oid()
        || ledger
            .identity
            .base
            .as_ref()
            .map_or(true, |identity| identity.value.0 != diff.base_oid())
        || ledger
            .identity
            .head
            .as_ref()
            .map_or(true, |identity| identity.value.0 != diff.head_oid())
    {
        return Err(GapReason::ScopeDiffMismatch);
    }

    let ledger_paths = paths.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let diff_paths = diff.paths().collect::<BTreeSet<_>>();
    if ledger_paths.len() != paths.len() || ledger_paths != diff_paths {
        return Err(GapReason::ScopeDiffMismatch);
    }
    Ok(())
}

struct RootAnalysis {
    graph: GraphCompleteness,
    target_paths: Option<Vec<String>>,
}

impl RootAnalysis {
    fn unavailable(reason: GapReason) -> Self {
        let detail = format!("scope diff is unavailable: {reason:?}");
        Self {
            graph: GraphCompleteness {
                base: GraphSideState::Unavailable {
                    detail: detail.clone(),
                },
                head: GraphSideState::Unavailable { detail },
            },
            target_paths: None,
        }
    }
}

fn analyze_root(repository: &Path, diff: &ScopeDiff, root: &str) -> RootAnalysis {
    let base = python::build_graph_at_oid(repository, diff.base_oid(), root)
        .map_err(|error| error.to_string());
    let head = python::build_graph_at_oid(repository, diff.head_oid(), root)
        .map_err(|error| error.to_string());
    let graph = GraphCompleteness {
        base: graph_side_state(&base),
        head: graph_side_state(&head),
    };
    let target_paths = match (&base, &head) {
        (Ok(base_graph), Ok(head_graph)) => {
            Some(dependency_paths(diff, root, base_graph, head_graph))
        }
        _ => None,
    };
    RootAnalysis {
        graph,
        target_paths,
    }
}

fn graph_side_state(graph: &Result<ImportGraph, String>) -> GraphSideState {
    match graph {
        Ok(_) => GraphSideState::Complete,
        Err(detail) => GraphSideState::Failed {
            detail: detail.clone(),
        },
    }
}

fn resolve_root(
    root: &str,
    analysis: &RootAnalysis,
    narrowing_proof: NarrowingProof,
    coverage_proof: ConsumerCoverageProof,
    widening: WideningPermission,
) -> (RootImpact, Vec<ScopeTarget>) {
    let coverage = match (&analysis.target_paths, coverage_proof) {
        (Some(_), ConsumerCoverageProof::CompleteForDeclaredRoots) => {
            ConsumerCoverageState::ProvenForDeclaredRoots
        }
        (Some(_), ConsumerCoverageProof::Unproven) => ConsumerCoverageState::Unproven {
            detail: "the import graph omits unindexed imports and does not prove dynamic or cross-root consumer coverage".into(),
        },
        (None, _) => ConsumerCoverageState::Unproven {
            detail: graph_failure_reason(&analysis.graph),
        },
    };

    if narrowing_proof == NarrowingProof::VerifierContract
        && coverage == ConsumerCoverageState::ProvenForDeclaredRoots
    {
        let paths = analysis
            .target_paths
            .as_ref()
            .expect("proven coverage requires both graphs to be indexed");
        return (
            RootImpact {
                root: root.to_string(),
                graph: analysis.graph.clone(),
                consumer_coverage: coverage,
                targets: paths.clone(),
                disposition: RootDisposition::Closure,
            },
            paths.iter().cloned().map(ScopeTarget::File).collect(),
        );
    }

    let reason = match &coverage {
        ConsumerCoverageState::ProvenForDeclaredRoots => {
            "consumer coverage is proven, but the verifier contract did not prove safe narrowing"
                .to_string()
        }
        ConsumerCoverageState::Unproven { detail } => detail.clone(),
    };
    match widening {
        WideningPermission::None => (
            RootImpact {
                root: root.to_string(),
                graph: analysis.graph.clone(),
                consumer_coverage: coverage,
                targets: Vec::new(),
                disposition: RootDisposition::Gap {
                    reason: reason.clone(),
                },
            },
            Vec::new(),
        ),
        WideningPermission::DeclaredRoot => {
            let target = ScopeTarget::Root(root.to_string());
            (
                RootImpact {
                    root: root.to_string(),
                    graph: analysis.graph.clone(),
                    consumer_coverage: coverage,
                    targets: Vec::new(),
                    disposition: RootDisposition::Widened {
                        to: target.clone(),
                        reason,
                    },
                },
                vec![target],
            )
        }
        WideningPermission::WholeTree => (
            RootImpact {
                root: root.to_string(),
                graph: analysis.graph.clone(),
                consumer_coverage: coverage,
                targets: Vec::new(),
                disposition: RootDisposition::Widened {
                    to: ScopeTarget::WholeTree,
                    reason,
                },
            },
            vec![ScopeTarget::WholeTree],
        ),
    }
}

fn graphs_complete(graph: &GraphCompleteness) -> bool {
    matches!(&graph.base, GraphSideState::Complete)
        && matches!(&graph.head, GraphSideState::Complete)
}

fn graph_failure_reason(graph: &GraphCompleteness) -> String {
    let mut failures = Vec::new();
    for (side, state) in [("base", &graph.base), ("head", &graph.head)] {
        match state {
            GraphSideState::Complete => {}
            GraphSideState::Failed { detail } | GraphSideState::Unavailable { detail } => {
                failures.push(format!("{side}: {detail}"));
            }
        }
    }
    failures.join("; ")
}

fn dependency_paths(
    diff: &ScopeDiff,
    root: &str,
    base: &ImportGraph,
    head: &ImportGraph,
) -> Vec<String> {
    let root_paths = diff
        .paths()
        .filter(|path| path_is_under_root(path, root))
        .collect::<BTreeSet<_>>();
    let mut impacted = root_paths
        .iter()
        .map(|path| (*path).to_string())
        .collect::<BTreeSet<_>>();
    add_reverse_consumers(base, &root_paths, &mut impacted);
    add_reverse_consumers(head, &root_paths, &mut impacted);
    impacted.into_iter().collect()
}

fn path_is_under_root(path: &str, root: &str) -> bool {
    let root = root.trim_start_matches("./").trim_end_matches('/');
    root.is_empty()
        || root == "."
        || path == root
        || path
            .strip_prefix(root)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn add_reverse_consumers(
    graph: &ImportGraph,
    changed_paths: &BTreeSet<&str>,
    impacted: &mut BTreeSet<String>,
) {
    let mut reverse = BTreeMap::<&str, Vec<&str>>::new();
    for edge in &graph.edges {
        reverse
            .entry(edge.to.as_str())
            .or_default()
            .push(edge.from.as_str());
    }

    let mut queue = VecDeque::new();
    let mut seen = BTreeSet::new();
    for (module, path) in &graph.modules {
        if changed_paths.contains(path.as_str()) && seen.insert(module.as_str()) {
            queue.push_back(module.as_str());
        }
    }
    while let Some(module) = queue.pop_front() {
        if let Some(path) = graph.modules.get(module) {
            impacted.insert(path.clone());
        }
        if let Some(consumers) = reverse.get(module) {
            for consumer in consumers {
                if seen.insert(*consumer) {
                    queue.push_back(consumer);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests;
