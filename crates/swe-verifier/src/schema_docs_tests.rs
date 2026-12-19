//! Drift tests between the plugin wire types, the shipped JSON
//! schemas, and the `aw-swe-schema` reference tables: every
//! struct literal here is exhaustive, so a field added, renamed,
//! or removed breaks compilation, and the serialized key sets
//! must equal the documented field sets exactly.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;

use crate::manifest::PluginManifest;
use crate::wire::{
    ChangedFile, ChangedStatus, PROTOCOL_MAJOR, PluginContext, PluginEvidence, PluginFileInfo,
    PluginFinding, PluginLocation, PluginPolicy, PluginRemediation, PluginResult, PluginRun,
    PluginRunStatus, PluginSeverity,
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
fn schema_docs_plugin_manifest_matches_reference() {
    let manifest = PluginManifest {
        name: "acme".to_string(),
        version: "1.0.0".to_string(),
        protocol: PROTOCOL_MAJOR,
        command: vec!["python3".to_string(), "plugin.py".to_string()],
        rules: vec!["ACME-001.toml".to_string()],
        applies: vec!["src/**/*.py".to_string()],
        timeout_ms: 5000,
    };
    let PluginManifest {
        name,
        version,
        protocol,
        command,
        rules,
        applies,
        timeout_ms,
    } = manifest.clone();
    assert_eq!(name, "acme");
    assert_eq!(version, "1.0.0");
    assert_eq!(command.len(), 2);
    assert_eq!(rules.len(), 1);
    assert_eq!(applies.len(), 1);
    assert_eq!(timeout_ms, 5000);
    let text = reference_text("plugin-manifest.md");
    let documented = documented_fields(&text, "PluginManifest");
    assert_documented(
        &key_set(&serde_json::to_value(&manifest).expect("manifest serializes")),
        &documented,
        "PluginManifest",
    );
    assert_eq!(protocol, 1);
    assert!(documented_row(&text, "PluginManifest", "protocol").contains("`1`"));
}

#[test]
fn schema_docs_plugin_context_matches_reference_and_schema() {
    let context = PluginContext {
        protocol: PROTOCOL_MAJOR,
        repo: "repo".to_string(),
        base: "a".repeat(40),
        changed: vec![ChangedFile {
            status: ChangedStatus::Modified,
            path: "src/a.py".to_string(),
            old_path: Some("src/old.py".to_string()),
        }],
        policy: PluginPolicy {
            bindings: BTreeMap::from([("ACME-001".to_string(), "error".to_string())]),
        },
        files: BTreeMap::from([(
            "src/a.py".to_string(),
            PluginFileInfo {
                lang: "python".to_string(),
                size: 12,
                hash: "b".repeat(64),
                imports: vec!["os".to_string()],
            },
        )]),
    };
    let changed = context.changed[0].clone();
    let ChangedFile {
        status,
        path,
        old_path,
    } = changed;
    assert_eq!(status, ChangedStatus::Modified);
    assert_eq!(path, "src/a.py");
    assert_eq!(old_path.as_deref(), Some("src/old.py"));
    let statuses = [
        ChangedStatus::Added,
        ChangedStatus::Copied,
        ChangedStatus::Deleted,
        ChangedStatus::Modified,
        ChangedStatus::Renamed,
        ChangedStatus::TypeChanged,
        ChangedStatus::Unmerged,
    ];

    let text = reference_text("plugin-context.md");
    assert!(
        text.contains("schema/context.schema.json"),
        "reference must point at the shipped JSON schema"
    );
    assert_documented(
        &key_set(&serde_json::to_value(&context).expect("context serializes")),
        &documented_fields(&text, "PluginContext"),
        "PluginContext",
    );
    assert_documented(
        &key_set(&serde_json::to_value(&context.changed[0]).expect("changed serializes")),
        &documented_fields(&text, "ChangedFile"),
        "ChangedFile",
    );
    assert_documented(
        &key_set(&serde_json::to_value(&context.policy).expect("policy serializes")),
        &documented_fields(&text, "PluginPolicy"),
        "PluginPolicy",
    );
    let file_info = context.files.values().next().expect("one file");
    assert_documented(
        &key_set(&serde_json::to_value(file_info).expect("file info serializes")),
        &documented_fields(&text, "PluginFileInfo"),
        "PluginFileInfo",
    );
    assert_documented(
        &enum_tokens(&statuses),
        &documented_fields(&text, "ChangedStatus"),
        "ChangedStatus values",
    );
    assert_eq!(PROTOCOL_MAJOR, 1);
    assert!(documented_row(&text, "PluginContext", "protocol").contains("`1`"));

    let schema: Value = serde_json::from_str(
        &fs::read_to_string(repo_root().join("schema/context.schema.json"))
            .expect("context schema reads"),
    )
    .expect("context schema parses");
    let properties = |value: &Value| {
        let mut keys: Vec<String> = value
            .as_object()
            .expect("schema object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    };
    assert_documented(
        &properties(schema.get("properties").expect("top-level properties")),
        &documented_fields(&text, "PluginContext"),
        "schema/context.schema.json properties vs PluginContext reference",
    );
    let definitions = schema.get("definitions").expect("schema definitions");
    for (name, heading) in [
        ("ChangedFile", "ChangedFile"),
        ("PluginFileInfo", "PluginFileInfo"),
        ("PluginPolicy", "PluginPolicy"),
    ] {
        assert_documented(
            &properties(
                definitions
                    .get(name)
                    .and_then(|def| def.get("properties"))
                    .expect("definition properties"),
            ),
            &documented_fields(&text, heading),
            "schema/context.schema.json definition vs reference",
        );
    }
}

#[test]
fn schema_docs_plugin_result_matches_reference_and_schema() {
    let result = PluginResult {
        findings: vec![PluginFinding {
            rule: "local/acme/ACME-001".to_string(),
            severity: PluginSeverity::Warning,
            locations: vec![PluginLocation {
                role: "primary".to_string(),
                path: "src/a.py".to_string(),
                span: [3, 5],
            }],
            message: "bad".to_string(),
            evidence: PluginEvidence {
                observed: "x".to_string(),
                expected: "y".to_string(),
            },
            remediation: PluginRemediation {
                action: "fix".to_string(),
                verify: "check".to_string(),
            },
        }],
        runs: vec![PluginRun {
            rule: "ACME-001".to_string(),
            status: PluginRunStatus::Completed,
            reason: Some("done".to_string()),
            covered: vec!["src/a.py".to_string()],
        }],
    };
    let severities = [
        PluginSeverity::Error,
        PluginSeverity::Warning,
        PluginSeverity::Advisory,
    ];
    let run_statuses = [
        PluginRunStatus::Completed,
        PluginRunStatus::Skipped,
        PluginRunStatus::Timeout,
    ];

    let text = reference_text("plugin-result.md");
    assert!(
        text.contains("schema/result.schema.json"),
        "reference must point at the shipped JSON schema"
    );
    let finding = &result.findings[0];
    let run = &result.runs[0];
    let location = &finding.locations[0];
    for (label, value, heading) in [
        (
            "PluginResult",
            serde_json::to_value(&result).expect("result serializes"),
            "PluginResult",
        ),
        (
            "PluginFinding",
            serde_json::to_value(finding).expect("finding serializes"),
            "PluginFinding",
        ),
        (
            "PluginLocation",
            serde_json::to_value(location).expect("location serializes"),
            "PluginLocation",
        ),
        (
            "PluginEvidence",
            serde_json::to_value(&finding.evidence).expect("evidence serializes"),
            "PluginEvidence",
        ),
        (
            "PluginRemediation",
            serde_json::to_value(&finding.remediation).expect("remediation serializes"),
            "PluginRemediation",
        ),
        (
            "PluginRun",
            serde_json::to_value(run).expect("run serializes"),
            "PluginRun",
        ),
    ] {
        assert_documented(&key_set(&value), &documented_fields(&text, heading), label);
    }
    assert_documented(
        &enum_tokens(&severities),
        &documented_fields(&text, "PluginSeverity"),
        "PluginSeverity values",
    );
    assert_documented(
        &enum_tokens(&run_statuses),
        &documented_fields(&text, "PluginRunStatus"),
        "PluginRunStatus values",
    );

    let schema: Value = serde_json::from_str(
        &fs::read_to_string(repo_root().join("schema/result.schema.json"))
            .expect("result schema reads"),
    )
    .expect("result schema parses");
    let properties = |value: &Value| {
        let mut keys: Vec<String> = value
            .as_object()
            .expect("schema object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    };
    assert_documented(
        &properties(schema.get("properties").expect("top-level properties")),
        &sorted(&["findings", "runs"]),
        "schema/result.schema.json properties",
    );
    let definitions = schema.get("definitions").expect("schema definitions");
    for (name, heading) in [
        ("PluginFinding", "PluginFinding"),
        ("PluginLocation", "PluginLocation"),
        ("PluginEvidence", "PluginEvidence"),
        ("PluginRemediation", "PluginRemediation"),
        ("PluginRun", "PluginRun"),
    ] {
        assert_documented(
            &properties(
                definitions
                    .get(name)
                    .and_then(|def| def.get("properties"))
                    .expect("definition properties"),
            ),
            &documented_fields(&text, heading),
            "schema/result.schema.json definition vs reference",
        );
    }
}

#[test]
fn schema_docs_negative_fixture_is_caught() {
    let actual = sorted(&["findings", "runs"]);
    let missing_field = sorted(&["findings"]);
    let err = diff_error(&actual, &missing_field).expect("missing field must fail");
    assert!(err.contains("runs"), "{err}");
    let extra_field = sorted(&["bogus", "findings", "runs"]);
    let err = diff_error(&actual, &extra_field).expect("extra field must fail");
    assert!(err.contains("bogus"), "{err}");
    let wrong_enum = sorted(&["error", "advisory"]);
    let err = diff_error(&sorted(&["error", "warning"]), &wrong_enum)
        .expect("wrong enum value must fail");
    assert!(err.contains("warning"), "{err}");
    let fake = "### PluginManifest\n\n| Field | Type |\n|---|---|\n\
                | `name` | string |\n| `bogus` | string |\n";
    let documented = documented_fields(fake, "PluginManifest");
    let err = diff_error(&sorted(&["name", "timeout_ms"]), &documented)
        .expect("parsed fixture drift must fail");
    assert!(err.contains("timeout_ms") && err.contains("bogus"), "{err}");
    let fake_row = "| `protocol` | integer | Yes | `2` | Major |";
    assert!(
        !fake_row.contains("`1`"),
        "wrong version token must be caught"
    );
}
