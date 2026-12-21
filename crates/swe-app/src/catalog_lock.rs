//! Deterministic rendering of `aw-swe.lock` and the digest of
//! the catalog inventory it certifies. The inventory is every
//! regular `rules/*.toml` file present under the target root
//! after vendoring; the digest frames each file's relative path
//! and raw contents with unsigned 64-bit little-endian lengths
//! so adding, removing, or changing any file changes it.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::catalog_init::CatalogInitError;

/// The written lock file in a [`crate::catalog_init::CatalogInitReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogLockEntry {
    /// Path of the lock file inside the target root.
    pub path: PathBuf,
    /// Hex sha256 digest of the certified inventory.
    pub digest: String,
}

/// One inventory file: its repository-relative path
/// (`rules/<name>.toml`) and raw contents.
pub(crate) type InventoryFile = (String, Vec<u8>);

/// Read the inventory: every regular `rules/*.toml` file under
/// `rules_dir`, sorted by relative path bytes. Symbolic links,
/// subdirectories, and non-`.toml` names are not inventory.
pub(crate) fn read_inventory(rules_dir: &Path) -> Result<Vec<InventoryFile>, CatalogInitError> {
    let entries = fs::read_dir(rules_dir).map_err(|err| {
        CatalogInitError::Incomplete(format!("cannot read `{}`: {err}", rules_dir.display()))
    })?;
    let mut files: Vec<InventoryFile> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| {
            CatalogInitError::Incomplete(format!(
                "cannot read entry in `{}`: {err}",
                rules_dir.display()
            ))
        })?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".toml") {
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(|err| {
            CatalogInitError::Incomplete(format!("cannot inspect `{}`: {err}", path.display()))
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            continue;
        }
        let contents = fs::read(&path).map_err(|err| {
            CatalogInitError::Incomplete(format!("cannot read `{}`: {err}", path.display()))
        })?;
        files.push((format!("rules/{name}"), contents));
    }
    files.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
    Ok(files)
}

/// Sha256 hex digest over the length-framed inventory sequence:
/// for each file in relative-path byte order, the path length
/// (`u64` little-endian), the path bytes, the content length
/// (`u64` little-endian), and the raw contents.
pub(crate) fn digest(files: &[InventoryFile]) -> String {
    let mut ordered: Vec<&InventoryFile> = files.iter().collect();
    ordered.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
    let mut hasher = Sha256::new();
    for (rel_path, contents) in ordered {
        hasher.update((rel_path.len() as u64).to_le_bytes());
        hasher.update(rel_path.as_bytes());
        hasher.update((contents.len() as u64).to_le_bytes());
        hasher.update(contents.as_slice());
    }
    format!("{:x}", hasher.finalize())
}

