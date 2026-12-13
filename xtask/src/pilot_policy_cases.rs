//! Cases for the pilot-policy gate: the exact five-record
//! default-profile catalog and its generated docs, exception-grant data at a
//! caller-chosen snapshot, the pinned-Ruff invocation boundary,
//! and the advisory file-budget ratchet -- all through the real
//! binary over real fixture commits.
//!
//! Each case asserts the exact exit code it expects, including
//! expected negative exits 1 and 2, plus the JSON evidence:
//! findings by rule and severity, required and optional runs,
//! diagnostics, fixture replay receipts, and per-rule counters.
//! A tracked fixture that cannot be read or committed, or a child
//! that cannot be spawned, is infrastructure (the caller returns
//! `Err` and the suite exits 2); a child that runs but returns an
//! unexpected exit or payload is evidence (the suite exits 1).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use swe_adapter::ruff::{RUFF_RULES, RUFF_VERSION};

use crate::docs;
use crate::pilot_policy::{ruff_less_path, wrong_first_path, wrong_version};
use crate::release_support::{
    CmdOut, GitRepo, Services, Suite, base_command, copy_tree, diag_codes, expect_counter,
    findings_by_rule, has_error_diag, parse_json, read_tracked, run_aw, run_by_tool,
    snapshot_rules,
};

pub(crate) const ACTIVE_IDS: [&str; 5] = ["CFG-002", "DEP-004", "SCP-001", "SUP-001", "SUP-002"];
pub(crate) const ALL_IDS: [&str; 15] = [
    "CFG-002", "DEP-001", "DEP-002", "DEP-004", "DOC-005", "HYG-001", "HYG-002", "HYG-004",
    "SCP-001", "SCP-002", "SCP-004", "SUP-001", "SUP-002", "SUP-003", "TST-006",
];
pub(crate) const SAMPLE: &str = "sample.py";

pub(crate) fn tracked(services: &Services, rel: &str) -> Result<Vec<u8>, String> {
    read_tracked(&services.root, rel)
}

pub(crate) fn budget_lines(services: &Services, side: &str) -> Result<usize, String> {
    let bytes = tracked(services, &format!("fixtures/DEP-004/{side}/budget.lines"))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("fixtures/DEP-004/{side}/budget.lines is not UTF-8"))?;
    text.trim()
        .parse::<usize>()
        .map_err(|err| format!("fixtures/DEP-004/{side}/budget.lines is not a count: {err}"))
}

pub(crate) fn materialize(lines: usize) -> Vec<u8> {
    "budget row\n".repeat(lines).into_bytes()
}

