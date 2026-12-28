use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{Value, json};

use super::*;

const OBSERVATION_FIXTURE: &str = include_str!("../../../fixtures/observer/observation-v1.json");
const ACK_FIXTURE: &str = include_str!("../../../fixtures/observer/ack-v1.json");
const SCHEMA: &str = include_str!("../../../schema/observer-v1.schema.json");

fn observation_value() -> Value {
    serde_json::from_str(OBSERVATION_FIXTURE).expect("observation fixture is JSON")
}

fn decode_value(value: &Value) -> Result<ObservationEnvelope, ObserverContractError> {
    ObservationEnvelope::decode(&serde_json::to_vec(value).expect("fixture JSON serializes"))
}

fn make_unavailable(value: &mut Value, state: &str, reason: &str) {
    let snapshot = value["snapshot"].as_object_mut().expect("snapshot object");
    for field in ["head_ref", "head_oid", "index_oid", "digest", "read_scope"] {
        snapshot.remove(field);
    }
    snapshot.insert("state".to_string(), json!(state));
    snapshot.insert("unavailable_reason".to_string(), json!(reason));
}

#[test]
fn shared_observation_fixture_binds_distinct_event_and_snapshot_identity() {
    let envelope = ObservationEnvelope::decode(OBSERVATION_FIXTURE.as_bytes())
        .expect("the shared v1 fixture is valid");
    assert_eq!(envelope.request_id, "request-21");
    assert_eq!(envelope.producer_id, "producer-session-a");
    assert_eq!(envelope.context.worktree.view, SnapshotView::Worktree);
    assert_eq!(envelope.session.actor.role, "subagent");
    assert_eq!(envelope.capabilities.readiness, Readiness::Degraded);
    assert_eq!(envelope.event.event_id, "event-9");
    assert_eq!(envelope.event.sequence, 9);
    assert_eq!(envelope.event.generation, 4);
    assert_eq!(envelope.snapshot.generation, 3);
    assert_eq!(
        envelope.snapshot.head_ref.as_deref(),
        Some("refs/heads/main")
    );
    assert_eq!(envelope.snapshot.head_oid.as_deref().unwrap().len(), 64);
    assert_eq!(envelope.snapshot.index_oid.as_deref().unwrap().len(), 64);
    assert_eq!(
        envelope.snapshot.read_scope.as_ref().unwrap().kind,
        ReadScopeKind::PathSet
    );
    assert_eq!(envelope.event.completeness, Completeness::Complete);
    assert_ne!(envelope.delivery.delivery_id, envelope.event.event_id);
}

#[test]
fn rejects_unsupported_versions_and_required_capabilities() {
    let mut version = observation_value();
    version["protocol"] = json!("aw-swe-observer/2");
    assert_eq!(
        decode_value(&version),
        Err(ObserverContractError::UnsupportedVersion)
    );

    let mut capability = observation_value();
    capability["capabilities"]["required"]
        .as_array_mut()
        .unwrap()
        .push(json!("observer.execution.v2"));
    assert_eq!(
        decode_value(&capability),
        Err(ObserverContractError::UnsupportedRequiredCapability(
            "observer.execution.v2".to_string()
        ))
    );
}

#[test]
fn rejects_dangling_assignment_binding_and_accepts_absent_binding() {
    let mut dangling = observation_value();
    dangling["caller_binding"] = json!({ "work_id": "work-42" });
    assert!(decode_value(&dangling).is_err());

    let mut unbound = observation_value();
    unbound.as_object_mut().unwrap().remove("caller_binding");
    assert!(decode_value(&unbound).is_ok());
}

#[test]
fn accepts_optional_extensions_and_unknown_optional_capabilities() {
    let mut value = observation_value();
    value["capabilities"]["optional"]
        .as_array_mut()
        .unwrap()
        .push(json!("future.optional.v2"));
    value["extensions"]["future.example.extra"] = json!({ "note": "ignored" });
    assert!(decode_value(&value).is_ok());
}

#[test]
fn acknowledgement_confirms_receipt_only_and_rejects_completion_claims() {
    let ack = ObservationAck::decode(ACK_FIXTURE.as_bytes()).expect("ack fixture is valid");
    assert_eq!(ack.status, AckStatus::Received);
    assert_ne!(ack.ack_id, ack.event_id);

    let mut execution_claim: Value = serde_json::from_str(ACK_FIXTURE).unwrap();
    execution_claim["code_execution"] = json!("completed");
    assert!(ObservationAck::decode(&serde_json::to_vec(&execution_claim).unwrap()).is_err());

    let mut handoff_claim: Value = serde_json::from_str(ACK_FIXTURE).unwrap();
    handoff_claim["status"] = json!("handoff_succeeded");
    assert!(ObservationAck::decode(&serde_json::to_vec(&handoff_claim).unwrap()).is_err());
}

