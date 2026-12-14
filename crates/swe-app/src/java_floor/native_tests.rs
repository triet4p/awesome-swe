use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::protected_inputs::{ReviewInput, check_protected};
use swe_adapter::java_native::{
    JavaCompileMode, JavaCompileRun, JavaDiagnostic, JavaFormatRun, JavaNativeRunStatus,
};
use swe_model::Verdict;

fn diagnostic(code: Option<&str>, severity: &str, line: u32) -> JavaDiagnostic {
    JavaDiagnostic {
        code: code.map(str::to_string),
        severity: severity.to_string(),
        path: "native/src/com/example/probe/Probe.java".to_string(),
        line,
        column: 5,
        message: format!("diagnostic at line {line}"),
    }
}

fn format_run(status: JavaNativeRunStatus, exit: i32, reformatted: &[&str]) -> JavaFormatRun {
    JavaFormatRun {
        status,
        version: Some("1.28.0".to_string()),
        native_exit: Some(exit),
        targets: vec!["native/src/com/example/probe/Probe.java".to_string()],
        reformatted: reformatted.iter().map(|path| path.to_string()).collect(),
        reason: (status != JavaNativeRunStatus::Completed).then(|| "spawn failed".to_string()),
    }
}

fn compile_run(
    mode: JavaCompileMode,
    status: JavaNativeRunStatus,
    exit: i32,
    diagnostics: Vec<JavaDiagnostic>,
) -> JavaCompileRun {
    JavaCompileRun {
        status,
        mode,
        version: Some("25.0.5.1".to_string()),
        error_prone_version: Some("2.48.0".to_string()),
        native_exit: Some(exit),
        targets: vec!["native/src/com/example/probe/Probe.java".to_string()],
        diagnostics,
        reason: (status != JavaNativeRunStatus::Completed).then(|| "spawn failed".to_string()),
    }
}

#[test]
fn format_drift_is_a_native_finding_with_completed_exit_one() {
    let (found, run, why) = format_parts(&format_run(
        JavaNativeRunStatus::Completed,
        1,
        &["native/src/com/example/probe/Probe.java"],
    ));
    assert!(why.is_none());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule_id, "google-java-format");
    assert_eq!(found[0].severity, "error");
    assert_eq!(found[0].path, "native/src/com/example/probe/Probe.java");
    assert_eq!((found[0].line, found[0].column), (1, 1));
    assert_eq!(run.tool, "java-format");
    assert!(run.required && run.is_completed());
    assert_eq!(run.native_exit, Some(1));
    assert_eq!(run.version.as_deref(), Some("1.28.0"));
    assert_eq!(run.targets, run.requested);
}

#[test]
fn format_failure_claims_no_clean_result_and_no_finding() {
    let (found, run, why) = format_parts(&format_run(JavaNativeRunStatus::Failed, 1, &[]));
    assert!(found.is_empty());
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.native_exit, None);
    assert!(run.targets.is_empty());
    assert_eq!(run.requested.len(), 1);
    assert!(why.unwrap().contains("java format incomplete (failed)"));
}

#[test]
fn compile_diagnostics_keep_native_code_location_and_message() {
    let (found, run, why) = compile_parts(&compile_run(
        JavaCompileMode::ErrorProne,
        JavaNativeRunStatus::Completed,
        1,
        vec![diagnostic(Some("DeadException"), "error", 7)],
    ));
    assert!(why.is_none());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule_id, "DeadException");
    assert_eq!(found[0].severity, "error");
    assert_eq!(found[0].path, "native/src/com/example/probe/Probe.java");
    assert_eq!((found[0].line, found[0].column), (7, 5));
    assert_eq!(found[0].message, "diagnostic at line 7");
    assert_eq!(run.tool, "error_prone");
    assert_eq!(run.version.as_deref(), Some("2.48.0"));
    assert_eq!(run.rules, ["DeadException"]);
    assert_eq!(run.native_exit, Some(1));
}

#[test]
fn plain_error_uses_the_mode_as_rule_and_warnings_stay_advisory() {
    let (found, _, _) = compile_parts(&compile_run(
        JavaCompileMode::CompileOnly,
        JavaNativeRunStatus::Completed,
        1,
        vec![
            diagnostic(None, "error", 4),
            diagnostic(Some("deprecation"), "warning", 9),
        ],
    ));
    assert_eq!(found[0].rule_id, "javac");
    assert_eq!(found[0].severity, "error");
    assert_eq!(found[1].rule_id, "deprecation");
    assert_eq!(found[1].severity, "advisory");
}

