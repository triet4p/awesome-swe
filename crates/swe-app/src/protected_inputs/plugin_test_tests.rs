use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestPlugin {
    root: PathBuf,
    dir: PathBuf,
}

impl TestPlugin {
    fn new(name: &str) -> Self {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-plugin-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        let dir = root.join(name);
        fs::create_dir_all(&dir).expect("create plugin dir");
        TestPlugin { root, dir }
    }

    fn write(&self, relative: &str, content: &str) {
        let dest = self.dir.join(relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(dest, content).expect("write test file");
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.dir.join(relative)).expect("read test file")
    }

    fn exists(&self, relative: &str) -> bool {
        self.dir.join(relative).exists()
    }

    fn run(&self) -> PluginTestOutcome {
        run_plugin_test(&self.dir)
    }
}

impl Drop for TestPlugin {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn rule_text(id: &str) -> String {
    rule_text_inner(id, true)
}

fn rule_text_no_fixtures(id: &str) -> String {
    rule_text_inner(id, false)
}

fn rule_text_inner(id: &str, with_fixtures: bool) -> String {
    let fixtures = if with_fixtures {
        format!("{{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}")
    } else {
        "{}".to_string()
    };
    format!(
        "id = \"{id}\"\n\
         version = 1\n\
         kind = \"hard\"\n\
         claim = \"{id} claim\"\n\
         trigger = [\"python\"]\n\
         applies = {{ include = [\"src/**\"], exclude = [] }}\n\
         verifier = \"plugin\"\n\
         predicate = \"{id} predicate\"\n\
         binding = {{ gate = \"pre-push\", required = true, severity = \"error\" }}\n\
         precedence = \"project\"\n\
         verdict = \"code\"\n\
         bypass = []\n\
         fixtures = {fixtures}\n\
         evidence = []\n\
         status = \"active\"\n\
         owner = \"test\"\n"
    )
}

fn write_plugin(
    plugin: &TestPlugin,
    name: &str,
    script: &str,
    timeout_ms: u64,
    rule_files: &[(&str, &str)],
) {
    let rules = rule_files
        .iter()
        .map(|(rel, _)| format!("\"{rel}\""))
        .collect::<Vec<_>>()
        .join(", ");
    plugin.write(
        "plugin.toml",
        &format!(
            "name = \"{name}\"\n\
             version = \"0.1.0\"\n\
             protocol = 1\n\
             command = [\"python\", \"checks.py\"]\n\
             rules = [{rules}]\n\
             applies = [\"src/**\"]\n\
             timeout_ms = {timeout_ms}\n"
        ),
    );
    plugin.write("checks.py", script);
    for (rel, text) in rule_files {
        plugin.write(rel, text);
    }
}

fn namespaced(name: &str, id: &str) -> String {
    format!("local/{name}/{id}")
}

/// A well-formed script: completed run covering the offered
/// files, no findings.
fn script_covering(namespaced: &str) -> String {
    r#"import json, sys
ctx = json.load(sys.stdin)
covered = sorted((ctx.get("files") or {}).keys())
result = {"findings": [], "runs": [{"rule": "__NS__", "status": "completed", "reason": None, "covered": covered}]}
sys.stdout.write(json.dumps(result))
"#
    .replace("__NS__", namespaced)
}

/// A script that fires its rule when any offered file under the
/// scenario repo contains the BAD marker.
fn script_bad_marker(namespaced: &str) -> String {
    r#"import json, sys
from pathlib import Path
ctx = json.load(sys.stdin)
root = Path(ctx["repo"])
offered = sorted((ctx.get("files") or {}).keys())
bad = [path.relative_to(root).as_posix() for path in sorted(root.glob("src/**/*.py")) if "BAD" in path.read_text(errors="replace")]
findings = []
if bad:
    findings.append({
        "rule": "__NS__",
        "severity": "advisory",
        "locations": [{"role": "primary", "path": bad[0], "span": [1, 1]}],
        "message": "bad marker",
        "evidence": {"observed": "BAD present", "expected": "no BAD"},
        "remediation": {"action": "remove BAD", "verify": "re-run plugin test"},
    })
result = {"findings": findings, "runs": [{"rule": "__NS__", "status": "completed", "reason": None, "covered": offered}]}
sys.stdout.write(json.dumps(result))
"#
    .replace("__NS__", namespaced)
}

fn single_rule_plugin(name: &str, script: String, timeout_ms: u64) -> TestPlugin {
    single_rule_plugin_fixtures(name, script, timeout_ms, false)
}

fn single_rule_plugin_fixtures(
    name: &str,
    script: String,
    timeout_ms: u64,
    with_fixtures: bool,
) -> TestPlugin {
    let plugin = TestPlugin::new(name);
    let text = if with_fixtures {
        rule_text("CHK-001")
    } else {
        rule_text_no_fixtures("CHK-001")
    };
    write_plugin(
        &plugin,
        name,
        &script,
        timeout_ms,
        &[("rules/CHK-001.toml", &text)],
    );
    plugin
}

#[test]
fn valid_plugin_without_fixtures_passes() {
    let plugin = single_rule_plugin(
        "author-tools",
        script_covering(&namespaced("author-tools", "CHK-001")),
        3000,
    );
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 0,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .notes
            .iter()
            .any(|note| note.contains("ok: scenario empty")),
        "notes: {:?}",
        outcome.notes
    );
}

