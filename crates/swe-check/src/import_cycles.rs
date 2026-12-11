//! New-import cycle ratchet over resolved module edges.
//!
//! The caller supplies the base-side and head-side internal import
//! edges. Only edges present in head but absent in base are judged:
//! an edge that closes a cycle in the head graph through the head
//! edges produces one finding stamped with the caller's binding and
//! carrying the closing cycle path. Edge identity is the
//! `(from, to)` module pair only, so moving an existing import to a
//! different line, repeating it, or deleting edges never counts as
//! new, and a pre-existing cycle with no new edge stays clean.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::error::Error;
use std::fmt;

/// Typed rule binding supplied by the caller from the rule catalog:
/// the id and severity stamped on every finding this predicate
/// produces. The predicate itself owns no rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportCycleBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// One resolved internal import edge on one side (base or head):
/// module `from` imports module `to` at `path` (`line`/`column` to
/// `end_line`/`end_column`, 1-based) in that side's source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEdge {
    pub from: String,
    pub to: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

impl ImportEdge {
    pub fn new(
        from: impl Into<String>,
        to: impl Into<String>,
        path: impl Into<String>,
        line: u32,
        column: u32,
    ) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            path: path.into(),
            line,
            column,
            end_line: line,
            end_column: column,
        }
    }

    fn identity(&self) -> (String, String) {
        (self.from.clone(), self.to.clone())
    }

    fn span_key(&self) -> (&str, u32, u32, u32, u32) {
        (
            self.path.as_str(),
            self.line,
            self.column,
            self.end_line,
            self.end_column,
        )
    }
}

/// One new head edge that closes a cycle in the head import graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportCycleFinding {
    pub rule_id: String,
    pub severity: String,
    /// Repository-relative path of the head import that is new.
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    /// Module containing the new import.
    pub from: String,
    /// Module the new import resolves to.
    pub to: String,
    /// Closing cycle, starting and ending at `from`:
    /// `from -> to -> ... -> from`.
    pub cycle: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportCycleError {
    /// An edge names an empty module; it cannot be judged.
    EmptyModuleName { path: String },
}

impl fmt::Display for ImportCycleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyModuleName { path } => {
                write!(f, "import edge in '{path}' has an empty module name")
            }
        }
    }
}

impl Error for ImportCycleError {}

pub type Result<T, E = ImportCycleError> = std::result::Result<T, E>;

fn normalized(edge: &ImportEdge) -> Result<ImportEdge> {
    let from = edge.from.trim();
    let to = edge.to.trim();
    if from.is_empty() || to.is_empty() {
        return Err(ImportCycleError::EmptyModuleName {
            path: edge.path.clone(),
        });
    }
    let mut normalized = edge.clone();
    normalized.from = from.to_string();
    normalized.to = to.to_string();
    Ok(normalized)
}

/// Deduplicate edges on `(from, to)`, keeping the earliest span.
fn dedupe(edges: &[ImportEdge]) -> Result<BTreeMap<(String, String), ImportEdge>> {
    let mut out: BTreeMap<(String, String), ImportEdge> = BTreeMap::new();
    for edge in edges {
        let edge = normalized(edge)?;
        let key = edge.identity();
        match out.get(&key) {
            Some(existing) if existing.span_key() <= edge.span_key() => {}
            _ => {
                out.insert(key, edge);
            }
        }
    }
    Ok(out)
}

/// Shortest path from `start` to `goal` following adjacency edges,
/// exploring neighbours in sorted order for a stable result. The
/// trivial path `[start]` is returned when `start == goal`.
fn find_path(
    adjacency: &BTreeMap<String, Vec<String>>,
    start: &str,
    goal: &str,
) -> Option<Vec<String>> {
    if start == goal {
        return Some(vec![start.to_string()]);
    }
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    visited.insert(start.to_string());
    queue.push_back(start.to_string());
    while let Some(current) = queue.pop_front() {
        let Some(neighbours) = adjacency.get(&current) else {
            continue;
        };
        for next in neighbours {
            if !visited.insert(next.clone()) {
                continue;
            }
            parent.insert(next.clone(), current.clone());
            if next == goal {
                let mut path = vec![goal.to_string()];
                let mut cursor = goal.to_string();
                while cursor != start {
                    cursor = parent[&cursor].clone();
                    path.push(cursor.clone());
                }
                path.reverse();
                return Some(path);
            }
            queue.push_back(next.clone());
        }
    }
    None
}

