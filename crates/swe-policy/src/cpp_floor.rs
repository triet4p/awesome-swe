//! C++ floor declaration bound from base policy data.
//!
//! The caller supplies trusted-side texts only: the
//! `[cpp_floor]` subsection of `.swe/policy.toml` at the base
//! commit declares the floor, and the workflow it names is read
//! at the same base through the protected-inputs loader. This
//! module reads no repository content, spawns nothing, and
//! never sees head-side values: a head-only policy, workflow,
//! pin, or build-config file can neither enable the floor nor
//! relax a binding made here. The policy file, the workflow
//! tree, and [`PIN_LOCK_PATH`] are protected inputs (see
//! [`crate::protected_inputs`]), and the app seam additionally
//! treats every reference this declaration names as protected
//! drift, so a diff that touches the graph, the recipe, the
//! trusted style/tidy config, the stage mapping, or the pin
//! reference routes through the existing protected-input
//! disposition instead of taking effect.
//!
//! Declaration shape (absent subsection = floor disabled;
//! present-but-invalid = the required check is incomplete):
//!
//! ```toml
//! [cpp_floor]
//! project = "native"
//! recipe = "native/CMakeLists.txt"
//! pin_lock = "tools/cpp-floor.lock"
//! style_file = "native/.clang-format"
//! tidy_config = "native/.clang-tidy"
//! workflow = ".github/workflows/cpp-stage.yml"
//! job = "test"
//! step = "ctest"
//!
//! [[cpp_floor.unit]]
//! id = "core"
//! directories = ["native/core"]
//!
//! [cpp_floor.stage]
//! id = "unit"
//! ```
//!
//! `project` is the repo-relative project directory (`""` is
//! the snapshot root) and bounds the recipe path and every
//! unit directory: the declared scope never reaches outside
//! the project it names. `recipe` is the exact repo-relative
//! build recipe of that project. `style_file` and
//! `tidy_config` name the one trusted clang-format style and
//! clang-tidy configuration the native legs must run under;
//! they are references, never discovered beside the sources.
//! Each unit names its stable id and the repo-relative
//! directories it owns (`""` names the snapshot root, so it
//! is in-boundary only for a root project; a non-root unit
//! owns the project directory itself or paths below it);
//! several units may declare the same directory.
//! `[cpp_floor.stage]`
//! names the single stage the declared job/step mapping must
//! bind. Unknown keys are rejected.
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

/// Policy file whose `[cpp_floor]` subsection binds the floor.
pub const POLICY_PATH: &str = ".swe/policy.toml";

/// The one trusted C++ pin lock a declaration may reference.
/// The adapter parses this same file's text read at the base;
/// no competing lock is accepted.
pub const PIN_LOCK_PATH: &str = "tools/cpp-floor.lock";

/// Directory every declared workflow path must lie under.
const WORKFLOWS_DIR: &str = ".github/workflows/";

/// One declared C++ floor, validated from base policy data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppFloor {
    /// Repo-relative project directory (`""` is the snapshot
    /// root). Bounds the recipe and every unit directory.
    pub project: String,
    /// Exact repo-relative path of the project's build
    /// recipe, inside [`Self::project`] when it is non-empty.
    pub recipe: String,
    /// Reference to the trusted pin lock; always
    /// [`PIN_LOCK_PATH`] in a valid declaration.
    pub pin_lock: String,
    /// Exact repo-relative path of the trusted clang-format
    /// style file, read from the base snapshot.
    pub style_file: String,
    /// Exact repo-relative path of the trusted clang-tidy
    /// configuration, read from the base snapshot.
    pub tidy_config: String,
    /// Repo-relative workflow path under `.github/workflows/`.
    pub workflow: String,
    /// Workflow job id holding the stage step.
    pub job: String,
    /// Step id the stage must bind.
    pub step: String,
    /// Declared build units and the directories each owns.
    pub units: Vec<CppUnit>,
    /// The single declared stage.
    pub stage: CppFloorStage,
}

impl CppFloor {
    /// Validate every declaration rule against this value.
    /// Shared by parsing and by callers that hand-assemble a
    /// floor, so neither path can bypass the rules.
    pub fn validate(&self) -> Result<(), CppFloorError> {
        validate_floor(self)
    }

    /// Every trusted reference this declaration names: the pin
    /// lock, the build recipe, the style and tidy configs, and
    /// the workflow. The app seam treats a head change to any
    /// of these paths as protected drift, so the effective
    /// inputs stay the base ones unless the existing
    /// disposition approves the change.
    pub fn reference_paths(&self) -> Vec<String> {
        vec![
            self.pin_lock.clone(),
            self.recipe.clone(),
            self.style_file.clone(),
            self.tidy_config.clone(),
            self.workflow.clone(),
        ]
    }
}

/// One declared build unit: a stable id plus the repo-relative
/// directories (POSIX form, segment-boundary prefixes) whose
/// translation units and headers it owns. `""` names the
/// snapshot root and is accepted only when the declared
/// project is the root itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppUnit {
    /// Unit identifier, stable across the declaration.
    pub id: String,
    /// Repo-relative directories the unit owns, in
    /// declaration order.
    pub directories: Vec<String>,
}

/// The one stage a floor declaration may name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppFloorStage {
    /// Stage identifier, bound by the declared job/step mapping.
    pub id: String,
}

/// Why a declaration was rejected (required incomplete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CppFloorError {
    /// The `[cpp_floor]` declaration is malformed or invalid.
    InvalidDeclaration(String),
}

impl fmt::Display for CppFloorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDeclaration(message) => write!(f, "invalid [cpp_floor]: {message}"),
        }
    }
}

impl std::error::Error for CppFloorError {}

fn invalid_declaration(message: impl Into<String>) -> CppFloorError {
    CppFloorError::InvalidDeclaration(message.into())
}

