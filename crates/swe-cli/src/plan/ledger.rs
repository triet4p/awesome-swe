//! Pre-run obligation and action ledger derived from the obligation
//! ledger, impact closure, and boundary-aware action graph.
//! Pure: no verifier, tool probe, plugin, or model is invoked here.

mod map;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sha2::{Digest as _, Sha256};
use swe_app::observer::{BatchKey, DirtyBatch};
use swe_app::planning::impact::{
    self, ConsumerCoverageProof, ImpactRequest, NarrowingProof, ScopeGranularity, VerifierScope,
    WideningPermission,
};
use swe_app::planning::obligations::{
    self, CallerIdentity, ChangeSetSource, ChangedSetEvidence, ContextSource, GitContext,
    LedgerRequest, Provenanced, RepositoryId, RevisionId, SelectionProvenance, ViewId, WorktreeId,
};
use swe_app::planning::schedule::{
    self, BoundaryId, BoundaryIdentity, BoundaryInput, BoundaryKind, ExecutionGrant,
    ObligationTiming, ScheduleBoundary, SchedulePlan, ScheduleRequest, SnapshotIdentity,
};
use swe_app::preview::authority::AuthorityResolution;
use swe_context::scope_diff::ScopeDiff;
use swe_context::snapshot::GitSnapshot;
use swe_model::observer::SnapshotView;
use swe_model::observer::{
    ReadScope, ReadScopeCompleteness, ReadScopeKind, Snapshot, SnapshotState,
};
use swe_report::plan::{
    self, ActionKind, ActionLane, ActionRow, BoundaryName, CandidateView, GapRow, ObligationRow,
    PlanReport, PlanView,
};
use swe_report::preview::ExplanationView;

use map::{
    action_kind, class, cost_tier, expected_tool, filtered_consumer, filtered_locator, gap_reason,
    is_safe_path, is_safe_token, lane_for, lane_permitted, prerequisite, selection_targets, state,
    unresolved_reason,
};

/// Caller-granted execution permissions from a validated runner spec.
/// `None` in default plan: no execution grant exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlanGrant {
    pub(super) native: bool,
    pub(super) external: bool,
    pub(super) toolchain_revision: String,
}

pub(super) struct PlanInputs<'a> {
    pub(super) root: &'a Path,
    pub(super) boundary: BoundaryName,
    pub(super) authority: &'a AuthorityResolution,
    pub(super) explanation: &'a ExplanationView,
    pub(super) bound_pair: bool,
    pub(super) grant: Option<&'a PlanGrant>,
    pub(super) scopes: &'a [plan::CallerVerifierScope],
    pub(super) batch_paths: Option<&'a [String]>,
    pub(super) external_rules: &'a [String],
}

/// Owned planner facts needed to invoke the measurement surfaces after the
/// pure pre-run report is formed.
pub(super) struct PlannerCore {
    pub(super) ledger: obligations::ObligationLedger,
    pub(super) scope_diff: Option<ScopeDiff>,
    pub(super) schedule: SchedulePlan,
    pub(super) root: std::path::PathBuf,
    pub(super) snapshot_digest: Option<String>,
}

