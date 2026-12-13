use super::*;
use crate::java_test_report::parse_surefire_report;
use crate::java_toolchain::{JavaToolchain, embedded_pin};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn request(module: &str, selection: Option<&str>, profiles: &[&str]) -> JavaTestRequest {
    JavaTestRequest {
        stage_id: "test-stage".to_string(),
        job: "test-job".to_string(),
        step: "test-step".to_string(),
        module: module.to_string(),
        selection: selection.map(str::to_string),
        profiles: profiles
            .iter()
            .map(|profile| (*profile).to_string())
            .collect(),
    }
}

fn verified_toolchain() -> JavaToolchain {
    JavaToolchain::resolve(&embedded_pin().expect("embedded pin parses"))
        .expect("pinned Java toolchain resolves in the provisioned environment")
}

fn template(req: &JavaTestRequest) -> JavaTestRun {
    let prepared = prepare_request(req).expect("request prepares");
    base_run(
        req,
        Some(&prepared),
        Some("3.5.6".to_string()),
        vec!["mvn".to_string()],
    )
}

fn report_xml(name: &str, tests: usize, failures: usize, errors: usize, skipped: usize) -> String {
    let mut cases = String::new();
    for index in 0..tests {
        let child = if index < failures {
            "<failure message=\"boom\" type=\"java.lang.AssertionError\"/>"
        } else if index < failures + errors {
            "<error message=\"boom\" type=\"java.lang.RuntimeException\"/>"
        } else if index < failures + errors + skipped {
            "<skipped/>"
        } else {
            ""
        };
        if child.is_empty() {
            cases.push_str(&format!(
                "<testcase name=\"t{index}\" classname=\"{name}\" time=\"0.01\"/>"
            ));
        } else {
            cases.push_str(&format!(
                "<testcase name=\"t{index}\" classname=\"{name}\" time=\"0.01\">{child}</testcase>"
            ));
        }
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <testsuite name=\"{name}\" tests=\"{tests}\" failures=\"{failures}\" \
         errors=\"{errors}\" skipped=\"{skipped}\">{cases}</testsuite>"
    )
}

fn reports(items: &[(&str, String)]) -> Vec<(String, String, String)> {
    items
        .iter()
        .map(|(name, content)| {
            (
                format!("TEST-{name}.xml"),
                content.clone(),
                format!("target/surefire-reports/TEST-{name}.xml"),
            )
        })
        .collect()
}

// Pure payload agreement: no process is spawned.

#[test]
fn evaluator_completes_only_on_agreeing_console_and_reports() {
    let stdout = b"[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0, \
        Time elapsed: 0.1 s -- in sample.ATest\n\
        [WARNING] Tests run: 1, Failures: 0, Errors: 0, Skipped: 1, \
        Time elapsed: 0.1 s -- in sample.ASkippedTest\n\
        [INFO] Tests run: 3, Failures: 0, Errors: 0, Skipped: 1\n";
    let done = evaluate_surefire_output(
        Some(0),
        stdout,
        b"",
        &reports(&[
            ("sample.ATest", report_xml("sample.ATest", 2, 0, 0, 0)),
            (
                "sample.ASkippedTest",
                report_xml("sample.ASkippedTest", 1, 0, 0, 1),
            ),
        ]),
        template(&request("mod-a", None, &[])),
    );
    assert_eq!(done.status, JavaNativeRunStatus::Completed, "{done:?}");
    assert_eq!(done.total_tests, Some(3));
    assert_eq!(done.skipped, Some(1));
    assert_eq!(done.classes.len(), 2);

    // A failing test is a completed collection with failure
    // counters, not a blocked stage.
    let failing_stdout = b"[ERROR] Tests run: 1, Failures: 1, Errors: 0, Skipped: 0, \
        Time elapsed: 0.1 s <<< FAILURE! -- in sample.AFailTest\n\
        [ERROR] Tests run: 1, Failures: 1, Errors: 0, Skipped: 0\n";
    let failing = evaluate_surefire_output(
        Some(1),
        failing_stdout,
        b"",
        &reports(&[(
            "sample.AFailTest",
            report_xml("sample.AFailTest", 1, 1, 0, 0),
        )]),
        template(&request("mod-a", Some("AFailTest"), &[])),
    );
    assert_eq!(
        failing.status,
        JavaNativeRunStatus::Completed,
        "{failing:?}"
    );
    assert_eq!(failing.native_exit, Some(1));
    assert_eq!(failing.failures, Some(1));
}

