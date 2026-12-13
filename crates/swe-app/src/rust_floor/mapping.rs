//! Stage-to-CI mapping evaluation for the Rust floor.

use serde_yaml_ng::{Mapping, Value};
use swe_model::Finding;
use swe_policy::rust_floor::RustFloor;

use super::finding;
use crate::BindingInfo;

/// Decision for one stage-to-CI mapping evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MappingOutcome {
    Matched,
    Violation(String),
    Incomplete(String),
}

/// Match the declared stage against workflow YAML data read at
/// the base. The declaration binds job and step identity only
/// (it names no command), so a readable workflow matches when
/// the declared job holds exactly one step with the declared
/// id carrying a string `run`. YAML is parsed as data only;
/// nothing is executed.
pub(super) fn evaluate_mapping(floor: &RustFloor, workflow: Option<&str>) -> MappingOutcome {
    use MappingOutcome::{Incomplete, Matched, Violation};
    if let Err(err) = floor.validate() {
        return Incomplete(err.to_string());
    }
    let Some(text) = workflow else {
        return Violation(format!("missing workflow {:?}", floor.workflow));
    };
    let root: Value = match serde_yaml_ng::from_str(text) {
        Ok(value) => value,
        Err(err) => return Incomplete(format!("invalid workflow YAML: {err}")),
    };
    let Some(root) = as_mapping(&root) else {
        return Incomplete("workflow root is not a mapping".to_string());
    };
    let Some(jobs) = mapping_get(root, "jobs") else {
        return Violation(format!("declared job {:?} absent: no jobs", floor.job));
    };
    let Some(jobs) = as_mapping(jobs) else {
        return Incomplete("workflow `jobs` is not a mapping".to_string());
    };
    let Some(job) = mapping_get(jobs, &floor.job) else {
        return Violation(format!("declared job {:?} absent", floor.job));
    };
    let Some(job) = as_mapping(job) else {
        return Incomplete(format!("declared job {:?} is not a mapping", floor.job));
    };
    if mapping_get(job, "strategy").is_some() {
        return Violation(format!("job {:?} has a matrix strategy", floor.job));
    }
    if mapping_get(job, "uses").is_some() {
        return Violation(format!("job {:?} reusable, has no own steps", floor.job));
    }
    let Some(steps) = mapping_get(job, "steps") else {
        return Violation(format!("job {:?} has no steps", floor.job));
    };
    let Some(steps) = as_sequence(steps) else {
        return Incomplete(format!("job {:?} `steps` is not a sequence", floor.job));
    };
    let mut matches: Vec<&Mapping> = Vec::new();
    for step in steps {
        let Some(step_map) = as_mapping(step) else {
            return Incomplete(format!("job {:?} has a non-mapping step", floor.job));
        };
        if mapping_get(step_map, "id").and_then(as_str) == Some(floor.step.as_str()) {
            matches.push(step_map);
        }
    }
    let [step_map] = matches.as_slice() else {
        if matches.len() > 1 {
            return Incomplete(format!("duplicate steps with id {:?}", floor.step));
        }
        return Violation(format!("step {:?} absent", floor.step));
    };
    match mapping_get(step_map, "run") {
        None => Violation(format!("step {:?} has no run", floor.step)),
        Some(run) if as_str(run).is_none() => {
            Incomplete(format!("step {:?} has a non-string run", floor.step))
        }
        Some(_) => Matched,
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

/// Stage mapping: a readable-workflow violation is a measured
/// finding once collection completed; unreadable data is
/// incomplete beside measured blockers elsewhere.
pub(super) fn mapping_parts(
    outcome: &MappingOutcome,
    floor: &RustFloor,
    stage: &BindingInfo,
    collection_completed: bool,
) -> (Vec<Finding>, Option<String>) {
    match outcome {
        MappingOutcome::Matched => (Vec::new(), None),
        MappingOutcome::Violation(detail) => {
            if !collection_completed {
                return (Vec::new(), None);
            }
            let message = format!(
                "stage {:?} is not mapped in workflow {:?}: {detail}",
                floor.stage.id, floor.workflow
            );
            (
                vec![finding(
                    &stage.rule_id,
                    &stage.severity,
                    &floor.workflow,
                    1,
                    1,
                    message,
                )],
                None,
            )
        }
        MappingOutcome::Incomplete(detail) => (
            Vec::new(),
            Some(format!("stage mapping incomplete: {detail}")),
        ),
    }
}
