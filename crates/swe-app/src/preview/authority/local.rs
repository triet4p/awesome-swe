//! Local reference authority: directory snapshots, caller-supplied
//! sources and the embedded catalog proposal.

use std::fs;
use std::path::Path;

use crate::catalog_lock::{self, LOCK_PATH, ParsedLock};

use super::catalog::{
    CatalogInput, embedded_proposals, parse_catalog, provenance, rank_catalog,
    record_catalog_conflicts,
};
use super::{
    AuthorityResolution, FLOOR_LOCK_PATH, LEGACY_RUFF_LOCK, LaneKind, LaneStatus, POLICY_PATH,
    PREVIEW_CONFIG_PATH, SourceInput,
};

pub(super) fn resolve(
    res: &mut AuthorityResolution,
    directory: Option<&Path>,
    sources: &[SourceInput<'_>],
    ruff_applicable: bool,
) {
    let mut inputs: Vec<CatalogInput> = Vec::new();
    if directory.is_some() {
        inputs.push(CatalogInput {
            locator: "local directory".to_string(),
            text: String::new(),
        });
    }
    for source in sources {
        inputs.push(CatalogInput {
            locator: source.locator.clone(),
            text: source.text.to_string(),
        });
    }
    if inputs.len() > 1 {
        let locators: Vec<String> = inputs.iter().map(|i| i.locator.clone()).collect();
        res.conflict(
            LaneKind::Catalog,
            locators,
            "two same-authority local catalog sources compete; no union",
        );
        let lane = res.lane_mut(LaneKind::Catalog);
        lane.status = LaneStatus::Conflict;
        lane.reasons
            .push("competing local catalog authorities".to_string());
        let pin = res.lane_mut(LaneKind::Pin);
        pin.status = LaneStatus::Gap;
        pin.reasons
            .push("catalog authority conflict blocks pin reference".to_string());
        res.proposal_records = embedded_proposals();
        return;
    }

    if let Some(dir) = directory {
        resolve_directory(res, dir, ruff_applicable);
    } else if sources.len() == 1 {
        resolve_single_source(res, &sources[0]);
    } else {
        resolve_embedded(res);
    }
}

fn resolve_directory(res: &mut AuthorityResolution, dir: &Path, ruff_applicable: bool) {
    // One verified read feeds both the lock result and the pin.
    let (verified, _) = catalog_lock::verify_directory_parsed(dir);
    let result = &verified.result;
    res.lock_status = Some(result.status.clone());
    let inventory = match catalog_lock::read_inventory(&dir.join("rules")) {
        Ok(files) => files,
        Err(err) => {
            let lane = res.lane_mut(LaneKind::Catalog);
            lane.status = LaneStatus::Gap;
            lane.reasons.push(err.to_string());
            let pin = res.lane_mut(LaneKind::Pin);
            pin.status = LaneStatus::Gap;
            pin.reasons.push(err.to_string());
            return;
        }
    };
    let mut invalid_utf8 = false;
    let mut inputs = Vec::new();
    for (path, bytes) in &inventory {
        match std::str::from_utf8(bytes) {
            Ok(text) => inputs.push(CatalogInput {
                locator: path.clone(),
                text: text.to_string(),
            }),
            Err(_) => {
                invalid_utf8 = true;
                res.reject(
                    LaneKind::Catalog,
                    path.clone(),
                    None,
                    "non-UTF-8 local catalog file cannot be a reference",
                );
            }
        }
    }
    let parsed = parse_catalog(&inputs);
    let precedence = rank_catalog(&parsed.records);
    record_catalog_conflicts(res, &parsed, Some(&precedence));
    let conflict = !res.conflicts.is_empty();
    let mismatch = result.status == "mismatch" || result.status == "invalid";
    let lane = res.lane_mut(LaneKind::Catalog);
    lane.locator = Some("rules/*.toml".to_string());
    lane.digest = result
        .actual_digest
        .clone()
        .or_else(|| Some(catalog_lock::digest(&inventory)));
    if conflict || !parsed.error_codes.is_empty() || invalid_utf8 {
        lane.status = if conflict {
            LaneStatus::Conflict
        } else {
            LaneStatus::Gap
        };
        lane.reasons.extend(parsed.error_codes.clone());
        if invalid_utf8 {
            lane.reasons
                .push("non-UTF-8 local catalog file cannot be a reference".to_string());
        }
        if conflict {
            lane.reasons
                .push("catalog authority conflict, no winner".to_string());
        }
    } else if mismatch {
        lane.status = LaneStatus::Gap;
        lane.reasons.push(format!(
            "local lock {}; catalog inventory is not certified",
            result.status
        ));
    } else {
        lane.status = LaneStatus::Reference;
        lane.effective = Some(format!(
            "{} local catalog record(s), reference only",
            parsed.records.len()
        ));
        res.catalog_locators = parsed.source_locators.clone();
        res.records = parsed
            .records
            .iter()
            .map(|(locator, record)| provenance(locator, record))
            .collect();
        res.precedence = Some(precedence);
    }
    resolve_local_pin(res, result, verified.parsed.as_ref(), ruff_applicable);
    reject_local_policy_proposals(res, dir);
}

fn resolve_single_source(res: &mut AuthorityResolution, source: &SourceInput<'_>) {
    let parsed = parse_catalog(&[CatalogInput {
        locator: source.locator.clone(),
        text: source.text.to_string(),
    }]);
    let precedence = rank_catalog(&parsed.records);
    record_catalog_conflicts(res, &parsed, Some(&precedence));
    let has_conflicts = !res.conflicts.is_empty();
    let lane = res.lane_mut(LaneKind::Catalog);
    lane.locator = Some(source.locator.clone());
    lane.digest = Some(catalog_lock::digest(&[(
        source.locator.clone(),
        source.text.as_bytes().to_vec(),
    )]));
    if has_conflicts || !parsed.error_codes.is_empty() {
        lane.status = if has_conflicts {
            LaneStatus::Conflict
        } else {
            LaneStatus::Gap
        };
        lane.reasons.extend(parsed.error_codes.clone());
    } else {
        lane.status = LaneStatus::Reference;
        lane.effective = Some(format!(
            "{} local catalog record(s), reference only",
            parsed.records.len()
        ));
        res.catalog_locators = parsed.source_locators.clone();
        res.records = parsed
            .records
            .iter()
            .map(|(locator, record)| provenance(locator, record))
            .collect();
        res.precedence = Some(precedence);
    }
    let pin = res.lane_mut(LaneKind::Pin);
    pin.status = LaneStatus::NotSelected;
    pin.reasons.push("no local lock selected".to_string());
    let policy = res.lane_mut(LaneKind::Policy);
    policy.status = LaneStatus::NotSelected;
    policy
        .reasons
        .push("no base policy authority in local mode".to_string());
}

fn resolve_embedded(res: &mut AuthorityResolution) {
    let sources = embedded_proposals();
    let lane = res.lane_mut(LaneKind::Catalog);
    lane.status = LaneStatus::Proposal;
    lane.locator = Some(super::EMBEDDED_LOCATOR.to_string());
    lane.effective = Some("embedded catalog proposal only; no repo source selected".to_string());
    lane.reasons
        .push("embedded catalog never grants a protected gate".to_string());
    res.proposal_records = sources;
    let pin = res.lane_mut(LaneKind::Pin);
    pin.status = LaneStatus::NotSelected;
    pin.reasons.push("no local lock selected".to_string());
    let policy = res.lane_mut(LaneKind::Policy);
    policy.status = LaneStatus::NotSelected;
    policy
        .reasons
        .push("no base policy authority in local mode".to_string());
}

fn resolve_local_pin(
    res: &mut AuthorityResolution,
    result: &catalog_lock::LockResult,
    lock: Option<&ParsedLock>,
    ruff_applicable: bool,
) {
    let lane = res.lane_mut(LaneKind::Pin);
    lane.locator = Some(LOCK_PATH.to_string());
    lane.digest = result.expected_digest.clone();
    match result.status.as_str() {
        "matched" => {
            lane.status = LaneStatus::Reference;
            lane.digest = result.actual_digest.clone();
            match lock.and_then(|parsed| parsed.ruff_version.clone()) {
                Some(version) => {
                    lane.effective = Some(format!("ruff >= {version} (local reference)"));
                    res.expected_ruff_version = Some(version);
                }
                None => {
                    lane.status = LaneStatus::Gap;
                    lane.reasons
                        .push("local lock has no [tools.ruff] version".to_string());
                }
            }
        }
        "not_pinned" => {
            lane.status = LaneStatus::NotSelected;
            lane.reasons.push("no local aw-swe.lock".to_string());
        }
        _ => {
            lane.status = LaneStatus::Gap;
            lane.reasons.push(format!("local lock {}", result.status));
            if ruff_applicable {
                lane.reasons
                    .push("broken local lock does not fall back to a legacy pin".to_string());
            }
            res.reject(
                LaneKind::Pin,
                LEGACY_RUFF_LOCK,
                None,
                "local lock gap has no legacy pin fallback",
            );
        }
    }
}

fn reject_local_policy_proposals(res: &mut AuthorityResolution, dir: &Path) {
    for (lane, locator) in [
        (LaneKind::Policy, POLICY_PATH),
        (LaneKind::Policy, FLOOR_LOCK_PATH),
        (LaneKind::Policy, PREVIEW_CONFIG_PATH),
    ] {
        if fs::symlink_metadata(dir.join(locator)).is_ok_and(|meta| meta.is_file()) {
            res.reject(
                lane,
                locator,
                None,
                "local policy/config is reference only and never self-grants a protected gate",
            );
        }
    }
    let policy = res.lane_mut(LaneKind::Policy);
    policy.status = LaneStatus::NotSelected;
    policy
        .reasons
        .push("no base policy authority in local mode".to_string());
}
