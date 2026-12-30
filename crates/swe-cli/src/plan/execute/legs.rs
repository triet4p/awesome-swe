//! Leg builders and exact bound diff/hunk extraction for the execution shadow.

use std::collections::BTreeMap;
use std::path::Path;

use swe_app::planning::external::{
    ContractGranularity, DeclaredRuleSpec, DelegateProfile, ExternalContract, ExternalKind,
    ExternalLeg, ExternalSource, FullDiff, FullDiffEntry, PermittedExternal,
};
use swe_app::planning::internal::{
    BoundCandidate, BoundPythonFile, DomainCoverageProof, LegInput, PredicateKind, PredicateLeg,
    PredicateProof, RuleBinding,
};
use swe_app::planning::native::{
    self as plan_native, ArgvBinding, ConfigBinding, CwdBinding, EnvBinding, NativeLeg, NativeSide,
    NativeTool,
};
use swe_report::plan::{self, ActionKind, ActionLane};

use super::super::ledger::PlannerCore;
use super::ExecuteInputs;

pub(super) struct InternalLegs {
    pub(super) legs: Vec<PredicateLeg>,
    pub(super) missing_targets: Vec<String>,
}

pub(super) fn internal_legs(
    core: &PlannerCore,
    candidate: &BoundCandidate,
    base: &str,
    head: &str,
) -> InternalLegs {
    let mut legs = Vec::new();
    let mut missing_targets = Vec::new();
    for (index, obligation) in core.ledger.obligations.iter().enumerate() {
        let Some(rule_id) = obligation.rule_id.as_deref() else {
            continue;
        };
        if rule_id != "SUP-001" {
            continue;
        }
        let bound = bound_head_python_files(&core.root, base, head, core.scope_diff.as_ref());
        missing_targets.extend(bound.missing_targets.iter().cloned());
        legs.push(PredicateLeg {
            obligation_index: index,
            predicate: PredicateKind::Suppression,
            binding: RuleBinding {
                rule_id: rule_id.to_string(),
                version: obligation.version.unwrap_or(1),
                severity: "error".to_string(),
            },
            proof: PredicateProof::BuiltInSuppression,
            input: LegInput::Suppression {
                candidate: candidate.clone(),
                files: bound.files,
                missing_targets: bound.missing_targets,
                domain_targets: Vec::new(),
                domain_coverage: DomainCoverageProof::Unproven,
            },
        });
    }
    InternalLegs {
        legs,
        missing_targets,
    }
}

