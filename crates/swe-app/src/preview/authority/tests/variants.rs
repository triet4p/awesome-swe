//! Additional authority gap, conflict and filtered-output variants.

use std::fs;

use swe_registry::{VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

use super::*;

#[test]
fn authority_resolution_serializes_only_filtered_metadata() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    fixture.write(POLICY_PATH, "enabled = true\n# canary-secret-comment\n");
    let head = fixture.commit("H with canary");
    let res = resolve(request(&fixture, &base, Some(&head)));
    let json = serde_json::to_string(&res).expect("serialize authority");
    assert!(!json.contains("canary"), "{json}");
    assert!(!json.contains("secret-comment"), "{json}");
    assert!(json.contains("\"effective\""), "{json}");
    assert!(json.contains("\"locator\""), "{json}");
    assert!(json.contains("\"digest\""), "{json}");
    assert!(json.contains("\"rejected_proposals\""), "{json}");
}

#[test]
fn non_utf8_committed_catalog_entry_is_a_gap_even_without_a_lock() {
    for with_matching_lock in [false, true] {
        let fixture = Fixture::new();
        let _ = fixture.locked_base();
        fixture.remove(LOCK_PATH);
        fs::write(
            fixture.root.join("rules/BAD.toml"),
            b"id = \"BAD\"\nclaim = \"\xff\xfe\"\n",
        )
        .expect("write non-UTF-8 catalog blob");
        if with_matching_lock {
            refresh_lock(&fixture);
        }
        let base = fixture.commit("B with non-UTF-8 rule");
        let res = resolve(request(&fixture, &base, None));
        let catalog = &res.lanes[&LaneKind::Catalog];
        assert_eq!(
            catalog.status,
            LaneStatus::Gap,
            "{with_matching_lock}: {catalog:?}"
        );
        assert!(
            catalog.reasons.iter().any(|r| r.contains("non-UTF-8")),
            "{:?}",
            catalog.reasons
        );
        assert!(res.records.is_empty(), "no partial Effective catalog");
        assert!(
            res.expected_bindings.is_empty(),
            "no effective expected bindings"
        );
        assert!(res.precedence.is_none());
        assert!(res.catalog_locators.is_empty());
        assert!(
            res.rejected_proposals
                .iter()
                .any(|p| { p.locator == "rules/BAD.toml" && p.reason.contains("non-UTF-8") }),
            "{:?}",
            res.rejected_proposals
        );
    }
}

#[test]
fn expected_bindings_are_suppressed_on_catalog_conflict_or_gap() {
    let fixture = Fixture::new();
    let base = fixture.locked_base();
    // Catalog conflict: caller source competing with the base inventory.
    let extra = rule_text("EXTRA-001", VERIFIER_SCOPE, "floor", "error", true);
    let conflict = resolve(AuthorityRequest {
        root: &fixture.root,
        mode: AuthorityMode::BaseHead {
            base: &base,
            head: None,
            sources: vec![SourceInput {
                locator: "caller-extra.toml".to_string(),
                text: &extra,
            }],
        },
        ruff_applicable: true,
        scope_ref: None,
    });
    assert_eq!(
        conflict.lanes[&LaneKind::Catalog].status,
        LaneStatus::Conflict
    );
    assert!(conflict.expected_bindings.is_empty());
    assert!(conflict.records.is_empty());

    // Catalog gap: committed digest not certified by the base lock.
    fixture.write(
        LOCK_PATH,
        &catalog_lock::render("1.0.4", &"0".repeat(64), 4),
    );
    let base = fixture.commit("B mismatched lock");
    let gap = resolve(request(&fixture, &base, None));
    assert_eq!(gap.lanes[&LaneKind::Catalog].status, LaneStatus::Gap);
    assert!(gap.expected_bindings.is_empty());
    assert!(gap.records.is_empty());
}

fn competing_resolution(
    base: &str,
    root: &std::path::Path,
    sources: Vec<SourceInput<'_>>,
) -> AuthorityResolution {
    resolve(AuthorityRequest {
        root,
        mode: AuthorityMode::BaseHead {
            base,
            head: None,
            sources,
        },
        ruff_applicable: true,
        scope_ref: None,
    })
}

fn assert_both_authorities_named(res: &AuthorityResolution, caller_locators: &[&str]) {
    assert_eq!(res.lanes[&LaneKind::Catalog].status, LaneStatus::Conflict);
    assert!(res.records.is_empty());
    assert!(res.expected_bindings.is_empty());
    let conflict = res
        .conflicts
        .iter()
        .find(|c| c.locators.contains(&"rules/*.toml".to_string()))
        .expect("conflict names the base inventory locator");
    for locator in caller_locators {
        assert!(
            conflict.locators.contains(&locator.to_string()),
            "missing {locator} in {:?}",
            conflict.locators
        );
    }
}

#[test]
fn empty_base_inventory_conflict_names_both_authorities_regardless_of_order() {
    let fixture = Fixture::new();
    fixture.write("sample.py", "VALUE = 1\n");
    let base = fixture.commit("B with empty rules inventory");
    let a = SourceInput {
        locator: "caller-a.toml".to_string(),
        text: &rule_text("EXTRA-001", VERIFIER_SCOPE, "floor", "error", true),
    };
    let b = SourceInput {
        locator: "caller-b.toml".to_string(),
        text: &rule_text(
            "EXTRA-002",
            VERIFIER_SUPPRESSION,
            "project",
            "warning",
            false,
        ),
    };
    let forward = competing_resolution(&base, &fixture.root, vec![a.clone(), b.clone()]);
    let reverse = competing_resolution(&base, &fixture.root, vec![b, a]);
    assert_eq!(forward, reverse, "conflict must be order-independent");
    assert_both_authorities_named(&forward, &["caller-a.toml", "caller-b.toml"]);
    assert_eq!(
        forward.conflicts[0].locators,
        vec![
            "caller-a.toml".to_string(),
            "caller-b.toml".to_string(),
            "rules/*.toml".to_string()
        ]
    );
}

#[test]
fn all_invalid_base_inventory_conflict_names_both_authorities_regardless_of_order() {
    let fixture = Fixture::new();
    fixture.write("sample.py", "VALUE = 1\n");
    fs::create_dir_all(fixture.root.join("rules")).expect("create rules dir");
    fs::write(
        fixture.root.join("rules/BAD.toml"),
        b"id = \"BAD\"\nclaim = \"\xff\xfe\"\n",
    )
    .expect("write non-UTF-8 base rule");
    let base = fixture.commit("B with only non-UTF-8 rules");
    let a = SourceInput {
        locator: "caller-a.toml".to_string(),
        text: &rule_text("EXTRA-001", VERIFIER_SCOPE, "floor", "error", true),
    };
    let b = SourceInput {
        locator: "caller-b.toml".to_string(),
        text: &rule_text(
            "EXTRA-002",
            VERIFIER_SUPPRESSION,
            "project",
            "warning",
            false,
        ),
    };
    let forward = competing_resolution(&base, &fixture.root, vec![a.clone(), b.clone()]);
    let reverse = competing_resolution(&base, &fixture.root, vec![b, a]);
    assert_eq!(forward, reverse, "conflict must be order-independent");
    assert_both_authorities_named(&forward, &["caller-a.toml", "caller-b.toml"]);
    assert_eq!(
        forward.conflicts[0].locators,
        vec![
            "caller-a.toml".to_string(),
            "caller-b.toml".to_string(),
            "rules/*.toml".to_string()
        ]
    );
}
