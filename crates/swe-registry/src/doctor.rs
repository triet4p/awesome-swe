//! Catalog doctor: lint an explicit caller-supplied snapshot, check
//! lifecycle transitions against caller-supplied evidence, resolve
//! precedence conflicts, and validate grant shape. Never mutates the
//! catalog; fixture replay stays with the caller, which supplies
//! receipts. Exit for a [`DoctorReport`]: `0` with no errors
//! (warnings/notes allowed), `1` with any error.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::record::{Diagnostic, RuleRecord, Status, fixture_inside, parse_record};

mod grant;
mod lifecycle;
mod precedence;
#[cfg(test)]
mod tests;

pub use grant::{
    Grant, GrantExpiry, GrantParse, grant_shape_valid, parse_grants, validate_grant_shape,
};
pub use lifecycle::{
    FixtureReceipt, RetirementEvidence, TransitionContext, promotion_diagnostics,
    validate_against_previous, validate_transition,
};
pub use precedence::{SpanFinding, SpanResolution, resolve_spans};

/// Built-in suppression predicate routing key.
pub const VERIFIER_SUPPRESSION: &str = "check:suppression/bare";
/// Built-in scope predicate routing key.
pub const VERIFIER_SCOPE: &str = "check:scope/paths";
/// Built-in exception-grant data predicate routing key.
pub const VERIFIER_GRANTS: &str = "check:exceptions/grant-data";
/// Built-in Ruff pin predicate routing key.
pub const VERIFIER_PIN: &str = "native:ruff:pin";
/// Built-in file-budget ratchet routing key.
pub const VERIFIER_BUDGET: &str = "check:file-budget/lines";
/// Every verifier the shipped binary can actually run.
pub const KNOWN_VERIFIERS: &[&str] = &[
    VERIFIER_SUPPRESSION,
    VERIFIER_SCOPE,
    VERIFIER_GRANTS,
    VERIFIER_PIN,
    VERIFIER_BUDGET,
];
/// Consecutive applicable, completed, non-firing evaluations that
/// make an active rule eligible to move to `dead`.
pub const DEFAULT_RETIREMENT_WINDOW: u64 = 10;

/// One catalog file (name + TOML text) supplied by the caller.
#[derive(Debug, Clone)]
pub struct CatalogSource {
    pub name: String,
    pub text: String,
}

/// Options for a catalog lint. `existing_paths: None` skips
/// fixture-existence checks (shape only); `Some` checks each active
/// record's red/green directory against the snapshot set (present
/// when the directory or any path below it is listed).
#[derive(Debug, Clone)]
pub struct DoctorOptions {
    pub known_verifiers: Vec<String>,
    pub check_all_verifiers_bound: bool,
    pub existing_paths: Option<BTreeSet<String>>,
}

impl Default for DoctorOptions {
    fn default() -> Self {
        Self {
            known_verifiers: KNOWN_VERIFIERS.iter().map(|s| s.to_string()).collect(),
            check_all_verifiers_bound: true,
            existing_paths: None,
        }
    }
}

/// Every diagnostic from a lint.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DoctorReport {
    pub diagnostics: Vec<Diagnostic>,
}

impl DoctorReport {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(Diagnostic::is_error)
    }
    pub fn exit_code(&self) -> i32 {
        if self.has_errors() { 1 } else { 0 }
    }
    pub fn has_code(&self, code: &str) -> bool {
        self.diagnostics.iter().any(|d| d.code == code)
    }
}

pub(crate) fn diag(code: &str, msg: String, rule: &str, path: &str) -> Diagnostic {
    Diagnostic::error(code, msg)
        .with_rule(rule.to_string())
        .with_path(path.to_string())
}