/// Judge head edges absent from base against the head graph.
///
/// Returns one finding per new edge whose target can reach its
/// source again in head (a new self-import qualifies trivially), in
/// `(from, to, path, line, column)` order. An old cycle whose edges
/// all existed in base, a moved or repeated existing edge, a deleted
/// edge, and a new acyclic edge produce no finding.
pub fn check(
    base_edges: &[ImportEdge],
    head_edges: &[ImportEdge],
    binding: &ImportCycleBinding<'_>,
) -> Result<Vec<ImportCycleFinding>> {
    let base = dedupe(base_edges)?;
    let head = dedupe(head_edges)?;

    let mut adjacency_sets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for edge in head.values() {
        adjacency_sets
            .entry(edge.from.clone())
            .or_default()
            .insert(edge.to.clone());
    }
    let adjacency: BTreeMap<String, Vec<String>> = adjacency_sets
        .into_iter()
        .map(|(from, tos)| (from, tos.into_iter().collect()))
        .collect();

    let mut new_edges: Vec<&ImportEdge> = head
        .values()
        .filter(|edge| !base.contains_key(&edge.identity()))
        .collect();
    new_edges.sort_by_key(|edge| {
        (
            edge.from.as_str(),
            edge.to.as_str(),
            edge.path.as_str(),
            edge.line,
            edge.column,
            edge.end_line,
            edge.end_column,
        )
    });

    let mut findings = Vec::new();
    for edge in new_edges {
        let Some(path_back) = find_path(&adjacency, &edge.to, &edge.from) else {
            continue;
        };
        let mut cycle = Vec::with_capacity(path_back.len() + 1);
        cycle.push(edge.from.clone());
        cycle.extend(path_back);
        findings.push(ImportCycleFinding {
            rule_id: binding.rule_id.to_string(),
            severity: binding.severity.to_string(),
            path: edge.path.clone(),
            line: edge.line,
            column: edge.column,
            end_line: edge.end_line,
            end_column: edge.end_column,
            from: edge.from.clone(),
            to: edge.to.clone(),
            message: format!("new import creates a cycle: {}", cycle.join(" -> ")),
            cycle,
        });
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> ImportCycleBinding<'static> {
        ImportCycleBinding {
            rule_id: "DEP-001",
            severity: "error",
        }
    }

    fn edge(from: &str, to: &str, line: u32) -> ImportEdge {
        ImportEdge::new(from, to, format!("src/{from}.py"), line, 1)
    }

    #[test]
    fn old_cycle_without_new_edge_is_clean() {
        let base = vec![edge("a", "b", 1), edge("b", "a", 1), edge("b", "c", 3)];
        let head = vec![edge("a", "b", 1), edge("b", "a", 1), edge("b", "c", 3)];
        let findings = check(&base, &head, &binding()).expect("evaluator finishes");
        assert!(findings.is_empty(), "old cycle alone must stay clean");
    }

    #[test]
    fn new_edge_through_unchanged_module_closes_cycle() {
        let base = vec![edge("a", "b", 1), edge("b", "a", 1), edge("b", "c", 3)];
        let mut head = base.clone();
        head.push(ImportEdge::new("c", "a", "src/c.py", 1, 1));
        let findings = check(&base, &head, &binding()).expect("evaluator finishes");
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.rule_id, "DEP-001");
        assert_eq!(finding.severity, "error");
        assert_eq!(finding.path, "src/c.py");
        assert_eq!(finding.line, 1);
        assert_eq!(finding.column, 1);
        assert_eq!(finding.from, "c");
        assert_eq!(finding.to, "a");
        assert_eq!(finding.cycle, ["c", "a", "b", "c"]);
        assert!(finding.message.contains("c -> a -> b -> c"));
    }

    #[test]
    fn acyclic_new_edge_is_clean() {
        let base = vec![edge("a", "b", 1), edge("b", "a", 1), edge("b", "c", 3)];
        let mut head = base.clone();
        // a -> c reaches no path back to a: b -> c is a dead end.
        head.push(edge("a", "c", 2));
        let findings = check(&base, &head, &binding()).expect("evaluator finishes");
        assert!(
            findings.is_empty(),
            "acyclic neighbour edge must stay clean"
        );
    }

    #[test]
    fn new_self_cycle_is_one_finding() {
        let base = vec![edge("a", "b", 1)];
        let head = vec![edge("a", "b", 1), edge("a", "a", 4)];
        let findings = check(&base, &head, &binding()).expect("evaluator finishes");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].cycle, ["a", "a"]);
        assert_eq!(findings[0].line, 4);
    }

    #[test]
    fn moved_existing_edge_closing_old_cycle_is_not_new() {
        // The closing edge already existed in base; only its line moved.
        let base = vec![edge("a", "b", 1), edge("b", "a", 1), edge("c", "a", 9)];
        let head = vec![edge("a", "b", 1), edge("b", "a", 1), edge("c", "a", 1)];
        let findings = check(&base, &head, &binding()).expect("evaluator finishes");
        assert!(findings.is_empty(), "moved edge must not count as new");
    }

    #[test]
    fn deleted_closing_edge_is_clean_and_duplicates_dedupe() {
        let base = vec![edge("a", "b", 1), edge("b", "a", 1), edge("c", "a", 1)];
        let head = vec![edge("a", "b", 1), edge("b", "a", 1)];
        let findings = check(&base, &head, &binding()).expect("evaluator finishes");
        assert!(findings.is_empty(), "deleted edge must stay clean");

        let base2 = vec![edge("a", "b", 1), edge("b", "a", 1), edge("b", "c", 3)];
        let mut head2 = base2.clone();
        head2.push(edge("c", "a", 1));
        head2.push(edge("c", "a", 5));
        let findings2 = check(&base2, &head2, &binding()).expect("evaluator finishes");
        assert_eq!(findings2.len(), 1, "repeated new edge is one finding");
        assert_eq!(findings2[0].line, 1, "earliest span wins");
    }

    #[test]
    fn renamed_module_cycle_is_judged_on_head_names() {
        // b renamed to bb between base and head; the head cycle uses
        // head names and the renamed closing edge is new.
        let base = vec![edge("a", "b", 1), edge("b", "a", 1)];
        let head = vec![edge("a", "bb", 1), edge("bb", "a", 1)];
        let findings = check(&base, &head, &binding()).expect("evaluator finishes");
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].cycle, ["a", "bb", "a"]);
        assert_eq!(findings[1].cycle, ["bb", "a", "bb"]);
    }

    #[test]
    fn empty_module_name_is_an_error_not_clean() {
        let head = vec![ImportEdge::new("", "a", "src/x.py", 1, 1)];
        let err = check(&[], &head, &binding()).expect_err("empty module must fail");
        assert!(
            matches!(err, ImportCycleError::EmptyModuleName { ref path } if path == "src/x.py"),
            "unexpected error: {err:?}"
        );
    }
}
