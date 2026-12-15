//! Report-only audit metrics over the declared facts a
//! protected check already binds: module coupling and file
//! fan-out from the declared direct-edge graph, and the
//! per-use-case change surface from the approved scope seam
//! over the resolved tree diff.
//!
//! Boundaries and the topology binding are read at the base
//! commit only, through the same edge gate the check loads;
//! graphs are built from the head tree. The use case and its
//! seam are read at the caller-supplied approved scope commit,
//! never from the candidate head or the worktree, and the
//! resolved `--changed` base must match the approved manifest
//! base, exactly as a scope check requires. The seam used for
//! measurement is the approved seam as recorded there; the
//! widening denial of the seam leg is a judgement, not a
//! measurement input, and is not applied here.
//!
//! This module produces no finding, no counter, and no
//! verdict: it never joins a report and never changes a
//! `check` or `doctor` outcome. A metric with no declared
//! boundary, no complete graph, no use case, or no approved
//! seam is reported `Undefined` with its reason, never as a
//! fabricated zero; an observed zero stays a number inside an
//! observed report. Only input that cannot be resolved at all
//! (repository, base, head, or an explicitly requested approved
//! scope manifest) is an error for the caller to reject.

use std::path::Path;

use swe_check::coupling::{CouplingNode, measure_coupling};
use swe_check::edge_policy::EdgeDeclaration;
use swe_check::seam::change_surface::{ChangeEntry, ChangeKind, UcSeam, measure_change_surface};

/// Coupling outcome types re-exported for report rendering by
/// callers that measure through this module.
pub use swe_check::coupling::{
    CouplingOutcome, CouplingReport, CouplingUndefined, FileFanout, ModuleCoupling,
};
/// Graph kind of a coupling outcome.
pub use swe_check::edge_policy::EdgeGraph;
/// Change surface outcome re-exported for report rendering.
pub use swe_check::seam::change_surface::{ChangeSurfaceOutcome, ChangeSurfaceUndefined};
use swe_context::cargo_graph;
use swe_context::python as python_graph;
use swe_context::scope_diff::{ScopeEntry, ScopeStatus, collect_trees};
use swe_policy::scope::ScopeManifest;

use crate::edge_policy::{CargoView, EdgeGate, PythonView, load_gate};
use crate::scope::{ScopeRequest, show_bytes};
use crate::seam_check::read_seam;

/// One report-only audit over the resolved base..head pair:
/// one coupling outcome per graph kind (Python first, then
/// Cargo, always both) plus the change surface for the
/// approved use case, when one was requested.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditReport {
    pub base_oid: String,
    pub head_oid: String,
    pub coupling: Vec<CouplingOutcome>,
    pub change_surface: ChangeSurfaceOutcome,
}

/// Audit the tree-to-tree change `base`..`head` in the
/// repository containing `cwd`. `head` defaults to `HEAD`.
///
/// `Err` is reserved for unresolvable input; every missing
/// fact is an `Undefined` outcome inside the report.
pub fn audit(
    cwd: &Path,
    base: &str,
    head: Option<&str>,
    scope: Option<ScopeRequest<'_>>,
) -> Result<AuditReport, String> {
    let root = swe_context::git::repo_root(cwd)
        .map_err(|err| format!("cannot resolve repository root: {err}"))?;
    let base_oid = swe_context::git::resolve_commit(&root, base)
        .map_err(|err| format!("cannot resolve base {base:?}: {err}"))?;
    let head_rev = head.unwrap_or("HEAD");
    let head_oid = swe_context::git::resolve_commit(&root, head_rev)
        .map_err(|err| format!("cannot resolve head {head_rev:?}: {err}"))?;
    let coupling = coupling_outcomes(&root, &base_oid, &head_oid);
    let change_surface = change_surface_outcome(&root, &base_oid, &head_oid, scope)?;
    Ok(AuditReport {
        base_oid,
        head_oid,
        coupling,
        change_surface,
    })
}

