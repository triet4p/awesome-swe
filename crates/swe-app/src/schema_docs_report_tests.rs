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

    // The structured doctor lock result, fully populated: its
    // serialized keys must equal the Lock result table, and the
    // mismatch/invalid diagnostic codes must stay documented.
    let full_lock = crate::catalog_lock::LockResult {
        status: "matched".to_string(),
        expected_digest: Some("a".repeat(64)),
        actual_digest: Some("a".repeat(64)),
        snapshot_source: "directory".to_string(),
    };
    let crate::catalog_lock::LockResult {
        status: lock_status,
        expected_digest,
        actual_digest,
        snapshot_source,
    } = &full_lock;
    assert_eq!(lock_status, "matched");
    assert_eq!(expected_digest.as_deref().map(str::len), Some(64));
    assert_eq!(actual_digest.as_deref().map(str::len), Some(64));
    assert_eq!(snapshot_source, "directory");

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
        &keys_of(&full_lock),
        &documented_fields(&text, "Lock result"),
        "LockResult",
    );
    for code in ["lock-mismatch", "lock-invalid"] {
        assert!(text.contains(&format!("`{code}`")), "{code} documented");
    }
    let lock_status_row = documented_row(&text, "Lock result", "status");
    for token in ["matched", "mismatch", "not_pinned", "invalid"] {
        assert!(
            lock_status_row.contains(&format!("`{token}`")),
            "{lock_status_row}"
        );
    }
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

    let lock_entry = crate::catalog_lock::CatalogLockEntry {
        path: PathBuf::from("repo/aw-swe.lock"),
        digest: "a".repeat(64),
    };
    let crate::catalog_lock::CatalogLockEntry {
        path: lock_path,
        digest: lock_digest,
    } = &lock_entry;
    assert_eq!(lock_path, &PathBuf::from("repo/aw-swe.lock"));
    assert_eq!(lock_digest.len(), 64);

    let report = CatalogInitReport {
        root: PathBuf::from("repo"),
        version: "1.0.1".to_string(),
        written: vec![entry.clone()],
        unchanged: Vec::new(),
        conflicts: Vec::new(),
        lock: Some(lock_entry.clone()),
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
    assert!(lock.is_some() && !lock_conflict);
    assert!(!report.has_conflicts());
    // A conflict run (lock None) serializes without the lock key.
    let mut without_lock = report.clone();
    without_lock.lock = None;
    without_lock.lock_conflict = true;
    assert!(
        !keys_of(&without_lock).iter().any(|key| key == "lock"),
        "lock key absent when not updated"
    );
    assert!(without_lock.has_conflicts());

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
    assert_documented(
        &keys_of(&lock_entry),
        &documented_fields(&text, "CatalogLockEntry"),
        "CatalogLockEntry",
    );
}

#[test]
fn schema_docs_aw_swe_lock_matches_reference() {
    // The `aw-swe.lock` TOML field tables pinned against the
    // exact field sets the renderer/parser use. Deleting a
    // documented field row fails here naming that field.
    let text = reference_text("aw-swe-lock.md");
    assert_documented(
        &sorted(&["aw_swe", "catalog", "schema", "tools"]),
        &documented_fields(&text, "Lock file"),
        "aw-swe.lock top level",
    );
    assert_documented(
        &sorted(&["digest", "files"]),
        &documented_fields(&text, "Catalog section"),
        "aw-swe.lock [catalog]",
    );
    assert_documented(
        &sorted(&["version"]),
        &documented_fields(&text, "Ruff tool section"),
        "aw-swe.lock [tools.ruff]",
    );
    // The real catalog-init fixture lock the reference shows must parse,
    // and the documented digest framing must stay the
    // production framing (empty-inventory known vector).
    let example = "schema = 1\naw_swe = \"1.0.3\"\n\n[catalog]\n\
digest = \"a6104ef612aaddb4caf7f12852be647f7c7588ea403f4b048244404c1827765a\"\n\
files = 15\n\n[tools.ruff]\nversion = \"0.11.13\"\n";
    let parsed = crate::catalog_lock::parse_lock(example).expect("example lock parses");
    assert_eq!(
        parsed.catalog_digest.as_deref(),
        Some("a6104ef612aaddb4caf7f12852be647f7c7588ea403f4b048244404c1827765a")
    );
    assert_eq!(parsed.ruff_version.as_deref(), Some("0.11.13"));
    assert_eq!(
        crate::catalog_lock::digest(&[]),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        crate::catalog_lock::render(
            "1.0.3",
            "a6104ef612aaddb4caf7f12852be647f7c7588ea403f4b048244404c1827765a",
            15,
        ),
        example
    );
    for token in ["matched", "mismatch", "invalid", "not_pinned"] {
        assert!(text.contains(&format!("`{token}`")), "{token} documented");
    }
}

#[test]
fn schema_docs_gates_manifest_matches_reference() {
    // `gates.toml` field tables pinned against the exact field
    // sets the manifest parser accepts/rejects; the worked
    // example must parse with the documented defaults.
    let text = reference_text("gates-manifest.md");
    assert_documented(
        &sorted(&["gates", "schema"]),
        &documented_fields(&text, "Manifest"),
        "gates.toml top level",
    );
    assert_documented(
        &sorted(&["argv", "env", "expect_exit", "id", "timeout_secs"]),
        &documented_fields(&text, "Gate entry"),
        "gates.toml [[gates]] entry",
    );
    let example = "schema = 1\n\n[[gates]]\nid = \"lint\"\n\
argv = [\"ruff\", \"check\", \".\"]\ntimeout_secs = 120\nexpect_exit = [0]\n\n\
[[gates]]\nid = \"stub\"\nargv = [\"python\", \"-c\", \"x\"]\ntimeout_secs = 30\n";
    let defs = crate::gates::parse_manifest(example).expect("example manifest parses");
    assert_eq!(defs.len(), 2);
    assert_eq!(defs[0].id, "lint");
    assert_eq!(defs[0].timeout_secs, 120);
    assert_eq!(defs[0].expect_exit, vec![0]);
    assert_eq!(defs[1].timeout_secs, 30);
    assert_eq!(defs[1].expect_exit, vec![0], "expect_exit defaults to [0]");
    assert!(defs[1].env.is_empty(), "env defaults to empty");
    // Documented defaults/caps and classification tokens stay put.
    for token in [
        "300",
        "600",
        "64 KiB",
        "missing_binary",
        "spawn_failed",
        "timeout",
        "unclassified_exit",
        "pin_mismatch",
        "invalid_argv0",
        "snapshot_failed",
        "exit_failed",
    ] {
        assert!(text.contains(token), "{token} documented");
    }
}