/// Render the lock in its deterministic v1 form: fixed key
/// order, LF line endings, exactly one trailing newline. The
/// Ruff version is the embedded pin, never probed from the
/// environment at write time.
pub(crate) fn render(version: &str, digest: &str, files: usize) -> String {
    format!(
        "schema = 1\naw_swe = \"{version}\"\n\n[catalog]\ndigest = \"{digest}\"\nfiles = {files}\n\n[tools.ruff]\nversion = \"{}\"\n",
        swe_adapter::ruff::RUFF_VERSION
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog_init::{CatalogSelection, init_catalog};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn empty_inventory_digests_to_the_sha256_of_nothing() {
        assert_eq!(
            digest(&[]),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn digest_frames_sorted_paths_and_contents() {
        let files: Vec<InventoryFile> = vec![
            ("rules/B.toml".to_string(), b"second\n".to_vec()),
            ("rules/A.toml".to_string(), b"first\n".to_vec()),
        ];
        // Independent framing per the format definition.
        let mut hasher = Sha256::new();
        for (rel, contents) in [
            ("rules/A.toml", b"first\n".as_slice()),
            ("rules/B.toml", b"second\n".as_slice()),
        ] {
            hasher.update((rel.len() as u64).to_le_bytes());
            hasher.update(rel.as_bytes());
            hasher.update((contents.len() as u64).to_le_bytes());
            hasher.update(contents);
        }
        let expected = format!("{:x}", hasher.finalize());
        assert_eq!(digest(&files), expected);

        let mut tampered = files.clone();
        tampered[0].1[0] ^= 0x01;
        assert_ne!(digest(&tampered), expected, "one changed byte re-digests");

        let mut extended = files.clone();
        extended.push(("rules/C.toml".to_string(), b"extra\n".to_vec()));
        assert_ne!(digest(&extended), expected, "an added file re-digests");
    }

    #[test]
    fn render_is_the_deterministic_v1_layout() {
        let rendered = render("1.2.3", "abc123", 7);
        let expected = format!(
            "schema = 1\naw_swe = \"1.2.3\"\n\n[catalog]\ndigest = \"abc123\"\nfiles = 7\n\n[tools.ruff]\nversion = \"{}\"\n",
            swe_adapter::ruff::RUFF_VERSION
        );
        assert_eq!(rendered, expected);
        assert!(rendered.ends_with('\n') && !rendered.ends_with("\n\n"));
        assert!(!rendered.contains('\r'));
    }

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn inventory_lists_regular_toml_files_sorted_by_relative_path() {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "aw-swe-catalog-lock-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        let rules = dir.join("rules");
        fs::create_dir_all(&rules).expect("create rules dir");
        fs::write(rules.join("B.toml"), b"b\n").expect("write B");
        fs::write(rules.join("A.toml"), b"a\n").expect("write A");
        fs::write(rules.join("notes.txt"), b"not a rule\n").expect("write notes");
        fs::create_dir(rules.join("DIR.toml")).expect("create dir");
        let files = read_inventory(&rules).expect("inventory reads");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(
            files,
            vec![
                ("rules/A.toml".to_string(), b"a\n".to_vec()),
                ("rules/B.toml".to_string(), b"b\n".to_vec()),
            ]
        );
    }

    struct LockTestRoot {
        root: PathBuf,
    }

    impl LockTestRoot {
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-lock-init-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test root");
            Self { root }
        }

        fn lock_path(&self) -> PathBuf {
            self.root.join("aw-swe.lock")
        }

        fn lock_text(&self) -> String {
            fs::read_to_string(self.lock_path()).expect("lock reads")
        }

        /// Digest recomputed straight from disk, framing per the
        /// format definition, without the production digest code.
        fn recomputed_digest(&self) -> String {
            let rules = self.root.join("rules");
            let mut names: Vec<String> = fs::read_dir(&rules)
                .expect("read rules dir")
                .map(|entry| {
                    entry
                        .expect("rules entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .filter(|name| name.ends_with(".toml"))
                .collect();
            names.sort();
            let mut hasher = Sha256::new();
            for name in names {
                let rel = format!("rules/{name}");
                let contents = fs::read(rules.join(&name)).expect("rule reads");
                hasher.update((rel.len() as u64).to_le_bytes());
                hasher.update(rel.as_bytes());
                hasher.update((contents.len() as u64).to_le_bytes());
                hasher.update(&contents);
            }
            format!("{:x}", hasher.finalize())
        }
    }

    impl Drop for LockTestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn clean_init_writes_a_deterministic_lock() {
        let test = LockTestRoot::new();
        let report = init_catalog(&test.root, &CatalogSelection::All, false, "1.0.0")
            .expect("init succeeds");
        let lock = report.lock.as_ref().expect("clean init writes the lock");
        assert_eq!(lock.path, test.lock_path());
        assert_eq!(lock.digest, test.recomputed_digest());
        assert!(!report.has_conflicts());
        let text = test.lock_text();
        assert!(
            text.starts_with("schema = 1\naw_swe = \"1.0.0\"\n"),
            "{text}"
        );
        assert!(
            text.contains(&format!("digest = \"{}\"\n", lock.digest)),
            "{text}"
        );
        assert!(text.contains("files = 15\n"), "{text}");
        assert!(text.ends_with('\n') && !text.ends_with("\n\n"), "{text:?}");

        let rerun = init_catalog(&test.root, &CatalogSelection::All, false, "1.0.0")
            .expect("rerun succeeds");
        assert_eq!(test.lock_text(), text, "second init is byte-identical");
        assert_eq!(rerun.lock.expect("lock reported").digest, lock.digest);

        let dest = test.root.join("rules/HYG-001.toml");
        let mut bytes = fs::read(&dest).expect("vendored file reads");
        bytes[0] ^= 0x01;
        fs::write(&dest, &bytes).expect("tamper vendored file");
        assert_ne!(test.recomputed_digest(), lock.digest, "one byte re-digests");
    }

    #[test]
    fn trigger_lock_certifies_the_subset_inventory_present() {
        let test = LockTestRoot::new();
        let trigger = CatalogSelection::Trigger(vec!["git".to_string()]);
        let report = init_catalog(&test.root, &trigger, false, "1.0.0").expect("init succeeds");
        let lock = report.lock.expect("clean init writes the lock");
        assert!(
            test.lock_text().contains("files = 7\n"),
            "{}",
            test.lock_text()
        );
        assert_eq!(lock.digest, test.recomputed_digest());

        fs::write(test.root.join("rules/EXTRA-999.toml"), b"extra = true\n")
            .expect("add stray rule file");
        assert_ne!(
            test.recomputed_digest(),
            lock.digest,
            "an added rules/*.toml file changes the recomputed digest"
        );
    }

    #[test]
    fn conflict_run_leaves_the_lock_untouched_until_forced() {
        let test = LockTestRoot::new();
        init_catalog(&test.root, &CatalogSelection::All, false, "1.0.0").expect("first init");
        let lock_before = test.lock_text();
        let dest = test.root.join("rules/HYG-001.toml");
        fs::write(&dest, b"hand edited\n").expect("hand edit");

        let report =
            init_catalog(&test.root, &CatalogSelection::All, false, "1.0.0").expect("rerun");
        assert!(report.has_conflicts());
        assert!(report.lock.is_none(), "conflict run writes no lock");
        assert_eq!(test.lock_text(), lock_before, "lock is not overwritten");
        let value = serde_json::to_value(&report).expect("report serializes");
        assert!(
            value
                .as_object()
                .expect("report object")
                .get("lock")
                .is_none(),
            "lock key is absent when not updated: {value}"
        );

        let report =
            init_catalog(&test.root, &CatalogSelection::All, true, "1.0.0").expect("forced");
        assert!(!report.has_conflicts());
        let lock = report.lock.expect("forced run rewrites the lock");
        assert_eq!(lock.digest, test.recomputed_digest());
        assert_eq!(
            test.lock_text(),
            lock_before,
            "forced lock matches restored files"
        );
    }

    #[test]
    fn differing_lock_is_a_conflict_until_forced() {
        let test = LockTestRoot::new();
        let only = CatalogSelection::Only(vec!["DEP-004".to_string()]);
        init_catalog(&test.root, &only, false, "1.0.0").expect("first init");
        let generated = test.lock_text();
        let hand_edited = format!("{generated}# hand note\n");
        fs::write(test.lock_path(), &hand_edited).expect("hand-edit lock");

        let report = init_catalog(&test.root, &only, false, "1.0.0").expect("rerun succeeds");
        assert!(report.has_conflicts(), "differing lock conflicts");
        assert!(report.lock_conflict);
        assert!(report.lock.is_none());
        assert_eq!(
            test.lock_text(),
            hand_edited,
            "hand-edited lock stays intact"
        );

        let report = init_catalog(&test.root, &only, true, "1.0.0").expect("forced");
        assert!(!report.has_conflicts());
        assert!(report.lock.is_some());
        assert_eq!(test.lock_text(), generated);
    }
}
