//! Drift tests between the model report shapes (seam,
//! doctor counters input, check report) and the
//! `aw-swe-schema` reference tables. Literals are exhaustive
//! and serialized key sets must equal the documented sets.

use std::fs;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;

use crate::counters::{Evaluation, EvaluationOutcome, RuleCounters};
use crate::seam::{DerivedFrom, Seam};
use crate::{Finding, GateResult, LockSection, Report, Run, RunStatus, Verdict};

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

#[test]
fn schema_docs_seam_matches_reference() {
    let seam = Seam {
        uc: "uc-1".to_string(),
        allow: vec!["src/**".to_string()],
        deny: vec!["src/gen/**".to_string()],
        exclude: vec!["src/gen/x.rs".to_string()],
        derived_from: Some(DerivedFrom {
            base: "a".repeat(40),
            head: "b".repeat(40),
        }),
    };
    let Seam {
        uc,
        allow,
        deny,
        exclude,
        derived_from,
    } = &seam;
    let DerivedFrom { base, head } = derived_from.as_ref().expect("derived_from set");
    assert_eq!(uc, "uc-1");
    assert_eq!(allow.len(), 1);
    assert_eq!(deny.len(), 1);
    assert_eq!(exclude.len(), 1);
    assert_eq!(base.len(), 40);
    assert_eq!(head.len(), 40);

    let text = reference_text("seam.md");
    assert_documented(
        &key_set(&serde_json::to_value(&seam).expect("seam serializes")),
        &documented_fields(&text, "Seam"),
        "Seam",
    );
    assert_documented(
        &key_set(
            &serde_json::to_value(seam.derived_from.as_ref().expect("derived_from set"))
                .expect("derived_from serializes"),
        ),
        &documented_fields(&text, "DerivedFrom"),
        "DerivedFrom",
    );
}

#[test]
fn schema_docs_evaluation_and_counters_match_reference() {
    fn counters() -> RuleCounters {
        RuleCounters {
            rule_id: "SUP-001".to_string(),
            project: "example".to_string(),
            rule_version: "1".to_string(),
            applicable: 1,
            executed: 1,
            fired: 0,
            suppressed: Some(0),
            fixed: Some(0),
            false_pos: Some(0),
            baseline: Some(0),
        }
    }
    let outcomes = [
        EvaluationOutcome::NotApplicable,
        EvaluationOutcome::Incomplete,
        EvaluationOutcome::Completed { fired: 3 },
    ];
    // Exhaustive variant match: a new outcome breaks this.
    let _forms: Vec<String> = outcomes
        .iter()
        .map(|outcome| match outcome {
            EvaluationOutcome::NotApplicable => "not_applicable".to_string(),
            EvaluationOutcome::Incomplete => "incomplete".to_string(),
            EvaluationOutcome::Completed { fired } => format!("completed:{fired}"),
        })
        .collect();
    let evaluation = Evaluation {
        rule_id: "SUP-001".to_string(),
        project: "example".to_string(),
        rule_version: "1".to_string(),
        outcome: EvaluationOutcome::Completed { fired: 3 },
    };
    let Evaluation {
        rule_id,
        project,
        rule_version,
        outcome: _,
    } = &evaluation;
    assert_eq!(rule_id, "SUP-001");
    assert_eq!(project, "example");
    assert_eq!(rule_version, "1");

    let text = reference_text("doctor-counters.md");
    assert_documented(
        &key_set(&serde_json::to_value(&evaluation).expect("evaluation serializes")),
        &documented_fields(&text, "Evaluation"),
        "Evaluation",
    );
    assert_documented(
        &enum_tokens(&outcomes),
        &documented_fields(&text, "EvaluationOutcome"),
        "EvaluationOutcome values",
    );
    assert_documented(
        &key_set(&serde_json::to_value(counters()).expect("counters serialize")),
        &documented_fields(&text, "RuleCounters"),
        "RuleCounters",
    );
}

