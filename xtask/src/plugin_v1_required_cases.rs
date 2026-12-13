//! Required-failure and author cases for the plugin-v1 gate:
//! minimal harness plugins whose base bytes fail one host rule
//! each (invalid output, timeout, undeclared rule, missing runs,
//! wrong protocol, invalid coverage, colliding declarations),
//! judged beside a measured blocker and a valid sibling; then
//! `aw-swe plugin test` over the tracked sample, the frozen
//! template replayed under the protected host, and scratch
//! author plugins that must be rejected for nondeterminism and
//! fixture writes. Every case asserts its exit code plus the
//! JSON or diagnostic evidence. A fixture that cannot be built
//! or run at all is infrastructure (suite exit 2); a child that
//! runs but mismatches is evidence (suite exit 1).

use std::fs;
use std::path::PathBuf;

use serde_json::Value;

use crate::plugin_v1::{check_at, run_plugin_test};
use crate::plugin_v1_cases::{assert_no_local_findings, assert_run};
use crate::protected_inputs::{RUFF_LOCK, head_with, tracked, write_base};
use crate::python_floor::assert_reason_contains;
use crate::release_support::{GitRepo, Services, Suite, findings_by_rule};

const SAMPLE_REL: &str = "plugins/acme-tools";
const MINI_RULE: &str = "local/fail-tools/LOCAL-001";

pub(crate) fn mini_rule_text(id: &str) -> String {
    format!(
        "id = \"{id}\"\n\
         version = 1\n\
         kind = \"hard\"\n\
         claim = \"{id} claim\"\n\
         trigger = [\"python\"]\n\
         applies = {{ include = [\"acme/tools/**\"], exclude = [] }}\n\
         verifier = \"plugin\"\n\
         predicate = \"{id} predicate\"\n\
         binding = {{ gate = \"pre-push\", required = true, severity = \"error\" }}\n\
         precedence = \"project\"\n\
         verdict = \"code\"\n\
         bypass = []\n\
         fixtures = {{}}\n\
         evidence = []\n\
         status = \"active\"\n\
         owner = \"test\"\n"
    )
}

struct MiniPlugin {
    name: &'static str,
    script: String,
    rule_id: &'static str,
    timeout_ms: u64,
    protocol: u64,
    colliding_rule: bool,
}

impl MiniPlugin {
    fn new(name: &'static str, script: String) -> Self {
        Self {
            name,
            script,
            rule_id: "LOCAL-001",
            timeout_ms: 3000,
            protocol: 1,
            colliding_rule: false,
        }
    }
}

/// A base carrying the protected files plus one or more minimal
/// harness plugins over a one-file project tree.
fn write_mini_base(
    services: &Services,
    repo_name: &str,
    minis: &[MiniPlugin],
) -> Result<(GitRepo, String), String> {
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, repo_name)?;
    write_base(services, &repo, &tracked(services, RUFF_LOCK)?, None)?;
    for mini in minis {
        let dir = format!(".swe/plugins/{}", mini.name);
        let rule_rel = format!("rules/{}.toml", mini.rule_id);
        let rules = if mini.colliding_rule {
            format!("[\"{rule_rel}\", \"rules/LOCAL-001-copy.toml\"]")
        } else {
            format!("[\"{rule_rel}\"]")
        };
        repo.write(
            &format!("{dir}/plugin.toml"),
            format!(
                "name = \"{}\"\n\
                 version = \"0.1.0\"\n\
                 protocol = {}\n\
                 command = [\"python\", \"checks.py\"]\n\
                 rules = {rules}\n\
                 applies = [\"acme/tools/**\"]\n\
                 timeout_ms = {}\n",
                mini.name, mini.protocol, mini.timeout_ms
            )
            .as_bytes(),
        )?;
        repo.write(&format!("{dir}/checks.py"), mini.script.as_bytes())?;
        repo.write(
            &format!("{dir}/{rule_rel}"),
            mini_rule_text(mini.rule_id).as_bytes(),
        )?;
        if mini.colliding_rule {
            // A second record file declaring the same rule id:
            // the namespaced declaration collides at the base.
            repo.write(
                &format!("{dir}/rules/LOCAL-001-copy.toml"),
                mini_rule_text(mini.rule_id).as_bytes(),
            )?;
        }
    }
    repo.write("acme/tools/a.py", b"VALUE = 1\n")?;
    let base = repo.commit_all("mini plugin base")?;
    Ok((repo, base))
}

