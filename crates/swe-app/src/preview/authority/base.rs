//! Full-OID base authority with head and worktree as proposals only.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use swe_adapter::ruff;
use swe_context::{git, inventory, scope_diff};
use swe_policy::protected_inputs;
use swe_registry::{
    VERIFIER_BUDGET, VERIFIER_EDGE_POLICY, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION,
};

use crate::base_bindings::{self, ExpectedBinding};
use crate::catalog_lock::{self, LOCK_PATH};

use super::is_full_oid;

/// Expected catalog bindings exposed with full record provenance;
/// reading and validation stay in [`base_bindings::load_record`].
pub(crate) const EXPECTED_BINDINGS: &[ExpectedBinding] = &[
    ExpectedBinding {
        path: "rules/SUP-001.toml",
        id: "SUP-001",
        verifier: VERIFIER_SUPPRESSION,
    },
    ExpectedBinding {
        path: "rules/CFG-002.toml",
        id: "CFG-002",
        verifier: VERIFIER_PIN,
    },
    ExpectedBinding {
        path: "rules/DEP-004.toml",
        id: "DEP-004",
        verifier: VERIFIER_BUDGET,
    },
    ExpectedBinding {
        path: "rules/SCP-001.toml",
        id: "SCP-001",
        verifier: VERIFIER_SCOPE,
    },
    ExpectedBinding {
        path: "rules/DEP-002.toml",
        id: "DEP-002",
        verifier: VERIFIER_EDGE_POLICY,
    },
];

use super::catalog::{
    CatalogInput, parse_catalog, provenance, rank_catalog, record_catalog_conflicts,
};
use super::{
    AuthorityResolution, FLOOR_LOCK_PATH, HeadDiff, LEGACY_RUFF_LOCK, LaneKind, LaneStatus,
    POLICY_PATH, PREVIEW_CONFIG_PATH, RejectedProposal, SourceInput, lane_for_path,
};

/// Locator of the base commit's `rules/*.toml` inventory authority.
const BASE_CATALOG_LOCATOR: &str = "rules/*.toml";

