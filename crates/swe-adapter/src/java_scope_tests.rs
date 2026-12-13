use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

struct TestSnapshot {
    root: PathBuf,
}

impl TestSnapshot {
    fn write(&mut self, name: &str, text: &str) {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("fixture dirs");
        }
        fs::write(&path, text).expect("fixture source");
    }
}

impl Drop for TestSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn unique_temp_dir(label: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time after epoch")
        .as_nanos();
    let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "swe-java-scope-{label}-{stamp}-{serial}",
        label = label.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
    ))
}

const ROOT_POM: &str = r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
<modelVersion>4.0.0</modelVersion>
<groupId>sample</groupId><artifactId>sample-parent</artifactId><version>1.0</version>
<packaging>pom</packaging>
<modules><module>lib</module><module>app</module><module>direct</module><module>solo</module></modules>
<dependencyManagement><dependencies>
<dependency><groupId>sample</groupId><artifactId>lib-core</artifactId><version>1.0</version></dependency>
</dependencies></dependencyManagement>
<profiles><profile><id>only-extra</id><modules><module>extra</module></modules></profile></profiles>
</project>
"#;

fn child_pom(parent_artifact: &str, artifact: &str, extra: &str) -> String {
    format!(
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
<modelVersion>4.0.0</modelVersion>
<parent><groupId>sample</groupId><artifactId>{parent_artifact}</artifactId><version>1.0</version></parent>
<artifactId>{artifact}</artifactId>
{extra}</project>
"#
    )
}

fn dep(artifact: &str, version: Option<&str>) -> String {
    match version {
        Some(v) => format!(
            "<dependency><groupId>sample</groupId><artifactId>{artifact}</artifactId><version>{v}</version></dependency>"
        ),
        None => format!(
            "<dependency><groupId>sample</groupId><artifactId>{artifact}</artifactId></dependency>"
        ),
    }
}

/// Reactor: lib (aggregator) -> core, util (managed-version dep
/// on core); app -> util and solo@9.9 (version mismatch, not a
/// reactor edge); direct -> core via ${project.version}; solo
/// independent; extra only under profile `only-extra`, depended
/// on by app only under profile `with-extra`.
fn build_snapshot(label: &str) -> TestSnapshot {
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir(label),
    };
    snapshot.write("pom.xml", ROOT_POM);
    snapshot.write(
        "lib/pom.xml",
        &child_pom(
            "sample-parent",
            "lib-agg",
            "<packaging>pom</packaging><modules><module>core</module><module>util</module></modules>",
        ),
    );
    snapshot.write("lib/core/pom.xml", &child_pom("lib-agg", "lib-core", ""));
    snapshot.write(
        "lib/util/pom.xml",
        &child_pom(
            "lib-agg",
            "lib-util",
            &format!("<dependencies>{}</dependencies>", dep("lib-core", None)),
        ),
    );
    snapshot.write(
        "app/pom.xml",
        &child_pom(
            "sample-parent",
            "app",
            &format!(
                "<dependencies>{}{}</dependencies>\
                 <profiles><profile><id>with-extra</id><dependencies>{}</dependencies></profile></profiles>",
                dep("lib-util", Some("1.0")),
                dep("solo", Some("9.9")),
                dep("extra", Some("1.0")),
            ),
        ),
    );
    snapshot.write(
        "direct/pom.xml",
        &child_pom(
            "sample-parent",
            "direct",
            &format!(
                "<dependencies>{}</dependencies>",
                dep("lib-core", Some("${project.version}"))
            ),
        ),
    );
    snapshot.write("solo/pom.xml", &child_pom("sample-parent", "solo", ""));
    snapshot.write("extra/pom.xml", &child_pom("sample-parent", "extra", ""));
    snapshot.write(
        "lib/core/src/main/java/sample/Core.java",
        "package sample;\npublic class Core {}\n",
    );
    snapshot
}

fn model(snapshot: &TestSnapshot) -> JavaProjectModel {
    load_project_model(&snapshot.root, "").expect("fixture model loads")
}

