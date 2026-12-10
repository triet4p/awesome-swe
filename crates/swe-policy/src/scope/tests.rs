use super::*;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const PLAN: &str = "# Plan\n\n## Task scope\n\nbody line\n\n## Other\n\nother body\n";
const EXISTING: [&str; 3] = ["src/a.rs", "src/restricted/b.rs", "docs/plan.md"];

fn manifest() -> ScopeManifest {
    ScopeManifest {
        task: "task-parser".into(),
        base: "a".repeat(40),
        created_at: "2026-01-02T03:04:05Z".into(),
        plan: "docs/plan.md".into(),
        section: "Task scope".into(),
        plan_hash: plan_section_hash(PLAN, "Task scope").expect("plan hash"),
        allow: vec!["src/**".into(), ".swe/scope/task-parser.toml".into()],
        forbid: vec!["src/restricted/**".into()],
        criteria: vec!["AC-1".into()],
        uc: None,
        extensions: Vec::new(),
    }
}

fn extension(paths: &[&str]) -> ScopeExtension {
    ScopeExtension {
        paths: paths.iter().map(|s| (*s).to_string()).collect(),
        reason: "required by brief".into(),
        approved_by: "owner".into(),
        at: "2026-01-03T00:00:00Z".into(),
    }
}

fn check<'a>(m: &'a ScopeManifest, plan: Option<&'a str>, paths: &'a [&'a str]) -> ScopeOutcome {
    evaluate(ScopeCheck {
        manifest: Some(m),
        resolved_base: Some(&m.base),
        current_plan: plan,
        changed_paths: paths,
        seam_checked: false,
    })
}

