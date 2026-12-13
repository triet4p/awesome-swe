use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn real_jdk_home() -> PathBuf {
    env_home("JAVA_HOME").expect("JAVA_HOME must be set for real Java tests")
}

fn real_maven_home() -> PathBuf {
    env_home("MAVEN_HOME")
        .or_else(|| env_home("M2_HOME"))
        .expect("MAVEN_HOME must be set for real Java tests")
}

fn real_local_repo() -> PathBuf {
    detected_local_repo().expect("user home must be detectable for real Java tests")
}

fn pin_with_jdk(version: &str) -> JavaToolchainPin {
    JavaToolchainPin {
        jdk: version.to_string(),
        ..embedded_pin().expect("embedded pin parses")
    }
}

fn pin_with_maven(version: &str) -> JavaToolchainPin {
    JavaToolchainPin {
        maven: version.to_string(),
        ..embedded_pin().expect("embedded pin parses")
    }
}

#[test]
fn parse_embedded_lock_and_rejects_malformed() {
    let pin = embedded_pin().expect("embedded pin parses");
    for token in [
        &pin.jdk,
        &pin.maven,
        &pin.formatter,
        &pin.error_prone,
        &pin.surefire,
    ] {
        assert!(pin_token(&format!("\"{token}\"")).is_some());
    }
    for text in [
        // Missing surefire pin.
        "jdk = \"1\"\nmaven = \"1\"\nformatter = \"1\"\nerror_prone = \"1\"\n",
        // Duplicate jdk pin.
        "jdk = \"1\"\njdk = \"1\"\nmaven = \"1\"\nformatter = \"1\"\nerror_prone = \"1\"\nsurefire = \"1\"\n",
        // Unknown pin.
        "jdk = \"1\"\nmaven = \"1\"\nformatter = \"1\"\nerror_prone = \"1\"\nsurefire = \"1\"\nspotbugs = \"1\"\n",
        // Unquoted value.
        "jdk = 1\nmaven = \"1\"\nformatter = \"1\"\nerror_prone = \"1\"\nsurefire = \"1\"\n",
        // Whitespace inside the token.
        "jdk = \"1 beta\"\nmaven = \"1\"\nformatter = \"1\"\nerror_prone = \"1\"\nsurefire = \"1\"\n",
    ] {
        let err = parse_java_pin_lock(text).expect_err("malformed lock rejected");
        assert_eq!(err.status, JavaProbeStatus::Failed, "{text}");
    }
}

#[test]
fn resolve_real_pinned_toolchain() {
    let pin = embedded_pin().expect("embedded pin parses");
    let toolchain = JavaToolchain::resolve_with(
        &pin,
        Some(&real_jdk_home()),
        Some(&real_maven_home()),
        &real_local_repo(),
        &[],
    )
    .expect("pinned Java toolchain resolves");
    assert!(toolchain.java.is_absolute());
    assert!(toolchain.javac.is_absolute());
    assert!(toolchain.maven.is_absolute());
    assert_eq!(toolchain.jdk_version(), pin.jdk);
    assert_eq!(toolchain.maven_version(), pin.maven);
    assert_eq!(
        toolchain.java.parent(),
        toolchain.javac.parent(),
        "java and javac share the probed JDK bin directory"
    );
    assert_eq!(toolchain.formatter_version(), pin.formatter);
    assert_eq!(toolchain.error_prone_version(), pin.error_prone);
    assert_eq!(toolchain.surefire_version(), pin.surefire);
    for jar in [
        toolchain.formatter_jar(),
        toolchain.error_prone_jar(),
        toolchain.surefire_jar(),
    ] {
        assert!(jar.is_file(), "{} is a provisioned artifact", jar.display());
    }
    // The probed tool is the called tool: invoking the stored
    // paths again reproduces the pinned versions.
    for (exe, name, expected) in [
        (toolchain.javac_executable(), "javac", pin.jdk.as_str()),
        (toolchain.java_executable(), "java", pin.jdk.as_str()),
    ] {
        let output = run_version_probe(exe).expect("stored path spawns");
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            parse_named_version(&String::from_utf8_lossy(&output.stdout), name).as_deref(),
            Some(expected)
        );
    }
    let output = run_version_probe(toolchain.maven_executable()).expect("stored mvn spawns");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        parse_maven_version(&String::from_utf8_lossy(&output.stdout), "Maven").as_deref(),
        Some(pin.maven.as_str())
    );
    // Environment-detection entry point resolves the same pins.
    let via_env = JavaToolchain::resolve(&pin).expect("env toolchain resolves");
    assert_eq!(via_env.jdk_version(), pin.jdk);
    assert_eq!(via_env.maven_version(), pin.maven);
}