#[test]
fn evaluator_zero_needs_an_explicit_marker() {
    let empty_summary = b"[INFO] Tests run: 0, Failures: 0, Errors: 0, Skipped: 0\n";
    let zero = evaluate_surefire_output(
        Some(0),
        empty_summary,
        b"",
        &reports(&[]),
        template(&request("mod-a", Some("AEmptyTest"), &[])),
    );
    assert_eq!(zero.status, JavaNativeRunStatus::Completed, "{zero:?}");
    assert_eq!(zero.total_tests, Some(0));
    assert!(zero.classes.is_empty());

    let no_tests = evaluate_surefire_output(
        Some(0),
        b"[INFO] No tests to run.\n",
        b"",
        &reports(&[]),
        template(&request("mod-c", None, &[])),
    );
    assert_eq!(
        no_tests.status,
        JavaNativeRunStatus::Completed,
        "{no_tests:?}"
    );
    assert_eq!(no_tests.total_tests, Some(0));

    // A selection matching nothing prints neither marker: the
    // absence must never complete as a zero.
    let no_match = evaluate_surefire_output(
        Some(0),
        b"[INFO] --- surefire:3.5.6:test (default-cli) @ mod-a ---\n[INFO] BUILD SUCCESS\n",
        b"",
        &reports(&[]),
        template(&request("mod-a", Some("NoSuchTest"), &[])),
    );
    assert_eq!(no_match.status, JavaNativeRunStatus::Failed, "{no_match:?}");
    assert_eq!(no_match.total_tests, None);
    assert!(
        no_match
            .reason
            .clone()
            .expect("reason")
            .contains("never a measured zero"),
        "{no_match:?}"
    );
}

#[test]
fn evaluator_never_completes_stale_missing_malformed_or_blocked() {
    let summary2 = b"[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0\n";
    type EvalCase<'a> = (
        &'a [u8],
        Option<i32>,
        Vec<(String, String, String)>,
        &'a str,
    );
    let cases: Vec<EvalCase> = vec![
        // Positive summary with no reports: missing evidence.
        (summary2, Some(0), reports(&[]), "disagrees with fresh"),
        // Report counters disagree with the console total.
        (
            summary2,
            Some(0),
            reports(&[("sample.ATest", report_xml("sample.ATest", 1, 0, 0, 0))]),
            "disagrees with fresh",
        ),
        // Malformed report: suite claims 2, one testcase present.
        (
            summary2,
            Some(0),
            reports(&[(
                "sample.ATest",
                "<testsuite name=\"sample.ATest\" tests=\"2\" failures=\"0\" \
                 errors=\"0\" skipped=\"0\"><testcase name=\"t\" classname=\"sample.ATest\"/></testsuite>"
                    .to_string(),
            )]),
            "disagree with its testcase",
        ),
        // Not XML at all.
        (
            summary2,
            Some(0),
            reports(&[("sample.ATest", "garbage".to_string())]),
            "no testsuite element",
        ),
        // Skipped-stage marker on a green exit.
        (
            b"[INFO] Tests are skipped.\n",
            Some(0),
            reports(&[]),
            "never a measured zero",
        ),
        // Blocked stage: non-zero exit, no summary.
        (
            b"[ERROR] COMPILATION ERROR\n[INFO] BUILD FAILURE\n",
            Some(1),
            reports(&[]),
            "blocked or failed",
        ),
        // Non-zero exit with a clean summary: no failure explains it.
        (
            b"[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: 0.1 s -- in sample.ATest\n[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0\n",
            Some(1),
            reports(&[("sample.ATest", report_xml("sample.ATest", 2, 0, 0, 0))]),
            "without a recorded",
        ),
    ];
    for (stdout, exit, reports, needle) in cases {
        let run = evaluate_surefire_output(
            exit,
            stdout,
            b"",
            &reports,
            template(&request("mod-a", None, &[])),
        );
        assert_eq!(run.status, JavaNativeRunStatus::Failed, "{run:?}");
        assert_eq!(run.total_tests, None, "{run:?}");
        assert!(run.classes.is_empty(), "{run:?}");
        let reason = run.reason.clone().expect("reason");
        assert!(reason.contains(needle), "{reason} (wanted {needle})");
    }

    // Suite name not matching its file is malformed, and the
    // strict report reader rejects non-numeric counters.
    assert!(
        parse_surefire_report(
            "TEST-sample.ATest.xml",
            &report_xml("sample.OtherTest", 0, 0, 0, 0),
        )
        .is_err()
    );
    assert!(
        parse_surefire_report(
            "TEST-sample.ATest.xml",
            "<testsuite name=\"sample.ATest\" tests=\"x\" failures=\"0\" errors=\"0\" skipped=\"0\"/>",
        )
        .is_err()
    );
}