/// [`audit`] from the repository containing the current directory.
pub fn audit_current(
    base: &str,
    head: Option<&str>,
    scope: Option<ScopeRequest<'_>>,
) -> Result<AuditReport, String> {
    let cwd = std::env::current_dir()
        .map_err(|err| format!("cannot determine current directory: {err}"))?;
    audit(&cwd, base, head, scope)
}

fn missing_boundary(graph: EdgeGraph) -> CouplingOutcome {
    CouplingOutcome::Undefined(CouplingUndefined::MissingBoundary { graph })
}

/// Coupling for both graph kinds, Python first. A graph with no
/// declared boundary at the base is `MissingBoundary`; a bound
/// policy whose binding could not load is `InvalidInput` for
/// the requested graphs and missing-boundary for the rest.
fn coupling_outcomes(root: &Path, base_oid: &str, head_oid: &str) -> Vec<CouplingOutcome> {
    let mut outcomes = Vec::with_capacity(2);
    match load_gate(root, base_oid) {
        EdgeGate::Disabled => {
            outcomes.push(missing_boundary(EdgeGraph::Python));
            outcomes.push(missing_boundary(EdgeGraph::Cargo));
        }
        EdgeGate::Failed { reason, graphs } => {
            for graph in [EdgeGraph::Python, EdgeGraph::Cargo] {
                let requested = graphs.iter().any(|requested| {
                    matches!(
                        (requested, graph),
                        (
                            swe_policy::edge_policy::EdgeGraph::Python,
                            EdgeGraph::Python
                        ) | (swe_policy::edge_policy::EdgeGraph::Cargo, EdgeGraph::Cargo)
                    )
                });
                if requested {
                    outcomes.push(CouplingOutcome::Undefined(
                        CouplingUndefined::InvalidInput {
                            graph,
                            reason: reason.clone(),
                        },
                    ));
                } else {
                    outcomes.push(missing_boundary(graph));
                }
            }
        }
        EdgeGate::Bound(prepared) => {
            match &prepared.policy.python {
                Some(py) => outcomes.push(python_outcome(root, head_oid, py)),
                None => outcomes.push(missing_boundary(EdgeGraph::Python)),
            }
            match &prepared.policy.cargo {
                Some(ca) => outcomes.push(cargo_outcome(root, head_oid, ca)),
                None => outcomes.push(missing_boundary(EdgeGraph::Cargo)),
            }
        }
    }
    outcomes
}

fn python_outcome(
    root: &Path,
    head_oid: &str,
    py: &swe_policy::edge_policy::PythonEdgePolicy,
) -> CouplingOutcome {
    let graph = match python_graph::build_graph_at_oid(root, head_oid, &py.import_root) {
        Ok(graph) => graph,
        Err(_) => {
            return CouplingOutcome::Undefined(CouplingUndefined::PartialGraph {
                graph: EdgeGraph::Python,
            });
        }
    };
    let nodes: Vec<CouplingNode<'_>> = graph
        .modules
        .iter()
        .map(|(id, file)| CouplingNode { id, file })
        .collect();
    let edges: Vec<EdgeDeclaration<'_>> = graph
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
    let boundaries: Vec<String> = py.boundaries.keys().cloned().collect();
    let view = PythonView { policy: py };
    measure_coupling(Some(&boundaries), &nodes, &edges, &view, true)
}

fn cargo_outcome(
    root: &Path,
    head_oid: &str,
    ca: &swe_policy::edge_policy::CargoEdgePolicy,
) -> CouplingOutcome {
    let graph = match cargo_graph::build_graph_at_oid(root, head_oid) {
        Ok(graph) => graph,
        Err(_) => {
            return CouplingOutcome::Undefined(CouplingUndefined::PartialGraph {
                graph: EdgeGraph::Cargo,
            });
        }
    };
    let nodes: Vec<CouplingNode<'_>> = graph
        .nodes
        .keys()
        .map(|id| CouplingNode { id, file: id })
        .collect();
    let edges: Vec<EdgeDeclaration<'_>> = graph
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
    let boundaries: Vec<String> = ca.boundaries.keys().cloned().collect();
    let view = CargoView { policy: ca };
    measure_coupling(Some(&boundaries), &nodes, &edges, &view, true)
}

