//! Drift test between the protected-review stdin record field
//! list (`KNOWN_FIELDS`, the single validation site) and the
//! documented field table in the review-records reference.

use std::fs;
use std::path::PathBuf;

use super::{ApprovedReview, KNOWN_FIELDS, SUPPORTED_SCHEMA_VERSION};

fn documented_fields(text: &str, heading: &str) -> Vec<String> {
    let mut in_section = false;
    let mut in_table = false;
    let mut fields = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("### ") {
            let matched = rest
                .trim()
                .strip_prefix(heading)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '(']));
            in_section = matched;
            in_table = false;
            continue;
        }
        if line.starts_with("## ") {
            in_section = false;
            continue;
        }
        if !in_section {
            continue;
        }
        let cells: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if line.starts_with('|') && matches!(cells.first(), Some(&"Field" | &"Value")) {
            in_table = true;
            continue;
        }
        if in_table {
            if !line.starts_with('|') {
                in_table = false;
                continue;
            }
            let first = cells.first().copied().unwrap_or("").trim_matches('`');
            if !first.is_empty() && !first.chars().all(|ch| ch == '-') {
                fields.push(first.to_string());
            }
        }
    }
    fields.sort();
    fields.dedup();
    fields
}

#[test]
fn schema_docs_protected_review_stdin_fields_match_reference() {
    let approved = ApprovedReview {
        review_id: "R1".to_string(),
        reviewer: "reviewer".to_string(),
    };
    let ApprovedReview {
        review_id,
        reviewer,
    } = &approved;
    assert_eq!(review_id, "R1");
    assert_eq!(reviewer, "reviewer");

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../skills/aw-swe-schema/references/review-records.md");
    let text =
        fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    let mut expected: Vec<String> = KNOWN_FIELDS
        .iter()
        .map(|field| (*field).to_string())
        .collect();
    expected.sort();
    assert_eq!(
        documented_fields(&text, "Protected-review stdin record"),
        expected,
        "documented stdin fields must equal KNOWN_FIELDS"
    );
    assert_eq!(SUPPORTED_SCHEMA_VERSION, 1);
    assert!(
        text.contains("| `schema_version` | integer | Yes | Exactly `1`"),
        "schema_version row must pin version 1"
    );

    let missing: Vec<String> = expected
        .iter()
        .filter(|field| *field != "paths")
        .cloned()
        .collect();
    assert_ne!(
        documented_fields(&text, "Protected-review stdin record"),
        missing,
        "a fixture missing `paths` must not compare equal"
    );
}