pub(super) fn derive_core(inputs: PlanInputs<'_>) -> (PlanReport, PlannerCore) {
    let root = inputs.root;
    let authority = inputs.authority;
    let explanation = inputs.explanation;
    let boundary = inputs.boundary;

    let git_snapshot = GitSnapshot::capture(root, root).ok();
    let fresh = git_snapshot
        .as_ref()
        .is_some_and(|captured| captured.check_current().is_ok());
    let observer_snapshot = observer_snapshot(git_snapshot.as_ref(), fresh, inputs.bound_pair);
    let scope_diff = collect_bound_diff(root, authority);
    let identities = git_identities(git_snapshot.as_ref(), authority, inputs.bound_pair);
    let git = git_context(&identities, scope_diff.as_ref());
    let provenance = SelectionProvenance {
        view: Some(identities.view.clone()),
        base: identities.base.clone(),
        head: identities.head.clone(),
    };
    let selection = selection_facts(authority, explanation, scope_diff.is_some());

    // Obligation ledger before any measurement.
    let ledger = obligations::derive(LedgerRequest {
        authority,
        selection: &selection,
        selection_provenance: &provenance,
        git: &git,
        caller: CallerIdentity::default(),
        caller_due: &[],
    });
    // Verifier-specific impact closure; only caller-owned scopes
    // outside H can authorize narrowing or concrete targets.
    let verifier_scopes = caller_verifier_scopes(&ledger.obligations, inputs.scopes);
    let impact = impact::derive(ImpactRequest {
        ledger: &ledger,
        scope_diff: scope_diff.as_ref(),
        repository: root,
        verifier_scopes: &verifier_scopes,
    });
    // Boundary-specific action graph with an exact snapshot identity.
    let boundary_kind = match boundary {
        BoundaryName::ReadOnly => BoundaryKind::ReadOnly,
        BoundaryName::Trigger => BoundaryKind::Trigger,
        BoundaryName::Deadline => BoundaryKind::Deadline,
        BoundaryName::Handoff => BoundaryKind::Handoff,
    };
    let toolchain_revision = inputs
        .grant
        .map(|grant| grant.toolchain_revision.as_str())
        .unwrap_or("unbound");
    let execution_grant = inputs.grant.map(|_| ExecutionGrant {
        owner: "caller".to_string(),
        policy_revision: "base_authority".to_string(),
        toolchain_revision: toolchain_revision.to_string(),
    });
    let batch_key: Option<BatchKey> = if boundary == BoundaryName::Handoff {
        inputs.batch_paths.map(|_| BatchKey {
            context_id: identities
                .repository
                .as_ref()
                .map(|value| value.value.0.clone())
                .unwrap_or_default(),
            worktree_id: identities
                .worktree
                .as_ref()
                .map(|value| value.value.0.clone())
                .unwrap_or_default(),
            view: SnapshotView::Head,
            generation: observer_snapshot.generation,
        })
    } else {
        None
    };
    let batch: Option<DirtyBatch> = batch_key.as_ref().map(|_| DirtyBatch {
        dirty_paths: inputs
            .batch_paths
            .unwrap_or_default()
            .iter()
            .cloned()
            .collect(),
        ..DirtyBatch::default()
    });
    let timings: Vec<ObligationTiming> = if execution_grant.is_some() {
        (0..ledger.obligations.len())
            .map(|obligation_index| ObligationTiming {
                obligation_index,
                due_at: BoundaryId {
                    sequence: 1,
                    label: boundary.as_str().to_string(),
                },
                owner: Some("caller".to_string()),
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut schedule = schedule::derive(ScheduleRequest {
        ledger: &ledger,
        impact: &impact,
        timings: &timings,
        wake_registrations: &[],
        boundary: ScheduleBoundary {
            id: BoundaryId {
                sequence: 1,
                label: boundary.as_str().to_string(),
            },
            kind: boundary_kind,
            new_trigger: boundary_kind == BoundaryKind::Trigger,
            identity: BoundaryIdentity {
                ledger: ledger.identity.clone(),
                batch_key: batch_key.clone(),
                batch: batch.clone(),
                snapshot: Some(SnapshotIdentity::from(&observer_snapshot)),
            },
            input: match (&batch_key, &batch) {
                (Some(key), Some(batch)) => BoundaryInput::Batch {
                    key,
                    batch,
                    snapshot: &observer_snapshot,
                },
                _ => BoundaryInput::Snapshot(&observer_snapshot),
            },
            policy_revision: "base_authority",
            toolchain_revision,
        },
        grant: execution_grant,
    });
    let snapshot_digest =
        super::snapshot_digest::bind_verified_snapshot(&mut schedule, git_snapshot.as_ref(), fresh);

    let obligation_gaps: BTreeSet<usize> = impact
        .gaps
        .iter()
        .map(|gap| gap.obligation_index)
        .chain(
            schedule
                .actions
                .iter()
                .filter(|action| {
                    !matches!(
                        action.execute_eligibility,
                        schedule::ExecuteEligibility::Eligible
                            | schedule::ExecuteEligibility::NotAnExecution
                    )
                })
                .map(|action| action.obligation_index),
        )
        .collect();

    let mut obligations = Vec::new();
    let mut obligation_ids = Vec::new();
    let mut gaps = Vec::new();
    for (index, obligation) in ledger.obligations.iter().enumerate() {
        let rule_id = obligation
            .rule_id
            .clone()
            .or_else(|| obligation.axis.as_ref().map(|axis| axis.rule_id.clone()))
            .unwrap_or_else(|| "unspecified".to_string());
        let version = obligation.version.unwrap_or(0);
        let obligation_id = format!("ob-{index:03}-{rule_id}:{version}");
        obligation_ids.push(obligation_id.clone());
        let has_gap = obligation_gaps.contains(&index)
            || ledger.unresolved.iter().any(|part| {
                part.source
                    .as_ref()
                    .is_some_and(|source| source.locator == obligation.source.locator)
            });
        obligations.push(ObligationRow {
            obligation_id: obligation_id.clone(),
            rule_id,
            version,
            source: filtered_locator(&obligation.source.locator),
            class: class(obligation.class),
            consumer: filtered_consumer(obligation),
            deadline: "before_execution".to_string(),
            state: state(obligation.applicability, has_gap),
            reasons: vec![
                map::snake_debug(&obligation.source.kind),
                map::snake_debug(&obligation.class),
                format!(
                    "applicability_{}",
                    map::snake_debug(&obligation.applicability)
                ),
            ],
        });
    }
    for part in &ledger.unresolved {
        gaps.push(GapRow {
            reason_code: unresolved_reason(&part.reason),
            scope: map::snake_debug(&part.domain),
            next_step: "resolve_ledger_unresolved".to_string(),
        });
    }
    for gap in &impact.gaps {
        gaps.push(GapRow {
            reason_code: gap_reason(&gap.reason),
            scope: format!("obligation-{}", gap.obligation_index),
            next_step: "resolve_impact_gap".to_string(),
        });
    }

    let mut actions = Vec::new();
    for scheduled in &schedule.actions {
        let scope_for_index = |index: usize| {
            verifier_scopes
                .iter()
                .find(|scope| scope.obligation_index == index)
        };
        let index = scheduled.obligation_index;
        let Some(obligation) = ledger.obligations.get(index) else {
            continue;
        };
        let scope_input = inputs.scopes.iter().find(|scope| {
            scope.obligation_index == Some(index)
                || obligation
                    .rule_id
                    .as_deref()
                    .is_some_and(|rule| scope.obligation_index.is_none() && scope.rule_id == rule)
        });
        let obligation_id = obligation_ids[index].clone();
        let mut kind = action_kind(&scheduled.kind);
        let verifier = authority
            .records
            .iter()
            .find(|record| {
                obligation
                    .rule_id
                    .as_deref()
                    .is_some_and(|rule| rule == record.rule_id)
            })
            .map(|record| record.verifier.as_str());
        let mut lane = lane_for(
            obligation,
            verifier,
            kind,
            &inputs
                .external_rules
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        let reason = map::action_reason(&scheduled.reason).to_string();
        let stage = cost_tier(scheduled.cost_tier).to_string();
        let impact_obligation = impact
            .obligations
            .iter()
            .find(|row| row.obligation_index == index);
        let caller_scope = scope_for_index(index);
        let verifier_mismatch = caller_scope.is_some_and(|scope| {
            verifier.is_some_and(|base_verifier| base_verifier != scope.verifier)
        });
        let mut targets: Vec<String> = impact_obligation
            .map(|row| selection_targets(&row.selection))
            .unwrap_or_default();
        if targets.is_empty() {
            targets = scope_input
                .map(|scope| {
                    scope
                        .targets
                        .iter()
                        .filter(|path| is_safe_path(path))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
        }
        if targets.is_empty() {
            targets = explanation
                .planned_axes
                .iter()
                .filter(|axis| {
                    obligation
                        .rule_id
                        .as_deref()
                        .is_some_and(|rule| rule == axis.rule_id)
                })
                .flat_map(|axis| axis.requested.iter().chain(axis.gaps.iter()))
                .filter(|path| is_safe_path(path))
                .cloned()
                .collect();
        }
        targets.sort();
        targets.dedup();

        let tool = expected_tool(obligation, verifier, lane);
        let version_mismatch = scope_input.is_some_and(|scope| {
            authority
                .expected_ruff_version
                .as_deref()
                .is_some_and(|pin| {
                    verifier.is_some_and(|v| v.starts_with("native:ruff"))
                        && scope.tool_version != pin
                })
        });
        let tool_version = scope_input
            .map(|scope| scope.tool_version.clone())
            .unwrap_or_else(|| {
                if lane == ActionLane::Native {
                    authority.expected_ruff_version.clone().unwrap_or_default()
                } else {
                    String::new()
                }
            });
        let selection = match authority.lock_status.as_deref() {
            Some(status) if is_safe_token(status) => format!("base_lock_{status}"),
            _ => "base_authority".to_string(),
        };

        // Authority separation: required work with an unadapted lane,
        // missing permission, missing evidence binding, or ineligible
        // schedule is always a gap, never a runnable/passable action.
        let grant_ok = inputs
            .grant
            .is_some_and(|grant| lane_permitted(lane, grant.native, grant.external));
        let scope_bound =
            (lane == ActionLane::External) || (kind != ActionKind::Run) || caller_scope.is_some();
        let evidence_complete = scope_bound
            && !verifier_mismatch
            && !version_mismatch
            && !tool.is_empty()
            && !tool_version.is_empty()
            && !selection.is_empty()
            && !stage.is_empty()
            && !targets.is_empty();
        let eligible = matches!(
            scheduled.execute_eligibility,
            schedule::ExecuteEligibility::Eligible | schedule::ExecuteEligibility::NotAnExecution
        );
        if obligation.class == obligations::ObligationClass::Required
            && (kind == ActionKind::ReportGap
                || (kind == ActionKind::Run && (!grant_ok || !eligible || !evidence_complete))
                || lane == ActionLane::Unadapted)
        {
            let gap_reason = if matches!(
                reason.as_str(),
                "handoff_requires_batch"
                    | "boundary_identity_mismatch"
                    | "missing_snapshot"
                    | "snapshot_unavailable"
                    | "snapshot_mismatch"
                    | "batch_content_mismatch"
                    | "ledger_identity_mismatch"
            ) || (kind == ActionKind::ReportGap && !eligible)
            {
                reason.as_str()
            } else if lane == ActionLane::Unadapted {
                "unadapted_required_lane"
            } else if verifier_mismatch {
                "verifier_mismatch"
            } else if version_mismatch {
                "version_mismatch"
            } else if !grant_ok {
                "permission_not_granted"
            } else if !eligible {
                reason.as_str()
            } else {
                "missing_evidence_binding"
            };
            kind = ActionKind::ReportGap;
            lane = ActionLane::Unadapted;
            gaps.push(GapRow {
                reason_code: gap_reason.to_string(),
                scope: obligation_id.clone(),
                next_step: "grant_and_bind_execution_adapter".to_string(),
            });
        }
        let prerequisites: Vec<String> = scheduled
            .prerequisites
            .iter()
            .map(prerequisite)
            .map(str::to_string)
            .collect();
        let scope: Vec<String> = std::iter::once(tool.clone())
            .chain(targets.iter().cloned())
            .filter(|item| !item.is_empty())
            .collect();
        actions.push(ActionRow {
            action_id: format!("{obligation_id}/{}", kind.as_str()),
            obligation_ids: vec![obligation_id],
            action: kind,
            lane,
            required: obligation.class == obligations::ObligationClass::Required,
            boundary,
            tool,
            tool_version,
            selection,
            stage,
            targets,
            scope,
            reason,
            prerequisites,
        });
    }
    gaps.sort_by(|a, b| (&a.reason_code, &a.scope).cmp(&(&b.reason_code, &b.scope)));
    gaps.dedup_by(|a, b| a.reason_code == b.reason_code && a.scope == b.scope);

    // Pre-run completeness means every required obligation has a bound
    // runnable action; it never claims that execution has discharged it.
    let required_complete = actions
        .iter()
        .all(|action| !action.required || action.action != ActionKind::ReportGap)
        && ledger.unresolved.is_empty()
        && schedule.plan_gaps.is_empty();

    let material = format!(
        "{}|{}|{}|{}|{}",
        plan::SCHEMA,
        boundary.as_str(),
        authority.base_oid.as_deref().unwrap_or("none"),
        authority.head_oid.as_deref().unwrap_or("none"),
        actions
            .iter()
            .map(|action| format!(
                "{}:{}:{}:{}:{}",
                action.action_id,
                action.action.as_str(),
                action.lane.as_str(),
                action.required,
                action.reason
            ))
            .collect::<Vec<_>>()
            .join(";")
    );
    let plan_id = hex(Sha256::digest(material.as_bytes()));

    let report = PlanReport {
        schema: plan::SCHEMA.to_string(),
        plan_id,
        boundary,
        candidate: CandidateView {
            view: if inputs.bound_pair {
                "base_head"
            } else {
                "local"
            }
            .to_string(),
            base_oid: authority.base_oid.clone(),
            head_oid: authority.head_oid.clone(),
        },
        plan: PlanView {
            obligations,
            actions,
            gaps,
            required_complete,
        },
        actual: None,
        extensions: BTreeMap::new(),
    };
    let core = PlannerCore {
        ledger,
        scope_diff,
        schedule,
        root: root.to_path_buf(),
        snapshot_digest,
    };
    (report, core)
}

struct Identities {
    repository: Option<Provenanced<RepositoryId>>,
    worktree: Option<Provenanced<WorktreeId>>,
    view: ViewId,
    base: Option<RevisionId>,
    head: Option<RevisionId>,
}

fn git_identities(
    snapshot: Option<&GitSnapshot>,
    authority: &AuthorityResolution,
    bound_pair: bool,
) -> Identities {
    let (repository, worktree) = match snapshot {
        Some(snapshot) => {
            let identity = snapshot.identity();
            (
                Some(Provenanced {
                    value: RepositoryId(fingerprint(&identity.common_dir)),
                    source: ContextSource::GitMetadata,
                }),
                Some(Provenanced {
                    value: WorktreeId(fingerprint(&identity.root)),
                    source: ContextSource::GitWorktree,
                }),
            )
        }
        None => (None, None),
    };
    let base = authority.base_oid.clone().map(RevisionId);
    let head = authority.head_oid.clone().map(RevisionId);
    let view = ViewId(if bound_pair {
        format!(
            "{}..{}",
            authority.base_oid.as_deref().unwrap_or("none"),
            authority.head_oid.as_deref().unwrap_or("none")
        )
    } else {
        "local".to_string()
    });
    Identities {
        repository,
        worktree,
        view,
        base,
        head,
    }
}

fn git_context(identities: &Identities, diff: Option<&ScopeDiff>) -> GitContext {
    let changed_set = match (diff, identities.base.clone(), identities.head.clone()) {
        (Some(diff), Some(base), Some(head))
            if diff.base_oid() == base.0 && diff.head_oid() == head.0 =>
        {
            let mut path_statuses = BTreeMap::new();
            let mut paths = Vec::new();
            for entry in diff.entries() {
                if let Some(old) = entry.old_path {
                    path_statuses.insert(old.to_string(), entry.status);
                    if !paths.contains(&old.to_string()) {
                        paths.push(old.to_string());
                    }
                }
                path_statuses.insert(entry.path.to_string(), entry.status);
                if !paths.contains(&entry.path.to_string()) {
                    paths.push(entry.path.to_string());
                }
            }
            ChangedSetEvidence::Complete {
                paths,
                path_statuses,
                source: ChangeSetSource::GitTreeDiff,
                base,
                head,
                view: Some(identities.view.clone()),
            }
        }
        _ => ChangedSetEvidence::Missing,
    };
    GitContext {
        repository: identities.repository.clone(),
        worktree: identities.worktree.clone(),
        view: Some(Provenanced {
            value: identities.view.clone(),
            source: ContextSource::PreviewAuthority,
        }),
        base: identities.base.as_ref().map(|value| Provenanced {
            value: value.clone(),
            source: ContextSource::PreviewAuthority,
        }),
        head: identities.head.as_ref().map(|value| Provenanced {
            value: value.clone(),
            source: ContextSource::PreviewAuthority,
        }),
        scope_ref: None,
        changed_set,
    }
}

fn observer_snapshot(captured: Option<&GitSnapshot>, fresh: bool, bound_pair: bool) -> Snapshot {
    let Some(captured) = captured.filter(|_| fresh) else {
        return Snapshot {
            generation: 1,
            state: SnapshotState::Missing,
            head_ref: None,
            head_oid: None,
            index_oid: None,
            digest: None,
            read_scope: None,
            unavailable_reason: Some(if bound_pair {
                "snapshot_unbound_or_stale".to_string()
            } else {
                "snapshot_unavailable".to_string()
            }),
        };
    };
    Snapshot {
        generation: 1,
        state: SnapshotState::Available,
        head_ref: Some(captured.head_ref().to_string()),
        head_oid: Some(captured.head_oid().to_string()),
        index_oid: Some(captured.index_oid().to_string()),
        digest: None,
        read_scope: Some(ReadScope {
            kind: ReadScopeKind::WholeView,
            paths: Vec::new(),
            completeness: ReadScopeCompleteness::Complete,
        }),
        unavailable_reason: None,
    }
}

fn collect_bound_diff(root: &Path, authority: &AuthorityResolution) -> Option<ScopeDiff> {
    let base = authority.base_oid.as_deref()?;
    let head = authority.head_oid.as_deref()?;
    let diff = swe_context::scope_diff::collect_trees(root, base, head).ok()?;
    (diff.base_oid() == base && diff.head_oid() == head).then_some(diff)
}

fn selection_facts(
    authority: &AuthorityResolution,
    explanation: &ExplanationView,
    diff_available: bool,
) -> swe_app::preview::selection::SelectionFacts {
    let grounding = if diff_available {
        match explanation.grounding {
            swe_report::preview::FactGrounding::RealEmpty => {
                swe_app::preview::selection::FactGrounding::RealEmpty
            }
            swe_report::preview::FactGrounding::MissingData => {
                swe_app::preview::selection::FactGrounding::MissingData
            }
        }
    } else {
        swe_app::preview::selection::FactGrounding::MissingData
    };
    let mut facts = swe_app::preview::selection::SelectionFacts {
        grounding,
        ..Default::default()
    };
    facts.changed_paths = explanation.changed_paths.clone();
    facts.python_targets = explanation.python_targets.clone();
    facts.protected_proposals = explanation.protected_proposals.clone();
    facts.profile_proposals = explanation.profile_proposals.clone();
    facts.applicability = swe_app::applicability::BindingsApplicability::new(
        !explanation.python_targets.is_empty(),
        false,
    );
    facts.catalog_effective = authority
        .lanes
        .get(&swe_app::preview::authority::LaneKind::Catalog)
        .is_some_and(|lane| lane.status == swe_app::preview::authority::LaneStatus::Effective);
    facts.pin_effective = authority
        .lanes
        .get(&swe_app::preview::authority::LaneKind::Pin)
        .is_some_and(|lane| lane.status == swe_app::preview::authority::LaneStatus::Effective);
    facts.expected_ruff_version = authority.expected_ruff_version.clone();
    facts.authority_gaps = explanation
        .undetermined
        .iter()
        .chain(explanation.conflicts.iter())
        .cloned()
        .collect();
    facts.mixed_packages = explanation.mixed_packages.clone();
    facts.mixed_inventory_unavailable = explanation
        .undetermined
        .iter()
        .any(|item| item.contains("mixed package inventory unavailable"));
    facts
}

fn caller_verifier_scopes(
    obligations: &[obligations::Obligation],
    scopes: &[plan::CallerVerifierScope],
) -> Vec<VerifierScope> {
    let mut out = Vec::new();
    for (index, obligation) in obligations.iter().enumerate() {
        let Some(scope) = scopes.iter().find(|scope| {
            scope.obligation_index == Some(index)
                || obligation
                    .rule_id
                    .as_deref()
                    .is_some_and(|rule| scope.obligation_index.is_none() && scope.rule_id == rule)
        }) else {
            continue;
        };
        let granularity = match scope.granularity.as_str() {
            "changed_lines" => ScopeGranularity::ChangedLines,
            "file_local" => ScopeGranularity::FileLocal,
            "dependency_closure" => ScopeGranularity::DependencyClosure,
            "type_root" => ScopeGranularity::TypeRoot,
            "whole_tree" => ScopeGranularity::WholeTree,
            "stage" => ScopeGranularity::Stage,
            "history" => ScopeGranularity::History,
            _ => ScopeGranularity::CandidateReview,
        };
        let narrowing_proof = if scope.narrowing_proof == "verifier_contract" {
            NarrowingProof::VerifierContract
        } else {
            NarrowingProof::Unproven
        };
        let consumer_coverage_proof =
            if scope.consumer_coverage_proof == "complete_for_declared_roots" {
                ConsumerCoverageProof::CompleteForDeclaredRoots
            } else {
                ConsumerCoverageProof::Unproven
            };
        let widening = match scope.widening.as_str() {
            "declared_root" => WideningPermission::DeclaredRoot,
            "whole_tree" => WideningPermission::WholeTree,
            _ => WideningPermission::None,
        };
        out.push(VerifierScope {
            obligation_index: index,
            verifier: scope.verifier.clone(),
            granularity,
            language: scope.language.clone(),
            roots: scope.roots.clone(),
            narrowing_proof,
            consumer_coverage_proof,
            widening,
        });
    }
    out
}

fn fingerprint(path: &Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    hex(&digest[..16])
}

pub(super) fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}
