//! Regression coverage for writable-repository isolation: one
//! check's reactor output must never become another check's
//! trusted input, and the provisioned cache must stay unchanged.

use super::tests::{TestSnapshot, request, unique_temp_dir, verified_toolchain};
use super::*;
use crate::java_repo_isolation::COLLECTION_REPO_PREFIX;

#[test]
fn invocation_writes_to_isolated_repo_with_trusted_tail() {
    let toolchain = verified_toolchain();
    let root_a = PathBuf::from("snapshot-a");
    let root_b = PathBuf::from("snapshot-b");
    let prepared = prepare_request(&request("mod-a", None, &[])).expect("request prepares");
    let pom = PathBuf::from("mod-a/pom.xml");
    let (writable_a, args_a, _) = build_invocation(&toolchain, &root_a, &pom, &prepared);
    let (writable_b, args_b, _) = build_invocation(&toolchain, &root_b, &pom, &prepared);
    let joined_a = args_a
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    let joined_b = args_b
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    for joined in [&joined_a, &joined_b] {
        let tail = joined
            .split_whitespace()
            .find(|token| token.starts_with("-Dmaven.repo.local.tail="))
            .expect("read-only tail argument");
        assert!(
            tail.contains(&toolchain.local_repo().display().to_string()),
            "trusted provisioned repo must remain a tail: {joined}"
        );
        let writable = joined
            .split_whitespace()
            .find(|token| token.starts_with("-Dmaven.repo.local="))
            .expect("writable local repo argument");
        assert_ne!(
            writable,
            format!("-Dmaven.repo.local={}", toolchain.local_repo().display()),
            "the writable repo must never be the trusted cache: {joined}"
        );
    }
    assert!(
        writable_a.starts_with(absolutize(&root_a)),
        "{writable_a:?}"
    );
    assert!(
        writable_b.starts_with(absolutize(&root_b)),
        "{writable_b:?}"
    );
    assert_ne!(
        writable_a, writable_b,
        "checks must not share a writable repo"
    );
    assert_ne!(
        joined_a, joined_b,
        "distinct checks must pass distinct repo paths"
    );
    assert_ne!(reactor_repo(&root_a), reactor_repo(&root_b));
}

// Real reactor install: a dependent module resolves its sibling
// artifact only from this check's isolated repository; an
// independent single-module check cannot see it and the trusted
// cache is never written.
#[test]
fn reactor_install_isolates_candidate_artifacts_from_other_checks() {
    let toolchain = verified_toolchain();
    let trusted_core = toolchain
        .local_repo()
        .join("itinstall")
        .join("core")
        .join("1.0");
    // Remove any residue from an earlier contaminated run so the
    // fixture coordinates are provably absent from trusted input.
    let _ = fs::remove_dir_all(&trusted_core);
    let pinned_surefire = toolchain.surefire_jar();
    let trusted_before = fs::read(pinned_surefire).expect("pinned surefire jar");
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("java-reactor-install"),
    };
    let reactor = reactor_repo(&snapshot.root);
    snapshot.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
