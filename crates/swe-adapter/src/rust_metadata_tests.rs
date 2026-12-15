use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const ALPHA: &str = "alpha@0.1.0";
const BETA: &str = "beta@0.2.0";
const GAMMA: &str = "gamma@0.3.0";

fn fake_root() -> PathBuf {
    env::temp_dir().join("aw-rust-metadata-fixture")
}

fn root_text() -> String {
    fake_root().to_string_lossy().replace('\\', "/")
}

fn pkg_id(root: &str, dir: &str, label: &str) -> String {
    format!("path+file://{root}/crates/{dir}#{label}")
}

/// Three-member fixture payload: alpha optionally depends on beta
/// (enabled only by the `extra` feature), beta on gamma.
fn payload(
    root: &str,
    alpha_deps: &[&str],
    alpha_features: &[&str],
    alpha_manifest: &str,
    resolve_null: bool,
) -> String {
    let alpha_deps: Vec<String> = alpha_deps.iter().map(|d| format!("\"{d}\"")).collect();
    let alpha_features: Vec<String> = alpha_features.iter().map(|f| format!("\"{f}\"")).collect();
    let beta_id = pkg_id(root, "beta", BETA);
    let gamma_id = pkg_id(root, "gamma", GAMMA);
    let resolve = if resolve_null {
        "null".to_string()
    } else {
        format!(
            "{{\"nodes\":[ \
              {{\"id\":\"{}\",\"dependencies\":[{}],\"features\":[{}]}}, \
              {{\"id\":\"{}\",\"dependencies\":[\"{}\"],\"features\":[]}}, \
              {{\"id\":\"{}\",\"dependencies\":[],\"features\":[]}} \
            ],\"root\":null}}",
            pkg_id(root, "alpha", ALPHA),
            alpha_deps.join(","),
            alpha_features.join(","),
            beta_id,
            gamma_id,
            gamma_id,
        )
    };
    format!(
        "{{\"packages\":[ \
          {{\"name\":\"alpha\",\"version\":\"0.1.0\",\"id\":\"{}\",\"manifest_path\":\"{}\",\"dependencies\":[{{\"name\":\"beta\",\"kind\":null,\"optional\":true}}]}}, \
          {{\"name\":\"beta\",\"version\":\"0.2.0\",\"id\":\"{}\",\"manifest_path\":\"{root}/crates/beta/Cargo.toml\",\"dependencies\":[]}}, \
          {{\"name\":\"gamma\",\"version\":\"0.3.0\",\"id\":\"{}\",\"manifest_path\":\"{root}/crates/gamma/Cargo.toml\",\"dependencies\":[]}} \
        ], \
        \"workspace_members\":[\"{}\",\"{}\",\"{}\"], \
        \"workspace_root\":\"{root}\", \
        \"resolve\":{resolve}, \
        \"version\":1}}",
        pkg_id(root, "alpha", ALPHA),
        alpha_manifest,
        beta_id,
        gamma_id,
        pkg_id(root, "alpha", ALPHA),
        beta_id,
        gamma_id,
    )
}

fn evaluate(text: &str, exit: Option<i32>, scope: &RustMetadataScope) -> RustMetadataRun {
    evaluate_output(
        exit,
        text.as_bytes(),
        b"cargo exploded\n",
        &fake_root(),
        scope.requested_tokens(),
        "1.100.0".to_string(),
    )
}

fn names(run: &RustMetadataRun, ids: &[String]) -> BTreeSet<String> {
    let workspace = run.workspace.as_ref().expect("completed workspace");
    ids.iter()
        .filter_map(|id| workspace.package_by_id(id))
        .map(|p| p.name.clone())
        .collect()
}

#[test]
fn valid_small_workspace_completes() {
    let root = root_text();
    let solo_id = format!("path+file://{root}#solo@0.1.0");
    let text = format!(
        "{{\"packages\":[{{\"name\":\"solo\",\"version\":\"0.1.0\",\"id\":\"{solo_id}\",\
         \"manifest_path\":\"{root}/Cargo.toml\",\"dependencies\":[]}}],\
         \"workspace_members\":[\"{solo_id}\"],\"workspace_root\":\"{root}\",\
         \"resolve\":{{\"nodes\":[{{\"id\":\"{solo_id}\",\"dependencies\":[],\
         \"features\":[]}}],\"root\":\"{solo_id}\"}},\"version\":1}}"
    );
    let scope = RustMetadataScope::default();
    let run = evaluate(&text, Some(0), &scope);
    assert_eq!(run.status, RustMetadataRunStatus::Completed, "{run:?}");
    assert_eq!(run.covered, ["Cargo.toml"]);
    assert_eq!(run.requested, ["features:cargo-default", "target:any"]);
    let workspace = run.workspace.as_ref().expect("workspace");
    let solo = workspace
        .package_by_manifest_path("Cargo.toml")
        .expect("member mapping");
    assert_eq!(solo.name, "solo");
    assert!(solo.is_workspace_member);
    let impact = workspace.impact_for_manifest_paths(&["Cargo.toml"]);
    assert_eq!(impact.seeds, std::slice::from_ref(&solo_id));
    assert_eq!(impact.affected, [solo_id]);
    assert_eq!(impact.affected_members, ["Cargo.toml"]);
    assert!(impact.unresolved.is_empty());
}

