use super::*;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::{BUNDLE_MANIFEST_FILE, install_from_source, skills_dir};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

const TWO_FILES: [(&str, &[u8]); 2] = [("a.md", b"# a\n"), ("sub/b.md", b"# b\n")];

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("aw-swe-skills-status-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create fixture root");
        Fixture { root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn home_at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn dest(&self) -> PathBuf {
        skills_dir(&self.home())
    }

    fn marker_path(&self) -> PathBuf {
        self.dest().join(super::super::MARKER_FILE)
    }

    fn write_source(&self, version: &str, files: &[(&str, &[u8])]) {
        let source = self.root.join("source");
        fs::create_dir_all(&source).expect("create source");
        let listed: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        let manifest = serde_json::json!({ "version": version, "files": listed });
        fs::write(
            source.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_string_pretty(&manifest).expect("encode manifest"),
        )
        .expect("write manifest");
        for (path, content) in files {
            let target = source.join(path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).expect("create payload dir");
            }
            fs::write(&target, content).expect("write payload");
        }
    }

    fn install(&self) {
        self.write_source("fixture-1.0", &TWO_FILES);
        install_from_source(&self.root.join("source"), &self.home())
            .expect("install fixture bundle");
    }

    fn write_marker(&self, text: &str) {
        fs::create_dir_all(self.dest()).expect("create dest");
        fs::write(self.marker_path(), text).expect("write marker");
    }

    /// Snapshot every file under the skills directory by
    /// relative path, so a test can prove status rewrote
    /// nothing.
    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(dir).expect("read dir") {
                let entry = entry.expect("dir entry");
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, base, out);
                } else {
                    let key = path
                        .strip_prefix(base)
                        .expect("entry under dest")
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.insert(key, fs::read(&path).expect("read file"));
                }
            }
        }
        let mut out = BTreeMap::new();
        if self.dest().exists() {
            walk(&self.dest(), &self.dest(), &mut out);
        }
        out
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn report(outcome: &StatusOutcome) -> &StatusReport {
    match outcome {
        StatusOutcome::Clean(report) | StatusOutcome::Drifted(report) => report,
        other => panic!("expected a report, got {other:?}"),
    }
}

fn valid_sha() -> String {
    "a".repeat(64)
}

fn marker_json(version: &str, files: &[(&str, &str)]) -> String {
    let rows: Vec<_> = files
        .iter()
        .map(|(path, sha)| serde_json::json!({ "path": path, "sha256": sha }))
        .collect();
    serde_json::json!({ "version": version, "files": rows }).to_string()
}

#[test]
fn clean_after_install_and_status_rewrites_nothing() {
    let fixture = Fixture::new();
    fixture.install();
    let before = fixture.snapshot();

    let outcome = status(&fixture.home());

    assert!(outcome.is_clean(), "expected clean, got {outcome:?}");
    let report = report(&outcome);
    assert_eq!(report.version, "fixture-1.0");
    assert_eq!(report.dest_dir, fixture.dest());
    assert_eq!(report.marker_path, fixture.marker_path());
    assert_eq!(report.matched, ["a.md", "sub/b.md"]);
    assert!(report.edited.is_empty());
    assert!(report.missing.is_empty());
    assert_eq!(fixture.snapshot(), before, "status must not rewrite bytes");
}

#[test]
fn edited_file_reports_drift_for_that_path_only() {
    let fixture = Fixture::new();
    fixture.install();
    fs::write(fixture.dest().join("a.md"), b"# changed by hand\n").expect("edit payload");

    let outcome = status(&fixture.home());

    assert!(!outcome.is_clean());
    let report = report(&outcome);
    assert_eq!(report.edited, ["a.md"]);
    assert_eq!(report.matched, ["sub/b.md"]);
    assert!(report.missing.is_empty());
}

