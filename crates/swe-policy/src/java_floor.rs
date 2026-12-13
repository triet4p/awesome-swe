//! Java floor declaration bound from base policy data.
//!
//! The caller supplies trusted-side texts only: the
//! `[java_floor]` subsection of `.swe/policy.toml` at the base
//! commit declares the floor, and the workflow it names is read
//! at the same base through the protected-inputs loader. This
//! module reads no repository content, spawns nothing, and
//! never sees head-side values: a head-only policy, workflow,
//! or pin can neither enable the floor nor relax a binding
//! made here. Both [`POLICY_PATH`] and [`PIN_LOCK_PATH`] are
//! protected inputs (see [`crate::protected_inputs`]), so a
//! diff that touches topology, stage mapping, or the pin
//! reference routes through the existing protected-input
//! disposition instead of taking effect.
//!
//! Declaration shape (absent subsection = floor disabled;
//! present-but-invalid = the required check is incomplete):
//!
//! ```toml
//! [java_floor]
//! project = "services"
//! profiles = ["integration"]
//! pin_lock = "tools/java-floor.lock"
//! workflow = ".github/workflows/java-stage.yml"
//! job = "test"
//! step = "surefire"
//!
//! [java_floor.graph]
//! source_roots = ["services/api/src/main/java"]
//!
//! [[java_floor.graph.slice]]
//! name = "api"
//! packages = ["com.example.api"]
//!
//! [java_floor.stage]
//! id = "unit"
//! ```
//!
//! `project` is the repo-relative Maven project directory
//! (`""` is the snapshot root); the build recipe is that
//! project's POM. `profiles` names the declared Maven profile
//! set exactly (empty is the base reactor). The graph
//! subsection declares source roots and package slices.
//! `[java_floor.stage]` names the single stage the declared
//! job/step mapping must bind. Unknown keys are rejected.
//!
//! There is no second pin: `pin_lock` must reference the one
//! trusted pin source ([`PIN_LOCK_PATH`]); any other lock is
//! a bad reference, never an alternate pin.

use std::collections::BTreeSet;
use std::fmt;

use crate::protected_inputs::is_protected_path;
use crate::scope::validate_posix_path;
use serde::Deserialize;
use serde_yaml_ng::{Mapping, Value};

/// Policy file whose `[java_floor]` subsection binds the floor.
pub const POLICY_PATH: &str = ".swe/policy.toml";

/// The one trusted Java pin lock a declaration may reference.
/// The adapter parses this same file's text read at the base;
/// no competing lock is accepted.
pub const PIN_LOCK_PATH: &str = "tools/java-floor.lock";

/// Directory every declared workflow path must lie under.
const WORKFLOWS_DIR: &str = ".github/workflows/";

/// One declared Java floor, validated from base policy data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaFloor {
    /// Repo-relative Maven project directory (`""` is the
    /// snapshot root module).
    pub project: String,
    /// Declared Maven profile names, in declaration order;
    /// empty means the base reactor.
    pub profiles: Vec<String>,
    /// Reference to the trusted pin lock; always
    /// [`PIN_LOCK_PATH`] in a valid declaration.
    pub pin_lock: String,
    /// Repo-relative workflow path under `.github/workflows/`.
    pub workflow: String,
    /// Workflow job id holding the stage step.
    pub job: String,
    /// Step id the stage must bind.
    pub step: String,
    /// Declared package/slice graph topology.
    pub graph: JavaFloorGraph,
    /// The single declared stage.
    pub stage: JavaFloorStage,
}

impl JavaFloor {
    /// Validate every declaration rule against this value.
    /// Shared by parsing and by callers that hand-assemble a
    /// floor, so neither path can bypass the rules.
    pub fn validate(&self) -> Result<(), JavaFloorError> {
        validate_floor(self)
    }

    /// Repo-relative path of the declared project's build
    /// recipe POM (`pom.xml` at the snapshot root).
    pub fn project_pom_path(&self) -> String {
        if self.project.is_empty() {
            "pom.xml".to_string()
        } else {
            format!("{}/pom.xml", self.project)
        }
    }
}

/// Declared graph topology: source roots and package slices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaFloorGraph {
    /// Repo-relative source roots (`""` is the snapshot root)
    /// under which `.java` files are indexed.
    pub source_roots: Vec<String>,
    /// Declared slices, in declaration order.
    pub slices: Vec<JavaFloorSlice>,
}

/// One declared graph node: a slice name and the package
/// selectors belonging to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaFloorSlice {
    /// Slice identifier; graph nodes carry this name.
    pub name: String,
    /// Package selectors: exact package or dotted prefix.
    pub packages: Vec<String>,
}