#[test]
fn both_compilers_reporting_one_plain_error_keep_one_finding_and_two_runs() {
    let plain = diagnostic(None, "error", 4);
    let mut parts = FloorParts::default();
    for mode in [JavaCompileMode::CompileOnly, JavaCompileMode::ErrorProne] {
        let (found, run, why) = compile_parts(&compile_run(
            mode,
            JavaNativeRunStatus::Completed,
            1,
            vec![plain.clone()],
        ));
        push(&mut parts, found, run, why);
    }
    assert_eq!(parts.findings.len(), 1);
    assert_eq!(parts.runs.len(), 2);
    assert!(parts.reason.is_none());
}

#[test]
fn declared_source_roots_are_directory_prefixes() {
    let roots = vec!["src/main/java".to_string(), "native/src".to_string()];
    assert!(under_roots(
        "src/main/java/com/example/api/Api.java",
        &roots
    ));
    assert!(under_roots(
        "native/src/com/example/probe/Probe.java",
        &roots
    ));
    assert!(!under_roots("src/main/java2/Api.java", &roots));
    assert!(!under_roots(
        "src/test/java/com/example/api/ApiTest.java",
        &roots
    ));
    assert!(under_roots("any/Where.java", &[String::new()]));
    assert!(!under_roots("/absolute/Where.java", &[String::new()]));
}

// The protected host cases below use one Git B/H fixture per
// case with the checkout's pinned lock, catalog records, a
// Maven recipe whose compile roots exclude the native probe
// source, and a workflow matched as data. Heads change a clean
// main source (so the stage still measures its test) plus one
// probe source carrying the single diagnostic under proof.

const PROBE_PATH: &str = "native/src/com/example/probe/Probe.java";

