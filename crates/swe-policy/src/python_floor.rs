//! Python floor declaration and CI stage mapping, bound from base data.
//!
//! The caller supplies trusted-side snapshot texts only: the
//! `[python_floor]` subsection of `.swe/policy.toml` at the base
//! commit declares the floor, and the workflow it names is read at
//! the same base. This module reads no repository content, spawns
//! nothing, and parses YAML strictly as data. Head-side values
//! grant nothing: a head-only policy, workflow, or pin can neither
//! enable the floor nor relax a binding made here.
//!
//! Declaration shape (absent subsection = floor disabled;
//! present-but-invalid = the required check is incomplete):
//!
//! ```toml
//! [python_floor]
//! import_root = "src"
//! type_root = "typed"
//! workflow = ".github/workflows/fixture-stage.yml"
//! job = "test"
//! step = "pytest"
//!
//! [python_floor.stage]
//! id = "unit"
//! paths = ["tests/test_stage.txt"]
//! ```
//!
//! Exactly one stage is declared, with exact repo-relative paths
//! (never globs) usable as literal shell words. The workflow path
//! lies under `.github/workflows/`. Unknown or duplicate keys are
//! rejected, so a typo cannot silently widen a binding.
//!
//! Mapping match: the declared job exists, the declared step id
//! exists among its steps, and that step's `run` token-equals
//! [`expected_command`] — `python -m pytest --doctest-glob=test_*.txt`
//! plus exactly the stage paths in declared order. Near-miss
//! commands, expressions, shell operators, quoted or reordered
//! paths, matrix strategies, reusable jobs, and `uses` steps never
//! match. Absent workflow/job/step/command in a readable workflow
//! is a violation; malformed YAML or declaration is incomplete.
//! When a violation is emitted (e.g. only once collection
//! completed) remains the caller's decision.

use std::collections::BTreeSet;
use std::fmt;

use crate::scope::validate_posix_path;
use serde::Deserialize;
use serde_yaml_ng::{Mapping, Value};

/// Policy file whose `[python_floor]` subsection binds the floor.
pub const POLICY_PATH: &str = ".swe/policy.toml";

/// Path of the pin lock for the Python floor tools.
pub const PYTHON_FLOOR_LOCK_PATH: &str = "tools/python-floor.lock";

/// Directory every declared workflow path must lie under.
const WORKFLOWS_DIR: &str = ".github/workflows/";

/// The only doctest-glob argument a matching command may carry.
const DOCTEST_GLOB_ARG: &str = "--doctest-glob=test_*.txt";

/// One declared Python floor, validated from base policy data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonFloor {
    /// Repo-relative import root indexing Python modules.
    pub import_root: String,
    /// Repo-relative root the typed gate runs over.
    pub type_root: String,
    /// Repo-relative workflow path under `.github/workflows/`.
    pub workflow: String,
    /// Workflow job id holding the stage step.
    pub job: String,
    /// Step id whose `run` must equal the expected command.
    pub step: String,
    /// The single declared stage.
    pub stage: PythonFloorStage,
}

/// The one stage a floor declaration may name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonFloorStage {
    /// Stage identifier, bound by the declared paths and command.
    pub id: String,
    /// Exact repo-relative collection paths, in command order.
    pub paths: Vec<String>,
}

/// Tool pins parsed from [`PYTHON_FLOOR_LOCK_PATH`] text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonFloorPins {
    /// Pinned Pyright version token.
    pub pyright: String,
    /// Pinned pytest version token.
    pub pytest: String,
}

/// Why a declaration or pin lock was rejected (required incomplete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PythonFloorError {
    /// The `[python_floor]` declaration is malformed or invalid.
    InvalidDeclaration(String),
    /// The pin lock text is malformed or incomplete.
    InvalidPinLock(String),
}

impl fmt::Display for PythonFloorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDeclaration(message) => write!(f, "invalid [python_floor]: {message}"),
            Self::InvalidPinLock(message) => write!(f, "invalid pin lock: {message}"),
        }
    }
}

impl std::error::Error for PythonFloorError {}

fn invalid_declaration(message: impl Into<String>) -> PythonFloorError {
    PythonFloorError::InvalidDeclaration(message.into())
}

fn invalid_pin_lock(message: impl Into<String>) -> PythonFloorError {
    PythonFloorError::InvalidPinLock(message.into())
}