#[test]
fn invalid_requests_fail_before_any_count() {
    let toolchain = verified_toolchain();
    let snapshot = unique_temp_dir("java-surefire-invalid");
    let bad: Vec<JavaTestRequest> = vec![
        request("../outside", None, &[]),
        request("mod-a", Some("ATest; rm -rf /"), &[]),
        request("mod-a", Some(""), &[]),
        request("mod-a", None, &["-Pevil"]),
        JavaTestRequest {
            stage_id: "bad stage".to_string(),
            ..request("mod-a", None, &[])
        },
    ];
    for req in &bad {
        let run = run_surefire_collection(
            &toolchain,
            &snapshot,
            req,
            std::time::Duration::from_secs(5),
        );
        assert_eq!(run.status, JavaNativeRunStatus::Failed, "{run:?}");
        assert_eq!(run.total_tests, None, "{run:?}");
        assert!(run.invocation.is_empty(), "{run:?}");
    }
    // A well-formed module path with no pom is also no count.
    let missing = run_surefire_collection(
        &toolchain,
        &snapshot,
        &request("mod-missing", None, &[]),
        std::time::Duration::from_secs(5),
    );
    assert_eq!(missing.status, JavaNativeRunStatus::Failed, "{missing:?}");
    assert!(
        missing
            .reason
            .clone()
            .expect("reason")
            .contains("no pom.xml"),
        "{missing:?}"
    );
    let _ = fs::remove_dir_all(&snapshot);
}

#[test]
fn invocation_carries_exact_module_selection_profile_and_pin() {
    let toolchain = verified_toolchain();
    let req = request("libs/mod-a", Some("ATest#one+two"), &["p1", "p2", "p1"]);
    let prepared = prepare_request(&req).expect("request prepares");
    assert_eq!(prepared.profiles, ["p1", "p2"]);
    let pom = PathBuf::from("libs/mod-a/pom.xml");
    let (_, display) = build_invocation(&toolchain, &pom, &prepared);
    let joined = display.join(" ");
    assert!(joined.contains("-o"), "{joined}");
    assert!(joined.contains("-f libs/mod-a/pom.xml"), "{joined}");
    assert!(joined.contains("-P p1,p2"), "{joined}");
    assert!(joined.contains("-Dtest=ATest#one+two"), "{joined}");
    assert!(
        joined.contains("-Dsurefire.failIfNoSpecifiedTests=false"),
        "{joined}"
    );
    assert!(joined.contains("test-compile"), "{joined}");
    assert!(
        joined.contains(&format!(
            "org.apache.maven.plugins:maven-surefire-plugin:{}:test",
            toolchain.surefire_version()
        )),
        "{joined}"
    );
    assert_eq!(
        req.requested_tokens(),
        [
            "stage:test-stage",
            "job:test-job",
            "step:test-step",
            "module:libs/mod-a",
            "selection:ATest#one+two",
            "profile:p1",
            "profile:p2",
            "profile:p1",
        ]
    );
    // Root module token is the explicit "." spelling.
    assert!(
        request("", None, &[])
            .requested_tokens()
            .contains(&"module:.".to_string())
    );
}

// Real invocations against the pinned toolchain in a small
// multi-module build written into a scratch snapshot.

struct TestSnapshot {
    root: PathBuf,
}

impl TestSnapshot {
    fn write(&mut self, name: &str, text: &str) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("fixture dirs");
        fs::write(&path, text).expect("fixture source");
    }
}

impl Drop for TestSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const PARENT_POM: &str = r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
<modelVersion>4.0.0</modelVersion>
<groupId>sample</groupId><artifactId>sample-parent</artifactId><version>1.0</version>
<packaging>pom</packaging>
<properties><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties>
<build><pluginManagement><plugins>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-compiler-plugin</artifactId><version>3.14.0</version><configuration><release>25</release></configuration></plugin>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-resources-plugin</artifactId><version>3.3.1</version></plugin>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-surefire-plugin</artifactId><version>3.5.6</version></plugin>
</plugins></pluginManagement></build>
<profiles><profile><id>only-a</id><build><plugins>
<plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-surefire-plugin</artifactId><configuration><includes><include>**/sample/ATest.java</include></includes></configuration></plugin>
</plugins></build></profile></profiles>
</project>
"#;

