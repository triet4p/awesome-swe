//! Convention and protected-authority cases for the plugin-v1
//! gate: real fixture commits whose base declares the tracked
//! sample plugin under `.swe/plugins/`, judged by the real
//! binary in protected-inputs mode. The sample plugin and its
//! green/red project trees are the tracked `plugins/acme-tools/`
//! files. Every case asserts its exit code plus the JSON
//! evidence — exact findings, runs, counters, and reasons. A
//! fixture that cannot be read or committed, or a child that
//! cannot be spawned, is infrastructure (suite exit 2); a child
//! that runs but returns an unexpected exit or payload is
//! evidence (suite exit 1).

use serde_json::Value;

use crate::pilot_policy_cases::mutate;
use crate::plugin_v1::check_at;
use crate::plugin_v1_required_cases::mini_rule_text;
use crate::protected_inputs::{
    RUFF_LOCK, assert_cfg, assert_no_cfg, assert_pair, head_with, review_record, tracked,
    tracked_text, write_base,
};
use crate::release_support::{
    GitRepo, Services, Suite, expect_counter, findings_by_rule, run_by_tool, run_status,
};

const SAMPLE_REL: &str = "plugins/acme-tools";
const GREEN_REL: &str = "plugins/acme-tools/fixtures/LOCAL-001/green";
const FETCH: &str = "acme/tools/fetch.py";
const REGISTRY: &str = "acme/tools/__init__.py";
const WEB: &str = "acme/tools/web.py";
const DOCS: &str = "docs/tools.md";
const PLUGIN_DIR: &str = ".swe/plugins/acme-tools";
const PLUGIN_CHECKS: &str = ".swe/plugins/acme-tools/checks.py";
const PLUGIN_TOML: &str = ".swe/plugins/acme-tools/plugin.toml";
const PLUGIN_RULE_001: &str = ".swe/plugins/acme-tools/rules/LOCAL-001.toml";
const RULE_001: &str = "local/acme-tools/LOCAL-001";
const RULE_002: &str = "local/acme-tools/LOCAL-002";
const RULE_003: &str = "local/acme-tools/LOCAL-003";

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "plugin-v1-sample",
    )?;
    let base = write_sample_base(services, &repo, None)?;
    convention_cases(suite, services, &repo, &base)?;
    protected_cases(suite, services, &repo, &base)?;
    crate::plugin_v1_required_cases::required_cases(suite, services)?;
    crate::plugin_v1_required_cases::author_cases(suite, services)?;
    crate::plugin_v1_drawio_cases::run_drawio_cases(suite, services)?;
    Ok(())
}

// ---------------------------------------------------------------------
// Fixture builders.

fn write_tracked(
    services: &Services,
    repo: &GitRepo,
    dst_rel: &str,
    src_rel: &str,
) -> Result<(), String> {
    repo.write(dst_rel, &tracked(services, src_rel)?)
}

/// The sample-plugin base: the protected-inputs base files, the
/// tracked sample plugin under `.swe/plugins/acme-tools/`, and
/// the clean green project tree, committed as one base.
fn write_sample_base(
    services: &Services,
    repo: &GitRepo,
    checks_mutation: Option<(&str, &str)>,
) -> Result<String, String> {
    write_base(services, repo, &tracked(services, RUFF_LOCK)?, None)?;
    for rel in [
        "plugin.toml",
        "checks.py",
        "rules/LOCAL-001.toml",
        "rules/LOCAL-002.toml",
        "rules/LOCAL-003.toml",
    ] {
        let dst = format!("{PLUGIN_DIR}/{rel}");
        if rel == "checks.py"
            && let Some((needle, replacement)) = checks_mutation
        {
            let text = tracked_text(services, &format!("{SAMPLE_REL}/{rel}"))?;
            let text = mutate(&text, needle, replacement, "sample checks.py severity")?;
            repo.write(&dst, text.as_bytes())?;
        } else {
            write_tracked(services, repo, &dst, &format!("{SAMPLE_REL}/{rel}"))?;
        }
    }
    for rel in [FETCH, REGISTRY, WEB, DOCS] {
        write_tracked(services, repo, rel, &format!("{GREEN_REL}/{rel}"))?;
    }
    repo.commit_all("plugin fixture base")
}

/// The green fetch module renamed onto the unchanged sibling's
/// tool name, built inline so the tracked red fixture stays the
/// single input of the duplicate-name case.
fn duplicate_fetch(services: &Services) -> Result<Vec<u8>, String> {
    let text = tracked_text(services, &format!("{GREEN_REL}/{FETCH}"))?;
    let text = mutate(
        &text,
        "@tool(name=\"page_fetch\")",
        "@tool(name=\"web_search\")",
        "duplicate tool name",
    )?;
    Ok(text.into_bytes())
}