#[test]
fn ref_move_and_oid_change_are_observable_even_when_tree_digest_is_unchanged() {
    let baseline = ObservationEnvelope::decode(OBSERVATION_FIXTURE.as_bytes()).unwrap();
    let mut moved = observation_value();
    moved["snapshot"]["head_ref"] = json!("refs/heads/feature");
    moved["snapshot"]["head_oid"] = json!("b".repeat(40));
    moved["snapshot"]["index_oid"] = json!("c".repeat(64));
    let moved = decode_value(&moved).expect("SHA-1 and SHA-256 object IDs are accepted");

    assert_ne!(baseline.snapshot.head_ref, moved.snapshot.head_ref);
    assert_ne!(baseline.snapshot.head_oid, moved.snapshot.head_oid);
    assert_eq!(baseline.snapshot.digest, moved.snapshot.digest);
    assert_eq!(moved.snapshot.head_oid.as_deref().unwrap().len(), 40);
}

#[test]
fn rejects_available_snapshot_without_scope_or_full_identity() {
    let mut no_scope = observation_value();
    no_scope["snapshot"]
        .as_object_mut()
        .unwrap()
        .remove("read_scope");
    assert!(decode_value(&no_scope).is_err());

    let mut duplicate_view = observation_value();
    duplicate_view["snapshot"]["view"] = json!("head");
    assert!(decode_value(&duplicate_view).is_err());

    let mut no_ref = observation_value();
    no_ref["snapshot"]
        .as_object_mut()
        .unwrap()
        .remove("head_ref");
    assert!(decode_value(&no_ref).is_err());

    let mut short_oid = observation_value();
    short_oid["snapshot"]["head_oid"] = json!("a".repeat(39));
    assert!(decode_value(&short_oid).is_err());
}

#[test]
fn rejects_whitespace_and_c1_control_actor_ids() {
    let mut whitespace = observation_value();
    whitespace["session"]["actor"]["actor_id"] = json!("   ");
    assert!(decode_value(&whitespace).is_err());

    let mut c1_control = observation_value();
    c1_control["session"]["actor"]["actor_id"] = json!("worker\u{0085}");
    assert!(decode_value(&c1_control).is_err());
}

#[test]
fn rejects_oversized_messages_and_invalid_snapshot_states() {
    assert_eq!(
        ObservationEnvelope::decode(&vec![b' '; MAX_MESSAGE_BYTES + 1]),
        Err(ObserverContractError::MessageTooLarge)
    );

    let mut stale_with_data = observation_value();
    stale_with_data["snapshot"]["state"] = json!("stale");
    assert!(decode_value(&stale_with_data).is_err());

    let mut stale = observation_value();
    make_unavailable(&mut stale, "stale", "ref_changed");
    assert!(decode_value(&stale).is_ok());

    let mut missing = observation_value();
    make_unavailable(&mut missing, "missing", "snapshot_not_captured");
    missing["event"]["completeness"] = json!("missing");
    missing["event"]["path_hints"] = json!([]);
    assert!(decode_value(&missing).is_ok());

    let mut no_reason = observation_value();
    make_unavailable(&mut no_reason, "missing", "snapshot_not_captured");
    no_reason["snapshot"]
        .as_object_mut()
        .unwrap()
        .remove("unavailable_reason");
    assert!(decode_value(&no_reason).is_err());

    let mut escaping_hint = observation_value();
    escaping_hint["event"]["path_hints"][0] = json!("../outside");
    assert!(decode_value(&escaping_hint).is_err());
}

