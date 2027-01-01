//! Headless consumer contract for `aw-swe plan`: real binary, text/JSON
//! agreement, versioned `aw-swe-plan/1` report, zero verifier spawn on
//! plan-only, caller-granted real tool measurement, and filtered diagnostics.

#[path = "plan/fixture.rs"]
mod fixture;
#[path = "plan/schema.rs"]
mod schema_contract;
#[path = "plan/verification_state.rs"]
mod verification_state;

use std::fs;
use std::process::Output;

use serde_json::{Value, json};
use swe_report::plan;

use fixture::{CANARY, Fixture};

fn stdout_text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("plan stdout UTF-8")
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("plan stderr UTF-8")
}

fn report_json(output: &Output) -> Value {
    serde_json::from_str(&stdout_text(output)).expect("plan stdout is one JSON object")
}

fn run_bound(fixture: &Fixture, extra: &[&str]) -> Output {
    let bound = fixture.bound_args();
    let mut args: Vec<&str> = bound.iter().map(String::as_str).collect();
    args.extend_from_slice(extra);
    fixture.run_plan(&args)
}

fn assert_no_canary(output: &Output, extra: Option<&str>) {
    for (label, text) in [
        ("stdout", stdout_text(output)),
        ("stderr", stderr_text(output)),
    ] {
        assert!(!text.contains(CANARY), "canary leaked to {label}: {text}");
    }
    if let Some(text) = extra {
        assert!(!text.contains(CANARY), "canary leaked to record: {text}");
    }
}

fn assert_schema_and_validator(value: &Value) {
    let text = value.to_string();
    let root = schema_contract::schema();
    assert!(
        schema_contract::valid(value, &root, &root),
        "CLI report violates schema/plan-v1.schema.json: {text}"
    );
    assert_eq!(
        plan::validate_v1(&text).expect("validator accepts CLI report"),
        serde_json::from_value::<plan::PlanReport>(value.clone()).expect("typed report")
    );
}

fn run_with_spec(fixture: &Fixture, spec: Value, boundary: &str) -> Output {
    let path = fixture.write_spec(spec);
    let path_text = path.to_string_lossy().to_string();
    let args = [
        "--base",
        fixture.base.as_str(),
        "--head",
        fixture.head.as_str(),
        "--boundary",
        boundary,
        "--execute",
        "--runner-spec",
        &path_text,
        "--json",
    ];
    fixture.run_plan(&args)
}

#[test]
fn bound_plan_text_and_json_carry_the_same_meaning() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let bound = fixture.bound_args();
    let json_output = run_bound(fixture, &["--json"]);
    assert_eq!(
        json_output.status.code(),
        Some(0),
        "{}",
        stderr_text(&json_output)
    );
    assert_no_canary(&json_output, None);
    let value = report_json(&json_output);
    assert_schema_and_validator(&value);
    assert_eq!(value["schema"], "aw-swe-plan/1");
    assert_eq!(value["boundary"], "deadline");
    assert_eq!(value["candidate"]["base_oid"], fixture.base);
    assert_eq!(value["candidate"]["head_oid"], fixture.head);
    assert_eq!(value["candidate"]["view"], "base_head");
    assert!(
        value.get("actual").is_none(),
        "default plan has no execution shadow"
    );
    let actions = value["plan"]["actions"].as_array().expect("actions array");
    assert!(
        !actions.is_empty(),
        "expected planned actions from authority facts"
    );
    assert_eq!(value["plan"]["required_complete"].as_bool(), Some(false));
    assert!(
        value["plan"]["obligations"]
            .as_array()
            .is_some_and(|rows| rows.len() >= 10),
        "expected obligation ledger"
    );

    let text_output = fixture.run_plan(&bound.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(text_output.status.code(), Some(0));
    assert_no_canary(&text_output, None);
    let text = stdout_text(&text_output);
    assert!(text.contains("schema: aw-swe-plan/1"), "{text}");
    assert!(text.contains(&format!("plan_id: {}", value["plan_id"].as_str().unwrap())));
    assert!(text.contains("boundary: deadline"), "{text}");
    assert!(text.contains("required_complete: false"), "{text}");
    assert!(text.contains("lane="), "{text}");
    assert!(text.contains("actual: none"), "{text}");
    for action in actions {
        let id = action["action_id"].as_str().unwrap();
        let kind = action["action"].as_str().unwrap();
        let required = action["required"].as_bool().unwrap();
        assert!(
            text.contains(&format!("{id} action={kind} lane="))
                && text.lines().any(|line| {
                    line.starts_with(&format!("  {id} "))
                        && line.contains(&format!("required={required}"))
                }),
            "text missing action {id}: {text}"
        );
    }
    let json_text = stdout_text(&json_output);
    assert!(text.contains(&fixture.base) && json_text.contains(&fixture.base));
    assert!(text.contains(&fixture.head) && json_text.contains(&fixture.head));
}

