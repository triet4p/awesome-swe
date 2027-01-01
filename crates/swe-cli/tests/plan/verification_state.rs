//! Public opt-in verification state contract for `aw-swe plan`.
//! Cold default stays byte-identical to M3 v1; opt-in emits a separate
//! versioned report with explicit ran/reused/joined/miss_gap provenance.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use swe_report::plan;

use super::fixture::{CANARY, Fixture};

static STATE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn stdout_text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("plan stdout UTF-8")
}

fn report_json(output: &Output) -> Value {
    serde_json::from_str(&stdout_text(output)).expect("plan stdout is one JSON object")
}

fn state_path(label: &str) -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    workspace.join(".tmp").join(format!(
        "aw-swe-verification-{label}-{}-{}",
        std::process::id(),
        STATE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

fn state_root(label: &str) -> PathBuf {
    let root = state_path(label);
    fs::create_dir_all(&root).expect("caller-owned state root");
    root
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

fn pinned_spec(fixture: &Fixture) -> Value {
    let mut spec = fixture.spec_json("deadline");
    spec["runner"]["digest"] = json!(sha256_hex(
        &fs::read(&fixture.tool).expect("read pinned runner executable")
    ));
    spec
}

/// Caller-owned scratch disjoint from the trusted tool root and candidate:
/// the identity contract refuses an executable that resolves inside scratch.
fn opt_in_spec(fixture: &Fixture, state: &Path) -> PathBuf {
    let mut spec = pinned_spec(fixture);
    let scratch = state.with_file_name(format!(
        "{}-scratch",
        state.file_name().expect("state dir name").to_string_lossy()
    ));
    fs::create_dir_all(&scratch).expect("disjoint caller scratch");
    spec["scratch"] = json!(scratch.to_string_lossy());
    let path = scratch.join("runner.json");
    fs::write(&path, serde_json::to_vec_pretty(&spec).expect("spec JSON"))
        .expect("write opt-in spec");
    path
}

fn opt_in_args(fixture: &Fixture, spec: &Path, state: &Path) -> Vec<String> {
    let mut args = fixture.bound_args();
    args.push("--execute".to_string());
    args.push("--runner-spec".to_string());
    args.push(spec.to_string_lossy().to_string());
    args.push("--verification-state".to_string());
    args.push(state.to_string_lossy().to_string());
    args.push("--json".to_string());
    args
}

fn str_args(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

fn state_bytes(root: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for entry in fs::read_dir(root).expect("state root readable") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            bytes.extend(state_bytes(&path));
        } else if path.is_file() {
            bytes.extend(fs::read(&path).expect("state file readable"));
        }
    }
    bytes
}

fn origins(value: &Value) -> Vec<String> {
    value["actual"]["provenance"]
        .as_array()
        .expect("provenance array")
        .iter()
        .map(|row| row["origin"].as_str().expect("origin string").to_string())
        .collect()
}

#[test]
fn verification_state_cold_default_has_no_state_io_and_v1_compat() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let state = state_path("cold");

    let mut plan_only_args = fixture.bound_args();
    plan_only_args.push("--verification-state".to_string());
    plan_only_args.push(state.to_string_lossy().to_string());
    plan_only_args.push("--json".to_string());
    // Plan-only with the flag must be a parse-level usage error, not a grant
    // substitute and not state IO.
    let plan_only = fixture.run_plan(&str_args(&plan_only_args));
    assert_eq!(plan_only.status.code(), Some(2));
    assert!(!plan_only.status.success());

    let spec = fixture.write_spec(pinned_spec(fixture));
    let mut cold_args = fixture.bound_args();
    cold_args.push("--execute".to_string());
    cold_args.push("--runner-spec".to_string());
    cold_args.push(spec.to_string_lossy().to_string());
    cold_args.push("--json".to_string());
    let cold = fixture.run_plan(&str_args(&cold_args));
    assert_eq!(
        cold.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let value = report_json(&cold);
    assert_eq!(value["schema"], "aw-swe-plan/1");
    assert_eq!(value["actual"]["schema"], "aw-swe-plan-actual/1");
    assert!(value.get("extensions").is_none());
    assert_eq!(
        plan::validate_v1(&stdout_text(&cold)),
        Ok(serde_json::from_value(value).unwrap())
    );
    assert!(
        !state.exists(),
        "cold default must not create verification state"
    );
}

#[test]
fn verification_state_opt_in_provenance_text_json_and_canary_isolation() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let state = state_root("hit");
    let spec = opt_in_spec(fixture, &state);
    let args = opt_in_args(fixture, &spec, &state);

    let first = fixture.run_plan(&str_args(&args));
    assert_eq!(
        first.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first_json = report_json(&first);
    assert_eq!(first_json["schema"], "aw-swe-plan-verification/1");
    assert_eq!(
        first_json["actual"]["schema"],
        "aw-swe-plan-actual-verification/1"
    );
    assert_eq!(first_json["actual"]["authority"], "execution_shadow_only");
    assert_eq!(first_json["actual"]["verification_state"]["enabled"], true);
    assert_eq!(
        plan::validate_verification_v1(&stdout_text(&first)),
        Ok(serde_json::from_value(first_json.clone()).unwrap())
    );
    assert!(origins(&first_json).contains(&"ran".to_string()));
    assert!(
        first_json["actual"]["runner"]["process_count"]
            .as_u64()
            .unwrap()
            > 0
    );

    let second = fixture.run_plan(&str_args(&args));
    assert_eq!(
        second.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let second_json = report_json(&second);
    assert_eq!(
        plan::validate_verification_v1(&stdout_text(&second)),
        Ok(serde_json::from_value(second_json.clone()).unwrap())
    );
    let origins = origins(&second_json);
    assert!(
        origins.contains(&"reused".to_string()),
        "expected reused provenance, got {origins:?}"
    );
    assert_eq!(second_json["actual"]["runner"]["process_count"], 0);
    assert_eq!(
        second_json["actual"]["executed"], first_json["actual"]["executed"],
        "reused observation must preserve execution rows"
    );
    assert_eq!(
        second_json["actual"]["findings"],
        first_json["actual"]["findings"]
    );
    let reused = second_json["actual"]["provenance"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["origin"] == "reused")
        .expect("reused row");
    assert!(
        reused["original_run_ref"]
            .as_str()
            .is_some_and(|value| value.starts_with("run:caller-"))
    );
    assert!(reused["identity_hash"].as_str().is_some());

    // Text mode on the same equivalent input must agree with the JSON report.
    let text_args = opt_in_args(fixture, &spec, &state);
    let text_output = fixture.run_plan(&str_args(&text_args[..text_args.len() - 1]));
    let text = stdout_text(&text_output);
    assert!(text.contains("origin=reused"), "{text}");
    assert!(text.contains("original_run_ref=run:caller-"), "{text}");
    assert!(text.contains("authority: execution_shadow_only"), "{text}");

    let canary = state_bytes(&state);
    assert!(!String::from_utf8_lossy(&canary).contains(CANARY));
    assert!(!text.contains(CANARY));
    assert!(!String::from_utf8_lossy(&second.stderr).contains(CANARY));
}

#[test]
fn verification_state_missing_or_changed_grant_is_miss_gap_with_zero_spawn() {
    let _guard = Fixture::guard();
    let fixture = Fixture::shared();
    let state = state_root("miss-gap");
    let spec = opt_in_spec(fixture, &state);
    let seeded = fixture.run_plan(&str_args(&opt_in_args(fixture, &spec, &state)));
    assert_eq!(seeded.status.code(), Some(2));
    let records_before = state_bytes(&state);

    let mut missing_args = fixture.bound_args();
    missing_args.push("--execute".to_string());
    missing_args.push("--verification-state".to_string());
    missing_args.push(state.to_string_lossy().to_string());
    missing_args.push("--json".to_string());
    let missing = fixture.run_plan(&str_args(&missing_args));
    assert_eq!(missing.status.code(), Some(2));
    let missing_json = report_json(&missing);
    assert_eq!(missing_json["schema"], "aw-swe-plan-verification/1");
    assert!(
        origins(&missing_json)
            .iter()
            .all(|origin| origin == "miss_gap")
    );
    assert_eq!(missing_json["actual"]["runner"]["process_count"], 0);
    assert_eq!(
        state_bytes(&state),
        records_before,
        "miss-gap must not write verification state"
    );

    let mut changed = pinned_spec(fixture);
    changed["permissions"]["native"] = json!(false);
    let changed_spec = fixture.write_spec(changed);
    let changed_run = fixture.run_plan(&str_args(&opt_in_args(fixture, &changed_spec, &state)));
    assert_eq!(changed_run.status.code(), Some(2));
    let changed_json = report_json(&changed_run);
    assert_eq!(changed_json["actual"]["status"], "incomplete");
    assert_eq!(changed_json["actual"]["runner"]["process_count"], 0);
    assert!(
        origins(&changed_json)
            .iter()
            .all(|origin| origin == "miss_gap")
    );
}
