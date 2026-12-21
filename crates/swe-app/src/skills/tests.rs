use super::*;

use std::sync::atomic::{AtomicUsize, Ordering};

use sha2::{Digest, Sha256};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("aw-swe-skills-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create fixture root");
        Fixture { root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn source(&self) -> PathBuf {
        self.root.join("source")
    }

    fn marker_path(&self) -> PathBuf {
        skills_dir(&self.home()).join(MARKER_FILE)
    }

    /// Write a bundle source: `bundle.json` naming `version`
    /// and `files`, plus each payload file's bytes.
    fn write_source(&self, version: &str, files: &[(&str, &[u8])]) {
        let source = self.source();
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
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const SIX_SKILLS: [(&str, &[u8]); 6] = [
    ("DEP-006.md", b"# api surface\n"),
    ("DEP-007.md", b"# duplicated logic\n"),
    ("TST-003.md", b"# observable tests\n"),
    (
        "TST-005.md",
        b"# public behaviour tests\nwith a second line\n",
    ),
    ("DOC-002.md", b"# consumer tags\n"),
    ("DOC-004.md", b"# deferred work\n"),
];

fn independent_sha256(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

#[test]
fn installs_exactly_the_source_files_with_matching_marker_hashes() {
    let fixture = Fixture::new();
    fixture.write_source("fixture-1.0", &SIX_SKILLS);

    let outcome = install_from_source(&fixture.source(), &fixture.home())
        .expect("install the six-file bundle");

    assert_eq!(outcome.version, "fixture-1.0");
    assert_eq!(outcome.dest_dir, skills_dir(&fixture.home()));
    let recorded: Vec<&str> = outcome.files.iter().map(|f| f.path.as_str()).collect();
    let mut expected: Vec<&str> = SIX_SKILLS.iter().map(|(path, _)| *path).collect();
    expected.sort_unstable();
    assert_eq!(recorded, expected, "outcome records the sorted inventory");

    // The installed inventory is exactly the six managed files
    // plus the marker: nothing missing, nothing extra.
    let mut on_disk: Vec<String> = fs::read_dir(&outcome.dest_dir)
        .expect("read skills dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    on_disk.sort();
    let mut expected_on_disk: Vec<String> = expected.iter().map(|p| p.to_string()).collect();
    expected_on_disk.push(MARKER_FILE.to_string());
    expected_on_disk.sort();
    assert_eq!(on_disk, expected_on_disk);

    for (path, content) in &SIX_SKILLS {
        let installed = fs::read(outcome.dest_dir.join(path)).expect("read installed file");
        assert_eq!(&installed, content, "installed bytes for {path}");
    }

    // The marker is checked independently of the installer's own
    // report: version and per-file hashes recomputed here.
    let marker_text = fs::read_to_string(fixture.marker_path()).expect("read marker");
    let marker: serde_json::Value = serde_json::from_str(&marker_text).expect("marker is JSON");
    assert_eq!(marker["version"], "fixture-1.0");
    let files = marker["files"].as_array().expect("marker files array");
    assert_eq!(files.len(), SIX_SKILLS.len());
    for (path, content) in &SIX_SKILLS {
        let row = files
            .iter()
            .find(|row| row["path"] == *path)
            .unwrap_or_else(|| panic!("marker records {path}"));
        assert_eq!(
            row["sha256"],
            independent_sha256(content),
            "marker hash for {path}"
        );
    }
}

#[test]
fn preserves_files_outside_the_bundle() {
    let fixture = Fixture::new();
    fixture.write_source("fixture-1.0", &SIX_SKILLS);
    let dest = skills_dir(&fixture.home());
    fs::create_dir_all(&dest).expect("create skills dir");
    fs::write(dest.join("my-own-notes.md"), b"not managed\n").expect("write user file");

    let outcome = install_from_source(&fixture.source(), &fixture.home())
        .expect("install around a user file");

    assert_eq!(
        fs::read(dest.join("my-own-notes.md")).expect("read user file"),
        b"not managed\n"
    );
    assert!(
        outcome.files.iter().all(|f| f.path != "my-own-notes.md"),
        "user file must not become a managed skill"
    );
    let marker_text = fs::read_to_string(fixture.marker_path()).expect("read marker");
    assert!(
        !marker_text.contains("my-own-notes.md"),
        "marker must not record the user file"
    );
}

#[test]
fn invalid_sources_fail_without_marker_or_installed_files() {
    // Missing source directory.
    let fixture = Fixture::new();
    let err = install_from_source(&fixture.source(), &fixture.home())
        .expect_err("missing source must fail");
    assert!(matches!(err, InstallError::SourceNotFound(_)), "{err}");
    assert!(!fixture.marker_path().exists());

    // Malformed manifest.
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.source()).expect("create source");
    fs::write(fixture.source().join(BUNDLE_MANIFEST_FILE), b"{not json")
        .expect("write bad manifest");
    let err = install_from_source(&fixture.source(), &fixture.home())
        .expect_err("malformed manifest must fail");
    assert!(matches!(err, InstallError::ManifestInvalid(_)), "{err}");
    assert!(!fixture.marker_path().exists());

    // Manifest lists a payload file that is not there.
    let fixture = Fixture::new();
    fixture.write_source("fixture-1.0", &[("DEP-006.md", b"# ok\n")]);
    fs::write(
        fixture.source().join(BUNDLE_MANIFEST_FILE),
        r#"{"version":"fixture-1.0","files":["DEP-006.md","DEP-007.md"]}"#,
    )
    .expect("rewrite manifest");
    let err = install_from_source(&fixture.source(), &fixture.home())
        .expect_err("missing payload must fail");
    assert!(matches!(err, InstallError::InvalidBundle(_)), "{err}");
    assert!(!fixture.marker_path().exists());
    assert!(!skills_dir(&fixture.home()).join("DEP-006.md").exists());

    // Empty inventory.
    let fixture = Fixture::new();
    fixture.write_source("fixture-1.0", &[]);
    let err = install_from_source(&fixture.source(), &fixture.home())
        .expect_err("empty bundle must fail");
    assert!(matches!(err, InstallError::InvalidBundle(_)), "{err}");
    assert!(!fixture.marker_path().exists());
}

#[test]
fn repeated_and_reserved_inventory_entries_are_rejected() {
    let fixture = Fixture::new();
    fixture.write_source(
        "fixture-1.0",
        &[("DEP-006.md", b"# ok\n"), ("DEP-006.md", b"# again\n")],
    );
    let err = install_from_source(&fixture.source(), &fixture.home())
        .expect_err("duplicated entry must fail");
    assert!(matches!(err, InstallError::InvalidBundle(_)), "{err}");
    assert!(!fixture.marker_path().exists());

    let fixture = Fixture::new();
    fixture.write_source("fixture-1.0", &[(MARKER_FILE, b"{}\n")]);
    let err = install_from_source(&fixture.source(), &fixture.home())
        .expect_err("marker name in the bundle must fail");
    assert!(matches!(err, InstallError::InvalidBundle(_)), "{err}");
    assert!(!fixture.marker_path().exists());
}

#[test]
fn paths_escaping_the_destination_are_rejected_by_both_boundaries() {
    // Reader boundary: the manifest itself names an escaping path.
    let fixture = Fixture::new();
    fixture.write_source("fixture-1.0", &[("DEP-006.md", b"# ok\n")]);
    fs::write(
        fixture.source().join(BUNDLE_MANIFEST_FILE),
        r#"{"version":"fixture-1.0","files":["../outside.md"]}"#,
    )
    .expect("rewrite manifest");
    fs::write(fixture.root.join("outside.md"), b"escape\n").expect("write outside file");
    let err = install_from_source(&fixture.source(), &fixture.home())
        .expect_err("escaping source path must fail");
    assert!(matches!(err, InstallError::InvalidBundle(_)), "{err}");
    assert!(!fixture.marker_path().exists());

    // Writer boundary: a hand-built bundle cannot escape either,
    // and the file outside the destination stays untouched.
    let fixture = Fixture::new();
    let outside = fixture.root.join("outside.md");
    fs::write(&outside, b"untouched\n").expect("write outside file");
    for path in ["../outside.md", "/absolute.md", "nested/../../outside.md"] {
        let bundle = Bundle {
            version: "fixture-2.0".to_string(),
            files: vec![BundleFile {
                path: path.to_string(),
                content: b"payload\n".to_vec(),
            }],
        };
        let err =
            install_bundle(&bundle, &fixture.home()).expect_err("escaping bundle path must fail");
        assert!(
            matches!(err, InstallError::InvalidBundle(_)),
            "{path}: {err}"
        );
    }
    assert_eq!(
        fs::read(&outside).expect("read outside file"),
        b"untouched\n"
    );
    assert!(!fixture.marker_path().exists());
}

#[test]
fn url_sources_are_rejected_without_installing() {
    let fixture = Fixture::new();
    let err = install_from_source(
        Path::new("https://example.invalid/skills/bundle"),
        &fixture.home(),
    )
    .expect_err("URL source must be refused, never fetched or defaulted");
    assert!(matches!(err, InstallError::UnsupportedSource(_)), "{err}");
    assert!(!fixture.marker_path().exists());
}

#[test]
fn reinstalling_another_source_rewrites_the_marker_to_that_source() {
    let fixture = Fixture::new();
    fixture.write_source("fixture-1.0", &SIX_SKILLS);
    install_from_source(&fixture.source(), &fixture.home()).expect("first install");

    let other = fixture.root.join("other-source");
    fs::create_dir_all(&other).expect("create other source");
    fs::write(
        other.join(BUNDLE_MANIFEST_FILE),
        r#"{"version":"other-2.0","files":["DEP-006.md"]}"#,
    )
    .expect("write other manifest");
    fs::write(other.join("DEP-006.md"), b"# other bytes\n").expect("write other payload");

    let outcome = install_from_source(&other, &fixture.home()).expect("second install");
    assert_eq!(outcome.version, "other-2.0");
    assert_eq!(outcome.files.len(), 1);
    assert_eq!(
        outcome.files[0].sha256,
        independent_sha256(b"# other bytes\n")
    );
    let marker_text = fs::read_to_string(fixture.marker_path()).expect("read marker");
    let marker: serde_json::Value = serde_json::from_str(&marker_text).expect("marker is JSON");
    assert_eq!(marker["version"], "other-2.0");
    assert_eq!(marker["files"].as_array().expect("files").len(), 1);
    assert_eq!(
        fs::read(skills_dir(&fixture.home()).join("DEP-006.md")).expect("read payload"),
        b"# other bytes\n"
    );
}

const DEFAULT_INVENTORY: [&str; 28] = [
    "aw-swe-catalog/SKILL.md",
    "aw-swe-check/SKILL.md",
    "aw-swe-check/references/protected-inputs.md",
    "aw-swe-cli/SKILL.md",
    "aw-swe-plugin/SKILL.md",
    "aw-swe-receipt/SKILL.md",
    "aw-swe-receipt/references/phases.md",
    "aw-swe-schema/SKILL.md",
    "aw-swe-schema/references/audit-report.md",
    "aw-swe-schema/references/aw-swe-lock.md",
    "aw-swe-schema/references/catalog-report.md",
    "aw-swe-schema/references/check-report.md",
    "aw-swe-schema/references/doctor-counters.md",
    "aw-swe-schema/references/exceptions.md",
    "aw-swe-schema/references/gates-manifest.md",
    "aw-swe-schema/references/plugin-context.md",
    "aw-swe-schema/references/plugin-manifest.md",
    "aw-swe-schema/references/plugin-result.md",
    "aw-swe-schema/references/policy.md",
    "aw-swe-schema/references/receipt-context.md",
    "aw-swe-schema/references/receipt.md",
    "aw-swe-schema/references/review-records.md",
    "aw-swe-schema/references/rule-record.md",
    "aw-swe-schema/references/scope-manifest.md",
    "aw-swe-schema/references/seam.md",
    "aw-swe-schema/references/skills-marker.md",
    "aw-swe-scope/SKILL.md",
    "aw-swe-skills-distribution/SKILL.md",
];

#[test]
fn installs_embedded_default_with_binary_version_and_exact_inventory() {
    let fixture = Fixture::new();
    let dest = skills_dir(&fixture.home());
    fs::create_dir_all(&dest).expect("create skills dir");
    fs::write(dest.join("my-own-notes.md"), b"not managed\n").expect("write user file");

    let outcome = install_default(&fixture.home()).expect("install the embedded default");

    assert_eq!(outcome.version, env!("CARGO_PKG_VERSION"));
    let recorded: Vec<&str> = outcome.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(recorded, DEFAULT_INVENTORY.to_vec());

    // The installed inventory is exactly the twenty-eight managed
    // files (eight folder skills plus twenty references) plus
    // the marker and the untouched user file.
    fn collect_relative(dir: &Path, base: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).expect("read skills dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                collect_relative(&path, base, out);
            } else {
                out.push(
                    path.strip_prefix(base)
                        .expect("entry under dest")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut on_disk: Vec<String> = Vec::new();
    collect_relative(&dest, &dest, &mut on_disk);
    on_disk.sort();
    let mut expected_on_disk: Vec<String> = DEFAULT_INVENTORY
        .iter()
        .map(|path| path.to_string())
        .collect();
    expected_on_disk.push(MARKER_FILE.to_string());
    expected_on_disk.push("my-own-notes.md".to_string());
    expected_on_disk.sort();
    assert_eq!(on_disk, expected_on_disk);
    assert_eq!(
        fs::read(dest.join("my-own-notes.md")).expect("read user file"),
        b"not managed\n"
    );

    // Installed bytes are the payload files from the checkout's
    // skills directory, and the marker hashes are recomputed
    // independently of the installer's own report.
    let skills_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills");
    let marker_text = fs::read_to_string(fixture.marker_path()).expect("read marker");
    let marker: serde_json::Value = serde_json::from_str(&marker_text).expect("marker is JSON");
    assert_eq!(marker["version"], env!("CARGO_PKG_VERSION"));
    let files = marker["files"].as_array().expect("marker files array");
    assert_eq!(files.len(), DEFAULT_INVENTORY.len());
    for path in &DEFAULT_INVENTORY {
        let installed = fs::read(dest.join(path)).expect("read installed file");
        let source_bytes = fs::read(skills_root.join(path)).expect("read source payload");
        assert_eq!(&installed, &source_bytes, "installed bytes for {path}");
        let row = files
            .iter()
            .find(|row| row["path"] == *path)
            .unwrap_or_else(|| panic!("marker records {path}"));
        assert_eq!(
            row["sha256"],
            independent_sha256(&source_bytes),
            "marker hash for {path}"
        );
    }
    assert!(
        !marker_text.contains("my-own-notes.md"),
        "user file must not become a managed skill"
    );
}

#[test]
fn explicit_source_is_never_confused_with_the_embedded_default() {
    let fixture = Fixture::new();
    install_default(&fixture.home()).expect("install the embedded default");

    // An explicit source installs only its own payload under
    // its own version; the marker records nothing of the default.
    fixture.write_source("explicit-9.9", &[("only-this.md", b"explicit\n")]);
    let outcome =
        install_from_source(&fixture.source(), &fixture.home()).expect("install explicit");
    assert_eq!(outcome.version, "explicit-9.9");
    let explicit_paths: Vec<&str> = outcome.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(explicit_paths, ["only-this.md"]);
    let marker: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture.marker_path()).expect("read marker"))
            .expect("marker is JSON");
    assert_eq!(marker["version"], "explicit-9.9");
    let files = marker["files"].as_array().expect("marker files array");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["path"], "only-this.md");
    assert_eq!(files[0]["sha256"], independent_sha256(b"explicit\n"));

    // A failed explicit install does not fall back to the
    // default: the marker is left exactly as the explicit
    // install wrote it.
    let marker_before = fs::read(fixture.marker_path()).expect("read marker bytes");
    let missing = fixture.root.join("no-such-source");
    assert!(install_from_source(&missing, &fixture.home()).is_err());
    assert_eq!(
        fs::read(fixture.marker_path()).expect("read marker bytes"),
        marker_before
    );

    // Installing the default again restores its version and
    // exact nine-file inventory in the marker.
    let outcome = install_default(&fixture.home()).expect("reinstall the embedded default");
    assert_eq!(outcome.version, env!("CARGO_PKG_VERSION"));
    let recorded: Vec<&str> = outcome.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(recorded, DEFAULT_INVENTORY.to_vec());
}
