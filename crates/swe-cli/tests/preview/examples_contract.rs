//! Positive and malformed preview example cross-checks against
//! `schema/preview-v1.schema.json` (Draft 7) and `validate_v1`.

use super::*;
use swe_report::preview::ValidationError;

#[test]
fn positive_and_malformed_examples_follow_schema_and_version_contract() {
    let schema = schema();
    // Validator checks raw number lexemes; Python/Draft7 uses lossy f64
    // for integer-valued float lexemes, so two cases diverge by design.
    let positives = [
        ("positive-v1.json", None, true),
        ("positive-optional-extension.json", None, true),
        ("positive-u64-version.json", Some(9223372036854775808), true),
        ("positive-integral-float-version.json", Some(1), true),
        (
            "positive-2pow53-float-version.json",
            Some(9007199254740992),
            true,
        ),
        (
            "positive-large-integral-float-version.json",
            Some(9007199254740993),
            true,
        ),
        (
            "positive-exact-u64max-float-version.json",
            Some(u64::MAX),
            false,
        ),
        ("positive-zero-negative-version.json", Some(0), true),
        ("positive-zero-exponent-version.json", Some(0), true),
        (
            "positive-extensions-version-before-explanation.json",
            Some(9007199254740993),
            true,
        ),
        (
            "positive-escaped-row-version-key.json",
            Some(9007199254740993),
            true,
        ),
        ("positive-duplicate-first-row-version.json", Some(2), true),
        ("positive-duplicate-later-row-version.json", None, true),
        ("positive-duplicate-escaped-row-version.json", Some(3), true),
        ("positive-suggested-profile.json", None, true),
        ("positive-declared-profile.json", None, true),
        ("positive-invalid-profile.json", None, true),
    ];
    for (name, version, draft7_accepts) in positives {
        let (text, value) = example(name);
        assert_eq!(
            schema_valid(&value, &schema, &schema),
            draft7_accepts,
            "{name}"
        );
        match version {
            Some(version) => assert_eq!(
                preview::validate_v1(&text)
                    .expect(name)
                    .explanation
                    .inventory[0]
                    .version,
                version,
                "{name}"
            ),
            None => assert!(preview::validate_v1(&text).is_ok(), "{name}"),
        }
    }

    let malformed = [
        (
            "malformed-unknown-major.json",
            Some("aw-swe-preview/2"),
            false,
        ),
        (
            "malformed-noncanonical-schema.json",
            Some("aw-swe-preview/01"),
            false,
        ),
        ("malformed-unknown-field.json", None, false),
        ("malformed-unknown-nested-field.json", None, false),
        ("malformed-missing-required.json", None, false),
        ("malformed-unknown-mode.json", None, false),
        ("malformed-grants-gate.json", None, false),
        ("malformed-bad-oid.json", None, false),
        ("malformed-bad-status-role.json", None, false),
        ("malformed-missing-option-field.json", None, false),
        ("malformed-too-many-extensions.json", None, false),
        ("malformed-extension-leading-punctuation.json", None, false),
        ("malformed-version-overflow.json", None, false),
        ("malformed-fractional-version.json", None, false),
        ("malformed-float-overflow-version.json", None, false),
        ("malformed-float-overflow-u64max.json", None, false),
        ("malformed-lossy-float-version.json", None, true),
        ("malformed-negative-float-version.json", None, false),
        ("malformed-negative-nonzero-version.json", None, false),
        ("malformed-row-nested-extensions-version.json", None, false),
        ("malformed-missing-next-step-gap.json", None, false),
        ("malformed-missing-next-step-undetermined.json", None, false),
        ("malformed-empty-next-step.json", None, false),
        ("malformed-bad-next-step-type.json", None, false),
        ("malformed-bad-suggested-profile.json", None, false),
        ("malformed-bad-profile-state.json", None, false),
        ("malformed-bad-profile-declared.json", None, false),
    ];
    for (name, expected_major, draft7_accepts) in malformed {
        let (text, value) = example(name);
        assert_eq!(
            schema_valid(&value, &schema, &schema),
            draft7_accepts,
            "{name}"
        );
        let verdict = preview::validate_v1(&text);
        if let Some(major) = expected_major {
            assert_eq!(
                verdict,
                Err(ValidationError::UnknownMajor(major.to_string())),
                "{name}"
            );
        } else {
            assert!(verdict.is_err(), "validate_v1 accepted {name}");
        }
    }
}

#[test]
fn every_preview_example_is_cross_checked_against_draft7_and_validator() {
    let schema = schema();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/preview_examples");
    let mut names = fs::read_dir(&dir)
        .expect("example directory")
        .map(|entry| {
            entry
                .expect("example entry")
                .file_name()
                .into_string()
                .expect("UTF-8 name")
        })
        .filter(|name| name.ends_with(".json"))
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names.len(),
        44,
        "expected all positive and malformed examples"
    );
    for name in names {
        let (text, value) = example(&name);
        let draft7 = schema_valid(&value, &schema, &schema);
        let validator = preview::validate_v1(&text).is_ok();
        if name.starts_with("positive-") {
            assert!(
                validator,
                "positive example rejected by v1 validator: {name}"
            );
        } else {
            assert!(
                name.starts_with("malformed-"),
                "unclassified example: {name}"
            );
            assert!(
                !validator,
                "malformed example accepted by v1 validator: {name}"
            );
        }
        let documented_float_divergence = matches!(
            name.as_str(),
            "positive-exact-u64max-float-version.json" | "malformed-lossy-float-version.json"
        );
        assert_eq!(
            draft7,
            if documented_float_divergence {
                !validator
            } else {
                validator
            },
            "Draft7 cross-check disagreed for {name}"
        );
    }
}
