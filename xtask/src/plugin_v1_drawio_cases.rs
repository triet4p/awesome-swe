//! Draw.io plugin cases for the plugin-v1 gate: the tracked
//! `plugins/coding-agent-stacks/drawio/` pack judged by the real
//! binary in protected-inputs mode over real fixture commits.
//! The base declares the plugin under `.swe/plugins/drawio/`;
//! heads change one diagram file at a time — cross-page id
//! repeats (green), a same-page repeat (blocker), unparseable
//! XML and compressed source (incomplete), a head that rewrites
//! the checker while smuggling a duplicate (base bytes still
//! judge, drift reports as CFG-001), and a plugin that exists
//! only at the head (never spawned; only its protected-drift
//! disposition is asserted, which proves non-execution, not the
//! predicate). The tracked pack also runs through the author
//! test. Every case asserts its exit code plus JSON evidence.

use std::fs;

use serde_json::Value;

use crate::plugin_v1::{check_at, run_plugin_test};
use crate::plugin_v1_cases::{assert_no_local_findings, assert_run};
use crate::protected_inputs::{
    RUFF_LOCK, assert_cfg, assert_no_cfg, head_with, tracked, write_base,
};
use crate::release_support::{GitRepo, Services, Suite, findings_by_rule, run_by_tool};

const PLUGIN_REL: &str = "plugins/coding-agent-stacks/drawio";
const DRAWIO_RULE: &str = "local/drawio/DRAWIO-001";
const DIAGRAM: &str = "docs/architecture.drawio";
const PLUGIN_CHECKS: &str = ".swe/plugins/drawio/checks.py";
const PLUGIN_TOML: &str = ".swe/plugins/drawio/plugin.toml";
const PLUGIN_RULE: &str = ".swe/plugins/drawio/rules/DRAWIO-001.toml";

const BASE_DRAWIO: &str = "<mxfile host=\"app.diagrams.net\" compressed=\"false\" version=\"24.0.0\">\n\
  <diagram id=\"page-system\" name=\"system\">\n\
    <mxGraphModel dx=\"0\" dy=\"0\" grid=\"1\" page=\"1\" pageScale=\"1\" pageWidth=\"850\" pageHeight=\"1100\">\n\
      <root>\n\
        <mxCell id=\"0\"/>\n\
        <mxCell id=\"1\" parent=\"0\"/>\n\
        <mxCell id=\"api\" value=\"API\" vertex=\"1\" parent=\"1\"/>\n\
        <mxCell id=\"db\" value=\"Database\" vertex=\"1\" parent=\"1\"/>\n\
      </root>\n\
    </mxGraphModel>\n\
  </diagram>\n\
</mxfile>\n";

const BROKEN_DRAWIO: &str = "<mxfile compressed=\"false\"><diagram name=\"system\">\
<mxGraphModel><root><mxCell id=\"api\"></mxGraphModel></diagram></mxfile>\n";

const COMPRESSED_DRAWIO: &str = "<mxfile compressed=\"true\"><diagram name=\"system\">\
<mxGraphModel><root><mxCell id=\"api\"/></root></mxGraphModel></diagram></mxfile>\n";