fn script_no_findings(ns: &str) -> String {
    format!(
        "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         covered = sorted((ctx.get(\"files\") or {{}}).keys())\n\
         result = {{\"findings\": [], \"runs\": [{{\"rule\": \"{ns}\", \"status\": \"completed\", \"reason\": None, \"covered\": covered}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    )
}

fn script_with_finding(ns: &str, rule: &str, proposed: &str, message: &str) -> String {
    format!(
        "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         covered = sorted((ctx.get(\"files\") or {{}}).keys())\n\
         first = covered[0] if covered else \"acme/tools/a.py\"\n\
         finding = {{\n\
           \"rule\": \"{rule}\", \"severity\": \"{proposed}\",\n\
           \"locations\": [{{\"role\": \"primary\", \"path\": first, \"span\": [1, 1]}}],\n\
           \"message\": \"{message}\",\n\
           \"evidence\": {{\"observed\": \"yes\", \"expected\": \"no\"}},\n\
           \"remediation\": {{\"action\": \"fix it\", \"verify\": \"re-run\"}},\n\
         }}\n\
         result = {{\"findings\": [finding], \"runs\": [{{\"rule\": \"{ns}\", \"status\": \"completed\", \"reason\": None, \"covered\": covered}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    )
}

fn mini_case(
    suite: &mut Suite,
    services: &Services,
    name: &str,
    minis: &[MiniPlugin],
    mutate_head: &dyn Fn(&GitRepo) -> Result<(), String>,
) -> Result<(i32, Option<Value>), String> {
    let (repo, base) = write_mini_base(services, &format!("plugin-v1-{name}"), minis)?;
    let head = head_with(&repo, &base, "candidate", |repo| {
        repo.write("acme/tools/a.py", b"VALUE = 2\n")?;
        mutate_head(repo)?;
        Ok(())
    })?;
    check_at(suite, services, &repo, name, &base, &head, None)
}

fn assert_required_failure(suite: &mut Suite, name: &str, exit: i32, report: &Value, needle: &str) {
    suite.expect_exit(&format!("{name}-exit"), exit, 2, "");
    assert_reason_contains(suite, name, report, needle);
}

// ---------------------------------------------------------------------
// Required protocol failures.

pub(crate) fn required_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let no_head = |_repo: &GitRepo| Ok(());
    let invalid = || "import sys\nsys.stdout.write('not json')\n".to_string();

    let mini = MiniPlugin::new("fail-tools", invalid());
    let (exit, report) = mini_case(suite, services, "invalid-schema", &[mini], &no_head)?;
    if let Some(report) = &report {
        assert_required_failure(
            suite,
            "invalid-schema",
            exit,
            report,
            "plugin-output-invalid",
        );
        assert_run(suite, "invalid-schema", report, MINI_RULE, "failed");
    }

    let mut mini = MiniPlugin::new(
        "fail-tools",
        "import sys, time\nsys.stdin.read()\ntime.sleep(5)\n".to_string(),
    );
    mini.timeout_ms = 250;
    let (exit, report) = mini_case(suite, services, "timeout", &[mini], &no_head)?;
    if let Some(report) = &report {
        assert_required_failure(suite, "timeout", exit, report, "plugin-timeout");
        assert_run(suite, "timeout", report, MINI_RULE, "failed");
    }

    let script = script_with_finding(MINI_RULE, "local/fail-tools/LOCAL-999", "error", "surprise");
    let mini = MiniPlugin::new("fail-tools", script);
    let (exit, report) = mini_case(suite, services, "undeclared-rule", &[mini], &no_head)?;
    if let Some(report) = &report {
        assert_required_failure(
            suite,
            "undeclared-rule",
            exit,
            report,
            "plugin-undeclared-rule",
        );
    }

    let script = "import json, sys\nsys.stdin.read()\nsys.stdout.write(json.dumps({\"findings\": [], \"runs\": []}))\n".to_string();
    let mini = MiniPlugin::new("fail-tools", script);
    let (exit, report) = mini_case(suite, services, "missing-runs", &[mini], &no_head)?;
    if let Some(report) = &report {
        assert_required_failure(suite, "missing-runs", exit, report, "required-run-missing");
        assert_run(suite, "missing-runs", report, MINI_RULE, "failed");
    }

    let mut mini = MiniPlugin::new("fail-tools", script_no_findings(MINI_RULE));
    mini.protocol = 2;
    let (exit, report) = mini_case(suite, services, "wrong-protocol", &[mini], &no_head)?;
    if let Some(report) = &report {
        assert_required_failure(
            suite,
            "wrong-protocol",
            exit,
            report,
            "plugin-protocol-unsupported",
        );
    }

    let bad_coverage = format!(
        "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         result = {{\"findings\": [], \"runs\": [{{\"rule\": \"{MINI_RULE}\", \"status\": \"completed\", \"reason\": None, \"covered\": []}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    );
    let mini = MiniPlugin::new("fail-tools", bad_coverage);
    let (exit, report) = mini_case(suite, services, "coverage-invalid", &[mini], &no_head)?;
    if let Some(report) = &report {
        assert_required_failure(
            suite,
            "coverage-invalid",
            exit,
            report,
            "plugin-coverage-invalid",
        );
        assert_run(suite, "coverage-invalid", report, MINI_RULE, "failed");
    }

    let mut mini = MiniPlugin::new("fail-tools", script_no_findings(MINI_RULE));
    mini.colliding_rule = true;
    let (exit, report) = mini_case(suite, services, "id-collision", &[mini], &no_head)?;
    if let Some(report) = &report {
        assert_required_failure(suite, "id-collision", exit, report, "plugin-id-collision");
    }

    // Required failure outranks a measured blocker without
    // hiding it: the suppression finding stays in the report.
    let red_sample = tracked(services, "fixtures/CFG-001/red/sample.py")?;
    let mini = MiniPlugin::new("fail-tools", invalid());
    let (exit, report) = mini_case(
        suite,
        services,
        "invalid-blocker",
        &[mini],
        &|repo: &GitRepo| {
            repo.write("sample.py", &red_sample)?;
            Ok(())
        },
    )?;
    if let Some(report) = &report {
        assert_required_failure(
            suite,
            "invalid-blocker",
            exit,
            report,
            "plugin-output-invalid",
        );
        suite.check(
            "invalid-blocker-keeps-sup",
            !findings_by_rule(report, "SUP-001").is_empty(),
            &format!(
                "expected the SUP-001 blocker to survive; findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // A valid sibling still completes its own run beside the
    // broken plugin's failure.
    let good = MiniPlugin::new(
        "good-tools",
        script_no_findings("local/good-tools/LOCAL-001"),
    );
    let bad = MiniPlugin::new("fail-tools", invalid());
    let (exit, report) = mini_case(suite, services, "valid-sibling", &[good, bad], &no_head)?;
    if let Some(report) = &report {
        assert_required_failure(
            suite,
            "valid-sibling",
            exit,
            report,
            "plugin-output-invalid",
        );
        assert_run(
            suite,
            "valid-sibling",
            report,
            "local/good-tools/LOCAL-001",
            "completed",
        );
        assert_run(suite, "valid-sibling", report, MINI_RULE, "failed");
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Author test and frozen template replay.

fn write_author_plugin(
    services: &Services,
    parent: &str,
    name: &str,
    script: &str,
) -> Result<PathBuf, String> {
    let dir = services.scratch_root.join(parent).join(name);
    let write = |rel: &str, bytes: &[u8]| -> Result<(), String> {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
        }
        fs::write(&path, bytes).map_err(|err| format!("could not write {}: {err}", path.display()))
    };
    write(
        "plugin.toml",
        format!(
            "name = \"{name}\"\n\
             version = \"0.1.0\"\n\
             protocol = 1\n\
             command = [\"python\", \"checks.py\"]\n\
             rules = [\"rules/LOCAL-001.toml\"]\n\
             applies = [\"src/**\"]\n\
             timeout_ms = 3000\n"
        )
        .as_bytes(),
    )?;
    write("checks.py", script.as_bytes())?;
    let rule = mini_rule_text("LOCAL-001").replace("acme/tools/**", "src/**");
    write("rules/LOCAL-001.toml", rule.as_bytes())?;
    Ok(dir)
}

fn author_plugin_case(
    suite: &mut Suite,
    services: &Services,
    name: &str,
    dir: &std::path::Path,
    expected_exit: i32,
    needle: Option<&str>,
) -> Result<(), String> {
    let cwd = services.scratch_root.join(format!("author-{name}"));
    fs::create_dir_all(&cwd).map_err(|err| format!("could not create {}: {err}", cwd.display()))?;
    let out = run_plugin_test(services, &cwd, dir)?;
    suite.expect_exit(
        &format!("{name}-exit"),
        out.exit,
        expected_exit,
        &out.combined(),
    );
    if let Some(needle) = needle {
        suite.check(
            &format!("{name}-diagnostic"),
            out.stderr.contains(needle),
            &format!(
                "expected stderr containing {needle:?}; stdout: {} stderr: {}",
                out.stdout, out.stderr
            ),
        );
    }
    Ok(())
}

pub(crate) fn author_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    // The tracked sample passes its author test untouched.
    let sample_dir = services.root.join(SAMPLE_REL);
    let checks_before = fs::read(sample_dir.join("checks.py"))
        .map_err(|err| format!("could not read sample checks.py: {err}"))?;
    author_plugin_case(suite, services, "test-sample", &sample_dir, 0, None)?;
    let checks_after = fs::read(sample_dir.join("checks.py"))
        .map_err(|err| format!("could not re-read sample checks.py: {err}"))?;
    suite.check(
        "test-sample-source-unchanged",
        checks_before == checks_after,
        "the author test modified the sample plugin directory",
    );

    // The frozen template passes its own author test.
    let template_dir = sample_dir.join("template-v1");
    author_plugin_case(suite, services, "test-template", &template_dir, 0, None)?;

    // The frozen template also replays under the protected host:
    // checked-in bytes in a base tree, judged by the current host.
    let repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "plugin-v1-template",
    )?;
    write_base(services, &repo, &tracked(services, RUFF_LOCK)?, None)?;
    for rel in ["plugin.toml", "checks.py", "rules/TEMPLATE-001.toml"] {
        let bytes = tracked(services, &format!("{SAMPLE_REL}/template-v1/{rel}"))?;
        repo.write(&format!(".swe/plugins/template-v1/{rel}"), &bytes)?;
    }
    let base = repo.commit_all("template plugin base")?;
    let head = head_with(&repo, &base, "template input", |repo| {
        repo.write("input.txt", b"fixture input\n")?;
        Ok(())
    })?;
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "template-replay",
        &base,
        &head,
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("template-replay-exit", exit, 0, "");
        assert_run(
            suite,
            "template-replay",
            report,
            "local/template-v1/TEMPLATE-001",
            "completed",
        );
        assert_no_local_findings(suite, "template-replay", report);
    }

    // Nondeterminism across the two identical runs is rejected.
    let nondet_script = "import json, os, sys\n\
         ctx = json.load(sys.stdin)\n\
         token = os.urandom(4).hex()\n\
         finding = {\"rule\": \"local/nondet-tools/LOCAL-001\", \"severity\": \"advisory\", \"locations\": [{\"role\": \"primary\", \"path\": \"src/a.py\", \"span\": [1, 1]}], \"message\": token, \"evidence\": {\"observed\": token, \"expected\": \"stable\"}, \"remediation\": {\"action\": \"be stable\", \"verify\": \"re-run\"}}\n\
         result = {\"findings\": [finding], \"runs\": [{\"rule\": \"local/nondet-tools/LOCAL-001\", \"status\": \"completed\", \"reason\": None, \"covered\": []}]}\n\
         sys.stdout.write(json.dumps(result))\n";
    let nondet_dir = write_author_plugin(services, "author-nondet", "nondet-tools", nondet_script)?;
    author_plugin_case(
        suite,
        services,
        "test-nondeterministic",
        &nondet_dir,
        1,
        Some("plugin-nondeterministic"),
    )?;

    // A fixture write is rejected, and the plugin source tree
    // the author pointed at stays byte-identical.
    let writer_script = "import json, sys\n\
         from pathlib import Path\n\
         ctx = json.load(sys.stdin)\n\
         Path(\"written.txt\").write_text(\"x\\n\")\n\
         covered = sorted((ctx.get(\"files\") or {}).keys())\n\
         result = {\"findings\": [], \"runs\": [{\"rule\": \"local/writer-tools/LOCAL-001\", \"status\": \"completed\", \"reason\": None, \"covered\": covered}]}\n\
         sys.stdout.write(json.dumps(result))\n";
    let writer_dir = write_author_plugin(services, "author-writer", "writer-tools", writer_script)?;
    let script_before = fs::read(writer_dir.join("checks.py"))
        .map_err(|err| format!("could not read writer checks.py: {err}"))?;
    author_plugin_case(
        suite,
        services,
        "test-writes-file",
        &writer_dir,
        1,
        Some("writes-file"),
    )?;
    let script_after = fs::read(writer_dir.join("checks.py"))
        .map_err(|err| format!("could not re-read writer checks.py: {err}"))?;
    suite.check(
        "test-writes-file-source-unchanged",
        script_before == script_after && !writer_dir.join("written.txt").exists(),
        "the author test modified the plugin directory it was pointed at",
    );
    Ok(())
}