/// Raw policy file: only the floor subsection is read. Other
/// top-level keys belong to the wider policy format and are ignored;
/// inside the subsection every key is checked strictly.
#[derive(Debug, Deserialize)]
struct PolicyFile {
    python_floor: Option<PythonFloorRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PythonFloorRaw {
    import_root: String,
    type_root: String,
    workflow: String,
    job: String,
    step: String,
    stage: StageRaw,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageRaw {
    id: String,
    paths: Vec<String>,
}

/// Parse and validate the `[python_floor]` subsection of a policy
/// file text taken from the base snapshot. `Ok(None)` means the
/// policy declares no subsection and the floor stays disabled.
/// Duplicate keys, unknown keys, missing fields, glob paths, and
/// any other shape violation are errors.
pub fn parse_policy(text: &str) -> Result<Option<PythonFloor>, PythonFloorError> {
    let file: PolicyFile =
        toml::from_str(text).map_err(|err| invalid_declaration(err.to_string()))?;
    file.python_floor
        .map(|raw| {
            let floor = PythonFloor {
                import_root: raw.import_root,
                type_root: raw.type_root,
                workflow: raw.workflow,
                job: raw.job,
                step: raw.step,
                stage: PythonFloorStage {
                    id: raw.stage.id,
                    paths: raw.stage.paths,
                },
            };
            validate_floor(&floor)?;
            Ok(floor)
        })
        .transpose()
}

/// Parse the pinned tool versions from a [`PYTHON_FLOOR_LOCK_PATH`]
/// text read at the base. The format is one `name = "version"` line
/// per pin with `#` comment lines allowed; both `pyright` and
/// `pytest` must appear exactly once, values must be single
/// whitespace-free tokens, and unknown keys are rejected. This
/// parser checks format only; comparing the tokens against the
/// expected binaries is the caller's binding step.
pub fn parse_pin_lock(text: &str) -> Result<PythonFloorPins, PythonFloorError> {
    let mut pyright: Option<String> = None;
    let mut pytest: Option<String> = None;
    for (index, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line_no = index + 1;
        let Some((key, rest)) = line.split_once('=') else {
            return Err(invalid_pin_lock(format!("line {line_no}: bad pin line")));
        };
        let key = key.trim();
        let token = pin_token(rest.trim())
            .ok_or_else(|| invalid_pin_lock(format!("line {line_no}: bad pin value")))?;
        let slot = match key {
            "pyright" => &mut pyright,
            "pytest" => &mut pytest,
            other => {
                return Err(invalid_pin_lock(format!(
                    "line {line_no}: unknown pin {other:?}"
                )));
            }
        };
        if slot.is_some() {
            return Err(invalid_pin_lock(format!(
                "line {line_no}: duplicate pin {key:?}"
            )));
        }
        *slot = Some(token);
    }
    Ok(PythonFloorPins {
        pyright: pyright.ok_or_else(|| invalid_pin_lock("missing pyright pin"))?,
        pytest: pytest.ok_or_else(|| invalid_pin_lock("missing pytest pin"))?,
    })
}

fn pin_token(rest: &str) -> Option<String> {
    let token = rest.strip_prefix('"')?.strip_suffix('"')?;
    if token.is_empty()
        || token.contains('"')
        || token.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(token.to_string())
}

/// The one literal command a matching step must run for `floor`:
/// `python -m pytest --doctest-glob=test_*.txt` followed by the
/// stage paths in declared order.
pub fn expected_command(floor: &PythonFloor) -> String {
    format!(
        "python -m pytest {DOCTEST_GLOB_ARG} {}",
        floor.stage.paths.join(" ")
    )
}

/// Decision for one stage-to-CI mapping evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingVerdict {
    /// Job, step, and literal command all match the declaration.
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
    /// The step runs no acceptable command: `run` is absent (a
    /// `uses` step is not evidence), differs from the expected
    /// literal command, or the job carries a matrix `strategy`.
    CommandMismatch,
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
/// `workflow` is the text at the floor's declared workflow path in
/// the base snapshot, or `None` when that path is absent there.
/// The floor is re-validated first, so a caller-constructed value
/// cannot bypass the declaration rules. YAML is parsed as data
/// only; nothing in it is executed. The YAML parser rejects
/// duplicate mapping keys and multi-document streams, and both
/// surface here as incomplete.
pub fn evaluate_mapping(floor: &PythonFloor, workflow: Option<&str>) -> MappingOutcome {
    use MappingIssue::{CommandMismatch as Cmd, MissingJob, MissingStep, MissingWorkflow};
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
        return violation(Cmd, format!("job {:?} has a matrix strategy", floor.job));
    }
    if mapping_get(job, "uses").is_some() {
        return violation(MissingStep, format!("job {:?} reusable", floor.job));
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
        None => violation(Cmd, format!("step {:?} has no run", floor.step)),
        Some(run) => match as_str(run) {
            None => incomplete(format!("step {:?} has a non-string run", floor.step)),
            Some(run) => {
                let expected = expected_command(floor);
                if run.split_whitespace().eq(expected.split_whitespace()) {
                    matched()
                } else {
                    violation(Cmd, format!("runs {run:?}, expected {expected:?}"))
                }
            }
        },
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
/// Shared by parsing and by mapping evaluation.
fn validate_floor(floor: &PythonFloor) -> Result<(), PythonFloorError> {
    let bad = |message: String| Err(invalid_declaration(message));
    if !is_exact_path(&floor.import_root) {
        return bad(format!("bad import_root {:?}", floor.import_root));
    }
    if !is_exact_path(&floor.type_root) {
        return bad(format!("bad type_root {:?}", floor.type_root));
    }
    if !is_exact_path(&floor.workflow) || !is_workflow_path(&floor.workflow) {
        return bad(format!("bad workflow path {:?}", floor.workflow));
    }
    if !is_clean_token(&floor.job) {
        return bad(format!("job {:?} is not a clean id", floor.job));
    }
    if !is_clean_token(&floor.step) {
        return bad(format!("step {:?} is not a clean id", floor.step));
    }
    if !is_stage_id(&floor.stage.id) {
        return bad(format!("stage id {:?} is not a clean id", floor.stage.id));
    }
    if floor.stage.paths.is_empty() {
        return bad("stage paths must declare at least one path".to_string());
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for path in &floor.stage.paths {
        if !is_literal_path(path) {
            return bad(format!("stage path {path:?} is not one exact literal path"));
        }
        if !seen.insert(path.as_str()) {
            return bad(format!("duplicate stage path {path:?}"));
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

/// A stage path must also survive verbatim as one shell word in
/// the workflow command: no whitespace, quoting, operators,
/// substitution, or a leading `-` pytest would read as a flag.
fn is_literal_path(path: &str) -> bool {
    is_exact_path(path)
        && !path.starts_with('-')
        && !path
            .chars()
            .any(|c| c.is_whitespace() || "`'\"$;|&<>(){}".contains(c))
}

fn is_clean_token(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

fn is_stage_id(value: &str) -> bool {
    is_clean_token(value) && !value.chars().any(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::{
        MappingIssue, MappingVerdict, PythonFloor, evaluate_mapping, expected_command,
        parse_pin_lock, parse_policy,
    };

    const POLICY: &str = "\
enabled = true

[python_floor]
import_root = \"src\"
type_root = \"typed\"
workflow = \".github/workflows/fixture-stage.yml\"
job = \"test\"
step = \"pytest\"

[python_floor.stage]
id = \"unit\"
paths = [\"tests/test_stage.txt\"]
";

    fn floor() -> PythonFloor {
        parse_policy(POLICY).expect("parses").expect("enabled")
    }

    /// Workflow text for one job/step whose run command is `run`;
    /// an empty `run` omits the key (a `uses`-only step).
    fn workflow_with(run: &str) -> String {
        let run_line = if run.is_empty() {
            "        uses: actions/checkout@v4\n".to_string()
        } else {
            format!("        run: {run}\n")
        };
        format!(
            "name: fixture\non: [push]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - id: pytest\n{run_line}"
        )
    }

    fn exact_command() -> String {
        "python -m pytest --doctest-glob=test_*.txt tests/test_stage.txt".to_string()
    }

    fn assert_violation(outcome: &super::MappingOutcome, issue: MappingIssue) {
        assert_eq!(outcome.verdict, MappingVerdict::Violation, "{outcome:?}");
        assert_eq!(outcome.issue, Some(issue), "{outcome:?}");
    }

    fn assert_incomplete(outcome: &super::MappingOutcome) {
        assert_eq!(outcome.verdict, MappingVerdict::Incomplete, "{outcome:?}");
        assert_eq!(outcome.issue, None, "{outcome:?}");
        assert!(outcome.detail.is_some(), "{outcome:?}");
    }

    #[test]
    fn parses_the_declared_floor_shape() {
        let parsed = floor();
        assert_eq!(parsed.import_root, "src");
        assert_eq!(parsed.type_root, "typed");
        assert_eq!(parsed.workflow, ".github/workflows/fixture-stage.yml");
        assert_eq!(parsed.job, "test");
        assert_eq!(parsed.step, "pytest");
        assert_eq!(parsed.stage.id, "unit");
        assert_eq!(parsed.stage.paths, ["tests/test_stage.txt"]);
        assert_eq!(expected_command(&parsed), exact_command());
    }

    #[test]
    fn absent_subsection_leaves_the_floor_disabled() {
        assert_eq!(parse_policy("enabled = true\n").unwrap(), None);
        assert_eq!(parse_policy("").unwrap(), None);
    }

    #[test]
    fn rejects_glob_and_escaping_stage_paths() {
        for paths in [
            "[\"tests/*.txt\"]",
            "[\"tests/test_?.txt\"]",
            "[\"tests/[a].txt\"]",
            "[\"../tests/test_stage.txt\"]",
            "[]",
            "[\"tests/test_stage.txt\", \"tests/test_stage.txt\"]",
            "[\"tests/my file.txt\"]",
            "[\"-tests/test_stage.txt\"]",
            "[\"tests/$HOME.txt\"]",
        ] {
            let text = POLICY.replace("[\"tests/test_stage.txt\"]", paths);
            assert!(
                parse_policy(&text).is_err(),
                "paths {paths} must be rejected"
            );
        }
    }

    #[test]
    fn rejects_bad_roots_workflow_and_ids() {
        let rejected = |text: &str| assert!(parse_policy(text).is_err(), "{text:?}");
        for (target, good, bad) in [
            ("import_root", "\"src\"", "\"src/*.py\""),
            ("import_root", "\"src\"", "\"/abs\""),
            ("import_root", "\"src\"", "\"src/../escape\""),
            ("type_root", "\"typed\"", "\"\""),
        ] {
            rejected(&POLICY.replace(&format!("{target} = {good}"), &format!("{target} = {bad}")));
        }
        for workflow in [
            "\".github/not-workflows/stage.yml\"",
            "\"workflows/stage.yml\"",
            "\".github/workflows/\"",
            "\".github/workflows/stage.txt\"",
            "\".github/workflows/*.yml\"",
            "\"/abs/stage.yml\"",
        ] {
            rejected(&POLICY.replace("\".github/workflows/fixture-stage.yml\"", workflow));
        }
        for (key, good, bad) in [
            ("job", "\"test\"", "\"\""),
            ("job", "\"test\"", "\" test\""),
            ("step", "\"pytest\"", "\"test \""),
            ("id", "\"unit\"", "\"\""),
            ("id", "\"unit\"", "\"my stage\""),
        ] {
            rejected(&POLICY.replace(&format!("{key} = {good}"), &format!("{key} = {bad}")));
        }
    }

    #[test]
    fn rejects_unknown_duplicate_and_mistyped_keys() {
        let unknown = format!("{POLICY}surprise = true\n");
        assert!(parse_policy(&unknown).is_err());
        let unknown_stage = POLICY.replace("id = \"unit\"", "id = \"unit\"\nextra = 1");
        assert!(parse_policy(&unknown_stage).is_err());
        let duplicate = POLICY.replace("job = \"test\"", "job = \"test\"\njob = \"other\"");
        assert!(parse_policy(&duplicate).is_err());
        let missing = POLICY.replace("step = \"pytest\"\n", "");
        assert!(parse_policy(&missing).is_err());
        let mistyped = POLICY.replace(
            "paths = [\"tests/test_stage.txt\"]",
            "paths = \"tests/test_stage.txt\"",
        );
        assert!(parse_policy(&mistyped).is_err());
        assert!(parse_policy("python_floor = \"on\"\n").is_err());
        assert!(parse_policy("[python_floor\n").is_err());
    }

    #[test]
    fn exact_job_step_and_command_match() {
        let outcome = evaluate_mapping(&floor(), Some(&workflow_with(&exact_command())));
        assert_eq!(outcome.verdict, MappingVerdict::Matched, "{outcome:?}");
        assert_eq!(outcome.issue, None);
        // Runs of blank space between tokens still token-equal.
        let spaced = "python  -m\tpytest   --doctest-glob=test_*.txt    tests/test_stage.txt";
        let outcome = evaluate_mapping(&floor(), Some(&workflow_with(spaced)));
        assert_eq!(outcome.verdict, MappingVerdict::Matched, "{outcome:?}");
    }

    #[test]
    fn near_miss_commands_do_not_match() {
        let near_misses = [
            "python3 -m pytest --doctest-glob=test_*.txt tests/test_stage.txt",
            "pytest --doctest-glob=test_*.txt tests/test_stage.txt",
            "python -m pytest --doctest-glob=test_*.txt tests/other.txt",
            "python -m pytest --doctest-glob=test_*.txt tests/*.txt",
            "python -m pytest --doctest-glob=test_*.txt",
            "python -m pytest --doctest-glob=test_*.txt tests/test_stage.txt tests/extra.txt",
            "python -m pytest -q --doctest-glob=test_*.txt tests/test_stage.txt",
            "python -m pytest --doctest-glob=\"test_*.txt\" tests/test_stage.txt",
            "python -m pytest --doctest-glob test_*.txt tests/test_stage.txt",
            "python -m pytest --doctest-glob=test_*.py tests/test_stage.txt",
            "python -m pytest --doctest-glob=test_*.txt ${{ stage.paths }}",
            "python -m pytest --doctest-glob=test_*.txt tests/test_stage.txt && echo ok",
            "python -m pytest --doctest-glob=test_*.txt tests/test_stage.txt; echo ok",
            "python -m pytest --doctest-glob=test_*.txt $(cat paths.txt)",
            "python -m pytest --collect-only --doctest-glob=test_*.txt tests/test_stage.txt",
        ];
        for run in near_misses {
            let outcome = evaluate_mapping(&floor(), Some(&workflow_with(run)));
            assert_violation(&outcome, MappingIssue::CommandMismatch);
        }
    }

    #[test]
    fn same_job_name_with_other_step_or_paths_does_not_match() {
        let other_step = workflow_with(&exact_command()).replace("- id: pytest", "- id: other");
        let out = evaluate_mapping(&floor(), Some(&other_step));
        assert_violation(&out, MappingIssue::MissingStep);
        let other_job = workflow_with(&exact_command()).replace("  test:", "  other:");
        let out = evaluate_mapping(&floor(), Some(&other_job));
        assert_violation(&out, MappingIssue::MissingJob);
    }

    #[test]
    fn missing_workflow_job_step_and_command_are_violations() {
        let uses_only = workflow_with("");
        let no_jobs = "name: fixture\non: [push]\n";
        let no_steps = "jobs:\n  test:\n    runs-on: ubuntu-latest\n";
        let cases: [(Option<&str>, MappingIssue); 4] = [
            (None, MappingIssue::MissingWorkflow),
            (Some(no_jobs), MappingIssue::MissingJob),
            (Some(no_steps), MappingIssue::MissingStep),
            (Some(&uses_only), MappingIssue::CommandMismatch),
        ];
        for (text, issue) in cases {
            assert_violation(&evaluate_mapping(&floor(), text), issue);
        }
    }

    #[test]
    fn reusable_matrix_and_merged_jobs_are_not_evidence() {
        let reusable = "jobs:\n  test:\n    uses: ./.github/workflows/reusable.yml\n";
        let merged = "base: &base\n  steps:\n    - id: pytest\n      run: python -m pytest --doctest-glob=test_*.txt tests/test_stage.txt\njobs:\n  test:\n    <<: *base\n";
        let matrix = workflow_with(&exact_command()).replace(
            "    runs-on: ubuntu-latest\n",
            "    runs-on: ubuntu-latest\n    strategy:\n      matrix:\n        os: [ubuntu-latest]\n",
        );
        for (text, issue) in [
            (reusable, MappingIssue::MissingStep),
            (merged, MappingIssue::MissingStep),
            (matrix.as_str(), MappingIssue::CommandMismatch),
        ] {
            assert_violation(&evaluate_mapping(&floor(), Some(text)), issue);
        }
    }

    #[test]
    fn command_paths_must_follow_declared_order_and_set() {
        let mut floor = floor();
        floor.stage.paths = vec!["tests/a.txt".to_string(), "tests/b.txt".to_string()];
        let ordered = "python -m pytest --doctest-glob=test_*.txt tests/a.txt tests/b.txt";
        let good = evaluate_mapping(&floor, Some(&workflow_with(ordered)));
        assert_eq!(good.verdict, MappingVerdict::Matched, "{good:?}");
        let reordered = "python -m pytest --doctest-glob=test_*.txt tests/b.txt tests/a.txt";
        let bad = evaluate_mapping(&floor, Some(&workflow_with(reordered)));
        assert_violation(&bad, MappingIssue::CommandMismatch);
    }

    #[test]
    fn invalid_yaml_and_malformed_structure_are_incomplete() {
        let cases = [
            "jobs: [\n".to_string(),
            "jobs:\n  test:\n\tsteps: []\n".to_string(),
            "jobs: {}\n---\njobs: {}\n".to_string(),
            "- just\n- a\n- list\n".to_string(),
            "jobs: nope\n".to_string(),
            "jobs:\n  test: nope\n".to_string(),
            "jobs:\n  test:\n    steps: nope\n".to_string(),
            "jobs:\n  test:\n    steps:\n      - nope\n".to_string(),
            workflow_with("").replace("uses: actions/checkout@v4", "run: [1, 2]"),
        ];
        for text in &cases {
            assert_incomplete(&evaluate_mapping(&floor(), Some(text)));
        }
    }

    #[test]
    fn duplicate_yaml_keys_and_step_ids_are_incomplete() {
        let duplicate_key = workflow_with(&exact_command()).replace(
            "    runs-on: ubuntu-latest\n",
            "    runs-on: ubuntu-latest\n    runs-on: windows-latest\n",
        );
        assert_incomplete(&evaluate_mapping(&floor(), Some(&duplicate_key)));
        let mut duplicate_step = workflow_with(&exact_command());
        duplicate_step.push_str(&format!(
            "      - id: pytest\n        run: {}\n",
            exact_command()
        ));
        assert_incomplete(&evaluate_mapping(&floor(), Some(&duplicate_step)));
    }

    #[test]
    fn invalid_declaration_is_incomplete_even_with_exact_workflow() {
        let mut glob_floor = floor();
        glob_floor.stage.paths = vec!["tests/*.txt".to_string()];
        let mut bad_job = floor();
        bad_job.job = " test".to_string();
        let workflow = workflow_with(&exact_command());
        for bad in [glob_floor, bad_job] {
            assert_incomplete(&evaluate_mapping(&bad, Some(&workflow)));
        }
    }

    #[test]
    fn parses_pin_lock_in_declared_format() {
        let text = "# comment\npyright = \"1.1.411\"\n\npytest = \"8.4.1\"\n";
        let pins = parse_pin_lock(text).expect("lock parses");
        assert_eq!(
            (pins.pyright.as_str(), pins.pytest.as_str()),
            ("1.1.411", "8.4.1")
        );
        let reversed = "pytest = \"8.4.1\"\npyright = \"1.1.411\"  \n";
        assert_eq!(parse_pin_lock(reversed).unwrap(), pins);
    }

    #[test]
    fn rejects_incomplete_or_ambiguous_pin_lock() {
        for text in [
            "pyright = \"1.1.411\"\n",
            "pytest = \"8.4.1\"\n",
            "",
            "pyright = \"1.1.411\"\npyright = \"1.1.412\"\npytest = \"8.4.1\"\n",
            "pyright = \"1.1.411\"\npytest = \"8.4.1\"\nruff = \"0.11.13\"\n",
            "pyright = 1.1.411\npytest = \"8.4.1\"\n",
            "pyright = \"\"\npytest = \"8.4.1\"\n",
            "pyright = \"1.1.411 \"\npytest = \"8.4.1\"\n",
            "pyright \"1.1.411\"\npytest = \"8.4.1\"\n",
        ] {
            assert!(
                parse_pin_lock(text).is_err(),
                "lock {text:?} must be rejected"
            );
        }
    }
}