#[test]
fn missing_file_reports_drift_distinct_from_edited() {
    let fixture = Fixture::new();
    fixture.install();
    fs::remove_file(fixture.dest().join("sub/b.md")).expect("remove payload");

    let outcome = status(&fixture.home());

    let report = report(&outcome);
    assert!(matches!(outcome, StatusOutcome::Drifted(_)));
    assert_eq!(report.missing, ["sub/b.md"]);
    assert_eq!(report.matched, ["a.md"]);
    assert!(report.edited.is_empty());
}

#[test]
fn payload_newer_than_marker_reports_drift_without_rewriting_marker() {
    let fixture = Fixture::new();
    fixture.install();
    // Simulate an install interrupted after writing payload
    // but before the marker: bytes are newer than the marker
    // records, so status must drift, never repair the marker.
    fs::write(fixture.dest().join("a.md"), b"# newer\n").expect("overwrite payload");
    let marker_before = fs::read(fixture.marker_path()).expect("read marker");

    let outcome = status(&fixture.home());

    let report = report(&outcome);
    assert_eq!(report.edited, ["a.md"]);
    assert_eq!(
        fs::read(fixture.marker_path()).expect("read marker"),
        marker_before,
        "status must not rewrite the marker"
    );
}

#[test]
fn missing_marker_is_never_clean() {
    let fresh = Fixture::new();
    assert_eq!(
        status(&fresh.home()),
        StatusOutcome::MarkerMissing {
            marker_path: fresh.marker_path(),
        }
    );

    let installed = Fixture::new();
    installed.install();
    fs::remove_file(installed.marker_path()).expect("delete marker");
    assert_eq!(
        status(&installed.home()),
        StatusOutcome::MarkerMissing {
            marker_path: installed.marker_path(),
        }
    );
}

#[test]
fn separate_homes_are_judged_independently() {
    let fixture = Fixture::new();
    fixture.write_source("fixture-1.0", &TWO_FILES);
    let home_a = fixture.home_at("home-a");
    let home_b = fixture.home_at("home-b");
    install_from_source(&fixture.root.join("source"), &home_a).expect("install into home a");

    assert!(status(&home_a).is_clean(), "home a must be clean");
    assert_eq!(
        status(&home_b),
        StatusOutcome::MarkerMissing {
            marker_path: skills_dir(&home_b).join(super::super::MARKER_FILE),
        },
        "home b has no marker and must not borrow home a"
    );
}

#[test]
fn files_outside_the_marker_are_outside_drift_scope() {
    let fixture = Fixture::new();
    fixture.install();
    // A stale file from an older bundle and a user note are
    // not marker-listed, so neither is drift.
    fs::write(fixture.dest().join("stale-from-before.md"), b"# stale\n").expect("write stale");
    fs::write(fixture.dest().join("my-notes.md"), b"mine\n").expect("write user file");

    let outcome = status(&fixture.home());

    assert!(outcome.is_clean(), "expected clean, got {outcome:?}");
    let report = report(&outcome);
    assert_eq!(report.matched, ["a.md", "sub/b.md"]);
}

#[test]
fn well_formed_but_wrong_marker_hash_reports_the_file_edited() {
    let fixture = Fixture::new();
    fixture.install();
    let mut value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture.marker_path()).expect("read marker"))
            .expect("marker parses");
    for row in value["files"].as_array_mut().expect("files array") {
        if row["path"] == "a.md" {
            row["sha256"] = serde_json::Value::from("0".repeat(64));
        }
    }
    fs::write(
        fixture.marker_path(),
        serde_json::to_string_pretty(&value).expect("encode marker"),
    )
    .expect("rewrite marker");

    let outcome = status(&fixture.home());

    let report = report(&outcome);
    assert_eq!(report.edited, ["a.md"]);
    assert_eq!(report.matched, ["sub/b.md"]);
}