#[test]
fn plan_only_spawns_no_verifier_tool_plugin_or_model() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let output = run_bound(fixture, &["--json"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(
        !fixture.marker.exists(),
        "plan-only spawned a canary verifier"
    );
    assert_no_canary(&output, None);
    assert_eq!(report_json(&output).get("actual"), None);
}

#[test]
fn execute_without_caller_grant_is_incomplete_with_zero_spawn() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let bound = fixture.bound_args();
    let mut args: Vec<&str> = bound.iter().map(String::as_str).collect();
    args.extend(["--execute", "--json"]);
    let output = fixture.run_plan(&args);
    assert_eq!(output.status.code(), Some(2), "{}", stderr_text(&output));
    assert!(
        !fixture.marker.exists(),
        "ungranted execute spawned a verifier"
    );
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert_eq!(value["actual"]["authority"], "execution_shadow_only");
    assert_eq!(value["actual"]["runner"]["process_count"], 0);
    assert_eq!(value["plan"]["required_complete"], false);
    assert_schema_and_validator(&value);
}

#[test]
fn runner_spec_inside_head_never_grants_execution() {
    let _guard = Fixture::guard();
    let fixture = Fixture::new();
    let inside = fixture.root.join("caller-runner.json");
    fs::write(
        &inside,
        serde_json::to_string(&fixture.spec_json("deadline")).expect("spec"),
    )
    .expect("write head-resident spec");
    let bound = fixture.bound_args();
    let spec = inside.to_string_lossy().to_string();
    let mut args: Vec<&str> = bound.iter().map(String::as_str).collect();
    args.extend(["--execute", "--runner-spec", &spec, "--json"]);
    let output = fixture.run_plan(&args);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).contains("runner_spec_inside_candidate"));
    assert!(!fixture.marker.exists());
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert_eq!(value["actual"]["runner"]["process_count"], 0);
    assert_schema_and_validator(&value);
}

#[test]
fn caller_granted_real_native_tool_is_measured() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let output = run_with_spec(fixture, fixture.spec_json("deadline"), "deadline");
    assert_eq!(output.status.code(), Some(2), "{}", stderr_text(&output));
    assert!(!fixture.marker.exists(), "canary verifier spawned");
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["plan"]["required_complete"], true);
    let actual = &value["actual"];
    assert_eq!(actual["authority"], "execution_shadow_only");
    assert_eq!(actual["grant_id"].as_str().map(str::len), Some(64));
    assert!(
        actual["runner"]["process_count"].as_u64().unwrap_or(0) >= 1,
        "native admission/run must measure a real tool"
    );
    assert!(
        actual["runner"]["materialized_count"].as_u64().unwrap_or(0) >= 1,
        "native run must materialize the bound head snapshot"
    );
    let measured = actual["executed"]
        .as_array()
        .expect("executed rows")
        .iter()
        .find(|row| row["action_id"] == "ob-002-CFG-002:1/run")
        .expect("ruff obligation measured");
    assert_eq!(measured["status"], "pass");
    assert_eq!(measured["coverage"], "discharged");
    assert_eq!(measured["tool"], "rufflintformat");
    assert_eq!(measured["tool_version"], "0.11.13");
    assert_eq!(measured["targets"], json!(["src/app.py"]));
    assert!(
        actual["executed"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| {
                row["action_id"] == "ob-012-SUP-001:1/run" && row["status"] == "blocked"
            })),
        "internal suppression predicate must produce a measured finding"
    );
    assert!(
        !actual["required_incomplete"]
            .as_array()
            .expect("required_incomplete array")
            .iter()
            .any(|row| row.as_str() == Some("ob-012-SUP-001:1/run")),
        "measured blocking suppression is blocked, not required_incomplete"
    );
    assert!(
        actual["required_incomplete"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "unsupported predicate obligations remain incomplete"
    );
    assert_schema_and_validator(&value);
}

