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
/// Built-in new-import-cycle routing key for the Python floor.
pub const VERIFIER_IMPORT_CYCLES: &str = "check:python/import-cycles";
/// Built-in stage-to-CI mapping routing key for the Python floor.
pub const VERIFIER_STAGE_MAPPING: &str = "check:python/stage-mapping";
/// Built-in stale inline suppression routing key for the Python floor.
pub const VERIFIER_STALE_NOQA: &str = "native:ruff/stale-noqa";
/// Built-in declared-edge topology routing key. The full profile
/// binds this key together with its catalog record; the legacy
/// profile neither routes nor replays it.
pub const VERIFIER_EDGE_POLICY: &str = "check:dependency/edge-policy";
/// Built-in per-commit added-line budget routing key. The full
/// profile binds this key together with its catalog record; the
/// legacy profile neither routes nor replays it.
pub const VERIFIER_COMMIT_BUDGET: &str = "check:commit-budget/lines";
/// Built-in declared absolute-path form routing key, bound by the
/// full profile only.
pub const VERIFIER_ABSOLUTE_PATHS: &str = "check:change/absolute-paths";
/// Built-in pinned Gitleaks secret-scan routing key, bound by the
/// full profile only.
pub const VERIFIER_SECRET_SCAN: &str = "native:gitleaks/secret-scan";
/// Built-in denied tracked-destination routing key, bound by the
/// full profile only.
pub const VERIFIER_TRACKED_PATHS: &str = "check:change/tracked-paths";
/// Built-in registered schema-description routing key, bound by
/// the full profile only; activation stays with the base opt-in
/// declaration, so the legacy profile neither routes nor replays it.
pub const VERIFIER_SCHEMA_DESCRIPTION: &str = "check:schema/description";
/// Built-in use-case seam routing key, bound by the full profile
/// only; activation stays with the `uc` declaration in the approved
/// scope manifest, so the legacy profile neither routes nor replays
/// it and a manifest without a `uc` runs no seam leg at all.
pub const VERIFIER_SEAM: &str = "check:scope/seam";
/// Verifiers routed by the default doctor profile.
pub const KNOWN_VERIFIERS: &[&str] = &[
    VERIFIER_SUPPRESSION,
    VERIFIER_SCOPE,
    VERIFIER_GRANTS,
    VERIFIER_PIN,
    VERIFIER_BUDGET,
];
/// Verifiers routed only by the full doctor profile beyond the
/// legacy five: the Python floor axes. The edge-policy key is
/// bound by the full profile through [`ALL_VERIFIERS`] instead.
pub const PYTHON_VERIFIERS: &[&str] = &[
    VERIFIER_IMPORT_CYCLES,
    VERIFIER_STAGE_MAPPING,
    VERIFIER_STALE_NOQA,
];
/// Verifiers routed only by the full doctor profile beyond the
/// legacy five: the change-hygiene axes, bound from the base policy
/// declaration in protected-inputs mode.
pub const HYGIENE_VERIFIERS: &[&str] = &[
    VERIFIER_COMMIT_BUDGET,
    VERIFIER_ABSOLUTE_PATHS,
    VERIFIER_SECRET_SCAN,
    VERIFIER_TRACKED_PATHS,
];
/// Every verifier the shipped binary can run: the legacy five, the
/// three Python floor axes, the declared-edge topology check, the
/// four change-hygiene axes, the opt-in schema-description check,
/// and the opt-in use-case seam check.
pub const ALL_VERIFIERS: &[&str] = &[
    VERIFIER_SUPPRESSION,
    VERIFIER_SCOPE,
    VERIFIER_GRANTS,
    VERIFIER_PIN,
    VERIFIER_BUDGET,
    VERIFIER_IMPORT_CYCLES,
    VERIFIER_STAGE_MAPPING,
    VERIFIER_STALE_NOQA,
    VERIFIER_EDGE_POLICY,
    VERIFIER_COMMIT_BUDGET,
    VERIFIER_ABSOLUTE_PATHS,
    VERIFIER_SECRET_SCAN,
    VERIFIER_TRACKED_PATHS,
    VERIFIER_SCHEMA_DESCRIPTION,
    VERIFIER_SEAM,
];

/// Which catalog records a doctor invocation judges. The default
/// profile judges only records bound to [`KNOWN_VERIFIERS`] and
/// never acquires the Python floor tools or the edge-policy
/// record; the full profile judges every record against
/// [`ALL_VERIFIERS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DoctorProfile {
    /// Records bound to the default-profile verifiers only.
    #[default]
    Legacy,
    /// Every record: legacy, Python floor, edge policy, change
    /// hygiene, schema description, and seam alike.
    Full,
}

impl DoctorProfile {
    /// Whether this profile judges `record`.
    pub fn includes(self, record: &RuleRecord) -> bool {
        match self {
            Self::Legacy => KNOWN_VERIFIERS.contains(&record.verifier.as_str()),
            Self::Full => true,
        }
    }