fn dirs(model: &JavaProjectModel) -> Vec<&str> {
    model.modules.iter().map(|m| m.dir.as_str()).collect()
}

#[test]
fn core_change_requires_transitive_dependents_not_unrelated_modules() {
    let snapshot = build_snapshot("core dependents");
    let model = model(&snapshot);
    assert_eq!(
        dirs(&model),
        [
            "", "app", "direct", "extra", "lib", "lib/core", "lib/util", "solo"
        ]
    );
    assert_eq!(
        model.owner_for_path("lib/core/src/main/java/sample/Core.java", &[]),
        Some("lib/core".to_string())
    );

    let changed = ["lib/core/src/main/java/sample/Core.java".to_string()];
    let resolution = model.resolve(&changed, &[]);
    assert_eq!(
        resolution.status,
        JavaScopeStatus::Completed,
        "{resolution:?}"
    );
    assert_eq!(resolution.seed_modules, ["lib/core"]);
    // util via the managed version, direct via the interpolated
    // ${project.version}, app transitively via util. solo (only
    // a version-mismatched dependency of app), the aggregators,
    // and the profile-only extra module are not credited.
    assert_eq!(
        resolution.affected_modules,
        ["app", "direct", "lib/core", "lib/util"]
    );
    assert_eq!(
        resolution.requested,
        [
            "module:app",
            "module:direct",
            "module:lib/core",
            "module:lib/util"
        ]
    );
    assert_eq!(resolution.reason, None);
}

#[test]
fn unrelated_and_leaf_changes_credit_only_their_owner() {
    let snapshot = build_snapshot("leaf owners");
    let model = model(&snapshot);

    // app declares solo@9.9 while the reactor solo is 1.0: that
    // is an external artifact, so a solo change does not reach
    // app.
    let solo = model.resolve(&["solo/src/main/java/sample/Solo.java".to_string()], &[]);
    assert_eq!(solo.status, JavaScopeStatus::Completed, "{solo:?}");
    assert_eq!(solo.affected_modules, ["solo"]);

    let app = model.resolve(&["app/src/main/java/sample/Main.java".to_string()], &[]);
    assert_eq!(app.affected_modules, ["app"]);

    // A leaf module's own POM is a build input for its seed and
    // dependents, not a project fallback.
    let pom = model.resolve(&["lib/core/pom.xml".to_string()], &[]);
    assert_eq!(pom.status, JavaScopeStatus::Completed, "{pom:?}");
    assert_eq!(
        pom.affected_modules,
        ["app", "direct", "lib/core", "lib/util"]
    );
}

#[test]
fn unclear_ownership_falls_back_to_the_declared_project_with_reason() {
    let snapshot = build_snapshot("fallbacks");
    let model = model(&snapshot);
    let included = ["", "app", "direct", "lib", "lib/core", "lib/util", "solo"];

    for (changed, needle) in [
        ("pom.xml", "aggregator build input"),
        ("lib/pom.xml", "aggregator build input"),
        ("lib/notes.txt", "outside its submodules"),
        ("README.md", "outside its submodules"),
        ("lib/core/target/classes/sample/Core.class", "build output"),
    ] {
        let resolution = model.resolve(&[changed.to_string()], &[]);
        assert_eq!(
            resolution.status,
            JavaScopeStatus::ProjectFallback,
            "{changed}: {resolution:?}"
        );
        assert_eq!(resolution.affected_modules, included, "{changed}");
        assert!(
            resolution
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains(needle)),
            "{changed}: {resolution:?}"
        );
        assert!(
            resolution.requested.contains(&"module:.".to_string()),
            "{changed}"
        );
        assert!(resolution.seed_modules.is_empty(), "{changed}");
    }
}