#[test]
fn caller_granted_external_contract_is_admitted_and_measured() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let spec = fixture.external_spec_json("deadline", true);
    let output = run_with_spec(fixture, spec, "deadline");
    assert_eq!(output.status.code(), Some(2), "{}", stderr_text(&output));
    assert!(!fixture.marker.exists(), "canary verifier spawned");
    assert_no_canary(&output, None);
    let value = report_json(&output);
    let actions = value["plan"]["actions"].as_array().expect("actions");
    assert!(
        actions.iter().any(|row| row["lane"] == "external"),
        "caller external contract must bind an External lane"
    );
    let actual = &value["actual"];
    assert!(
        actual["runner"]["process_count"].as_u64().unwrap_or(0) >= 1,
        "external contract must reach real execution"
    );
    assert!(
        actual["executed"].as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| { row["tool"] == "external-gate" && row["status"] == "pass" })),
        "external gate leg must reach admission and execution"
    );
    assert!(
        !actual["reasons"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row == "bound_content_extraction_gap")),
        "valid UTF-8 bound content must not report an extraction gap"
    );
    assert!(
        !actual["reasons"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row == "admission_gap")),
        "trusted caller contract must not be refused by admission"
    );
    assert_schema_and_validator(&value);
}

#[test]
fn failed_head_content_extraction_surfaces_gap_not_empty_targets() {
    let _guard = Fixture::guard();
    let fixture = Fixture::new();
    fs::write(fixture.root.join("src/app.py"), [0xff, 0xfe, b'\n'])
        .expect("non-UTF-8 head content");
    let add = std::process::Command::new("git")
        .current_dir(&fixture.root)
        .args(["add", "--all"])
        .status()
        .expect("git add");
    assert!(add.success());
    let commit = std::process::Command::new("git")
        .current_dir(&fixture.root)
        .args(["commit", "--quiet", "-m", "non-utf8 head"])
        .status()
        .expect("git commit");
    assert!(commit.success());
    let bad_head = String::from_utf8(
        std::process::Command::new("git")
            .current_dir(&fixture.root)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse")
            .stdout,
    )
    .expect("OID UTF-8")
    .trim()
    .to_string();
    let mut spec = fixture.spec_json("deadline");
    spec["head"] = json!(bad_head);
    let path = fixture.write_spec(spec);
    let path_text = path.to_string_lossy().to_string();
    let output = fixture.run_plan(&[
        "--base",
        fixture.base.as_str(),
        "--head",
        bad_head.as_str(),
        "--boundary",
        "deadline",
        "--execute",
        "--runner-spec",
        &path_text,
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr_text(&output));
    assert!(!fixture.marker.exists());
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["candidate"]["head_oid"], bad_head);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert!(
        value["actual"]["reasons"].as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                matches!(
                    row.as_str(),
                    Some("required_gap" | "bound_content_extraction_gap")
                )
            })
        }),
        "failed UTF-8 head extraction must surface a gap, never a clean pass"
    );
    assert_schema_and_validator(&value);
}

#[test]
fn external_contract_digest_tamper_never_spawns() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let mut spec = fixture.external_spec_json("deadline", true);
    spec["external"]["contracts"][0]["digest"] = json!("0".repeat(64));
    let output = run_with_spec(fixture, spec, "deadline");
    assert_eq!(output.status.code(), Some(2));
    assert!(!fixture.marker.exists());
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert_eq!(value["actual"]["runner"]["process_count"], 0);
    assert_schema_and_validator(&value);
}