fn expected_section_hash() -> String {
    Sha256::digest(b"## Task scope\n\nbody line\n\n")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn manifest_round_trip_preserves_criteria_utc_hash_and_extensions() {
    let mut m = manifest();
    m.append_extension(extension(&["docs/guide.md"]))
        .expect("extension");
    let text = m.to_toml_string().expect("serialize");
    assert!(!text.contains('\r'));
    let parsed = ScopeManifest::parse(&text).expect("parse");
    assert_eq!(parsed, m);
    assert_eq!(parsed.plan_hash, expected_section_hash());
}

#[test]
fn plan_hash_covers_only_the_target_section() {
    assert_eq!(
        plan_section_hash(PLAN, "Task scope").expect("hash"),
        expected_section_hash()
    );
    assert_eq!(
        plan_section_hash(PLAN, "## Task scope").expect("full heading"),
        expected_section_hash()
    );
    assert_eq!(
        plan_section_hash(&PLAN.replace('\n', "\r\n"), "Task scope").expect("crlf"),
        expected_section_hash()
    );
    // Changing another section does not change this hash.
    let other_changed = PLAN.replace("other body", "changed elsewhere");
    assert_eq!(
        plan_section_hash(&other_changed, "Task scope").expect("hash"),
        expected_section_hash()
    );
    let target_changed = PLAN.replace("body line", "changed here");
    assert_ne!(
        plan_section_hash(&target_changed, "Task scope").expect("hash"),
        expected_section_hash()
    );
    assert!(matches!(
        plan_section_hash(PLAN, "Missing"),
        Err(ScopeError::SectionNotFound(_))
    ));
    let duplicated = format!("{PLAN}\n## Task scope\n\nagain\n");
    assert!(matches!(
        plan_section_hash(&duplicated, "Task scope"),
        Err(ScopeError::AmbiguousSection(_))
    ));
}

#[test]
fn validation_rejects_bad_task_ids_timestamps_and_escapes() {
    for task in ["", "-lead", "../x", "a/b", "a b", "a.b", "é"] {
        let mut m = manifest();
        m.task = task.into();
        assert!(
            matches!(m.validate_structure(), Err(ScopeError::InvalidTaskId(_))),
            "task {task:?}"
        );
    }
    for created in [
        "2026-01-02T03:04:05+07:00",
        "2026-02-30T03:04:05Z",
        "2026-01-02T24:04:05Z",
        "2026-01-02 03:04:05Z",
    ] {
        let mut m = manifest();
        m.created_at = created.into();
        assert!(m.validate_structure().is_err(), "created_at {created}");
    }
    for bad in [
        "../plan.md",
        "/abs.md",
        "a\\b.md",
        "C:/plan.md",
        "a//b.md",
        "a/./b.md",
        "a/../b.md",
    ] {
        let mut m = manifest();
        m.plan = bad.into();
        assert!(
            matches!(m.validate_structure(), Err(ScopeError::InvalidPath(_))),
            "plan {bad:?}"
        );
        assert!(
            matches!(validate_glob(bad), Err(ScopeError::InvalidPath(_))),
            "glob {bad:?}"
        );
    }
    for bad_glob in ["a**b", "src/**x", "***"] {
        assert!(
            matches!(validate_glob(bad_glob), Err(ScopeError::InvalidGlob(_))),
            "glob {bad_glob:?}"
        );
    }
    let mut m = manifest();
    m.forbid.clear();
    assert!(matches!(
        m.validate_structure(),
        Err(ScopeError::EmptyForbid)
    ));
    let text = format!(
        "{}\nextra = 1\n",
        manifest().to_toml_string().expect("text")
    );
    assert!(matches!(
        ScopeManifest::parse(&text),
        Err(ScopeError::InvalidManifest(_))
    ));
}

#[test]
fn validation_rejects_useless_globs_but_allows_bootstrap_manifest() {
    manifest()
        .validate(&EXISTING)
        .expect("bootstrap literal is exempt");
    let mut useless_allow = manifest();
    useless_allow.allow.push("nope/**".into());
    assert!(matches!(
        useless_allow.validate(&EXISTING),
        Err(ScopeError::UselessGlob(_))
    ));
    let mut useless_forbid = manifest();
    useless_forbid.forbid = vec!["nothing/**".into()];
    assert!(matches!(
        useless_forbid.validate(&EXISTING),
        Err(ScopeError::UselessGlob(_))
    ));
}

#[test]
fn glob_matching_star_double_star_and_case() {
    assert!(glob_matches("src/*.rs", "src/a.rs") && !glob_matches("src/*.rs", "src/sub/a.rs"));
    assert!(glob_matches("src/**", "src/sub/a.rs") && !glob_matches("src/**", "src"));
    assert!(glob_matches("**/*.rs", "a.rs") && glob_matches("**/*.rs", "x/y/a.rs"));
    assert!(glob_matches("a/**/b.txt", "a/b.txt") && glob_matches("a/**/b.txt", "a/x/y/b.txt"));
    assert!(!glob_matches("Src/**", "src/a.rs") && !glob_matches("src/**", "Src/a.rs"));
    assert!(
        glob_matches(".swe/scope/task-parser.toml", ".swe/scope/task-parser.toml")
            && !glob_matches("../**", "src/a.rs")
    );
}

#[test]
fn evaluate_pass_violation_forbid_wins_and_both_rename_ends() {
    let m = manifest();
    let pass = check(&m, Some(PLAN), &["src/a.rs", ".swe/scope/task-parser.toml"]);
    assert_eq!((pass.verdict, pass.code()), (ScopeVerdict::Pass, 0));
    // Both ends of a rename/copy are judged; a deleted outside path too.
    let both_ends = check(
        &m,
        Some(PLAN),
        &[
            "src/old.rs",
            "outside/new.rs",
            "outside/new.rs",
            "gone/deleted.rs",
        ],
    );
    assert_eq!(both_ends.verdict, ScopeVerdict::Violation);
    let found: Vec<(&str, FindingKind)> = both_ends
        .findings
        .iter()
        .map(|f| (f.path.as_str(), f.kind))
        .collect();
    assert_eq!(
        found,
        [
            ("outside/new.rs", FindingKind::OutsideScope),
            ("gone/deleted.rs", FindingKind::OutsideScope)
        ]
    );
    // Forbidden beats allow and extension alike, one finding per path.
    let mut extended = manifest();
    extended
        .append_extension(extension(&["src/restricted/x.rs"]))
        .expect("ext");
    let forbidden = check(
        &extended,
        Some(PLAN),
        &["src/restricted/b.rs", "src/restricted/x.rs"],
    );
    assert_eq!(forbidden.findings.len(), 2);
    assert!(
        forbidden
            .findings
            .iter()
            .all(|f| f.kind == FindingKind::ForbiddenPath && f.kind.code() == "forbidden-path")
    );
}

#[test]
fn extensions_append_without_rewriting_allow_and_warn_after_two() {
    let mut m = manifest();
    let allow_before = m.allow.clone();
    m.append_extension(extension(&["docs/a.md"])).expect("ext1");
    m.append_extension(extension(&["docs/b.md"])).expect("ext2");
    assert_eq!(m.allow, allow_before);
    assert!(m.warnings().is_empty());
    m.append_extension(extension(&["docs/c.md"])).expect("ext3");
    assert_eq!(m.warnings(), [ScopeWarning::TooManyExtensions]);
    let out = check(&m, Some(PLAN), &["docs/a.md", "docs/c.md"]);
    assert_eq!(
        out.verdict,
        ScopeVerdict::Pass,
        ">2 extensions is a warning only"
    );
    assert_eq!(out.warnings, [ScopeWarning::TooManyExtensions]);
    assert!(matches!(
        m.append_extension(extension(&[])),
        Err(ScopeError::InvalidExtension(_))
    ));
    let mut bad_reason = extension(&["docs/z.md"]);
    bad_reason.reason.clear();
    assert!(matches!(
        m.append_extension(bad_reason),
        Err(ScopeError::InvalidExtension(_))
    ));
}

#[test]
fn evaluate_incomplete_for_missing_bad_base_stale_invalid_and_unchecked_seam() {
    let no_scope = evaluate(ScopeCheck {
        manifest: None,
        resolved_base: None,
        current_plan: None,
        changed_paths: &[],
        seam_checked: false,
    });
    assert_eq!(no_scope.incomplete.expect("reason").code(), "no-scope");
    let m = manifest();
    for base in [None, Some("b".repeat(40))] {
        let out = evaluate(ScopeCheck {
            manifest: Some(&m),
            resolved_base: base.as_deref(),
            current_plan: Some(PLAN),
            changed_paths: &["src/a.rs"],
            seam_checked: false,
        });
        assert_eq!(
            out.incomplete,
            Some(IncompleteReason::BadBase),
            "base {base:?}"
        );
    }
    // Stale fails closed even when the paths would otherwise pass.
    let stale_plan = PLAN.replace("body line", "tampered");
    let stale = check(&m, Some(&stale_plan), &["src/a.rs"]);
    assert_eq!(
        (stale.verdict, stale.code(), stale.incomplete),
        (ScopeVerdict::Incomplete, 2, Some(IncompleteReason::Stale))
    );
    assert_eq!(
        check(&m, None, &["src/a.rs"]).incomplete,
        Some(IncompleteReason::Stale)
    );
    let other = PLAN.replace("other body", "edited elsewhere");
    assert_eq!(
        check(&m, Some(&other), &["src/a.rs"]).verdict,
        ScopeVerdict::Pass
    );
    let mut invalid = manifest();
    invalid.base = "not-an-oid".into();
    let invalid_out = evaluate(ScopeCheck {
        manifest: Some(&invalid),
        resolved_base: Some(&invalid.base),
        current_plan: Some(PLAN),
        changed_paths: &["src/a.rs"],
        seam_checked: false,
    });
    assert_eq!(
        invalid_out.incomplete,
        Some(IncompleteReason::InvalidManifest)
    );
    // A uc slug never passes on an unchecked seam.
    let mut with_uc = manifest();
    with_uc.uc = Some("add-parser-variant".into());
    assert_eq!(
        check(&with_uc, Some(PLAN), &["src/a.rs"]).incomplete,
        Some(IncompleteReason::NoSeam)
    );
    let checked = evaluate(ScopeCheck {
        manifest: Some(&with_uc),
        resolved_base: Some(&with_uc.base),
        current_plan: Some(PLAN),
        changed_paths: &["src/a.rs"],
        seam_checked: true,
    });
    assert_eq!(checked.verdict, ScopeVerdict::Pass);
}

fn scratch_root() -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".tmp-scope-tests")
        .join(format!("case-{}-{n}-{nanos}", std::process::id()));
    fs::create_dir_all(&root).expect("create scratch root");
    root
}

