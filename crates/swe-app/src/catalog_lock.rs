//! Deterministic rendering of `aw-swe.lock` and the digest of
//! the catalog inventory it certifies. The inventory is every
//! regular `rules/*.toml` file present under the target root
//! after vendoring; the digest frames each file's relative path
//! and raw contents with unsigned 64-bit little-endian lengths
//! so adding, removing, or changing any file changes it.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use swe_model::LockSection;

use crate::CheckOutcome;
use crate::base_bindings::{self, BaseBindingsError, failure};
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
/// Ruff version is the embedded minimum (`>=`), never probed
/// from the environment at write time.
pub(crate) fn render(version: &str, digest: &str, files: usize) -> String {
    format!(
        "schema = 1\naw_swe = \"{version}\"\n\n[catalog]\ndigest = \"{digest}\"\nfiles = {files}\n\n[tools.ruff]\nversion = \"{}\"\n",
        swe_adapter::ruff::RUFF_VERSION
    )
}

/// Repository-relative path of the lock artifact.
pub(crate) const LOCK_PATH: &str = "aw-swe.lock";

#[derive(Debug, Deserialize)]
struct LockToml {
    schema: Option<i64>,
    catalog: Option<LockCatalog>,
    tools: Option<LockTools>,
}

#[derive(Debug, Deserialize)]
struct LockCatalog {
    digest: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LockTools {
    ruff: Option<LockRuff>,
}

#[derive(Debug, Deserialize)]
struct LockRuff {
    version: Option<String>,
}

/// The fields of a parsed lock that consumers read. A missing
/// digest or Ruff version stays `None` here; whether that is an
/// error depends on the consumer (see [`verify_at_base`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedLock {
    pub(crate) catalog_digest: Option<String>,
    pub(crate) ruff_version: Option<String>,
}

/// Parse lock text in the deterministic v1 form. Malformed TOML
/// and any schema other than `1` are errors naming the lock.
pub(crate) fn parse_lock(text: &str) -> Result<ParsedLock, String> {
    let parsed: LockToml = toml::from_str(text).map_err(|err| err.to_string())?;
    if parsed.schema != Some(1) {
        return Err(format!(
            "unsupported schema {:?} (expected 1)",
            parsed.schema
        ));
    }
    let non_empty = |value: Option<String>| {
        value.filter(|v| !v.trim().is_empty() && !v.chars().any(|c| c.is_whitespace()))
    };
    Ok(ParsedLock {
        catalog_digest: non_empty(parsed.catalog.and_then(|c| c.digest)),
        ruff_version: non_empty(
            parsed
                .tools
                .and_then(|tools| tools.ruff)
                .and_then(|ruff| ruff.version),
        ),
    })
}

/// The expected minimum Ruff version at a resolved base commit.
/// When a lock is present at the base, the version comes only
/// from the lock: a malformed lock or a missing `[tools.ruff]`
/// version is an error naming `aw-swe.lock`, never a fallback
/// to `tools/ruff.lock`. Without a lock, the legacy
/// `tools/ruff.lock` minimum is read unchanged.
pub(crate) fn expected_ruff_version_at_base(
    dir: &Path,
    base_oid: &str,
) -> Result<String, BaseBindingsError> {
    if let Some(text) = base_bindings::read_regular_text_optional(dir, base_oid, LOCK_PATH)? {
        let parsed = parse_lock(&text).map_err(|err| {
            failure(
                LOCK_PATH,
                format!("malformed lock at base {base_oid}: {err}"),
            )
        })?;
        return parsed.ruff_version.ok_or_else(|| {
            failure(
                LOCK_PATH,
                format!("missing [tools.ruff] version in {LOCK_PATH} at base {base_oid}"),
            )
        });
    }
    let text = base_bindings::read_regular_text(dir, base_oid, base_bindings::RUFF_LOCK_PATH)?;
    swe_adapter::ruff::version_from_lock(&text).ok_or_else(|| {
        failure(
            base_bindings::RUFF_LOCK_PATH,
            format!("no quoted Ruff version pinned at base {base_oid}"),
        )
    })
}