#[test]
fn profile_scope_adds_modules_and_profile_declared_edges() {
    let snapshot = build_snapshot("profiles");
    let model = model(&snapshot);
    let core = "lib/core/src/main/java/sample/Core.java".to_string();

    let with_extra_module = model.resolve(std::slice::from_ref(&core), &["only-extra".to_string()]);
    assert_eq!(with_extra_module.status, JavaScopeStatus::Completed);
    assert_eq!(
        with_extra_module.affected_modules,
        ["app", "direct", "lib/core", "lib/util"]
    );
    assert!(
        with_extra_module
            .requested
            .contains(&"profile:only-extra".to_string())
    );

    // extra joins the reactor under only-extra, and app depends
    // on it under with-extra: both profiles together put app in
    // extra's affected scope.
    let extra = "extra/src/main/java/sample/Extra.java".to_string();
    let both = model.resolve(
        std::slice::from_ref(&extra),
        &["only-extra".to_string(), "with-extra".to_string()],
    );
    assert_eq!(both.status, JavaScopeStatus::Completed, "{both:?}");
    assert_eq!(both.affected_modules, ["app", "extra"]);

    // Without only-extra the extra module is not in the reactor
    // at all, so its path cannot narrow to a module.
    let inactive = model.resolve(&[extra], &[]);
    assert_eq!(
        inactive.status,
        JavaScopeStatus::ProjectFallback,
        "{inactive:?}"
    );

    // A declared profile that no POM declares cannot be scoped.
    let unknown = model.resolve(std::slice::from_ref(&core), &["nope".to_string()]);
    assert_eq!(unknown.status, JavaScopeStatus::Incomplete, "{unknown:?}");
    assert!(unknown.affected_modules.is_empty());
    assert!(
        unknown
            .requested
            .contains(&"path:lib/core/src/main/java/sample/Core.java".to_string())
    );
    assert!(unknown.requested.contains(&"profile:nope".to_string()));
    assert_eq!(unknown.covered_tokens(&["lib/core"]), Vec::<String>::new());
}

#[test]
fn module_listed_both_base_and_profile_is_always_included() {
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("both ways module"),
    };
    snapshot.write(
        "pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>root</artifactId><version>1</version><packaging>pom</packaging><modules><module>shared</module></modules><profiles><profile><id>p1</id><modules><module>shared</module></modules></profile></profiles></project>"#,
    );
    snapshot.write(
        "shared/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><parent><groupId>g</groupId><artifactId>root</artifactId><version>1</version></parent><artifactId>shared</artifactId></project>"#,
    );
    let model = model(&snapshot);
    // Entry order must not narrow a base-listed module to the
    // profile that also lists it.
    let resolution = model.resolve(&["shared/src/A.java".to_string()], &[]);
    assert_eq!(
        resolution.status,
        JavaScopeStatus::Completed,
        "{resolution:?}"
    );
    assert_eq!(resolution.affected_modules, ["shared"]);
    assert_eq!(model.included_modules(&[]), ["", "shared"]);
}

#[test]
fn profile_only_aggregator_gates_its_base_listed_children() {
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("profile aggregator"),
    };
    snapshot.write(
        "pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>root</artifactId><version>1</version><packaging>pom</packaging><modules><module>app</module></modules><profiles><profile><id>only-agg</id><modules><module>profagg</module></modules></profile></profiles></project>"#,
    );
    snapshot.write(
        "profagg/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><parent><groupId>g</groupId><artifactId>root</artifactId><version>1</version></parent><artifactId>profagg</artifactId><packaging>pom</packaging><modules><module>inner</module></modules></project>"#,
    );
    snapshot.write(
        "profagg/inner/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><parent><groupId>g</groupId><artifactId>profagg</artifactId><version>1</version></parent><artifactId>inner</artifactId></project>"#,
    );
    snapshot.write(
        "app/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><parent><groupId>g</groupId><artifactId>root</artifactId><version>1</version></parent><artifactId>app</artifactId><dependencies><dependency><groupId>g</groupId><artifactId>inner</artifactId><version>1</version></dependency></dependencies></project>"#,
    );
    let model = model(&snapshot);

    // inner is base-listed, but only by profagg: while the
    // aggregator's profile is inactive neither enters the
    // reactor, and app's dependency on inner is external.
    assert_eq!(model.included_modules(&[]), ["", "app"]);
    let inactive = model.resolve(&["profagg/inner/src/A.java".to_string()], &[]);
    assert_eq!(
        inactive.status,
        JavaScopeStatus::ProjectFallback,
        "{inactive:?}"
    );
    assert_eq!(inactive.affected_modules, ["", "app"]);

    // With the profile active the whole chain is in, and app
    // is inner's dependent.
    assert_eq!(
        model.included_modules(&["only-agg"]),
        ["", "app", "profagg", "profagg/inner"]
    );
    let active = model.resolve(
        &["profagg/inner/src/A.java".to_string()],
        &["only-agg".to_string()],
    );
    assert_eq!(active.status, JavaScopeStatus::Completed, "{active:?}");
    assert_eq!(active.affected_modules, ["app", "profagg/inner"]);
}

