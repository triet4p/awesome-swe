//! Rule catalog: typed records, an embedded catalog, and a doctor
//! that lints explicit snapshots without mutating them.
//!
//! The tracked `rules/*.toml` files are embedded into the binary by
//! the build script, so the catalog a binary runs with is always the
//! catalog it was built from. [`doctor::lint_catalog_at`] and
//! [`doctor::lint_catalog_sources`] lint caller-supplied snapshots
//! only; they never replace the embedded runtime catalog.

pub mod doctor;
pub mod record;
#[cfg(test)]
mod schema_docs_tests;

pub use doctor::{
    ALL_VERIFIERS, CatalogSource, DEFAULT_RETIREMENT_WINDOW, DoctorOptions, DoctorProfile,
    DoctorReport, FixtureReceipt, Grant, GrantExpiry, GrantParse, HYGIENE_VERIFIERS,
    KNOWN_VERIFIERS, PYTHON_VERIFIERS, RetirementEvidence, SpanFinding, SpanResolution,
    TransitionContext, VERIFIER_ABSOLUTE_PATHS, VERIFIER_BUDGET, VERIFIER_COMMIT_BUDGET,
    VERIFIER_EDGE_POLICY, VERIFIER_GRANTS, VERIFIER_IMPORT_CYCLES, VERIFIER_PIN,
    VERIFIER_SCHEMA_DESCRIPTION, VERIFIER_SCOPE, VERIFIER_SEAM, VERIFIER_SECRET_SCAN,
    VERIFIER_STAGE_MAPPING, VERIFIER_STALE_NOQA, VERIFIER_SUPPRESSION, VERIFIER_TRACKED_PATHS,
    grant_shape_valid, lint_catalog_at, lint_catalog_at_filtered, lint_catalog_sources,
    parse_grants, promotion_diagnostics, resolve_spans, validate_against_previous,
    validate_grant_shape, validate_transition,
};
pub use record::{
    Applies, Binding, Diagnostic, Fixtures, Kind, ParsedRecord, Precedence, RuleRecord, Severity,
    Status, VerdictKind, fixture_inside, parse_record,
};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/catalog.rs"));
}

/// Every tracked `rules/*.toml` file embedded at build time, as
/// `(file name, contents)` pairs sorted by file name. This is the
/// catalog shipped inside the binary; it is parsed and validated by
/// [`record::parse_record`] / [`doctor::lint_catalog_sources`], never
/// trusted blindly.
pub fn embedded_catalog() -> &'static [(&'static str, &'static str)] {
    embedded::EMBEDDED_CATALOG
}

/// The embedded catalog as lintable [`CatalogSource`]s.
pub fn embedded_sources() -> Vec<CatalogSource> {
    embedded_catalog()
        .iter()
        .map(|(name, text)| CatalogSource {
            name: (*name).to_string(),
            text: (*text).to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_ships_the_tracked_rule_files() {
        let names: Vec<&str> = embedded_catalog().iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"SUP-001.toml"), "embedded: {names:?}");
        let sup = embedded_catalog()
            .iter()
            .find(|(n, _)| *n == "SUP-001.toml")
            .expect("SUP-001 embedded");
        assert!(sup.1.contains("SUP-001"), "contents ship verbatim");
        // Sorted by file name, matching build-time order.
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
    }

    #[test]
    fn embedded_catalog_binds_the_seam_rule_hard_and_active() {
        let (name, text) = embedded_catalog()
            .iter()
            .find(|(n, _)| *n == "SCP-004.toml")
            .expect("SCP-004 embedded");
        let parsed = parse_record(*name, text);
        assert!(!parsed.has_errors(), "{:?}", parsed.diagnostics);
        let record = parsed.record.expect("SCP-004 record parses");
        assert_eq!(record.id, "SCP-004");
        assert_eq!(record.kind.as_str(), "hard");
        assert_eq!(record.verifier, VERIFIER_SEAM);
        assert_eq!(record.status, Status::Active);
        assert_eq!(record.version, 1);
        assert_eq!(record.binding.severity, "error");
        assert!(record.binding.required);
        assert!(
            record.fixtures.complete_inside(&record.id),
            "active seam record carries its red/green pair"
        );
        assert!(
            !DoctorProfile::Legacy.includes(&record),
            "legacy profile must not receive the seam record"
        );
    }
}