/// Verification of the lock present at one base commit, as
/// recorded on the check report. `status` is `matched`,
/// `mismatch`, or `invalid`; `reasons` are the incompleteness
/// reasons the verification itself contributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockVerification {
    pub(crate) status: String,
    pub(crate) catalog_expected: Option<String>,
    pub(crate) catalog_actual: Option<String>,
    pub(crate) ruff_expected: Option<String>,
    pub(crate) reasons: Vec<String>,
}

fn committed_actual(dir: &Path, base_oid: &str) -> Result<String, String> {
    let files = swe_context::inventory::committed_inventory_at_oid(dir, base_oid)
        .map_err(|err| err.to_string())?;
    let inventory: Vec<InventoryFile> = files
        .into_iter()
        .map(|file| (file.path, file.content))
        .collect();
    Ok(digest(&inventory))
}

/// Verify the lock at a resolved base commit against the
/// committed catalog blobs in that commit's tree. Returns `None`
/// when no lock is present at the base (the legacy path). The
/// Ruff version is required only when `ruff_applicable`; its
/// absence then marks the lock `invalid` without adding a reason
/// here, because loading the expected version already records
/// the incompleteness naming `aw-swe.lock`.
pub(crate) fn verify_at_base(
    dir: &Path,
    base_oid: &str,
    ruff_applicable: bool,
) -> Option<LockVerification> {
    let text = match base_bindings::read_regular_text_optional(dir, base_oid, LOCK_PATH) {
        Ok(Some(text)) => text,
        Ok(None) => return None,
        Err(err) => {
            return Some(LockVerification {
                status: "invalid".to_string(),
                catalog_expected: None,
                catalog_actual: committed_actual(dir, base_oid).ok(),
                ruff_expected: None,
                reasons: vec![err.to_string()],
            });
        }
    };
    let invalid = |reason: String, expected: Option<String>| LockVerification {
        status: "invalid".to_string(),
        catalog_expected: expected,
        catalog_actual: committed_actual(dir, base_oid).ok(),
        ruff_expected: None,
        reasons: vec![reason],
    };
    let parsed = match parse_lock(&text) {
        Ok(parsed) => parsed,
        Err(err) => {
            return Some(invalid(
                format!("{LOCK_PATH} at base {base_oid}: malformed lock: {err}"),
                None,
            ));
        }
    };
    let ruff_expected = if ruff_applicable {
        parsed.ruff_version.clone()
    } else {
        None
    };
    let mut reasons: Vec<String> = Vec::new();
    let mut status = "matched";
    let catalog_actual = match committed_actual(dir, base_oid) {
        Ok(actual) => Some(actual),
        Err(err) => {
            reasons.push(format!(
                "{LOCK_PATH} at base {base_oid}: cannot read committed catalog inventory: {err}"
            ));
            status = "invalid";
            None
        }
    };
    match (&parsed.catalog_digest, &catalog_actual) {
        (None, _) => {
            reasons.push(format!(
                "{LOCK_PATH} at base {base_oid}: missing [catalog] digest"
            ));
            status = "invalid";
        }
        (Some(expected), Some(actual)) if expected != actual => {
            reasons.push(format!(
                "{LOCK_PATH} catalog digest mismatch at base {base_oid}: \
                 expected {expected}, actual {actual}"
            ));
            status = "mismatch";
        }
        _ => {}
    }
    if ruff_applicable && parsed.ruff_version.is_none() {
        status = "invalid";
    }
    Some(LockVerification {
        status: status.to_string(),
        catalog_expected: parsed.catalog_digest,
        catalog_actual,
        ruff_expected,
        reasons,
    })
}

/// Structured lock result for `doctor` over a directory snapshot.
/// `status` is `matched`, `mismatch`, `not_pinned`, or `invalid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LockResult {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_digest: Option<String>,
    pub snapshot_source: String,
}

fn directory_actual(root: &Path) -> Option<String> {
    read_inventory(&root.join("rules"))
        .ok()
        .map(|files| digest(&files))
}

/// One verified directory lock and the parsed fields from the same read.
/// Consumers that also need the pin use this helper so verification and
/// pin extraction cannot observe different bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirectoryLock {
    pub(crate) result: LockResult,
    pub(crate) parsed: Option<ParsedLock>,
}

