use super::*;

fn pointer(path: &str, sha: &str) -> ReportPointer {
    ReportPointer {
        path: path.to_string(),
        sha256: sha.to_string(),
    }
}

fn evidence_record(criterion: &str, check: &str, digest_char: &str) -> EvidenceRecord {
    EvidenceRecord {
        schema: EVIDENCE_SCHEMA.to_string(),
        kind: "evidence".to_string(),
        work_id: "work-1".to_string(),
        attempt_id: "attempt-1".to_string(),
        criterion_id: criterion.to_string(),
        check: check.to_string(),
        candidate_digest: "a".repeat(64),
        machine_verdict: "pass".to_string(),
        exit_code: Some(0),
        command: Some("cargo test".to_string()),
        report: pointer("reports/crit-1.txt", &"b".repeat(64)),
        evidence_digest: digest_char.repeat(64),
    }
}

#[test]
fn evidence_digest_matches_handwritten_canonical_payload() {
    let record = evidence_record("crit-1", "cargo-test", "c");
    let expected = format!(
        "{{\"schema\":\"aw-swe-receipt-evidence-v1\",\"kind\":\"evidence\",\
         \"work_id\":\"work-1\",\"attempt_id\":\"attempt-1\",\"criterion_id\":\"crit-1\",\
         \"check\":\"cargo-test\",\"candidate_digest\":\"{}\",\"machine_verdict\":\"pass\",\
         \"exit_code\":0,\"command\":\"cargo test\",\
         \"report\":{{\"path\":\"reports/crit-1.txt\",\"sha256\":\"{}\"}}}}",
        "a".repeat(64),
        "b".repeat(64),
    );
    assert_eq!(evidence_canonical_payload(&record), expected);
    let mut hasher = Sha256::new();
    hasher.update(EVIDENCE_DOMAIN);
    hasher.update(expected.as_bytes());
    assert_eq!(evidence_digest(&record), hex(&hasher.finalize()));
    assert_eq!(
        evidence_digest(&record),
        "2f2625377622d6d0504846837b669b37fa1039492070be8f2ffa73748dd6b795"
    );
}

#[test]
fn review_digest_matches_handwritten_canonical_payload() {
    let record = ReviewRecord {
        schema: REVIEW_SCHEMA.to_string(),
        kind: "review".to_string(),
        work_id: "work-1".to_string(),
        attempt_id: "attempt-1".to_string(),
        assessment_id: "assessment-1".to_string(),
        reviewer_id: "reviewer-1".to_string(),
        criterion_set: vec!["crit-1".to_string(), "crit-2".to_string()],
        candidate_digest: "a".repeat(64),
        evidence_digest: "d".repeat(64),
        disposition: "pass".to_string(),
        report: Some(pointer("reports/review.txt", &"e".repeat(64))),
        review_digest: "f".repeat(64),
    };
    let expected = format!(
        "{{\"schema\":\"aw-swe-receipt-review-v1\",\"kind\":\"review\",\
         \"work_id\":\"work-1\",\"attempt_id\":\"attempt-1\",\"assessment_id\":\"assessment-1\",\
         \"reviewer_id\":\"reviewer-1\",\"criterion_set\":[\"crit-1\",\"crit-2\"],\
         \"candidate_digest\":\"{}\",\"evidence_digest\":\"{}\",\"disposition\":\"pass\",\
         \"report\":{{\"path\":\"reports/review.txt\",\"sha256\":\"{}\"}}}}",
        "a".repeat(64),
        "d".repeat(64),
        "e".repeat(64),
    );
    assert_eq!(review_canonical_payload(&record), expected);
    let mut hasher = Sha256::new();
    hasher.update(REVIEW_DOMAIN);
    hasher.update(expected.as_bytes());
    assert_eq!(review_digest(&record), hex(&hasher.finalize()));
    assert_eq!(
        review_digest(&record),
        "ba26dffb76161bb0a654eaf47f2b3a98b73f870668672c6e1300d277b32326d5"
    );
}

#[test]
fn evidence_set_digest_is_order_independent_and_matches_handwritten_payload() {
    let first = evidence_record("crit-1", "cargo-test", "1");
    let second = evidence_record("crit-2", "docs-check", "2");
    let payload = format!("[\"{}\",\"{}\"]", "1".repeat(64), "2".repeat(64));
    let mut hasher = Sha256::new();
    hasher.update(EVIDENCE_SET_DOMAIN);
    hasher.update(payload.as_bytes());
    let expected = hex(&hasher.finalize());
    assert_eq!(
        evidence_set_digest(&[second.clone(), first.clone()]),
        expected
    );
    assert_eq!(evidence_set_digest(&[first, second]), expected);
    assert_eq!(
        expected,
        "5abbce1d53b37e532ea7daaecd63169e7c68513799b880d4e66c71388b075df0"
    );
}

#[test]
fn self_declared_authority_field_is_rejected_not_believed() {
    let text = r#"{"schema":"aw-swe-receipt-evidence-v1","kind":"evidence",
        "work_id":"work-1","attempt_id":"attempt-1","criterion_id":"crit-1",
        "check":"cargo-test","candidate_digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "machine_verdict":"pass","exit_code":0,"authority":"reviewer",
        "report":{"path":"reports/crit-1.txt","sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
        "evidence_digest":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}"#;
    let err = parse_evidence(text).expect_err("authority claim must be rejected");
    assert_eq!(err.reason, "invalid-evidence");
}