#[test]
fn optional_feature_controls_coverage_and_impact() {
    let root = root_text();
    let alpha_manifest = format!("{root}/crates/alpha/Cargo.toml");
    let beta_id = pkg_id(&root, "beta", BETA);
    let gamma_manifest = "crates/gamma/Cargo.toml";

    // Default profile: the optional beta edge is not resolved, so
    // gamma's impact stops at beta.
    let text = payload(&root, &[], &["default"], &alpha_manifest, false);
    let run = evaluate(&text, Some(0), &RustMetadataScope::default());
    assert_eq!(run.status, RustMetadataRunStatus::Completed, "{run:?}");
    let workspace = run.workspace.as_ref().expect("workspace");
    let alpha = workspace
        .package_by_manifest_path("crates/alpha/Cargo.toml")
        .expect("alpha");
    assert!(alpha.dependencies.is_empty());
    let impact = workspace.impact_for_manifest_paths(&[gamma_manifest]);
    assert_eq!(
        names(&run, &impact.affected),
        BTreeSet::from(["beta".to_string(), "gamma".to_string()])
    );
    assert_eq!(
        impact.affected_members,
        ["crates/beta/Cargo.toml", "crates/gamma/Cargo.toml"]
    );

    // Declared `extra` profile: alpha resolves onto beta, so
    // gamma's impact reaches alpha.
    let extra_scope = RustMetadataScope::new(
        vec!["extra".to_string()],
        Some("x86_64-unknown-linux-gnu".to_string()),
    );
    let text = payload(
        &root,
        &[&beta_id],
        &["beta", "default", "extra"],
        &alpha_manifest,
        false,
    );
    let run = evaluate(&text, Some(0), &extra_scope);
    assert_eq!(run.status, RustMetadataRunStatus::Completed, "{run:?}");
    assert_eq!(
        run.requested,
        ["feature:extra", "target:x86_64-unknown-linux-gnu"]
    );
    let workspace = run.workspace.as_ref().expect("workspace");
    let alpha = workspace
        .package_by_id(&pkg_id(&root, "alpha", ALPHA))
        .unwrap();
    assert_eq!(alpha.features, ["beta", "default", "extra"]);
    assert_eq!(alpha.dependencies, std::slice::from_ref(&beta_id));
    let impact = workspace.impact_for_package_ids(&[&beta_id]);
    assert_eq!(impact.seeds, std::slice::from_ref(&beta_id));
    assert_eq!(
        names(&run, &impact.affected),
        BTreeSet::from(["alpha".to_string(), "beta".to_string()])
    );
    assert_eq!(
        impact.affected_members,
        ["crates/alpha/Cargo.toml", "crates/beta/Cargo.toml"]
    );
    let impact = workspace.impact_for_manifest_paths(&[gamma_manifest, "crates/nope/Cargo.toml"]);
    assert_eq!(impact.unresolved, ["crates/nope/Cargo.toml"]);
    assert_eq!(impact.affected.len(), 3);
}

#[test]
fn failure_kinds_are_distinct_from_valid() {
    let root = root_text();
    let alpha_manifest = format!("{root}/crates/alpha/Cargo.toml");
    let scope = RustMetadataScope::default();
    let valid = payload(&root, &[], &["default"], &alpha_manifest, false);

    let run = evaluate("not json", Some(0), &scope);
    assert_eq!(run.status, RustMetadataRunStatus::Malformed);
    assert!(run.workspace.is_none() && run.covered.is_empty());

    let run = evaluate("{\"version\":2}", Some(0), &scope);
    assert_eq!(run.status, RustMetadataRunStatus::Malformed);

    let run = evaluate(&valid, Some(101), &scope);
    assert_eq!(run.status, RustMetadataRunStatus::NonzeroExit);
    assert_eq!(run.native_exit, Some(101));
    assert!(run.workspace.is_none() && run.covered.is_empty());
    assert!(run.reason.unwrap().contains("cargo exploded"));

    let parent = root.strip_suffix("/aw-rust-metadata-fixture").unwrap();
    let outside = format!("{parent}/elsewhere/crates/alpha/Cargo.toml");
    let text = payload(&root, &[], &["default"], &outside, false);
    let run = evaluate(&text, Some(0), &scope);
    assert_eq!(run.status, RustMetadataRunStatus::UnknownScope, "{run:?}");

    let text = payload(&root, &[], &["default"], &alpha_manifest, true);
    let run = evaluate(&text, Some(0), &scope);
    assert_eq!(run.status, RustMetadataRunStatus::UnknownScope);
}