#[test]
fn other_ruff_in_runner_directory_is_refused() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let tool_dir = fixture.scratch.join("selection-bin");
    fs::create_dir_all(&tool_dir).expect("selection dir");
    let ruff_bytes = fs::read(&fixture.tool).expect("ruff bytes");
    fs::write(tool_dir.join("ruff.exe"), b"not a runner").expect("decoy ruff");
    let granted = tool_dir.join("granted-ruff.exe");
    fs::write(&granted, &ruff_bytes).expect("granted executable");
    let digest = {
        use sha2::{Digest as _, Sha256};
        use std::fmt::Write as _;
        let mut text = String::with_capacity(64);
        for byte in Sha256::digest(&ruff_bytes) {
            write!(&mut text, "{byte:02x}").expect("hex");
        }
        text
    };
    let mut spec = fixture.spec_json("deadline");
    spec["runner"]["executable"] = json!(granted.to_string_lossy());
    spec["runner"]["digest"] = json!(digest);
    let output = run_with_spec(fixture, spec, "deadline");
    assert_eq!(output.status.code(), Some(2));
    assert!(!fixture.marker.exists());
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert_eq!(value["actual"]["runner"]["process_count"], 0);
    assert!(
        value["actual"]["reasons"]
            .as_array()
            .is_some_and(|rows| rows
                .iter()
                .any(|row| { matches!(row.as_str(), Some("digest_mismatch" | "digest_bound")) })),
        "selection of an ungranted file must be refused by digest binding"
    );
    assert_schema_and_validator(&value);
}

#[test]
fn external_contract_without_permission_never_spawns() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let spec = fixture.external_spec_json("deadline", false);
    let output = run_with_spec(fixture, spec, "deadline");
    assert_eq!(output.status.code(), Some(2));
    assert!(!fixture.marker.exists());
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert_eq!(value["actual"]["runner"]["process_count"], 0);
    assert_eq!(value["actual"]["runner"]["materialized_count"], 0);
    assert_schema_and_validator(&value);
}

#[test]
fn permission_denied_lane_has_zero_spawn_at_admission() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let mut spec = fixture.spec_json("deadline");
    spec["permissions"] = json!({ "native": false, "external": true, "model": false });
    let output = run_with_spec(fixture, spec, "deadline");
    assert_eq!(output.status.code(), Some(2));
    assert!(!fixture.marker.exists());
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["plan"]["required_complete"], false);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert_eq!(value["actual"]["runner"]["process_count"], 0);
    assert_eq!(value["actual"]["runner"]["materialized_count"], 0);
    assert!(
        value["actual"]["reasons"]
            .as_array()
            .is_some_and(|rows| { rows.iter().any(|row| row == "permission_not_granted") })
    );
    assert!(value["plan"]["gaps"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|row| row["reason_code"] == "permission_not_granted")
    }));
    assert_schema_and_validator(&value);
}

#[test]
fn echoed_actual_rows_never_discharge_required_actions() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let echo_dir = fixture.scratch.join("echo-bin");
    fs::create_dir_all(&echo_dir).expect("echo dir");
    let echo = echo_dir.join("echo-runner.py");
    fs::write(
        &echo,
        "import sys\nprint('{\"schema\":\"aw-swe-plan-actual/1\",\"status\":\"pass\"}')\n",
    )
    .expect("echo runner");
    let mut spec = fixture.spec_json("deadline");
    spec["runner"]["executable"] = json!(echo.to_string_lossy());
    let output = run_with_spec(fixture, spec, "deadline");
    assert_eq!(output.status.code(), Some(2));
    assert!(!fixture.marker.exists());
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert!(
        value["actual"]["required_incomplete"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "echoed rows must never discharge unsupported obligations"
    );
    assert_schema_and_validator(&value);
}