#[test]
fn lenient_profile_parsing_keeps_the_model_loadable() {
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("lenient profiles"),
    };
    // An id-less profile and a profile with a malformed
    // dependency must not fail the parse (classpath resolution
    // tolerated both before profiles were read).
    snapshot.write(
        "pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>root</artifactId><version>1</version><profiles><profile><modules><module>ghost</module></modules></profile><profile><id>broken</id><dependencies><dependency><artifactId>no-group</artifactId></dependency></dependencies></profile></profiles></project>"#,
    );
    let model = load_project_model(&snapshot.root, "").expect("lenient profile parse loads");
    assert_eq!(dirs(&model), [""]);
}

#[test]
fn requested_stays_full_when_a_unit_fails_to_complete() {
    let snapshot = build_snapshot("requested covered");
    let model = model(&snapshot);
    let resolution = model.resolve(
        &["lib/core/src/main/java/sample/Core.java".to_string()],
        &["only-extra".to_string()],
    );
    assert_eq!(resolution.status, JavaScopeStatus::Completed);

    // util failed: requested still names every affected unit,
    // covered credits only the completed ones and no profile
    // token for the partially covered profile scope.
    assert_eq!(
        resolution.covered_tokens(&["lib/core", "app"]),
        ["module:app".to_string(), "module:lib/core".to_string(),]
    );
    assert_eq!(resolution.covered_tokens(&[]), Vec::<String>::new());
    assert_eq!(
        resolution.covered_tokens(&["lib/util", "lib/core", "direct", "app"]),
        resolution.requested
    );
}

#[test]
fn unreadable_model_is_incomplete_never_a_narrowed_guess() {
    // A listed module whose POM is missing.
    let mut missing = TestSnapshot {
        root: unique_temp_dir("missing pom"),
    };
    missing.write(
        "pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>root</artifactId><version>1</version><packaging>pom</packaging><modules><module>ghost</module></modules></project>"#,
    );
    let resolution = resolve_project_scope(&missing.root, "", &["ghost/A.java".to_string()], &[]);
    assert_eq!(
        resolution.status,
        JavaScopeStatus::Incomplete,
        "{resolution:?}"
    );
    assert!(
        resolution
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("missing POM at ghost/pom.xml"))
    );
    assert!(resolution.affected_modules.is_empty());

    // A malformed module POM: the reason stays repo-relative.
    let mut malformed = TestSnapshot {
        root: unique_temp_dir("malformed pom"),
    };
    malformed.write("pom.xml", ROOT_POM);
    malformed.write(
        "lib/pom.xml",
        &child_pom(
            "sample-parent",
            "lib-agg",
            "<packaging>pom</packaging><modules><module>core</module></modules>",
        ),
    );
    malformed.write(
        "lib/core/pom.xml",
        "<project><artifactId>lib-core</artifactId>",
    );
    malformed.write("app/pom.xml", &child_pom("sample-parent", "app", ""));
    malformed.write("direct/pom.xml", &child_pom("sample-parent", "direct", ""));
    malformed.write("solo/pom.xml", &child_pom("sample-parent", "solo", ""));
    malformed.write("extra/pom.xml", &child_pom("sample-parent", "extra", ""));
    let resolution =
        resolve_project_scope(&malformed.root, "", &["lib/core/A.java".to_string()], &[]);
    assert_eq!(
        resolution.status,
        JavaScopeStatus::Incomplete,
        "{resolution:?}"
    );
    let reason = resolution.reason.expect("incomplete reason");
    assert!(reason.contains("lib/core/pom.xml"), "{reason}");
    assert!(
        !reason.contains(&malformed.root.display().to_string()),
        "reason must stay repo-relative: {reason}"
    );
    assert!(
        resolution
            .requested
            .iter()
            .all(|t| t.starts_with("path:") || t.starts_with("profile:"))
    );
}