<modelVersion>4.0.0</modelVersion>
<groupId>itinstall</groupId><artifactId>reactor-parent</artifactId><version>1.0</version>
<packaging>pom</packaging><modules><module>core</module><module>app</module></modules>
<build><pluginManagement><plugins>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-compiler-plugin</artifactId><version>3.14.0</version><configuration><release>25</release></configuration></plugin>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-resources-plugin</artifactId><version>3.3.1</version></plugin>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-surefire-plugin</artifactId><version>3.5.6</version></plugin>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-install-plugin</artifactId><version>3.1.4</version></plugin>
</plugins></pluginManagement></build></project>"#,
    );
    let module = |artifact: &str, deps: &str| {
        format!(
            r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
<modelVersion>4.0.0</modelVersion>
<parent><groupId>itinstall</groupId><artifactId>reactor-parent</artifactId><version>1.0</version><relativePath>../pom.xml</relativePath></parent>
<artifactId>{artifact}</artifactId><dependencies>{deps}</dependencies></project>"#
        )
    };
    snapshot.write("core/pom.xml", &module("core", ""));
    snapshot.write(
        "core/src/main/java/sample/Core.java",
        "package sample;\npublic final class Core { public static int value() { return 7; } }\n",
    );
    snapshot.write(
        "app/pom.xml",
        &module(
            "app",
            "<dependency><groupId>itinstall</groupId><artifactId>core</artifactId><version>1.0</version></dependency>\
             <dependency><groupId>org.junit.jupiter</groupId><artifactId>junit-jupiter</artifactId><version>5.12.2</version><scope>test</scope></dependency>",
        ),
    );
    snapshot.write(
        "app/src/test/java/sample/AppTest.java",
        "package sample;\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\npublic class AppTest {\n@Test void usesCore() { assertEquals(7, Core.value()); }\n}\n",
    );
    assert!(!reactor.join("itinstall/core/1.0/core-1.0.jar").exists());
    let install = run_reactor_install(
        &toolchain,
        &snapshot.root,
        "",
        &["app".to_string()],
        &[],
        std::time::Duration::from_secs(120),
    );
    assert_eq!(
        install.status,
        JavaNativeRunStatus::Completed,
        "{install:?}"
    );
    assert!(
        reactor.join("itinstall/core/1.0/core-1.0.jar").exists(),
        "install must write into the check's isolated repo: {install:?}"
    );
    assert!(
        !trusted_core.exists(),
        "install must never publish candidate output into the trusted cache"
    );
    // A can resolve its own reactor artifact through the read-only tail.
    let run = run_surefire_collection(
        &toolchain,
        &snapshot.root,
        &request("app", None, &[]),
        std::time::Duration::from_secs(120),
    );
    assert_eq!(run.status, JavaNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.total_tests, Some(1), "{run:?}");

    // Independent check B uses a different scratch root and needs
    // the same coordinates: it must fail instead of resolving A's
    // reactor artifact from shared state.
    let mut other = TestSnapshot {
        root: unique_temp_dir("java-reactor-isolation-b"),
    };
    other.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
<modelVersion>4.0.0</modelVersion>
<groupId>itinstallb</groupId><artifactId>b-check</artifactId><version>1.0</version>
<dependencies>
<dependency><groupId>itinstall</groupId><artifactId>core</artifactId><version>1.0</version></dependency>
<dependency><groupId>org.junit.jupiter</groupId><artifactId>junit-jupiter</artifactId><version>5.12.2</version><scope>test</scope></dependency>
</dependencies>
<build><pluginManagement><plugins>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-compiler-plugin</artifactId><version>3.14.0</version><configuration><release>25</release></configuration></plugin>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-resources-plugin</artifactId><version>3.3.1</version></plugin>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-surefire-plugin</artifactId><version>3.5.6</version></plugin>
</plugins></pluginManagement></build></project>"#,
    );
    other.write(
        "src/main/java/sample/BDep.java",
        "package sample; public final class BDep { public static int value() { return 7; } }\n",
    );
    other.write(
        "src/test/java/sample/BTest.java",
        "package sample;\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\npublic class BTest { @Test void one() { assertEquals(7, BDep.value()); } }\n",
    );
    let other_run = run_surefire_collection(
        &toolchain,
        &other.root,
        &request("", None, &[]),
        std::time::Duration::from_secs(120),
    );
    assert_eq!(
        other_run.status,
        JavaNativeRunStatus::Failed,
        "{other_run:?}"
    );
    assert_eq!(other_run.total_tests, None, "{other_run:?}");
    assert_eq!(other_run.native_exit, Some(1), "{other_run:?}");
    assert!(
        !reactor_repo(&other.root)
            .join("itinstall/core/1.0/core-1.0.jar")
            .exists(),
        "B must not inherit A's reactor artifact"
    );
    assert!(
        !trusted_core.exists(),
        "trusted cache stayed free of candidate output"
    );
    assert_eq!(
        fs::read(pinned_surefire).expect("pinned surefire jar"),
        trusted_before,
        "trusted cache content changed during the checks"
    );
    // Per-collection writable repositories are removed after use.
    let leftovers: Vec<_> = fs::read_dir(&snapshot.root)
        .expect("scratch root")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(COLLECTION_REPO_PREFIX)
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "collection repos must be cleaned: {leftovers:?}"
    );
}
