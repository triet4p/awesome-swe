use super::*;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn write_artifact(repo: &Path, group: &str, artifact: &str, version: &str, pom: &str) {
    let dir = repo
        .join(group.replace('.', "/"))
        .join(artifact)
        .join(version);
    fs::create_dir_all(&dir).expect("artifact dir");
    fs::write(dir.join(format!("{artifact}-{version}.pom")), pom).expect("pom");
    fs::write(dir.join(format!("{artifact}-{version}.jar")), b"jar").expect("jar");
}

fn pom(parent: Option<(&str, &str, &str)>, body: &str) -> String {
    let parent = match parent {
        Some((group, artifact, version)) => format!(
            "<parent><groupId>{group}</groupId><artifactId>{artifact}</artifactId>\
             <version>{version}</version></parent>"
        ),
        None => String::new(),
    };
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<project>{parent}{body}</project>")
}

fn dep(group: &str, artifact: &str, tail: &str) -> String {
    format!(
        "<dependency><groupId>{group}</groupId><artifactId>{artifact}</artifactId>{tail}</dependency>"
    )
}

#[test]
fn resolves_managed_versions_with_nearest_mediation_and_scope_filtering() {
    let repo = unique_temp_dir("classpath-repo");
    // Parent supplies the managed version of liba through a property.
    write_artifact(
        &repo,
        "com.example",
        "example-parent",
        "1.0",
        &pom(
            None,
            &format!(
                "<groupId>com.example</groupId><artifactId>example-parent</artifactId><version>1.0</version>\
                 <properties><liba.version>2.0</liba.version></properties>\
                 <dependencyManagement><dependencies>{}</dependencies></dependencyManagement>",
                dep("com.example", "liba", "<version>${liba.version}</version>")
            ),
        ),
    );
    write_artifact(
        &repo,
        "com.example",
        "tool",
        "1.0",
        &pom(
            Some(("com.example", "example-parent", "1.0")),
            &format!(
                "<artifactId>tool</artifactId>\
                 <dependencies>\
                 {}\
                 {}\
                 {}\
                 {}\
                 </dependencies>",
                dep("com.example", "liba", ""),
                dep("com.example", "libb", "<version>3.0</version>"),
                dep(
                    "com.example",
                    "libc",
                    "<version>1.0</version><scope>test</scope>"
                ),
                dep(
                    "com.example",
                    "libd",
                    "<version>1.0</version><optional>true</optional>"
                ),
            ),
        ),
    );
    // liba (deeper) wants libb 9.9, which must lose to the direct
    // 3.0, and libe at its own project version.
    write_artifact(
        &repo,
        "com.example",
        "liba",
        "2.0",
        &pom(
            None,
            &format!(
                "<groupId>com.example</groupId><artifactId>liba</artifactId><version>2.0</version>\
                 <dependencies>{}{}</dependencies>",
                dep("com.example", "libb", "<version>9.9</version>"),
                dep(
                    "com.example",
                    "libe",
                    "<version>${project.version}</version>"
                ),
            ),
        ),
    );
    for (artifact, version) in [
        ("libb", "3.0"),
        ("libe", "2.0"),
        ("libc", "1.0"),
        ("libd", "1.0"),
    ] {
        write_artifact(
            &repo,
            "com.example",
            artifact,
            version,
            &pom(
                None,
                &format!(
                    "<groupId>com.example</groupId><artifactId>{artifact}</artifactId>\
                     <version>{version}</version>"
                ),
            ),
        );
    }

    let root_pom = repo.join("com/example/tool/1.0/tool-1.0.pom");
    let classpath = resolve_runtime_classpath(&repo, &root_pom).expect("classpath resolves");
    let names: Vec<String> = classpath
        .iter()
        .map(|path| {
            path.file_name()
                .expect("jar name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        [
            "tool-1.0.jar",
            "liba-2.0.jar",
            "libb-3.0.jar",
            "libe-2.0.jar"
        ]
    );
    let _ = fs::remove_dir_all(&repo);
}

#[test]
fn missing_jar_and_unmanaged_version_are_named_errors() {
    let repo = unique_temp_dir("classpath-missing");
    write_artifact(
        &repo,
        "com.example",
        "needy",
        "1.0",
        &pom(
            None,
            &format!(
                "<groupId>com.example</groupId><artifactId>needy</artifactId><version>1.0</version>\
                 <dependencies>{}</dependencies>",
                dep("com.example", "ghost", "<version>1.0</version>")
            ),
        ),
    );
    // The ghost POM exists but its jar does not.
    let ghost_dir = repo.join("com/example/ghost/1.0");
    fs::create_dir_all(&ghost_dir).expect("ghost dir");
    fs::write(
        ghost_dir.join("ghost-1.0.pom"),
        pom(
            None,
            "<groupId>com.example</groupId><artifactId>ghost</artifactId><version>1.0</version>",
        ),
    )
    .expect("ghost pom");
    let root_pom = repo.join("com/example/needy/1.0/needy-1.0.pom");
    let err = resolve_runtime_classpath(&repo, &root_pom).expect_err("missing jar must fail");
    assert!(err.contains("com.example:ghost:1.0"), "{err}");
    assert!(err.contains("missing artifact jar"), "{err}");

    write_artifact(
        &repo,
        "com.example",
        "unversioned",
        "1.0",
        &pom(
            None,
            &format!(
                "<groupId>com.example</groupId><artifactId>unversioned</artifactId><version>1.0</version>\
                 <dependencies>{}</dependencies>",
                dep("com.example", "liba", "")
            ),
        ),
    );
    let root_pom = repo.join("com/example/unversioned/1.0/unversioned-1.0.pom");
    let err = resolve_runtime_classpath(&repo, &root_pom).expect_err("unmanaged version must fail");
    assert!(
        err.contains("no version for dependency com.example:liba"),
        "{err}"
    );
    let _ = fs::remove_dir_all(&repo);
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "aw-swe-{label}-{}-{counter}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}