struct BoundHeadFiles {
    files: Vec<BoundPythonFile>,
    missing_targets: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeadBlobState {
    Present,
    Absent,
    Failed,
}

fn head_blob_state(root: &Path, head: &str, path: &str) -> HeadBlobState {
    let output = match std::process::Command::new("git")
        .args(["-C"])
        .arg(root)
        .args(["cat-file", "-e"])
        .arg(format!("{head}:{path}"))
        .output()
    {
        Ok(output) if output.status.success() => return HeadBlobState::Present,
        Ok(output) => output,
        Err(_) => return HeadBlobState::Failed,
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    let definitive_absence = stderr.contains("Not a valid object name")
        || stderr.contains("does not exist")
        || stderr.contains("not found");
    let operational = stderr.contains("lock")
        || stderr.contains("unable")
        || stderr.contains("cannot")
        || stderr.contains("corrupt")
        || stderr.contains("bad object")
        || stderr.contains("Could not")
        || stderr.contains("not a git repository");
    if definitive_absence && !operational {
        HeadBlobState::Absent
    } else {
        HeadBlobState::Failed
    }
}

fn bound_head_python_files(
    root: &Path,
    base: &str,
    head: &str,
    diff: Option<&swe_context::scope_diff::ScopeDiff>,
) -> BoundHeadFiles {
    let mut files = Vec::new();
    let mut missing_targets = Vec::new();
    let entries: Vec<(String, swe_context::scope_diff::ScopeStatus)> = diff
        .map(|diff| {
            diff.entries()
                .filter(|entry| entry.path.ends_with(".py"))
                .map(|entry| (entry.path.to_string(), entry.status))
                .collect()
        })
        .unwrap_or_default();
    for (path, status) in entries {
        if path.contains("..") || path.starts_with('/') || path.contains('\\') {
            missing_targets.push(path);
            continue;
        }
        match head_blob_state(root, head, &path) {
            HeadBlobState::Present => {}
            HeadBlobState::Absent if status == swe_context::scope_diff::ScopeStatus::Deleted => {
                continue;
            }
            HeadBlobState::Absent | HeadBlobState::Failed => {
                missing_targets.push(path);
                continue;
            }
        }
        let output = std::process::Command::new("git")
            .args(["-C"])
            .arg(root)
            .args(["show"])
            .arg(format!("{head}:{path}"))
            .output();
        let Ok(output) = output else {
            missing_targets.push(path);
            continue;
        };
        if !output.status.success() {
            missing_targets.push(path);
            continue;
        }
        let Ok(content) = String::from_utf8(output.stdout) else {
            missing_targets.push(path);
            continue;
        };
        match changed_line_ranges(root, base, head, &path) {
            Ok(ranges) if ranges.is_empty() => continue,
            Ok(ranges) => files.push(BoundPythonFile {
                path,
                content,
                head_ranges: ranges,
            }),
            Err(()) => missing_targets.push(path),
        }
    }
    BoundHeadFiles {
        files,
        missing_targets,
    }
}

fn changed_line_ranges(
    root: &Path,
    base: &str,
    head: &str,
    path: &str,
) -> Result<Vec<swe_check::suppression::ChangedLineRange>, ()> {
    let output = std::process::Command::new("git")
        .args(["-C"])
        .arg(root)
        .args(["diff", "--unified=0"])
        .arg(base)
        .arg(head)
        .arg("--")
        .arg(path)
        .output()
        .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    let text = String::from_utf8(output.stdout).map_err(|_| ())?;
    let mut ranges = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("@@ -") else {
            continue;
        };
        let Some((_, head_part)) = rest.split_once(" +") else {
            return Err(());
        };
        let head_spec = head_part.split_whitespace().next().unwrap_or_default();
        let (start, count) = match head_spec.split_once(',') {
            Some((start, count)) => (start, count),
            None => (head_spec, "1"),
        };
        let (Ok(start), Ok(count)) = (start.parse::<u32>(), count.parse::<u32>()) else {
            return Err(());
        };
        if count > 0 {
            ranges.push(swe_check::suppression::ChangedLineRange { start, count });
        }
    }
    Ok(ranges)
}

pub(super) fn native_legs(
    inputs: &ExecuteInputs<'_>,
    indices: &BTreeMap<String, usize>,
    tool_root: &Path,
) -> Vec<NativeLeg> {
    let mut legs = Vec::new();
    for action in &inputs.report.plan.actions {
        if !action.required || action.action != ActionKind::Run || action.lane != ActionLane::Native
        {
            continue;
        }
        if !action.tool.starts_with("native-ruff") {
            continue;
        }
        let Some(index) = action.obligation_ids.first().and_then(|id| indices.get(id)) else {
            continue;
        };
        let version = if action.tool_version.is_empty() {
            "0.11.13".to_string()
        } else {
            action.tool_version.clone()
        };
        legs.push(NativeLeg {
            obligation_index: *index,
            tool: NativeTool::RuffLintFormat,
            side: NativeSide::Head,
            policy: plan_native::ToolPolicy {
                source: plan_native::PolicySource::Caller,
                tool: NativeTool::RuffLintFormat,
                selection: plan_native::ToolSelection::OrderedPath(vec![tool_root.to_path_buf()]),
                version: plan_native::VersionContract::Exact(version),
                config: ConfigBinding::AdapterIsolated,
                env: EnvBinding::AdapterScrubbed,
                cwd: CwdBinding::SnapshotRoot,
                argv: ArgvBinding::AdapterFixed,
                output_bound: plan_native::OutputBound {
                    timeout_millis: 60_000,
                    max_output_bytes: 256 * 1024,
                },
            },
            requested: action.targets.clone(),
            type_root: None,
        });
    }
    legs
}

pub(super) fn full_diff(core: &PlannerCore) -> FullDiff {
    let entries = core
        .scope_diff
        .as_ref()
        .map(|diff| {
            diff.entries()
                .map(|entry| FullDiffEntry {
                    old_path: entry.old_path.map(str::to_string),
                    path: entry.path.to_string(),
                    status: entry.status,
                })
                .collect()
        })
        .unwrap_or_default();
    FullDiff {
        base: core
            .ledger
            .identity
            .base
            .as_ref()
            .map(|value| value.value.0.clone())
            .unwrap_or_default(),
        head: core
            .ledger
            .identity
            .head
            .as_ref()
            .map(|value| value.value.0.clone())
            .unwrap_or_default(),
        entries,
        complete: core.scope_diff.is_some(),
        extraction_error: None,
    }
}

pub(super) fn caller_external_contracts(spec: &plan::RunnerSpec) -> Vec<ExternalContract> {
    let Some(external) = spec.external.as_ref() else {
        return Vec::new();
    };
    external
        .contracts
        .iter()
        .map(|contract| {
            let kind = match contract.kind.as_str() {
                "plugin" => ExternalKind::Plugin,
                _ => ExternalKind::DeclaredGate,
            };
            let granularity = match kind {
                ExternalKind::Plugin => ContractGranularity::FileLocal,
                ExternalKind::DeclaredGate => ContractGranularity::WholeTree,
            };
            let declared = contract
                .declared_rules
                .iter()
                .map(|rule| DeclaredRuleSpec {
                    namespaced: rule.clone(),
                    severity: "error".to_string(),
                    required: true,
                    include: contract.applies.clone(),
                    exclude: Vec::new(),
                })
                .collect();
            ExternalContract {
                source: ExternalSource::CallerTrusted,
                revision: contract.revision.clone(),
                name: contract.name.clone(),
                kind,
                granularity,
                empty_skip: None,
                empty_run_required: false,
                applies: contract.applies.clone(),
                argv: contract.argv.clone(),
                declared,
                delegate: DelegateProfile::HostBoundTrusted,
                timeout_millis: contract.timeout_millis,
                output_cap_bytes: contract.output_cap_bytes,
                contract_digest: contract.digest.clone(),
            }
        })
        .collect()
}

pub(super) fn caller_permitted_external(spec: &plan::RunnerSpec) -> Vec<PermittedExternal> {
    let Some(external) = spec.external.as_ref() else {
        return Vec::new();
    };
    external
        .permitted
        .iter()
        .map(|entry| PermittedExternal {
            name: entry.name.clone(),
            kind: match entry.kind.as_str() {
                "plugin" => ExternalKind::Plugin,
                _ => ExternalKind::DeclaredGate,
            },
            executable: Path::new(&entry.executable).to_path_buf(),
            contract_digest: entry.digest.clone(),
            base_oid: entry.base_oid.clone(),
            delegate: DelegateProfile::HostBoundTrusted,
        })
        .collect()
}

pub(super) fn external_legs(
    inputs: &ExecuteInputs<'_>,
    indices: &BTreeMap<String, usize>,
    contracts: &[ExternalContract],
) -> Vec<ExternalLeg> {
    let mut legs = Vec::new();
    for action in &inputs.report.plan.actions {
        if !action.required
            || action.action != ActionKind::Run
            || action.lane != ActionLane::External
        {
            continue;
        }
        let Some(index) = action.obligation_ids.first().and_then(|id| indices.get(id)) else {
            continue;
        };
        if let Some(contract) = contracts.iter().find(|contract| {
            contract.declared.iter().any(|rule| {
                inputs
                    .core
                    .ledger
                    .obligations
                    .get(*index)
                    .is_some_and(|obligation| {
                        obligation.rule_id.as_deref() == Some(rule.namespaced.as_str())
                    })
            })
        }) {
            legs.push(ExternalLeg {
                obligation_index: *index,
                contract: contract.clone(),
            });
        }
    }
    legs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .expect("git starts");
        assert!(output.status.success(), "git {args:?} failed");
    }