fn module_pom(artifact: &str, extra: &str) -> String {
    format!(
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
<modelVersion>4.0.0</modelVersion>
<parent><groupId>sample</groupId><artifactId>sample-parent</artifactId><version>1.0</version><relativePath>../pom.xml</relativePath></parent>
<artifactId>{artifact}</artifactId>
<dependencies><dependency><groupId>org.junit.jupiter</groupId><artifactId>junit-jupiter</artifactId><version>5.12.2</version><scope>test</scope></dependency></dependencies>
{extra}</project>
"#
    )
}

fn build_snapshot(label: &str) -> TestSnapshot {
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir(label),
    };
    snapshot.write("pom.xml", PARENT_POM);
    // mod-a: two passing tests, one empty class, one skipped.
    snapshot.write("mod-a/pom.xml", &module_pom("mod-a", ""));
    snapshot.write(
        "mod-a/src/main/java/sample/A.java",
        "package sample;\npublic final class A { public int value() { return 1; } }\n",
    );
    snapshot.write(
        "mod-a/src/test/java/sample/ATest.java",
        "package sample;\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\npublic class ATest {\n@Test void one() { assertEquals(1, new A().value()); }\n@Test void two() { assertEquals(2, 2); }\n}\n",
    );
    snapshot.write(
        "mod-a/src/test/java/sample/AEmptyTest.java",
        "package sample;\npublic class AEmptyTest {}\n",
    );
    snapshot.write(
        "mod-a/src/test/java/sample/ASkippedTest.java",
        "package sample;\nimport org.junit.jupiter.api.Disabled;\nimport org.junit.jupiter.api.Test;\npublic class ASkippedTest { @Test @Disabled void skipped() {} }\n",
    );
    // mod-b: one passing test in another module.
    snapshot.write("mod-b/pom.xml", &module_pom("mod-b", ""));
    snapshot.write(
        "mod-b/src/main/java/sample/B.java",
        "package sample;\npublic final class B { public int value() { return 2; } }\n",
    );
    snapshot.write(
        "mod-b/src/test/java/sample/BTest.java",
        "package sample;\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\npublic class BTest { @Test void one() { assertEquals(2, new B().value()); } }\n",
    );
    // mod-c: main code only, no test classes at all.
    snapshot.write("mod-c/pom.xml", &module_pom("mod-c", ""));
    snapshot.write(
        "mod-c/src/main/java/sample/C.java",
        "package sample;\npublic final class C { public int value() { return 3; } }\n",
    );
    snapshot
}

fn names(run: &JavaTestRun) -> Vec<&str> {
    run.classes
        .iter()
        .map(|class| class.name.as_str())
        .collect()
}

