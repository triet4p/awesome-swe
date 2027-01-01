use std::fs;
use std::path::PathBuf;

use super::fixture::{ScopedStore, identity, lookup, observation, producer, publish};
use crate::planning::run_store::{PublishOutcome, PublishSkipReason, StoreRoots, cleanup};

#[test]
fn untrusted_state_root_is_rejected() {
    let base = ScopedStore::new("untrusted");
    let id = identity(&["src"]);
    let producer = producer();
    let obs = observation(&["src"]);

    let mut roots = base.roots.clone();
    // 1. State root inside candidate H.
    roots.state_root = roots.candidate_root.join("cache");
    fs::create_dir_all(&roots.state_root).expect("create inside candidate");
    let inside_h = StoreRoots {
        state_root: roots.state_root.clone(),
        ..base.roots.clone()
    };
    assert_eq!(
        publish(
            &ScopedStore {
                roots: inside_h.clone(),
                limits: base.limits
            },
            &id,
            &producer,
            &obs
        ),
        PublishOutcome::Skipped(PublishSkipReason::UntrustedRoot)
    );
    assert_eq!(
        lookup(
            &ScopedStore {
                roots: inside_h,
                limits: base.limits
            },
            &id,
            &producer
        ),
        None
    );

    // 2. State root equal to / overlapping the receipt root.
    let overlap_receipt = StoreRoots {
        state_root: base.roots.receipt_root.clone(),
        ..base.roots.clone()
    };
    assert_eq!(
        publish(
            &ScopedStore {
                roots: overlap_receipt.clone(),
                limits: base.limits
            },
            &id,
            &producer,
            &obs
        ),
        PublishOutcome::Skipped(PublishSkipReason::UntrustedRoot)
    );
    assert_eq!(
        lookup(
            &ScopedStore {
                roots: overlap_receipt,
                limits: base.limits
            },
            &id,
            &producer
        ),
        None
    );

    // 3. State root parent of all protected roots (reverse overlap).
    let parent = base
        .roots
        .state_root
        .parent()
        .expect("parent")
        .to_path_buf();
    let parent_overlap = StoreRoots {
        state_root: parent,
        ..base.roots.clone()
    };
    assert_eq!(
        publish(
            &ScopedStore {
                roots: parent_overlap.clone(),
                limits: base.limits
            },
            &id,
            &producer,
            &obs
        ),
        PublishOutcome::Skipped(PublishSkipReason::UntrustedRoot)
    );
    assert_eq!(
        lookup(
            &ScopedStore {
                roots: parent_overlap,
                limits: base.limits
            },
            &id,
            &producer
        ),
        None
    );

    // 4. Lexical `..` alias into candidate H.
    let lexical_alias = StoreRoots {
        state_root: base.roots.candidate_root.join("../candidate"),
        ..base.roots.clone()
    };
    assert_eq!(
        publish(
            &ScopedStore {
                roots: lexical_alias.clone(),
                limits: base.limits
            },
            &id,
            &producer,
            &obs
        ),
        PublishOutcome::Skipped(PublishSkipReason::UntrustedRoot)
    );
    assert_eq!(
        lookup(
            &ScopedStore {
                roots: lexical_alias,
                limits: base.limits
            },
            &id,
            &producer
        ),
        None
    );

    // 5. Relative state root never selects a cache implicitly.
    let relative = StoreRoots {
        state_root: ".swe/cache".into(),
        ..base.roots.clone()
    };
    assert_eq!(
        publish(
            &ScopedStore {
                roots: relative.clone(),
                limits: base.limits
            },
            &id,
            &producer,
            &obs
        ),
        PublishOutcome::Skipped(PublishSkipReason::UntrustedRoot)
    );
    assert_eq!(
        lookup(
            &ScopedStore {
                roots: relative,
                limits: base.limits
            },
            &id,
            &producer
        ),
        None
    );
}

#[test]
fn cleanup_removes_only_own_records_and_leaves_foreign_canary() {
    let mut store = ScopedStore::new("cleanup");
    let first = identity(&["src"]);
    let second = identity(&["src", "tests"]);
    let producer = producer();

    assert!(matches!(
        publish(&store, &first, &producer, &observation(&["src"])),
        PublishOutcome::Stored(_)
    ));
    assert!(matches!(
        publish(&store, &second, &producer, &observation(&["src", "tests"])),
        PublishOutcome::Stored(_)
    ));
    fs::create_dir_all(store.state().join("tmp")).expect("tmp");
    let own_temp = store.state().join("tmp/.run-store-leftover.tmp");
    fs::write(&own_temp, b"half-written").expect("own temp");

    let canaries: Vec<(PathBuf, &[u8])> = vec![
        (store.state().join("foreign.txt"), b"FOREIGN_STATE_CANARY"),
        (
            store.state().join("records/v1/not-own-record.json"),
            b"FOREIGN_RECORD_CANARY",
        ),
        (
            store.roots.receipt_root.join("review.json"),
            b"RECEIPT_CANARY",
        ),
        (
            store.roots.artifacts_root.join("artifact.json"),
            b"ARTIFACT_CANARY",
        ),
        (store.roots.candidate_root.join("user.txt"), b"USER_CANARY"),
    ];
    for (path, bytes) in &canaries {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("canary parent");
        }
        fs::write(path, bytes).expect("canary");
    }

    store.limits.max_records = 1;
    let report = cleanup(&store.roots, store.limits);
    assert_eq!(report.deleted_records, 1);
    assert_eq!(report.deleted_temp_files, 1);
    assert_eq!(report.remaining_records, 1);
    assert!(!report.scope_rejected);
    assert!(!own_temp.exists());

    for (path, bytes) in &canaries {
        assert_eq!(
            fs::read(path).ok().as_deref(),
            Some(*bytes),
            "canary {path:?} was touched"
        );
    }
    // One own record remains and still verifies; the pruned one is a miss.
    let surviving =
        lookup(&store, &first, &producer).or_else(|| lookup(&store, &second, &producer));
    assert!(surviving.is_some());
    assert!(
        lookup(&store, &first, &producer).is_none() || lookup(&store, &second, &producer).is_none()
    );
}

#[test]
fn cleanup_rejects_untrusted_scope_without_deleting() {
    let store = ScopedStore::new("cleanup-untrusted");
    let id = identity(&["src"]);
    let producer = producer();
    assert!(matches!(
        publish(&store, &id, &producer, &observation(&["src"])),
        PublishOutcome::Stored(_)
    ));
    let untrusted = StoreRoots {
        state_root: store.roots.candidate_root.join("cache"),
        ..store.roots.clone()
    };
    let report = cleanup(&untrusted, store.limits);
    assert!(report.scope_rejected);
    assert!(store.record_path(&id).exists());
    assert!(lookup(&store, &id, &producer).is_some());
}