/// Lint caller-supplied catalog sources: per-record parse diagnostics
/// plus catalog-level duplicate/orphan/binding/fixture/lifecycle/
/// precedence checks over structurally parsed records.
pub fn lint_catalog_sources(sources: &[CatalogSource], options: &DoctorOptions) -> DoctorReport {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut records: Vec<(String, RuleRecord)> = Vec::new();
    for source in sources {
        let parsed = parse_record(source.name.clone(), &source.text);
        diagnostics.extend(parsed.diagnostics);
        if let Some(record) = parsed.record {
            records.push((source.name.clone(), record));
        }
    }

    let mut by_id: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (name, record) in &records {
        by_id
            .entry(record.id.as_str())
            .or_default()
            .push(name.as_str());
    }
    for (id, names) in &by_id {
        if names.len() > 1 {
            diagnostics.push(diag(
                "duplicate-id",
                format!(
                    "rule id {id:?} appears in {} files: {}",
                    names.len(),
                    names.join(", ")
                ),
                id,
                names[1],
            ));
        }
    }

    let active_ids: BTreeSet<&str> = records
        .iter()
        .filter(|(_, r)| r.status == Status::Active)
        .map(|(_, r)| r.id.as_str())
        .collect();
    let known: BTreeSet<&str> = options.known_verifiers.iter().map(String::as_str).collect();

    for (name, record) in &records {
        if !known.contains(record.verifier.as_str()) {
            diagnostics.push(diag(
                "orphan-rule",
                format!("verifier {:?} is not a known verifier", record.verifier),
                &record.id,
                name,
            ));
        }
        if record.status == Status::Active {
            if !record.binding.resolves() {
                diagnostics.push(diag(
                    "unbound",
                    "active rule has no gate in its binding (binding.required alone binds nothing)"
                        .into(),
                    &record.id,
                    name,
                ));
            }
            let mut missing: Vec<String> = Vec::new();
            for (side, path) in [
                ("red", &record.fixtures.red),
                ("green", &record.fixtures.green),
            ] {
                match path {
                    None => missing.push(format!("{side} fixture is absent")),
                    Some(p) if !fixture_inside(&record.id, p) => {} // parse already reported it
                    Some(p) => {
                        if let Some(existing) = &options.existing_paths {
                            let present = existing.contains(p)
                                || existing.iter().any(|e| {
                                    e.strip_prefix(p.as_str())
                                        .is_some_and(|rest| rest.starts_with('/'))
                                });
                            if !present {
                                missing.push(format!("{side} fixture {p:?} not in snapshot"));
                            }
                        }
                    }
                }
            }
            if !missing.is_empty() {
                diagnostics.push(diag(
                    "missing-fixture",
                    format!("active rule is missing fixtures: {}", missing.join("; ")),
                    &record.id,
                    name,
                ));
            }
        }
        if record.status == Status::Deprecated {
            match &record.superseded_by {
                None => diagnostics.push(diag(
                    "invalid-transition",
                    "deprecated rule must name superseded_by".into(),
                    &record.id,
                    name,
                )),
                Some(t) if t == &record.id => diagnostics.push(diag(
                    "invalid-transition",
                    "superseded_by must name another rule, not itself".into(),
                    &record.id,
                    name,
                )),
                Some(t) if !active_ids.contains(t.as_str()) => diagnostics.push(diag(
                    "invalid-transition",
                    format!("superseded_by {t:?} does not name an active rule"),
                    &record.id,
                    name,
                )),
                _ => {}
            }
        }
        if record.status == Status::Dead {
            diagnostics.push(
                Diagnostic::warning(
                    "dead",
                    "rule is dead; a reviewer decides whether to delete, re-wire, or rewrite it",
                )
                .with_rule(record.id.clone())
                .with_path(name.clone()),
            );
        }
    }

    if options.check_all_verifiers_bound {
        for verifier in &options.known_verifiers {
            let bound = records
                .iter()
                .any(|(_, r)| r.status == Status::Active && &r.verifier == verifier);
            if !bound {
                diagnostics.push(
                    Diagnostic::error(
                        "orphan-check",
                        format!("known verifier {verifier:?} has no active rule bound to it"),
                    )
                    .with_path(verifier.clone()),
                );
            }
        }
    }

    for i in 0..records.len() {
        for j in (i + 1)..records.len() {
            let (an, a) = &records[i];
            let (bn, b) = &records[j];
            if a.id == b.id || a.precedence != b.precedence || a.verifier != b.verifier {
                continue;
            }
            let overlap: Vec<&String> = a
                .applies
                .include
                .iter()
                .filter(|p| b.applies.include.contains(p))
                .collect();
            if !overlap.is_empty() {
                diagnostics.push(diag("precedence-conflict",
                    format!("rules {:?} ({an}) and {:?} ({bn}) share precedence {:?}, verifier {:?}, \
                             and applies patterns {:?}; equal precedence on one span is a ruleset error",
                        a.id, b.id, a.precedence.as_str(), a.verifier, overlap),
                    &a.id, an));
            }
        }
    }
    DoctorReport { diagnostics }
}

fn toml_names(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)?.flatten() {
        let p = entry.path();
        if p.extension().is_some_and(|x| x == "toml") {
            if let Some(n) = p.file_name() {
                names.push(n.to_string_lossy().into_owned());
            }
        }
    }
    names.sort();
    Ok(names)
}

fn collect_paths(dir: &Path, rel: &str, out: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let child = format!("{rel}/{}", entry.file_name().to_string_lossy());
        out.insert(child.clone());
        if entry.path().is_dir() {
            collect_paths(&entry.path(), &child, out);
        }
    }
}

/// Lint `<root>/rules/*.toml` against `<root>/fixtures/`. Read-only;
/// an unreadable rules directory is one `missing-catalog` error.
pub fn lint_catalog_at(root: &Path, options: &DoctorOptions) -> DoctorReport {
    let rules_dir = root.join("rules");
    let names = match toml_names(&rules_dir) {
        Ok(n) => n,
        Err(e) => {
            return DoctorReport {
                diagnostics: vec![
                    Diagnostic::error(
                        "missing-catalog",
                        format!("cannot read rules directory {}: {e}", rules_dir.display()),
                    )
                    .with_path(rules_dir.display().to_string()),
                ],
            };
        }
    };
    let mut sources = Vec::new();
    for name in &names {
        match fs::read_to_string(rules_dir.join(name)) {
            Ok(text) => sources.push(CatalogSource {
                name: name.clone(),
                text,
            }),
            Err(e) => {
                return DoctorReport {
                    diagnostics: vec![
                        Diagnostic::error(
                            "missing-catalog",
                            format!("cannot read catalog file {name}: {e}"),
                        )
                        .with_path(name.clone()),
                    ],
                };
            }
        }
    }
    let mut existing = BTreeSet::new();
    collect_paths(&root.join("fixtures"), "fixtures", &mut existing);
    let mut effective = options.clone();
    effective.existing_paths = Some(existing);
    lint_catalog_sources(&sources, &effective)
}