#[test]
fn real_positive_zero_skipped_failing_and_cross_module_counts_are_scoped() {
    let toolchain = verified_toolchain();
    let mut snapshot = build_snapshot("java surefire scoped snapshot");
    let root = snapshot.root.clone();
    let run_for = |req: &JavaTestRequest| {
        run_surefire_collection(&toolchain, &root, req, std::time::Duration::from_secs(120))
    };

    // mod-a as a whole: 2 run + 1 skipped; mod-b tests are
    // not summed in, and the pinned goal is in the invocation.
    let all = run_for(&request("mod-a", None, &[]));
    assert_eq!(all.status, JavaNativeRunStatus::Completed, "{all:?}");
    assert_eq!(all.native_exit, Some(0));
    assert_eq!(all.version.as_deref(), Some(toolchain.surefire_version()));
    assert_eq!(all.total_tests, Some(3), "{all:?}");
    assert_eq!(all.skipped, Some(1), "{all:?}");
    assert_eq!(names(&all), ["sample.ASkippedTest", "sample.ATest"]);
    assert!(
        all.classes[1].report.ends_with("TEST-sample.ATest.xml"),
        "{all:?}"
    );
    let joined = all.invocation.join(" ");
    assert!(
        joined.contains(&format!(
            "maven-surefire-plugin:{}:test",
            toolchain.surefire_version()
        )),
        "{joined}"
    );
    assert!(joined.contains("mod-a"), "{joined}");
    assert!(!joined.contains("-Dtest="), "{joined}");

    // Selection narrows to exactly the selected class.
    let selected = run_for(&request("mod-a", Some("ATest"), &[]));
    assert_eq!(
        selected.status,
        JavaNativeRunStatus::Completed,
        "{selected:?}"
    );
    assert_eq!(selected.total_tests, Some(2), "{selected:?}");
    assert_eq!(names(&selected), ["sample.ATest"]);

    // Profile reaches Maven: only-a includes just ATest.
    let profiled = run_for(&request("mod-a", None, &["only-a"]));
    assert_eq!(
        profiled.status,
        JavaNativeRunStatus::Completed,
        "{profiled:?}"
    );
    assert_eq!(profiled.total_tests, Some(2), "{profiled:?}");
    assert_eq!(names(&profiled), ["sample.ATest"]);
    assert!(
        profiled.invocation.join(" ").contains("-P only-a"),
        "{profiled:?}"
    );

    // Real zero by selection: AEmptyTest has no tests, while
    // other selections and mod-b do. Nothing masks the zero.
    let zero = run_for(&request("mod-a", Some("AEmptyTest"), &[]));
    assert_eq!(zero.status, JavaNativeRunStatus::Completed, "{zero:?}");
    assert_eq!(zero.total_tests, Some(0), "{zero:?}");
    assert_eq!(zero.skipped, Some(0), "{zero:?}");
    assert!(zero.classes.is_empty(), "{zero:?}");

    // Real zero by module: mod-c has no test classes.
    let mod_c = run_for(&request("mod-c", None, &[]));
    assert_eq!(mod_c.status, JavaNativeRunStatus::Completed, "{mod_c:?}");
    assert_eq!(mod_c.total_tests, Some(0), "{mod_c:?}");

    // mod-b counts only its own single test.
    let mod_b = run_for(&request("mod-b", None, &[]));
    assert_eq!(mod_b.status, JavaNativeRunStatus::Completed, "{mod_b:?}");
    assert_eq!(mod_b.total_tests, Some(1), "{mod_b:?}");
    assert_eq!(names(&mod_b), ["sample.BTest"]);

    // Skipped is distinct from zero: one collected, never run.
    let skipped = run_for(&request("mod-a", Some("ASkippedTest"), &[]));
    assert_eq!(
        skipped.status,
        JavaNativeRunStatus::Completed,
        "{skipped:?}"
    );
    assert_eq!(skipped.total_tests, Some(1), "{skipped:?}");
    assert_eq!(skipped.skipped, Some(1), "{skipped:?}");

    // A failing test completes as a fact with its failure
    // counter and the native exit kept as evidence.
    snapshot.write(
        "mod-a/src/test/java/sample/AFailTest.java",
        "package sample;\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\npublic class AFailTest { @Test void fails() { assertEquals(1, 2); } }\n",
    );
    let failing = run_for(&request("mod-a", Some("AFailTest"), &[]));
    assert_eq!(
        failing.status,
        JavaNativeRunStatus::Completed,
        "{failing:?}"
    );
    assert_eq!(failing.native_exit, Some(1), "{failing:?}");
    assert_eq!(failing.total_tests, Some(1), "{failing:?}");
    assert_eq!(failing.failures, Some(1), "{failing:?}");
}

