//! Vendor the catalog embedded in the binary into a repository's
//! `rules/` directory and record a lock beside it. The embedded
//! catalog is the only source: the worktree `rules/` tree is
//! never read as a source, no file is deleted, and nothing is
//! written outside `<root>/rules/` except `<root>/aw-swe.lock`.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use swe_registry::{embedded_catalog, parse_record};

use crate::catalog_lock::{self, CatalogLockEntry};

/// Which embedded records to vendor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogSelection {
    /// Every record in the embedded catalog.
    All,
    /// Only the records with these ids.
    Only(Vec<String>),
    /// Only the records carrying at least one of these triggers.
    Trigger(Vec<String>),
}

/// One vendored file in a [`CatalogInitReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogFileEntry {
    /// Rule record id, as in the record's `id` field.
    pub id: String,
    /// Destination path inside the target root's `rules/` directory.
    pub path: PathBuf,
}

/// The outcome of one vendoring run: where it wrote, the binary
/// version whose embedded catalog was the source, and the
/// per-file disposition of every selected record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogInitReport {
    /// Repository root the records were vendored into.
    pub root: PathBuf,
    /// Version of the binary whose embedded catalog was vendored.
    pub version: String,
    /// Records created, or overwritten under `--force`.
    pub written: Vec<CatalogFileEntry>,
    /// Records already identical to the embedded contents.
    pub unchanged: Vec<CatalogFileEntry>,
    /// Records whose existing file differs and was left untouched.
    pub conflicts: Vec<CatalogFileEntry>,
    /// The lock file written (or already current) by this run,
    /// with the digest of the inventory it certifies. Absent
    /// from the serialized report when no lock was updated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<CatalogLockEntry>,
    /// True when an existing `aw-swe.lock` differs from the lock
    /// this run would generate and was left untouched because
    /// `force` is not set.
    #[serde(skip)]
    pub lock_conflict: bool,
}

impl CatalogInitReport {
    /// True when at least one existing file differs from the
    /// embedded contents and was kept, or the existing lock
    /// differs from the generated lock and was kept.
    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty() || self.lock_conflict
    }
}

/// Why a vendoring run did not complete. `Usage` names a bad
/// selection (unknown id or trigger) and is detected before
/// anything is written; `Incomplete` names a root or destination
/// that cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogInitError {
    Usage(String),
    Incomplete(String),
}

impl fmt::Display for CatalogInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) | Self::Incomplete(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for CatalogInitError {}

struct EmbeddedRecord {
    id: String,
    file_name: String,
    contents: &'static str,
    triggers: Vec<String>,
}

fn embedded_records() -> Result<Vec<EmbeddedRecord>, CatalogInitError> {
    let mut records = Vec::new();
    for (name, text) in embedded_catalog() {
        let stem = name.strip_suffix(".toml").ok_or_else(|| {
            CatalogInitError::Incomplete(format!(
                "embedded catalog entry `{name}` is not a `.toml` file name"
            ))
        })?;
        if stem.is_empty() || stem.contains('/') || stem.contains('\\') {
            return Err(CatalogInitError::Incomplete(format!(
                "embedded catalog entry `{name}` is not a plain file name"
            )));
        }
        let parsed = parse_record(*name, text);
        let Some(record) = parsed.record else {
            let detail = parsed
                .diagnostics
                .iter()
                .find(|diagnostic| diagnostic.is_error())
                .map_or_else(String::new, |diagnostic| {
                    format!(": {}", diagnostic.message)
                });
            return Err(CatalogInitError::Incomplete(format!(
                "embedded catalog record `{name}` did not parse{detail}"
            )));
        };
        if record.id != stem {
            return Err(CatalogInitError::Incomplete(format!(
                "embedded catalog record `{name}` has id `{}`; file name and id differ",
                record.id
            )));
        }
        records.push(EmbeddedRecord {
            id: record.id,
            file_name: (*name).to_string(),
            contents: text,
            triggers: record.trigger,
        });
    }
    Ok(records)
}

fn valid_ids(records: &[EmbeddedRecord]) -> Vec<String> {
    records.iter().map(|record| record.id.clone()).collect()
}

fn valid_triggers(records: &[EmbeddedRecord]) -> Vec<String> {
    records
        .iter()
        .flat_map(|record| record.triggers.iter())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn unknown_values<'a>(requested: &'a [String], valid: &[String]) -> Vec<&'a str> {
    let mut unknowns: Vec<&str> = Vec::new();
    for value in requested {
        if !valid.iter().any(|candidate| candidate == value) && !unknowns.contains(&value.as_str())
        {
            unknowns.push(value);
        }
    }
    unknowns
}

