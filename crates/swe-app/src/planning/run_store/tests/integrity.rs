use std::fs;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::fixture::{
    ScopedStore, allowed_outcome, digest, identity, lookup, observation, producer, publish,
};
use crate::planning::native::NativeStatus;
use crate::planning::run_store::{PublishOutcome, PublishSkipReason, RUN_STORE_SCHEMA_VERSION};

#[test]
fn publish_then_lookup_reuses_verified_allowlisted_record() {
    let store = ScopedStore::new("happy");
    let id = identity(&["src"]);
    let producer = producer();
    let obs = observation(&["src"]);

    let published = publish(&store, &id, &producer, &obs);
    let recorded = match published {
        PublishOutcome::Stored(record) => *record,
        PublishOutcome::Skipped(reason) => panic!("publish skipped: {reason:?}"),
    };
    assert_eq!(recorded.schema_version, RUN_STORE_SCHEMA_VERSION);
    assert_eq!(recorded.identity_canonical, id.canonical);
    assert_eq!(recorded.identity_lookup_hash, id.lookup_key().to_hex());
    assert_eq!(recorded.producer, producer);
    assert_eq!(recorded.outcome, allowed_outcome(&obs));
    assert_eq!(lookup(&store, &id, &producer), Some(recorded));

    // Different requested targets produce a different T01 identity and miss.
    let other_id = identity(&["src", "tests"]);
    assert_eq!(lookup(&store, &other_id, &producer), None);
}

#[test]
fn crash_before_commit_leaves_no_readable_record() {
    let store = ScopedStore::new("crash");
    let id = identity(&["src"]);
    let producer = producer();
    let obs = observation(&["src"]);
    let target = store.record_path(&id);

    fs::create_dir_all(store.state().join("tmp")).expect("tmp dir");
    let pending = store.state().join("tmp/.run-store-crash.tmp");
    fs::write(&pending, b"{\"schema_version\":1,\"body\":").expect("pending bytes");
    assert!(!target.exists());
    assert_eq!(lookup(&store, &id, &producer), None);

    // A clean publish after the crash commits one readable record.
    assert!(matches!(
        publish(&store, &id, &producer, &obs),
        PublishOutcome::Stored(_)
    ));
    assert!(lookup(&store, &id, &producer).is_some());
}

#[test]
fn wrong_schema_record_is_miss_without_migration() {
    let store = ScopedStore::new("wrong-schema");
    let id = identity(&["src"]);
    let producer = producer();
    let target = store.record_path(&id);
    fs::create_dir_all(target.parent().expect("records dir")).expect("create");

    let mut foreign: Value =
        serde_json::from_slice(&lookup_fixture_bytes("seed-schema", &id, &producer))
            .expect("seed json");
    foreign["schema_version"] = Value::from(99u32);
    let foreign_bytes = serde_json::to_vec(&foreign).expect("foreign json");
    fs::write(&target, &foreign_bytes).expect("write foreign schema");

    assert_eq!(lookup(&store, &id, &producer), None);
    // Lookup must not migrate, overwrite, or delete the foreign record.
    assert_eq!(fs::read(&target).expect("foreign preserved"), foreign_bytes);
}

fn lookup_fixture_bytes(
    label: &str,
    id: &crate::planning::run_identity::RunIdentity,
    producer: &crate::planning::run_store::ProducerBinding,
) -> Vec<u8> {
    let seed = ScopedStore::new(label);
    let outcome = publish(&seed, id, producer, &observation(&["src"]));
    assert!(matches!(outcome, PublishOutcome::Stored(_)));
    fs::read(seed.record_path(id)).expect("seed record bytes")
}

