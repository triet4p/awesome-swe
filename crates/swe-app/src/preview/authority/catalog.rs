//! Shared catalog parsing and domain-local precedence ranking.

use std::collections::BTreeMap;

use swe_registry::{
    ALL_VERIFIERS, CatalogSource, DoctorOptions, Precedence, RuleRecord, SpanFinding,
    embedded_sources, lint_catalog_sources, parse_record, resolve_spans,
};

use super::{AuthorityResolution, CatalogPrecedence, LaneKind, RecordProvenance};

#[derive(Clone)]
pub(super) struct CatalogInput {
    pub locator: String,
    pub text: String,
}

pub(super) struct ParsedCatalog {
    pub records: Vec<(String, RuleRecord)>,
    pub source_locators: Vec<String>,
    pub error_codes: Vec<String>,
    pub duplicate_ids: BTreeMap<String, Vec<String>>,
}

pub(super) fn parse_catalog(inputs: &[CatalogInput]) -> ParsedCatalog {
    let mut ordered: Vec<CatalogInput> = inputs.to_vec();
    ordered.sort_by(|a, b| a.locator.as_bytes().cmp(b.locator.as_bytes()));
    let sources: Vec<CatalogSource> = ordered
        .iter()
        .map(|input| CatalogSource {
            name: input.locator.clone(),
            text: input.text.clone(),
        })
        .collect();
    let lint = lint_catalog_sources(
        &sources,
        &DoctorOptions {
            known_verifiers: ALL_VERIFIERS.iter().map(|v| (*v).to_string()).collect(),
            check_all_verifiers_bound: false,
            existing_paths: None,
        },
    );
    let mut records: Vec<(String, RuleRecord)> = Vec::new();
    let mut by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut codes: std::collections::BTreeSet<String> = lint
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.code.clone())
        .collect();
    for source in &ordered {
        let parsed = parse_record(source.locator.clone(), &source.text);
        for diag in &parsed.diagnostics {
            if diag.is_error() {
                codes.insert(diag.code.clone());
            }
        }
        if let Some(record) = parsed.record {
            by_id
                .entry(record.id.clone())
                .or_default()
                .push(source.locator.clone());
            records.push((source.locator.clone(), record));
        }
    }
    let duplicate_ids: BTreeMap<String, Vec<String>> = by_id
        .into_iter()
        .filter(|(_, locators)| locators.len() > 1)
        .collect();
    ParsedCatalog {
        records,
        source_locators: ordered.iter().map(|i| i.locator.clone()).collect(),
        error_codes: codes.into_iter().collect(),
        duplicate_ids,
    }
}

pub(super) fn provenance(locator: &str, record: &RuleRecord) -> RecordProvenance {
    RecordProvenance {
        locator: locator.to_string(),
        rule_id: record.id.clone(),
        verifier: record.verifier.clone(),
        precedence: record.precedence.as_str().to_string(),
        version: record.version,
        severity: record.binding.severity.clone(),
        contract: super::RuleContract {
            kind: record.kind.as_str().to_string(),
            status: record.status.as_str().to_string(),
            trigger: record.trigger.clone(),
            applies_include: record.applies.include.clone(),
            applies_exclude: record.applies.exclude.clone(),
            gate: record.binding.gate.clone(),
            required: record.binding.required,
            consumer: record.consumer.clone(),
        },
    }
}

/// Rank active records and spans inside the catalog domain only:
/// `floor > project > default` on rule precedence and span claims.
pub(super) fn rank_catalog(records: &[(String, RuleRecord)]) -> CatalogPrecedence {
    let active: Vec<&(String, RuleRecord)> = records
        .iter()
        .filter(|(_, r)| r.status == swe_registry::Status::Active)
        .collect();
    let mut ranked: Vec<String> = active.iter().map(|(_, r)| r.id.clone()).collect();
    ranked.sort();
    ranked.sort_by_key(|id| {
        active
            .iter()
            .find(|(_, r)| &r.id == id)
            .map(|(_, r)| std::cmp::Reverse(r.precedence.rank()))
            .unwrap_or(std::cmp::Reverse(Precedence::Default.rank()))
    });
    let mut findings: Vec<SpanFinding> = Vec::new();
    for (_, record) in &active {
        for pattern in &record.applies.include {
            findings.push(SpanFinding {
                rule_id: record.id.clone(),
                span: format!("{}::{}", record.verifier, pattern),
                precedence: record.precedence,
            });
        }
    }
    let resolution = resolve_spans(&findings);
    CatalogPrecedence {
        ranked,
        winners: resolution.winners.into_iter().map(|f| f.rule_id).collect(),
        advisories: resolution
            .advisories
            .into_iter()
            .map(|f| f.rule_id)
            .collect(),
        conflicts: resolution
            .diagnostics
            .into_iter()
            .map(|d| d.message)
            .collect(),
    }
}

pub(super) fn record_catalog_conflicts(
    res: &mut AuthorityResolution,
    parsed: &ParsedCatalog,
    precedence: Option<&CatalogPrecedence>,
) {
    for (id, locators) in &parsed.duplicate_ids {
        res.conflict(
            LaneKind::Catalog,
            locators.clone(),
            format!("duplicate rule id {id:?} in one authority tier"),
        );
    }
    if let Some(precedence) = precedence {
        for message in &precedence.conflicts {
            res.conflict(
                LaneKind::Catalog,
                parsed.source_locators.clone(),
                message.clone(),
            );
        }
    }
}

pub(super) fn embedded_proposals() -> Vec<RecordProvenance> {
    embedded_sources()
        .iter()
        .filter_map(|source| {
            let record = parse_record(source.name.clone(), &source.text).record?;
            Some(provenance(&source.name, &record))
        })
        .collect()
}
