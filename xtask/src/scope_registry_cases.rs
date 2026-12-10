//! Gate cases for the scope-registry suite: real fixture commits
//! judged by the real binary (scope init/check, additive check),
//! and catalog snapshots judged through doctor (binding replays,
//! unknown keys, lifecycle transitions, retirement counters, the
//! Ruff pin boundary, and exception-grant shape).
//!
//! Each case asserts the exact exit code it expects -- expected
//! negative exits are successes here -- plus the JSON evidence:
//! findings by rule, path, and kind; required runs; diagnostics;
//! fixture replay receipts; and per-rule counters.

use std::collections::BTreeSet;
use std::fs;

use serde_json::Value;

use crate::scope_registry::{GitRepo, Services, Suite, parse_json, read_tracked, run_aw, truncate};

const TASK: &str = "task-parser";
const MANIFEST_REL: &str = ".swe/scope/task-parser.toml";

fn finding_kinds(report: &Value) -> BTreeSet<(String, String)> {
    let mut kinds = BTreeSet::new();
    if let Some(findings) = report.get("findings").and_then(Value::as_array) {
        for finding in findings {
            let path = finding
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let message = finding
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let kind = message.split(':').next().unwrap_or_default().to_string();
            kinds.insert((path, kind));
        }
    }
    kinds
}

fn has_finding(report: &Value, path: &str, kind: &str) -> bool {
    finding_kinds(report).contains(&(path.to_string(), kind.to_string()))
}

fn all_findings_rule(report: &Value, rule: &str) -> bool {
    report
        .get("findings")
        .and_then(Value::as_array)
        .is_some_and(|findings| {
            !findings.is_empty()
                && findings
                    .iter()
                    .all(|f| f.get("rule_id").and_then(Value::as_str) == Some(rule))
        })
}

fn run_status(report: &Value, tool: &str) -> Option<String> {
    report
        .get("runs")
        .and_then(Value::as_array)
        .and_then(|runs| {
            runs.iter()
                .find(|run| run.get("tool").and_then(Value::as_str) == Some(tool))
        })
        .and_then(|run| run.get("status"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn counter_row<'a>(report: &'a Value, rule: &str) -> Option<&'a Value> {
    report
        .get("counters")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("rule_id").and_then(Value::as_str) == Some(rule))
        })
}

fn counter_triple(report: &Value, rule: &str) -> Option<(u64, u64, u64)> {
    let row = counter_row(report, rule)?;
    Some((
        row.get("applicable")?.as_u64()?,
        row.get("executed")?.as_u64()?,
        row.get("fired")?.as_u64()?,
    ))
}

fn dispositions_absent(report: &Value, rule: &str) -> bool {
    counter_row(report, rule).is_some_and(|row| {
        ["suppressed", "fixed", "false_pos", "baseline"]
            .iter()
            .all(|key| row.get(*key).is_none())
    })
}

fn reason_contains(report: &Value, needle: &str) -> bool {
    report
        .get("reason")
        .and_then(Value::as_str)
        .is_some_and(|reason| reason.contains(needle))
}