#[test]
fn corrupt_forged_or_malformed_records_are_rejected() {
    let store = ScopedStore::new("corrupt");
    let id = identity(&["src"]);
    let producer = producer();
    let target = store.record_path(&id);
    fs::create_dir_all(target.parent().expect("records dir")).expect("create");
    let baseline = lookup_fixture_bytes("seed-corrupt", &id, &producer);

    // 1. Byte corruption breaks record_digest.
    let mut corrupted = baseline.clone();
    let last = corrupted.len() - 1;
    corrupted[last] ^= 0x01;
    fs::write(&target, &corrupted).expect("corrupt");
    assert_eq!(lookup(&store, &id, &producer), None);

    // 2. Valid record_digest on a forged producer binding still fails
    //    producer/binding verification.
    let mut forged: Value = serde_json::from_slice(&baseline).expect("json");
    forged["body"]["producer_id"] = Value::from("forged-producer");
    let body_bytes = serde_json::to_vec(&forged["body"]).expect("body");
    forged["record_digest"] = Value::from(hex(Sha256::digest(body_bytes)));
    fs::write(&target, serde_json::to_vec(&forged).expect("forged")).expect("write forged");
    assert_eq!(lookup(&store, &id, &producer), None);

    // 3. Unknown raw-output field is rejected by deny_unknown_fields.
    let mut injected: Value = serde_json::from_slice(&baseline).expect("json");
    injected["body"]["raw_stdout"] = Value::from("Ruff found E501");
    fs::write(&target, serde_json::to_vec(&injected).expect("injected")).expect("write injected");
    assert_eq!(lookup(&store, &id, &producer), None);

    // 4. Truncated / malformed JSON.
    fs::write(&target, &baseline[..baseline.len() / 2]).expect("truncate");
    assert_eq!(lookup(&store, &id, &producer), None);

    // 5. Untrusted producer binding never yields an identity.
    let mut untrusted = producer.clone();
    untrusted.trust_source = crate::planning::native::PolicySource::HeadProposal;
    assert_eq!(lookup(&store, &id, &untrusted), None);
    assert!(matches!(
        publish(&store, &id, &untrusted, &observation(&["src"])),
        PublishOutcome::Skipped(PublishSkipReason::InvalidProducer)
    ));

    // 6. Lookup hash collision (different canonical, same hash) is rejected
    //    even when the committed record itself is intact.
    fs::write(&target, &baseline).expect("restore valid record");
    assert!(lookup(&store, &id, &producer).is_some());
    let mut collided = id.clone();
    collided.canonical.push(' ');
    assert_eq!(collided.lookup_key(), id.lookup_key());
    assert_eq!(lookup(&store, &collided, &producer), None);
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[test]
fn quota_and_write_failure_degrade_to_clean_miss() {
    let mut store = ScopedStore::new("quota");
    let first = identity(&["src"]);
    let second = identity(&["src", "tests"]);
    let producer = producer();
    assert!(matches!(
        publish(&store, &first, &producer, &observation(&["src"])),
        PublishOutcome::Stored(_)
    ));
    store.limits.max_records = 1;
    assert_eq!(
        publish(&store, &second, &producer, &observation(&["src", "tests"])),
        PublishOutcome::Skipped(PublishSkipReason::QuotaExceeded)
    );
    assert!(!store.record_path(&second).exists());
    assert_eq!(lookup(&store, &second, &producer), None);

    // Narrow write failure: tmp directory is a file, so temp creation fails.
    let fail_store = ScopedStore::new("write-fail");
    fs::write(fail_store.state().join("tmp"), b"occupied").expect("blocking file");
    let id = identity(&["src"]);
    assert!(matches!(
        publish(&fail_store, &id, &producer, &observation(&["src"])),
        PublishOutcome::Skipped(PublishSkipReason::WriteFailed)
            | PublishOutcome::Skipped(PublishSkipReason::LockContention)
    ));
    assert!(!fail_store.record_path(&id).exists());
    assert_eq!(lookup(&fail_store, &id, &producer), None);
}

#[test]
fn canary_secret_and_raw_output_are_never_persisted() {
    let store = ScopedStore::new("canary");
    let id = identity(&["src"]);
    let producer = producer();
    let secret = "CANARY_SECRET_TOKEN_9f83d2";
    let raw_output = "CANARY_RAW_STDOUT_E501 line 12";
    let user_path = "C:\\Users\\canary\\secret.env";

    let mut obs = observation(&["src"]);
    obs.status = NativeStatus::ObservedFinding;
    obs.findings.push(crate::planning::native::NativeFinding {
        obligation_index: 0,
        tool: crate::planning::native::NativeTool::RuffLintFormat,
        rule_id: Some("E501".into()),
        version: "0.11.13".into(),
        severity: "error".into(),
        path: "src/mod.py".into(),
        line: 12,
        column: 1,
        end_line: None,
        end_column: None,
        message: format!("{secret} {raw_output} {user_path}"),
        candidate: obs.candidate.clone(),
    });
    obs.collected_nodes.push(format!("{secret}:node"));
    obs.failure = Some(crate::planning::native::FailureRecord {
        phase: crate::planning::native::FailurePhase::Parse,
        reason: format!("{secret} {raw_output}"),
    });
    obs.tool_executable = Some(user_path.to_string());

    assert!(matches!(
        publish(&store, &id, &producer, &obs),
        PublishOutcome::Stored(_)
    ));
    let bytes = fs::read(store.record_path(&id)).expect("committed bytes");
    let text = String::from_utf8(bytes).expect("utf8");
    for canary in [secret, raw_output, user_path] {
        assert!(
            !text.contains(canary),
            "canary {canary:?} leaked into persisted record"
        );
    }
    let value: Value = serde_json::from_str(&text).expect("json");
    let body = value["body"].as_object().expect("body object");
    for forbidden in [
        "message",
        "stdout",
        "stderr",
        "argv",
        "env",
        "config",
        "raw_output",
    ] {
        assert!(
            !body.contains_key(forbidden),
            "forbidden raw field {forbidden:?} persisted in record body"
        );
    }
    assert_eq!(value["body"]["finding_count"], Value::from(1));
    assert_eq!(value["body"]["blocker_count"], Value::from(1));
    assert_eq!(digest("trusted-policy-v1"), producer.policy_digest);
}

#[cfg(windows)]
#[test]
fn same_process_second_handle_lock_is_miss() {
    use std::os::windows::fs::OpenOptionsExt;

    let store = ScopedStore::new("windows-lock");
    let id = identity(&["src"]);
    let producer = producer();
    assert!(matches!(
        publish(&store, &id, &producer, &observation(&["src"])),
        PublishOutcome::Stored(_)
    ));
    let handle = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(store.record_path(&id))
        .expect("exclusive handle");
    assert_eq!(lookup(&store, &id, &producer), None);
    drop(handle);
    assert!(lookup(&store, &id, &producer).is_some());
}

#[test]
fn directory_at_record_path_degrades_to_miss() {
    let store = ScopedStore::new("dir-collision");
    let id = identity(&["src"]);
    let producer = producer();
    let target = store.record_path(&id);
    fs::create_dir_all(&target).expect("directory at record path");
    assert_eq!(lookup(&store, &id, &producer), None);
    assert!(matches!(
        publish(&store, &id, &producer, &observation(&["src"])),
        PublishOutcome::Skipped(PublishSkipReason::AlreadyPresent)
            | PublishOutcome::Skipped(PublishSkipReason::WriteFailed)
    ));
}