/// Verify the lock beside a directory snapshot's `rules/`
/// inventory from one read, returning the structured result, the
/// parsed lock from those exact bytes, and (for `mismatch` and
/// `invalid`) the reason a named finding should carry.
pub(crate) fn verify_directory_parsed(root: &Path) -> (DirectoryLock, Option<String>) {
    let result = |status: &str, expected: Option<String>, actual: Option<String>| LockResult {
        status: status.to_string(),
        expected_digest: expected,
        actual_digest: actual,
        snapshot_source: "directory".to_string(),
    };
    let lock_path = root.join(LOCK_PATH);
    let text = match fs::read(&lock_path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                return (
                    DirectoryLock {
                        result: result("invalid", None, directory_actual(root)),
                        parsed: None,
                    },
                    Some(format!("{LOCK_PATH}: not valid UTF-8")),
                );
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (
                DirectoryLock {
                    result: result("not_pinned", None, None),
                    parsed: None,
                },
                None,
            );
        }
        Err(err) => {
            return (
                DirectoryLock {
                    result: result("invalid", None, directory_actual(root)),
                    parsed: None,
                },
                Some(format!("{LOCK_PATH}: cannot read: {err}")),
            );
        }
    };
    let parsed = match parse_lock(&text) {
        Ok(parsed) => parsed,
        Err(err) => {
            return (
                DirectoryLock {
                    result: result("invalid", None, directory_actual(root)),
                    parsed: None,
                },
                Some(format!("{LOCK_PATH}: malformed lock: {err}")),
            );
        }
    };
    let Some(expected) = parsed.catalog_digest.clone() else {
        return (
            DirectoryLock {
                result: result("invalid", None, directory_actual(root)),
                parsed: Some(parsed),
            },
            Some(format!("{LOCK_PATH}: missing [catalog] digest")),
        );
    };
    let verified = DirectoryLock {
        result: result("invalid", Some(expected.clone()), None),
        parsed: Some(parsed),
    };
    match read_inventory(&root.join("rules")) {
        Ok(files) => {
            let actual = digest(&files);
            if actual == expected {
                (
                    DirectoryLock {
                        result: result("matched", Some(expected), Some(actual)),
                        ..verified
                    },
                    None,
                )
            } else {
                let reason = format!(
                    "{LOCK_PATH} catalog digest mismatch: expected {expected}, actual {actual}"
                );
                (
                    DirectoryLock {
                        result: result("mismatch", Some(expected), Some(actual)),
                        ..verified
                    },
                    Some(reason),
                )
            }
        }
        Err(err) => (
            verified,
            Some(format!(
                "{LOCK_PATH}: cannot read catalog inventory beside the lock: {err}"
            )),
        ),
    }
}

/// Verify the lock beside a directory snapshot's `rules/`
/// inventory. Returns the structured result and, for `mismatch`
/// and `invalid`, the reason a named finding should carry.
pub(crate) fn verify_directory(root: &Path) -> (LockResult, Option<String>) {
    let (verified, reason) = verify_directory_parsed(root);
    (verified.result, reason)
}

/// Merge a base-lock verification into a finished check outcome:
/// its reasons make the report incomplete, and the lock section
/// records the observed Ruff version from the check's own Ruff
/// run (never a second probe). A verification with no lock at the
/// base leaves the outcome byte-identical to the legacy report.
pub(crate) fn attach_lock_verification(
    mut outcome: CheckOutcome,
    verification: Option<&LockVerification>,
) -> CheckOutcome {
    let Some(verification) = verification else {
        return outcome;
    };
    if !verification.reasons.is_empty() {
        outcome.report = outcome
            .report
            .merge_parts(Vec::new(), Vec::new(), &verification.reasons);
    }
    let ruff_observed = outcome
        .report
        .runs()
        .iter()
        .find(|run| run.tool == "ruff")
        .and_then(|run| run.version.clone());
    let mut status = verification.status.clone();
    if status == "matched"
        && let (Some(expected), Some(observed)) = (&verification.ruff_expected, &ruff_observed)
        && !swe_adapter::ruff::version_at_least(observed, expected)
    {
        status = "mismatch".to_string();
    }
    outcome.report = outcome.report.with_lock(LockSection {
        status,
        catalog_expected: verification.catalog_expected.clone(),
        catalog_actual: verification.catalog_actual.clone(),
        ruff_expected: verification.ruff_expected.clone(),
        ruff_observed,
    });
    outcome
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
