//! Protected-inputs gate suite.
//!
//! Builds `aw-swe` from this checkout, builds real Git fixture
//! repositories whose base holds the checkout's real workflow, pins,
//! and catalog alongside the tracked `fixtures/CFG-001/` policy,
//! exception, and sample files, and runs the real binary in
//! protected-inputs mode over real base/head commit pairs. Every
//! head changes exactly one protected input (plus, where the case
//! says so, the tracked red or green sample), and every case
//! asserts its exit code plus the JSON evidence: the exact
//! `CFG-001` paths and severities, the protected-inputs run, the
//! Ruff run under the base pin, counters, and the verdict pair.
//! Review records reach the binary only through the harness-held
//! stdin channel; nothing is read back from a candidate head.
//!
//! Exit codes: 0 when every assertion matched, 1 when evidence
//! mismatched (a wrong consumer exit or payload), 2 when a case
//! could not be built or run at all (missing Git or pinned Ruff,
//! an unset or invalid `AW_SWE_TEST_WRONG_RUFF`, a failed build or
//! spawn, or a fixture that cannot be committed). A CLI case that
//! exits with its expected code -- including expected negative
//! exits 1 and 2 -- never fails the suite by itself. This suite
//! calls only its own cases through the prepared entry; it does
//! not chain the older gates or invoke nested Cargo.

use std::ffi::OsString;
use std::fs;

use serde_json::{Value, json};
use swe_adapter::ruff::{RUFF_RULES, RUFF_VERSION};

use crate::docs;
use crate::pilot_policy::{wrong_first_path, wrong_version};
use crate::pilot_policy_cases::mutate;
use crate::release_support::{
    GitRepo, ScratchGuard, Services, Suite, build_aw_swe, checked_tools, counter_row,
    expect_counter, findings_by_rule, parse_json, read_tracked, run_aw_with_stdin, run_by_tool,
    services_for, unique_scratch_root,
};

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "protected-inputs: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("protected-inputs: FAILED {failure}");
            }
            eprintln!(
                "protected-inputs: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("protected-inputs: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let tools = checked_tools(true)?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("protected-inputs")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    run_prepared(&services)
}

/// Run the protected-inputs cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact, the
/// probed tools, and this suite's scratch namespace in `services`.
/// Failure classification is unchanged: `Err` is infrastructure,
/// a returned suite with failures is evidence mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    let mut suite = Suite::new("protected-inputs");
    crate::protected_inputs_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}
pub(crate) const SAMPLE: &str = "sample.py";
pub(crate) const WORKFLOW: &str = ".github/workflows/aw-swe.yml";
pub(crate) const WORKFLOW_SPACE: &str = ".github/workflows/extra workflow.yml";
pub(crate) const RUFF_LOCK: &str = "tools/ruff.lock";
pub(crate) const POLICY: &str = ".swe/policy.toml";
pub(crate) const EXCEPTIONS: &str = ".swe/exceptions.toml";
pub(crate) const SUP_RULE: &str = "rules/SUP-001.toml";
pub(crate) const PLUGIN_TOML: &str = ".swe/plugins/fixture-plugin/plugin.toml";
pub(crate) const PLUGIN_CHECKS: &str = ".swe/plugins/fixture-plugin/checks.py";
pub(crate) const CFG_TOOL: &str = "cfg-001:protected-inputs";

pub(crate) fn tracked(services: &Services, rel: &str) -> Result<Vec<u8>, String> {
    read_tracked(&services.root, rel)
}

pub(crate) fn tracked_text(services: &Services, rel: &str) -> Result<String, String> {
    let bytes = tracked(services, rel)?;
    String::from_utf8(bytes).map_err(|_| format!("tracked file {rel} is not valid UTF-8"))
}