fn change_kind(status: ScopeStatus) -> ChangeKind {
    match status {
        ScopeStatus::Added => ChangeKind::Added,
        ScopeStatus::Deleted => ChangeKind::Deleted,
        ScopeStatus::Modified => ChangeKind::Modified,
        ScopeStatus::Renamed => ChangeKind::Renamed,
        ScopeStatus::Copied => ChangeKind::Copied,
        ScopeStatus::TypeChanged => ChangeKind::TypeChanged,
    }
}

/// Change surface over the resolved base..head tree diff. With
/// no scope requested there is no use case to attribute paths
/// to. With one, the manifest and seam are read at the approved
/// scope commit; a manifest that cannot be resolved or parsed,
/// or a changed base that does not match the manifest base, is
/// an error, while a use case with no approved seam (or a seam
/// that cannot be read as one) is an undefined measurement.
fn change_surface_outcome(
    root: &Path,
    base_oid: &str,
    head_oid: &str,
    scope: Option<ScopeRequest<'_>>,
) -> Result<ChangeSurfaceOutcome, String> {
    let Some(request) = scope else {
        return Ok(measure_change_surface(None, None, &[], false));
    };
    let scope_oid = swe_context::git::resolve_commit(root, request.scope_ref).map_err(|err| {
        format!(
            "cannot resolve approved scope ref {:?}: {err}",
            request.scope_ref
        )
    })?;
    let manifest_path = format!(".swe/scope/{}.toml", request.task);
    let manifest_bytes = show_bytes(root, &scope_oid, &manifest_path).ok_or_else(|| {
        format!(
            "no approved scope manifest at {manifest_path} in scope ref {}",
            request.scope_ref
        )
    })?;
    let manifest_text = String::from_utf8(manifest_bytes)
        .map_err(|_| format!("approved scope manifest {manifest_path} is not UTF-8"))?;
    let manifest = ScopeManifest::parse(&manifest_text)
        .map_err(|err| format!("approved scope manifest is invalid: {err}"))?;
    if manifest.base != base_oid {
        return Err(format!(
            "changed base {base_oid} does not match approved manifest base {}",
            manifest.base
        ));
    }
    let Some(uc) = manifest.uc.clone() else {
        return Ok(measure_change_surface(None, None, &[], false));
    };
    let seam = match read_seam(root, &scope_oid, &uc) {
        None => None,
        Some(Ok(seam)) => Some(seam),
        Some(Err(reason)) => {
            return Ok(ChangeSurfaceOutcome::Undefined(
                ChangeSurfaceUndefined::InvalidSeam { uc, reason },
            ));
        }
    };
    let diff = collect_trees(root, base_oid, head_oid)
        .map_err(|err| format!("cannot collect changed paths: {err}"))?;
    let entries: Vec<ChangeEntry<'_>> = diff
        .entries()
        .map(|entry: ScopeEntry<'_>| {
            ChangeEntry::new(change_kind(entry.status), entry.old_path, entry.path)
        })
        .collect();
    let allow: Vec<&str> = seam
        .as_ref()
        .map(|seam| seam.allow.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let deny: Vec<&str> = seam
        .as_ref()
        .map(|seam| seam.deny.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let exclude: Vec<&str> = seam
        .as_ref()
        .map(|seam| seam.exclude.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let seam_ref = seam.as_ref().map(|seam| UcSeam {
        uc: &seam.uc,
        allow: &allow,
        deny: &deny,
        exclude: &exclude,
    });
    Ok(measure_change_surface(Some(&uc), seam_ref, &entries, true))
}

#[cfg(test)]
mod tests;