#[test]
fn valid_fixtures_pass_and_source_tree_is_unchanged() {
    let plugin = single_rule_plugin_fixtures(
        "author-tools",
        script_bad_marker(&namespaced("author-tools", "CHK-001")),
        3000,
        true,
    );
    plugin.write("fixtures/CHK-001/green/src/a.py", "VALUE = 1\n");
    plugin.write("fixtures/CHK-001/red/src/a.py", "BAD = 1\n");
    let before = plugin.read("fixtures/CHK-001/red/src/a.py");
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 0,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .notes
            .iter()
            .any(|note| note.contains("ok: scenario CHK-001/red")),
        "notes: {:?}",
        outcome.notes
    );
    assert_eq!(plugin.read("fixtures/CHK-001/red/src/a.py"), before);
    assert_eq!(
        plugin.read("fixtures/CHK-001/green/src/a.py"),
        "VALUE = 1\n"
    );
}

#[test]
fn green_fixture_firing_fails() {
    let plugin = single_rule_plugin_fixtures(
        "author-tools",
        script_bad_marker(&namespaced("author-tools", "CHK-001")),
        3000,
        true,
    );
    plugin.write("fixtures/CHK-001/green/src/a.py", "BAD = 1\n");
    plugin.write("fixtures/CHK-001/red/src/a.py", "BAD = 2\n");
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 1,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("plugin-fixture-green-finding")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn nondeterministic_plugin_fails() {
    let namespaced = namespaced("author-tools", "CHK-001");
    let script = r#"import json, os, sys
ctx = json.load(sys.stdin)
token = os.urandom(4).hex()
finding = {"rule": "__NS__", "severity": "advisory", "locations": [{"role": "primary", "path": "src/a.py", "span": [1, 1]}], "message": token, "evidence": {"observed": token, "expected": "stable"}, "remediation": {"action": "be stable", "verify": "re-run"}}
result = {"findings": [finding], "runs": [{"rule": "__NS__", "status": "completed", "reason": None, "covered": []}]}
sys.stdout.write(json.dumps(result))
"#
    .replace("__NS__", &namespaced);
    let plugin = single_rule_plugin("author-tools", script, 3000);
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 1,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("plugin-nondeterministic")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn malformed_output_fails() {
    let plugin = single_rule_plugin("author-tools", "print('not json')\n".to_string(), 3000);
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 1,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("plugin-output-invalid")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn missing_run_fails() {
    let plugin = single_rule_plugin(
        "author-tools",
        "import json, sys\nsys.stdin.read()\nsys.stdout.write(json.dumps({'findings': [], 'runs': []}))\n".to_string(),
        3000,
    );
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 1,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("required-run-missing")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn timeout_fails_without_hanging() {
    let plugin = single_rule_plugin(
        "author-tools",
        "import sys, time\nsys.stdin.read()\ntime.sleep(5)\n".to_string(),
        250,
    );
    let started = Instant::now();
    let outcome = plugin.run();
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "timeout must kill the child, took {:?}",
        started.elapsed()
    );
    assert_eq!(
        outcome.exit_code, 1,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("plugin-timeout")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn undeclared_rule_fails() {
    let declared_id = namespaced("author-tools", "CHK-001");
    let unknown = namespaced("author-tools", "CHK-999");
    let script = r#"import json, sys
ctx = json.load(sys.stdin)
covered = sorted((ctx.get("files") or {}).keys())
finding = {"rule": "__UNKNOWN__", "severity": "advisory", "locations": [{"role": "primary", "path": "src/a.py", "span": [1, 1]}], "message": "surprise", "evidence": {"observed": "x", "expected": "y"}, "remediation": {"action": "stop", "verify": "re-run"}}
result = {"findings": [finding], "runs": [{"rule": "__NS__", "status": "completed", "reason": None, "covered": covered}, {"rule": "__UNKNOWN__", "status": "completed", "reason": None, "covered": []}]}
sys.stdout.write(json.dumps(result))
"#
    .replace("__NS__", &declared_id)
    .replace("__UNKNOWN__", &unknown);
    let plugin = single_rule_plugin("author-tools", script, 3000);
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 1,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("plugin-undeclared-rule")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn writes_file_fails_and_source_tree_is_unchanged() {
    let namespaced = namespaced("author-tools", "CHK-001");
    let script = format!(
        "import json, sys\n\
         from pathlib import Path\n\
         ctx = json.load(sys.stdin)\n\
         Path(\"pwned.txt\").write_text(\"x\")\n\
         covered = sorted((ctx.get(\"files\") or {{}}).keys())\n\
         result = {{\"findings\": [], \"runs\": [{{\"rule\": \"{namespaced}\", \"status\": \"completed\", \"reason\": None, \"covered\": covered}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    );
    let plugin = single_rule_plugin("author-tools", script, 3000);
    let script_before = plugin.read("checks.py");
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 1,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.starts_with("writes-file") && diag.contains("pwned.txt")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(!plugin.exists("pwned.txt"), "source dir must stay clean");
    assert_eq!(plugin.read("checks.py"), script_before);
}

#[test]
fn duplicate_rule_declaration_collides() {
    let plugin = TestPlugin::new("author-tools");
    let text = rule_text("CHK-001");
    write_plugin(
        &plugin,
        "author-tools",
        &script_covering(&namespaced("author-tools", "CHK-001")),
        3000,
        &[("rules/CHK-001.toml", &text), ("rules/extra.toml", &text)],
    );
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 1,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("plugin-id-collision")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn invalid_rule_record_is_setup_failure_exit_2() {
    let plugin = single_rule_plugin(
        "author-tools",
        script_covering(&namespaced("author-tools", "CHK-001")),
        3000,
    );
    let broken = plugin
        .read("rules/CHK-001.toml")
        .lines()
        .filter(|line| !line.starts_with("id ="))
        .collect::<Vec<_>>()
        .join("\n");
    plugin.write("rules/CHK-001.toml", &format!("{broken}\n"));
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 2,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("plugin-rule-invalid")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}

#[test]
fn missing_dir_and_bad_protocol_are_setup_failures() {
    let missing = std::env::temp_dir().join(format!(
        "aw-swe-plugin-test-missing-{}-{}",
        std::process::id(),
        TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let outcome = run_plugin_test(&missing);
    assert_eq!(
        outcome.exit_code, 2,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome.diagnostics[0].contains("plugin-test-dir-invalid"),
        "diagnostics: {:?}",
        outcome.diagnostics
    );

    let plugin = TestPlugin::new("author-tools");
    let text = rule_text("CHK-001");
    write_plugin(
        &plugin,
        "author-tools",
        &script_covering(&namespaced("author-tools", "CHK-001")),
        3000,
        &[("rules/CHK-001.toml", &text)],
    );
    let manifest = plugin
        .read("plugin.toml")
        .replace("protocol = 1", "protocol = 2");
    plugin.write("plugin.toml", &manifest);
    let outcome = plugin.run();
    assert_eq!(
        outcome.exit_code, 2,
        "diagnostics: {:?}",
        outcome.diagnostics
    );
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|diag| diag.contains("plugin-protocol-unsupported")),
        "diagnostics: {:?}",
        outcome.diagnostics
    );
}