#[test]
fn schema_docs_check_report_matches_reference() {
    let finding = Finding {
        rule_id: "SUP-001".to_string(),
        severity: "error".to_string(),
        path: "src/a.py".to_string(),
        line: 3,
        column: 5,
        message: "bad".to_string(),
    };
    let Finding {
        rule_id,
        severity,
        path,
        line,
        column,
        message,
    } = &finding;
    assert_eq!(rule_id, "SUP-001");
    assert_eq!(severity, "error");
    assert_eq!(path, "src/a.py");
    assert_eq!((*line, *column), (3, 5));
    assert_eq!(message, "bad");

    let run = Run {
        tool: "ruff".to_string(),
        required: true,
        status: RunStatus::Completed,
        rules: vec!["SUP-001".to_string()],
        targets: vec!["src/a.py".to_string()],
        requested: vec!["src".to_string()],
        unsupported: vec!["src/b.py".to_string()],
        version: Some("0.11.0".to_string()),
        native_exit: Some(0),
        reason: Some("done".to_string()),
    };
    let Run {
        tool,
        required,
        status,
        rules,
        targets,
        requested,
        unsupported,
        version,
        native_exit,
        reason,
    } = &run;
    assert_eq!(tool, "ruff");
    assert!(*required);
    assert_eq!(*status, RunStatus::Completed);
    assert_eq!(rules.len(), 1);
    assert_eq!(targets.len(), 1);
    assert_eq!(requested.len(), 1);
    assert_eq!(unsupported.len(), 1);
    assert_eq!(version.as_deref(), Some("0.11.0"));
    assert_eq!(*native_exit, Some(0));
    assert_eq!(reason.as_deref(), Some("done"));

    let statuses = [
        RunStatus::Completed,
        RunStatus::MissingTool,
        RunStatus::VersionMismatch,
        RunStatus::Failed,
    ];
    let report = Report::new(
        Some("a".repeat(40)),
        Some("b".repeat(40)),
        vec![finding.clone()],
        vec![run.clone()],
        Some("why".to_string()),
    );
    let Report {
        base,
        head,
        verdict,
        findings,
        runs,
        reason,
        lock,
        gates,
    } = &report;
    assert!(lock.is_none(), "legacy report carries no lock section");
    assert!(gates.is_none(), "legacy report carries no gates section");
    assert_eq!(base.as_deref().map(str::len), Some(40));
    assert_eq!(head.as_deref().map(str::len), Some(40));
    let _ = verdict;
    assert_eq!(findings.len(), 1);
    assert_eq!(runs.len(), 1);
    assert_eq!(reason.as_deref(), Some("why"));

    // Exhaustive verdict codes: a new verdict breaks this match.
    let verdict_codes: Vec<String> = [Verdict::Pass, Verdict::Blocked, Verdict::Incomplete]
        .iter()
        .map(|verdict| match verdict {
            Verdict::Pass => verdict.code().to_string(),
            Verdict::Blocked => verdict.code().to_string(),
            Verdict::Incomplete => verdict.code().to_string(),
        })
        .collect();
    assert_eq!(verdict_codes, ["0", "1", "2"]);

    let text = reference_text("check-report.md");
    assert_documented(
        &key_set(&serde_json::to_value(&finding).expect("finding serializes")),
        &documented_fields(&text, "Finding"),
        "Finding",
    );
    assert_documented(
        &key_set(&serde_json::to_value(&run).expect("run serializes")),
        &documented_fields(&text, "Run"),
        "Run",
    );
    assert_documented(
        &enum_tokens(&statuses),
        &documented_fields(&text, "RunStatus"),
        "RunStatus values",
    );
    // `counters` is not a model field: the CLI merges it into
    // the serialized report (asserted again through the CLI
    // renderer in `swe-cli`). `lock`/`gates` are model fields
    // omitted on this legacy report (pinned below with both
    // sections attached). Documented set minus those three keys
    // must equal this report's serialized keys.
    let mut documented = documented_fields(&text, "Report");
    let counters_row = documented_row(&text, "Report", "counters");
    assert!(
        counters_row.contains("Not a model field"),
        "counters row must keep documenting the merge: {counters_row}"
    );
    documented.retain(|field| field != "counters" && field != "lock" && field != "gates");
    assert_documented(
        &key_set(&serde_json::to_value(&report).expect("report serializes")),
        &documented,
        "Report (model keys)",
    );
    let verdict_row = documented_row(&text, "Report", "verdict");
    for token in ["0", "1", "2"] {
        assert!(verdict_row.contains(&format!("`{token}`")), "{verdict_row}");
    }

    // LockSection and GateResult: exhaustive literals whose
    // serialized key sets must equal the documented tables. A
    // field added, renamed, or dropped in the reference breaks
    // this comparison naming the field.
    let lock = LockSection {
        status: "matched".to_string(),
        catalog_expected: Some("a".repeat(64)),
        catalog_actual: Some("a".repeat(64)),
        ruff_expected: Some("0.11.13".to_string()),
        ruff_observed: Some("0.11.13".to_string()),
    };
    let LockSection {
        status: lock_status,
        catalog_expected,
        catalog_actual,
        ruff_expected,
        ruff_observed,
    } = &lock;
    assert_eq!(lock_status, "matched");
    assert_eq!(catalog_expected.as_deref().map(str::len), Some(64));
    assert_eq!(catalog_actual.as_deref().map(str::len), Some(64));
    assert_eq!(ruff_expected.as_deref(), Some("0.11.13"));
    assert_eq!(ruff_observed.as_deref(), Some("0.11.13"));

    let gate = GateResult {
        id: "lint".to_string(),
        status: "pass".to_string(),
        exit: Some(0),
        reason_code: "ok".to_string(),
        output_sha256: Some("b".repeat(64)),
        output_truncated: false,
        duration_ms: 3,
    };
    let GateResult {
        id: gate_id,
        status: gate_status,
        exit,
        reason_code,
        output_sha256,
        output_truncated,
        duration_ms,
    } = &gate;
    assert_eq!(gate_id, "lint");
    assert_eq!(gate_status, "pass");
    assert_eq!(*exit, Some(0));
    assert_eq!(reason_code, "ok");
    assert_eq!(output_sha256.as_deref().map(str::len), Some(64));
    assert!(!output_truncated);
    assert_eq!(*duration_ms, 3);

    assert_documented(
        &key_set(&serde_json::to_value(&lock).expect("lock serializes")),
        &documented_fields(&text, "LockSection"),
        "LockSection",
    );
    assert_documented(
        &key_set(&serde_json::to_value(&gate).expect("gate serializes")),
        &documented_fields(&text, "GateResult"),
        "GateResult",
    );

    // The documented Report set includes `lock`/`gates`; a
    // legacy report omits both keys, and attaching both sections
    // must reproduce exactly the documented set (minus the
    // CLI-merged `counters` key).
    let legacy_keys = key_set(&serde_json::to_value(&report).expect("report serializes"));
    assert!(
        !legacy_keys
            .iter()
            .any(|key| key == "lock" || key == "gates"),
        "legacy report omits lock/gates: {legacy_keys:?}"
    );
    let full = report.clone().with_lock(lock).with_gates(vec![gate]);
    let mut documented_full = documented_fields(&text, "Report");
    documented_full.retain(|field| field != "counters");
    assert_documented(
        &key_set(&serde_json::to_value(&full).expect("full report serializes")),
        &documented_full,
        "Report (model keys with lock+gates)",
    );
    let lock_row = documented_row(&text, "Report", "lock");
    assert!(lock_row.contains("aw-swe-lock.md"), "{lock_row}");
    let gates_row = documented_row(&text, "Report", "gates");
    assert!(gates_row.contains("gates-manifest.md"), "{gates_row}");
    let status_row = documented_row(&text, "LockSection", "status");
    for token in ["matched", "mismatch", "invalid"] {
        assert!(status_row.contains(&format!("`{token}`")), "{status_row}");
    }
    let gate_status_row = documented_row(&text, "GateResult", "status");
    for token in ["pass", "failed", "incomplete"] {
        assert!(
            gate_status_row.contains(&format!("`{token}`")),
            "{gate_status_row}"
        );
    }
}

#[test]
fn schema_docs_negative_fixture_is_caught() {
    let actual = sorted(&["base", "head", "verdict"]);
    let err = diff_error(&actual, &sorted(&["base", "head"])).expect("missing field must fail");
    assert!(err.contains("verdict"), "{err}");
    let err = diff_error(&actual, &sorted(&["base", "bogus", "head", "verdict"]))
        .expect("extra field must fail");
    assert!(err.contains("bogus"), "{err}");
    let err = diff_error(
        &sorted(&["completed", "failed"]),
        &sorted(&["completed", "missing-tool"]),
    )
    .expect("wrong enum token must fail");
    assert!(err.contains("failed"), "{err}");
    assert_ne!(
        Verdict::Blocked.code(),
        2,
        "wrong verdict code must be caught"
    );
}