const NATIVE_POLICY: &str = "\
[java_floor]
project = \"\"
profiles = [\"integration\"]
pin_lock = \"tools/java-floor.lock\"
workflow = \".github/workflows/fixture-java-stage.yml\"
job = \"test\"
step = \"surefire\"

[java_floor.graph]
source_roots = [\"src/main/java\", \"native/src\"]

[[java_floor.graph.slice]]
name = \"api\"
packages = [\"com.example.api\"]

[[java_floor.graph.slice]]
name = \"core\"
packages = [\"com.example.core\"]

[[java_floor.graph.slice]]
name = \"util\"
packages = [\"com.example.util\"]

[[java_floor.graph.slice]]
name = \"probe\"
packages = [\"com.example.probe\"]

[java_floor.stage]
id = \"unit\"
";

// Declared sources include ordinary method invocations: the pinned
// Error Prone launcher exports the `jdk.compiler/model` package
// its `ASTHelpersSuggestions` matcher needs when scanning calls.
const BASE_API: &str = "\
package com.example.api;

public final class Api {
  public static int value() {
    return 1;
  }
}
";

const HEAD_API: &str = "\
package com.example.api;

public final class Api {
  public static int value() {
    return 1;
  }

  public static int extra() {
    return 2;
  }
}
";

const BROKEN_API_HEAD: &str = "\
package com.example.api;

public final class Api {
  public static int value() {
    String bad = 42;
    return 1;
  }
}
";

const BASE_CORE: &str = "\
package com.example.core;

public final class Core {
  public static int value() {
    return 2;
  }
}
";

const BASE_UTIL: &str = "\
package com.example.util;

public final class Util {
  public static int value() {
    return 3;
  }
}
";

const BASE_TEST: &str = "\
package com.example.api;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

public class ApiTest {
  @Test
  void apiValue() {
    assertEquals(1, Api.value());
  }
}
";

const CLEAN_PROBE: &str = "\
package com.example.probe;

public final class Probe {
  public static int value() {
    return 1;
  }
}
";

const CLEAN_PROBE_HEAD: &str = "\
package com.example.probe;

public final class Probe {
  public static int value() {
    return 1;
  }

  public static int extra() {
    return 2;
  }
}
";

const DRIFT_PROBE: &str = "package com.example.probe; public final class Probe { public static int value() { return  1; } }\n";

const JAVAC_ERROR_PROBE: &str = "\
package com.example.probe;

public final class Probe {
  public static int value() {
    String bad = 42;
    return 1;
  }
}
";

const ERROR_PRONE_PROBE: &str = "\
package com.example.probe;

public final class Probe {
  public static void run() {
    new IllegalStateException(label());
  }

  private static String label() {
    return \"boom\";
  }
}
";

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The head-tree scratch name is process-scoped; serialized
/// checks keep one test process from removing another's tree.
static HOST_LOCK: Mutex<()> = Mutex::new(());

struct FixtureRepo {
    root: PathBuf,
}

impl FixtureRepo {
    fn new() -> Self {
        let counter = FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|when| when.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-java-native-{}-{counter}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create fixture repo");
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("run git");
            assert!(status.success(), "git {args:?} failed");
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "commit.gpgsign", "false"]);
        Self { root }
    }

    fn commit(&self, files: &[(&str, &str)]) -> String {
        for (path, content) in files {
            let dest = self.root.join(path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&dest, content).expect("write fixture file");
        }
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&self.root)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("run git");
            assert!(status.success(), "git {args:?} failed");
        };
        git(&["add", "-A"]);
        git(&["commit", "-q", "--allow-empty", "-m", "fixture"]);
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("rev-parse");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
}

impl Drop for FixtureRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn base_files(pin: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        (".swe/policy.toml", NATIVE_POLICY),
        ("tools/java-floor.lock", pin),
        (
            ".github/workflows/fixture-java-stage.yml",
            include_str!(
                "../../../../fixtures/java-floor/base/.github/workflows/fixture-java-stage.yml"
            ),
        ),
        (
            "pom.xml",
            include_str!("../../../../fixtures/java-floor/base/pom.xml"),
        ),
        (
            "rules/DEP-001.toml",
            include_str!("../../../../rules/DEP-001.toml"),
        ),
        (
            "rules/TST-006.toml",
            include_str!("../../../../rules/TST-006.toml"),
        ),
        (
            "rules/SUP-001.toml",
            include_str!("../../../../rules/SUP-001.toml"),
        ),
        (
            "rules/CFG-002.toml",
            include_str!("../../../../rules/CFG-002.toml"),
        ),
        (
            "rules/DEP-004.toml",
            include_str!("../../../../rules/DEP-004.toml"),
        ),
        (
            "rules/SCP-001.toml",
            include_str!("../../../../rules/SCP-001.toml"),
        ),
        ("src/main/java/com/example/api/Api.java", BASE_API),
        ("src/main/java/com/example/core/Core.java", BASE_CORE),
        ("src/main/java/com/example/util/Util.java", BASE_UTIL),
        ("src/test/java/com/example/api/ApiTest.java", BASE_TEST),
        (PROBE_PATH, CLEAN_PROBE),
    ]
}

fn check_case(
    probe: &str,
    pin: &'static str,
) -> (Verdict, Vec<swe_model::Finding>, Vec<swe_model::Run>) {
    check_case_head(probe, pin, HEAD_API)
}

fn check_case_head(
    probe: &str,
    pin: &'static str,
    api_head: &'static str,
) -> (Verdict, Vec<swe_model::Finding>, Vec<swe_model::Run>) {
    let _guard = HOST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let repo = FixtureRepo::new();
    let base = repo.commit(&base_files(pin));
    let head = repo.commit(&[
        ("src/main/java/com/example/api/Api.java", api_head),
        (PROBE_PATH, probe),
    ]);
    let before = fs::read(repo.root.join(PROBE_PATH)).expect("probe before check");
    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    assert_eq!(
        before,
        fs::read(repo.root.join(PROBE_PATH)).expect("probe after check"),
        "a protected check must not modify the measured source"
    );
    (
        outcome.report.verdict(),
        outcome.report.findings().to_vec(),
        outcome.report.runs().to_vec(),
    )
}

fn native_findings(findings: &[swe_model::Finding]) -> Vec<&swe_model::Finding> {
    findings
        .iter()
        .filter(|finding| {
            matches!(
                finding.rule_id.as_str(),
                "google-java-format" | "javac" | "error_prone" | "DeadException"
            )
        })
        .collect()
}

#[test]
fn protected_host_clean_control_runs_all_native_legs_without_changes() {
    let (verdict, findings, runs) = check_case(
        CLEAN_PROBE_HEAD,
        include_str!("../../../../tools/java-floor.lock"),
    );
    assert_eq!(verdict, Verdict::Pass, "{findings:?} {runs:?}");
    assert!(native_findings(&findings).is_empty(), "{findings:?}");
    for tool in ["java-format", "javac", "error_prone"] {
        let run = runs
            .iter()
            .find(|run| run.tool == tool)
            .unwrap_or_else(|| panic!("no {tool} run: {runs:?}"));
        assert!(run.is_completed(), "{run:?}");
        assert_eq!(run.native_exit, Some(0), "{run:?}");
    }
    let format = runs.iter().find(|run| run.tool == "java-format").unwrap();
    assert_eq!(format.targets.len(), 2, "{format:?}");
    for tool in ["javac", "error_prone"] {
        let run = runs.iter().find(|run| run.tool == tool).unwrap();
        assert_eq!(run.targets.len(), 4, "{run:?}");
    }
    assert!(
        runs.iter()
            .any(|run| run.tool == "maven-surefire" && run.is_completed())
    );
}

#[test]
fn protected_host_format_drift_blocks_only_on_the_native_format_finding() {
    let (verdict, findings, runs) = check_case(
        DRIFT_PROBE,
        include_str!("../../../../tools/java-floor.lock"),
    );
    assert_eq!(verdict, Verdict::Blocked, "{findings:?} {runs:?}");
    let native = native_findings(&findings);
    assert_eq!(native.len(), 1, "{findings:?}");
    assert_eq!(native[0].rule_id, "google-java-format");
    assert_eq!(native[0].path, PROBE_PATH);
    let format = runs.iter().find(|run| run.tool == "java-format").unwrap();
    assert!(
        format.is_completed() && format.native_exit == Some(1),
        "{format:?}"
    );
    for tool in ["javac", "error_prone"] {
        let run = runs.iter().find(|run| run.tool == tool).unwrap();
        assert!(run.is_completed() && run.native_exit == Some(0), "{run:?}");
    }
}

#[test]
fn protected_host_plain_javac_error_blocks_with_its_diagnostic() {
    let (verdict, findings, runs) = check_case(
        JAVAC_ERROR_PROBE,
        include_str!("../../../../tools/java-floor.lock"),
    );
    assert_eq!(verdict, Verdict::Blocked, "{findings:?} {runs:?}");
    let native = native_findings(&findings);
    assert_eq!(native.len(), 1, "{findings:?}");
    assert_eq!(native[0].rule_id, "javac");
    assert_eq!(native[0].path, PROBE_PATH);
    assert!(native[0].line > 0 && !native[0].message.is_empty());
    let javac = runs.iter().find(|run| run.tool == "javac").unwrap();
    assert!(
        javac.is_completed() && javac.native_exit == Some(1),
        "{javac:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|finding| finding.rule_id == "google-java-format")
    );
}

#[test]
fn protected_host_error_prone_rejects_source_javac_accepts() {
    let (verdict, findings, runs) = check_case(
        ERROR_PRONE_PROBE,
        include_str!("../../../../tools/java-floor.lock"),
    );
    assert_eq!(verdict, Verdict::Blocked, "{findings:?} {runs:?}");
    let native = native_findings(&findings);
    assert_eq!(native.len(), 1, "{findings:?}");
    assert_eq!(native[0].rule_id, "DeadException");
    assert_eq!(native[0].path, PROBE_PATH);
    assert!(native[0].line > 0 && !native[0].message.is_empty());
    let javac = runs.iter().find(|run| run.tool == "javac").unwrap();
    let error_prone = runs.iter().find(|run| run.tool == "error_prone").unwrap();
    assert!(
        javac.is_completed() && javac.native_exit == Some(0),
        "{javac:?}"
    );
    assert!(
        error_prone.is_completed() && error_prone.native_exit == Some(1),
        "{error_prone:?}"
    );
}

#[test]
fn protected_host_wrong_formatter_pin_is_cfg002_and_incomplete() {
    let wrong = "\
jdk = \"25.0.5.1\"
maven = \"3.9.9\"
formatter = \"0.0.0\"
error_prone = \"2.48.0\"
surefire = \"3.5.6\"
";
    let (verdict, findings, _) = check_case(CLEAN_PROBE, wrong);
    assert_eq!(verdict, Verdict::Incomplete, "{findings:?}");
    let pin = findings
        .iter()
        .find(|finding| finding.rule_id == "CFG-002")
        .unwrap();
    assert_eq!(pin.path, "tools/java-floor.lock");
    assert!(native_findings(&findings).is_empty(), "{findings:?}");
}

#[test]
fn protected_host_compile_error_blocks_required_stage_with_incomplete_precedence() {
    let (verdict, findings, runs) = check_case_head(
        CLEAN_PROBE_HEAD,
        include_str!("../../../../tools/java-floor.lock"),
        BROKEN_API_HEAD,
    );
    assert_eq!(verdict, Verdict::Incomplete, "{findings:?} {runs:?}");
    let javac = findings
        .iter()
        .find(|item| item.rule_id == "javac")
        .unwrap_or_else(|| panic!("javac diagnostic missing: {findings:?}"));
    assert_eq!(javac.path, "src/main/java/com/example/api/Api.java");
    assert!(javac.line > 0 && !javac.message.is_empty());
    let collection = runs
        .iter()
        .find(|run| run.tool == "maven-surefire")
        .expect("required stage run");
    assert!(!collection.is_completed(), "{collection:?}");
    assert!(
        collection
            .reason
            .as_deref()
            .is_some_and(|why| why.contains("incomplete")),
        "{collection:?}"
    );
}