/// Raw policy file: only the floor subsection is read. Other
/// top-level keys belong to the wider policy format and are
/// ignored; inside the subsection every key is checked
/// strictly.
#[derive(Debug, Deserialize)]
struct PolicyFile {
    cpp_floor: Option<CppFloorRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CppFloorRaw {
    project: String,
    recipe: String,
    pin_lock: String,
    style_file: String,
    tidy_config: String,
    workflow: String,
    job: String,
    step: String,
    unit: Vec<UnitRaw>,
    stage: StageRaw,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnitRaw {
    id: String,
    directories: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageRaw {
    id: String,
}

/// Parse and validate the `[cpp_floor]` subsection of a policy
/// file text taken from the base snapshot. `Ok(None)` means
/// the policy declares no subsection and the floor stays
/// disabled: absence of the trusted opt-in is not an error.
/// Duplicate keys, unknown keys, missing fields, glob paths,
/// references outside the declared project, duplicate units
/// or directories, and any other shape violation in a present
/// subsection are errors.
pub fn parse_policy(text: &str) -> Result<Option<CppFloor>, CppFloorError> {
    let file: PolicyFile =
        toml::from_str(text).map_err(|err| invalid_declaration(err.to_string()))?;
    file.cpp_floor
        .map(|raw| {
            let floor = CppFloor {
                project: raw.project,
                recipe: raw.recipe,
                pin_lock: raw.pin_lock,
                style_file: raw.style_file,
                tidy_config: raw.tidy_config,
                workflow: raw.workflow,
                job: raw.job,
                step: raw.step,
                units: raw
                    .unit
                    .into_iter()
                    .map(|unit| CppUnit {
                        id: unit.id,
                        directories: unit.directories,
                    })
                    .collect(),
                stage: CppFloorStage { id: raw.stage.id },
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
/// what a step runs is workflow data the binding layer reads,
/// never executes here. A readable workflow matches when the
/// declared job holds exactly one step with the declared id
/// carrying a string `run`. YAML is parsed as data only. The
/// YAML parser rejects duplicate mapping keys and
/// multi-document streams, and both surface here as
/// incomplete.
pub fn evaluate_mapping(floor: &CppFloor, workflow: Option<&str>) -> MappingOutcome {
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
fn validate_floor(floor: &CppFloor) -> Result<(), CppFloorError> {
    let bad = |message: String| Err(invalid_declaration(message));
    if !is_module_path(&floor.project) {
        return bad(format!("bad project path {:?}", floor.project));
    }
    if !is_exact_path(&floor.recipe) || !is_under_project(&floor.project, &floor.recipe, true) {
        return bad(format!(
            "bad recipe reference {:?} for project {:?}",
            floor.recipe, floor.project
        ));
    }
    if floor.pin_lock != PIN_LOCK_PATH || !is_protected_path(&floor.pin_lock) {
        return bad(format!("bad pin_lock reference {:?}", floor.pin_lock));
    }
    if !is_exact_path(&floor.style_file) {
        return bad(format!("bad style_file reference {:?}", floor.style_file));
    }
    if !is_exact_path(&floor.tidy_config) {
        return bad(format!("bad tidy_config reference {:?}", floor.tidy_config));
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
    validate_units(&floor.project, &floor.units)?;
    Ok(())
}

fn validate_units(project: &str, units: &[CppUnit]) -> Result<(), CppFloorError> {
    let bad = |message: String| Err(invalid_declaration(message));
    if units.is_empty() {
        return bad("must declare at least one unit".to_string());
    }
    let mut seen_ids: BTreeSet<&str> = BTreeSet::new();
    for unit in units {
        if !is_mapping_id(&unit.id) {
            return bad(format!("unit id {:?} is not a clean id", unit.id));
        }
        if !seen_ids.insert(unit.id.as_str()) {
            return bad(format!("duplicate unit id {:?}", unit.id));
        }
        if unit.directories.is_empty() {
            return bad(format!("unit {:?} declares no directories", unit.id));
        }
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for directory in &unit.directories {
            if !is_unit_directory(directory) || !is_under_project(project, directory, false) {
                return bad(format!(
                    "unit {:?} directory {directory:?} is not inside project {project:?}",
                    unit.id
                ));
            }
            if !seen.insert(directory.as_str()) {
                return bad(format!(
                    "unit {:?} duplicates directory {directory:?}",
                    unit.id
                ));
            }
        }
    }
    Ok(())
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

/// A unit directory is the snapshot root (`""`) or one exact
/// repo-relative path; the project-boundary check decides
/// whether either spelling is inside the declared project.
fn is_unit_directory(directory: &str) -> bool {
    directory.is_empty() || is_exact_path(directory)
}

/// A project directory: the snapshot root (`""`) or one exact
/// repo-relative path.
fn is_module_path(value: &str) -> bool {
    value.is_empty() || is_exact_path(value)
}

/// Whether `path` lies inside `project` at a segment boundary.
/// The empty project is the snapshot root and contains every
/// path. With `file` set the path must name something strictly
/// below the project (a recipe file, never the project
/// directory itself); without it the project directory itself
/// is inside its own boundary.
fn is_under_project(project: &str, path: &str, file: bool) -> bool {
    if project.is_empty() {
        return !file || !path.is_empty();
    }
    if path == project {
        return !file;
    }
    path.strip_prefix(project)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn is_clean_token(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

/// A job, step, stage, or unit reference: one clean token
/// with no whitespace anywhere, so it cannot smuggle a second
/// word into the binding.
fn is_mapping_id(value: &str) -> bool {
    is_clean_token(value) && !value.chars().any(char::is_whitespace)
}

#[cfg(test)]
#[path = "cpp_floor_tests.rs"]
mod tests;
