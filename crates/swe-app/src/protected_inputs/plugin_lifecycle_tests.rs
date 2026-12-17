use super::*;
use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use swe_context::scope_diff;
use swe_model::{Report, Run as ModelRun, RunStatus as ModelRunStatus, Verdict};
use swe_registry::{VERIFIER_BUDGET, VERIFIER_PIN, VERIFIER_SCOPE, VERIFIER_SUPPRESSION};

use crate::protected_inputs::plugin_spawn::resolve_bare_interpreter;
use crate::protected_inputs::{ReviewInput, check_protected};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) struct TestRepo {
    pub(super) root: PathBuf,
}

impl TestRepo {
    fn new() -> Self {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-plugin-lifecycle-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create test repo dir");
        let repo = TestRepo { root };
        repo.git(&["init", "-q", "--initial-branch=main", "."]);
        repo.git(&["config", "user.email", "test@example.com"]);
        repo.git(&["config", "user.name", "Test"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    fn git(&self, args: &[&str]) -> Vec<u8> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.root);
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            cmd.env_remove(name);
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
        let output = cmd.args(args).output().expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    pub(super) fn write(&self, relative: &str, content: &str) {
        let dest = self.root.join(relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(dest, content).expect("write test file");
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        String::from_utf8(self.git(&["rev-parse", "HEAD"]))
            .expect("oid utf8")
            .trim()
            .to_string()
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(super) fn plugin_rule_text(id: &str, severity: &str, required: bool) -> String {
    format!(
        "id = \"{id}\"\n\
         version = 1\n\
         kind = \"hard\"\n\
         claim = \"{id} claim\"\n\
         trigger = [\"python\"]\n\
         applies = {{ include = [\"acme/tools/**\"], exclude = [] }}\n\
         verifier = \"plugin\"\n\
         predicate = \"{id} predicate\"\n\
         binding = {{ gate = \"pre-push\", required = {required}, severity = \"{severity}\" }}\n\
         precedence = \"project\"\n\
         verdict = \"code\"\n\
         bypass = []\n\
         fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
         evidence = []\n\
         status = \"active\"\n\
         owner = \"test\"\n"
    )
}

pub(super) struct PluginSpec {
    name: &'static str,
    script: String,
    rule_id: &'static str,
    rule_text: String,
    timeout_ms: u64,
    extra_rules: Vec<(&'static str, String)>,
}

impl PluginSpec {
    pub(super) fn new(
        name: &'static str,
        script: String,
        rule_id: &'static str,
        rule_text: String,
    ) -> Self {
        Self {
            name,
            script,
            rule_id,
            rule_text,
            timeout_ms: 3000,
            extra_rules: Vec::new(),
        }
    }
}

pub(super) fn repo_with(
    specs: &[PluginSpec],
    head_writes: &[(&str, &str)],
) -> (TestRepo, String, String) {
    let repo = TestRepo::new();
    for spec in specs {
        let dir = format!(".swe/plugins/{}", spec.name);
        let mut rules = format!("[\"rules/{}.toml\"", spec.rule_id);
        for (rel, _) in &spec.extra_rules {
            rules.push_str(&format!(", \"{rel}\""));
        }
        rules.push(']');
        repo.write(
            &format!("{dir}/plugin.toml"),
            &format!(
                "name = \"{}\"\n\
                 version = \"0.1.0\"\n\
                 protocol = 1\n\
                 command = [\"python\", \"checks.py\"]\n\
                 rules = {rules}\n\
                 applies = [\"acme/tools/**\"]\n\
                 timeout_ms = {}\n",
                spec.name, spec.timeout_ms
            ),
        );
        repo.write(&format!("{dir}/checks.py"), &spec.script);
        repo.write(
            &format!("{dir}/rules/{}.toml", spec.rule_id),
            &spec.rule_text,
        );
        for (rel, content) in &spec.extra_rules {
            repo.write(&format!("{dir}/{rel}"), content);
        }
    }
    repo.write("acme/tools/a.py", "VALUE = 1\n");
    repo.write("acme/tools/b.py", "VALUE = 2\n");
    repo.write("acme/other/c.py", "VALUE = 3\n");
    let base = repo.commit("base");
    for (path, content) in head_writes {
        repo.write(path, content);
    }
    let head = repo.commit("head");
    (repo, base, head)
}

pub(super) fn lifecycle(repo: &TestRepo, base: &str, head: &str) -> PluginOutcome {
    let diff = scope_diff::collect_trees(&repo.root, base, head).expect("collect diff");
    run_plugins(&repo.root, base, head, &diff)
}

/// A well-formed plugin script: asserts the host offered exactly
/// `expected_files`, then emits one finding (proposing
/// `proposed` severity) on the first offered file plus a sibling
/// location, and a completed run covering the offered files.
fn script_finding(
    namespaced: &str,
    proposed: &str,
    expected_files: &[&str],
    sibling: &str,
) -> String {
    let expected = expected_files
        .iter()
        .map(|path| format!("\"{path}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         files = sorted(ctx[\"files\"].keys())\n\
         assert files == [{expected}], files\n\
         finding = {{\n\
           \"rule\": \"{namespaced}\", \"severity\": \"{proposed}\",\n\
           \"locations\": [\n\
             {{\"role\": \"primary\", \"path\": files[0], \"span\": [1, 1]}},\n\
             {{\"role\": \"sibling\", \"path\": \"{sibling}\", \"span\": [1, 1]}},\n\
           ],\n\
           \"message\": \"duplicate tool name\",\n\
           \"evidence\": {{\"observed\": \"name appears twice\", \"expected\": \"name appears once\"}},\n\
           \"remediation\": {{\"action\": \"rename one\", \"verify\": \"re-run check\"}},\n\
         }}\n\
         result = {{\"findings\": [finding], \"runs\": [{{\"rule\": \"{namespaced}\", \"status\": \"completed\", \"reason\": None, \"covered\": files}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    )
}

pub(super) fn namespaced(name: &str, id: &str) -> String {
    format!("local/{name}/{id}")
}

#[test]
fn good_plugin_finding_carries_host_severity_applies_and_coverage() {
    let id = namespaced("acme-tools", "LOCAL-001");
    let spec = PluginSpec::new(
        "acme-tools",
        script_finding(&id, "advisory", &["acme/tools/a.py"], "acme/tools/b.py"),
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    let (repo, base, head) = repo_with(
        &[spec],
        &[
            ("acme/tools/a.py", "VALUE = 10\n"),
            ("acme/other/c.py", "VALUE = 30\n"),
            // Head rewrites the script to a benign version; the
            // finding must still come from the base bytes.
            (
                ".swe/plugins/acme-tools/checks.py",
                "import json, sys\nsys.stdin.read()\nsys.stdout.write(json.dumps({\"findings\": [], \"runs\": []}))\n",
            ),
        ],
    );
    let outcome = lifecycle(&repo, &base, &head);
    assert!(outcome.reasons.is_empty(), "reasons: {:?}", outcome.reasons);
    assert_eq!(outcome.findings.len(), 2, "one finding per location");
    assert!(
        outcome
            .findings
            .iter()
            .all(|f| f.rule_id == id && f.severity == "error"),
        "host severity overrides the advisory proposal: {:?}",
        outcome.findings
    );
    assert_eq!(outcome.findings[0].path, "acme/tools/a.py");
    assert_eq!(outcome.findings[1].path, "acme/tools/b.py");
    assert!(
        outcome.findings[0].message.contains("name appears twice"),
        "evidence survives into the report message: {}",
        outcome.findings[0].message
    );
    let run = outcome
        .runs
        .iter()
        .find(|run| run.tool == id)
        .expect("plugin run present");
    assert!(run.is_completed() && run.required);
    assert_eq!(
        run.targets,
        ["acme/tools/a.py"],
        "only applies-matched files"
    );
    let counter = outcome
        .counters
        .iter()
        .find(|row| row.rule_id == id)
        .expect("counter row present");
    assert_eq!(
        (counter.applicable, counter.executed, counter.fired),
        (1, 1, 1)
    );
}

#[test]
fn invalid_sibling_turn_is_incomplete_over_blocker_but_keeps_findings() {
    let good_id = namespaced("acme-tools", "LOCAL-001");
    let good = PluginSpec::new(
        "acme-tools",
        script_finding(
            &good_id,
            "advisory",
            &["acme/tools/a.py"],
            "acme/tools/b.py",
        ),
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    let broken = PluginSpec::new(
        "broken-tools",
        "import sys\nsys.stdin.read()\nprint('not json')\n".to_string(),
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    let (repo, base, head) = repo_with(&[good, broken], &[("acme/tools/a.py", "VALUE = 10\n")]);
    let outcome = lifecycle(&repo, &base, &head);
    assert!(
        outcome
            .reasons
            .iter()
            .any(|reason| reason.contains("plugin-output-invalid")),
        "reasons: {:?}",
        outcome.reasons
    );
    let blocker = Finding {
        rule_id: "SUP-001".to_string(),
        severity: "error".to_string(),
        path: "sample.py".to_string(),
        line: 1,
        column: 1,
        message: "blocker".to_string(),
    };
    let completed = ModelRun {
        tool: "ruff".to_string(),
        required: true,
        status: ModelRunStatus::Completed,
        ..ModelRun::default()
    };
    let report = Report::new(
        Some(base.clone()),
        Some(head.clone()),
        vec![blocker],
        vec![completed],
        None,
    );
    assert_eq!(report.verdict(), Verdict::Blocked);
    let merged = report.merge_parts(
        outcome.findings.clone(),
        outcome.runs.clone(),
        &outcome.reasons,
    );
    assert_eq!(
        merged.verdict(),
        Verdict::Incomplete,
        "required incomplete outranks the blocker"
    );
    assert!(
        merged.findings().iter().any(|f| f.rule_id == "SUP-001"),
        "blocker finding kept"
    );
    assert!(
        merged.findings().iter().any(|f| f.rule_id == good_id),
        "valid sibling plugin finding kept: {:?}",
        merged.findings()
    );
}

#[test]
fn timeout_kills_the_plugin_and_is_incomplete() {
    let mut spec = PluginSpec::new(
        "slow-tools",
        "import sys, time\nsys.stdin.read()\ntime.sleep(5)\n".to_string(),
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    spec.timeout_ms = 250;
    let (repo, base, head) = repo_with(&[spec], &[("acme/tools/a.py", "VALUE = 10\n")]);
    let started = Instant::now();
    let outcome = lifecycle(&repo, &base, &head);
    // Generous bound: the discriminating evidence is the
    // plugin-timeout reason below, which only the kill path
    // produces; this only rejects a lifecycle that hung.
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "lifecycle hung past the deadline: {:?}",
        started.elapsed()
    );
    assert!(
        outcome
            .reasons
            .iter()
            .any(|reason| reason.contains("plugin-timeout")),
        "reasons: {:?}",
        outcome.reasons
    );
    let run = outcome
        .runs
        .iter()
        .find(|run| run.tool == namespaced("slow-tools", "LOCAL-001"))
        .expect("failed run synthesized");
    assert!(!run.is_completed() && run.required);
}

#[test]
fn undeclared_rule_finding_is_rejected_declared_one_kept() {
    let id = namespaced("acme-tools", "LOCAL-001");
    let undeclared = namespaced("acme-tools", "LOCAL-999");
    let script = format!(
        "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         files = sorted(ctx[\"files\"].keys())\n\
         bad = {{\"rule\": \"{undeclared}\", \"severity\": \"warning\", \"locations\": [{{\"role\": \"primary\", \"path\": files[0], \"span\": [1, 1]}}], \"message\": \"m\", \"evidence\": {{\"observed\": \"o\", \"expected\": \"e\"}}, \"remediation\": {{\"action\": \"a\", \"verify\": \"v\"}}}}\n\
         good = {{\"rule\": \"{id}\", \"severity\": \"warning\", \"locations\": [{{\"role\": \"primary\", \"path\": files[0], \"span\": [1, 1]}}], \"message\": \"m\", \"evidence\": {{\"observed\": \"o\", \"expected\": \"e\"}}, \"remediation\": {{\"action\": \"a\", \"verify\": \"v\"}}}}\n\
         result = {{\"findings\": [bad, good], \"runs\": [{{\"rule\": \"{id}\", \"status\": \"completed\", \"reason\": None, \"covered\": files}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    );
    let spec = PluginSpec::new(
        "acme-tools",
        script,
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    let (repo, base, head) = repo_with(&[spec], &[("acme/tools/a.py", "VALUE = 10\n")]);
    let outcome = lifecycle(&repo, &base, &head);
    assert!(
        outcome
            .reasons
            .iter()
            .any(|reason| reason.contains("plugin-undeclared-rule")),
        "reasons: {:?}",
        outcome.reasons
    );
    assert!(
        outcome.findings.iter().all(|f| f.rule_id == id),
        "undeclared finding rejected, declared kept: {:?}",
        outcome.findings
    );
    assert_eq!(outcome.findings.len(), 1);
}

#[test]
fn missing_required_run_is_incomplete() {
    let spec = PluginSpec::new(
        "acme-tools",
        "import json, sys\nsys.stdin.read()\nsys.stdout.write(json.dumps({\"findings\": [], \"runs\": []}))\n"
            .to_string(),
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    let (repo, base, head) = repo_with(&[spec], &[("acme/tools/a.py", "VALUE = 10\n")]);
    let outcome = lifecycle(&repo, &base, &head);
    assert!(
        outcome
            .reasons
            .iter()
            .any(|reason| reason.contains("required-run-missing")),
        "reasons: {:?}",
        outcome.reasons
    );
    assert!(outcome.findings.is_empty());
    let run = outcome
        .runs
        .iter()
        .find(|run| run.tool == namespaced("acme-tools", "LOCAL-001"))
        .expect("failed run synthesized");
    assert!(!run.is_completed() && run.required);
}

#[test]
fn completed_run_with_incomplete_coverage_is_rejected() {
    let id = namespaced("acme-tools", "LOCAL-001");
    let script = format!(
        "import json, sys\n\
         json.load(sys.stdin)\n\
         finding = {{\"rule\": \"{id}\", \"severity\": \"error\", \"locations\": [{{\"role\": \"primary\", \"path\": \"acme/tools/a.py\", \"span\": [1, 1]}}], \"message\": \"m\", \"evidence\": {{\"observed\": \"o\", \"expected\": \"e\"}}, \"remediation\": {{\"action\": \"a\", \"verify\": \"v\"}}}}\n\
         result = {{\"findings\": [finding], \"runs\": [{{\"rule\": \"{id}\", \"status\": \"completed\", \"reason\": None, \"covered\": []}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    );
    let spec = PluginSpec::new(
        "acme-tools",
        script,
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    let (repo, base, head) = repo_with(&[spec], &[("acme/tools/a.py", "VALUE = 10\n")]);
    let outcome = lifecycle(&repo, &base, &head);
    assert!(
        outcome
            .reasons
            .iter()
            .any(|reason| reason.contains("plugin-coverage-invalid")),
        "reasons: {:?}",
        outcome.reasons
    );
    assert!(
        outcome.findings.is_empty(),
        "finding without valid coverage discarded: {:?}",
        outcome.findings
    );
}

#[test]
fn skipped_required_run_merges_to_incomplete() {
    let id = namespaced("acme-tools", "LOCAL-001");
    let script = format!(
        "import json, sys\n\
         json.load(sys.stdin)\n\
         result = {{\"findings\": [], \"runs\": [{{\"rule\": \"{id}\", \"status\": \"skipped\", \"reason\": \"not today\", \"covered\": []}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    );
    let spec = PluginSpec::new(
        "acme-tools",
        script,
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    let (repo, base, head) = repo_with(&[spec], &[("acme/tools/a.py", "VALUE = 10\n")]);
    let outcome = lifecycle(&repo, &base, &head);
    let run = outcome
        .runs
        .iter()
        .find(|run| run.tool == id)
        .expect("skipped run recorded");
    assert!(!run.is_completed() && run.required);
    let completed = ModelRun {
        tool: "ruff".to_string(),
        required: true,
        status: ModelRunStatus::Completed,
        ..ModelRun::default()
    };
    let report = Report::new(Some(base), Some(head), Vec::new(), vec![completed], None);
    let merged = report.merge_parts(outcome.findings, outcome.runs, &outcome.reasons);
    assert_eq!(merged.verdict(), Verdict::Incomplete);
}

#[test]
fn duplicate_declared_rule_collides_without_spawning() {
    let id = namespaced("acme-tools", "LOCAL-001");
    let mut spec = PluginSpec::new(
        "acme-tools",
        script_finding(&id, "error", &["acme/tools/a.py"], "acme/tools/b.py"),
        "LOCAL-001",
        plugin_rule_text("LOCAL-001", "error", true),
    );
    spec.extra_rules = vec![(
        "rules/LOCAL-001-copy.toml",
        plugin_rule_text("LOCAL-001", "error", true),
    )];
    let (repo, base, head) = repo_with(&[spec], &[("acme/tools/a.py", "VALUE = 10\n")]);
    let outcome = lifecycle(&repo, &base, &head);
    assert!(
        outcome
            .reasons
            .iter()
            .any(|reason| reason.contains("plugin-id-collision")),
        "reasons: {:?}",
        outcome.reasons
    );
    assert!(
        outcome.runs.is_empty() && outcome.findings.is_empty(),
        "collided rule never spawns or reports: {:?} {:?}",
        outcome.runs,
        outcome.findings
    );
}

#[test]
fn no_trusted_plugins_leaves_the_outcome_unchanged() {
    let (repo, base, head) = repo_with(&[], &[("acme/tools/a.py", "VALUE = 10\n")]);
    let outcome = lifecycle(&repo, &base, &head);
    assert!(outcome.findings.is_empty());
    assert!(outcome.runs.is_empty());
    assert!(outcome.counters.is_empty());
    assert!(outcome.warnings.is_empty());
    assert!(outcome.reasons.is_empty(), "reasons: {:?}", outcome.reasons);
}

#[test]
fn bare_interpreter_resolution_skips_candidate_and_relative_entries() {
    let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    let base_dir = std::env::temp_dir().join(format!(
        "aw-swe-interpreter-test-{}-{counter}-{nanos}",
        std::process::id()
    ));
    let candidate = base_dir.join("candidate");
    let good = base_dir.join("good");
    fs::create_dir_all(&candidate).expect("candidate dir");
    fs::create_dir_all(&good).expect("good dir");
    fs::write(candidate.join("python"), "fake").expect("plant candidate python");
    fs::write(good.join("python"), "real").expect("plant good python");

    let both = std::env::join_paths([candidate.clone(), good.clone()]).expect("join paths");
    assert_eq!(
        resolve_bare_interpreter("python", &candidate, Some(&both)),
        Some(good.join("python")),
        "candidate PATH entry skipped even when listed first"
    );
    let only_candidate = std::env::join_paths([candidate.clone()]).expect("join paths");
    assert_eq!(
        resolve_bare_interpreter("python", &candidate, Some(&only_candidate)),
        None
    );
    assert_eq!(
        resolve_bare_interpreter("python", &candidate, Some(OsStr::new("."))),
        None,
        "relative entries never resolve against the candidate cwd"
    );
    let _ = fs::remove_dir_all(&base_dir);
}

fn catalog_rule_text(id: &str, verifier: &str, severity: &str) -> String {
    let (kind, required, precedence) = if id == "DEP-004" {
        ("advisory", false, "default")
    } else {
        ("hard", true, "floor")
    };
    format!(
        "id = \"{id}\"\n\
         version = 1\n\
         kind = \"{kind}\"\n\
         claim = \"{id} claim\"\n\
         trigger = [\"git\"]\n\
         applies = {{ include = [\"**\"], exclude = [] }}\n\
         verifier = \"{verifier}\"\n\
         predicate = \"{id} predicate\"\n\
         binding = {{ gate = \"gate\", required = {required}, severity = \"{severity}\" }}\n\
         precedence = \"{precedence}\"\n\
         verdict = \"code\"\n\
         bypass = []\n\
         fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
         evidence = []\n\
         status = \"active\"\n\
         owner = \"aw-swe\"\n"
    )
}

#[test]
fn protected_check_reports_base_plugin_and_ignores_head_only_plugin() {
    let repo = TestRepo::new();
    repo.write("sample.py", "VALUE = 1\n");
    for (path, id, verifier, severity) in [
        (
            "rules/SUP-001.toml",
            "SUP-001",
            VERIFIER_SUPPRESSION,
            "error",
        ),
        ("rules/CFG-002.toml", "CFG-002", VERIFIER_PIN, "error"),
        ("rules/DEP-004.toml", "DEP-004", VERIFIER_BUDGET, "advisory"),
        ("rules/SCP-001.toml", "SCP-001", VERIFIER_SCOPE, "error"),
    ] {
        repo.write(path, &catalog_rule_text(id, verifier, severity));
    }
    repo.write("tools/ruff.lock", "ruff = \"9.9.9\"\n");
    let id = namespaced("acme-tools", "LOCAL-001");
    repo.write(
        ".swe/plugins/acme-tools/plugin.toml",
        "name = \"acme-tools\"\n\
         version = \"0.1.0\"\n\
         protocol = 1\n\
         command = [\"python\", \"checks.py\"]\n\
         rules = [\"rules/LOCAL-001.toml\"]\n\
         applies = [\"acme/tools/**\"]\n\
         timeout_ms = 3000\n",
    );
    repo.write(
        ".swe/plugins/acme-tools/checks.py",
        &script_finding(&id, "advisory", &["acme/tools/a.txt"], "acme/tools/b.txt"),
    );
    repo.write(
        ".swe/plugins/acme-tools/rules/LOCAL-001.toml",
        &plugin_rule_text("LOCAL-001", "error", true),
    );
    repo.write("acme/tools/a.txt", "one\n");
    repo.write("acme/tools/b.txt", "two\n");
    let base = repo.commit("base");
    repo.write("acme/tools/a.txt", "one changed\n");
    // A plugin present only at head is never trusted or spawned.
    repo.write(
        ".swe/plugins/head-only/plugin.toml",
        "name = \"head-only\"\nversion = \"0.1.0\"\nprotocol = 1\ncommand = [\"python\", \"checks.py\"]\nrules = [\"rules/LOCAL-001.toml\"]\napplies = [\"acme/tools/**\"]\ntimeout_ms = 3000\n",
    );
    repo.write(
        ".swe/plugins/head-only/rules/LOCAL-001.toml",
        &plugin_rule_text("LOCAL-001", "error", true),
    );
    let head = repo.commit("head");

    let outcome = check_protected(&repo.root, &base, &head, None, ReviewInput::Absent);
    assert_eq!(
        outcome.report.verdict(),
        Verdict::Blocked,
        "reason={:?} runs={:?} findings={:?} warnings={:?}",
        outcome.report.reason(),
        outcome
            .report
            .runs()
            .iter()
            .map(|run| (run.tool.clone(), run.status, run.reason.clone()))
            .collect::<Vec<_>>(),
        outcome
            .report
            .findings()
            .iter()
            .map(|finding| finding.rule_id.clone())
            .collect::<Vec<_>>(),
        outcome.warnings
    );
    let finding = outcome
        .report
        .findings()
        .iter()
        .find(|finding| finding.rule_id == id)
        .expect("base plugin finding reported through check");
    assert_eq!(
        finding.severity, "error",
        "host binding severity, not the proposal"
    );
    assert_eq!(finding.path, "acme/tools/a.txt");
    let run = outcome
        .report
        .runs()
        .iter()
        .find(|run| run.tool == id)
        .expect("plugin run reported through check");
    assert!(run.is_completed() && run.required);
    assert_eq!(run.targets, ["acme/tools/a.txt"]);
    assert!(
        outcome
            .report
            .runs()
            .iter()
            .all(|run| !run.tool.contains("head-only")),
        "head-only plugin never ran"
    );
}
/// Judges offered bytes under context `repo` (fires on `BAD`).
fn script_reads_offered_bytes(namespaced_id: &str) -> String {
    r#"import json, sys, pathlib
ctx = json.load(sys.stdin)
files = sorted(ctx["files"])
findings = []
if files and "BAD" in pathlib.Path(ctx["repo"], files[0]).read_text():
    findings.append({"rule": "NS", "severity": "error", "locations": [{"role": "primary", "path": files[0], "span": [1, 1]}], "message": "bad bytes", "evidence": {"observed": "BAD", "expected": "no BAD"}, "remediation": {"action": "remove BAD", "verify": "re-run check"}})
result = {"findings": findings, "runs": [{"rule": "NS", "status": "completed", "reason": None, "covered": files}]}
sys.stdout.write(json.dumps(result))
"#
    .replace("NS", namespaced_id)
}

#[test]
fn offered_content_comes_from_head_not_worktree() {
    let id = namespaced("acme-tools", "LOCAL-001");
    // (head bytes, uncommitted worktree bytes, expected findings):
    // a worktree equal to head and a tampered worktree must give
    // the same verdict, dictated by the head bytes alone.
    for (head_bytes, worktree_bytes, expected) in [
        ("BAD = 1\n", "VALUE = 1\n", 1),
        ("VALUE = 9\n", "BAD = 1\n", 0),
    ] {
        let spec = PluginSpec::new(
            "acme-tools",
            script_reads_offered_bytes(&id),
            "LOCAL-001",
            plugin_rule_text("LOCAL-001", "error", true),
        );
        let (repo, base, head) = repo_with(&[spec], &[("acme/tools/a.py", head_bytes)]);
        for tamper in [false, true] {
            if tamper {
                repo.write("acme/tools/a.py", worktree_bytes);
            }
            let outcome = lifecycle(&repo, &base, &head);
            assert!(
                outcome.findings.len() == expected
                    && outcome.reasons.is_empty()
                    && outcome
                        .runs
                        .iter()
                        .all(|run| run.status == ModelRunStatus::Completed),
                "head={head_bytes:?} tamper={tamper}: findings={} reasons={:?}",
                outcome.findings.len(),
                outcome.reasons
            );
        }
    }
}
