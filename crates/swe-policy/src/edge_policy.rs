//! Declared dependency-edge topology, bound from base policy data.
//!
//! The caller supplies the trusted-side text of `.swe/policy.toml`
//! at the base commit only; this module reads no files. An absent
//! `[edge_policy]` section disables edge policy. A malformed or
//! invalid section is an error surfaced as an incomplete required
//! check, never a silently disabled or widened policy:
//!
//! ```toml
//! [edge_policy.python]
//! import_root = "src"
//! boundaries = { source = ["x"], public = ["y"], internal = ["z"] }
//! allow = [["source", "public"]]
//! deny = [["source", "internal"]]
//! [edge_policy.cargo]
//! boundaries = { app = ["crates/swe-app/Cargo.toml"] }
//! allow = [["app", "app"]]
//! deny = []
//! ```
//!
//! Selectors are exact, never globs. A Python selector is a module
//! name matched exactly or as a dot-segment prefix (`pkg.api`
//! matches `pkg.api.deep`, never `pkg.apis`); a Cargo selector is
//! one repo-relative POSIX manifest path matched exactly,
//! independent of the host OS. Every presented node must match
//! exactly one boundary; selectors may precede their nodes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::scope::validate_posix_path;
use serde::Deserialize;

/// Which declared graph a topology or classification belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeGraph {
    /// Python module graph under a declared import root.
    Python,
    /// Cargo workspace manifest graph.
    Cargo,
}

impl EdgeGraph {
    /// Stable lowercase name used in sections and diagnostics.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Cargo => "cargo",
        }
    }
}

/// Which directed-pair list a pair validation failure belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairList {
    /// The `allow` list.
    Allow,
    /// The `deny` list.
    Deny,
}

impl PairList {
    /// Stable lowercase key name.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
}

/// Why a declaration or a node classification was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgePolicyError {
    /// Malformed TOML, unknown/missing keys, an empty section, boundary,
    /// selector list, a bad selector or node name, or a repeated pair.
    InvalidDeclaration(String),
    /// An `allow`/`deny` entry lacks exactly two elements: `(graph, list, index, count)`.
    WrongPairSize(EdgeGraph, PairList, usize, usize),
    /// A pair references an undeclared boundary: `(graph, list, index, ID)`.
    UnknownBoundaryId(EdgeGraph, PairList, usize, String),
    /// Two selectors can match one node: `(graph, boundary 1, selector 1, boundary 2, selector 2)`.
    OverlappingSelectors(EdgeGraph, String, String, String, String),
    /// No declared selector matches the node: `(graph, node)`.
    UnclassifiedNode(EdgeGraph, String),
    /// More than one boundary matches the node (hand-assembled only): `(graph, node, IDs)`.
    AmbiguousNode(EdgeGraph, String, Vec<String>),
}

impl fmt::Display for EdgePolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDeclaration(m) => write!(f, "{m}"),
            Self::WrongPairSize(g, l, i, len) => write!(
                f,
                "[edge_policy.{}] {} pair {i} has {len} elements, expected exactly 2",
                g.as_str(),
                l.as_str()
            ),
            Self::UnknownBoundaryId(g, l, i, id) => write!(
                f,
                "[edge_policy.{}] {} pair {i} references undeclared boundary {id:?}",
                g.as_str(),
                l.as_str()
            ),
            Self::OverlappingSelectors(g, b1, s1, b2, s2) => write!(
                f,
                "[edge_policy.{}] selectors {s1:?} (boundary {b1:?}) and {s2:?} (boundary {b2:?}) overlap",
                g.as_str()
            ),
            Self::UnclassifiedNode(g, node) => {
                write!(
                    f,
                    "[edge_policy.{}] node {node:?} belongs to no boundary",
                    g.as_str()
                )
            }
            Self::AmbiguousNode(g, node, ids) => write!(
                f,
                "[edge_policy.{}] node {node:?} matches multiple boundaries {ids:?}",
                g.as_str()
            ),
        }
    }
}

impl std::error::Error for EdgePolicyError {}

fn invalid_declaration(message: impl Into<String>) -> EdgePolicyError {
    EdgePolicyError::InvalidDeclaration(message.into())
}

