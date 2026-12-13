//! Contract checks for the wire types: round-trips, required-field
//! and major-version rejection, unknown-field handling per
//! direction, and schema drift against the checked-in artifacts.

use super::*;
use crate::manifest::{PluginManifest, parse_manifest, validate_manifest};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn sample_manifest() -> PluginManifest {
    PluginManifest {
        name: "acme-tools".to_string(),
        version: "0.1.0".to_string(),
        protocol: PROTOCOL_MAJOR,
        command: vec!["python".to_string(), "checks.py".to_string()],
        rules: vec!["rules/LOCAL-001.toml".to_string()],
        applies: vec!["acme/tools/**".to_string(), "docs/tools.md".to_string()],
        timeout_ms: 3000,
    }
}

fn sample_context() -> PluginContext {
    let mut bindings = BTreeMap::new();
    bindings.insert(
        "local/acme-tools/LOCAL-001".to_string(),
        "pre-push".to_string(),
    );
    let mut files = BTreeMap::new();
    files.insert(
        "acme/tools/a.py".to_string(),
        PluginFileInfo {
            lang: "python".to_string(),
            size: 1203,
            hash: "0123abcd".to_string(),
            imports: vec!["os".to_string()],
        },
    );
    PluginContext {
        protocol: PROTOCOL_MAJOR,
        repo: "/repo".to_string(),
        base: "3f2a91c".to_string(),
        changed: vec![
            ChangedFile {
                status: ChangedStatus::Modified,
                path: "acme/tools/a.py".to_string(),
                old_path: None,
            },
            ChangedFile {
                status: ChangedStatus::Renamed,
                path: "acme/tools/b.py".to_string(),
                old_path: Some("acme/tools/old_b.py".to_string()),
            },
        ],
        policy: PluginPolicy { bindings },
        files,
    }
}

fn sample_result() -> PluginResult {
    PluginResult {
        findings: vec![PluginFinding {
            rule: "local/acme-tools/LOCAL-001".to_string(),
            severity: PluginSeverity::Error,
            locations: vec![PluginLocation {
                role: "primary".to_string(),
                path: "acme/tools/a.py".to_string(),
                span: [4, 4],
            }],
            message: "duplicate tool name web_search".to_string(),
            evidence: PluginEvidence {
                observed: "web_search defined twice".to_string(),
                expected: "unique name".to_string(),
            },
            remediation: PluginRemediation {
                action: "rename or register the tool".to_string(),
                verify: "aw-swe check --changed".to_string(),
            },
        }],
        runs: vec![PluginRun {
            rule: "local/acme-tools/LOCAL-001".to_string(),
            status: PluginRunStatus::Completed,
            reason: None,
            covered: vec!["acme/tools/a.py".to_string()],
        }],
    }
}

fn codes(parsed: &[WireDiagnostic]) -> Vec<&'static str> {
    parsed.iter().map(|d| d.code).collect()
}

#[test]
fn manifest_round_trips_through_toml() {
    let manifest = sample_manifest();
    let text = toml::to_string(&manifest).expect("manifest serializes");
    let parsed = parse_manifest(&text);
    assert_eq!(parsed.diagnostics, vec![], "{text}");
    assert_eq!(parsed.manifest, Some(manifest));
}

#[test]
fn manifest_example_from_the_protocol_design_parses_clean() {
    let parsed = parse_manifest(
        "\
name = \"acme-tools\"\n\
version = \"0.1.0\"\n\
protocol = 1\n\
command = [\"python\", \"checks.py\"]\n\
rules = [\"rules/LOCAL-001.toml\", \"rules/LOCAL-002.toml\"]\n\
applies = [\"acme/tools/**\", \"docs/tools.md\"]\n\
timeout_ms = 3000\n",
    );
    assert!(!parsed.has_errors(), "{:?}", parsed.diagnostics);
    let manifest = parsed.manifest.expect("typed manifest");
    assert_eq!(manifest.protocol, 1);
    assert_eq!(manifest.rules.len(), 2);
}

#[test]
fn context_round_trips_through_json() {
    let context = sample_context();
    let json = serde_json::to_string(&context).expect("context serializes");
    let parsed = parse_context(&json);
    assert_eq!(parsed.diagnostics, vec![], "{json}");
    assert_eq!(parsed.context, Some(context));
}

#[test]
fn result_round_trips_through_json() {
    let result = sample_result();
    let json = serde_json::to_string(&result).expect("result serializes");
    let parsed = parse_result(&json);
    assert_eq!(parsed.diagnostics, vec![], "{json}");
    assert_eq!(parsed.result, Some(result));
}