#[test]
fn schema_property_sets_match_serialized_observation_and_ack_shapes() {
    let schema: Value = serde_json::from_str(SCHEMA).expect("observer schema is JSON");
    let observation =
        serde_json::to_value(ObservationEnvelope::decode(OBSERVATION_FIXTURE.as_bytes()).unwrap())
            .unwrap();
    let ack =
        serde_json::to_value(ObservationAck::decode(ACK_FIXTURE.as_bytes()).unwrap()).unwrap();
    assert_schema_shape(
        &observation,
        &schema["definitions"]["ObservationEnvelope"],
        &schema,
    );
    assert_schema_shape(&ack, &schema["definitions"]["ObservationAck"], &schema);
    assert_eq!(
        schema["definitions"]["ObservationEnvelope"]["properties"]["protocol"]["const"],
        json!(PROTOCOL_VERSION)
    );

    let mut stale = observation_value();
    make_unavailable(&mut stale, "stale", "ref_changed");
    let stale = serde_json::to_value(decode_value(&stale).unwrap()).unwrap();
    assert_schema_shape(
        &stale,
        &schema["definitions"]["ObservationEnvelope"],
        &schema,
    );

    let available_fields: BTreeSet<String> = observation["snapshot"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let unavailable_fields: BTreeSet<String> = stale["snapshot"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let actual_fields: BTreeSet<String> = available_fields
        .union(&unavailable_fields)
        .cloned()
        .collect();
    let declared_fields: BTreeSet<String> = schema["definitions"]["Snapshot"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(actual_fields, declared_fields);
}

fn assert_schema_shape(value: &Value, node: &Value, root: &Value) {
    if let Some(choices) = node.get("oneOf").and_then(Value::as_array) {
        let matching = choices
            .iter()
            .find(|choice| schema_type_matches(value, choice, root))
            .expect("model value has a matching schema branch");
        assert_schema_shape(value, matching, root);
        return;
    }
    if let Some(reference) = node.get("$ref").and_then(Value::as_str) {
        let name = reference
            .strip_prefix("#/definitions/")
            .expect("schema reference is local");
        assert_schema_shape(value, &root["definitions"][name], root);
        return;
    }
    if let Some(allowed) = node.get("enum").and_then(Value::as_array) {
        assert!(
            allowed.contains(value),
            "model value is outside the schema enum"
        );
    }
    if node["type"] == "object" {
        let actual = value
            .as_object()
            .expect("schema object matches model object");
        if node["additionalProperties"] == json!(false) {
            let properties = node["properties"]
                .as_object()
                .expect("strict schema object has properties");
            assert!(
                actual.keys().all(|name| properties.contains_key(name)),
                "model field is not declared by schema"
            );
            for required in node["required"].as_array().expect("required list exists") {
                assert!(actual.contains_key(required.as_str().expect("field is string")));
            }
            for (name, value) in actual {
                assert_schema_shape(value, &properties[name], root);
            }
        }
    }
    if node["type"] == "array" {
        let values = value.as_array().expect("schema array matches model array");
        if let Some(maximum) = node["maxItems"].as_u64() {
            assert!(values.len() as u64 <= maximum);
        }
        if let Some(items) = node.get("items") {
            for item in values {
                assert_schema_shape(item, items, root);
            }
        }
    }
}

fn schema_type_matches(value: &Value, node: &Value, root: &Value) -> bool {
    if let Some(reference) = node.get("$ref").and_then(Value::as_str) {
        let Some(name) = reference.strip_prefix("#/definitions/") else {
            return false;
        };
        return schema_type_matches(value, &root["definitions"][name], root);
    }
    if let Some(choices) = node.get("oneOf").and_then(Value::as_array) {
        return choices
            .iter()
            .any(|choice| schema_type_matches(value, choice, root));
    }
    match node.get("type").and_then(Value::as_str) {
        Some("null") => value.is_null(),
        Some("string") => value.is_string(),
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("integer") => value.as_i64().is_some() || value.as_u64().is_some(),
        Some("boolean") => value.is_boolean(),
        Some(_) => false,
        None => node
            .get("enum")
            .and_then(Value::as_array)
            .is_none_or(|allowed| allowed.contains(value)),
    }
}

#[test]
fn schema_enum_values_match_rust_contract_tokens() {
    fn values<T: Serialize>(values: &[T]) -> BTreeSet<String> {
        values
            .iter()
            .map(|value| {
                serde_json::to_value(value)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }
    fn schema_values(schema: &Value, name: &str) -> BTreeSet<String> {
        schema["definitions"][name]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_string())
            .collect()
    }
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    assert_eq!(
        schema_values(&schema, "Readiness"),
        values(&[Readiness::Ready, Readiness::Degraded, Readiness::NotReady])
    );
    assert_eq!(
        schema_values(&schema, "SnapshotView"),
        values(&[
            SnapshotView::Head,
            SnapshotView::Index,
            SnapshotView::Worktree
        ])
    );
    assert_eq!(
        schema_values(&schema, "SnapshotState"),
        values(&[
            SnapshotState::Available,
            SnapshotState::Missing,
            SnapshotState::Stale
        ])
    );
    assert_eq!(
        schema_values(&schema, "ReadScopeKind"),
        values(&[ReadScopeKind::WholeView, ReadScopeKind::PathSet])
    );
    assert_eq!(
        schema_values(&schema, "ReadScopeCompleteness"),
        values(&[
            ReadScopeCompleteness::Complete,
            ReadScopeCompleteness::Partial
        ])
    );
    assert_eq!(
        schema_values(&schema, "Completeness"),
        values(&[
            Completeness::Complete,
            Completeness::HintsOnly,
            Completeness::Truncated,
            Completeness::Missing
        ])
    );
    assert_eq!(
        schema_values(&schema, "EventKind"),
        values(&[
            EventKind::FilesChanged,
            EventKind::WorktreeChanged,
            EventKind::ReconcileRequired
        ])
    );
    assert_eq!(
        schema_values(&schema, "AckStatus"),
        values(&[
            AckStatus::Received,
            AckStatus::Duplicate,
            AckStatus::Rejected,
            AckStatus::ReconcileRequired
        ])
    );
}