/// Declared edge policy: one or both graphs may be switched on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgePolicy {
    /// Python topology, when `[edge_policy.python]` is declared.
    pub python: Option<PythonEdgePolicy>,
    /// Cargo topology, when `[edge_policy.cargo]` is declared.
    pub cargo: Option<CargoEdgePolicy>,
}

/// Python graph topology: module selectors matched exactly or as a
/// dot-segment prefix. `allow`/`deny` hold directed boundary pairs
/// by shape; permitting an edge is the evaluator's decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonEdgePolicy {
    /// Repo-relative import root indexing Python modules.
    pub import_root: String,
    pub boundaries: BTreeMap<String, Vec<String>>,
    pub allow: Vec<(String, String)>,
    pub deny: Vec<(String, String)>,
}

impl PythonEdgePolicy {
    /// The one boundary a module belongs to. No match is `UnclassifiedNode`,
    /// two matches `AmbiguousNode` — never a silent pick.
    pub fn classify<'a>(&'a self, module: &str) -> Result<&'a str, EdgePolicyError> {
        classify_in(
            EdgeGraph::Python,
            &self.boundaries,
            module,
            python_name_error,
            python_matches,
        )
    }
}

/// Cargo graph topology: manifest paths matched exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoEdgePolicy {
    pub boundaries: BTreeMap<String, Vec<String>>,
    pub allow: Vec<(String, String)>,
    pub deny: Vec<(String, String)>,
}

impl CargoEdgePolicy {
    /// The one boundary a manifest path belongs to, by exact POSIX equality.
    pub fn classify<'a>(&'a self, manifest_path: &str) -> Result<&'a str, EdgePolicyError> {
        classify_in(
            EdgeGraph::Cargo,
            &self.boundaries,
            manifest_path,
            cargo_path_error,
            cargo_matches,
        )
    }
}

fn classify_in<'a>(
    graph: EdgeGraph,
    boundaries: &'a BTreeMap<String, Vec<String>>,
    node: &str,
    validate_node: fn(&str) -> Option<&'static str>,
    selector_matches: fn(&str, &str) -> bool,
) -> Result<&'a str, EdgePolicyError> {
    if let Some(reason) = validate_node(node) {
        return Err(invalid_declaration(format!(
            "[edge_policy.{}] bad node {node:?}: {reason}",
            graph.as_str()
        )));
    }
    let mut matched: Vec<&str> = Vec::new();
    for (boundary_id, selectors) in boundaries {
        if selectors.iter().any(|s| selector_matches(s, node)) {
            matched.push(boundary_id);
        }
    }
    match matched.as_slice() {
        [only] => Ok(only),
        [] => Err(EdgePolicyError::UnclassifiedNode(graph, node.into())),
        many => Err(EdgePolicyError::AmbiguousNode(
            graph,
            node.into(),
            many.iter().map(|id| id.to_string()).collect(),
        )),
    }
}