#[test]
fn marker_path_is_a_directory_is_invalid() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.marker_path()).expect("marker path as directory");

    let outcome = status(&fixture.home());

    assert!(
        matches!(outcome, StatusOutcome::MarkerInvalid { .. }),
        "expected invalid marker, got {outcome:?}"
    );
}

#[test]
fn managed_path_replaced_by_a_directory_is_edited() {
    let fixture = Fixture::new();
    fixture.install();
    fs::remove_file(fixture.dest().join("a.md")).expect("remove payload");
    fs::create_dir(fixture.dest().join("a.md")).expect("directory at managed path");

    let outcome = status(&fixture.home());

    let report = report(&outcome);
    assert_eq!(report.edited, ["a.md"]);
    assert_eq!(report.matched, ["sub/b.md"]);
}

#[test]
fn invalid_markers_are_never_clean() {
    let sha = valid_sha();
    let one = [("a.md", sha.as_str())];
    let cases: Vec<(&str, String)> = vec![
        ("malformed JSON", "{".to_string()),
        (
            "missing files field",
            serde_json::json!({ "version": "v1" }).to_string(),
        ),
        (
            "wrong-typed version",
            serde_json::json!({ "version": 1, "files": [{ "path": "a.md", "sha256": sha }] })
                .to_string(),
        ),
        ("blank version", marker_json("  ", &one)),
        ("empty files", marker_json("v1", &[])),
        (
            "unknown top-level field",
            serde_json::json!({ "version": "v1", "files": [{ "path": "a.md", "sha256": sha }], "extra": true })
                .to_string(),
        ),
        (
            "unknown file field",
            serde_json::json!({ "version": "v1", "files": [{ "path": "a.md", "sha256": sha, "extra": 1 }] })
                .to_string(),
        ),
        (
            "duplicate path",
            marker_json("v1", &[("a.md", sha.as_str()), ("a.md", sha.as_str())]),
        ),
        (
            "unsorted paths",
            marker_json("v1", &[("sub/b.md", sha.as_str()), ("a.md", sha.as_str())]),
        ),
        ("escaping path", marker_json("v1", &[("../a.md", sha.as_str())])),
        ("absolute path", marker_json("v1", &[("/a.md", sha.as_str())])),
        (
            "backslash path",
            marker_json("v1", &[("sub\\b.md", sha.as_str())]),
        ),
        (
            "non-normalized path",
            marker_json("v1", &[("./a.md", sha.as_str())]),
        ),
        (
            "reserved marker name",
            marker_json("v1", &[(".aw-swe-skills.json", sha.as_str())]),
        ),
        ("short digest", marker_json("v1", &[("a.md", "abc")])),
        (
            "non-hex digest",
            marker_json("v1", &[("a.md", &"g".repeat(64))]),
        ),
        (
            "uppercase digest",
            marker_json("v1", &[("a.md", &"A".repeat(64))]),
        ),
    ];

    for (name, text) in cases {
        let fixture = Fixture::new();
        fixture.write_marker(&text);
        let outcome = status(&fixture.home());
        match outcome {
            StatusOutcome::MarkerInvalid {
                marker_path,
                detail,
            } => {
                assert_eq!(marker_path, fixture.marker_path(), "{name}");
                assert!(!detail.is_empty(), "{name} must carry a detail");
            }
            other => panic!("{name}: expected MarkerInvalid, got {other:?}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn symlink_escaping_the_skills_dir_is_edited_even_when_bytes_match() {
    let fixture = Fixture::new();
    fixture.install();
    let outside = fixture.root.join("outside.md");
    fs::write(&outside, b"# a\n").expect("write outside file with matching bytes");
    let managed = fixture.dest().join("a.md");
    fs::remove_file(&managed).expect("remove managed file");
    std::os::unix::fs::symlink(&outside, &managed).expect("symlink escaping dest");

    let outcome = status(&fixture.home());

    let report = report(&outcome);
    assert_eq!(report.edited, ["a.md"]);
    assert_eq!(report.matched, ["sub/b.md"]);
}
