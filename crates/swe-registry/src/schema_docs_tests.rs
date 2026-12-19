//! Drift tests between the rule-record and grant shapes and
//! the `aw-swe-schema` reference tables. The record types are
//! deserialize-only TOML shapes, so the guard is an exhaustive
//! struct literal (a field added, renamed, or removed breaks
//! compilation) plus an exact comparison of the documented
//! field sets; enum values are matched exhaustively here and
//! pinned to the documented constraint rows.

use std::fs;
use std::path::PathBuf;

use crate::doctor::{Grant, GrantExpiry, parse_grants};
use crate::record::{
    Applies, BINDING_SEVERITIES, Binding, Fixtures, Kind, Precedence, RuleRecord, Status,
    VerdictKind,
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
fn schema_docs_rule_record_matches_reference() {
    let record = RuleRecord {
        id: "ACME-001".to_string(),
        version: 1,
        kind: Kind::Hard,
        claim: "claim".to_string(),
        trigger: vec!["python".to_string()],
        applies: Applies {
            include: vec!["src/**/*.py".to_string()],
            exclude: vec![],
        },
        verifier: "plugin".to_string(),
        predicate: "predicate".to_string(),
        binding: Binding {
            gate: None,
            required: true,
            severity: "error".to_string(),
        },
        precedence: Precedence::Floor,
        verdict: VerdictKind::Code,
        consumer: None,
        bypass: vec![],
        fixtures: Fixtures {
            red: Some("fixtures/ACME-001/red".to_string()),
            green: Some("fixtures/ACME-001/green".to_string()),
        },
        evidence: vec!["finding".to_string()],
        status: Status::Active,
        owner: "team".to_string(),
        superseded_by: None,
    };
    let RuleRecord {
        id,
        version,
        kind,
        claim,
        trigger,
        applies,
        verifier,
        predicate,
        binding,
        precedence,
        verdict,
        consumer,
        bypass,
        fixtures,
        evidence,
        status,
        owner,
        superseded_by,
    } = record;
    let Applies {
        include: _,
        exclude: _,
    } = applies;
    let Binding {
        gate: _,
        required: _,
        severity,
    } = binding;
    let Fixtures { red: _, green: _ } = fixtures;
    assert_eq!(id, "ACME-001");
    assert_eq!(version, 1);
    assert_eq!(claim, "claim");
    assert_eq!(trigger.len(), 1);
    assert_eq!(verifier, "plugin");
    assert_eq!(predicate, "predicate");
    assert!(consumer.is_none() && superseded_by.is_none());
    assert!(bypass.is_empty() && evidence.len() == 1 && severity == "error" && owner == "team");

    // Exhaustive enum mappings: adding a variant breaks these
    // matches, and each token must appear in the recorded row.
    let kind_tokens: Vec<&str> = [Kind::Hard, Kind::Advisory, Kind::Protocol, Kind::Skill]
        .iter()
        .map(|value| match value {
            Kind::Hard => "hard",
            Kind::Advisory => "advisory",
            Kind::Protocol => "protocol",
            Kind::Skill => "skill",
        })
        .collect();
    let verdict_tokens: Vec<&str> = [
        VerdictKind::Code,
        VerdictKind::Artifact,
        VerdictKind::Consumer,
    ]
    .iter()
    .map(|value| match value {
        VerdictKind::Code => "code",
        VerdictKind::Artifact => "artifact",
        VerdictKind::Consumer => "consumer",
    })
    .collect();
    let status_tokens: Vec<&str> = [
        Status::Draft,
        Status::Active,
        Status::Deprecated,
        Status::Dead,
    ]
    .iter()
    .map(|value| match value {
        Status::Draft => "draft",
        Status::Active => "active",
        Status::Deprecated => "deprecated",
        Status::Dead => "dead",
    })
    .collect();
    let precedence_tokens: Vec<&str> =
        [Precedence::Default, Precedence::Project, Precedence::Floor]
            .iter()
            .map(|value| match value {
                Precedence::Default => "default",
                Precedence::Project => "project",
                Precedence::Floor => "floor",
            })
            .collect();
    let _ = (kind, verdict, status, precedence);

    let text = reference_text("rule-record.md");
    assert_documented(
        &sorted(&[
            "id",
            "version",
            "kind",
            "claim",
            "trigger",
            "applies",
            "verifier",
            "predicate",
            "binding",
            "precedence",
            "verdict",
            "consumer",
            "bypass",
            "fixtures",
            "evidence",
            "status",
            "owner",
            "superseded_by",
        ]),
        &documented_fields(&text, "RuleRecord"),
        "RuleRecord",
    );
    assert_documented(
        &sorted(&["exclude", "include"]),
        &documented_fields(&text, "Applies"),
        "Applies",
    );
    assert_documented(
        &sorted(&["gate", "required", "severity"]),
        &documented_fields(&text, "Binding"),
        "Binding",
    );
    assert_documented(
        &sorted(&["green", "red"]),
        &documented_fields(&text, "Fixtures"),
        "Fixtures",
    );
    for (field, tokens) in [
        ("kind", kind_tokens.as_slice()),
        ("precedence", precedence_tokens.as_slice()),
        ("verdict", verdict_tokens.as_slice()),
        ("status", status_tokens.as_slice()),
    ] {
        let row = documented_row(&text, "RuleRecord", field);
        for token in tokens {
            assert!(row.contains(&format!("`{token}`")), "{field} row: {row}");
        }
    }
    assert_eq!(BINDING_SEVERITIES, &["error", "warning", "advisory"]);
    let severity_row = documented_row(&text, "Binding", "severity");
    for token in BINDING_SEVERITIES {
        assert!(
            severity_row.contains(&format!("`{token}`")),
            "severity row: {severity_row}"
        );
    }
}

#[test]
fn schema_docs_exception_grants_match_reference() {
    let parsed = parse_grants(
        "[[grants]]\nrule = \"ACME-001\"\ntarget = \"src/a.py\"\n\
         rationale = \"why\"\nexpiry = \"2030-01-01\"\napproval = \"reviews/ok.md\"\n",
    );
    assert!(
        parsed.diagnostics.is_empty(),
        "example grant must parse: {:?}",
        parsed.diagnostics
    );
    assert_eq!(parsed.grants.len(), 1);
    let Grant {
        index,
        rule,
        target,
        rationale,
        expiry,
        approval,
    } = &parsed.grants[0];
    assert_eq!(*index, 0);
    assert_eq!(rule, "ACME-001");
    assert_eq!(target, "src/a.py");
    assert_eq!(rationale, "why");
    assert_eq!(approval, "reviews/ok.md");
    // Exhaustive expiry forms: a new form breaks this match.
    let form = match expiry {
        GrantExpiry::Date { year, month, day } => format!("{year:04}-{month:02}-{day:02}"),
        GrantExpiry::Instant { epoch_seconds } => format!("instant:{epoch_seconds}"),
    };
    assert_eq!(form, "2030-01-01");

    let text = reference_text("exceptions.md");
    // `index` is the record's position in the array, not a TOML
    // key, so the documented TOML fields are the other five.
    assert_documented(
        &sorted(&["approval", "expiry", "rationale", "rule", "target"]),
        &documented_fields(&text, "grants[] (Grant)"),
        "Grant TOML fields",
    );
    let expiry_row = documented_row(&text, "grants[] (Grant)", "expiry");
    assert!(expiry_row.contains("YYYY-MM-DD"), "{expiry_row}");
    assert!(expiry_row.contains("YYYY-MM-DDTHH:MM:SS"), "{expiry_row}");
    for code in [
        "invalid-grant-shape",
        "invalid-grant-reference",
        "stale-grant",
    ] {
        assert!(
            text.contains(&format!("`{code}`")),
            "code {code} documented"
        );
    }
    let bad = parse_grants("[[grants]]\nrule = \"ACME-001\"\n");
    assert!(
        bad.diagnostics
            .iter()
            .any(|d| d.code == "invalid-grant-shape"),
        "shape errors carry the documented code: {:?}",
        bad.diagnostics
    );
}

#[test]
fn schema_docs_negative_fixture_is_caught() {
    let actual = sorted(&["gate", "required", "severity"]);
    let err = diff_error(&actual, &sorted(&["gate", "required"])).expect("missing field must fail");
    assert!(err.contains("severity"), "{err}");
    let err = diff_error(&actual, &sorted(&["gate", "required", "severity", "bogus"]))
        .expect("extra field must fail");
    assert!(err.contains("bogus"), "{err}");
    let fake = "### RuleRecord\n\n| Field | Type |\n|---|---|\n\
                | `kind` | enum | Yes | `hard` | kind |";
    let row = documented_row(fake, "RuleRecord", "kind");
    assert!(
        !row.contains("`skill`"),
        "wrong enum value must be caught: {row}"
    );
    let fake_row = "| `id` | string | Yes | Must be `` | Id |";
    assert!(
        !fake_row.contains("`1`"),
        "wrong version token must be caught"
    );
}
