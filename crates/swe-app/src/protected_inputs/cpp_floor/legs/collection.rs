//! Stage collection and workflow-mapping legs of the C++
//! floor: CTest listing aggregation and the stage/job/step
//! mapping judgment.

use swe_adapter::cpp_scope::{CppCompletedScope, CppScopeResolution};
use swe_adapter::cpp_test_collection::CppTestCollection;
use swe_model::{Finding, Run, RunStatus};
use swe_policy::cpp_floor::{CppFloor, MappingVerdict, evaluate_mapping};

use super::{COLLECTION_TOOL, finding, leg};
use crate::BindingInfo;

/// Short stable label for a raw config signature: an FNV-1a
/// digest, so the collection request carries no
/// path-bearing signature text. Runs align positionally
/// with `pairs`, whose raw signatures credit coverage.
pub(super) fn config_label(signature: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in signature.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Aggregate per-unit/configuration collection runs into the
/// one stage run: completed only when every asked pair
/// completed, with targets credited per completed pair while
/// the requested scope keeps stating the full ask. A
/// completed zero is a measured `TST-006` finding; an
/// incomplete listing is never a zero.
pub(super) fn collection_parts(
    runs: &[CppTestCollection],
    pairs: &[(String, String)],
    scope: &CppScopeResolution,
    floor: &CppFloor,
    stage: &BindingInfo,
) -> (Vec<Finding>, Run, Option<String>, bool) {
    let mut findings = Vec::new();
    let mut completed_pairs: Vec<CppCompletedScope> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        if run.is_complete() {
            completed_pairs.push(CppCompletedScope {
                unit: pairs[index].0.clone(),
                config_signature: pairs[index].1.clone(),
            });
            if run.tests.is_empty() {
                findings.push(finding(
                    &stage.rule_id,
                    &stage.severity,
                    &floor.workflow,
                    1,
                    1,
                    format!(
                        "declared stage {:?} in unit '{}' collected zero tests",
                        floor.stage.id, run.unit
                    ),
                ));
            }
        } else {
            failures.push(format!(
                "unit '{}': {}",
                run.unit,
                run.reason.as_deref().unwrap_or("run did not complete")
            ));
        }
    }
    let all_completed = failures.is_empty() && !runs.is_empty();
    let mut mapped = leg(
        COLLECTION_TOOL,
        if all_completed {
            RunStatus::Completed
        } else {
            RunStatus::Failed
        },
        vec![stage.rule_id.clone()],
    );
    mapped.requested = scope.requested.clone();
    mapped.targets = scope.covered_tokens(&completed_pairs);
    mapped.version = runs.first().and_then(|run| run.version.clone());
    if runs.len() == 1 {
        mapped.native_exit = runs.first().and_then(|run| run.native_exit);
    }
    let reason = if all_completed {
        None
    } else {
        let why = format!("cpp test collection incomplete: {}", failures.join("; "));
        mapped.reason = Some(why.clone());
        Some(why)
    };
    (findings, mapped, reason, all_completed)
}

/// Stage mapping: a readable-workflow violation is a measured
/// finding once collection completed; unreadable data is
/// incomplete beside measured blockers elsewhere. The matched
/// step's `run` text is identity evidence only — nothing here
/// executes workflow shell.
pub(super) fn mapping_parts(
    floor: &CppFloor,
    workflow: Option<&str>,
    stage: &BindingInfo,
    collection_completed: bool,
) -> (Vec<Finding>, Option<String>) {
    let outcome = evaluate_mapping(floor, workflow);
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