#[test]
fn handoff_requires_caller_batch_and_batch_reaches_measurement() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let mut without = fixture.spec_json_for("handoff");
    without["batch"] = json!({ "dirty_paths": [] });
    let blocked = run_with_spec(fixture, without, "handoff");
    assert_eq!(blocked.status.code(), Some(2), "{}", stderr_text(&blocked));
    assert!(!fixture.marker.exists());
    assert_no_canary(&blocked, None);
    let value = report_json(&blocked);
    assert_eq!(value["boundary"], "handoff");
    assert_eq!(value["plan"]["required_complete"], false);
    assert!(
        value["plan"]["gaps"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| {
                matches!(
                    row["reason_code"].as_str(),
                    Some("handoff_requires_batch" | "boundary_identity_mismatch")
                )
            })),
        "missing batch must produce a handoff gap"
    );
    assert_eq!(value["actual"]["runner"]["process_count"], 0);
    assert_schema_and_validator(&value);

    let granted = run_with_spec(fixture, fixture.spec_json("handoff"), "handoff");
    assert_eq!(granted.status.code(), Some(2), "{}", stderr_text(&granted));
    assert!(!fixture.marker.exists());
    assert_no_canary(&granted, None);
    let value = report_json(&granted);
    assert_eq!(value["boundary"], "handoff");
    assert_eq!(value["plan"]["required_complete"], true);
    assert!(
        !value["plan"]["gaps"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| {
                matches!(
                    row["reason_code"].as_str(),
                    Some("handoff_requires_batch" | "boundary_identity_mismatch")
                )
            })),
        "caller batch must satisfy handoff boundary"
    );
    assert!(
        value["actual"]["runner"]["process_count"]
            .as_u64()
            .unwrap_or(0)
            >= 1,
        "handoff with caller batch must reach real tool measurement"
    );
    assert_schema_and_validator(&value);
}

#[test]
fn malformed_oid_version_and_required_action_never_pass() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let bound = fixture.bound_args();
    let mut bad_bound: Vec<&str> = bound.iter().map(String::as_str).collect();
    bad_bound[1] = "not-an-oid";
    let output = fixture.run_plan(&bad_bound);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stderr_text(&output).trim(), "error: plan malformed_oid");

    let mut bad_spec = fixture.spec_json("deadline");
    bad_spec["schema"] = json!("aw-swe-plan-runner/2");
    let spec = fixture.write_spec(bad_spec);
    let spec_text = spec.to_string_lossy().to_string();
    let mut args: Vec<&str> = bound.iter().map(String::as_str).collect();
    args.extend(["--execute", "--runner-spec", &spec_text, "--json"]);
    let output = fixture.run_plan(&args);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        stderr_text(&output).trim(),
        "error: plan unsupported_schema_major"
    );
    assert!(!fixture.marker.exists());
    assert_no_canary(&output, None);
    let value = report_json(&output);
    assert_eq!(value["actual"]["status"], "incomplete");
    assert_schema_and_validator(&value);

    let mut bad_batch = fixture.spec_json("handoff");
    bad_batch["batch"] = json!({ "dirty_paths": ["../escape.py"] });
    let output = run_with_spec(fixture, bad_batch, "handoff");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        stderr_text(&output).trim(),
        "error: plan malformed_caller_batch"
    );
    assert_no_canary(&output, None);

    let local = fixture.run_plan(&["--boundary", "read_only", "--json"]);
    let digest = plan::to_report_json(
        &serde_json::from_value::<plan::PlanReport>(report_json(&local)).expect("local report"),
    )
    .expect("JSON");
    let root = schema_contract::schema();
    let mut value: Value = serde_json::from_str(&digest).expect("JSON");
    value["plan"]["actions"][0]["action"] = json!("invented");
    assert!(plan::validate_v1(&value.to_string()).is_err());
    assert!(!schema_contract::valid(&value, &root, &root));
}

#[test]
fn valid_optional_extension_follows_version_and_unknown_field_contract() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let output = run_bound(fixture, &["--json"]);
    let mut value = report_json(&output);
    value["extensions"] = json!({ "note.v1": { "kept": true } });
    assert_schema_and_validator(&value);

    value["extensions"] = json!({ "bad key": 1 });
    assert!(plan::validate_v1(&value.to_string()).is_err());
    let root = schema_contract::schema();
    assert!(!schema_contract::valid(&value, &root, &root));

    value["extensions"] = json!({});
    value["unknown_top_level"] = json!(1);
    assert!(plan::validate_v1(&value.to_string()).is_err());
    assert!(!schema_contract::valid(&value, &root, &root));
}