#[test]
fn real_missing_stale_blocked_and_skipped_never_complete_as_counts() {
    let toolchain = verified_toolchain();
    let mut snapshot = build_snapshot("java surefire stale snapshot");
    let root = snapshot.root.clone();
    let run_for = |req: &JavaTestRequest| {
        run_surefire_collection(&toolchain, &root, req, std::time::Duration::from_secs(120))
    };

    let planted = |snapshot: &mut TestSnapshot| {
        snapshot.write(
            "mod-a/target/surefire-reports/TEST-sample.ATest.xml",
            &report_xml("sample.ATest", 2, 0, 0, 0),
        );
        snapshot.write(
            "mod-a/target/surefire-reports/TEST-sample.ZStaleTest.xml",
            &report_xml("sample.ZStaleTest", 9, 0, 0, 0),
        );
    };

    // Stale reports and a stale class file planted in target
    // do not survive a fresh zero-selection run.
    planted(&mut snapshot);
    snapshot.write("mod-a/target/test-classes/sample/ZStaleTest.class", "stale");
    let zero = run_for(&request("mod-a", Some("AEmptyTest"), &[]));
    assert_eq!(zero.status, JavaNativeRunStatus::Completed, "{zero:?}");
    assert_eq!(zero.total_tests, Some(0), "{zero:?}");
    assert!(zero.classes.is_empty(), "{zero:?}");

    // Blocked stage: compilation fails, surefire never runs,
    // and the planted stale positive report is not counted.
    snapshot.write(
        "mod-a/src/main/java/sample/A.java",
        "package sample;\npublic final class A { public int value() { return missing; } }\n",
    );
    planted(&mut snapshot);
    let blocked = run_for(&request("mod-a", None, &[]));
    assert_eq!(blocked.status, JavaNativeRunStatus::Failed, "{blocked:?}");
    assert_eq!(blocked.total_tests, None, "{blocked:?}");
    assert!(blocked.classes.is_empty(), "{blocked:?}");
    assert!(
        blocked
            .reason
            .clone()
            .expect("reason")
            .contains("blocked or failed"),
        "{blocked:?}"
    );

    // A module whose build skips tests completes no count.
    snapshot.write(
        "mod-a/src/main/java/sample/A.java",
        "package sample;\npublic final class A { public int value() { return 1; } }\n",
    );
    snapshot.write(
        "mod-skip/pom.xml",
        &module_pom(
            "mod-skip",
            "<build><plugins><plugin><groupId>org.apache.maven.plugins</groupId><artifactId>maven-surefire-plugin</artifactId><configuration><skipTests>true</skipTests></configuration></plugin></plugins></build>",
        ),
    );
    snapshot.write(
        "mod-skip/src/main/java/sample/S.java",
        "package sample;\npublic final class S {}\n",
    );
    snapshot.write(
        "mod-skip/src/test/java/sample/STest.java",
        "package sample;\nimport org.junit.jupiter.api.Test;\npublic class STest { @Test void one() {} }\n",
    );
    let skipped = run_for(&request("mod-skip", None, &[]));
    assert_eq!(skipped.status, JavaNativeRunStatus::Failed, "{skipped:?}");
    assert_eq!(skipped.total_tests, None, "{skipped:?}");
    assert!(
        skipped
            .reason
            .clone()
            .expect("reason")
            .contains("never a measured zero"),
        "{skipped:?}"
    );
}

#[test]
fn real_timeout_is_failed_never_zero() {
    let toolchain = verified_toolchain();
    let mut snapshot = build_snapshot("java surefire timeout snapshot");
    snapshot.write(
        "mod-a/src/test/java/sample/AHangTest.java",
        "package sample;\nimport org.junit.jupiter.api.Test;\npublic class AHangTest { @Test void hangs() throws Exception { Thread.sleep(120_000); } }\n",
    );
    let started = std::time::Instant::now();
    let run = run_surefire_collection(
        &toolchain,
        &snapshot.root,
        &request("mod-a", Some("AHangTest"), &[]),
        std::time::Duration::from_secs(10),
    );
    let elapsed = started.elapsed();
    assert_eq!(run.status, JavaNativeRunStatus::Failed, "{run:?}");
    assert_eq!(run.total_tests, None, "{run:?}");
    assert!(
        run.reason.clone().expect("reason").contains("timed out"),
        "{run:?}"
    );
    assert!(
        elapsed < std::time::Duration::from_secs(35),
        "timeout kill took {elapsed:?}"
    );
}

// Real reactor install: a dependent module resolves its sibling
// artifact only after the reactor install puts it in the probed
// local repository.
struct InstalledGuard(PathBuf);

impl Drop for InstalledGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn reactor_install_lets_dependent_module_resolve_sibling() {
    let toolchain = verified_toolchain();
    let installed = toolchain
        .local_repo()
        .join("itinstall")
        .join("core")
        .join("1.0");
    let _guard = InstalledGuard(installed.clone());
    let _ = fs::remove_dir_all(&installed);
    let mut snapshot = TestSnapshot {
        root: unique_temp_dir("java-reactor-install"),
    };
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
    assert!(!installed.join("core-1.0.jar").exists());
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
    assert!(installed.join("core-1.0.jar").exists(), "{install:?}");
    let run = run_surefire_collection(
        &toolchain,
        &snapshot.root,
        &request("app", None, &[]),
        std::time::Duration::from_secs(120),
    );
    assert_eq!(run.status, JavaNativeRunStatus::Completed, "{run:?}");
    assert_eq!(run.total_tests, Some(1), "{run:?}");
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