/// The one stage a floor declaration may name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaFloorStage {
    /// Stage identifier, bound by the declared job/step mapping.
    pub id: String,
}

/// Why a declaration was rejected (required incomplete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JavaFloorError {
    /// The `[java_floor]` declaration is malformed or invalid.
    InvalidDeclaration(String),
}

impl fmt::Display for JavaFloorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDeclaration(message) => write!(f, "invalid [java_floor]: {message}"),
        }
    }
}

impl std::error::Error for JavaFloorError {}

fn invalid_declaration(message: impl Into<String>) -> JavaFloorError {
    JavaFloorError::InvalidDeclaration(message.into())
}

/// Raw policy file: only the floor subsection is read. Other
/// top-level keys (including `[python_floor]`) belong to the
/// wider policy format and are ignored; inside the subsection
/// every key is checked strictly.
#[derive(Debug, Deserialize)]
struct PolicyFile {
    java_floor: Option<JavaFloorRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct JavaFloorRaw {
    project: String,
    profiles: Vec<String>,
    pin_lock: String,
    workflow: String,
    job: String,
    step: String,
    graph: GraphRaw,
    stage: StageRaw,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphRaw {
    source_roots: Vec<String>,
    slice: Vec<SliceRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SliceRaw {
    name: String,
    packages: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageRaw {
    id: String,
}

/// Parse and validate the `[java_floor]` subsection of a policy
/// file text taken from the base snapshot. `Ok(None)` means
/// the policy declares no subsection and the floor stays
/// disabled: absence of the trusted opt-in is not an error.
/// Duplicate keys, unknown keys, missing fields, glob paths,
/// overlapping slice selectors, and any other shape violation
/// in a present subsection are errors.
pub fn parse_policy(text: &str) -> Result<Option<JavaFloor>, JavaFloorError> {
    let file: PolicyFile =
        toml::from_str(text).map_err(|err| invalid_declaration(err.to_string()))?;
    file.java_floor
        .map(|raw| {
            let floor = JavaFloor {
                project: raw.project,
                profiles: raw.profiles,
                pin_lock: raw.pin_lock,
                workflow: raw.workflow,
                job: raw.job,
                step: raw.step,
                graph: JavaFloorGraph {
                    source_roots: raw.graph.source_roots,
                    slices: raw
                        .graph
                        .slice
                        .into_iter()
                        .map(|slice| JavaFloorSlice {
                            name: slice.name,
                            packages: slice.packages,
                        })
                        .collect(),
                },
                stage: JavaFloorStage { id: raw.stage.id },
            };
            validate_floor(&floor)?;
            Ok(floor)
        })
        .transpose()
}

/// Decision for one stage-to-CI mapping evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingVerdict {
    /// Job and step match the declaration.
    Matched,
    /// The workflow was readable and the mapping is absent or wrong.
    Violation,
    /// The declaration or workflow could not be read as data.
    Incomplete,
}

/// Which part of the mapping is absent or wrong in a readable
/// workflow. Set only on [`MappingVerdict::Violation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingIssue {
    /// No workflow exists at the declared path.
    MissingWorkflow,
    /// The declared job id is not in the workflow.
    MissingJob,
    /// The declared step id is not among the job's steps (a
    /// reusable-workflow job has none to match).
    MissingStep,
    /// The step carries no string `run`, or the job carries a
    /// matrix `strategy` the mapping cannot bind.
    MissingRun,
}

/// Outcome of [`evaluate_mapping`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappingOutcome {
    pub verdict: MappingVerdict,
    pub issue: Option<MappingIssue>,
    pub detail: Option<String>,
}

fn matched() -> MappingOutcome {
    MappingOutcome {
        verdict: MappingVerdict::Matched,
        issue: None,
        detail: None,
    }
}

fn violation(issue: MappingIssue, detail: String) -> MappingOutcome {
    MappingOutcome {
        verdict: MappingVerdict::Violation,
        issue: Some(issue),
        detail: Some(detail),
    }
}

fn incomplete(detail: String) -> MappingOutcome {
    MappingOutcome {
        verdict: MappingVerdict::Incomplete,
        issue: None,
        detail: Some(detail),
    }
}

/// Match the declared stage against workflow YAML data.
///
/// `workflow` is the text at the floor's declared workflow
/// path in the base snapshot, or `None` when that path is
/// absent there. The floor is re-validated first, so a
/// caller-constructed value cannot bypass the declaration
/// rules. The declaration binds job and step identity only:
/// the Maven invocation a step runs depends on the module
/// and profile scope resolved for a diff, so no literal
/// command is fixed here. A readable workflow matches when
/// the declared job holds exactly one step with the declared
/// id carrying a string `run`. YAML is parsed as data only;
/// nothing in it is executed. The YAML parser rejects
/// duplicate mapping keys and multi-document streams, and
/// both surface here as incomplete.
pub fn evaluate_mapping(floor: &JavaFloor, workflow: Option<&str>) -> MappingOutcome {
    use MappingIssue::{MissingJob, MissingRun, MissingStep, MissingWorkflow};
    if let Err(message) = validate_floor(floor) {
        return incomplete(message.to_string());
    }
    let Some(text) = workflow else {
        return violation(
            MissingWorkflow,
            format!("missing workflow {:?}", floor.workflow),
        );
    };
    let root: Value = match serde_yaml_ng::from_str(text) {
        Ok(value) => value,
        Err(err) => return incomplete(format!("invalid workflow YAML: {err}")),
    };
    let Some(root) = as_mapping(&root) else {
        return incomplete("workflow root is not a mapping".to_string());
    };
    let Some(jobs) = mapping_get(root, "jobs") else {
        return violation(MissingJob, format!("job {:?} absent: no jobs", floor.job));
    };
    let Some(jobs) = as_mapping(jobs) else {
        return incomplete("workflow `jobs` is not a mapping".to_string());
    };
    let Some(job) = mapping_get(jobs, &floor.job) else {
        return violation(MissingJob, format!("declared job {:?} absent", floor.job));
    };
    let Some(job) = as_mapping(job) else {
        return incomplete(format!("declared job {:?} is not a mapping", floor.job));
    };
    if mapping_get(job, "strategy").is_some() {
        return violation(
            MissingRun,
            format!("job {:?} has a matrix strategy", floor.job),
        );
    }
    if mapping_get(job, "uses").is_some() {
        return violation(
            MissingStep,
            format!("job {:?} reusable, has no own steps", floor.job),
        );
    }
    let Some(steps) = mapping_get(job, "steps") else {
        return violation(MissingStep, format!("job {:?} has no steps", floor.job));
    };
    let Some(steps) = as_sequence(steps) else {
        return incomplete(format!("job {:?} `steps` is not a sequence", floor.job));
    };
    let mut matches: Vec<&Mapping> = Vec::new();
    for step in steps {
        let Some(step_map) = as_mapping(step) else {
            return incomplete(format!("job {:?} has a non-mapping step", floor.job));
        };
        if mapping_get(step_map, "id").and_then(as_str) == Some(floor.step.as_str()) {
            matches.push(step_map);
        }
    }
    let [step_map] = matches.as_slice() else {
        if matches.len() > 1 {
            return incomplete(format!("duplicate steps with id {:?}", floor.step));
        }
        return violation(MissingStep, format!("step {:?} absent", floor.step));
    };
    match mapping_get(step_map, "run") {
        None => violation(MissingRun, format!("step {:?} has no run", floor.step)),
        Some(run) if as_str(run).is_none() => {
            incomplete(format!("step {:?} has a non-string run", floor.step))
        }
        Some(_) => matched(),
    }
}

fn untag(value: &Value) -> &Value {
    match value {
        Value::Tagged(tagged) => untag(&tagged.value),
        other => other,
    }
}

fn as_mapping(value: &Value) -> Option<&Mapping> {
    match untag(value) {
        Value::Mapping(mapping) => Some(mapping),
        _ => None,
    }
}

fn as_sequence(value: &Value) -> Option<&Vec<Value>> {
    match untag(value) {
        Value::Sequence(sequence) => Some(sequence),
        _ => None,
    }
}

fn as_str(value: &Value) -> Option<&str> {
    match untag(value) {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn mapping_get<'a>(mapping: &'a Mapping, key: &str) -> Option<&'a Value> {
    mapping.get(Value::String(key.to_string()))
}

/// Validate every declaration rule against a typed floor value.
fn validate_floor(floor: &JavaFloor) -> Result<(), JavaFloorError> {
    let bad = |message: String| Err(invalid_declaration(message));
    if !is_module_path(&floor.project) {
        return bad(format!("bad project path {:?}", floor.project));
    }
    let mut seen_profiles: BTreeSet<&str> = BTreeSet::new();
    for profile in &floor.profiles {
        if !is_profile_name(profile) {
            return bad(format!("profile {profile:?} is not a valid name"));
        }
        if !seen_profiles.insert(profile.as_str()) {
            return bad(format!("duplicate profile {profile:?}"));
        }
    }
    if floor.pin_lock != PIN_LOCK_PATH || !is_protected_path(&floor.pin_lock) {
        return bad(format!("bad pin_lock reference {:?}", floor.pin_lock));
    }
    if !is_exact_path(&floor.workflow)
        || !is_workflow_path(&floor.workflow)
        || !is_protected_path(&floor.workflow)
    {
        return bad(format!("bad workflow path {:?}", floor.workflow));
    }
    if !is_mapping_id(&floor.job) {
        return bad(format!("job {:?} is not a clean id", floor.job));
    }
    if !is_mapping_id(&floor.step) {
        return bad(format!("step {:?} is not a clean id", floor.step));
    }
    if !is_mapping_id(&floor.stage.id) {
        return bad(format!("stage id {:?} is not a clean id", floor.stage.id));
    }
    validate_graph(&floor.graph)?;
    Ok(())
}

fn validate_graph(graph: &JavaFloorGraph) -> Result<(), JavaFloorError> {
    let bad = |message: String| Err(invalid_declaration(message));
    if graph.source_roots.is_empty() {
        return bad("graph source_roots must declare at least one root".to_string());
    }
    let mut seen_roots: BTreeSet<&str> = BTreeSet::new();
    for root in &graph.source_roots {
        if !is_source_root(root) {
            return bad(format!("graph source root {root:?} is not one exact path"));
        }
        if !seen_roots.insert(root.as_str()) {
            return bad(format!("duplicate graph source root {root:?}"));
        }
    }
    if graph.slices.is_empty() {
        return bad("graph must declare at least one slice".to_string());
    }
    let mut seen_names: BTreeSet<&str> = BTreeSet::new();
    let mut selectors: Vec<(&str, &str)> = Vec::new();
    let mut seen_selectors: BTreeSet<&str> = BTreeSet::new();
    for slice in &graph.slices {
        if !is_clean_token(&slice.name) {
            return bad(format!("slice name {:?} is not a clean id", slice.name));
        }
        if !seen_names.insert(slice.name.as_str()) {
            return bad(format!("duplicate slice name {:?}", slice.name));
        }
        if slice.packages.is_empty() {
            return bad(format!("slice {:?} declares no packages", slice.name));
        }
        for selector in &slice.packages {
            if !is_package_name(selector) {
                return bad(format!(
                    "slice {:?} has bad package selector {selector:?}",
                    slice.name
                ));
            }
            if !seen_selectors.insert(selector.as_str()) {
                return bad(format!("duplicate package selector {selector:?}"));
            }
            selectors.push((slice.name.as_str(), selector.as_str()));
        }
    }
    for (index, (left_slice, left)) in selectors.iter().enumerate() {
        for (right_slice, right) in &selectors[index + 1..] {
            if left_slice != right_slice && selectors_overlap(left, right) {
                return bad(format!(
                    "selectors {left:?} (slice {left_slice:?}) and {right:?} (slice {right_slice:?}) overlap"
                ));
            }
        }
    }
    Ok(())
}

fn package_matches(selector: &str, package: &str) -> bool {
    package == selector
        || (package.len() > selector.len()
            && package.starts_with(selector)
            && package.as_bytes()[selector.len()] == b'.')
}

fn selectors_overlap(left: &str, right: &str) -> bool {
    package_matches(left, right) || package_matches(right, left)
}

fn is_workflow_path(path: &str) -> bool {
    path.strip_prefix(WORKFLOWS_DIR).is_some_and(|rest| {
        !rest.is_empty()
            && !rest.ends_with('/')
            && (path.ends_with(".yml") || path.ends_with(".yaml"))
    })
}

/// An exact repo-relative POSIX path: no glob characters, no
/// leading `:` selector form, no traversal or absolute form.
fn is_exact_path(path: &str) -> bool {
    validate_posix_path(path).is_ok() && !path.contains(['*', '?', '[']) && !path.starts_with(':')
}

/// A source root is the snapshot root (`""`) or one exact
/// repo-relative path.
fn is_source_root(root: &str) -> bool {
    root.is_empty() || is_exact_path(root)
}

/// A Maven module/project directory: the snapshot root (`""`)
/// or one exact repo-relative path.
fn is_module_path(value: &str) -> bool {
    value.is_empty() || is_exact_path(value)
}

fn is_clean_token(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

/// A job, step, stage, or slice reference: one clean token
/// with no whitespace anywhere, so it cannot smuggle a second
/// word into the binding.
fn is_mapping_id(value: &str) -> bool {
    is_clean_token(value) && !value.chars().any(char::is_whitespace)
}

/// A Maven profile name passed to `-P`: ASCII alphanumerics,
/// `-`, `_`, and `.`, never starting with `-`.
fn is_profile_name(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A dotted package name: every segment is a Java identifier.
fn is_package_name(name: &str) -> bool {
    !name.is_empty() && name.split('.').all(is_java_ident)
}

fn is_java_ident(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => {
            (first.is_alphabetic() || first == '_' || first == '$')
                && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        }
        None => false,
    }
}

#[cfg(test)]
#[path = "java_floor_tests.rs"]
mod tests;