/// Check a selection against the embedded catalog without writing
/// anything: an unknown id or trigger is a usage error naming the
/// valid values.
pub fn validate_selection(selection: &CatalogSelection) -> Result<(), CatalogInitError> {
    resolve_selection(selection).map(|_| ())
}

fn resolve_selection(
    selection: &CatalogSelection,
) -> Result<Vec<EmbeddedRecord>, CatalogInitError> {
    let records = embedded_records()?;
    match selection {
        CatalogSelection::All => Ok(records),
        CatalogSelection::Only(ids) => {
            if ids.is_empty() {
                return Err(CatalogInitError::Usage(
                    "`--only` selects no record ids".to_string(),
                ));
            }
            let valid = valid_ids(&records);
            let unknowns = unknown_values(ids, &valid);
            if !unknowns.is_empty() {
                return Err(CatalogInitError::Usage(format!(
                    "unknown `--only` id(s): {}; valid ids: {}",
                    unknowns.join(", "),
                    valid.join(", ")
                )));
            }
            let wanted: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
            Ok(records
                .into_iter()
                .filter(|record| wanted.contains(record.id.as_str()))
                .collect())
        }
        CatalogSelection::Trigger(triggers) => {
            if triggers.is_empty() {
                return Err(CatalogInitError::Usage(
                    "`--trigger` selects no triggers".to_string(),
                ));
            }
            let valid = valid_triggers(&records);
            let unknowns = unknown_values(triggers, &valid);
            if !unknowns.is_empty() {
                return Err(CatalogInitError::Usage(format!(
                    "unknown `--trigger` value(s): {}; valid triggers: {}",
                    unknowns.join(", "),
                    valid.join(", ")
                )));
            }
            let wanted: BTreeSet<&str> = triggers.iter().map(String::as_str).collect();
            Ok(records
                .into_iter()
                .filter(|record| {
                    record
                        .triggers
                        .iter()
                        .any(|trigger| wanted.contains(trigger.as_str()))
                })
                .collect())
        }
    }
}

#[derive(PartialEq)]
enum PlannedState {
    Missing,
    Unchanged,
    Differing,
}

struct Planned {
    entry: CatalogFileEntry,
    contents: &'static str,
    state: PlannedState,
}

