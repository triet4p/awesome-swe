//! Drift tests between the skills bundle/marker shapes and
//! the `aw-swe-schema` skills-marker reference. This module is
//! a child of the skills module so it can build the private
//! manifest and marker types exhaustively.

use std::fs;
use std::path::{Path, PathBuf};

use super::status::{StatusOutcome, StatusReport};
use super::{BundleManifest, Marker, MarkerFile};

fn reference_text() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../skills/aw-swe-schema/references/skills-marker.md");
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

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

fn key_set(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .expect("struct serializes to an object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

fn sorted(values: &[&str]) -> Vec<String> {
    let mut values: Vec<String> = values.iter().map(|value| (*value).to_string()).collect();
    values.sort();
    values
}

#[test]
fn schema_docs_skills_marker_shapes_match_reference() {
    let manifest = BundleManifest {
        version: "1.0.0".to_string(),
        files: vec!["aw-swe-cli/SKILL.md".to_string()],
    };
    let BundleManifest { version, files } = &manifest;
    assert_eq!(version, "1.0.0");
    assert_eq!(files.len(), 1);

    let marker_file = MarkerFile {
        path: "aw-swe-cli/SKILL.md".to_string(),
        sha256: "a".repeat(64),
    };
    let MarkerFile { path, sha256 } = &marker_file;
    assert_eq!(path, "aw-swe-cli/SKILL.md");
    assert_eq!(sha256.len(), 64);

    let marker = Marker {
        version: "1.0.0".to_string(),
        files: vec![marker_file.clone()],
    };
    let Marker { version, files } = &marker;
    assert_eq!(version, "1.0.0");
    assert_eq!(files.len(), 1);
    assert_eq!(
        key_set(&serde_json::to_value(&marker).expect("marker serializes")),
        sorted(&["files", "version"])
    );
    assert_eq!(
        key_set(&serde_json::to_value(&marker_file).expect("marker file serializes")),
        sorted(&["path", "sha256"])
    );

    let report = StatusReport {
        version: "1.0.0".to_string(),
        dest_dir: PathBuf::from("dest"),
        marker_path: PathBuf::from("dest/.aw-swe-skills.json"),
        matched: vec!["a".to_string()],
        edited: vec![],
        missing: vec![],
    };
    let StatusReport {
        version,
        dest_dir,
        marker_path,
        matched,
        edited,
        missing,
    } = &report;
    assert_eq!(version, "1.0.0");
    assert_eq!(dest_dir, Path::new("dest"));
    assert_eq!(marker_path, Path::new("dest/.aw-swe-skills.json"));
    assert_eq!(matched.len(), 1);
    assert!(edited.is_empty() && missing.is_empty());

    // Exhaustive outcome variants: a new outcome breaks this.
    let outcomes = [
        StatusOutcome::Clean(report.clone()),
        StatusOutcome::Drifted(report.clone()),
        StatusOutcome::MarkerMissing {
            marker_path: PathBuf::from("m"),
        },
        StatusOutcome::MarkerInvalid {
            marker_path: PathBuf::from("m"),
            detail: "bad".to_string(),
        },
    ];
    let names: Vec<&str> = outcomes
        .iter()
        .map(|outcome| match outcome {
            StatusOutcome::Clean(_) => "Clean(StatusReport)",
            StatusOutcome::Drifted(_) => "Drifted(StatusReport)",
            StatusOutcome::MarkerMissing { .. } => "MarkerMissing",
            StatusOutcome::MarkerInvalid { .. } => "MarkerInvalid",
        })
        .collect();
    assert_eq!(names.len(), 4);

    let text = reference_text();
    assert_eq!(
        documented_fields(&text, "BundleManifest"),
        sorted(&["files", "version"]),
        "BundleManifest fields"
    );
    assert_eq!(
        documented_fields(&text, "Marker"),
        sorted(&["files", "version"]),
        "Marker fields"
    );
    assert_eq!(
        documented_fields(&text, "MarkerFile"),
        sorted(&["path", "sha256"]),
        "MarkerFile fields"
    );
    // `dest_dir` and `marker_path` are the local filesystem
    // locations the CLI prints around the report; the
    // documented payload rows are the four below, matching the
    // parsed marker version and path lists.
    assert_eq!(
        documented_fields(&text, "StatusReport"),
        sorted(&["edited", "matched", "missing", "version"]),
        "StatusReport documented payload fields"
    );
    assert_eq!(
        documented_fields(&text, "StatusOutcome"),
        sorted(&[
            "Clean(StatusReport)",
            "Drifted(StatusReport)",
            "MarkerInvalid",
            "MarkerMissing"
        ]),
        "StatusOutcome values"
    );

    let missing = sorted(&["files"]);
    assert_ne!(
        documented_fields(&text, "Marker"),
        missing,
        "a marker fixture missing `version` must not compare equal"
    );
}