#[test]
fn wrong_jdk_pin_is_version_mismatch() {
    let err = JavaToolchain::resolve_with(
        &pin_with_jdk("0.0.0"),
        Some(&real_jdk_home()),
        Some(&real_maven_home()),
        &real_local_repo(),
        &[],
    )
    .expect_err("wrong JDK pin mismatches");
    assert_eq!(err.status, JavaProbeStatus::VersionMismatch, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_JDK));
    assert!(
        err.observed.as_deref().is_some_and(|v| v.contains('.')),
        "observed {observed:?} is reported",
        observed = err.observed
    );
}

#[test]
fn wrong_maven_pin_is_version_mismatch() {
    let err = JavaToolchain::resolve_with(
        &pin_with_maven("0.0.0"),
        Some(&real_jdk_home()),
        Some(&real_maven_home()),
        &real_local_repo(),
        &[],
    )
    .expect_err("wrong Maven pin mismatches");
    assert_eq!(err.status, JavaProbeStatus::VersionMismatch, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_MAVEN));
    assert_eq!(
        err.observed.as_deref(),
        Some(embedded_pin().unwrap().maven.as_str())
    );
}

#[test]
fn first_candidate_wrong_never_falls_back() {
    // A present-but-unusable first javac must be terminal even
    // though the real JDK sits later in the same entries.
    let first = unique_temp_dir("first-javac");
    fs::write(
        first.join(executable_candidates("javac").into_iter().next().unwrap()),
        b"",
    )
    .expect("fake javac");
    let real_bin = real_jdk_home().join("bin");
    let err = JavaToolchain::resolve_with(
        &embedded_pin().unwrap(),
        None,
        Some(&real_maven_home()),
        &real_local_repo(),
        &[first.clone(), real_bin],
    )
    .expect_err("first candidate failure is terminal");
    assert_eq!(err.tool, Some(TOOL_JDK), "{err:?}");
    assert_ne!(err.status, JavaProbeStatus::MissingTool, "{err:?}");
    let _ = fs::remove_dir_all(&first);
}

#[test]
fn missing_jdk_is_distinct() {
    let empty = unique_temp_dir("no-jdk");
    let err = JavaToolchain::resolve_with(
        &embedded_pin().unwrap(),
        Some(&empty),
        Some(&real_maven_home()),
        &real_local_repo(),
        &[],
    )
    .expect_err("JAVA_HOME without javac is a missing JDK");
    assert_eq!(err.status, JavaProbeStatus::MissingTool, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_JDK));
    let _ = fs::remove_dir_all(&empty);

    let err = JavaToolchain::resolve_with(
        &embedded_pin().unwrap(),
        None,
        Some(&real_maven_home()),
        &real_local_repo(),
        &[],
    )
    .expect_err("no JDK anywhere is a missing JDK");
    assert_eq!(err.status, JavaProbeStatus::MissingTool, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_JDK));
}

#[test]
fn missing_maven_is_distinct() {
    let empty = unique_temp_dir("no-maven");
    let err = JavaToolchain::resolve_with(
        &embedded_pin().unwrap(),
        Some(&real_jdk_home()),
        Some(&empty),
        &real_local_repo(),
        &[],
    )
    .expect_err("Maven home without mvn is a missing Maven");
    assert_eq!(err.status, JavaProbeStatus::MissingTool, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_MAVEN));
    let _ = fs::remove_dir_all(&empty);
}

#[test]
fn missing_plugin_artifact_is_missing_component() {
    let repo = unique_temp_dir("empty-repo");
    let pin = embedded_pin().unwrap();
    let err = JavaToolchain::resolve_with(
        &pin,
        Some(&real_jdk_home()),
        Some(&real_maven_home()),
        &repo,
        &[],
    )
    .expect_err("empty local repo misses the formatter artifact");
    assert_eq!(err.status, JavaProbeStatus::MissingComponent, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_FORMATTER));

    // With formatter and Error Prone provisioned as exact
    // artifacts, the next missing plugin is named instead.
    write_placeholder_jar(
        &repo,
        "com/google/googlejavaformat",
        "google-java-format",
        &pin.formatter,
    );
    write_placeholder_jar(
        &repo,
        "com/google/errorprone",
        "error_prone_core",
        &pin.error_prone,
    );
    let err = JavaToolchain::resolve_with(
        &pin,
        Some(&real_jdk_home()),
        Some(&real_maven_home()),
        &repo,
        &[],
    )
    .expect_err("partial repo misses the Surefire artifact");
    assert_eq!(err.status, JavaProbeStatus::MissingComponent, "{err:?}");
    assert_eq!(err.tool, Some(TOOL_SUREFIRE));
    let _ = fs::remove_dir_all(&repo);
}

fn write_placeholder_jar(repo: &Path, group_path: &str, artifact: &str, version: &str) {
    let dir = repo.join(group_path).join(artifact).join(version);
    fs::create_dir_all(&dir).expect("artifact dir");
    fs::write(dir.join(format!("{artifact}-{version}.jar")), b"pinned")
        .expect("placeholder artifact");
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
            "aw-swe-java-toolchain-test-{label}-{}-{counter}-{nanos}",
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