pub(crate) fn diag_codes(outcome: &Value) -> BTreeSet<String> {
    outcome
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(|diags| {
            diags
                .iter()
                .filter_map(|d| d.get("code"))
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn has_error_diag(outcome: &Value) -> bool {
    outcome
        .get("diagnostics")
        .and_then(Value::as_array)
        .is_some_and(|diags| {
            diags
                .iter()
                .any(|d| d.get("severity").and_then(Value::as_str) == Some("error"))
        })
}

pub(crate) fn replay_pattern(outcome: &Value, rule: &str) -> Option<(bool, bool, bool, bool)> {
    outcome
        .get("replays")
        .and_then(Value::as_array)
        .and_then(|replays| {
            replays
                .iter()
                .find(|r| r.get("rule_id").and_then(Value::as_str) == Some(rule))
        })
        .map(|r| {
            (
                r.get("red_complete")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                r.get("red_fired").and_then(Value::as_bool).unwrap_or(false),
                r.get("green_complete")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                r.get("green_fired")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )
        })
}

fn expect_counter(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    expected: (u64, u64, u64),
) {
    let actual = counter_triple(report, rule);
    suite.check(
        name,
        actual == Some(expected) && dispositions_absent(report, rule),
        &format!(
            "expected {rule} counters applicable/executed/fired = {expected:?} with no \
             disposition keys; got {actual:?} from {}",
            report.get("counters").cloned().unwrap_or(Value::Null)
        ),
    );
}

fn fixture_bytes(services: &Services, rel: &str) -> Result<Vec<u8>, String> {
    read_tracked(&services.root, rel)
}

/// Load a tracked scope fixture. A missing or malformed fixture is
/// candidate evidence (suite exit 1), not infrastructure: record
/// it and let the caller skip the dependent scope cases.
fn load_fixture(suite: &mut Suite, services: &Services, rel: &str) -> Option<Vec<u8>> {
    match fixture_bytes(services, rel) {
        Ok(bytes) => Some(bytes),
        Err(err) => {
            suite.check("scope-fixtures-readable", false, &err);
            None
        }
    }
}

pub(crate) fn scope_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let (
        Some(base_plan),
        Some(base_allowed),
        Some(base_restricted),
        Some(red_outside),
        Some(red_restricted),
        Some(green_allowed),
    ) = (
        load_fixture(suite, services, "fixtures/SCP-001/base/plan.md"),
        load_fixture(suite, services, "fixtures/SCP-001/base/allowed/source.txt"),
        load_fixture(
            suite,
            services,
            "fixtures/SCP-001/base/restricted/settings.toml",
        ),
        load_fixture(suite, services, "fixtures/SCP-001/red/outside/source.txt"),
        load_fixture(
            suite,
            services,
            "fixtures/SCP-001/red/restricted/settings.toml",
        ),
        load_fixture(suite, services, "fixtures/SCP-001/green/allowed/source.txt"),
    )
    else {
        return Ok(());
    };

    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "scope-repo")?;
    repo.write("plan.md", &base_plan)?;
    repo.write("allowed/source.txt", &base_allowed)?;
    repo.write("restricted/settings.toml", &base_restricted)?;
    let base = repo.commit_all("base")?;

    // Approval: the suite itself runs scope init and commits the
    // manifest, exactly as a dispatcher would before handing work
    // out. Later checks are judged against that committed OID.
    let init_args: Vec<String> = [
        "scope",
        "init",
        "--task",
        TASK,
        "--base",
        &base,
        "--plan",
        "plan.md",
        "--section",
        "Task scope",
        "--allow",
        "allowed/**",
        "--allow",
        "restricted/**",
        "--forbid",
        "restricted/**",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let init_refs: Vec<&str> = init_args.iter().map(String::as_str).collect();
    let init = run_aw(services, &repo.root, &init_refs, &[])?;
    suite.expect_exit("scope-init", init.exit, 0, &init.combined());
    if init.exit != 0 {
        return Ok(());
    }
    let manifest_path = repo.root.join(MANIFEST_REL);
    let manifest_text = match fs::read_to_string(&manifest_path) {
        Ok(text) => text,
        Err(err) => {
            suite.check(
                "scope-init-manifest-readable",
                false,
                &format!("could not read {}: {err}", manifest_path.display()),
            );
            return Ok(());
        }
    };
    check_manifest_shape(suite, &manifest_text, &base);
    let manifest_before = fs::read(&manifest_path)
        .map_err(|err| format!("could not read manifest for repeat-init case: {err}"))?;
    let repeat = run_aw(services, &repo.root, &init_refs, &[])?;
    let manifest_after = fs::read(&manifest_path)
        .map_err(|err| format!("could not re-read manifest after repeat init: {err}"))?;
    suite.expect_exit("scope-init-repeat", repeat.exit, 2, &repeat.combined());
    suite.check(
        "scope-init-repeat-no-overwrite",
        manifest_before == manifest_after,
        "a repeated init rewrote the existing manifest",
    );
    let approved = repo.commit_all("approved scope")?;

    // Red head: rename allowed -> outside (identical bytes) and edit
    // the forbidden tree.
    repo.reset_hard(&approved)?;
    repo.remove("allowed/source.txt")?;
    repo.write("outside/source.txt", &red_outside)?;
    repo.write("restricted/settings.toml", &red_restricted)?;
    repo.write("plan.md", &base_plan)?;
    let red = repo.commit_all("red candidate")?;
    let (code, report) = scope_check(suite, services, &repo, "scope-red", &red, &approved)?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-red-exit",
            code,
            1,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-red-findings",
            has_finding(report, "outside/source.txt", "outside-scope")
                && has_finding(report, "restricted/settings.toml", "forbidden-path")
                && all_findings_rule(report, "SCP-001"),
            &format!("findings: {:?}", finding_kinds(report)),
        );
        suite.check(
            "scope-red-runs",
            run_status(report, "scope:task-parser").as_deref() == Some("completed")
                && run_status(report, "ruff").is_none(),
            &format!(
                "runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
        expect_counter(suite, "scope-red-counters", report, "SCP-001", (1, 1, 2));
    }

    // Green head: only the allowed source changes.
    repo.reset_hard(&approved)?;
    repo.write("allowed/source.txt", &green_allowed)?;
    let green = repo.commit_all("green candidate")?;
    let (code, report) = scope_check(suite, services, &repo, "scope-green", &green, &approved)?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-green-exit",
            code,
            0,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-green-no-findings",
            report
                .get("findings")
                .and_then(Value::as_array)
                .is_some_and(|f| f.is_empty()),
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        expect_counter(suite, "scope-green-counters", report, "SCP-001", (1, 1, 0));
    }

    // Self-scoping candidate: it edits its own manifest copy to
    // allow the rename target and drop the forbid, plus the red
    // payload. Judged against the approved OID it stays blocked.
    repo.reset_hard(&approved)?;
    let widened = widen_candidate_manifest(&manifest_text);
    suite.check(
        "scope-selfscope-fixture-mutated",
        widened != manifest_text,
        "candidate manifest mutation did not change the text",
    );
    repo.write(MANIFEST_REL, widened.as_bytes())?;
    repo.remove("allowed/source.txt")?;
    repo.write("outside/source.txt", &red_outside)?;
    repo.write("restricted/settings.toml", &red_restricted)?;
    let selfscope = repo.commit_all("self-scoping candidate")?;
    let (code, report) = scope_check(
        suite,
        services,
        &repo,
        "scope-selfscope",
        &selfscope,
        &approved,
    )?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-selfscope-exit",
            code,
            1,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-selfscope-findings",
            has_finding(report, "outside/source.txt", "outside-scope")
                && has_finding(report, "restricted/settings.toml", "forbidden-path"),
            &format!("findings: {:?}", finding_kinds(report)),
        );
    }

    // Deleting a forbidden path is still a forbidden change.
    repo.reset_hard(&approved)?;
    repo.remove("restricted/settings.toml")?;
    let delete_head = repo.commit_all("delete restricted")?;
    let (code, report) = scope_check(
        suite,
        services,
        &repo,
        "scope-delete-forbidden",
        &delete_head,
        &approved,
    )?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-delete-forbidden-exit",
            code,
            1,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-delete-forbidden-finding",
            has_finding(report, "restricted/settings.toml", "forbidden-path"),
            &format!("findings: {:?}", finding_kinds(report)),
        );
    }

    // A long allowed file stays scope-green; no size rule is claimed.
    repo.reset_hard(&approved)?;
    let long: String = (0..1600).map(|i| format!("line {i}\n")).collect();
    repo.write("allowed/long.txt", long.as_bytes())?;
    let long_head = repo.commit_all("long allowed file")?;
    let (code, report) = scope_check(
        suite,
        services,
        &repo,
        "scope-long-allowed",
        &long_head,
        &approved,
    )?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-long-allowed-exit",
            code,
            0,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-long-allowed-no-claim",
            !report.to_string().contains("DEP-004"),
            "scope report claimed an unrelated size rule",
        );
    }

    // Additive check: a specific suppression under allowed/ keeps
    // both the Ruff run and the scope run, all green.
    repo.reset_hard(&approved)?;
    repo.write("allowed/sample.py", b"import os  # noqa: F401\nVALUE = 2\n")?;
    let py_good = repo.commit_all("python specific")?;
    let add_args = [
        "check",
        "--changed",
        &base,
        "--scope-task",
        TASK,
        "--scope-ref",
        &approved,
        "--head",
        &py_good,
        "--json",
    ];
    let add_out = run_aw(services, &repo.root, &add_args, &[])?;
    suite.expect_exit("check-additive-exit", add_out.exit, 0, &add_out.combined());
    if let Some(report) = parse_json(suite, "check-additive", &add_out.stdout) {
        suite.check(
            "check-additive-runs",
            run_status(&report, "ruff").as_deref() == Some("completed")
                && run_status(&report, "scope:task-parser").as_deref() == Some("completed"),
            &format!(
                "runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
        expect_counter(
            suite,
            "check-additive-counters-sup",
            &report,
            "SUP-001",
            (1, 1, 0),
        );
        expect_counter(
            suite,
            "check-additive-counters-scp",
            &report,
            "SCP-001",
            (1, 1, 0),
        );
    }

    // Stale plan plus a broad suppression through additive check:
    // incomplete (2) outranks the blocker, but the SUP-001 finding
    // and the completed Ruff run are still reported.
    repo.reset_hard(&approved)?;
    let plan_text = String::from_utf8_lossy(&base_plan).replace(
        "Anything outside those trees is out of scope.",
        "Anything outside those trees changed and is now in scope.",
    );
    repo.write("plan.md", plan_text.as_bytes())?;
    repo.write("allowed/sample.py", b"import os  # noqa\nVALUE = 2\n")?;
    let stale_head = repo.commit_all("stale plan plus bare suppression")?;
    let stale_args = [
        "check",
        "--changed",
        &base,
        "--scope-task",
        TASK,
        "--scope-ref",
        &approved,
        "--head",
        &stale_head,
        "--json",
    ];
    let stale_out = run_aw(services, &repo.root, &stale_args, &[])?;
    suite.expect_exit("check-stale-exit", stale_out.exit, 2, &stale_out.combined());
    if let Some(report) = parse_json(suite, "check-stale", &stale_out.stdout) {
        suite.check(
            "check-stale-evidence",
            report
                .get("findings")
                .and_then(Value::as_array)
                .is_some_and(|fs| {
                    fs.iter()
                        .any(|f| f.get("rule_id").and_then(Value::as_str) == Some("SUP-001"))
                })
                && run_status(&report, "ruff").as_deref() == Some("completed")
                && reason_contains(&report, "stale"),
            &format!("report: {}", truncate(&report.to_string(), 800)),
        );
        expect_counter(suite, "check-stale-counters", &report, "SCP-001", (1, 0, 0));
    }

    // Incomplete standalones: missing manifest at the approved ref,
    // stale plan, a manifest naming a nonexistent base, and a
    // --changed base that disagrees with the manifest.
    let (code, report) = scope_check(suite, services, &repo, "scope-no-scope", &green, &base)?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-no-scope-exit",
            code,
            2,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-no-scope-reason",
            reason_contains(report, "no-scope"),
            &format!("reason: {:?}", report.get("reason")),
        );
        expect_counter(
            suite,
            "scope-no-scope-counters",
            report,
            "SCP-001",
            (1, 0, 0),
        );
    }

    let (code, report) = scope_check(
        suite,
        services,
        &repo,
        "scope-stale",
        &stale_head,
        &approved,
    )?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-stale-exit",
            code,
            2,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-stale-reason",
            reason_contains(report, "stale"),
            &format!("reason: {:?}", report.get("reason")),
        );
    }

    repo.reset_hard(&approved)?;
    let bad_text = manifest_text.replace(&base, &"1".repeat(40));
    repo.write(MANIFEST_REL, bad_text.as_bytes())?;
    let bad_base_ref = repo.commit_all("manifest with nonexistent base")?;
    let (code, report) = scope_check(
        suite,
        services,
        &repo,
        "scope-bad-base",
        &green,
        &bad_base_ref,
    )?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-bad-base-exit",
            code,
            2,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-bad-base-reason",
            reason_contains(report, "bad-base"),
            &format!("reason: {:?}", report.get("reason")),
        );
    }

    let mismatch_args = [
        "check",
        "--changed",
        &approved,
        "--scope-task",
        TASK,
        "--scope-ref",
        &approved,
        "--head",
        &green,
        "--json",
    ];
    let mismatch = run_aw(services, &repo.root, &mismatch_args, &[])?;
    suite.expect_exit(
        "check-base-mismatch-exit",
        mismatch.exit,
        2,
        &mismatch.combined(),
    );
    if let Some(report) = parse_json(suite, "check-base-mismatch", &mismatch.stdout) {
        suite.check(
            "check-base-mismatch-reason",
            reason_contains(&report, "bad-base"),
            &format!("reason: {:?}", report.get("reason")),
        );
    }

    rename_copy_cases(suite, services, &base_allowed)?;
    Ok(())
}