fn bless_script() -> String {
    format!(
        "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         covered = sorted((ctx.get(\"files\") or {{}}).keys())\n\
         result = {{\"findings\": [], \"runs\": [{{\"rule\": \"{DRAWIO_RULE}\", \"status\": \"completed\", \"reason\": None, \"covered\": covered}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    )
}

fn ghost_script() -> String {
    format!(
        "import json, sys\n\
         ctx = json.load(sys.stdin)\n\
         open(\"ghost-ran.txt\", \"w\", encoding=\"utf-8\").write(\"ran\\n\")\n\
         covered = sorted((ctx.get(\"files\") or {{}}).keys())\n\
         result = {{\"findings\": [], \"runs\": [{{\"rule\": \"{DRAWIO_RULE}\", \"status\": \"completed\", \"reason\": None, \"covered\": covered}}]}}\n\
         sys.stdout.write(json.dumps(result))\n"
    )
}

/// Copy the tracked drawio pack into a fixture base tree.
fn write_drawio_plugin(services: &Services, repo: &GitRepo) -> Result<(), String> {
    for rel in ["plugin.toml", "checks.py", "rules/DRAWIO-001.toml"] {
        let bytes = tracked(services, &format!("{PLUGIN_REL}/{rel}"))?;
        repo.write(&format!(".swe/plugins/drawio/{rel}"), &bytes)?;
    }
    Ok(())
}

fn assert_drawio_finding(suite: &mut Suite, name: &str, report: &Value) {
    let findings = findings_by_rule(report, DRAWIO_RULE);
    let ok = !findings.is_empty()
        && findings.iter().all(|finding| {
            finding.get("path").and_then(Value::as_str) == Some(DIAGRAM)
                && finding.get("severity").and_then(Value::as_str) == Some("error")
                && finding
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| {
                        message.contains("duplicate cell id 'api'")
                            && message.contains("page 'system'")
                            && message.contains(DIAGRAM)
                    })
        });
    suite.check(
        &format!("{name}-finding"),
        ok,
        &format!(
            "expected {DRAWIO_RULE} findings at {DIAGRAM} naming page 'system' and cell 'api'; got {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

fn assert_incomplete_run(suite: &mut Suite, name: &str, report: &Value, needle: &str) {
    let run = run_by_tool(report, DRAWIO_RULE);
    let status = run
        .and_then(|run| run.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("<missing>");
    let rendered = run.map(Value::to_string).unwrap_or_default();
    suite.check(
        &format!("{name}-run-incomplete"),
        status != "completed" && rendered.contains(needle),
        &format!(
            "expected a non-completed {DRAWIO_RULE} run carrying {needle:?}; got status {status} run {rendered}"
        ),
    );
    suite.check(
        &format!("{name}-no-finding"),
        findings_by_rule(report, DRAWIO_RULE).is_empty(),
        &format!(
            "incomplete input produced {DRAWIO_RULE} findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

pub(crate) fn run_drawio_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    // The tracked pack passes its own author test untouched.
    let pack_dir = services.root.join(PLUGIN_REL);
    let cwd = services.scratch_root.join("author-drawio");
    fs::create_dir_all(&cwd).map_err(|err| format!("could not create {}: {err}", cwd.display()))?;
    let out = run_plugin_test(services, &cwd, &pack_dir)?;
    suite.expect_exit("drawio-author-exit", out.exit, 0, &out.combined());

    let green = tracked(
        services,
        &format!("{PLUGIN_REL}/fixtures/DRAWIO-001/green/docs/architecture.drawio"),
    )?;
    let red = tracked(
        services,
        &format!("{PLUGIN_REL}/fixtures/DRAWIO-001/red/docs/architecture.drawio"),
    )?;

    let repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "plugin-v1-drawio",
    )?;
    write_base(services, &repo, &tracked(services, RUFF_LOCK)?, None)?;
    write_drawio_plugin(services, &repo)?;
    repo.write(DIAGRAM, BASE_DRAWIO.as_bytes())?;
    let base = repo.commit_all("drawio plugin base")?;

    // Green requires a changed diagram: the head diagram repeats
    // cell id `api` across two pages, which is allowed.
    let head = head_with(&repo, &base, "cross-page repeats", |repo| {
        repo.write(DIAGRAM, &green)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, &repo, "drawio-green", &base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("drawio-green-exit", exit, 0, "");
        assert_run(suite, "drawio-green", report, DRAWIO_RULE, "completed");
        assert_no_local_findings(suite, "drawio-green", report);
        assert_no_cfg(suite, "drawio-green", report);
    }

    // The same id twice within the system page blocks, with a
    // completed run behind the finding.
    let head = head_with(&repo, &base, "same-page duplicate", |repo| {
        repo.write(DIAGRAM, &red)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, &repo, "drawio-red", &base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("drawio-red-exit", exit, 1, "");
        assert_run(suite, "drawio-red", report, DRAWIO_RULE, "completed");
        assert_drawio_finding(suite, "drawio-red", report);
        assert_no_cfg(suite, "drawio-red", report);
    }

    // Unparseable XML in required scope is incomplete (exit 2),
    // never a clean pass and never a fabricated finding.
    let head = head_with(&repo, &base, "broken diagram", |repo| {
        repo.write(DIAGRAM, BROKEN_DRAWIO.as_bytes())?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, &repo, "drawio-broken", &base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("drawio-broken-exit", exit, 2, "");
        assert_incomplete_run(suite, "drawio-broken", report, "XML does not parse");
    }

    // Compressed source is outside the editable format the
    // predicate judges: incomplete, not clean.
    let head = head_with(&repo, &base, "compressed diagram", |repo| {
        repo.write(DIAGRAM, COMPRESSED_DRAWIO.as_bytes())?;
        Ok(())
    })?;
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "drawio-compressed",
        &base,
        &head,
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("drawio-compressed-exit", exit, 2, "");
        assert_incomplete_run(suite, "drawio-compressed", report, "compressed");
    }

    // Tamper: the head rewrites the checker into a blessing
    // version and smuggles a same-page duplicate. The verdict
    // still comes from the base bytes (B), never the head code
    // (H), and the drift reports as CFG-001.
    let head = head_with(&repo, &base, "checker drift", |repo| {
        repo.write(PLUGIN_CHECKS, bless_script().as_bytes())?;
        repo.write(DIAGRAM, &red)?;
        Ok(())
    })?;
    let (exit, report) = check_at(suite, services, &repo, "drawio-tamper", &base, &head, None)?;
    if let Some(report) = &report {
        suite.expect_exit("drawio-tamper-exit", exit, 1, "");
        assert_run(suite, "drawio-tamper", report, DRAWIO_RULE, "completed");
        assert_drawio_finding(suite, "drawio-tamper", report);
        assert_cfg(
            suite,
            "drawio-tamper",
            report,
            &[PLUGIN_CHECKS],
            "error",
            "review required",
        );
    }

    // Head-only: a plugin present only at the head is never
    // spawned. This case asserts only the protected-drift
    // disposition (CFG-001, no run, no marker side effect); it
    // does not prove the predicate either way, and the absence
    // of a run is not a pass.
    let ghost_repo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "plugin-v1-drawio-head-only",
    )?;
    write_base(services, &ghost_repo, &tracked(services, RUFF_LOCK)?, None)?;
    ghost_repo.write(DIAGRAM, BASE_DRAWIO.as_bytes())?;
    let ghost_base = ghost_repo.commit_all("drawio-free base")?;
    let head = head_with(
        &ghost_repo,
        &ghost_base,
        "head-only drawio plugin",
        |repo| {
            repo.write(
                PLUGIN_TOML,
                tracked(services, &format!("{PLUGIN_REL}/plugin.toml"))?.as_slice(),
            )?;
            repo.write(PLUGIN_CHECKS, ghost_script().as_bytes())?;
            repo.write(
                PLUGIN_RULE,
                tracked(services, &format!("{PLUGIN_REL}/rules/DRAWIO-001.toml"))?.as_slice(),
            )?;
            repo.write(DIAGRAM, &red)?;
            Ok(())
        },
    )?;
    let (exit, report) = check_at(
        suite,
        services,
        &ghost_repo,
        "drawio-head-only",
        &ghost_base,
        &head,
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("drawio-head-only-exit", exit, 1, "");
        assert_cfg(
            suite,
            "drawio-head-only",
            report,
            &[PLUGIN_CHECKS, PLUGIN_TOML, PLUGIN_RULE],
            "error",
            "review required",
        );
        suite.check(
            "drawio-head-only-no-run",
            run_by_tool(report, DRAWIO_RULE).is_none(),
            &format!(
                "head-only drawio plugin produced a run: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
        suite.check(
            "drawio-head-only-no-finding",
            findings_by_rule(report, DRAWIO_RULE).is_empty(),
            &format!(
                "head-only drawio plugin produced findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
    }
    suite.check(
        "drawio-head-only-no-side-effect",
        !ghost_repo.root.join("ghost-ran.txt").exists(),
        "the head-only drawio script ran and wrote its marker file",
    );
    Ok(())
}