/// Vendor the selected embedded records into `<root>/rules/`.
///
/// A missing destination is created, a destination identical to
/// the embedded contents is reported unchanged, and a differing
/// destination is reported as a conflict and left untouched
/// unless `force` is set, in which case it is overwritten. The
/// root must already exist; only `<root>/rules/` may be created,
/// plus `<root>/aw-swe.lock` on a conflict-free run. A bad
/// selection or unusable root fails before anything is written.
///
/// The lock certifies the inventory present after vendoring.
/// It is written only when no vendored file conflicts. An
/// existing lock whose bytes differ from the generated lock is
/// itself a conflict unless `force` is set; in either conflict
/// case the existing lock (if any) is left byte-for-byte intact
/// and the report carries no lock entry.
pub fn init_catalog(
    root: &Path,
    selection: &CatalogSelection,
    force: bool,
    version: &str,
) -> Result<CatalogInitReport, CatalogInitError> {
    let records = resolve_selection(selection)?;

    match fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => {
            return Err(CatalogInitError::Incomplete(format!(
                "root `{}` is not a directory",
                root.display()
            )));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CatalogInitError::Incomplete(format!(
                "root `{}` does not exist",
                root.display()
            )));
        }
        Err(err) => {
            return Err(CatalogInitError::Incomplete(format!(
                "cannot inspect root `{}`: {err}",
                root.display()
            )));
        }
    }

    let rules_dir = root.join("rules");
    match fs::symlink_metadata(&rules_dir) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(CatalogInitError::Incomplete(format!(
                "`{}` is a symbolic link; refusing to write through it",
                rules_dir.display()
            )));
        }
        Ok(metadata) if !metadata.is_dir() => {
            return Err(CatalogInitError::Incomplete(format!(
                "`{}` is not a directory",
                rules_dir.display()
            )));
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(CatalogInitError::Incomplete(format!(
                "cannot inspect `{}`: {err}",
                rules_dir.display()
            )));
        }
    }

    // Inspect any existing lock before writing anything, for the
    // same reason: a symbolic link or unreadable lock fails the
    // run without a partial tree. Its bytes are compared with
    // the generated lock only after vendoring, once the
    // inventory the lock certifies is final.
    let lock_path = root.join("aw-swe.lock");
    let existing_lock: Option<Vec<u8>> = match fs::symlink_metadata(&lock_path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(CatalogInitError::Incomplete(format!(
                "`{}` is a symbolic link; refusing to write through it",
                lock_path.display()
            )));
        }
        Ok(metadata) if !metadata.is_file() => {
            return Err(CatalogInitError::Incomplete(format!(
                "`{}` is not a regular file",
                lock_path.display()
            )));
        }
        Ok(_) => Some(fs::read(&lock_path).map_err(|err| {
            CatalogInitError::Incomplete(format!("cannot read `{}`: {err}", lock_path.display()))
        })?),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(CatalogInitError::Incomplete(format!(
                "cannot inspect `{}`: {err}",
                lock_path.display()
            )));
        }
    };

    // Classify every destination before writing anything, so an
    // unreadable or non-regular destination fails the run without
    // a partial tree beyond the declared `rules/` directory.
    let mut planned: Vec<Planned> = Vec::new();
    for record in records {
        let dest = rules_dir.join(&record.file_name);
        let state = match fs::symlink_metadata(&dest) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(CatalogInitError::Incomplete(format!(
                    "`{}` is a symbolic link; refusing to write through it",
                    dest.display()
                )));
            }
            Ok(metadata) if !metadata.is_file() => {
                return Err(CatalogInitError::Incomplete(format!(
                    "`{}` is not a regular file",
                    dest.display()
                )));
            }
            Ok(_) => {
                let existing = fs::read(&dest).map_err(|err| {
                    CatalogInitError::Incomplete(format!("cannot read `{}`: {err}", dest.display()))
                })?;
                if existing == record.contents.as_bytes() {
                    PlannedState::Unchanged
                } else {
                    PlannedState::Differing
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => PlannedState::Missing,
            Err(err) => {
                return Err(CatalogInitError::Incomplete(format!(
                    "cannot inspect `{}`: {err}",
                    dest.display()
                )));
            }
        };
        planned.push(Planned {
            entry: CatalogFileEntry {
                id: record.id,
                path: dest,
            },
            contents: record.contents,
            state,
        });
    }

    if !rules_dir.exists() {
        fs::create_dir(&rules_dir).map_err(|err| {
            CatalogInitError::Incomplete(format!("cannot create `{}`: {err}", rules_dir.display()))
        })?;
    }

    let mut report = CatalogInitReport {
        root: root.to_path_buf(),
        version: version.to_string(),
        written: Vec::new(),
        unchanged: Vec::new(),
        conflicts: Vec::new(),
        lock: None,
        lock_conflict: false,
    };
    for plan in planned {
        match plan.state {
            PlannedState::Unchanged => report.unchanged.push(plan.entry),
            PlannedState::Differing if !force => report.conflicts.push(plan.entry),
            PlannedState::Missing | PlannedState::Differing => {
                fs::write(&plan.entry.path, plan.contents).map_err(|err| {
                    CatalogInitError::Incomplete(format!(
                        "cannot write `{}`: {err}",
                        plan.entry.path.display()
                    ))
                })?;
                report.written.push(plan.entry);
            }
        }
    }

    // Write the lock only on a conflict-free run, certifying the
    // inventory as it stands after vendoring. A differing
    // existing lock is a conflict of its own unless `force` is
    // set; either way a conflicted run leaves it untouched.
    if report.conflicts.is_empty() {
        let inventory = catalog_lock::read_inventory(&rules_dir)?;
        let digest = catalog_lock::digest(&inventory);
        let generated = catalog_lock::render(version, &digest, inventory.len());
        let entry = CatalogLockEntry {
            path: lock_path.clone(),
            digest,
        };
        match &existing_lock {
            Some(existing) if existing.as_slice() == generated.as_bytes() => {
                report.lock = Some(entry);
            }
            Some(_) if !force => {
                report.lock_conflict = true;
            }
            _ => {
                fs::write(&lock_path, &generated).map_err(|err| {
                    CatalogInitError::Incomplete(format!(
                        "cannot write `{}`: {err}",
                        lock_path.display()
                    ))
                })?;
                report.lock = Some(entry);
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRoot {
        root: PathBuf,
    }

    impl TestRoot {
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|dur| dur.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-catalog-init-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test root");
            Self { root }
        }

        fn rules_dir(&self) -> PathBuf {
            self.root.join("rules")
        }

        fn lock_path(&self) -> PathBuf {
            self.root.join("aw-swe.lock")
        }

        /// Recompute the inventory digest straight from the
        /// files on disk, framing per the lock format definition,
        /// without using the production digest code.
        fn recomputed_digest(&self) -> String {
            let mut names: Vec<String> = fs::read_dir(self.rules_dir())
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
                let contents = fs::read(self.rules_dir().join(&name)).expect("rule reads");
                hasher.update((rel.len() as u64).to_le_bytes());
                hasher.update(rel.as_bytes());
                hasher.update((contents.len() as u64).to_le_bytes());
                hasher.update(&contents);
            }
            format!("{:x}", hasher.finalize())
        }

        fn vendored_ids(&self) -> Vec<String> {
            let mut names: Vec<String> = match fs::read_dir(self.rules_dir()) {
                Ok(entries) => entries
                    .map(|entry| {
                        entry
                            .expect("read rules entry")
                            .file_name()
                            .to_string_lossy()
                            .into_owned()
                    })
                    .collect(),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(err) => panic!("read rules dir: {err}"),
            };
            names.sort();
            names
                .iter()
                .map(|name| name.strip_suffix(".toml").unwrap_or(name).to_string())
                .collect()
        }

        fn embedded_contents(id: &str) -> &'static str {
            embedded_catalog()
                .iter()
                .find(|(name, _)| *name == format!("{id}.toml"))
                .map(|(_, text)| *text)
                .expect("embedded record")
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn ids(entries: &[CatalogFileEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.id.as_str()).collect()
    }

    #[test]
    fn default_selection_writes_the_whole_embedded_catalog() {
        let test = TestRoot::new();
        let report = init_catalog(&test.root, &CatalogSelection::All, false, "9.9.9-test")
            .expect("init succeeds");

        assert_eq!(report.root, test.root);
        assert_eq!(report.version, "9.9.9-test");
        assert_eq!(report.written.len(), 15);
        assert!(report.unchanged.is_empty());
        assert!(report.conflicts.is_empty());
        assert_eq!(test.vendored_ids().len(), 15);
        for entry in &report.written {
            let dest = test.root.join("rules").join(format!("{}.toml", entry.id));
            assert_eq!(entry.path, dest);
            assert_eq!(
                fs::read(&dest).expect("vendored file reads"),
                TestRoot::embedded_contents(&entry.id).as_bytes(),
                "{} contents match the embedded record",
                entry.id
            );
        }
    }

    #[test]
    fn only_and_trigger_selections_write_exact_subsets() {
        let test = TestRoot::new();
        let only = CatalogSelection::Only(vec!["DEP-004".to_string(), "SCP-001".to_string()]);
        let report = init_catalog(&test.root, &only, false, "1.0.0").expect("init succeeds");
        assert_eq!(ids(&report.written), ["DEP-004", "SCP-001"]);
        assert_eq!(test.vendored_ids(), ["DEP-004", "SCP-001"]);

        let git_root = TestRoot::new();
        let trigger = CatalogSelection::Trigger(vec!["git".to_string()]);
        let report = init_catalog(&git_root.root, &trigger, false, "1.0.0").expect("init succeeds");
        assert_eq!(
            test_ids_sorted(&report.written),
            [
                "DEP-004", "HYG-001", "HYG-002", "HYG-004", "SCP-001", "SCP-002", "SCP-004"
            ]
        );
        assert_eq!(git_root.vendored_ids().len(), 7);
    }

    fn test_ids_sorted(entries: &[CatalogFileEntry]) -> Vec<String> {
        let mut got: Vec<String> = entries.iter().map(|entry| entry.id.clone()).collect();
        got.sort();
        got
    }

    #[test]
    fn rerun_reports_everything_unchanged() {
        let test = TestRoot::new();
        init_catalog(&test.root, &CatalogSelection::All, false, "1.0.0").expect("first init");
        let report =
            init_catalog(&test.root, &CatalogSelection::All, false, "1.0.0").expect("rerun");
        assert!(report.written.is_empty());
        assert_eq!(report.unchanged.len(), 15);
        assert!(report.conflicts.is_empty());
        assert!(!report.has_conflicts());
    }

    #[test]
    fn differing_file_is_kept_as_conflict_until_forced() {
        let test = TestRoot::new();
        init_catalog(&test.root, &CatalogSelection::All, false, "1.0.0").expect("first init");
        let dest = test.rules_dir().join("HYG-001.toml");
        fs::write(&dest, b"hand edited\n").expect("hand edit");

        let report =
            init_catalog(&test.root, &CatalogSelection::All, false, "1.0.0").expect("rerun");
        assert!(report.has_conflicts());
        assert_eq!(ids(&report.conflicts), ["HYG-001"]);
        assert_eq!(report.conflicts[0].path, dest);
        assert_eq!(report.unchanged.len(), 14);
        assert!(report.written.is_empty());
        assert_eq!(
            fs::read(&dest).expect("edited file reads"),
            b"hand edited\n",
            "hand-edited file stays intact without --force"
        );

        let report =
            init_catalog(&test.root, &CatalogSelection::All, true, "1.0.0").expect("forced");
        assert_eq!(ids(&report.written), ["HYG-001"]);
        assert!(report.conflicts.is_empty());
        assert_eq!(
            fs::read(&dest).expect("restored file reads"),
            TestRoot::embedded_contents("HYG-001").as_bytes()
        );
    }

    #[test]
    fn unknown_selection_values_fail_before_any_write() {
        let test = TestRoot::new();
        for selection in [
            CatalogSelection::Only(vec!["NOPE-1".to_string()]),
            CatalogSelection::Only(vec!["DEP-004".to_string(), "NOPE-1".to_string()]),
            CatalogSelection::Trigger(vec!["cobol".to_string()]),
        ] {
            let err = init_catalog(&test.root, &selection, false, "1.0.0")
                .expect_err("bad selection must fail");
            assert!(
                matches!(err, CatalogInitError::Usage(_)),
                "usage error: {err:?}"
            );
            assert!(
                !test.rules_dir().exists(),
                "no rules directory is created for {selection:?}"
            );
            assert!(test.vendored_ids().is_empty());
            assert!(
                !test.lock_path().exists(),
                "no lock is created for {selection:?}"
            );
        }

        let only_err = validate_selection(&CatalogSelection::Only(vec!["NOPE-1".to_string()]))
            .expect_err("unknown id");
        assert!(only_err.to_string().contains("DEP-004"), "{only_err}");
        let trigger_err = validate_selection(&CatalogSelection::Trigger(vec!["cobol".to_string()]))
            .expect_err("unknown trigger");
        assert!(trigger_err.to_string().contains("git"), "{trigger_err}");
    }

    #[test]
    fn missing_root_fails_without_creating_it() {
        let test = TestRoot::new();
        let missing = test.root.join("no-such-root");
        let err = init_catalog(&missing, &CatalogSelection::All, false, "1.0.0")
            .expect_err("missing root must fail");
        assert!(
            matches!(err, CatalogInitError::Incomplete(_)),
            "incomplete error: {err:?}"
        );
        assert!(!missing.exists(), "missing root is not created");
    }

    #[test]
    fn report_serializes_with_stable_field_names() {
        let test = TestRoot::new();
        let report = init_catalog(
            &test.root,
            &CatalogSelection::Only(vec!["DEP-004".to_string()]),
            false,
            "1.0.0",
        )
        .expect("init succeeds");
        let value = serde_json::to_value(&report).expect("report serializes");
        let object = value.as_object().expect("report is an object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "conflicts",
                "lock",
                "root",
                "unchanged",
                "version",
                "written"
            ]
        );
        let entry = object["written"][0].as_object().expect("entry object");
        assert_eq!(entry["id"], "DEP-004");
        assert!(
            entry["path"]
                .as_str()
                .expect("path string")
                .contains("DEP-004")
        );
        let lock = object["lock"].as_object().expect("lock object");
        assert!(
            lock["path"]
                .as_str()
                .expect("lock path string")
                .contains("aw-swe.lock")
        );
        assert_eq!(
            lock["digest"],
            serde_json::Value::String(test.recomputed_digest())
        );
    }
}