    #[test]
    fn deletion_only_hunk_is_distinct_from_extraction_failure() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.tmp/plan-hunks")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("hunk fixture root");
        git(&root, &["init", "--quiet"]);
        git(&root, &["config", "user.name", "Hunk Test"]);
        git(&root, &["config", "user.email", "hunk@example.invalid"]);
        git(&root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("src.py"), "a = 1\nb = 2\n").expect("base file");
        git(&root, &["add", "--all"]);
        git(&root, &["commit", "--quiet", "-m", "base"]);
        let base = String::from_utf8(
            std::process::Command::new("git")
                .current_dir(&root)
                .args(["rev-parse", "HEAD"])
                .output()
                .expect("rev-parse")
                .stdout,
        )
        .expect("OID UTF-8")
        .trim()
        .to_string();
        std::fs::remove_file(root.join("src.py")).expect("delete file");
        git(&root, &["add", "--all"]);
        git(&root, &["commit", "--quiet", "-m", "delete"]);
        let head = String::from_utf8(
            std::process::Command::new("git")
                .current_dir(&root)
                .args(["rev-parse", "HEAD"])
                .output()
                .expect("rev-parse")
                .stdout,
        )
        .expect("OID UTF-8")
        .trim()
        .to_string();
        assert_eq!(
            changed_line_ranges(&root, &base, &head, "src.py"),
            Ok(Vec::new()),
            "pure deletion yields no added ranges, not an extraction error"
        );
        assert_eq!(
            changed_line_ranges(&root, "bad-base-oid", &head, "src.py"),
            Err(()),
            "failed Git extraction must be reported as an error"
        );
        let delete_diff =
            swe_context::scope_diff::collect(&root, &base, &head).expect("deletion scope diff");
        assert_eq!(
            head_blob_state(&root, &head, "src.py"),
            HeadBlobState::Absent,
            "Git definitively reports a deleted blob as absent"
        );
        let deleted = bound_head_python_files(&root, &base, &head, Some(&delete_diff));
        assert!(
            deleted.files.is_empty() && deleted.missing_targets.is_empty(),
            "a deletion-only change is not an extraction failure"
        );
        assert_eq!(
            head_blob_state(&root.join("no-such-dir"), &head, "src.py"),
            HeadBlobState::Failed,
            "a Git spawn error is an operational failure, not a deletion"
        );
        std::fs::write(root.join("src.py"), [0xff, 0xfe, b'\n']).expect("non-UTF-8 head");
        git(&root, &["add", "--all"]);
        git(&root, &["commit", "--quiet", "-m", "non-utf8 head"]);
        let bad_head = String::from_utf8(
            std::process::Command::new("git")
                .current_dir(&root)
                .args(["rev-parse", "HEAD"])
                .output()
                .expect("rev-parse")
                .stdout,
        )
        .expect("OID UTF-8")
        .trim()
        .to_string();
        let diff = swe_context::scope_diff::collect(&root, &base, &bad_head)
            .expect("scope diff over paths");
        let failed_utf8 = bound_head_python_files(&root, &base, &bad_head, Some(&diff));
        assert!(failed_utf8.files.is_empty());
        assert_eq!(failed_utf8.missing_targets, vec!["src.py".to_string()]);
        let failed_diff = bound_head_python_files(&root, "bad-base-oid", &bad_head, Some(&diff));
        assert_eq!(failed_diff.missing_targets, vec!["src.py".to_string()]);
        let broken_root = root.with_file_name(format!("{}-broken", std::process::id()));
        let _ = std::fs::remove_dir_all(&broken_root);
        std::fs::create_dir_all(&broken_root).expect("broken repo root");
        assert_eq!(
            head_blob_state(&broken_root, &bad_head, "src.py"),
            HeadBlobState::Failed,
            "nonzero Git object-store failure is not a deletion"
        );
        let operational = bound_head_python_files(&broken_root, &base, &bad_head, Some(&diff));
        assert_eq!(operational.missing_targets, vec!["src.py".to_string()]);
        let _ = std::fs::remove_dir_all(&broken_root);
        let _ = std::fs::remove_dir_all(&root);
    }
}
