//! Drift tests between the doctor/coverage outcomes and the
//! audit report shapes and the `aw-swe-schema` reference
//! tables. Split from the receipt drift tests so each file
//! stays within budget; see `schema_docs_tests` for the
//! receipt surfaces.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;
use swe_check::seam::change_surface::{ChangeKindCounts, ChangeSurfaceReport};

use crate::audit::{
    AuditReport, ChangeSurfaceOutcome, ChangeSurfaceUndefined, CouplingOutcome, CouplingReport,
    CouplingUndefined, EdgeGraph, FileFanout, ModuleCoupling,
};
use crate::catalog_init::{CatalogFileEntry, CatalogInitReport};
use crate::coverage::{CoverageLanguage, CoverageReport, CoverageRow, CoverageStatus};
use crate::registry::{DoctorOutcome, FixtureReplay};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn reference_text(file: &str) -> String {
    let path = repo_root()
        .join("skills/aw-swe-schema/references")
        .join(file);
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

fn documented_fields(text: &str, heading: &str) -> Vec<String> {
    let mut in_section = false;
    let mut in_table = false;
    let mut fields = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line
            .strip_prefix("### ")
            .or_else(|| line.strip_prefix("## "))
        {
            let matched = rest
                .trim()
                .strip_prefix(heading)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '(']));
            in_section = matched;
            in_table = false;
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

fn documented_row(text: &str, heading: &str, field: &str) -> String {
    let mut in_section = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("### ") {
            in_section = rest
                .trim()
                .strip_prefix(heading)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '(']));
            continue;
        }
        if line.starts_with("## ") {
            in_section = false;
            continue;
        }
        if in_section && line.starts_with(&format!("| `{field}`")) {
            return line.to_string();
        }
    }
    panic!("no documented row for `{field}` under `{heading}`")
}