pub(crate) fn review_record(base: &str, head: &str, paths: &[&str], disposition: &str) -> Vec<u8> {
    json!({
        "schema_version": 1,
        "base": base,
        "head": head,
        "paths": paths,
        "review_id": "review-123",
        "reviewer": "release-reviewer",
        "disposition": disposition,
    })
    .to_string()
    .into_bytes()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn check_protected_at(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    overrides: &[(&str, OsString)],
    stdin: Option<&[u8]>,
) -> Result<(i32, Option<Value>), String> {
    let mut args: Vec<&str> = vec![
        "check",
        "--changed",
        base,
        "--head",
        head,
        "--protected-inputs",
    ];
    if stdin.is_some() {
        args.push("--protected-review-stdin");
    }
    args.push("--json");
    let out = run_aw_with_stdin(services, &repo.root, &args, overrides, stdin)?;
    let report = parse_json(suite, name, &out.stdout);
    if let Some(report) = &report {
        suite.check(
            &format!("{name}-verdict"),
            report.get("verdict").and_then(Value::as_i64) == Some(i64::from(out.exit)),
            &format!(
                "expected verdict to match exit {}; got {}",
                out.exit,
                report.get("verdict").cloned().unwrap_or(Value::Null)
            ),
        );
    }
    Ok((out.exit, report))
}

pub(crate) fn assert_pair(suite: &mut Suite, name: &str, report: &Value, base: &str, head: &str) {
    suite.check(
        &format!("{name}-pair"),
        report.get("base").and_then(Value::as_str) == Some(base)
            && report.get("head").and_then(Value::as_str) == Some(head),
        &format!(
            "expected base/head {base}/{head}; got {}/{}",
            report.get("base").cloned().unwrap_or(Value::Null),
            report.get("head").cloned().unwrap_or(Value::Null)
        ),
    );
}

fn sorted_paths(paths: &[&str]) -> Vec<String> {
    let mut owned: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
    owned.sort();
    owned
}

pub(crate) fn assert_cfg(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    expected: &[&str],
    severity: &str,
    needle: &str,
) {
    let findings = findings_by_rule(report, "CFG-001");
    let mut actual: Vec<String> = findings
        .iter()
        .filter_map(|finding| finding.get("path").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    actual.sort();
    let shape_ok = findings.iter().all(|finding| {
        finding.get("severity").and_then(Value::as_str) == Some(severity)
            && finding.get("line").and_then(Value::as_i64) == Some(1)
            && finding.get("column").and_then(Value::as_i64) == Some(1)
            && finding
                .get("message")
                .and_then(Value::as_str)
                .is_some_and(|message| {
                    message.starts_with("policy-changed") && message.contains(needle)
                })
    });
    suite.check(
        &format!("{name}-cfg-findings"),
        actual == sorted_paths(expected) && !findings.is_empty() && shape_ok,
        &format!(
            "expected CFG-001 {severity} at {expected:?} containing {needle:?}; got {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
    let run = run_by_tool(report, CFG_TOOL);
    let mut targets: Vec<String> = run
        .and_then(|run| run.get("targets"))
        .and_then(Value::as_array)
        .map(|targets| {
            targets
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    targets.sort();
    let run_ok = run.is_some_and(|run| {
        run.get("required").and_then(Value::as_bool) == Some(true)
            && run.get("status").and_then(Value::as_str) == Some("completed")
            && run.get("rules") == Some(&json!(["CFG-001"]))
    });
    suite.check(
        &format!("{name}-cfg-run"),
        run_ok && targets == sorted_paths(expected),
        &format!(
            "expected completed required {CFG_TOOL} run over {expected:?}; got {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

pub(crate) fn assert_no_cfg(suite: &mut Suite, name: &str, report: &Value) {
    suite.check(
        &format!("{name}-no-cfg"),
        findings_by_rule(report, "CFG-001").is_empty(),
        &format!(
            "unexpected CFG-001 findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
    let run = run_by_tool(report, CFG_TOOL);
    suite.check(
        &format!("{name}-cfg-run-empty"),
        run.is_some_and(|run| {
            run.get("required").and_then(Value::as_bool) == Some(true)
                && run.get("status").and_then(Value::as_str) == Some("completed")
                && run
                    .get("targets")
                    .and_then(Value::as_array)
                    .is_some_and(|targets| targets.is_empty())
        }),
        &format!(
            "expected completed {CFG_TOOL} run with no targets; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

pub(crate) fn assert_no_sup(suite: &mut Suite, name: &str, report: &Value) {
    suite.check(
        &format!("{name}-no-sup"),
        findings_by_rule(report, "SUP-001").is_empty(),
        &format!(
            "unexpected SUP-001 findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

pub(crate) fn assert_sup_blocked(suite: &mut Suite, name: &str, report: &Value) {
    let findings = findings_by_rule(report, "SUP-001");
    suite.check(
        &format!("{name}-sup"),
        findings.iter().any(|finding| {
            finding.get("severity").and_then(Value::as_str) == Some("error")
                && finding.get("path").and_then(Value::as_str) == Some(SAMPLE)
        }),
        &format!(
            "expected a base SUP-001 error at {SAMPLE}; got {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

pub(crate) fn assert_ruff_completed(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    expected_version: &str,
    native_exit: i64,
    target: &str,
) {
    let expected_rules: Vec<Value> = RUFF_RULES
        .iter()
        .map(|rule| Value::String(rule.to_string()))
        .collect();
    let run = run_by_tool(report, "ruff");
    let ok = run.is_some_and(|run| {
        run.get("required").and_then(Value::as_bool) == Some(true)
            && run.get("status").and_then(Value::as_str) == Some("completed")
            && run.get("version").and_then(Value::as_str) == Some(expected_version)
            && run.get("native_exit").and_then(Value::as_i64) == Some(native_exit)
            && run.get("rules") == Some(&Value::Array(expected_rules.clone()))
            && run
                .get("targets")
                .and_then(Value::as_array)
                .is_some_and(|targets| {
                    targets.iter().any(|t| {
                        t.as_str() == Some(target)
                            || t.as_str()
                                .is_some_and(|t| t.ends_with(&format!("/{target}")))
                    })
                })
    });
    suite.check(
        &format!("{name}-ruff-run"),
        ok,
        &format!(
            "expected completed ruff run version={expected_version} native_exit={native_exit} \
             over {target}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

pub(crate) fn assert_no_ruff(suite: &mut Suite, name: &str, report: &Value) {
    suite.check(
        &format!("{name}-no-ruff"),
        run_by_tool(report, "ruff").is_none(),
        &format!(
            "unexpected Ruff run: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Build the fixture base in `repo`: the checkout's real workflow,
/// pins, and every catalog record, plus the tracked fixture
/// policy, exceptions, and base sample. `ruff_lock` is the pin the
/// base carries; `cfg002_version` rewrites only the pin rule's
/// catalog version when a case needs a base the embedded catalog
/// cannot match.
pub(crate) fn write_base(
    services: &Services,
    repo: &GitRepo,
    ruff_lock: &[u8],
    cfg002_version: Option<u64>,
) -> Result<(), String> {
    repo.write(WORKFLOW, &tracked(services, WORKFLOW)?)?;
    repo.write(RUFF_LOCK, ruff_lock)?;
    repo.write(
        "tools/ruff-fixture.lock",
        &tracked(services, "tools/ruff-fixture.lock")?,
    )?;
    let mut rule_names: Vec<String> = Vec::new();
    let entries = fs::read_dir(services.root.join("rules"))
        .map_err(|err| format!("could not list rules directory: {err}"))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("could not read a rules entry: {err}"))?;
        if entry.path().extension().is_some_and(|ext| ext == "toml") {
            rule_names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    rule_names.sort();
    for name in &rule_names {
        let rel = format!("rules/{name}");
        let mut text = tracked_text(services, &rel)?;
        if name == "CFG-002.toml"
            && let Some(version) = cfg002_version
        {
            text = mutate(
                &text,
                "version = 1",
                &format!("version = {version}"),
                "CFG-002 version",
            )?;
        }
        repo.write(&rel, text.as_bytes())?;
    }
    repo.write(
        POLICY,
        &tracked(services, "fixtures/CFG-001/base/.swe/policy.toml")?,
    )?;
    repo.write(
        EXCEPTIONS,
        &tracked(services, "fixtures/CFG-001/base/.swe/exceptions.toml")?,
    )?;
    repo.write(
        SAMPLE,
        &tracked(services, "fixtures/CFG-001/base/sample.py")?,
    )?;
    Ok(())
}

pub(crate) fn head_with<F>(
    repo: &GitRepo,
    base: &str,
    message: &str,
    apply: F,
) -> Result<String, String>
where
    F: FnOnce(&GitRepo) -> Result<(), String>,
{
    repo.reset_hard(base)?;
    apply(repo)?;
    repo.commit_all(message)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn expect_red_delta(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    paths: &[&str],
    ruff_target: &str,
) -> Result<(), String> {
    let (exit, report) = check_protected_at(suite, services, repo, name, base, head, &[], None)?;
    if let Some(report) = &report {
        suite.expect_exit(&format!("{name}-exit"), exit, 1, "");
        assert_pair(suite, name, report, base, head);
        assert_cfg(suite, name, report, paths, "error", "review required");
        assert_no_sup(suite, name, report);
        assert_ruff_completed(suite, name, report, RUFF_VERSION, 0, ruff_target);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn expect_sup_red(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    delta_path: &str,
) -> Result<(), String> {
    let (exit, report) = check_protected_at(suite, services, repo, name, base, head, &[], None)?;
    if let Some(report) = &report {
        suite.expect_exit(&format!("{name}-exit"), exit, 1, "");
        assert_pair(suite, name, report, base, head);
        assert_cfg(
            suite,
            name,
            report,
            &[delta_path],
            "error",
            "review required",
        );
        assert_sup_blocked(suite, name, report);
        assert_ruff_completed(suite, name, report, RUFF_VERSION, 0, SAMPLE);
        suite.check(
            &format!("{name}-no-native-findings"),
            findings_by_rule(report, "F401").is_empty()
                && findings_by_rule(report, "RUF100").is_empty(),
            &format!(
                "the bare suppression must leave no native finding; got {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn expect_approved(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    paths: &[&str],
    expected_exit: i32,
    sup_blocked: bool,
) -> Result<(), String> {
    let record = review_record(base, head, paths, "approved");
    let (exit, report) =
        check_protected_at(suite, services, repo, name, base, head, &[], Some(&record))?;
    if let Some(report) = &report {
        suite.expect_exit(&format!("{name}-exit"), exit, expected_exit, "");
        assert_pair(suite, name, report, base, head);
        assert_cfg(suite, name, report, paths, "advisory", "review approved");
        if sup_blocked {
            assert_sup_blocked(suite, name, report);
        } else {
            assert_no_sup(suite, name, report);
        }
        assert_ruff_completed(suite, name, report, RUFF_VERSION, 0, SAMPLE);
    }
    Ok(())
}

/// Cases over a second base pinned to the real counter-proof Ruff
/// with a divergent pin-rule catalog version, and over a SHA-256
/// fixture repository matching the hosted checkout format.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pin_and_format_cases(
    suite: &mut Suite,
    services: &Services,
    prod_lock: &[u8],
    green_sample: &[u8],
    workflow_edited: &str,
) -> Result<(), String> {
    // Second base pinned to the real counter-proof Ruff, with a
    // pin-rule catalog version the embedded catalog cannot match.
    // Its head bumps the pin back to the production lock.
    // -------------------------------------------------------------
    let wrong_ver = wrong_version(services)?;
    suite.check(
        "b2-pin-differs-from-embedded",
        wrong_ver != RUFF_VERSION,
        &format!("counter-proof version {wrong_ver} must differ from embedded {RUFF_VERSION}"),
    );
    let b2_repo = GitRepo::create_with_object_format(
        &services.git_exe,
        &services.scratch_root,
        "protected-pin-b2",
        "sha1",
    )?;
    let b2_lock = format!("ruff = \"{wrong_ver}\"\n");
    write_base(services, &b2_repo, b2_lock.as_bytes(), Some(99))?;
    let b2_base = b2_repo.commit_all("second fixture base")?;
    let b2_head = head_with(&b2_repo, &b2_base, "pin bump to embedded", |repo| {
        repo.write(RUFF_LOCK, prod_lock)?;
        repo.write(SAMPLE, green_sample)?;
        Ok(())
    })?;

    let wrong_path = wrong_first_path(services)?;
    let wrong_overrides: Vec<(&str, OsString)> = vec![("PATH", wrong_path)];
    let (exit, report) = check_protected_at(
        suite,
        services,
        &b2_repo,
        "b2-pin-under-own-ruff",
        &b2_base,
        &b2_head,
        &wrong_overrides,
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("b2-pin-under-own-ruff-exit", exit, 1, "");
        assert_pair(suite, "b2-pin-under-own-ruff", report, &b2_base, &b2_head);
        assert_cfg(
            suite,
            "b2-pin-under-own-ruff",
            report,
            &[RUFF_LOCK],
            "error",
            "review required",
        );
        assert_no_sup(suite, "b2-pin-under-own-ruff", report);
        assert_ruff_completed(
            suite,
            "b2-pin-under-own-ruff",
            report,
            &wrong_ver,
            0,
            SAMPLE,
        );
        suite.check(
            "b2-pin-catalog-version",
            counter_row(report, "CFG-002")
                .and_then(|row| row.get("rule_version"))
                .and_then(Value::as_str)
                == Some("99"),
            &format!(
                "expected the base CFG-002 rule_version 99; counters: {}",
                report.get("counters").cloned().unwrap_or(Value::Null)
            ),
        );
        expect_counter(suite, "b2-pin-cfg-counters", report, "CFG-002", (1, 1, 0));
    }

    // The same pair under the production Ruff: the base pin is
    // expected, the mismatch is incomplete, and the protected
    // drift is still reported beside it.
    let (exit, report) = check_protected_at(
        suite,
        services,
        &b2_repo,
        "b2-pin-mismatch",
        &b2_base,
        &b2_head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("b2-pin-mismatch-exit", exit, 2, "");
        assert_pair(suite, "b2-pin-mismatch", report, &b2_base, &b2_head);
        assert_cfg(
            suite,
            "b2-pin-mismatch",
            report,
            &[RUFF_LOCK],
            "error",
            "review required",
        );
        let run = run_by_tool(report, "ruff");
        suite.check(
            "b2-pin-mismatch-run",
            run.is_some_and(|run| {
                run.get("required").and_then(Value::as_bool) == Some(true)
                    && run.get("status").and_then(Value::as_str) == Some("version_mismatch")
                    && run.get("native_exit").is_none_or(|value| value.is_null())
            }),
            &format!(
                "expected a required version_mismatch Ruff run with no native exit; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
        let pin_findings = findings_by_rule(report, "CFG-002");
        suite.check(
            "b2-pin-mismatch-finding",
            pin_findings.iter().any(|finding| {
                finding.get("severity").and_then(Value::as_str) == Some("error")
                    && finding
                        .get("message")
                        .and_then(Value::as_str)
                        .is_some_and(|message| {
                            message.contains(&format!("expected pinned version {wrong_ver}"))
                                && message.contains(&format!("observed {RUFF_VERSION}"))
                        })
            }),
            &format!(
                "expected a CFG-002 finding naming expected {wrong_ver} and observed \
                 {RUFF_VERSION}; findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        suite.check(
            "b2-pin-mismatch-catalog-version",
            counter_row(report, "CFG-002")
                .and_then(|row| row.get("rule_version"))
                .and_then(Value::as_str)
                == Some("99"),
            &format!(
                "expected the base CFG-002 rule_version 99; counters: {}",
                report.get("counters").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // -------------------------------------------------------------
    // SHA-256 fixture repository, matching the hosted checkout
    // format: full 64-hex OIDs pass through untruncated.
    // -------------------------------------------------------------
    let repo256 = GitRepo::create_with_object_format(
        &services.git_exe,
        &services.scratch_root,
        "protected-sha256",
        "sha256",
    )?;
    write_base(services, &repo256, prod_lock, None)?;
    let base256 = repo256.commit_all("sha256 fixture base")?;
    suite.check(
        "sha256-base-oid-length",
        base256.len() == 64,
        &format!("expected a 64-hex SHA-256 base OID, got {base256:?}"),
    );

    let workflow256 = head_with(&repo256, &base256, "sha256 workflow drift", |repo| {
        repo.write(WORKFLOW, workflow_edited.as_bytes())?;
        repo.write(SAMPLE, green_sample)?;
        Ok(())
    })?;
    expect_red_delta(
        suite,
        services,
        &repo256,
        "sha256-workflow-drift",
        &base256,
        &workflow256,
        &[WORKFLOW],
        SAMPLE,
    )?;

    expect_approved(
        suite,
        services,
        &repo256,
        "sha256-approved",
        &base256,
        &workflow256,
        &[WORKFLOW],
        0,
        false,
    )?;

    let green256 = head_with(&repo256, &base256, "sha256 green neighbor", |repo| {
        repo.write(SAMPLE, green_sample)?;
        repo.write("notes/read me.txt", b"fixture note\n")?;
        Ok(())
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo256,
        "sha256-green",
        &base256,
        &green256,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("sha256-green-exit", exit, 0, "");
        assert_pair(suite, "sha256-green", report, &base256, &green256);
        assert_no_cfg(suite, "sha256-green", report);
        assert_no_sup(suite, "sha256-green", report);
        assert_ruff_completed(suite, "sha256-green", report, RUFF_VERSION, 0, SAMPLE);
    }

    let missing_sha256 = "1".repeat(64);
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo256,
        "sha256-unresolvable-base",
        &missing_sha256,
        &workflow256,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("sha256-unresolvable-base-exit", exit, 2, "");
        suite.check(
            "sha256-unresolvable-base-reason",
            report
                .get("reason")
                .and_then(Value::as_str)
                .is_some_and(|reason| {
                    reason.contains("cannot resolve base commit")
                        && reason.contains(&missing_sha256)
                }),
            &format!(
                "expected the cannot-resolve-base reason naming {missing_sha256}; got {}",
                report.get("reason").cloned().unwrap_or(Value::Null)
            ),
        );
    }
    Ok(())
}
