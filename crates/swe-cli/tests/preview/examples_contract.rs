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
        (
            "positive-duplicate-explanation-later-valid.json",
            Some(3),
            true,
        ),
        (
            "positive-duplicate-explanation-earlier-valid.json",
            Some(7),
            true,
        ),
        ("positive-duplicate-escaped-explanation.json", Some(9), true),
        ("positive-duplicate-inventory.json", Some(4), true),
        ("positive-duplicate-escaped-inventory.json", Some(5), true),
        ("positive-whitespace-padded-next-step.json", None, true),
        ("positive-selected-whitespace-next-step.json", None, true),
        (
            "positive-duplicate-inventory-earlier-non-object-row.json",
            Some(6),
            true,
        ),
        (
            "positive-duplicate-escaped-inventory-earlier-non-object-row.json",
            Some(8),
            true,
        ),
        (
            "positive-duplicate-explanation-earlier-non-object-row.json",
            Some(10),
            true,
        ),
        (
            "positive-duplicate-escaped-explanation-earlier-non-object-row.json",
            Some(11),
            true,
        ),
        (
            "positive-duplicate-explanation-earlier-null.json",
            Some(12),
            true,
        ),
        (
            "positive-duplicate-escaped-explanation-earlier-null.json",
            Some(13),
            true,
        ),
        ("positive-next-step-u0085-gap.json", None, true),
        ("positive-next-step-u0085-undetermined.json", None, true),
        ("positive-next-step-ufeff-gap.json", None, true),
        ("positive-next-step-ufeff-undetermined.json", None, true),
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
        (
            "malformed-duplicate-explanation-later-bogus.json",
            None,
            false,
        ),
        (
            "malformed-duplicate-inventory-later-bogus.json",
            None,
            false,
        ),
        ("malformed-whitespace-next-step-gap.json", None, false),
        (
            "malformed-whitespace-next-step-undetermined.json",
            None,
            false,
        ),
        (
            "malformed-duplicate-inventory-later-non-object-row.json",
            None,
            false,
        ),
        (
            "malformed-duplicate-escaped-inventory-later-non-object-row.json",
            None,
            false,
        ),
        (
            "malformed-ascii-whitespace-next-step-undetermined.json",
            None,
            false,
        ),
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
        68,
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

#[test]
fn duplicate_container_examples_normalize_to_last_wins_parsed_values() {
    for name in [
        "positive-duplicate-explanation-later-valid.json",
        "positive-duplicate-explanation-earlier-valid.json",
        "positive-duplicate-escaped-explanation.json",
        "positive-duplicate-inventory.json",
        "positive-duplicate-escaped-inventory.json",
        "positive-duplicate-inventory-earlier-non-object-row.json",
        "positive-duplicate-escaped-inventory-earlier-non-object-row.json",
        "positive-duplicate-explanation-earlier-non-object-row.json",
        "positive-duplicate-escaped-explanation-earlier-non-object-row.json",
        "positive-duplicate-explanation-earlier-null.json",
        "positive-duplicate-escaped-explanation-earlier-null.json",
    ] {
        let (text, parsed) = example(name);
        let report = preview::validate_v1(&text).expect(name);
        let parsed_inventory = parsed["explanation"]["inventory"]
            .as_array()
            .expect("inventory array");
        let normalized = serde_json::to_value(&report).expect("serializable report");
        assert_eq!(
            normalized["explanation"]["inventory"],
            serde_json::Value::Array(
                parsed_inventory
                    .iter()
                    .map(|row| {
                        let mut normalized_row = row.clone();
                        normalized_row["version"] = serde_json::Value::from(
                            row["version"].as_u64().expect("integer version"),
                        );
                        normalized_row
                            .as_object_mut()
                            .expect("row object")
                            .entry("next_step")
                            .or_insert_with(|| serde_json::Value::from(""));
                        normalized_row
                    })
                    .collect()
            ),
            "{name} normalized rows differ from last-wins parsed inventory"
        );
    }
}