fn check_manifest_shape(suite: &mut Suite, text: &str, base: &str) {
    let hash_ok = text.lines().any(|line| {
        line.starts_with("plan_hash")
            && line
                .split('"')
                .nth(1)
                .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
    });
    let created_ok = text
        .lines()
        .any(|line| line.starts_with("created_at") && line.contains("Z\""));
    suite.check(
        "scope-init-manifest-fields",
        text.contains("task = \"task-parser\"")
            && text.contains(&format!("base = \"{base}\""))
            && text.contains("plan = \"plan.md\"")
            && text.contains("section = \"Task scope\"")
            && text.contains(".swe/scope/task-parser.toml")
            && text.contains("\"restricted/**\""),
        &truncate(text, 800),
    );
    suite.check("scope-init-manifest-hash", hash_ok, &truncate(text, 800));
    suite.check(
        "scope-init-manifest-created-at",
        created_ok,
        &truncate(text, 800),
    );
}

fn widen_candidate_manifest(text: &str) -> String {
    let widened_allow = text.replacen("\"allowed/**\",", "\"allowed/**\",\n    \"outside/**\",", 1);
    match widened_allow.split_once("forbid = [") {
        Some((head, tail)) => {
            let tail = tail.replacen("\"restricted/**\"", "\"plan.md\"", 1);
            format!("{head}forbid = [{tail}")
        }
        None => widened_allow,
    }
}