#[test]
fn missing_required_fields_are_rejected() {
    // Context without `repo`.
    let parsed = parse_context(
        r#"{"protocol":1,"base":"abc","changed":[],"policy":{"bindings":{}},"files":{}}"#,
    );
    assert_eq!(parsed.context, None);
    assert_eq!(codes(&parsed.diagnostics), ["context-invalid"]);

    // Result without `findings`.
    let parsed = parse_result(r#"{"runs":[]}"#);
    assert_eq!(parsed.result, None);
    assert!(codes(&parsed.diagnostics).contains(&"plugin-output-invalid"));

    // Finding without `message`.
    let mut value = serde_json::to_value(sample_result()).expect("value");
    value["findings"][0]
        .as_object_mut()
        .expect("obj")
        .remove("message");
    let parsed = parse_result(&value.to_string());
    assert_eq!(parsed.result, None);
    assert!(parsed.has_errors());

    // Manifest without `command`.
    let parsed = parse_manifest(
        "name = \"acme-tools\"\nversion = \"0.1.0\"\nprotocol = 1\nrules = []\napplies = [\"src/**\"]\ntimeout_ms = 1000\n",
    );
    assert_eq!(parsed.manifest, None);
    assert_eq!(codes(&parsed.diagnostics), ["manifest-invalid"]);
}

#[test]
fn wrongly_typed_and_unknown_enum_values_are_rejected() {
    let mut value = serde_json::to_value(sample_result()).expect("value");
    value["findings"][0]["severity"] = serde_json::Value::String("blocker".to_string());
    let parsed = parse_result(&value.to_string());
    assert_eq!(parsed.result, None);
    assert!(codes(&parsed.diagnostics).contains(&"plugin-output-invalid"));

    let mut context = serde_json::to_value(sample_context()).expect("value");
    context["changed"][0]["status"] = serde_json::Value::String("Z".to_string());
    let parsed = parse_context(&context.to_string());
    assert_eq!(parsed.context, None);
    assert!(parsed.has_errors());
}

#[test]
fn unsupported_major_is_rejected_in_manifest_and_context() {
    let mut manifest = sample_manifest();
    manifest.protocol = 2;
    let parsed = parse_manifest(&toml::to_string(&manifest).expect("serializes"));
    assert!(parsed.manifest.is_some(), "typed value stays for reporting");
    assert!(parsed.has_errors());
    assert!(codes(&parsed.diagnostics).contains(&"plugin-protocol-unsupported"));

    let mut context = sample_context();
    context.protocol = 99;
    let parsed = parse_context(&serde_json::to_string(&context).expect("serializes"));
    assert!(parsed.context.is_some());
    assert!(parsed.has_errors());
    assert!(codes(&parsed.diagnostics).contains(&"plugin-protocol-unsupported"));

    // A stringly major is structural, not semantic.
    let parsed = parse_manifest(
        "name = \"acme-tools\"\nversion = \"0.1.0\"\nprotocol = \"1\"\ncommand = [\"python\"]\nrules = []\napplies = [\"src/**\"]\ntimeout_ms = 1\n",
    );
    assert_eq!(parsed.manifest, None);
    assert!(parsed.has_errors());
}

#[test]
fn context_ignores_unknown_fields_while_result_warns() {
    // Forward compatibility: unknown context fields, root and
    // nested, are dropped silently.
    let mut context = serde_json::to_value(sample_context()).expect("value");
    context["future_field"] = serde_json::Value::Bool(true);
    context["changed"][0]["future_note"] = serde_json::Value::String("x".to_string());
    let parsed = parse_context(&context.to_string());
    assert_eq!(parsed.diagnostics, vec![]);
    assert_eq!(parsed.context, Some(sample_context()));

    // Result unknowns warn but the value is kept, including a
    // host-owned `policy` field a plugin tried to supply.
    let mut result = serde_json::to_value(sample_result()).expect("value");
    result["verdict"] = serde_json::Value::Number(0.into());
    result["findings"][0]["policy"] = serde_json::Value::String("ci".to_string());
    result["findings"][0]["evidence"]["tool"] = serde_json::Value::String("checks.py".to_string());
    let parsed = parse_result(&result.to_string());
    assert!(!parsed.has_errors(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.result, Some(sample_result()));
    for diagnostic in &parsed.diagnostics {
        assert_eq!(diagnostic.code, "unknown-field");
        assert_eq!(diagnostic.severity, WireSeverity::Warning);
    }
    let paths: Vec<&str> = parsed
        .diagnostics
        .iter()
        .filter_map(|d| d.path.as_deref())
        .collect();
    assert!(paths.contains(&"verdict"), "{paths:?}");
    assert!(paths.contains(&"findings[0].policy"), "{paths:?}");
    assert!(paths.contains(&"findings[0].evidence.tool"), "{paths:?}");
}

#[test]
fn unknown_result_field_warning_never_masks_a_required_error() {
    let mut result = serde_json::to_value(sample_result()).expect("value");
    result["findings"][0]["policy"] = serde_json::Value::String("ci".to_string());
    result["findings"][0]
        .as_object_mut()
        .expect("obj")
        .remove("message");
    let parsed = parse_result(&result.to_string());
    assert_eq!(parsed.result, None);
    assert!(parsed.has_errors());
    assert!(codes(&parsed.diagnostics).contains(&"unknown-field"));
    assert!(codes(&parsed.diagnostics).contains(&"plugin-output-invalid"));
}

#[test]
fn result_semantics_reject_unnamespaced_rules_and_bad_runs() {
    // Bare local id instead of the namespaced form.
    let mut result = sample_result();
    result.findings[0].rule = "LOCAL-001".to_string();
    let parsed = parse_result(&serde_json::to_string(&result).expect("serializes"));
    assert!(parsed.has_errors());
    assert!(codes(&parsed.diagnostics).contains(&"plugin-output-invalid"));

    // Reversed span.
    let mut result = sample_result();
    result.findings[0].locations[0].span = [9, 4];
    assert!(
        validate_result(&result)
            .iter()
            .any(|d| d.is_error() && d.path.as_deref() == Some("findings[0].locations[0].span"))
    );

    // Skipped without a reason; skipped claiming coverage.
    let mut result = sample_result();
    result.runs[0].status = PluginRunStatus::Skipped;
    result.runs[0].covered = vec!["acme/tools/a.py".to_string()];
    let diagnostics = validate_result(&result);
    assert!(diagnostics.iter().any(|d| d.is_error()));
    assert_eq!(
        diagnostics.iter().filter(|d| d.is_error()).count(),
        2,
        "{diagnostics:?}"
    );

    // Completed carrying a reason.
    let mut result = sample_result();
    result.runs[0].reason = Some("done anyway".to_string());
    assert!(validate_result(&result).iter().any(|d| d.is_error()));

    // Timeout and reasoned skip are well-formed.
    let mut result = sample_result();
    result.runs[0].status = PluginRunStatus::Timeout;
    result.runs[0].reason = Some("budget exceeded".to_string());
    assert_eq!(validate_result(&result), vec![]);
    let mut result = sample_result();
    result.runs[0].status = PluginRunStatus::Skipped;
    result.runs[0].reason = Some("no matching files".to_string());
    result.runs[0].covered = vec![];
    assert_eq!(validate_result(&result), vec![]);
}

#[test]
fn context_semantics_reject_inconsistent_renames() {
    let mut context = sample_context();
    context.changed[0].old_path = Some("acme/tools/elsewhere.py".to_string());
    let diagnostics = validate_context(&context);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.path.as_deref() == Some("changed[0].old_path"))
    );

    let mut context = sample_context();
    context.changed[1].old_path = None;
    assert!(validate_context(&context).iter().any(|d| d.is_error()));
}