#[test]
fn write_new_refuses_overwrite_escape_and_symlink_components() {
    let root = scratch_root();
    let written = write_new(&root, "sub/out.toml", b"one").expect("first write");
    assert_eq!(fs::read(&written).expect("read back"), b"one");
    assert!(matches!(
        write_new(&root, "sub/out.toml", b"two"),
        Err(ScopeError::AlreadyExists(_))
    ));
    assert_eq!(fs::read(&written).expect("unchanged"), b"one");
    assert!(write_new(&root, "../evil.toml", b"x").is_err());
    assert!(write_new(&root, "/evil.toml", b"x").is_err());
    let outside = root.join("outside-target");
    fs::create_dir_all(&outside).expect("outside dir");
    // The link target sits inside the root too, so only the symlink
    // component check can refuse this write.
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&outside, root.join("link"));
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside, root.join("link"));
    #[cfg(not(any(windows, unix)))]
    let linked: io::Result<()> = Err(io::Error::from(io::ErrorKind::Unsupported));
    if linked.is_ok() {
        assert!(matches!(
            write_new(&root, "link/evil.toml", b"x"),
            Err(ScopeError::SymlinkEscape(_))
        ));
        assert!(!outside.join("evil.toml").exists());
    }
    let m = manifest();
    let path = write_manifest_new(&root, &m).expect("manifest write");
    assert!(path.ends_with(".swe/scope/task-parser.toml"));
    assert!(matches!(
        write_manifest_new(&root, &m),
        Err(ScopeError::AlreadyExists(_))
    ));
    let _ = fs::remove_dir_all(&root);
    let _ = root.parent().map(fs::remove_dir);
}