#[test]
fn invalid_changed_paths_and_profiles_are_incomplete() {
    let snapshot = build_snapshot("invalid inputs");
    let model = model(&snapshot);
    for changed in ["../escape.java", "/abs.java", "a//b.java", "a\\b.java"] {
        let resolution = model.resolve(&[changed.to_string()], &[]);
        assert_eq!(resolution.status, JavaScopeStatus::Incomplete, "{changed}");
        assert!(resolution.affected_modules.is_empty(), "{changed}");
    }
    let resolution = model.resolve(
        &["lib/core/A.java".to_string()],
        &["bad profile".to_string()],
    );
    assert_eq!(resolution.status, JavaScopeStatus::Incomplete);
    assert!(
        resolution
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("invalid Maven profile name"))
    );
}

#[test]
fn single_module_project_is_its_own_unit() {
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("single module"),
    };
    snapshot.write(
        "pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>only</artifactId><version>2.0</version></project>"#,
    );
    let model = model(&snapshot);
    assert_eq!(dirs(&model), [""]);
    assert_eq!(model.modules[0].coordinate(), "g:only:2.0");

    let src = model.resolve(&["src/main/java/sample/A.java".to_string()], &[]);
    assert_eq!(src.status, JavaScopeStatus::Completed, "{src:?}");
    assert_eq!(src.affected_modules, [""]);
    assert_eq!(src.requested, ["module:."]);

    let pom = model.resolve(&["pom.xml".to_string()], &[]);
    assert_eq!(pom.status, JavaScopeStatus::Completed, "{pom:?}");
    assert_eq!(pom.seed_modules, [""]);
}

#[test]
fn subdirectory_project_keeps_snapshot_relative_identity() {
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("subproject"),
    };
    snapshot.write(
        "java/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>g</groupId><artifactId>root</artifactId><version>1</version><packaging>pom</packaging><modules><module>mod</module></modules></project>"#,
    );
    snapshot.write(
        "java/mod/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><parent><groupId>g</groupId><artifactId>root</artifactId><version>1</version></parent><artifactId>mod</artifactId></project>"#,
    );
    let model = load_project_model(&snapshot.root, "java").expect("subproject loads");
    let inside = model.resolve(&["java/mod/src/A.java".to_string()], &[]);
    assert_eq!(inside.status, JavaScopeStatus::Completed, "{inside:?}");
    assert_eq!(inside.affected_modules, ["java/mod"]);
    assert_eq!(inside.requested, ["module:java/mod"]);

    let outside = model.resolve(&["other/B.java".to_string()], &[]);
    assert_eq!(
        outside.status,
        JavaScopeStatus::ProjectFallback,
        "{outside:?}"
    );
    assert_eq!(outside.affected_modules, ["java", "java/mod"]);
}

#[test]
fn empty_change_set_requests_no_modules() {
    let snapshot = build_snapshot("empty changes");
    let model = model(&snapshot);
    let resolution = model.resolve(&[], &["only-extra".to_string()]);
    assert_eq!(resolution.status, JavaScopeStatus::Completed);
    assert!(resolution.affected_modules.is_empty());
    assert_eq!(resolution.requested, ["profile:only-extra"]);
    assert_eq!(resolution.covered_tokens(&[]), Vec::<String>::new());
}
