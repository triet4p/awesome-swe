//! Drift tests between the receipt/record/report shapes and
//! the `aw-swe-schema` reference tables. Literals are
//! exhaustive and serialized key sets must equal the
//! documented sets; version constants are pinned to the exact
//! strings the references publish.

use std::fs;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;

use crate::receipt::bindings::{
    EVIDENCE_SCHEMA, EvidenceRecord, REVIEW_SCHEMA, ReportPointer, ReviewRecord,
};
use crate::receipt::types::{
    CONTEXT_SCHEMA, Context, Entry, Finding as VerifyFinding, RECEIPT_SCHEMA, Receipt,
    RequiredEvidence, ScopeRef, ScopeRefRecord, VerifyReport, View,
};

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
fn schema_docs_receipt_context_matches_reference() {
    let context = Context {
        version: CONTEXT_SCHEMA.to_string(),
        work_id: "W1".to_string(),
        attempt_id: "1".to_string(),
        repo_id: "triet4p/awesome-swe".to_string(),
        base_oid: "a".repeat(40),
        target_ref: "main".to_string(),
        expected_head_oid: Some("b".repeat(40)),
        scope: ScopeRef {
            task: "R9.S1.T06".to_string(),
            oid: "c".repeat(40),
        },
        foreign_paths: vec!["docs/x.md".to_string()],
        view: Some(View::Worktree),
        criteria: vec!["C1".to_string()],
        required_evidence: vec![RequiredEvidence {
            criterion_id: "C1".to_string(),
            check: "cargo test".to_string(),
        }],
        reviewer_id: Some("reviewer".to_string()),
        assessment_id: Some("A1".to_string()),
        operator_id: Some("operator".to_string()),
        checkpoint_partitions: vec![vec!["src/a.rs".to_string()]],
        expected_tip_oid: Some("d".repeat(40)),
        expected_review_digest: Some("e".repeat(64)),
        protected_required: true,
        protected_report_sha256: Some("f".repeat(64)),
    };
    let Context {
        version,
        work_id,
        attempt_id,
        repo_id,
        base_oid,
        target_ref,
        expected_head_oid,
        scope,
        foreign_paths,
        view,
        criteria,
        required_evidence,
        reviewer_id,
        assessment_id,
        operator_id,
        checkpoint_partitions,
        expected_tip_oid,
        expected_review_digest,
        protected_required,
        protected_report_sha256,
    } = &context;
    assert_eq!(version, "aw-swe-receipt-context-v1");
    assert_eq!(work_id, "W1");
    assert_eq!(attempt_id, "1");
    assert_eq!(repo_id, "triet4p/awesome-swe");
    assert_eq!(base_oid.len(), 40);
    assert_eq!(target_ref, "main");
    assert_eq!(expected_head_oid.as_deref().map(str::len), Some(40));
    assert_eq!(scope.task, "R9.S1.T06");
    assert_eq!(scope.oid.len(), 40);
    assert_eq!(foreign_paths.len(), 1);
    assert_eq!(*view, Some(View::Worktree));
    assert_eq!(criteria.len(), 1);
    assert_eq!(required_evidence[0].criterion_id, "C1");
    assert_eq!(required_evidence[0].check, "cargo test");
    assert_eq!(reviewer_id.as_deref(), Some("reviewer"));
    assert_eq!(assessment_id.as_deref(), Some("A1"));
    assert_eq!(operator_id.as_deref(), Some("operator"));
    assert_eq!(checkpoint_partitions.len(), 1);
    assert_eq!(expected_tip_oid.as_deref().map(str::len), Some(40));
    assert_eq!(expected_review_digest.as_deref().map(str::len), Some(64));
    assert!(*protected_required);
    assert_eq!(protected_report_sha256.as_deref().map(str::len), Some(64));
    let ScopeRef { task, oid } = &context.scope;
    assert_eq!(task, "R9.S1.T06");
    assert_eq!(oid.len(), 40);
    let RequiredEvidence {
        criterion_id,
        check,
    } = &context.required_evidence[0];
    assert_eq!(criterion_id, "C1");
    assert_eq!(check, "cargo test");

    let views = [View::Worktree, View::Index, View::Head];
    let text = reference_text("receipt-context.md");
    assert_eq!(CONTEXT_SCHEMA, "aw-swe-receipt-context-v1");
    assert!(text.contains("`aw-swe-receipt-context-v1`"));
    assert_documented(
        &keys_of(&context),
        &documented_fields(&text, "Context"),
        "Context",
    );
    assert_documented(
        &keys_of(&context.scope),
        &documented_fields(&text, "ScopeRef"),
        "ScopeRef",
    );
    assert_documented(
        &keys_of(&context.required_evidence[0]),
        &documented_fields(&text, "RequiredEvidence"),
        "RequiredEvidence",
    );
    assert_documented(
        &enum_tokens(&views),
        &documented_fields(&text, "View"),
        "View values",
    );
}

