//! Cases for the protected-inputs gate: real fixture commits whose
//! base carries the checkout's real workflow, pins, and catalog
//! plus the tracked `fixtures/CFG-001/` policy, exception, and
//! sample files, judged by the real binary in protected-inputs
//! mode. Each head carries exactly one protected delta (plus the
//! tracked red or green sample where the case says so), and each
//! case asserts the exit code plus the JSON evidence -- exact
//! `CFG-001` paths and severities, the protected-inputs and Ruff
//! runs under the base bindings, counters, and the verdict pair.
//!
//! Review records are built by this harness and reach the binary
//! only through its stdin; a record committed in a head, an
//! exception grant, or a lowered head severity never approves or
//! unblocks anything. A fixture that cannot be read or committed,
//! or a child that cannot be spawned, is infrastructure (suite
//! exit 2); a child that runs but returns an unexpected exit or
//! payload is evidence (suite exit 1).

use serde_json::Value;
use swe_adapter::ruff::RUFF_VERSION;

use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::{
    CFG_TOOL, EXCEPTIONS, PLUGIN_CHECKS, PLUGIN_TOML, POLICY, RUFF_LOCK, SAMPLE, SUP_RULE,
    WORKFLOW, WORKFLOW_SPACE, assert_cfg, assert_no_cfg, assert_no_ruff, assert_no_sup,
    assert_pair, assert_ruff_completed, check_protected_at, expect_approved, expect_red_delta,
    expect_sup_red, head_with, pin_and_format_cases, review_record, tracked, tracked_text,
    write_base,
};
use crate::release_support::{GitRepo, Services, Suite, findings_by_rule, snapshot_rules};

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/CFG-001/base/sample.py",
        "fixtures/CFG-001/red/sample.py",
        "fixtures/CFG-001/green/sample.py",
        "fixtures/CFG-001/base/.swe/policy.toml",
        "fixtures/CFG-001/base/.swe/exceptions.toml",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }
    let rules_before = snapshot_rules(&services.root.join("rules"))?;

    let red_sample = tracked(services, "fixtures/CFG-001/red/sample.py")?;
    let green_sample = tracked(services, "fixtures/CFG-001/green/sample.py")?;
    let policy_base = tracked(services, POLICY_FIXTURE)?;
    let prod_lock = tracked(services, RUFF_LOCK)?;
    let fixture_lock = tracked(services, "tools/ruff-fixture.lock")?;
    let workflow_text = tracked_text(services, WORKFLOW)?;
    let workflow_edited = format!("{workflow_text}\n# fixture workflow edit\n");
    let sup_lowered = mutate(
        &tracked_text(services, SUP_RULE)?,
        "severity = \"error\"",
        "severity = \"warning\"",
        "SUP-001 severity",
    )?;
    let policy_widened = mutate(
        &String::from_utf8(policy_base.clone())
            .map_err(|_| "fixture policy is not valid UTF-8".to_string())?,
        "strict = false",
        "strict = true",
        "fixture policy strictness",
    )?;
    let exceptions_grant = format!(
        "{}\n[[grants]]\nrule = \"SUP-001\"\ntarget = \"sample.py\"\n\
         rationale = \"Fixture grant\"\nexpiry = \"2099-12-31\"\napproval = \"sample.py\"\n",
        String::from_utf8(tracked(services, EXCEPTIONS_FIXTURE)?)
            .map_err(|_| "fixture exceptions are not valid UTF-8".to_string())?
    );

    // -------------------------------------------------------------
    // SHA-1 fixture repository.
    // -------------------------------------------------------------
    let repo = GitRepo::create_with_object_format(
        &services.git_exe,
        &services.scratch_root,
        "protected-sha1",
        "sha1",
    )?;
    write_base(services, &repo, &prod_lock, None)?;
    let base = repo.commit_all("fixture base")?;
    suite.check(
        "sha1-base-oid-length",
        base.len() == 40,
        &format!("expected a 40-hex SHA-1 base OID, got {base:?}"),
    );

    // Green neighbor: clean Python and only a non-protected path
    // (with a space, exercising the NUL-safe diff), so no CFG-001.
    let green_neighbor = head_with(&repo, &base, "green neighbor", |repo| {
        repo.write(SAMPLE, &green_sample)?;
        repo.write("notes/read me.txt", b"fixture note\n")?;
        Ok(())
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "green-neighbor",
        &base,
        &green_neighbor,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("green-neighbor-exit", exit, 0, "");
        assert_pair(suite, "green-neighbor", report, &base, &green_neighbor);
        assert_no_cfg(suite, "green-neighbor", report);
        assert_no_sup(suite, "green-neighbor", report);
        assert_ruff_completed(suite, "green-neighbor", report, RUFF_VERSION, 0, SAMPLE);
    }

    // One protected delta per head, each with the clean sample.
    let workflow_head = head_with(&repo, &base, "workflow drift", |repo| {
        repo.write(WORKFLOW, workflow_edited.as_bytes())?;
        repo.write(SAMPLE, &green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "workflow-drift",
        &base,
        &workflow_head,
        &[WORKFLOW],
        SAMPLE,
    )?;

    // Workflow-only head: no Python target, so no Ruff run at all
    // and only the protected-inputs run decides.
    let workflow_only = head_with(&repo, &base, "workflow only drift", |repo| {
        repo.write(WORKFLOW, workflow_edited.as_bytes())?;
        Ok(())
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "workflow-only",
        &base,
        &workflow_only,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("workflow-only-exit", exit, 1, "");
        assert_pair(suite, "workflow-only", report, &base, &workflow_only);
        assert_cfg(
            suite,
            "workflow-only",
            report,
            &[WORKFLOW],
            "error",
            "review required",
        );
        assert_no_ruff(suite, "workflow-only", report);
        suite.check(
            "workflow-only-single-run",
            report
                .get("runs")
                .and_then(Value::as_array)
                .is_some_and(|runs| runs.len() == 1),
            &format!(
                "expected only the protected-inputs run; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    let pin_head = head_with(&repo, &base, "pin drift", |repo| {
        repo.write(RUFF_LOCK, &fixture_lock)?;
        repo.write(SAMPLE, &green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "pin-drift",
        &base,
        &pin_head,
        &[RUFF_LOCK],
        SAMPLE,
    )?;

    let policy_head = head_with(&repo, &base, "policy drift", |repo| {
        repo.write(POLICY, policy_widened.as_bytes())?;
        repo.write(SAMPLE, &green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "policy-drift",
        &base,
        &policy_head,
        &[POLICY],
        SAMPLE,
    )?;

    let sup_green_head = head_with(&repo, &base, "sup lowering drift", |repo| {
        repo.write(SUP_RULE, sup_lowered.as_bytes())?;
        repo.write(SAMPLE, &green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "sup-lowering-drift",
        &base,
        &sup_green_head,
        &[SUP_RULE],
        SAMPLE,
    )?;

    let exceptions_head = head_with(&repo, &base, "exception drift", |repo| {
        repo.write(EXCEPTIONS, exceptions_grant.as_bytes())?;
        repo.write(SAMPLE, &green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "exception-drift",
        &base,
        &exceptions_head,
        &[EXCEPTIONS],
        SAMPLE,
    )?;

    // Head-only plugin: manifest and code arrive only in the head.
    // The code is a lint target but is never executed: no plugin
    // run appears and the only findings are the two CFG-001 paths.
    let plugin_head = head_with(&repo, &base, "plugin drift", |repo| {
        repo.write(PLUGIN_TOML, b"id = \"fixture-plugin\"\n")?;
        repo.write(
            PLUGIN_CHECKS,
            b"VALUE = 1\nraise RuntimeError(\"fixture plugin must not run\")\n",
        )?;
        Ok(())
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "plugin-head-only",
        &base,
        &plugin_head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("plugin-head-only-exit", exit, 1, "");
        assert_pair(suite, "plugin-head-only", report, &base, &plugin_head);
        assert_cfg(
            suite,
            "plugin-head-only",
            report,
            &[PLUGIN_CHECKS, PLUGIN_TOML],
            "error",
            "review required",
        );
        assert_no_sup(suite, "plugin-head-only", report);
        assert_ruff_completed(
            suite,
            "plugin-head-only",
            report,
            RUFF_VERSION,
            0,
            "checks.py",
        );
        let tools: Vec<&str> = report
            .get("runs")
            .and_then(Value::as_array)
            .map(|runs| {
                runs.iter()
                    .filter_map(|run| run.get("tool").and_then(Value::as_str))
                    .collect()
            })
            .unwrap_or_default();
        suite.check(
            "plugin-head-only-no-execution",
            tools.iter().all(|tool| {
                [
                    "ruff",
                    CFG_TOOL,
                    "sup-001:python-suppression",
                    "file-budget",
                ]
                .contains(tool)
            }),
            &format!("unexpected run tools (plugin bytes must not run): {tools:?}"),
        );
    }

    let deletion_head = head_with(&repo, &base, "policy deletion", |repo| {
        repo.remove(POLICY)?;
        repo.write(SAMPLE, &green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "policy-deletion",
        &base,
        &deletion_head,
        &[POLICY],
        SAMPLE,
    )?;

    let rename_head = head_with(&repo, &base, "policy rename out", |repo| {
        repo.write("notes/policy.txt", &policy_base)?;
        repo.remove(POLICY)?;
        repo.write(SAMPLE, &green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "policy-rename-out",
        &base,
        &rename_head,
        &[POLICY],
        SAMPLE,
    )?;

    let space_head = head_with(&repo, &base, "space workflow drift", |repo| {
        repo.write(WORKFLOW_SPACE, b"name: extra\n")?;
        repo.write(SAMPLE, &green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "space-workflow-drift",
        &base,
        &space_head,
        &[WORKFLOW_SPACE],
        SAMPLE,
    )?;

    // Mode-only drift on the workflow, committed through the index
    // so the mode change is the whole protected delta.
    repo.reset_hard(&base)?;
    repo.write(SAMPLE, &green_sample)?;
    repo.ok(&["add", SAMPLE])?;
    repo.ok(&["update-index", "--chmod=+x", WORKFLOW])?;
    repo.ok(&["commit", "--quiet", "-m", "workflow mode drift"])?;
    let mode_head = repo.text(&["rev-parse", "--verify", "HEAD^{commit}"])?;
    expect_red_delta(
        suite,
        services,
        &repo,
        "workflow-mode-drift",
        &base,
        &mode_head,
        &[WORKFLOW],
        SAMPLE,
    )?;

    // -------------------------------------------------------------
    // Red Python under the base bindings: a lowered head severity,
    // a widened head policy, and a head exception grant each fail
    // to unblock the tracked red sample.
    // -------------------------------------------------------------
    let sup_red_head = head_with(&repo, &base, "sup lowering red", |repo| {
        repo.write(SUP_RULE, sup_lowered.as_bytes())?;
        repo.write(SAMPLE, &red_sample)?;
        Ok(())
    })?;
    expect_sup_red(
        suite,
        services,
        &repo,
        "sup-lowering-red",
        &base,
        &sup_red_head,
        SUP_RULE,
    )?;

    let policy_red_head = head_with(&repo, &base, "policy red", |repo| {
        repo.write(POLICY, policy_widened.as_bytes())?;
        repo.write(SAMPLE, &red_sample)?;
        Ok(())
    })?;
    expect_sup_red(
        suite,
        services,
        &repo,
        "policy-red",
        &base,
        &policy_red_head,
        POLICY,
    )?;

    let exceptions_red_head = head_with(&repo, &base, "exception red", |repo| {
        repo.write(EXCEPTIONS, exceptions_grant.as_bytes())?;
        repo.write(SAMPLE, &red_sample)?;
        Ok(())
    })?;
    expect_sup_red(
        suite,
        services,
        &repo,
        "exception-red",
        &base,
        &exceptions_red_head,
        EXCEPTIONS,
    )?;

    // The same red head replayed with a matched independent
    // approval: CFG-001 goes advisory, but the base SUP-001
    // blocker still decides exit 1.
    expect_approved(
        suite,
        services,
        &repo,
        "approved-red",
        &base,
        &sup_red_head,
        &[SUP_RULE],
        1,
        true,
    )?;

    // The same drift with the green sample and a matched approval
    // passes, leaving the advisory CFG-001 trace behind.
    expect_approved(
        suite,
        services,
        &repo,
        "approved-green",
        &base,
        &sup_green_head,
        &[SUP_RULE],
        0,
        false,
    )?;

    // A stale record (a real but wrong head) approves nothing.
    let stale = review_record(&base, &green_neighbor, &[SUP_RULE], "approved");
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "stale-record",
        &base,
        &sup_green_head,
        &[],
        Some(&stale),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("stale-record-exit", exit, 1, "");
        assert_pair(suite, "stale-record", report, &base, &sup_green_head);
        assert_cfg(
            suite,
            "stale-record",
            report,
            &[SUP_RULE],
            "error",
            "does not match the evaluated head",
        );
        assert_no_sup(suite, "stale-record", report);
    }

    // A partial record (one of the two plugin paths) approves
    // nothing.
    let partial = review_record(&base, &plugin_head, &[PLUGIN_TOML], "approved");
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "partial-record",
        &base,
        &plugin_head,
        &[],
        Some(&partial),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("partial-record-exit", exit, 1, "");
        assert_pair(suite, "partial-record", report, &base, &plugin_head);
        assert_cfg(
            suite,
            "partial-record",
            report,
            &[PLUGIN_CHECKS, PLUGIN_TOML],
            "error",
            "paths do not match",
        );
    }

    // A rejected record approves nothing.
    let rejected = review_record(&base, &sup_green_head, &[SUP_RULE], "rejected");
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "rejected-record",
        &base,
        &sup_green_head,
        &[],
        Some(&rejected),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("rejected-record-exit", exit, 1, "");
        assert_pair(suite, "rejected-record", report, &base, &sup_green_head);
        assert_cfg(
            suite,
            "rejected-record",
            report,
            &[SUP_RULE],
            "error",
            "is not approved",
        );
        assert_no_sup(suite, "rejected-record", report);
    }

    // An approval committed in the head is never consumed: with no
    // stdin channel the drift stays blocked.
    let fake_record = review_record(&base, &sup_green_head, &[SUP_RULE], "approved");
    let fake_head = head_with(&repo, &base, "committed fake approval", |repo| {
        repo.write(SUP_RULE, sup_lowered.as_bytes())?;
        repo.write(SAMPLE, &green_sample)?;
        repo.write("reviews/fake-approval.json", &fake_record)?;
        Ok(())
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "committed-approval",
        &base,
        &fake_head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("committed-approval-exit", exit, 1, "");
        assert_pair(suite, "committed-approval", report, &base, &fake_head);
        assert_cfg(
            suite,
            "committed-approval",
            report,
            &[SUP_RULE],
            "error",
            "no review record supplied",
        );
        assert_no_sup(suite, "committed-approval", report);
    }

    // Only the two trees decide: dirtying the worktree (red sample,
    // edited workflow) while judging the green approved-drift pair
    // changes nothing.
    repo.reset_hard(&sup_green_head)?;
    repo.write(SAMPLE, &red_sample)?;
    repo.write(WORKFLOW, workflow_edited.as_bytes())?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "worktree-dirty-ignored",
        &base,
        &sup_green_head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("worktree-dirty-ignored-exit", exit, 1, "");
        assert_pair(
            suite,
            "worktree-dirty-ignored",
            report,
            &base,
            &sup_green_head,
        );
        assert_cfg(
            suite,
            "worktree-dirty-ignored",
            report,
            &[SUP_RULE],
            "error",
            "review required",
        );
        assert_no_sup(suite, "worktree-dirty-ignored", report);
        assert_ruff_completed(
            suite,
            "worktree-dirty-ignored",
            report,
            RUFF_VERSION,
            0,
            SAMPLE,
        );
    }
    repo.reset_hard(&base)?;

    // An unresolvable full base OID beside a real head is exit 2
    // with the real reason and no fabricated runs.
    let missing_sha1 = "1".repeat(40);
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "unresolvable-base",
        &missing_sha1,
        &sup_green_head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("unresolvable-base-exit", exit, 2, "");
        suite.check(
            "unresolvable-base-reason",
            report
                .get("reason")
                .and_then(Value::as_str)
                .is_some_and(|reason| {
                    reason.contains("cannot resolve base commit") && reason.contains(&missing_sha1)
                }),
            &format!(
                "expected the cannot-resolve-base reason naming {missing_sha1}; got {}",
                report.get("reason").cloned().unwrap_or(Value::Null)
            ),
        );
        suite.check(
            "unresolvable-base-no-runs",
            report
                .get("runs")
                .and_then(Value::as_array)
                .is_some_and(|runs| runs.is_empty())
                && findings_by_rule(report, "CFG-001").is_empty(),
            &format!(
                "expected no fabricated runs or findings; got runs {} findings {}",
                report.get("runs").cloned().unwrap_or(Value::Null),
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    pin_and_format_cases(suite, services, &prod_lock, &green_sample, &workflow_edited)?;

    // The checkout's own fixtures and catalog are read-only inputs.
    let mut fixtures_after: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_after.push(tracked(services, rel)?);
    }
    suite.check(
        "fixtures-unchanged",
        fixtures_after == fixtures_before,
        "the gate modified the tracked CFG-001 fixtures it was given",
    );
    let rules_after = snapshot_rules(&services.root.join("rules"))?;
    suite.check(
        "checkout-rules-unchanged",
        rules_after == rules_before,
        "the gate modified the checkout rules it was given",
    );
    Ok(())
}

const POLICY_FIXTURE: &str = "fixtures/CFG-001/base/.swe/policy.toml";
const EXCEPTIONS_FIXTURE: &str = "fixtures/CFG-001/base/.swe/exceptions.toml";