fn key_set(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .expect("struct serializes to an object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

fn enum_tokens<T: Serialize>(values: &[T]) -> Vec<String> {
    values
        .iter()
        .map(
            |value| match serde_json::to_value(value).expect("enum serializes") {
                Value::String(token) => token,
                Value::Object(map) => {
                    let mut keys: Vec<String> = map.keys().cloned().collect();
                    keys.sort();
                    keys.join(",")
                }
                other => other.to_string(),
            },
        )
        .collect()
}

fn diff_error(actual: &[String], documented: &[String]) -> Option<String> {
    let actual: std::collections::BTreeSet<&str> = actual.iter().map(String::as_str).collect();
    let documented: std::collections::BTreeSet<&str> =
        documented.iter().map(String::as_str).collect();
    if actual == documented {
        return None;
    }
    let missing: Vec<&str> = actual.difference(&documented).copied().collect();
    let extra: Vec<&str> = documented.difference(&actual).copied().collect();
    Some(format!(
        "fields in code but not documented {missing:?}; documented but not in code {extra:?}"
    ))
}

fn assert_documented(actual: &[String], documented: &[String], label: &str) {
    if let Some(err) = diff_error(actual, documented) {
        panic!("{label}: {err}");
    }
}

fn sorted(values: &[&str]) -> Vec<String> {
    let mut values: Vec<String> = values.iter().map(|value| (*value).to_string()).collect();
    values.sort();
    values
}

fn keys_of<T: Serialize>(value: &T) -> Vec<String> {
    key_set(&serde_json::to_value(value).expect("value serializes"))
}

#[test]
fn schema_docs_doctor_outcomes_match_reference() {
    let replay = FixtureReplay {
        rule_id: "SUP-001".to_string(),
        verifier: "suppression".to_string(),
        red_complete: true,
        red_fired: true,
        green_complete: true,
        green_fired: false,
    };
    let FixtureReplay {
        rule_id,
        verifier,
        red_complete,
        red_fired,
        green_complete,
        green_fired,
    } = &replay;
    assert_eq!(rule_id, "SUP-001");
    assert_eq!(verifier, "suppression");
    assert!(*red_complete && *red_fired && *green_complete && !*green_fired);

    let outcome = DoctorOutcome {
        diagnostics: vec![],
        replays: vec![replay],
        lock: crate::catalog_lock::LockResult {
            status: "not_pinned".to_string(),
            expected_digest: None,
            actual_digest: None,
            snapshot_source: "directory".to_string(),
        },
        exit_code: 0,
    };
    let DoctorOutcome {
        diagnostics,
        replays,
        lock,
        exit_code,
    } = &outcome;
    assert!(diagnostics.is_empty());
    assert_eq!(replays.len(), 1);
    assert_eq!(lock.status, "not_pinned");
    assert_eq!(*exit_code, 0);

    let row = CoverageRow {
        language: CoverageLanguage::Python,
        rule_id: "SUP-001".to_string(),
        verifier: "suppression".to_string(),
        status: CoverageStatus::Covered,
        requested: vec!["src".to_string()],
        covered: vec!["src".to_string()],
        gaps: vec![],
    };
    let CoverageRow {
        language,
        rule_id,
        verifier,
        status,
        requested,
        covered,
        gaps,
    } = &row;
    assert_eq!(*language, CoverageLanguage::Python);
    assert_eq!(rule_id, "SUP-001");
    assert_eq!(verifier, "suppression");
    assert_eq!(*status, CoverageStatus::Covered);
    assert_eq!(requested.len(), 1);
    assert_eq!(covered.len(), 1);
    assert!(gaps.is_empty());
    let languages = [
        CoverageLanguage::Python,
        CoverageLanguage::Rust,
        CoverageLanguage::Java,
        CoverageLanguage::Cpp,
    ];
    let _ = languages
        .iter()
        .map(|language| match language {
            CoverageLanguage::Python => "python",
            CoverageLanguage::Rust => "rust",
            CoverageLanguage::Java => "java",
            CoverageLanguage::Cpp => "cpp",
        })
        .collect::<Vec<_>>();
    let statuses = [CoverageStatus::Covered, CoverageStatus::Gap];

    let coverage = CoverageReport {
        base: Some("a".repeat(40)),
        head: Some("b".repeat(40)),
        rows: vec![row.clone()],
        diagnostics: vec![],
        exit_code: 0,
    };
    let CoverageReport {
        base,
        head,
        rows,
        diagnostics,
        exit_code,
    } = &coverage;
    assert_eq!(base.as_deref().map(str::len), Some(40));
    assert_eq!(head.as_deref().map(str::len), Some(40));
    assert_eq!(rows.len(), 1);
    assert!(diagnostics.is_empty());
    assert_eq!(*exit_code, 0);

    let text = reference_text("doctor-counters.md");
    assert_documented(
        &keys_of(&outcome),
        &documented_fields(&text, "DoctorOutcome"),
        "DoctorOutcome",
    );
    assert_documented(
        &keys_of(&outcome.replays[0]),
        &documented_fields(&text, "FixtureReplay"),
        "FixtureReplay",
    );
    assert_documented(
        &keys_of(&coverage),
        &documented_fields(&text, "CoverageReport"),
        "CoverageReport",
    );
    assert_documented(
        &keys_of(&row),
        &documented_fields(&text, "CoverageRow"),
        "CoverageRow",
    );
    let language_row = documented_row(&text, "CoverageRow", "language");
    for token in enum_tokens(&languages) {
        assert!(
            language_row.contains(&format!("`{token}`")),
            "{language_row}"
        );
    }
    let status_row = documented_row(&text, "CoverageRow", "status");
    for token in enum_tokens(&statuses) {
        assert!(status_row.contains(&format!("`{token}`")), "{status_row}");
    }
}

#[test]
fn schema_docs_audit_report_matches_reference() {
    let observed = CouplingReport {
        graph: EdgeGraph::Python,
        modules: vec![ModuleCoupling {
            boundary: "app".to_string(),
            ca: 1,
            ce: 2,
            fan_in: 1,
            instability: Some(0.5),
        }],
        histogram: BTreeMap::from([(1usize, 3usize)]),
        top: vec![FileFanout {
            file: "src/a.py".to_string(),
            fan_out: 4,
        }],
    };
    let CouplingReport {
        graph,
        modules,
        histogram,
        top,
    } = &observed;
    assert_eq!(*graph, EdgeGraph::Python);
    assert_eq!(modules.len(), 1);
    assert_eq!(histogram.get(&1), Some(&3));
    assert_eq!(top.len(), 1);
    let ModuleCoupling {
        boundary,
        ca,
        ce,
        fan_in,
        instability,
    } = &modules[0];
    assert_eq!(boundary, "app");
    assert_eq!((*ca, *ce, *fan_in), (1, 2, 1));
    assert_eq!(*instability, Some(0.5));
    let FileFanout { file, fan_out } = &top[0];
    assert_eq!(file, "src/a.py");
    assert_eq!(*fan_out, 4);

    let undefined = CouplingUndefined::UnclassifiedNode {
        graph: EdgeGraph::Cargo,
        node: "n".to_string(),
        reason: "why".to_string(),
    };
    let undefined_kinds = [
        CouplingUndefined::MissingBoundary {
            graph: EdgeGraph::Python,
        },
        CouplingUndefined::PartialGraph {
            graph: EdgeGraph::Python,
        },
        CouplingUndefined::UnclassifiedNode {
            graph: EdgeGraph::Cargo,
            node: "n".to_string(),
            reason: "r".to_string(),
        },
        CouplingUndefined::UndeclaredBoundary {
            graph: EdgeGraph::Cargo,
            node: "n".to_string(),
            boundary: "b".to_string(),
        },
        CouplingUndefined::EdgeEndpointNotIndexed {
            graph: EdgeGraph::Cargo,
            node: "n".to_string(),
        },
        CouplingUndefined::InvalidInput {
            graph: EdgeGraph::Cargo,
            reason: "r".to_string(),
        },
    ];
    let graph_of = |value: &CouplingUndefined| match value {
        CouplingUndefined::MissingBoundary { graph } => *graph,
        CouplingUndefined::PartialGraph { graph } => *graph,
        CouplingUndefined::UnclassifiedNode { graph, .. } => *graph,
        CouplingUndefined::UndeclaredBoundary { graph, .. } => *graph,
        CouplingUndefined::EdgeEndpointNotIndexed { graph, .. } => *graph,
        CouplingUndefined::InvalidInput { graph, .. } => *graph,
    };
    for kind in &undefined_kinds {
        assert!(matches!(
            graph_of(kind),
            EdgeGraph::Python | EdgeGraph::Cargo
        ));
    }
    let _ = &undefined;

    let counts = ChangeKindCounts {
        added: 1,
        deleted: 0,
        modified: 2,
        renamed: 0,
        copied: 0,
        type_changed: 0,
    };
    let ChangeKindCounts {
        added,
        deleted,
        modified,
        renamed,
        copied,
        type_changed,
    } = counts;
    assert_eq!(
        (added, deleted, modified, renamed, copied, type_changed),
        (1, 0, 2, 0, 0, 0)
    );

    let surface = ChangeSurfaceReport {
        uc: "uc-1".to_string(),
        touched_paths: vec!["src/a.py".to_string()],
        touched_count: 1,
        entry_count: 1,
        by_kind: counts,
        inside_seam: 1,
        denied: 0,
        outside_seam: 0,
        excluded: 0,
    };
    let ChangeSurfaceReport {
        uc,
        touched_paths,
        touched_count,
        entry_count,
        by_kind: _,
        inside_seam,
        denied,
        outside_seam,
        excluded,
    } = &surface;
    assert_eq!(uc, "uc-1");
    assert_eq!(touched_paths.len(), 1);
    assert_eq!(*touched_count, 1);
    assert_eq!(*entry_count, 1);
    assert_eq!(
        (*inside_seam, *denied, *outside_seam, *excluded),
        (1, 0, 0, 0)
    );

    let surface_undefined = [
        ChangeSurfaceUndefined::MissingUc,
        ChangeSurfaceUndefined::MissingSeam {
            uc: "uc-1".to_string(),
        },
        ChangeSurfaceUndefined::SeamUcMismatch {
            uc: "uc-1".to_string(),
            seam_uc: "uc-2".to_string(),
        },
        ChangeSurfaceUndefined::InvalidSeam {
            uc: "uc-1".to_string(),
            reason: "r".to_string(),
        },
        ChangeSurfaceUndefined::UnresolvedDiff {
            uc: "uc-1".to_string(),
        },
        ChangeSurfaceUndefined::InvalidInput {
            uc: "uc-1".to_string(),
            reason: "r".to_string(),
        },
    ];
    let surface_kind_names: Vec<&str> = surface_undefined
        .iter()
        .map(|value| match value {
            ChangeSurfaceUndefined::MissingUc => "MissingUc",
            ChangeSurfaceUndefined::MissingSeam { .. } => "MissingSeam",
            ChangeSurfaceUndefined::SeamUcMismatch { .. } => "SeamUcMismatch",
            ChangeSurfaceUndefined::InvalidSeam { .. } => "InvalidSeam",
            ChangeSurfaceUndefined::UnresolvedDiff { .. } => "UnresolvedDiff",
            ChangeSurfaceUndefined::InvalidInput { .. } => "InvalidInput",
        })
        .collect();

    let report = AuditReport {
        base_oid: "a".repeat(40),
        head_oid: "b".repeat(40),
        coupling: vec![
            CouplingOutcome::Observed(observed),
            CouplingOutcome::Undefined(undefined),
        ],
        change_surface: ChangeSurfaceOutcome::Observed(surface),
    };
    let AuditReport {
        base_oid,
        head_oid,
        coupling,
        change_surface,
    } = &report;
    assert_eq!(base_oid.len(), 40);
    assert_eq!(head_oid.len(), 40);
    assert_eq!(coupling.len(), 2);
    assert!(matches!(change_surface, ChangeSurfaceOutcome::Observed(_)));

    let text = reference_text("audit-report.md");
    // The JSON envelope renames `base_oid`/`head_oid` to
    // `base`/`head` and adds the constant `report_only`; the
    // serialized envelope itself is asserted through the CLI
    // renderer in `swe-cli`. The documented sets below pin the
    // names the renderer must keep producing.
    assert_documented(
        &sorted(&["base", "change_surface", "coupling", "head", "report_only"]),
        &documented_fields(&text, "AuditReport (JSON envelope)"),
        "AuditReport envelope",
    );
    assert_documented(
        &sorted(&["graph", "histogram", "modules", "state", "top"]),
        &documented_fields(&text, "CouplingOutcome (observed)"),
        "CouplingOutcome observed (graph/modules/histogram/top are CouplingReport fields)",
    );
    assert_documented(
        &sorted(&["boundary", "ca", "ce", "fan_in", "instability"]),
        &documented_fields(&text, "ModuleCoupling"),
        "ModuleCoupling",
    );
    assert_documented(
        &sorted(&["fan_out", "file"]),
        &documented_fields(&text, "FileFanout"),
        "FileFanout",
    );
    assert_documented(
        &sorted(&["graph", "reason", "state"]),
        &documented_fields(&text, "CouplingOutcome (undefined)"),
        "CouplingOutcome undefined",
    );
    assert_documented(
        &sorted(&[
            "by_kind",
            "denied",
            "entry_count",
            "excluded",
            "inside_seam",
            "outside_seam",
            "state",
            "touched_count",
            "touched_paths",
            "uc",
        ]),
        &documented_fields(&text, "ChangeSurfaceOutcome (observed)"),
        "ChangeSurfaceOutcome observed (report fields plus state)",
    );
    assert_documented(
        &sorted(&[
            "added",
            "copied",
            "deleted",
            "modified",
            "renamed",
            "type_changed",
        ]),
        &documented_fields(&text, "ChangeKindCounts"),
        "ChangeKindCounts",
    );
    assert_documented(
        &sorted(&["reason", "state"]),
        &documented_fields(&text, "ChangeSurfaceOutcome (undefined)"),
        "ChangeSurfaceOutcome undefined",
    );
    for name in [
        "MissingBoundary",
        "PartialGraph",
        "UnclassifiedNode",
        "UndeclaredBoundary",
        "EdgeEndpointNotIndexed",
        "InvalidInput",
    ] {
        assert!(
            text.contains(&format!("`{name}`")),
            "coupling kind {name} documented"
        );
    }
    for name in surface_kind_names {
        assert!(
            text.contains(&format!("`{name}`")),
            "surface kind {name} documented"
        );
    }
}

#[test]
fn schema_docs_catalog_init_report_matches_reference() {
    let entry = CatalogFileEntry {
        id: "HYG-001".to_string(),
        path: PathBuf::from("repo/rules/HYG-001.toml"),
    };
    let CatalogFileEntry { id, path } = &entry;
    assert_eq!(id, "HYG-001");
    assert_eq!(path, &PathBuf::from("repo/rules/HYG-001.toml"));

    let report = CatalogInitReport {
        root: PathBuf::from("repo"),
        version: "1.0.1".to_string(),
        written: vec![entry.clone()],
        unchanged: Vec::new(),
        conflicts: Vec::new(),
        lock: None,
        lock_conflict: false,
    };
    let CatalogInitReport {
        root,
        version,
        written,
        unchanged,
        conflicts,
        lock,
        lock_conflict,
    } = &report;
    assert_eq!(root, &PathBuf::from("repo"));
    assert_eq!(version, "1.0.1");
    assert_eq!(written.len(), 1);
    assert!(unchanged.is_empty() && conflicts.is_empty());
    assert!(lock.is_none() && !lock_conflict);
    assert!(!report.has_conflicts());

    let text = reference_text("catalog-report.md");
    assert_documented(
        &keys_of(&report),
        &documented_fields(&text, "CatalogInitReport"),
        "CatalogInitReport",
    );
    assert_documented(
        &keys_of(&entry),
        &documented_fields(&text, "CatalogFileEntry"),
        "CatalogFileEntry",
    );
}