pub(crate) fn doctor_at(
    services: &Services,
    catalog: &Path,
    cwd: &Path,
    extra: &[&str],
    overrides: &[(&str, OsString)],
) -> Result<CmdOut, String> {
    let mut args: Vec<String> = vec![
        "doctor".to_string(),
        "--catalog".to_string(),
        catalog.to_string_lossy().into_owned(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    args.push("--json".to_string());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_aw(services, cwd, &refs, overrides)
}

pub(crate) fn doctor_outcome(
    suite: &mut Suite,
    name: &str,
    out: &CmdOut,
    expected_exit: i32,
) -> Option<Value> {
    suite.expect_exit(
        &format!("{name}-exit"),
        out.exit,
        expected_exit,
        &out.combined(),
    );
    parse_json(suite, name, &out.stdout)
}

pub(crate) fn check_at(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    overrides: &[(&str, OsString)],
) -> Result<(i32, Option<Value>), String> {
    let args = ["check", "--changed", base, "--head", head, "--json"];
    let out = run_aw(services, &repo.root, &args, overrides)?;
    let report = parse_json(suite, name, &out.stdout);
    if let Some(report) = &report {
        suite.check(
            &format!("{name}-verdict"),
            report.get("verdict").and_then(Value::as_i64) == Some(i64::from(out.exit))
                && report.get("base").and_then(Value::as_str) == Some(base)
                && report.get("head").and_then(Value::as_str) == Some(head),
            &format!(
                "expected verdict/base/head to match exit {}/{base}/{head}; got {}",
                out.exit,
                report.get("verdict").cloned().unwrap_or(Value::Null)
            ),
        );
    }
    Ok((out.exit, report))
}

pub(crate) fn assert_ruff(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    status: &str,
    native_exit: Option<i64>,
) {
    let run = run_by_tool(report, "ruff");
    let expected_rules: Vec<Value> = RUFF_RULES
        .iter()
        .map(|rule| Value::String(rule.to_string()))
        .collect();
    let ok = run.is_some_and(|run| {
        run.get("required").and_then(Value::as_bool) == Some(true)
            && run.get("status").and_then(Value::as_str) == Some(status)
            && run.get("rules") == Some(&Value::Array(expected_rules.clone()))
            && run
                .get("targets")
                .and_then(Value::as_array)
                .is_some_and(|targets| {
                    targets.iter().any(|t| {
                        t.as_str() == Some(SAMPLE)
                            || t.as_str().is_some_and(|t| t.ends_with("/sample.py"))
                    })
                })
            && match native_exit {
                Some(exit) => run.get("native_exit").and_then(Value::as_i64) == Some(exit),
                None => run.get("native_exit").is_none_or(|value| value.is_null()),
            }
    });
    suite.check(
        name,
        ok,
        &format!(
            "expected required ruff run status={status} native_exit={native_exit:?}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

pub(crate) fn assert_budget_run(suite: &mut Suite, name: &str, report: &Value) {
    let run = run_by_tool(report, "file-budget");
    let ok = run.is_some_and(|run| {
        run.get("required").and_then(Value::as_bool) == Some(false)
            && run.get("status").and_then(Value::as_str) == Some("completed")
            && run.get("rules") == Some(&json!(["DEP-004"]))
    });
    suite.check(
        name,
        ok,
        &format!(
            "expected optional completed file-budget run; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert the required Ruff run stopped before any native exit:
/// an observed version mismatch or a missing tool.
pub(crate) fn assert_ruff_incomplete(suite: &mut Suite, name: &str, report: &Value, status: &str) {
    assert_ruff(suite, name, report, status, None);
}

fn diag_at(outcome: &Value, code: &str, path: &str) -> bool {
    outcome
        .get("diagnostics")
        .and_then(Value::as_array)
        .is_some_and(|diags| {
            diags.iter().any(|diag| {
                diag.get("code").and_then(Value::as_str) == Some(code)
                    && diag.get("path").and_then(Value::as_str) == Some(path)
            })
        })
}

pub(crate) fn fresh_catalog(services: &Services, name: &str) -> Result<PathBuf, String> {
    let dest = services.scratch_root.join("catalogs").join(name);
    copy_tree(&services.root.join("rules"), &dest.join("rules"))?;
    copy_tree(&services.root.join("fixtures"), &dest.join("fixtures"))?;
    Ok(dest)
}

pub(crate) fn rule_text(catalog: &Path, rule: &str) -> Result<String, String> {
    let path = catalog.join("rules").join(format!("{rule}.toml"));
    fs::read_to_string(&path).map_err(|err| format!("could not read {}: {err}", path.display()))
}

pub(crate) fn write_rule(catalog: &Path, rule: &str, text: &str) -> Result<(), String> {
    let path = catalog.join("rules").join(format!("{rule}.toml"));
    fs::write(&path, text).map_err(|err| format!("could not write {}: {err}", path.display()))
}

pub(crate) fn mutate(
    text: &str,
    needle: &str,
    replacement: &str,
    what: &str,
) -> Result<String, String> {
    if !text.contains(needle) {
        return Err(format!(
            "fixture shape changed: {what} needle {needle:?} not found"
        ));
    }
    Ok(text.replacen(needle, replacement, 1))
}

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let rules_before = match snapshot_rules(&services.root.join("rules")) {
        Ok(snapshot) => Some(snapshot),
        Err(err) => {
            suite.check("checkout-rules-snapshot", false, &err);
            None
        }
    };
    let docs_before = fs::read(docs::target_path(&services.root)).ok();

    crate::pilot_policy::catalog_and_docs(suite, services)?;
    crate::pilot_policy::doctor_shipped(suite, services)?;
    grant_cases(suite, services)?;
    pin_cases(suite, services)?;
    crate::pilot_policy::budget_cases(suite, services)?;
    crate::pilot_policy::doctor_mutations(suite, services)?;

    if let Some(before) = &rules_before {
        match snapshot_rules(&services.root.join("rules")) {
            Ok(after) => suite.check(
                "checkout-rules-unchanged",
                &after == before,
                "the gate modified the checkout rules it was given",
            ),
            Err(err) => suite.check("checkout-rules-unchanged", false, &err),
        }
    }
    if let Some(before) = &docs_before {
        match fs::read(docs::target_path(&services.root)) {
            Ok(after) => suite.check(
                "checkout-docs-unchanged",
                &after == before,
                "the gate modified the generated docs it was given",
            ),
            Err(err) => suite.check("checkout-docs-unchanged", false, &err.to_string()),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Exception grants: shape, reference, and expiry as data only.

fn doctor_grants(
    services: &Services,
    repo: &GitRepo,
    snapshot_ref: &str,
) -> Result<CmdOut, String> {
    doctor_at(
        services,
        &services.root,
        &repo.root,
        &[
            "--exceptions",
            ".swe/exceptions.toml",
            "--exceptions-ref",
            snapshot_ref,
        ],
        &[],
    )
}

fn grant_case(suite: &mut Suite, name: &str, out: &CmdOut, expected_exit: i32) -> Option<Value> {
    doctor_outcome(suite, name, out, expected_exit)
}

fn grant_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "policy-grants")?;
    repo.write(
        "src/sample.py",
        &tracked(services, "fixtures/SUP-002/base/src/sample.py")?,
    )?;
    repo.write(
        "reviews/ref.md",
        &tracked(services, "fixtures/SUP-002/base/reviews/ref.md")?,
    )?;
    let base = repo.commit_all("grant base")?;

    // Tracked green grant data, judged at its committed snapshot
    // even after the worktree copy is dirtied: valid data earns
    // only the data-valid note, never a disposition.
    repo.write(
        ".swe/exceptions.toml",
        &tracked(services, "fixtures/SUP-002/green/.swe/exceptions.toml")?,
    )?;
    let green_ref = repo.commit_all("grant green")?;
    repo.write(".swe/exceptions.toml", b"garbage = [\n")?;
    let out = doctor_grants(services, &repo, &green_ref)?;
    if let Some(outcome) = grant_case(suite, "grant-green", &out, 0) {
        let codes = diag_codes(&outcome);
        suite.check(
            "grant-green-data-valid",
            codes.contains("grant-data-valid")
                && !codes.contains("invalid-grant-shape")
                && !codes.contains("invalid-grant-reference")
                && !codes.contains("stale-grant")
                && !has_error_diag(&outcome),
            &format!("diagnostics: {codes:?}"),
        );
        let valid_note = outcome
            .get("diagnostics")
            .and_then(Value::as_array)
            .is_some_and(|diags| {
                diags.iter().any(|diag| {
                    diag.get("code").and_then(Value::as_str) == Some("grant-data-valid")
                        && diag
                            .get("message")
                            .and_then(Value::as_str)
                            .is_some_and(|message| message.contains("not a disposition"))
                })
            });
        suite.check(
            "grant-green-not-disposition",
            valid_note,
            "the valid-grant note must say it is not a disposition",
        );
    }

    // Tracked red grant: missing approval is a shape error.
    repo.reset_hard(&base)?;
    repo.write(
        ".swe/exceptions.toml",
        &tracked(services, "fixtures/SUP-002/red/.swe/exceptions.toml")?,
    )?;
    let red_ref = repo.commit_all("grant red")?;
    let out = doctor_grants(services, &repo, &red_ref)?;
    if let Some(outcome) = grant_case(suite, "grant-red", &out, 1) {
        suite.check(
            "grant-red-shape",
            diag_codes(&outcome).contains("invalid-grant-shape")
                && !diag_codes(&outcome).contains("grant-data-valid"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }

    // One file, many independent problems: a shape error, a bad
    // reference, and a stale record never mask each other, and a
    // valid record in the same file still earns its note.
    repo.reset_hard(&base)?;
    let grant = |rule: &str, target: &str, expiry: &str, approval: &str| {
        format!(
            "[[grants]]\nrule = \"{rule}\"\ntarget = \"{target}\"\nrationale = \"r\"\n\
             expiry = \"{expiry}\"\napproval = \"{approval}\"\n"
        )
    };
    // grants[0..10] in order: missing approval (0, shape), empty
    // target (1, shape), wrong-typed expiry (2, shape), nonexistent
    // day (3, shape), unknown rule (4), expired (5), dead approval
    // (6), target outside scope (7), missing target (8), traversal
    // target (9), and fully valid data (10).
    let mut records = vec![
        String::new(),
        grant("SUP-001", "", "2099-12-31", "reviews/ref.md"),
        String::new(),
        grant("SUP-001", "src/sample.py", "2099-02-30", "reviews/ref.md"),
        grant("NOPE-9", "src/sample.py", "2099-12-31", "reviews/ref.md"),
        grant("SUP-001", "src/sample.py", "2000-01-01", "reviews/ref.md"),
        grant(
            "SUP-001",
            "src/sample.py",
            "2099-12-31",
            "reviews/missing.md",
        ),
        grant("SUP-001", "reviews/ref.md", "2099-12-31", "reviews/ref.md"),
        grant("SUP-001", "src/nope.py", "2099-12-31", "reviews/ref.md"),
        grant(
            "SUP-001",
            "../src/sample.py",
            "2099-12-31",
            "reviews/ref.md",
        ),
        grant("SUP-001", "src/sample.py", "2099-12-31", "reviews/ref.md"),
    ];
    records[0].push_str(
        "[[grants]]\nrule = \"SUP-001\"\ntarget = \"src/sample.py\"\nrationale = \"r\"\n\
         expiry = \"2099-12-31\"\n",
    );
    records[2].push_str(
        "[[grants]]\nrule = \"SUP-001\"\ntarget = \"src/sample.py\"\nrationale = \"r\"\n\
         expiry = 2099\napproval = \"reviews/ref.md\"\n",
    );
    let multi = records.concat();
    repo.write(".swe/exceptions.toml", multi.as_bytes())?;
    let multi_ref = repo.commit_all("grant matrix")?;
    let out = doctor_grants(services, &repo, &multi_ref)?;
    if let Some(outcome) = grant_case(suite, "grant-matrix", &out, 1) {
        let codes = diag_codes(&outcome);
        suite.check(
            "grant-matrix-codes",
            codes.contains("invalid-grant-shape")
                && codes.contains("invalid-grant-reference")
                && codes.contains("stale-grant")
                && codes.contains("grant-data-valid"),
            &format!("diagnostics: {codes:?}"),
        );
        for (code, path) in [
            ("invalid-grant-shape", "grants[0].approval"),
            ("invalid-grant-shape", "grants[1].target"),
            ("invalid-grant-shape", "grants[2].expiry"),
            ("invalid-grant-shape", "grants[3].expiry"),
            ("invalid-grant-reference", "grants[4].rule"),
            ("stale-grant", "grants[5].expiry"),
            ("invalid-grant-reference", "grants[6].approval"),
            ("invalid-grant-reference", "grants[7].target"),
            ("stale-grant", "grants[8].target"),
            ("invalid-grant-reference", "grants[9].target"),
            ("grant-data-valid", "grants[10]"),
        ] {
            suite.check(
                &format!("grant-matrix-{path}"),
                diag_at(&outcome, code, path),
                &format!(
                    "expected {code} at {path}; diagnostics: {}",
                    outcome.get("diagnostics").cloned().unwrap_or(Value::Null)
                ),
            );
        }
    }

    // An unresolvable snapshot ref is incomplete (2); a lone
    // --exceptions flag is usage-level incomplete (2) as well.
    repo.reset_hard(&base)?;
    let out = doctor_grants(services, &repo, "no-such-ref")?;
    if let Some(outcome) = grant_case(suite, "grant-unresolved-ref", &out, 2) {
        suite.check(
            "grant-unresolved-ref-diagnostic",
            diag_codes(&outcome).contains("unresolved-exceptions-snapshot"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }
    let lone = doctor_at(
        services,
        &services.root,
        &repo.root,
        &["--exceptions", ".swe/exceptions.toml"],
        &[],
    )?;
    suite.expect_exit("grant-lone-flag-exit", lone.exit, 2, &lone.combined());

    // `check` never reads the grant: with a complete grant
    // committed at the candidate head, a bare suppression still
    // blocks, no counter gains a disposition, and the report
    // carries no grant-data note.
    repo.reset_hard(&base)?;
    repo.write("src/sample.py", b"import os  # noqa\nVALUE = 2\n")?;
    repo.write(
        ".swe/exceptions.toml",
        &tracked(services, "fixtures/SUP-002/green/.swe/exceptions.toml")?,
    )?;
    let candidate = repo.commit_all("candidate with grant and bare suppression")?;
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "grant-check-ignores-grant",
        &base,
        &candidate,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("grant-check-ignores-grant-exit", exit, 1, "");
        let sup = findings_by_rule(report, "SUP-001");
        suite.check(
            "grant-check-still-blocks",
            sup.len() == 1
                && sup[0].get("path").and_then(Value::as_str) == Some("src/sample.py")
                && findings_by_rule(report, "CFG-002").is_empty()
                && findings_by_rule(report, "DEP-004").is_empty(),
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_ruff(suite, "grant-check-ruff-run", report, "completed", Some(0));
        assert_budget_run(suite, "grant-check-budget-run", report);
        expect_counter(
            suite,
            "grant-check-sup-counters",
            report,
            "SUP-001",
            (1, 1, 1),
        );
        expect_counter(
            suite,
            "grant-check-cfg-counters",
            report,
            "CFG-002",
            (1, 1, 0),
        );
        expect_counter(
            suite,
            "grant-check-dep-counters",
            report,
            "DEP-004",
            (1, 1, 0),
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Pinned Ruff invocation: completed proof, wrong-first, missing.

fn pin_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let observed_wrong = wrong_version(services)?;
    let wrong_path = wrong_first_path(services)?;
    let wrong_overrides: Vec<(&str, OsString)> = vec![("PATH", wrong_path)];

    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "policy-pin")?;
    repo.write(
        SAMPLE,
        &tracked(services, "fixtures/CFG-002/base/sample.py")?,
    )?;
    let base = repo.commit_all("pin base")?;

    repo.reset_hard(&base)?;
    repo.write(
        SAMPLE,
        &tracked(services, "fixtures/CFG-002/green/sample.py")?,
    )?;
    let green = repo.commit_all("pin green")?;

    // Clean diff: pinned Ruff first on PATH completes and proves
    // the invocation with native exit, controls, and counters.
    let (exit, report) = check_at(suite, services, &repo, "pin-clean", &base, &green, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("pin-clean-exit", exit, 0, "");
        suite.check(
            "pin-clean-no-findings",
            report
                .get("findings")
                .and_then(Value::as_array)
                .is_some_and(|findings| findings.is_empty()),
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_ruff(suite, "pin-clean-ruff-run", report, "completed", Some(0));
        let ruff_run = run_by_tool(report, "ruff");
        suite.check(
            "pin-clean-version",
            ruff_run
                .and_then(|run| run.get("version"))
                .and_then(Value::as_str)
                == Some(RUFF_VERSION),
            &format!("ruff run: {:?}", ruff_run.cloned().unwrap_or(Value::Null)),
        );
        assert_budget_run(suite, "pin-clean-budget-run", report);
        expect_counter(
            suite,
            "pin-clean-cfg-counters",
            report,
            "CFG-002",
            (1, 1, 0),
        );
        expect_counter(
            suite,
            "pin-clean-sup-counters",
            report,
            "SUP-001",
            (1, 1, 0),
        );
        expect_counter(
            suite,
            "pin-clean-dep-counters",
            report,
            "DEP-004",
            (1, 1, 0),
        );
    }

    // Unused import: the direct native invocation on the same
    // head bytes is the oracle for exit, code, path, and line.
    repo.reset_hard(&base)?;
    repo.write(SAMPLE, b"import os\nVALUE = 22\n")?;
    let f401 = repo.commit_all("pin f401")?;
    let (exit, report) = check_at(suite, services, &repo, "pin-f401", &base, &f401, &[])?;
    let native = base_command(&services.pinned_ruff_exe)
        .current_dir(&repo.root)
        .args([
            "check",
            "--isolated",
            "--no-cache",
            "--target-version",
            "py310",
            "--select",
            "F401,RUF100",
            "--output-format",
            "json",
            "--",
            SAMPLE,
        ])
        .output()
        .map_err(|err| format!("could not start pinned Ruff oracle: {err}"))?;
    let native_exit = native.status.code().unwrap_or(-1);
    let native_diags: Option<Value> = serde_json::from_slice(&native.stdout).ok();
    if let Some(report) = &report {
        suite.expect_exit("pin-f401-exit", exit, 1, "");
        assert_ruff(suite, "pin-f401-ruff-run", report, "completed", Some(1));
        let f401_findings = findings_by_rule(report, "F401");
        let oracle_one = native_diags.as_ref().is_some_and(|diags| {
            diags.as_array().is_some_and(|diags| {
                diags.len() == 1
                    && diags[0].get("code").and_then(Value::as_str) == Some("F401")
                    && diags[0]
                        .get("location")
                        .and_then(|loc| loc.get("row"))
                        .and_then(Value::as_u64)
                        == Some(1)
            })
        });
        suite.check(
            "pin-f401-native-oracle",
            native_exit == 1
                && oracle_one
                && f401_findings.len() == 1
                && f401_findings[0].get("path").and_then(Value::as_str) == Some(SAMPLE)
                && f401_findings[0].get("line").and_then(Value::as_u64) == Some(1)
                && findings_by_rule(report, "CFG-002").is_empty(),
            &format!(
                "native exit {native_exit}, diags: {}; report findings: {}",
                native_diags.clone().unwrap_or(Value::Null),
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        expect_counter(suite, "pin-f401-cfg-counters", report, "CFG-002", (1, 1, 0));
    }

    // Wrong Ruff first, pinned Ruff later: observed mismatch,
    // required run incomplete, no native exit, no fallback, and
    // the pin counters record the fired evaluation.
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "pin-wrong-first",
        &base,
        &green,
        &wrong_overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("pin-wrong-first-exit", exit, 2, "");
        assert_ruff_incomplete(
            suite,
            "pin-wrong-first-ruff-run",
            report,
            "version_mismatch",
        );
        let cfg = findings_by_rule(report, "CFG-002");
        let message_ok = cfg.len() == 1
            && cfg[0]
                .get("message")
                .and_then(Value::as_str)
                .is_some_and(|message| {
                    message.contains(RUFF_VERSION) && message.contains(&observed_wrong)
                })
            && cfg[0].get("severity").and_then(Value::as_str) == Some("error");
        suite.check(
            "pin-wrong-first-finding",
            message_ok
                && findings_by_rule(report, "F401").is_empty()
                && findings_by_rule(report, "RUF100").is_empty(),
            &format!(
                "expected one CFG-002 mismatch naming {RUFF_VERSION} and {observed_wrong}; \
                 findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        let run = run_by_tool(report, "ruff");
        suite.check(
            "pin-wrong-first-observed-version",
            run.and_then(|run| run.get("version"))
                .and_then(Value::as_str)
                == Some(observed_wrong.as_str()),
            &format!("ruff run: {:?}", run.cloned().unwrap_or(Value::Null)),
        );
        expect_counter(
            suite,
            "pin-wrong-first-cfg-counters",
            report,
            "CFG-002",
            (1, 1, 1),
        );
        assert_budget_run(suite, "pin-wrong-first-budget-run", report);
    }

    // Wrong pin plus a broad suppression: incomplete outranks
    // the blocker, and both signals stay visible.
    repo.reset_hard(&base)?;
    repo.write(SAMPLE, b"import os  # noqa\nVALUE = 22\n")?;
    let sup = repo.commit_all("pin wrong plus suppression")?;
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "pin-wrong-plus-sup",
        &base,
        &sup,
        &wrong_overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("pin-wrong-plus-sup-exit", exit, 2, "");
        suite.check(
            "pin-wrong-plus-sup-findings",
            findings_by_rule(report, "SUP-001").len() == 1
                && findings_by_rule(report, "CFG-002").len() == 1,
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_ruff_incomplete(
            suite,
            "pin-wrong-plus-sup-ruff-run",
            report,
            "version_mismatch",
        );
        expect_counter(
            suite,
            "pin-wrong-plus-sup-sup-counters",
            report,
            "SUP-001",
            (1, 1, 1),
        );
        expect_counter(
            suite,
            "pin-wrong-plus-sup-cfg-counters",
            report,
            "CFG-002",
            (1, 1, 1),
        );
    }

    // No Ruff anywhere on PATH (Git kept): missing tool, never a
    // claimed mismatch, and the pin predicate never executed.
    let stripped = ruff_less_path()?;
    let missing_overrides: Vec<(&str, OsString)> = vec![("PATH", stripped)];
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "pin-missing-tool",
        &base,
        &green,
        &missing_overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("pin-missing-tool-exit", exit, 2, "");
        assert_ruff_incomplete(suite, "pin-missing-tool-ruff-run", report, "missing_tool");
        let run = run_by_tool(report, "ruff");
        suite.check(
            "pin-missing-tool-no-version",
            run.is_some_and(|run| {
                run.get("version").is_none_or(|value| value.is_null())
                    && run
                        .get("reason")
                        .and_then(Value::as_str)
                        .is_some_and(|reason| reason.contains("Ruff"))
            }) && findings_by_rule(report, "CFG-002").is_empty(),
            &format!("ruff run: {:?}", run.cloned().unwrap_or(Value::Null)),
        );
        expect_counter(
            suite,
            "pin-missing-tool-cfg-counters",
            report,
            "CFG-002",
            (1, 0, 0),
        );
    }

    // The same clean diff is green again once PATH is restored.
    let (exit, report) = check_at(suite, services, &repo, "pin-restored", &base, &green, &[])?;
    if let Some(_report) = &report {
        suite.expect_exit("pin-restored-exit", exit, 0, "");
    }
    Ok(())
}