#[test]
fn scope_validation_and_version_parsing() {
    assert!(
        RustMetadataScope::new(vec!["bad feature".into()], None)
            .validate()
            .is_err()
    );
    assert!(
        RustMetadataScope::new(vec!["-x".into()], None)
            .validate()
            .is_err()
    );
    assert!(
        RustMetadataScope::new(vec![], Some("-gnu".into()))
            .validate()
            .is_err()
    );
    assert!(
        RustMetadataScope::new(vec![], Some("host".into()))
            .validate()
            .is_err()
    );
    let floor = RustMetadataScope::from_floor_parts(
        &["serde".to_string()],
        Some("x86_64-unknown-linux-gnu"),
    );
    assert_eq!(floor.validate(), Ok(()));
    assert_eq!(
        parse_version_output("cargo 1.100.0 (3acc79c0c 2026-11-05)\n"),
        Some("1.100.0".to_string())
    );
    assert_eq!(parse_version_output("rustc 1.100.0\n"), None);
    // An invalid declared scope is refused before any tool runs.
    let run = run_with_path_entries(
        &[PathBuf::from("definitely-missing")],
        "1.100.0",
        Path::new("snapshot"),
        &RustMetadataScope::new(vec!["bad feature".into()], None),
    );
    assert_eq!(run.status, RustMetadataRunStatus::UnknownScope);
}

fn write_fixture(root: &Path) {
    let write = |relative: &str, text: &str| {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(&path, text).expect("write fixture");
    };
    write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/alpha\", \"crates/beta\", \"crates/gamma\"]\nresolver = \"2\"\n",
    );
    write(
        "crates/alpha/Cargo.toml",
        "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\
         [dependencies]\nbeta = { path = \"../beta\", optional = true }\n\
         [features]\ndefault = []\nextra = [\"beta\"]\n",
    );
    write(
        "crates/beta/Cargo.toml",
        "[package]\nname = \"beta\"\nversion = \"0.2.0\"\nedition = \"2021\"\n\
         [dependencies]\ngamma = { path = \"../gamma\" }\n",
    );
    write(
        "crates/gamma/Cargo.toml",
        "[package]\nname = \"gamma\"\nversion = \"0.3.0\"\nedition = \"2021\"\n",
    );
    for dir in ["alpha", "beta", "gamma"] {
        write(&format!("crates/{dir}/src/lib.rs"), "pub fn unit() {}\n");
    }
}

#[test]
fn real_fixture_end_to_end() {
    let entries: Vec<PathBuf> = env::var_os("PATH")
        .map(|v| env::split_paths(&v).collect())
        .unwrap_or_default();
    let Some(cargo) = resolve_in(&entries) else {
        panic!("Cargo must be on PATH: this suite itself runs under Cargo");
    };
    let root = unique_temp_dir("real-fixture");
    write_fixture(&root);

    let default_run = run_with_executable(&cargo, &root, &RustMetadataScope::default());
    assert_eq!(
        default_run.status,
        RustMetadataRunStatus::Completed,
        "{default_run:?}"
    );
    assert!(default_run.version.unwrap().contains('.'));
    assert_eq!(
        default_run.covered,
        [
            "crates/alpha/Cargo.toml",
            "crates/beta/Cargo.toml",
            "crates/gamma/Cargo.toml"
        ]
    );
    let workspace = default_run.workspace.as_ref().expect("workspace");
    let alpha = workspace
        .package_by_manifest_path("crates/alpha/Cargo.toml")
        .expect("alpha member");
    assert!(alpha.id.contains("alpha"), "package id: {}", alpha.id);
    assert!(
        alpha.dependencies.is_empty(),
        "default profile keeps beta out"
    );

    let extra_scope = RustMetadataScope::new(vec!["extra".to_string()], None);
    let extra_run = run_with_executable(&cargo, &root, &extra_scope);
    assert_eq!(
        extra_run.status,
        RustMetadataRunStatus::Completed,
        "{extra_run:?}"
    );
    let workspace = extra_run.workspace.as_ref().expect("workspace");
    let alpha = workspace
        .package_by_manifest_path("crates/alpha/Cargo.toml")
        .expect("alpha member");
    assert!(alpha.features.iter().any(|f| f == "extra"));
    assert_eq!(alpha.dependencies.len(), 1);
    let impact = workspace.impact_for_manifest_paths(&["crates/gamma/Cargo.toml"]);
    assert_eq!(
        impact.affected.len(),
        3,
        "gamma impact reaches alpha: {impact:?}"
    );
    assert_eq!(
        impact.affected_members,
        [
            "crates/alpha/Cargo.toml",
            "crates/beta/Cargo.toml",
            "crates/gamma/Cargo.toml"
        ]
    );

    let missing =
        run_with_path_entries(std::slice::from_ref(&root), "1.100.0", &root, &extra_scope);
    assert_eq!(missing.status, RustMetadataRunStatus::MissingTool);
    let wrong = run_with_path_entries(&entries, "0.0.0-nonexistent", &root, &extra_scope);
    assert_eq!(
        wrong.status,
        RustMetadataRunStatus::VersionMismatch,
        "{wrong:?}"
    );
    let _ = fs::remove_dir_all(&root);
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "aw-swe-rust-metadata-test-{label}-{}-{counter}-{nanos}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("could not create test dir {}: {err}", dir.display()),
        }
    }
    panic!("could not create a unique test dir for {label}");
}