#[test]
fn schema_docs_receipt_and_verify_report_match_reference() {
    let entry = Entry {
        path: "src/a.rs".to_string(),
        status: "M".to_string(),
        base_mode: Some("100644".to_string()),
        base_sha256: Some("a".repeat(64)),
        mode: Some("100644".to_string()),
        sha256: Some("b".repeat(64)),
        allowed: true,
        forbidden: true,
    };
    let Entry {
        path,
        status,
        base_mode,
        base_sha256,
        mode,
        sha256,
        allowed,
        forbidden,
    } = &entry;
    assert_eq!(path, "src/a.rs");
    assert_eq!(status, "M");
    assert_eq!(base_mode.as_deref(), Some("100644"));
    assert_eq!(base_sha256.as_deref().map(str::len), Some(64));
    assert_eq!(mode.as_deref(), Some("100644"));
    assert_eq!(sha256.as_deref().map(str::len), Some(64));
    assert!(*allowed && *forbidden);

    let receipt = Receipt {
        schema: RECEIPT_SCHEMA.to_string(),
        kind: "receipt".to_string(),
        view: View::Head,
        work_id: "W1".to_string(),
        attempt_id: "1".to_string(),
        repo_id: "triet4p/awesome-swe".to_string(),
        base_oid: "a".repeat(40),
        target_ref: "main".to_string(),
        expected_head_oid: Some("b".repeat(40)),
        head_oid: "c".repeat(40),
        scope_ref: ScopeRefRecord {
            task: "R9.S1.T06".to_string(),
            oid: "d".repeat(40),
            digest: "e".repeat(64),
        },
        foreign_allow: vec!["docs/x.md".to_string()],
        inventory: vec![entry.clone()],
        foreign: vec![],
        staged_foreign: vec![],
        candidate_digest: "f".repeat(64),
    };
    let Receipt {
        schema,
        kind,
        view,
        work_id,
        attempt_id,
        repo_id,
        base_oid,
        target_ref,
        expected_head_oid,
        head_oid,
        scope_ref,
        foreign_allow,
        inventory,
        foreign,
        staged_foreign,
        candidate_digest,
    } = &receipt;
    assert_eq!(schema, "aw-swe-receipt-v1");
    assert_eq!(kind, "receipt");
    assert_eq!(*view, View::Head);
    assert_eq!(work_id, "W1");
    assert_eq!(attempt_id, "1");
    assert_eq!(repo_id, "triet4p/awesome-swe");
    assert_eq!(base_oid.len(), 40);
    assert_eq!(target_ref, "main");
    assert_eq!(expected_head_oid.as_deref().map(str::len), Some(40));
    assert_eq!(head_oid.len(), 40);
    let ScopeRefRecord { task, oid, digest } = scope_ref;
    assert_eq!(task, "R9.S1.T06");
    assert_eq!(oid.len(), 40);
    assert_eq!(digest.len(), 64);
    assert_eq!(foreign_allow.len(), 1);
    assert_eq!(inventory.len(), 1);
    assert!(foreign.is_empty() && staged_foreign.is_empty());
    assert_eq!(candidate_digest.len(), 64);

    let finding = VerifyFinding {
        code: "candidate-mismatch".to_string(),
        path: Some("src/a.rs".to_string()),
        detail: "changed".to_string(),
    };
    let VerifyFinding { code, path, detail } = &finding;
    assert_eq!(code, "candidate-mismatch");
    assert_eq!(path.as_deref(), Some("src/a.rs"));
    assert_eq!(detail, "changed");

    let report = VerifyReport {
        schema: "aw-swe-receipt-verify-v1".to_string(),
        phase: "candidate".to_string(),
        verdict: "pass".to_string(),
        view: "head".to_string(),
        candidate_digest: "f".repeat(64),
        machine_verdict: Some("pass".to_string()),
        reviewer_disposition: Some("PASS".to_string()),
        assessment_id: Some("A1".to_string()),
        findings: vec![finding.clone()],
        incomplete_reason: Some("none".to_string()),
        incomplete_detail: Some("detail".to_string()),
    };
    let VerifyReport {
        schema,
        phase,
        verdict,
        view,
        candidate_digest,
        machine_verdict,
        reviewer_disposition,
        assessment_id,
        findings,
        incomplete_reason,
        incomplete_detail,
    } = &report;
    assert_eq!(schema, "aw-swe-receipt-verify-v1");
    assert_eq!(phase, "candidate");
    assert_eq!(verdict, "pass");
    assert_eq!(view, "head");
    assert_eq!(candidate_digest.len(), 64);
    assert_eq!(machine_verdict.as_deref(), Some("pass"));
    assert_eq!(reviewer_disposition.as_deref(), Some("PASS"));
    assert_eq!(assessment_id.as_deref(), Some("A1"));
    assert_eq!(findings.len(), 1);
    assert_eq!(incomplete_reason.as_deref(), Some("none"));
    assert_eq!(incomplete_detail.as_deref(), Some("detail"));

    let text = reference_text("receipt.md");
    assert_eq!(RECEIPT_SCHEMA, "aw-swe-receipt-v1");
    assert!(text.contains("`aw-swe-receipt-v1`"));
    assert!(text.contains("`aw-swe-receipt-verify-v1`"));
    // The verify schema string is an inline literal at the three
    // construction sites; pin each site to the documented value.
    for site in ["snapshot.rs", "checkpoint.rs", "bindings.rs"] {
        let source = fs::read_to_string(repo_root().join("crates/swe-app/src/receipt").join(site))
            .unwrap_or_else(|err| panic!("read {site}: {err}"));
        assert!(
            source.contains("\"aw-swe-receipt-verify-v1\""),
            "{site} must keep the documented verify schema literal"
        );
    }
    assert_documented(
        &keys_of(&receipt),
        &documented_fields(&text, "Receipt"),
        "Receipt",
    );
    assert_documented(
        &keys_of(&receipt.scope_ref),
        &documented_fields(&text, "ScopeRefRecord"),
        "ScopeRefRecord",
    );
    assert_documented(
        &keys_of(&entry),
        &documented_fields(&text, "Entry"),
        "Entry",
    );
    assert_documented(
        &keys_of(&report),
        &documented_fields(&text, "VerifyReport"),
        "VerifyReport",
    );
    assert_documented(
        &keys_of(&finding),
        &documented_fields(&text, "Finding (verify)"),
        "verify Finding",
    );
}