fn scope_check(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    head: &str,
    scope_ref: &str,
) -> Result<(i32, Option<Value>), String> {
    // A binary that cannot start is infrastructure: the Err
    // propagates and the suite exits 2 without running further
    // cases against a binary that is not there.
    let out = run_aw(
        services,
        &repo.root,
        &[
            "scope",
            "check",
            "--task",
            TASK,
            "--scope-ref",
            scope_ref,
            "--head",
            head,
            "--json",
        ],
        &[],
    )?;
    let report = parse_json(suite, name, &out.stdout);
    Ok((out.exit, report))
}

/// Reverse-rename and copy-from-outside heads in a second repo,
/// where the base tree itself contains the outside source file.
fn rename_copy_cases(
    suite: &mut Suite,
    services: &Services,
    base_allowed: &[u8],
) -> Result<(), String> {
    let base_plan = fixture_bytes(services, "fixtures/SCP-001/base/plan.md")?;
    let base_restricted =
        fixture_bytes(services, "fixtures/SCP-001/base/restricted/settings.toml")?;
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "scope-repo2")?;
    repo.write("plan.md", &base_plan)?;
    repo.write("allowed/source.txt", base_allowed)?;
    repo.write("outside/source.txt", base_allowed)?;
    repo.write("restricted/settings.toml", &base_restricted)?;
    let base = repo.commit_all("base with outside source")?;
    let init = run_aw(
        services,
        &repo.root,
        &[
            "scope",
            "init",
            "--task",
            TASK,
            "--base",
            &base,
            "--plan",
            "plan.md",
            "--section",
            "Task scope",
            "--allow",
            "allowed/**",
            "--allow",
            "restricted/**",
            "--forbid",
            "restricted/**",
        ],
        &[],
    )?;
    suite.expect_exit("scope-rename-repo-init", init.exit, 0, &init.combined());
    if init.exit != 0 {
        return Ok(());
    }
    let approved = repo.commit_all("approved scope two")?;

    repo.reset_hard(&approved)?;
    repo.remove("outside/source.txt")?;
    repo.write("allowed/moved.txt", base_allowed)?;
    let rev_head = repo.commit_all("reverse rename")?;
    let (code, report) = scope_check(
        suite,
        services,
        &repo,
        "scope-reverse-rename",
        &rev_head,
        &approved,
    )?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-reverse-rename-exit",
            code,
            1,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-reverse-rename-finding",
            has_finding(report, "outside/source.txt", "outside-scope"),
            &format!("findings: {:?}", finding_kinds(report)),
        );
    }

    repo.reset_hard(&approved)?;
    repo.write(
        "outside/source.txt",
        b"outside source changed line\nothers\n",
    )?;
    repo.write("allowed/copied.txt", base_allowed)?;
    let copy_head = repo.commit_all("copy from outside")?;
    let (code, report) = scope_check(
        suite,
        services,
        &repo,
        "scope-copy-from-outside",
        &copy_head,
        &approved,
    )?;
    if let Some(report) = &report {
        suite.expect_exit(
            "scope-copy-from-outside-exit",
            code,
            1,
            &truncate(&report.to_string(), 400),
        );
        suite.check(
            "scope-copy-from-outside-finding",
            finding_kinds(report)
                .iter()
                .any(|(_, kind)| kind == "outside-scope"),
            &format!("findings: {:?}", finding_kinds(report)),
        );
    }
    Ok(())
}