#[test]
fn digest_bound_runner_and_text_execution_status_agree_with_json() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let digest = sha2_digest(&fixture.tool);
    let mut spec = fixture.spec_json("deadline");
    spec["runner"]["digest"] = json!(digest);
    let path = fixture.write_spec(spec);
    let path_text = path.to_string_lossy().to_string();
    let bound = fixture.bound_args();
    let mut args: Vec<&str> = bound.iter().map(String::as_str).collect();
    args.extend(["--execute", "--runner-spec", &path_text, "--json"]);
    let json_output = fixture.run_plan(&args);
    assert_eq!(json_output.status.code(), Some(2));
    assert_no_canary(&json_output, None);
    let value = report_json(&json_output);
    assert_eq!(value["actual"]["runner"]["digest"], json!(digest));
    assert!(
        value["actual"]["reasons"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row == "digest_bound"))
    );
    assert_schema_and_validator(&value);

    let mut text_args: Vec<&str> = bound.iter().map(String::as_str).collect();
    text_args.extend(["--execute", "--runner-spec", &path_text]);
    let text_output = fixture.run_plan(&text_args);
    assert_eq!(text_output.status.code(), Some(2));
    assert_no_canary(&text_output, None);
    let text = stdout_text(&text_output);
    assert!(text.contains("  status: incomplete"), "{text}");
    assert!(text.contains("authority: execution_shadow_only"), "{text}");
    assert!(text.contains(&format!("digest={digest}")), "{text}");
}

fn sha2_digest(path: &std::path::Path) -> String {
    use sha2::{Digest as _, Sha256};
    let bytes = fs::read(path).expect("read tool");
    let digest = Sha256::digest(bytes);
    let mut out = String::new();
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[test]
fn local_mode_forms_a_plan_but_rejects_execute() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let local = fixture.run_plan(&["--boundary", "read_only", "--json"]);
    assert_eq!(local.status.code(), Some(0));
    assert_no_canary(&local, None);
    let value = report_json(&local);
    assert_eq!(value["candidate"]["view"], "local");
    assert!(value.get("actual").is_none());
    assert_schema_and_validator(&value);

    let execute = fixture.run_plan(&["--boundary", "read_only", "--execute", "--json"]);
    assert_eq!(execute.status.code(), Some(2));
    assert_eq!(
        stderr_text(&execute).trim(),
        "error: plan missing_base_head_binding"
    );
    assert!(!fixture.marker.exists());
    assert_no_canary(&local, None);
    assert_no_canary(&execute, None);
}

#[test]
fn reports_have_no_required_actual_pass_invariant_violations() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let output = run_bound(fixture, &["--json"]);
    let mut value = report_json(&output);
    let root = schema_contract::schema();
    let action_id = value["plan"]["actions"][0]["action_id"]
        .as_str()
        .unwrap()
        .to_string();
    let status = plan::ExecutionStatus::Pass.as_str();
    value["actual"] = json!({
        "schema": plan::ACTUAL_SCHEMA,
        "grant_id": "a".repeat(64),
        "status": status,
        "boundary": "deadline",
        "base_oid": fixture.base,
        "head_oid": fixture.head,
        "authority": plan::EXECUTION_AUTHORITY,
        "runner": {
            "name": "caller_runner", "version": "1.0.0", "digest": null,
            "process_count": 1, "materialized_count": 0
        },
        "executed": [{
            "action_id": action_id, "status": "pass", "coverage": "discharged",
            "tool": "internal-suppression", "tool_version": "0.11.13",
            "selection": "base_lock_matched", "stage": "verify",
            "targets": ["src/app.py"], "reason": "observed_clean"
        }],
        "findings": [],
        "required_incomplete": ["some-required-action"],
        "reasons": ["observed_clean"]
    });
    assert!(plan::validate_v1(&serde_json::to_string(&value).unwrap()).is_err());
    assert!(!schema_contract::valid(&value, &root, &root));

    value["actual"]["required_incomplete"] = json!([]);
    value["actual"].as_object_mut().unwrap().remove("grant_id");
    assert_eq!(
        plan::validate_v1(&serde_json::to_string(&value).unwrap()),
        Err(plan::ValidationError::MissingField("grant_id"))
    );
    assert!(!schema_contract::valid(&value, &root, &root));
}