#[test]
fn schema_docs_evidence_and_review_records_match_reference() {
    let pointer = ReportPointer {
        path: "artifacts/report.json".to_string(),
        sha256: "a".repeat(64),
    };
    let ReportPointer { path, sha256 } = &pointer;
    assert_eq!(path, "artifacts/report.json");
    assert_eq!(sha256.len(), 64);

    let evidence = EvidenceRecord {
        schema: EVIDENCE_SCHEMA.to_string(),
        kind: "evidence".to_string(),
        work_id: "W1".to_string(),
        attempt_id: "1".to_string(),
        criterion_id: "C1".to_string(),
        check: "cargo test".to_string(),
        candidate_digest: "b".repeat(64),
        machine_verdict: "pass".to_string(),
        exit_code: Some(0),
        command: Some("cargo test".to_string()),
        report: pointer.clone(),
        evidence_digest: "c".repeat(64),
    };
    let EvidenceRecord {
        schema,
        kind,
        work_id,
        attempt_id,
        criterion_id,
        check,
        candidate_digest,
        machine_verdict,
        exit_code,
        command,
        report,
        evidence_digest,
    } = &evidence;
    assert_eq!(schema, "aw-swe-receipt-evidence-v1");
    assert_eq!(kind, "evidence");
    assert_eq!(work_id, "W1");
    assert_eq!(attempt_id, "1");
    assert_eq!(criterion_id, "C1");
    assert_eq!(check, "cargo test");
    assert_eq!(candidate_digest.len(), 64);
    assert_eq!(machine_verdict, "pass");
    assert_eq!(*exit_code, Some(0));
    assert_eq!(command.as_deref(), Some("cargo test"));
    assert_eq!(report.path, "artifacts/report.json");
    assert_eq!(evidence_digest.len(), 64);

    let review = ReviewRecord {
        schema: REVIEW_SCHEMA.to_string(),
        kind: "review".to_string(),
        work_id: "W1".to_string(),
        attempt_id: "1".to_string(),
        assessment_id: "A1".to_string(),
        reviewer_id: "reviewer".to_string(),
        criterion_set: vec!["C1".to_string()],
        candidate_digest: "b".repeat(64),
        evidence_digest: "c".repeat(64),
        disposition: "PASS".to_string(),
        report: Some(pointer.clone()),
        review_digest: "d".repeat(64),
    };
    let ReviewRecord {
        schema,
        kind,
        work_id,
        attempt_id,
        assessment_id,
        reviewer_id,
        criterion_set,
        candidate_digest,
        evidence_digest,
        disposition,
        report,
        review_digest,
    } = &review;
    assert_eq!(schema, "aw-swe-receipt-review-v1");
    assert_eq!(kind, "review");
    assert_eq!(work_id, "W1");
    assert_eq!(attempt_id, "1");
    assert_eq!(assessment_id, "A1");
    assert_eq!(reviewer_id, "reviewer");
    assert_eq!(criterion_set.len(), 1);
    assert_eq!(candidate_digest.len(), 64);
    assert_eq!(evidence_digest.len(), 64);
    assert_eq!(disposition, "PASS");
    assert!(report.is_some());
    assert_eq!(review_digest.len(), 64);

    let text = reference_text("review-records.md");
    assert_eq!(EVIDENCE_SCHEMA, "aw-swe-receipt-evidence-v1");
    assert_eq!(REVIEW_SCHEMA, "aw-swe-receipt-review-v1");
    assert!(text.contains("`aw-swe-receipt-evidence-v1`"));
    assert!(text.contains("`aw-swe-receipt-review-v1`"));
    assert_documented(
        &keys_of(&evidence),
        &documented_fields(&text, "EvidenceRecord"),
        "EvidenceRecord",
    );
    assert_documented(
        &keys_of(&review),
        &documented_fields(&text, "ReviewRecord"),
        "ReviewRecord",
    );
    assert_documented(
        &keys_of(&pointer),
        &documented_fields(&text, "ReportPointer"),
        "ReportPointer",
    );
}

#[test]
fn schema_docs_negative_fixture_is_caught() {
    let actual = sorted(&["schema", "kind", "view"]);
    let err = diff_error(&actual, &sorted(&["kind", "schema"])).expect("missing field must fail");
    assert!(err.contains("\"view\"") || err.contains("view"), "{err}");
    let err = diff_error(&actual, &sorted(&["bogus", "kind", "schema", "view"]))
        .expect("extra field must fail");
    assert!(err.contains("bogus"), "{err}");
    let err = diff_error(
        &sorted(&["worktree", "index", "head"]),
        &sorted(&["head", "index", "tree"]),
    )
    .expect("wrong enum token must fail");
    assert!(err.contains("worktree"), "{err}");
    assert_ne!(
        RECEIPT_SCHEMA, "aw-swe-receipt-v2",
        "wrong version must be caught"
    );
    assert_ne!(EVIDENCE_SCHEMA, "aw-swe-receipt-evidence-v2");
}
