//! Stage-to-CI mapping evaluation for the Java floor.

use swe_model::Finding;
use swe_policy::java_floor::{JavaFloor, MappingOutcome, MappingVerdict};

use super::finding;
use crate::BindingInfo;

/// The `-pl` selector for `module` relative to the declared
/// project directory; `None` when the module is not inside the
/// project (a scope the resolver cannot produce, kept safe).
pub(super) fn reactor_selector(project: &str, module: &str) -> Option<String> {
    if module == project {
        return Some(".".to_string());
    }
    if project.is_empty() {
        return Some(module.to_string());
    }
    let rest = module.strip_prefix(project)?.strip_prefix('/')?;
    (!rest.is_empty()).then(|| rest.to_string())
}

/// Stage mapping: a readable-workflow violation is a measured
/// finding once collection completed; unreadable data is
/// incomplete beside measured blockers elsewhere. The matched
/// step's `run` text is identity evidence only — nothing here
/// executes workflow shell.
pub(super) fn mapping_parts(
    outcome: &MappingOutcome,
    floor: &JavaFloor,
    stage: &BindingInfo,
    collection_completed: bool,
) -> (Vec<Finding>, Option<String>) {
    match outcome.verdict {
        MappingVerdict::Matched => (Vec::new(), None),
        MappingVerdict::Violation => {
            if !collection_completed {
                return (Vec::new(), None);
            }
            let detail = outcome.detail.clone().unwrap_or_default();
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
        MappingVerdict::Incomplete => {
            let detail = outcome.detail.clone().unwrap_or_default();
            (
                Vec::new(),
                Some(format!("stage mapping incomplete: {detail}")),
            )
        }
    }
}