pub(super) fn resolve(
    res: &mut AuthorityResolution,
    root: &Path,
    base: &str,
    head: Option<&str>,
    sources: &[SourceInput<'_>],
    ruff_applicable: bool,
) {
    if !is_full_oid(base) {
        let reason = format!("base authority requires a full commit OID; got {base:?}");
        for kind in [LaneKind::Catalog, LaneKind::Pin, LaneKind::Policy] {
            let lane = res.lane_mut(kind);
            lane.status = LaneStatus::Gap;
            lane.reasons.push(reason.clone());
        }
        res.reject(
            LaneKind::Catalog,
            base,
            None,
            "ref or short OID is not a base authority",
        );
        return;
    }
    let base_oid = match git::resolve_commit(root, base) {
        Ok(oid) => oid,
        Err(err) => {
            let reason = format!("cannot resolve base authority {base}: {err}");
            for kind in [LaneKind::Catalog, LaneKind::Pin, LaneKind::Policy] {
                let lane = res.lane_mut(kind);
                lane.status = LaneStatus::Gap;
                lane.reasons.push(reason.clone());
            }
            return;
        }
    };
    res.base_oid = Some(base_oid.clone());

    let verification = catalog_lock::verify_at_base(root, &base_oid, ruff_applicable);
    res.lock_status = Some(
        verification
            .as_ref()
            .map_or_else(|| "absent".to_string(), |v| v.status.clone()),
    );

    let base_inventory = match inventory::committed_inventory_at_oid(root, &base_oid) {
        Ok(files) => files,
        Err(err) => {
            let reason =
                format!("cannot read committed catalog inventory at base {base_oid}: {err}");
            for kind in [LaneKind::Catalog, LaneKind::Pin, LaneKind::Policy] {
                let lane = res.lane_mut(kind);
                lane.status = LaneStatus::Gap;
                lane.reasons.push(reason.clone());
            }
            return;
        }
    };
    // The committed inventory is one catalog authority; each caller
    // source is a separate equal-authority candidate.
    let mut inventory_inputs: Vec<CatalogInput> = Vec::new();
    let mut invalid_utf8_paths: Vec<String> = Vec::new();
    for file in &base_inventory {
        match String::from_utf8(file.content.clone()) {
            Ok(text) => inventory_inputs.push(CatalogInput {
                locator: file.path.clone(),
                text,
            }),
            Err(_) => {
                invalid_utf8_paths.push(file.path.clone());
                res.reject(
                    LaneKind::Catalog,
                    file.path.clone(),
                    Some(base_oid.clone()),
                    "non-UTF-8 committed catalog blob cannot be an authority",
                );
            }
        }
    }
    let mut groups: Vec<Vec<CatalogInput>> = vec![inventory_inputs];
    for source in sources {
        groups.push(vec![CatalogInput {
            locator: source.locator.clone(),
            text: source.text.to_string(),
        }]);
    }
    let competing = groups.len() > 1;
    let mut inputs: Vec<CatalogInput> = groups.into_iter().flatten().collect();
    inputs.sort_by(|a, b| a.locator.as_bytes().cmp(b.locator.as_bytes()));

    if competing {
        // The B-side authority locator comes from the inventory source
        // itself, not from successfully decoded rules, so an empty or
        // entirely non-UTF-8 B inventory still names both authorities.
        let mut locators: Vec<String> = vec![BASE_CATALOG_LOCATOR.to_string()];
        locators.extend(inputs.iter().map(|i| i.locator.clone()));
        res.conflict(
            LaneKind::Catalog,
            locators,
            "two same-authority catalog sources compete; no union",
        );
    }
    let parsed = parse_catalog(&inputs);
    let precedence = rank_catalog(&parsed.records);
    record_catalog_conflicts(res, &parsed, Some(&precedence));

    let lock_uncertified = verification
        .as_ref()
        .is_some_and(|v| v.status == "mismatch" || v.status == "invalid");
    let has_conflicts = !res.conflicts.is_empty();
    let lane = res.lane_mut(LaneKind::Catalog);
    lane.locator = Some(BASE_CATALOG_LOCATOR.to_string());
    lane.revision = Some(base_oid.clone());
    lane.digest = verification
        .as_ref()
        .and_then(|v| v.catalog_actual.clone())
        .or_else(|| {
            Some(catalog_lock::digest(
                &base_inventory
                    .iter()
                    .map(|f| (f.path.clone(), f.content.clone()))
                    .collect::<Vec<_>>(),
            ))
        });
    if has_conflicts {
        lane.status = LaneStatus::Conflict;
        lane.reasons
            .push("catalog authority conflict, no winner".to_string());
    } else if !invalid_utf8_paths.is_empty() || !parsed.error_codes.is_empty() {
        lane.status = LaneStatus::Gap;
        if !invalid_utf8_paths.is_empty() {
            lane.reasons.push(format!(
                "non-UTF-8 committed catalog blob(s) at base: {}",
                invalid_utf8_paths.join(", ")
            ));
        }
        lane.reasons.extend(parsed.error_codes.clone());
    } else if lock_uncertified {
        lane.status = LaneStatus::Gap;
        lane.reasons.extend(
            verification
                .as_ref()
                .map(|v| v.reasons.clone())
                .unwrap_or_default(),
        );
        lane.reasons
            .push("committed catalog digest not certified by base lock".to_string());
    } else {
        lane.status = LaneStatus::Effective;
        lane.effective = Some(format!("{} base catalog record(s)", parsed.records.len()));
        res.catalog_locators = parsed.source_locators.clone();
        res.records = parsed
            .records
            .iter()
            .map(|(locator, record)| provenance(locator, record))
            .collect();
        res.precedence = Some(precedence);
    }

    let catalog_effective = res.lanes[&LaneKind::Catalog].status == LaneStatus::Effective;
    resolve_base_pin(res, root, &base_oid, verification.as_ref(), ruff_applicable);
    resolve_base_policy(res, root, &base_oid, catalog_effective);
    resolve_head_diff(res, root, &base_oid, head);
    resolve_worktree_proposals(res, root, &base_oid, &base_inventory);
}

fn legacy_ruff_version(root: &Path, base_oid: &str) -> Option<String> {
    let text =
        base_bindings::read_regular_text_optional(root, base_oid, LEGACY_RUFF_LOCK).ok()??;
    ruff::version_from_lock(&text)
}

fn resolve_base_pin(
    res: &mut AuthorityResolution,
    root: &Path,
    base_oid: &str,
    verification: Option<&catalog_lock::LockVerification>,
    ruff_applicable: bool,
) {
    let legacy = legacy_ruff_version(root, base_oid);
    let mut lane = res
        .lanes
        .remove(&LaneKind::Pin)
        .expect("pin lane initialized");
    lane.revision = Some(base_oid.to_string());
    match verification {
        Some(verification) => {
            lane.locator = Some(LOCK_PATH.to_string());
            lane.digest = verification.catalog_expected.clone();
            lane.reasons.extend(verification.reasons.clone());
            if verification.status != "matched" {
                lane.status = LaneStatus::Gap;
                lane.reasons
                    .push(format!("{LOCK_PATH} at base is {}", verification.status));
                if legacy.is_some() {
                    res.reject(
                        LaneKind::Pin,
                        LEGACY_RUFF_LOCK,
                        Some(base_oid.to_string()),
                        "legacy pin cannot replace a broken or mismatched lock",
                    );
                }
            } else if !ruff_applicable {
                lane.status = LaneStatus::Effective;
                lane.effective = Some("ruff pin not applicable for this preview".to_string());
            } else {
                match base_bindings::load_expected_ruff_version(root, base_oid) {
                    Ok(version) => {
                        lane.status = LaneStatus::Effective;
                        lane.effective = Some(format!("ruff >= {version}"));
                        res.expected_ruff_version = Some(version.clone());
                        if let Some(legacy_version) = &legacy {
                            if legacy_version != &version {
                                res.reject(
                                    LaneKind::Pin,
                                    LEGACY_RUFF_LOCK,
                                    Some(base_oid.to_string()),
                                    format!(
                                        "{LOCK_PATH} wins over contrary legacy pin {legacy_version}"
                                    ),
                                );
                            }
                        }
                    }
                    Err(err) => {
                        lane.status = LaneStatus::Gap;
                        lane.reasons.push(err.to_string());
                        if legacy.is_some() {
                            res.reject(
                                LaneKind::Pin,
                                LEGACY_RUFF_LOCK,
                                Some(base_oid.to_string()),
                                "missing lock version has no legacy fallback",
                            );
                        }
                    }
                }
                if ruff_applicable && verification.ruff_expected.is_none() {
                    lane.status = LaneStatus::Gap;
                    lane.reasons.push(format!(
                        "missing [tools.ruff] version in {LOCK_PATH} at base {base_oid}"
                    ));
                }
            }
        }
        None => match base_bindings::load_expected_ruff_version(root, base_oid) {
            Ok(version) => {
                lane.status = LaneStatus::Effective;
                lane.locator = Some(LEGACY_RUFF_LOCK.to_string());
                lane.effective = Some(format!("ruff >= {version} (legacy path; no lock at base)"));
                res.expected_ruff_version = Some(version);
                lane.reasons
                    .push("no aw-swe.lock at base; legacy pin path applies".to_string());
            }
            Err(err) => {
                lane.status = LaneStatus::Gap;
                lane.locator = Some(LEGACY_RUFF_LOCK.to_string());
                lane.reasons.push(err.to_string());
            }
        },
    }
    res.lanes.insert(LaneKind::Pin, lane);
}

fn resolve_base_policy(
    res: &mut AuthorityResolution,
    root: &Path,
    base_oid: &str,
    catalog_effective: bool,
) {
    // Expose full source/provenance for expected bindings only when the
    // catalog lane has one valid authority; on conflict or gap no record
    // may be presented as an effective binding. Missing records at a
    // valid base are never patched from head or the embedded catalog.
    if catalog_effective {
        for expected_binding in EXPECTED_BINDINGS {
            match base_bindings::load_record(root, base_oid, expected_binding) {
                Ok(record) => res
                    .expected_bindings
                    .push(provenance(expected_binding.path, &record)),
                Err(err) => res.reject(
                    LaneKind::Catalog,
                    expected_binding.path,
                    Some(base_oid.to_string()),
                    format!("expected record unavailable at base: {}", err.message),
                ),
            }
        }
    }
    let mut lane = res
        .lanes
        .remove(&LaneKind::Policy)
        .expect("policy lane initialized");
    lane.locator = Some(POLICY_PATH.to_string());
    lane.revision = Some(base_oid.to_string());
    match base_bindings::load_floor_declaration(root, base_oid) {
        Ok(Some(floor)) => {
            let summary = format!(
                "python_floor stage {} ({} -> {})",
                floor.stage.id, floor.import_root, floor.type_root
            );
            match base_bindings::load_floor_pins(root, base_oid) {
                Ok(pins) => {
                    lane.status = LaneStatus::Effective;
                    lane.effective = Some(summary.clone());
                    res.floor = Some(floor);
                    res.floor_pins = Some(pins.clone());
                    res.floor_summary = Some(summary);
                    res.floor_pin_summary =
                        Some(format!("pyright {}, pytest {}", pins.pyright, pins.pytest));
                    lane.locator = Some(format!("{POLICY_PATH}, {FLOOR_LOCK_PATH}"));
                }
                Err(err) => {
                    lane.status = LaneStatus::Gap;
                    lane.effective = Some(summary);
                    lane.reasons.push(err.to_string());
                }
            }
        }
        Ok(None) => {
            lane.status = LaneStatus::Effective;
            lane.effective = Some("no python_floor declaration at base".to_string());
        }
        Err(err) => {
            lane.status = LaneStatus::Gap;
            lane.reasons.push(err.to_string());
        }
    }
    res.lanes.insert(LaneKind::Policy, lane);
}

fn resolve_head_diff(
    res: &mut AuthorityResolution,
    root: &Path,
    base_oid: &str,
    head: Option<&str>,
) {
    let Some(head) = head else { return };
    if !is_full_oid(head) {
        res.reject(
            LaneKind::Catalog,
            head,
            None,
            "head proposal requires a full commit OID; worktree never replaces base",
        );
        return;
    }
    let head_oid = match git::resolve_commit(root, head) {
        Ok(oid) => oid,
        Err(err) => {
            res.reject(
                LaneKind::Catalog,
                head,
                None,
                format!("cannot resolve head proposal {head}: {err}"),
            );
            return;
        }
    };
    res.head_oid = Some(head_oid.clone());
    let diff = match scope_diff::collect_trees(root, base_oid, &head_oid) {
        Ok(diff) => diff,
        Err(err) => {
            res.lane_mut(LaneKind::Catalog)
                .reasons
                .push(format!("cannot diff base..head: {err}"));
            return;
        }
    };
    let changed: BTreeSet<String> = diff.paths().map(ToOwned::to_owned).collect();
    let changed_paths: Vec<String> = changed.iter().cloned().collect();
    let protected: Vec<String> =
        protected_inputs::protected_paths(changed_paths.iter().map(String::as_str))
            .into_iter()
            .map(ToOwned::to_owned)
            .collect();
    let profile: Vec<String> = changed_paths
        .iter()
        .filter(|path| path.as_str() == PREVIEW_CONFIG_PATH)
        .cloned()
        .collect();
    let non_drop_reason = format!(
        "base {base_oid} remains the sole catalog/policy/pin authority; head proposals never reduce current obligations (protected input changes are CFG-001 drift)"
    );
    let mut rejected = Vec::new();
    for path in protected.iter().chain(profile.iter()) {
        let lane = lane_for_path(path);
        let reason = if protected.contains(path) {
            "head protected-input proposal (CFG-001 drift); base obligations do not drop"
                .to_string()
        } else {
            "head profile intent proposal cannot lower base obligations".to_string()
        };
        res.reject(lane, path.clone(), Some(head_oid.clone()), reason.clone());
        rejected.push(RejectedProposal {
            lane,
            locator: path.clone(),
            revision: Some(head_oid.clone()),
            reason,
        });
    }
    res.head_diff = Some(HeadDiff {
        base_oid: base_oid.to_string(),
        head_oid,
        changed_paths,
        protected_proposals: protected,
        profile_proposals: profile,
        non_drop_reason,
        rejected_proposals: rejected,
    });
}

fn resolve_worktree_proposals(
    res: &mut AuthorityResolution,
    root: &Path,
    base_oid: &str,
    base_inventory: &[inventory::CommittedFile],
) {
    let mut candidates: BTreeSet<String> = base_inventory
        .iter()
        .map(|file| file.path.clone())
        .collect();
    candidates.insert(LOCK_PATH.to_string());
    candidates.insert(LEGACY_RUFF_LOCK.to_string());
    candidates.insert(POLICY_PATH.to_string());
    candidates.insert(FLOOR_LOCK_PATH.to_string());
    candidates.insert(PREVIEW_CONFIG_PATH.to_string());
    if let Ok(files) = catalog_lock::read_inventory(&root.join("rules")) {
        for (path, _) in files {
            candidates.insert(path);
        }
    }
    for path in candidates {
        let worktree = root.join(&path);
        let Ok(meta) = fs::symlink_metadata(&worktree) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(bytes) = fs::read(&worktree) else {
            continue;
        };
        let base_bytes = base_bindings::read_regular_text_optional(root, base_oid, &path)
            .ok()
            .flatten()
            .map(String::into_bytes);
        if base_bytes.as_deref() == Some(bytes.as_slice()) {
            continue;
        }
        res.reject(
            lane_for_path(&path),
            path,
            Some(base_oid.to_string()),
            "worktree bytes never replace full-OID base authority; current obligations do not drop",
        );
    }
}