/// Raw policy file: only the edge-policy section is read. Other
/// top-level keys belong to the wider policy format and are
/// ignored; inside the section every key is strictly checked.
#[derive(Debug, Deserialize)]
struct PolicyFile {
    edge_policy: Option<EdgePolicyRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EdgePolicyRaw {
    python: Option<PythonRaw>,
    cargo: Option<CargoRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PythonRaw {
    import_root: String,
    boundaries: BTreeMap<String, Vec<String>>,
    allow: Vec<Vec<String>>,
    deny: Vec<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CargoRaw {
    boundaries: BTreeMap<String, Vec<String>>,
    allow: Vec<Vec<String>>,
    deny: Vec<Vec<String>>,
}

/// Parse and validate the `[edge_policy]` section of a policy file
/// text taken from the base snapshot. `Ok(None)` means no section
/// is declared and edge policy stays disabled. A present but
/// malformed or invalid section — unknown or duplicate keys,
/// missing fields, wrong-size or dangling pairs, overlapping or
/// malformed selectors — is an error.
pub fn parse_policy(text: &str) -> Result<Option<EdgePolicy>, EdgePolicyError> {
    let file: PolicyFile = toml::from_str(text)
        .map_err(|e| invalid_declaration(format!("invalid [edge_policy]: {e}")))?;
    let Some(raw) = file.edge_policy else {
        return Ok(None);
    };
    if raw.python.is_none() && raw.cargo.is_none() {
        return Err(invalid_declaration(
            "[edge_policy] declares neither `python` nor `cargo`",
        ));
    }
    Ok(Some(EdgePolicy {
        python: raw.python.map(build_python).transpose()?,
        cargo: raw.cargo.map(build_cargo).transpose()?,
    }))
}

struct Topology {
    boundaries: BTreeMap<String, Vec<String>>,
    allow: Vec<(String, String)>,
    deny: Vec<(String, String)>,
}

fn build_python(raw: PythonRaw) -> Result<PythonEdgePolicy, EdgePolicyError> {
    if !is_exact_path(&raw.import_root) {
        return Err(invalid_declaration(format!(
            "[edge_policy.python] bad import_root {:?}",
            raw.import_root
        )));
    }
    let t = build_topology(
        EdgeGraph::Python,
        raw.boundaries,
        raw.allow,
        raw.deny,
        python_name_error,
        python_matches,
    )?;
    Ok(PythonEdgePolicy {
        import_root: raw.import_root,
        boundaries: t.boundaries,
        allow: t.allow,
        deny: t.deny,
    })
}

fn build_cargo(raw: CargoRaw) -> Result<CargoEdgePolicy, EdgePolicyError> {
    let t = build_topology(
        EdgeGraph::Cargo,
        raw.boundaries,
        raw.allow,
        raw.deny,
        cargo_path_error,
        cargo_matches,
    )?;
    Ok(CargoEdgePolicy {
        boundaries: t.boundaries,
        allow: t.allow,
        deny: t.deny,
    })
}

fn build_topology(
    graph: EdgeGraph,
    boundaries: BTreeMap<String, Vec<String>>,
    allow: Vec<Vec<String>>,
    deny: Vec<Vec<String>>,
    validate_selector: fn(&str) -> Option<&'static str>,
    selector_matches: fn(&str, &str) -> bool,
) -> Result<Topology, EdgePolicyError> {
    if boundaries.is_empty() {
        return Err(invalid_declaration(format!(
            "[edge_policy.{}] boundaries must declare at least one boundary",
            graph.as_str()
        )));
    }
    for (boundary_id, selectors) in &boundaries {
        if !is_clean_token(boundary_id) {
            return Err(invalid_declaration(format!(
                "[edge_policy.{}] bad boundary id {boundary_id:?}",
                graph.as_str()
            )));
        }
        if selectors.is_empty() {
            return Err(invalid_declaration(format!(
                "[edge_policy.{}] boundary {boundary_id:?} declares no selectors",
                graph.as_str()
            )));
        }
        for selector in selectors {
            if let Some(reason) = validate_selector(selector) {
                return Err(invalid_declaration(format!(
                    "[edge_policy.{}] bad selector {selector:?} in boundary {boundary_id:?}: {reason}",
                    graph.as_str()
                )));
            }
        }
    }
    reject_overlapping(graph, &boundaries, selector_matches)?;
    Ok(Topology {
        allow: build_pairs(graph, PairList::Allow, allow, &boundaries)?,
        deny: build_pairs(graph, PairList::Deny, deny, &boundaries)?,
        boundaries,
    })
}

/// Reject any two selectors where one matches the other as a node:
/// equal selectors, and for Python a dot-prefix of another.
/// Selector-against-selector suffices because prefix matching is
/// transitive over the segment boundary.
fn reject_overlapping(
    graph: EdgeGraph,
    boundaries: &BTreeMap<String, Vec<String>>,
    selector_matches: fn(&str, &str) -> bool,
) -> Result<(), EdgePolicyError> {
    let flat: Vec<(&str, &str)> = boundaries
        .iter()
        .flat_map(|(id, ss)| ss.iter().map(move |s| (id.as_str(), s.as_str())))
        .collect();
    for (i, (first_id, first)) in flat.iter().enumerate() {
        for (second_id, second) in &flat[i + 1..] {
            if selector_matches(first, second) || selector_matches(second, first) {
                return Err(EdgePolicyError::OverlappingSelectors(
                    graph,
                    (*first_id).into(),
                    (*first).into(),
                    (*second_id).into(),
                    (*second).into(),
                ));
            }
        }
    }
    Ok(())
}

fn build_pairs(
    graph: EdgeGraph,
    list: PairList,
    raw_pairs: Vec<Vec<String>>,
    boundaries: &BTreeMap<String, Vec<String>>,
) -> Result<Vec<(String, String)>, EdgePolicyError> {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut pairs = Vec::with_capacity(raw_pairs.len());
    for (index, raw_pair) in raw_pairs.iter().enumerate() {
        if raw_pair.len() != 2 {
            return Err(EdgePolicyError::WrongPairSize(
                graph,
                list,
                index,
                raw_pair.len(),
            ));
        }
        for boundary_id in raw_pair {
            if !boundaries.contains_key(boundary_id) {
                return Err(EdgePolicyError::UnknownBoundaryId(
                    graph,
                    list,
                    index,
                    boundary_id.clone(),
                ));
            }
        }
        let pair = (raw_pair[0].clone(), raw_pair[1].clone());
        if !seen.insert(pair.clone()) {
            return Err(invalid_declaration(format!(
                "[edge_policy.{}] duplicate {} pair [{:?}, {:?}]",
                graph.as_str(),
                list.as_str(),
                pair.0,
                pair.1
            )));
        }
        pairs.push(pair);
    }
    Ok(pairs)
}

/// Exact module name or dot-segment prefix: `pkg.api` matches
/// `pkg.api` and `pkg.api.deep`, never `pkg.apis`.
fn python_matches(selector: &str, module: &str) -> bool {
    module == selector
        || module
            .strip_prefix(selector)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// Exact POSIX manifest path equality.
fn cargo_matches(selector: &str, manifest_path: &str) -> bool {
    selector == manifest_path
}

/// Why a Python module name or selector is not one exact dotted
/// name, or `None` when it is.
fn python_name_error(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("name is empty");
    }
    if name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("name contains whitespace or control characters");
    }
    if name.contains(['*', '?', '[', ']', '/', '\\', ':']) {
        return Some("name contains a glob or path separator character");
    }
    if name.split('.').any(|segment| segment.is_empty()) {
        return Some("name has an empty dot segment");
    }
    None
}

/// Why a Cargo selector or node path is not one exact repo-relative
/// POSIX `Cargo.toml` path, or `None` when it is. Pure string
/// checks: the host path separator never participates.
fn cargo_path_error(path: &str) -> Option<&'static str> {
    if path.contains(['*', '?', '[', ']']) {
        return Some("path contains a glob character");
    }
    if validate_posix_path(path).is_err() {
        return Some("path is not a repo-relative POSIX path");
    }
    if path != "Cargo.toml" && !path.ends_with("/Cargo.toml") {
        return Some("path does not name a Cargo.toml manifest");
    }
    None
}

/// An exact repo-relative POSIX path: no glob characters, no
/// leading `:` selector form, no traversal or absolute form.
fn is_exact_path(path: &str) -> bool {
    validate_posix_path(path).is_ok()
        && !path.contains(['*', '?', '[', ']'])
        && !path.starts_with(':')
}

fn is_clean_token(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[cfg(test)]
mod tests {
    use super::{
        CargoEdgePolicy, EdgeGraph, EdgePolicy, EdgePolicyError, PairList, PythonEdgePolicy,
        parse_policy,
    };
    use std::collections::BTreeMap;

    const PYTHON: &str = "[edge_policy.python]\nimport_root = \"src\"\n\
boundaries = { existing = [\"a\", \"b\", \"c\"], source = [\"x\"], public = [\"y\"], internal = [\"z\"] }\n\
allow = [[\"existing\", \"existing\"], [\"source\", \"public\"]]\ndeny = [[\"source\", \"internal\"]]\n";
    const CARGO: &str = "[edge_policy.cargo]\n\
boundaries = { app = [\"crates/swe-app/Cargo.toml\"], model = [\"crates/swe-model/Cargo.toml\"], root = [\"Cargo.toml\"] }\n\
allow = [[\"app\", \"model\"], [\"root\", \"app\"]]\ndeny = [[\"model\", \"app\"]]\n";

    fn python_with(boundaries: &str) -> String {
        format!(
            "[edge_policy.python]\nimport_root = \"src\"\nboundaries = {boundaries}\nallow = []\ndeny = []\n"
        )
    }
    fn cargo_with(boundaries: &str) -> String {
        format!("[edge_policy.cargo]\nboundaries = {boundaries}\nallow = []\ndeny = []\n")
    }
    fn unclassified(graph: EdgeGraph, node: &str) -> EdgePolicyError {
        EdgePolicyError::UnclassifiedNode(graph, node.into())
    }
    fn invalid(text: &str) -> bool {
        matches!(
            parse_policy(text),
            Err(EdgePolicyError::InvalidDeclaration(_))
        )
    }
    fn overlaps(result: &Result<Option<EdgePolicy>, EdgePolicyError>, graph: EdgeGraph) -> bool {
        matches!(result, Err(EdgePolicyError::OverlappingSelectors(g, ..)) if *g == graph)
    }
    fn invalid_result<T>(result: &Result<T, EdgePolicyError>) -> bool {
        matches!(result, Err(EdgePolicyError::InvalidDeclaration(_)))
    }
    fn parse_python(text: &str) -> PythonEdgePolicy {
        parse_policy(text)
            .expect("valid")
            .expect("present")
            .python
            .expect("python section")
    }
    fn parse_cargo(text: &str) -> CargoEdgePolicy {
        parse_policy(text)
            .expect("valid")
            .expect("present")
            .cargo
            .expect("cargo section")
    }

    #[test]
    fn absent_section_is_disabled_not_invalid() {
        for text in [
            "",
            "title = \"x\"\n",
            "[python_floor]\nimport_root = \"src\"\n",
        ] {
            assert_eq!(
                parse_policy(text).expect("no edge section"),
                None,
                "{text:?}"
            );
        }
    }

    #[test]
    fn valid_sections_parse_with_typed_pairs() {
        let policy = parse_policy(&format!("{PYTHON}{CARGO}"))
            .expect("valid")
            .expect("present");
        let python = policy.python.expect("python section");
        assert_eq!(python.import_root, "src");
        assert_eq!(python.boundaries["public"], vec!["y".to_string()]);
        assert_eq!(
            python.allow,
            vec![
                ("existing".into(), "existing".into()),
                ("source".into(), "public".into())
            ]
        );
        assert_eq!(
            python.deny,
            vec![("source".to_string(), "internal".to_string())]
        );
        let cargo = policy.cargo.expect("cargo section");
        assert_eq!(cargo.boundaries["root"], vec!["Cargo.toml".to_string()]);
        assert_eq!(cargo.allow.len(), 2);
        assert_eq!(cargo.deny[0], ("model".to_string(), "app".to_string()));
    }

    #[test]
    fn python_matching_is_exact_or_dot_segment_prefix_only() {
        let python = parse_python(&python_with("{ api = [\"pkg.api\"], root = [\"other\"] }"));
        assert_eq!(python.classify("pkg.api").expect("exact"), "api");
        assert_eq!(python.classify("pkg.api.deep").expect("below"), "api");
        for miss in ["pkg.apis", "pkg.api2", "pkg.ap", "pkg", "xpkg.api"] {
            assert_eq!(
                python.classify(miss),
                Err(unclassified(EdgeGraph::Python, miss)),
                "{miss}: bare string prefixes never match"
            );
        }
        let root = parse_python(&python_with("{ pkg = [\"pkg\"] }"));
        assert_eq!(root.classify("pkg").expect("prefix itself"), "pkg");
        assert_eq!(root.classify("pkg.api.deep").expect("deep"), "pkg");
    }

    #[test]
    fn cargo_matching_is_exact_posix_path_equality() {
        let cargo = parse_cargo(CARGO);
        assert_eq!(
            cargo.classify("crates/swe-app/Cargo.toml").expect("exact"),
            "app"
        );
        assert_eq!(cargo.classify("Cargo.toml").expect("root"), "root");
        assert_eq!(
            cargo.classify("crates/swe-app2/Cargo.toml"),
            Err(unclassified(EdgeGraph::Cargo, "crates/swe-app2/Cargo.toml"))
        );
        for node in [
            "crates\\swe-app\\Cargo.toml",
            "crates/swe-app",
            "crates/*/Cargo.toml",
        ] {
            assert!(invalid_result(&cargo.classify(node)), "node {node:?}");
        }
    }

    #[test]
    fn unused_selectors_do_not_mask_unclassified_nodes() {
        let python = parse_python(&python_with(
            "{ a = [\"pkg\"], future = [\"not.yet.added\"] }",
        ));
        assert_eq!(python.classify("pkg").expect("classified"), "a");
        assert_eq!(python.classify("pkg.deep").expect("classified"), "a");
        assert_eq!(
            python.classify("stray"),
            Err(unclassified(EdgeGraph::Python, "stray")),
            "future selectors absorb nothing"
        );
        let cargo = parse_cargo(&cargo_with(
            "{ a = [\"a/Cargo.toml\"], future = [\"future/Cargo.toml\"] }",
        ));
        assert_eq!(
            cargo.classify("elsewhere/Cargo.toml"),
            Err(unclassified(EdgeGraph::Cargo, "elsewhere/Cargo.toml"))
        );
    }

    #[test]
    fn overlapping_selectors_are_rejected_at_parse() {
        for (boundaries, rejected) in [
            ("{ a = [\"pkg\"], b = [\"pkg.api\"] }", true),
            ("{ a = [\"pkg.api\"], b = [\"pkg.api\"] }", true),
            ("{ a = [\"pkg.api\", \"pkg.api\"] }", true),
            ("{ a = [\"pkg.api\"], b = [\"pkg.apis\"] }", false),
        ] {
            let result = parse_policy(&python_with(boundaries));
            assert_eq!(
                overlaps(&result, EdgeGraph::Python),
                rejected,
                "{boundaries}: {result:?}"
            );
        }
        let dup = cargo_with("{ a = [\"x/Cargo.toml\"], b = [\"x/Cargo.toml\"] }");
        assert!(overlaps(&parse_policy(&dup), EdgeGraph::Cargo));
    }

    #[test]
    fn a_node_matching_two_boundaries_is_ambiguous_never_misfiled() {
        let python = PythonEdgePolicy {
            import_root: "src".into(),
            boundaries: BTreeMap::from([
                ("a".into(), vec!["pkg".into()]),
                ("b".into(), vec!["pkg.api".into()]),
            ]),
            allow: Vec::new(),
            deny: Vec::new(),
        };
        assert_eq!(python.classify("pkg.other").expect("single match"), "a");
        let expected = EdgePolicyError::AmbiguousNode(
            EdgeGraph::Python,
            "pkg.api".into(),
            vec!["a".into(), "b".into()],
        );
        assert_eq!(python.classify("pkg.api"), Err(expected));
    }

    #[test]
    fn pair_shape_errors_are_specific() {
        for (line, other, list, len) in [
            ("allow = [[\"a\"]]", "deny = []", PairList::Allow, 1usize),
            ("allow = [[]]", "deny = []", PairList::Allow, 0),
            (
                "deny = [[\"a\", \"b\", \"a\"]]",
                "allow = []",
                PairList::Deny,
                3,
            ),
        ] {
            let text = format!(
                "[edge_policy.python]\nimport_root = \"src\"\nboundaries = {{ a = [\"a\"], b = [\"b\"] }}\n{line}\n{other}\n"
            );
            assert_eq!(
                parse_policy(&text),
                Err(EdgePolicyError::WrongPairSize(
                    EdgeGraph::Python,
                    list,
                    0,
                    len
                )),
                "{line}"
            );
        }
        let text = "[edge_policy.cargo]\nboundaries = { a = [\"a/Cargo.toml\"] }\nallow = []\ndeny = [[\"a\", \"ghost\"]]\n";
        assert_eq!(
            parse_policy(text),
            Err(EdgePolicyError::UnknownBoundaryId(
                EdgeGraph::Cargo,
                PairList::Deny,
                0,
                "ghost".into()
            ))
        );
        let text = "[edge_policy.python]\nimport_root = \"src\"\nboundaries = { a = [\"a\"] }\nallow = [[\"ghost\", \"a\"]]\ndeny = []\n";
        assert_eq!(
            parse_policy(text),
            Err(EdgePolicyError::UnknownBoundaryId(
                EdgeGraph::Python,
                PairList::Allow,
                0,
                "ghost".into()
            ))
        );
        let dup = "[edge_policy.cargo]\nboundaries = { a = [\"a/Cargo.toml\"], b = [\"b/Cargo.toml\"] }\nallow = [[\"a\", \"b\"], [\"a\", \"b\"]]\ndeny = []\n";
        assert!(invalid(dup), "repeated pair within one list");
        let both = "[edge_policy.cargo]\nboundaries = { a = [\"a/Cargo.toml\"], b = [\"b/Cargo.toml\"] }\nallow = [[\"a\", \"b\"]]\ndeny = [[\"a\", \"b\"]]\n";
        assert_eq!(
            parse_cargo(both).allow,
            parse_cargo(both).deny,
            "deny-wins is the evaluator's call, not a parse rejection"
        );
    }

    #[test]
    fn empty_unknown_and_mistyped_shapes_are_invalid_not_absent() {
        for text in [
            "[edge_policy]\n",
            "[edge_policy.python]\nboundaries = { a = [\"a\"] }\nallow = []\ndeny = []\n",
            "[edge_policy.python]\nimport_root = \"src\"\nboundaries = { a = [\"a\"] }\n",
            "[edge_policy.python]\nimport_root = \"src\"\nboundaries = {}\nallow = []\ndeny = []\n",
            "[edge_policy.cargo]\nboundaries = { a = [] }\nallow = []\ndeny = []\n",
            "[edge_policy.python]\nimport_root = \"src\"\nlayers = []\nboundaries = { a = [\"a\"] }\nallow = []\ndeny = []\n",
            "[edge_policy.cargo]\nimport_root = \"src\"\nboundaries = { a = [\"a/Cargo.toml\"] }\nallow = []\ndeny = []\n",
            "[edge_policy.rust]\nboundaries = {}\nallow = []\ndeny = []\n",
            "[edge_policy.cargo]\nboundaries = { a = [\"a/Cargo.toml\"] }\nallow = []\nallow = []\ndeny = []\n",
            "[edge_policy.python]\nimport_root = 3\nboundaries = { a = [\"a\"] }\nallow = []\ndeny = []\n",
            "[edge_policy.python\nimport_root = \"src\"\n",
        ] {
            assert!(invalid(text), "must be invalid, not absent: {text:?}");
        }
        for root in ["", "/src", "src\\lib", "src/*", "../src", "C:/src"] {
            let text = format!(
                "[edge_policy.python]\nimport_root = {root:?}\nboundaries = {{ a = [\"a\"] }}\nallow = []\ndeny = []\n"
            );
            assert!(invalid(&text), "import_root {root:?}");
        }
    }

    #[test]
    fn glob_and_separator_selectors_are_rejected() {
        for selector in [
            "pkg.*", "pkg/*", "pkg\\api", "", ".pkg", "pkg.", "pkg..api", "p k",
        ] {
            assert!(
                invalid(&python_with(&format!("{{ a = [{selector:?}] }}"))),
                "python selector {selector:?}"
            );
        }
        for selector in [
            "crates/*/Cargo.toml",
            "crates/app",
            "/crates/app/Cargo.toml",
            "../app/Cargo.toml",
            "crates/../app/Cargo.toml",
            "crates\\app\\Cargo.toml",
            "C:/crates/app/Cargo.toml",
            "",
        ] {
            assert!(
                invalid(&cargo_with(&format!("{{ a = [{selector:?}] }}"))),
                "cargo selector {selector:?}"
            );
        }
    }
}