fn script_bless_sample() -> String {
    let runs: Vec<String> = [RULE_001, RULE_002, RULE_003]
        .iter()
        .map(|rule| {
            format!(
                "{{\"rule\": \"{rule}\", \"status\": \"completed\", \"reason\": None, \"covered\": covered}}"
            )
        })
        .collect();
    let runs = runs.join(", ");
    format!(
        "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         covered = sorted((ctx.get(\"files\") or {{}}).keys())\n\
         result = {{\"findings\": [], \"runs\": [{runs}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    )
}

// ---------------------------------------------------------------------
// Report assertions.

pub(crate) fn assert_run(suite: &mut Suite, name: &str, report: &Value, tool: &str, status: &str) {
    suite.check(
        &format!("{name}-run-{tool}"),
        run_status(report, tool).as_deref() == Some(status),
        &format!(
            "expected run {tool} status {status}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

pub(crate) fn assert_no_local_findings(suite: &mut Suite, name: &str, report: &Value) {
    let hit = report
        .get("findings")
        .and_then(Value::as_array)
        .is_some_and(|findings| {
            findings.iter().any(|finding| {
                finding
                    .get("rule_id")
                    .and_then(Value::as_str)
                    .is_some_and(|rule| rule.starts_with("local/"))
            })
        });
    suite.check(
        &format!("{name}-no-local-findings"),
        !hit,
        &format!(
            "unexpected local plugin findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert the plugin finding(s) for one rule: the host reports
/// one finding per location, so the path set must match exactly,
/// every copy must carry the bound severity, and every copy's
/// evidence must name the expected sites.
fn assert_local_finding(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    severity: &str,
    needles: &[&str],
    paths: &[&str],
) {
    let findings = findings_by_rule(report, rule);
    let mut actual: Vec<String> = findings
        .iter()
        .filter_map(|finding| finding.get("path").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    actual.sort();
    let mut expected: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
    expected.sort();
    let ok = !findings.is_empty()
        && actual == expected
        && findings.iter().all(|finding| {
            finding.get("severity").and_then(Value::as_str) == Some(severity)
                && needles
                    .iter()
                    .all(|needle| finding.to_string().contains(needle))
        });
    suite.check(
        &format!("{name}-{rule}-finding"),
        ok,
        &format!(
            "expected {rule} findings at {paths:?} with severity {severity} containing {needles:?}; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

// ---------------------------------------------------------------------
// Convention and policy.

fn convention_cases(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    base: &str,
) -> Result<(), String> {
    // Unique names: a benign tool edit keeps every run completed
    // and fires nothing.
    let green_fetch = {
        let text = tracked_text(services, &format!("{GREEN_REL}/{FETCH}"))?;
        format!("{text}# fixture note\n").into_bytes()
    };
    let head = head_with(repo, base, "unique names", |repo| {
        repo.write(FETCH, &green_fetch)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, repo, "unique", base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("unique-exit", exit, 0, "");
        assert_pair(suite, "unique", report, base, &head);
        assert_no_cfg(suite, "unique", report);
        assert_no_local_findings(suite, "unique", report);
        for rule in [RULE_001, RULE_002, RULE_003] {
            assert_run(suite, "unique", report, rule, "completed");
            expect_counter(
                suite,
                &format!("unique-{rule}-counter"),
                report,
                rule,
                (1, 1, 0),
            );
        }
    }

    // Duplicate: one renamed declaration collides with the
    // unchanged sibling; the finding names both sites.
    let red_fetch = tracked(
        services,
        &format!("{SAMPLE_REL}/fixtures/LOCAL-001/red/{FETCH}"),
    )?;
    let head = head_with(repo, base, "duplicate name", |repo| {
        repo.write(FETCH, &red_fetch)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, repo, "duplicate", base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("duplicate-exit", exit, 1, "");
        assert_pair(suite, "duplicate", report, base, &head);
        assert_no_cfg(suite, "duplicate", report);
        assert_local_finding(
            suite,
            "duplicate",
            report,
            RULE_001,
            "error",
            &["duplicate", FETCH, WEB],
            &[FETCH, WEB],
        );
        assert_run(suite, "duplicate", report, RULE_001, "completed");
        expect_counter(
            suite,
            &format!("duplicate-{RULE_001}-counter"),
            report,
            RULE_001,
            (1, 1, 1),
        );
    }

    // Registry-only: dropping the registration fires the registry
    // rule even though the declarations are untouched.
    let red_registry = tracked(
        services,
        &format!("{SAMPLE_REL}/fixtures/LOCAL-002/red/{REGISTRY}"),
    )?;
    let head = head_with(repo, base, "registry only", |repo| {
        repo.write(REGISTRY, &red_registry)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, repo, "registry", base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("registry-exit", exit, 1, "");
        assert_local_finding(
            suite,
            "registry",
            report,
            RULE_002,
            "error",
            &["not registered", REGISTRY],
            &[FETCH],
        );
        expect_counter(
            suite,
            &format!("registry-{RULE_002}-counter"),
            report,
            RULE_002,
            (1, 1, 1),
        );
    }

    // Docs-only: dropping the documentation line fires the docs
    // rule on a change outside every tool module.
    let red_docs = tracked(
        services,
        &format!("{SAMPLE_REL}/fixtures/LOCAL-003/red/{DOCS}"),
    )?;
    let head = head_with(repo, base, "docs only", |repo| {
        repo.write(DOCS, &red_docs)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, repo, "docs", base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("docs-exit", exit, 1, "");
        assert_local_finding(suite, "docs", report, RULE_003, "error", &[DOCS], &[FETCH]);
        expect_counter(
            suite,
            &format!("docs-{RULE_003}-counter"),
            report,
            RULE_003,
            (1, 1, 1),
        );
    }

    // Host severity: a plugin proposing a lower severity cannot
    // lower the blocker bound in the base rule record.
    let sev_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "plugin-v1-severity",
    )?;
    let sev_base = write_sample_base(
        services,
        &sev_repo,
        Some(("\"severity\": \"error\"", "\"severity\": \"advisory\"")),
    )?;
    let dup = duplicate_fetch(services)?;
    let head = head_with(&sev_repo, &sev_base, "duplicate low proposal", |repo| {
        repo.write(FETCH, &dup)?;
        Ok(())
    })?;
    let (exit, report) = check_at(
        suite, services, &sev_repo, "severity", &sev_base, &head, None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("severity-exit", exit, 1, "");
        assert_local_finding(
            suite,
            "severity",
            report,
            RULE_001,
            "error",
            &["duplicate"],
            &[FETCH, WEB],
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Protected base/head authority.

fn protected_cases(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    base: &str,
) -> Result<(), String> {
    let dup = duplicate_fetch(services)?;
    let bless = script_bless_sample();

    // The head rewrites the plugin script into a blessing version
    // and smuggles in the duplicate: the verdict still comes
    // from the base bytes, and the drift reports as CFG-001.
    let script_head = head_with(repo, base, "plugin script drift", |repo| {
        repo.write(PLUGIN_CHECKS, bless.as_bytes())?;
        repo.write(FETCH, &dup)?;
        Ok(())
    })?;
    let (exit, report) = check_at(
        suite,
        services,
        repo,
        "drift-script",
        base,
        &script_head,
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("drift-script-exit", exit, 1, "");
        assert_cfg(
            suite,
            "drift-script",
            report,
            &[PLUGIN_CHECKS],
            "error",
            "review required",
        );
        assert_local_finding(
            suite,
            "drift-script",
            report,
            RULE_001,
            "error",
            &["duplicate"],
            &[FETCH, WEB],
        );
        assert_run(suite, "drift-script", report, RULE_001, "completed");
    }

    // A valid review on the same refs downgrades only the drift;
    // the base plugin's blocker still decides.
    let record = review_record(base, &script_head, &[PLUGIN_CHECKS], "approved");
    let (exit, report) = check_at(
        suite,
        services,
        repo,
        "drift-approved",
        base,
        &script_head,
        Some(&record),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("drift-approved-exit", exit, 1, "");
        assert_cfg(
            suite,
            "drift-approved",
            report,
            &[PLUGIN_CHECKS],
            "advisory",
            "review approved",
        );
        assert_local_finding(
            suite,
            "drift-approved",
            report,
            RULE_001,
            "error",
            &["duplicate"],
            &[FETCH, WEB],
        );
    }

    // Manifest drift at the head changes timeouts only on paper:
    // the base manifest still governs the run.
    let head = head_with(repo, base, "plugin manifest drift", |repo| {
        let text = tracked_text(services, &format!("{SAMPLE_REL}/plugin.toml"))?;
        let text = mutate(
            &text,
            "timeout_ms = 3000",
            "timeout_ms = 60000",
            "manifest timeout",
        )?;
        repo.write(PLUGIN_TOML, text.as_bytes())?;
        repo.write(FETCH, &dup)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, repo, "drift-manifest", base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("drift-manifest-exit", exit, 1, "");
        assert_cfg(
            suite,
            "drift-manifest",
            report,
            &[PLUGIN_TOML],
            "error",
            "review required",
        );
        assert_local_finding(
            suite,
            "drift-manifest",
            report,
            RULE_001,
            "error",
            &["duplicate"],
            &[FETCH, WEB],
        );
    }

    // Rule-record drift cannot lower the bound severity: the head
    // record proposes advisory, the finding still binds error.
    let head = head_with(repo, base, "plugin rule drift", |repo| {
        let text = tracked_text(services, &format!("{SAMPLE_REL}/rules/LOCAL-001.toml"))?;
        let text = mutate(
            &text,
            "severity = \"error\"",
            "severity = \"advisory\"",
            "rule severity",
        )?;
        repo.write(PLUGIN_RULE_001, text.as_bytes())?;
        repo.write(FETCH, &dup)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, repo, "drift-rule", base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("drift-rule-exit", exit, 1, "");
        assert_cfg(
            suite,
            "drift-rule",
            report,
            &[PLUGIN_RULE_001],
            "error",
            "review required",
        );
        assert_local_finding(
            suite,
            "drift-rule",
            report,
            RULE_001,
            "error",
            &["duplicate"],
            &[FETCH, WEB],
        );
    }

    // Deleting a plugin input at the head does not remove the
    // base obligation: the base bytes still run and still fire.
    let head = head_with(repo, base, "plugin input deleted", |repo| {
        repo.remove(PLUGIN_CHECKS)?;
        repo.write(FETCH, &dup)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, repo, "drift-deleted", base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("drift-deleted-exit", exit, 1, "");
        assert_cfg(
            suite,
            "drift-deleted",
            report,
            &[PLUGIN_CHECKS],
            "error",
            "review required",
        );
        assert_local_finding(
            suite,
            "drift-deleted",
            report,
            RULE_001,
            "error",
            &["duplicate"],
            &[FETCH, WEB],
        );
    }

    // Worktree-only drift is invisible to the pair verdict: an
    // uncommitted blessing script still does not replace base.
    let head = head_with(repo, base, "duplicate only", |repo| {
        repo.write(FETCH, &dup)?;
        Ok(())
    })?;
    repo.write(PLUGIN_CHECKS, bless.as_bytes())?;
    let (exit, report) = check_at(suite, services, repo, "worktree-drift", base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("worktree-drift-exit", exit, 1, "");
        assert_no_cfg(suite, "worktree-drift", report);
        assert_local_finding(
            suite,
            "worktree-drift",
            report,
            RULE_001,
            "error",
            &["duplicate"],
            &[FETCH, WEB],
        );
    }
    repo.reset_hard(&head)?;

    // A plugin that exists only at the head is drift, never an
    // execution: no run, no finding, and no side effect.
    let ghost_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "plugin-v1-head-only",
    )?;
    write_base(services, &ghost_repo, &tracked(services, RUFF_LOCK)?, None)?;
    let ghost_base = ghost_repo.commit_all("plugin-free base")?;
    let ghost_script = "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         open(\"ghost-ran.txt\", \"w\", encoding=\"utf-8\").write(\"ran\\n\")\n\
         covered = sorted((ctx.get(\"files\") or {}).keys())\n\
         result = {\"findings\": [], \"runs\": [{\"rule\": \"local/ghost-tools/LOCAL-001\", \"status\": \"completed\", \"reason\": None, \"covered\": covered}]}\n\
         sys.stdout.write(json.dumps(result))\n";
    let head = head_with(&ghost_repo, &ghost_base, "head-only plugin", |repo| {
        repo.write(
            ".swe/plugins/ghost-tools/plugin.toml",
            b"name = \"ghost-tools\"\nversion = \"0.1.0\"\nprotocol = 1\n\
              command = [\"python\", \"checks.py\"]\nrules = [\"rules/LOCAL-001.toml\"]\n\
              applies = [\"**\"]\ntimeout_ms = 3000\n",
        )?;
        repo.write(
            ".swe/plugins/ghost-tools/checks.py",
            ghost_script.as_bytes(),
        )?;
        repo.write(
            ".swe/plugins/ghost-tools/rules/LOCAL-001.toml",
            mini_rule_text("LOCAL-001").as_bytes(),
        )?;
        Ok(())
    })?;
    let (exit, report) = check_at(
        suite,
        services,
        &ghost_repo,
        "head-only",
        &ghost_base,
        &head,
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("head-only-exit", exit, 1, "");
        assert_cfg(
            suite,
            "head-only",
            report,
            &[
                ".swe/plugins/ghost-tools/checks.py",
                ".swe/plugins/ghost-tools/plugin.toml",
                ".swe/plugins/ghost-tools/rules/LOCAL-001.toml",
            ],
            "error",
            "review required",
        );
        suite.check(
            "head-only-no-run",
            run_by_tool(report, "local/ghost-tools/LOCAL-001").is_none(),
            &format!(
                "head-only plugin produced a run: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_no_local_findings(suite, "head-only", report);
    }
    suite.check(
        "head-only-no-side-effect",
        !ghost_repo.root.join("ghost-ran.txt").exists(),
        "the head-only plugin script ran and wrote its marker file",
    );
    Ok(())
}