    /// The verifier routing keys this profile can bind.
    pub fn known_verifiers(self) -> &'static [&'static str] {
        match self {
            Self::Legacy => KNOWN_VERIFIERS,
            Self::Full => ALL_VERIFIERS,
        }
    }

    /// Lint options binding every verifier of this profile.
    pub fn doctor_options(self) -> DoctorOptions {
        DoctorOptions {
            known_verifiers: self
                .known_verifiers()
                .iter()
                .map(|v| (*v).to_string())
                .collect(),
            check_all_verifiers_bound: true,
            existing_paths: None,
        }
    }
}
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
        if p.extension().is_some_and(|x| x == "toml")
            && let Some(n) = p.file_name()
        {
            names.push(n.to_string_lossy().into_owned());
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

/// Lint `<root>/rules/*.toml` against `<root>/fixtures/`, judging
/// only sources whose parsed record the profile includes. Read-only;
/// an unreadable rules directory is one `missing-catalog` error.
/// A source that does not parse is always judged, so its parse
/// diagnostics are never hidden behind a profile.
pub fn lint_catalog_at_filtered(
    root: &Path,
    profile: DoctorProfile,
    options: &DoctorOptions,
) -> DoctorReport {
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
    sources.retain(|source| {
        parse_record(source.name.clone(), &source.text)
            .record
            .is_none_or(|record| profile.includes(&record))
    });
    let mut existing = BTreeSet::new();
    collect_paths(&root.join("fixtures"), "fixtures", &mut existing);
    let mut effective = options.clone();
    effective.existing_paths = Some(existing);
    lint_catalog_sources(&sources, &effective)
}

/// Lint `<root>/rules/*.toml` against `<root>/fixtures/` with no
/// profile filter. Read-only; an unreadable rules directory is one
/// `missing-catalog` error.
pub fn lint_catalog_at(root: &Path, options: &DoctorOptions) -> DoctorReport {
    lint_catalog_at_filtered(root, DoctorProfile::Full, options)
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    fn record_text(id: &str, verifier: &str) -> String {
        format!(
            "id = \"{id}\"\nversion = 1\nkind = \"hard\"\nclaim = \"c\"\ntrigger = [\"python\"]\n\
             applies = {{ include = [\"**/*.py\"] }}\nverifier = \"{verifier}\"\npredicate = \"p\"\n\
             binding = {{ gate = \"CI\", required = true, severity = \"error\" }}\n\
             precedence = \"floor\"\nverdict = \"code\"\nbypass = []\n\
             fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
             evidence = []\nstatus = \"active\"\nowner = \"o\"\n"
        )
    }

    fn source(id: &str, verifier: &str) -> CatalogSource {
        CatalogSource {
            name: format!("{id}.toml"),
            text: record_text(id, verifier),
        }
    }

    #[test]
    fn legacy_profile_excludes_python_floor_and_edge_records() {
        let record = parse_record(
            "DEP-001.toml",
            &record_text("DEP-001", VERIFIER_IMPORT_CYCLES),
        )
        .record
        .expect("record parses");
        assert!(!DoctorProfile::Legacy.includes(&record));
        assert!(DoctorProfile::Full.includes(&record));
        let edge = parse_record(
            "DEP-002.toml",
            &record_text("DEP-002", VERIFIER_EDGE_POLICY),
        )
        .record
        .expect("edge record parses");
        assert!(
            !DoctorProfile::Legacy.includes(&edge),
            "legacy profile must not receive the edge-policy record"
        );
        assert!(
            DoctorProfile::Full.includes(&edge),
            "full profile must route the edge-policy record"
        );
        assert!(
            DoctorProfile::Full
                .known_verifiers()
                .contains(&VERIFIER_EDGE_POLICY)
        );
        assert!(
            !DoctorProfile::Legacy
                .known_verifiers()
                .contains(&VERIFIER_EDGE_POLICY)
        );
        assert_eq!(KNOWN_VERIFIERS.len(), 5);
        assert_eq!(ALL_VERIFIERS.len(), 15);
        let schema = parse_record(
            "DOC-005.toml",
            &record_text("DOC-005", VERIFIER_SCHEMA_DESCRIPTION),
        )
        .record
        .expect("schema-description record parses");
        assert!(
            !DoctorProfile::Legacy.includes(&schema),
            "legacy profile must not receive the DOC-005 record"
        );
        assert!(
            DoctorProfile::Full.includes(&schema),
            "full profile must route the DOC-005 record"
        );
        assert!(
            DoctorProfile::Full
                .known_verifiers()
                .contains(&VERIFIER_SCHEMA_DESCRIPTION),
            "full profile lists {VERIFIER_SCHEMA_DESCRIPTION}"
        );
        assert!(
            !DoctorProfile::Legacy
                .known_verifiers()
                .contains(&VERIFIER_SCHEMA_DESCRIPTION),
            "legacy profile does not list {VERIFIER_SCHEMA_DESCRIPTION}"
        );
        let seam = parse_record("SCP-004.toml", &record_text("SCP-004", VERIFIER_SEAM))
            .record
            .expect("seam record parses");
        assert!(
            !DoctorProfile::Legacy.includes(&seam),
            "legacy profile must not receive the SCP-004 record"
        );
        assert!(
            DoctorProfile::Full.includes(&seam),
            "full profile must route the SCP-004 record"
        );
        assert!(
            DoctorProfile::Full
                .known_verifiers()
                .contains(&VERIFIER_SEAM),
            "full profile lists {VERIFIER_SEAM}"
        );
        assert!(
            !DoctorProfile::Legacy
                .known_verifiers()
                .contains(&VERIFIER_SEAM),
            "legacy profile does not list {VERIFIER_SEAM}"
        );
        assert_eq!(PYTHON_VERIFIERS.len(), 3);
        assert_eq!(HYGIENE_VERIFIERS.len(), 4);
        for (id, verifier) in [
            ("SCP-002", VERIFIER_COMMIT_BUDGET),
            ("HYG-001", VERIFIER_ABSOLUTE_PATHS),
            ("HYG-002", VERIFIER_SECRET_SCAN),
            ("HYG-004", VERIFIER_TRACKED_PATHS),
        ] {
            let hygiene = parse_record(format!("{id}.toml"), &record_text(id, verifier))
                .record
                .expect("hygiene record parses");
            assert!(
                !DoctorProfile::Legacy.includes(&hygiene),
                "legacy profile must not receive the {id} record"
            );
            assert!(
                DoctorProfile::Full.includes(&hygiene),
                "full profile must route the {id} record"
            );
            assert!(
                DoctorProfile::Full.known_verifiers().contains(&verifier),
                "full profile lists {verifier}"
            );
            assert!(
                !DoctorProfile::Legacy.known_verifiers().contains(&verifier),
                "legacy profile does not list {verifier}"
            );
        }
    }

    #[test]
    fn full_profile_binds_every_verifier_with_the_shipped_shape() {
        let mut sources = vec![
            source("SUP-001", VERIFIER_SUPPRESSION),
            source("SCP-001", VERIFIER_SCOPE),
            source("SUP-002", VERIFIER_GRANTS),
            source("CFG-002", VERIFIER_PIN),
            source("DEP-004", VERIFIER_BUDGET),
            source("DEP-001", VERIFIER_IMPORT_CYCLES),
            source("TST-006", VERIFIER_STAGE_MAPPING),
            source("SUP-003", VERIFIER_STALE_NOQA),
            source("DEP-002", VERIFIER_EDGE_POLICY),
            source("SCP-002", VERIFIER_COMMIT_BUDGET),
            source("HYG-001", VERIFIER_ABSOLUTE_PATHS),
            source("HYG-002", VERIFIER_SECRET_SCAN),
            source("HYG-004", VERIFIER_TRACKED_PATHS),
            source("DOC-005", VERIFIER_SCHEMA_DESCRIPTION),
            source("SCP-004", VERIFIER_SEAM),
        ];
        let options = DoctorProfile::Full.doctor_options();
        let report = lint_catalog_sources(&sources, &options);
        assert!(
            !report.has_errors(),
            "full profile lint of fifteen bound records: {:?}",
            report.diagnostics
        );
        // The same fifteen under the legacy profile are not judged as
        // python-floor, edge-policy, or hygiene records: only the five
        // legacy bindings lint, so the legacy replay never receives
        // DEP-002 or any hygiene record.
        sources.retain(|s| {
            parse_record(s.name.clone(), &s.text)
                .record
                .is_some_and(|r| DoctorProfile::Legacy.includes(&r))
        });
        assert_eq!(sources.len(), 5);
        let legacy = lint_catalog_sources(&sources, &DoctorProfile::Legacy.doctor_options());
        assert!(!legacy.has_errors(), "{:?}", legacy.diagnostics);
    }

    #[test]
    fn full_profile_rejects_an_unbound_python_verifier() {
        let sources = vec![source("SUP-001", VERIFIER_SUPPRESSION)];
        let report = lint_catalog_sources(&sources, &DoctorProfile::Full.doctor_options());
        assert!(report.has_code("orphan-check"));
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "orphan-check" && d.path.as_deref() == Some(VERIFIER_IMPORT_CYCLES)
        }));
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "orphan-check" && d.path.as_deref() == Some(VERIFIER_EDGE_POLICY)
        }));
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "orphan-check" && d.path.as_deref() == Some(VERIFIER_SCHEMA_DESCRIPTION)
        }));
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| { d.code == "orphan-check" && d.path.as_deref() == Some(VERIFIER_SEAM) })
        );
        for verifier in HYGIENE_VERIFIERS {
            assert!(
                report
                    .diagnostics
                    .iter()
                    .any(|d| d.code == "orphan-check" && d.path.as_deref() == Some(*verifier)),
                "full profile without a hygiene record orphans {verifier}"
            );
        }
    }
}