#[test]
fn manifest_semantics_reject_bad_shapes_and_unknown_keys() {
    let mut manifest = sample_manifest();
    manifest.timeout_ms = 0;
    manifest.command = vec![];
    manifest.applies = vec!["/absolute/**".to_string()];
    let diagnostics = validate_manifest(&manifest);
    let manifest_codes: Vec<&str> = codes(&diagnostics);
    assert!(
        manifest_codes.contains(&"manifest-timeout-invalid"),
        "{diagnostics:?}"
    );
    assert!(
        manifest_codes.contains(&"manifest-command-invalid"),
        "{diagnostics:?}"
    );
    assert!(
        manifest_codes.contains(&"manifest-applies-invalid"),
        "{diagnostics:?}"
    );

    let parsed = parse_manifest(
        "name = \"acme-tools\"\nversion = \"0.1.0\"\nprotocol = 1\ncommand = [\"python\"]\nrules = []\napplies = [\"src/**\"]\ntimeout_ms = 1\ncapabilities = [\"fix\"]\n",
    );
    assert!(parsed.manifest.is_some());
    assert!(parsed.has_errors());
    assert!(codes(&parsed.diagnostics).contains(&"manifest-unknown-field"));
}

fn schema_path(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("schema")
        .join(file)
}

#[test]
fn checked_in_schemas_match_the_generated_ones() {
    // Regenerate deliberately with:
    //   AW_SWE_UPDATE_SCHEMAS=1 cargo test -p swe-verifier --locked
    let update = std::env::var_os("AW_SWE_UPDATE_SCHEMAS").is_some();
    for (file, generated) in [
        ("context.schema.json", context_schema_json()),
        ("result.schema.json", result_schema_json()),
    ] {
        let path = schema_path(file);
        if update {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("schema dir");
            }
            std::fs::write(&path, &generated).expect("write schema");
        } else {
            let checked_in =
                std::fs::read_to_string(&path).unwrap_or_else(|err| {
                    panic!("could not read {}: {err}; regenerate with AW_SWE_UPDATE_SCHEMAS=1 cargo test -p swe-verifier --locked", path.display())
                });
            assert_eq!(
                checked_in, generated,
                "{file} drifts from the wire types; regenerate with \
                 AW_SWE_UPDATE_SCHEMAS=1 cargo test -p swe-verifier --locked"
            );
        }
    }
}
