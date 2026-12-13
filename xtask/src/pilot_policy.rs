//! Pilot-policy gate suite.
//!
//! Builds `aw-swe` from this checkout, builds real Git fixture
//! repositories from the tracked rule fixtures, and runs the real
//! binary over the grant-data, Ruff-pin, and file-budget cases.
//! Every case asserts its exit code plus the JSON evidence
//! (findings, runs, diagnostics, replays, counters), not just an
//! exit status. The shipped catalog must hold exactly the fifteen
//! active records (the five default-profile records, the three Python
//! floor records, the edge-policy record, the four change-hygiene
//! records, the schema-description record, and the use-case seam
//! record) and the generated rule docs must byte-match a fresh render.
//!
//! Exit codes: 0 when every assertion matched, 1 when evidence
//! mismatched (a wrong consumer exit or payload, a drifted
//! generated docs file, a mutated fixture that no longer proves
//! its rule), 2 when a case could not be built or run at all
//! (missing Git or pinned Ruff, an unset or invalid
//! `AW_SWE_TEST_WRONG_RUFF`, a failed build or spawn, or a fixture
//! that cannot be committed). A CLI case that exits with its
//! expected code -- including expected negative exits 1 and 2 --
//! never fails the suite by itself. This suite calls only its own
//! cases; it does not chain the older gates.

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use serde_json::Value;
use swe_registry::{Status, parse_record};

use crate::docs;
use crate::pilot_policy_cases::{
    ACTIVE_IDS, ALL_IDS, SAMPLE, assert_budget_run, assert_ruff, assert_ruff_incomplete,
    budget_lines, check_at, doctor_at, doctor_outcome, fresh_catalog, materialize, mutate,
    rule_text, tracked, write_rule,
};
use crate::release_support::{
    GitRepo, ScratchGuard, Services, Suite, base_command, build_aw_swe, checked_tools, diag_codes,
    expect_counter, findings_by_rule, has_error_diag, replay_pattern, services_for, snapshot_rules,
    unique_scratch_root,
};

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "pilot-policy: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("pilot-policy: FAILED {failure}");
            }
            eprintln!(
                "pilot-policy: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("pilot-policy: infrastructure failure: {err}");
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
    let scratch_root = unique_scratch_root("pilot-policy")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    run_prepared(&services)
}

/// Run the pilot-policy cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact, the
/// probed tools, and this suite's scratch namespace in `services`.
/// Failure classification is unchanged: `Err` is infrastructure,
/// a returned suite with failures is evidence mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    let mut suite = Suite::new("pilot-policy");
    crate::pilot_policy_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}
// ---------------------------------------------------------------------
// Exact active catalog and generated docs.

pub(crate) fn catalog_and_docs(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let expected_files: Vec<String> = ACTIVE_IDS.iter().map(|id| format!("{id}.toml")).collect();
    let all_files: Vec<String> = ALL_IDS.iter().map(|id| format!("{id}.toml")).collect();

    let embedded_names: Vec<String> = swe_registry::embedded_catalog()
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    let legacy_of = |names: &[String]| {
        names
            .iter()
            .filter(|name| ACTIVE_IDS.contains(&name.trim_end_matches(".toml")))
            .cloned()
            .collect::<Vec<String>>()
    };
    suite.check(
        "catalog-embedded-exact-five",
        legacy_of(&embedded_names) == expected_files,
        &format!("embedded catalog: {embedded_names:?}"),
    );
    suite.check(
        "catalog-embedded-exact-fifteen",
        embedded_names == all_files,
        &format!("embedded catalog: {embedded_names:?}"),
    );

    let mut on_disk: Vec<String> = Vec::new();
    let rules_dir = services.root.join("rules");
    match fs::read_dir(&rules_dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                if entry.path().extension().is_some_and(|ext| ext == "toml") {
                    on_disk.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        Err(err) => suite.failures.push(format!(
            "catalog-on-disk-exact-five: could not list {}: {err}",
            rules_dir.display()
        )),
    }
    on_disk.sort();
    suite.check(
        "catalog-on-disk-exact-five",
        legacy_of(&on_disk) == expected_files,
        &format!("rules on disk: {on_disk:?}"),
    );
    suite.check(
        "catalog-on-disk-exact-fifteen",
        on_disk == all_files,
        &format!("rules on disk: {on_disk:?}"),
    );

    // Every shipped record is active, parses without errors, and
    // matches its expected kind, verifier, and binding exactly.
    // Columns: id|kind|verifier|gate|required|severity.
    const EXPECTED: &str = "CFG-002|hard|native:ruff:pin|CI|true|error\n\
        DEP-001|hard|check:python/import-cycles|CI|true|error\n\
        DEP-002|hard|check:dependency/edge-policy|CI|true|error\n\
        DEP-004|advisory|check:file-budget/lines|fast|false|advisory\n\
        DOC-005|hard|check:schema/description|CI|true|error\n\
        HYG-001|hard|check:change/absolute-paths|CI|true|error\n\
        HYG-002|hard|native:gitleaks/secret-scan|CI|true|error\n\
        HYG-004|hard|check:change/tracked-paths|CI|true|error\n\
        SCP-001|hard|check:scope/paths|pre-commit|true|error\n\
        SCP-002|hard|check:commit-budget/lines|CI|true|error\n\
        SCP-004|hard|check:scope/seam|CI|true|error\n\
        SUP-001|hard|check:suppression/bare|pre-commit|true|error\n\
        SUP-002|protocol|check:exceptions/grant-data|doctor|false|warning\n\
        SUP-003|hard|native:ruff/stale-noqa|CI|true|error\n\
        TST-006|hard|check:python/stage-mapping|CI|true|error";
    let expected: Vec<(&str, &str, &str, &str, bool, &str)> = EXPECTED
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.split('|').collect();
            assert_eq!(fields.len(), 6, "expected row shape: {line}");
            (
                fields[0],
                fields[1],
                fields[2],
                fields[3],
                fields[4] == "true",
                fields[5],
            )
        })
        .collect();
    let mut active_ok = true;
    let mut detail = String::new();
    for (name, text) in swe_registry::embedded_catalog() {
        let parsed = parse_record(*name, text);
        match &parsed.record {
            Some(record) => {
                let row = expected.iter().find(|row| row.0 == record.id);
                let row_ok = row.is_some_and(|row| {
                    record.status == Status::Active
                        && record.kind.as_str() == row.1
                        && record.verifier == row.2
                        && record.binding.gate.as_deref() == Some(row.3)
                        && record.binding.required == row.4
                        && record.binding.severity == row.5
                });
                if !row_ok || parsed.has_errors() {
                    active_ok = false;
                    detail = format!(
                        "{name}: id={} status={:?} kind={} verifier={} binding={:?} errors={:?}",
                        record.id,
                        record.status,
                        record.kind.as_str(),
                        record.verifier,
                        record.binding,
                        parsed.diagnostics
                    );
                }
            }
            None => {
                active_ok = false;
                detail = format!("{name} did not parse: {:?}", parsed.diagnostics);
            }
        }
    }
    suite.check("catalog-all-active-exact-bindings", active_ok, &detail);

    // Generated docs byte-match a fresh render, are UTF-8/LF, and
    // name every active rule.
    let rendered = docs::render_catalog()?;
    let target = docs::target_path(&services.root);
    match docs::check_path(&target, &rendered) {
        Ok(true) => suite.check("docs-rules-byte-match", true, ""),
        Ok(false) => suite.check(
            "docs-rules-byte-match",
            false,
            &format!(
                "{} differs from a fresh render; regenerate with `cargo xtask docs rules`",
                target.display()
            ),
        ),
        Err(err) => suite.check("docs-rules-byte-match", false, &err),
    }
    let rendered_text = String::from_utf8(rendered.clone());
    let text_ok = rendered_text.as_ref().is_ok_and(|text| {
        !text.contains('\r')
            && !text.starts_with('\u{feff}')
            && ALL_IDS.iter().all(|id| text.contains(&format!("## {id}")))
            && expected
                .iter()
                .all(|row| text.contains(row.2) && text.contains(row.3))
    });
    suite.check(
        "docs-rules-render-shape",
        text_ok,
        "rendered docs are not UTF-8/LF or miss an active rule, verifier, or gate",
    );

    // A drifted copy is reported as drift and left byte-for-byte
    // alone: the check never self-heals the file it judges.
    let drift_path = services.scratch_root.join("policy-docs-drift.md");
    let expected_bytes = rendered.clone();
    let mut drifted = rendered;
    if drifted.is_empty() {
        return Err("rendered catalog is empty".to_string());
    }
    drifted[0] = if drifted[0] == b'#' { b'!' } else { b'#' };
    fs::write(&drift_path, &drifted)
        .map_err(|err| format!("could not write drifted docs copy: {err}"))?;
    match docs::check_path(&drift_path, &expected_bytes) {
        Ok(drift) => {
            suite.check(
                "docs-drift-reported",
                !drift,
                "drifted copy unexpectedly matched the fresh render",
            );
            let after = fs::read(&drift_path)
                .map_err(|err| format!("could not re-read drifted docs copy: {err}"))?;
            suite.check(
                "docs-drift-not-healed",
                after == drifted,
                "the drift check modified the file it was checking",
            );
        }
        Err(err) => suite.check("docs-drift-reported", false, &err),
    }
    Ok(())
}
// ---------------------------------------------------------------------
// File-budget ratchet: visible advisory, never a blocker.

pub(crate) fn budget_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let base_lines = budget_lines(services, "base")?;
    let red_lines = budget_lines(services, "red")?;
    let green_lines = budget_lines(services, "green")?;

    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "policy-budget")?;
    repo.write(
        SAMPLE,
        &tracked(services, "fixtures/DEP-004/base/sample.py")?,
    )?;
    repo.write("oversize.txt", &materialize(base_lines))?;
    repo.write("small.txt", &materialize(799))?;
    let base = repo.commit_all("budget base")?;

    let heads =
        |repo: &GitRepo, sample: &[u8], oversize: usize, message: &str| -> Result<String, String> {
            repo.reset_hard(&base)?;
            repo.write(SAMPLE, sample)?;
            repo.write("oversize.txt", &materialize(oversize))?;
            repo.commit_all(message)
        };

    // Red: 1501 -> 1502 stays a pass with a visible advisory.
    let red_sample = tracked(services, "fixtures/DEP-004/red/sample.py")?;
    let green_sample = tracked(services, "fixtures/DEP-004/green/sample.py")?;
    let red = heads(&repo, &red_sample, red_lines, "budget red")?;
    let (exit, report) = check_at(suite, services, &repo, "budget-red", &base, &red, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("budget-red-exit", exit, 0, "");
        let dep = findings_by_rule(report, "DEP-004");
        let evidence_ok = dep.len() == 1
            && dep[0].get("path").and_then(Value::as_str) == Some("oversize.txt")
            && dep[0].get("severity").and_then(Value::as_str) == Some("advisory")
            && dep[0]
                .get("message")
                .and_then(Value::as_str)
                .is_some_and(|message| {
                    message.contains(&base_lines.to_string())
                        && message.contains(&red_lines.to_string())
                        && message.contains("hard cap")
                });
        suite.check(
            "budget-red-advisory",
            evidence_ok,
            &format!(
                "expected one advisory DEP-004 on oversize.txt naming {base_lines} -> {red_lines}; findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_ruff(suite, "budget-red-ruff-run", report, "completed", Some(0));
        assert_budget_run(suite, "budget-red-budget-run", report);
        expect_counter(
            suite,
            "budget-red-dep-counters",
            report,
            "DEP-004",
            (1, 1, 1),
        );
        expect_counter(
            suite,
            "budget-red-cfg-counters",
            report,
            "CFG-002",
            (1, 1, 0),
        );
    }

    // Green: same count, no advisory. Shrinkage likewise.
    let green = heads(&repo, &green_sample, green_lines, "budget green")?;
    {
        let (name, head) = ("budget-green", &green);
        let (exit, report) = check_at(suite, services, &repo, name, &base, head, &[])?;
        if let Some(report) = &report {
            suite.expect_exit(&format!("{name}-exit"), exit, 0, "");
            suite.check(
                &format!("{name}-no-dep"),
                findings_by_rule(report, "DEP-004").is_empty(),
                &format!(
                    "findings: {}",
                    report.get("findings").cloned().unwrap_or(Value::Null)
                ),
            );
            expect_counter(
                suite,
                &format!("{name}-dep-counters"),
                report,
                "DEP-004",
                (1, 1, 0),
            );
            assert_budget_run(suite, &format!("{name}-budget-run"), report);
        }
    }
    let shrunk = heads(&repo, b"VALUE = 10\n", base_lines - 1, "budget shrink")?;
    let (exit, report) = check_at(suite, services, &repo, "budget-shrink", &base, &shrunk, &[])?;
    if let Some(report) = &report {
        suite.expect_exit("budget-shrink-exit", exit, 0, "");
        suite.check(
            "budget-shrink-no-dep",
            findings_by_rule(report, "DEP-004").is_empty(),
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // New-file boundary: 800 fires, 799 does not.
    for (name, lines, fires) in [
        ("budget-new800", 800usize, true),
        ("budget-new799", 799, false),
    ] {
        repo.reset_hard(&base)?;
        repo.write(SAMPLE, b"VALUE = 11\n")?;
        repo.write("notes.txt", &materialize(lines))?;
        let head = repo.commit_all(name)?;
        let (exit, report) = check_at(suite, services, &repo, name, &base, &head, &[])?;
        if let Some(report) = &report {
            suite.expect_exit(&format!("{name}-exit"), exit, 0, "");
            let dep = findings_by_rule(report, "DEP-004");
            let ok = dep.len() == usize::from(fires)
                && dep.iter().all(|finding| {
                    finding.get("path").and_then(Value::as_str) == Some("notes.txt")
                });
            suite.check(
                &format!("{name}-dep"),
                ok,
                &format!(
                    "expected DEP-004 fires={fires} on notes.txt; findings: {}",
                    report.get("findings").cloned().unwrap_or(Value::Null)
                ),
            );
            expect_counter(
                suite,
                &format!("{name}-dep-counters"),
                report,
                "DEP-004",
                (1, 1, u64::from(fires)),
            );
        }
    }

    // Existing file crossing the soft cap from below fires.
    repo.reset_hard(&base)?;
    repo.write(SAMPLE, b"VALUE = 12\n")?;
    repo.write("small.txt", &materialize(800))?;
    let crossing = repo.commit_all("budget crossing")?;
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "budget-crossing",
        &base,
        &crossing,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("budget-crossing-exit", exit, 0, "");
        let dep = findings_by_rule(report, "DEP-004");
        suite.check(
            "budget-crossing-dep",
            dep.len() == 1
                && dep[0].get("path").and_then(Value::as_str) == Some("small.txt")
                && dep[0].get("severity").and_then(Value::as_str) == Some("advisory"),
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // A rename without growth is measured against its source.
    repo.reset_hard(&base)?;
    repo.write(SAMPLE, b"VALUE = 13\n")?;
    repo.remove("oversize.txt")?;
    repo.write("renamed.txt", &materialize(base_lines))?;
    let renamed = repo.commit_all("budget rename")?;
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "budget-rename",
        &base,
        &renamed,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("budget-rename-exit", exit, 0, "");
        suite.check(
            "budget-rename-no-dep",
            findings_by_rule(report, "DEP-004").is_empty(),
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_budget_run(suite, "budget-rename-budget-run", report);
    }

    // Advisory plus a native blocker: exit 1, both visible.
    repo.reset_hard(&base)?;
    repo.write(SAMPLE, b"import os\nVALUE = 14\n")?;
    repo.write("oversize.txt", &materialize(red_lines))?;
    let f401 = repo.commit_all("budget plus f401")?;
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "budget-plus-f401",
        &base,
        &f401,
        &[],
    )?;
    if let Some(report) = &report {
        suite.expect_exit("budget-plus-f401-exit", exit, 1, "");
        suite.check(
            "budget-plus-f401-findings",
            findings_by_rule(report, "DEP-004").len() == 1
                && findings_by_rule(report, "F401").len() == 1,
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_ruff(
            suite,
            "budget-plus-f401-ruff-run",
            report,
            "completed",
            Some(1),
        );
        expect_counter(
            suite,
            "budget-plus-f401-dep-counters",
            report,
            "DEP-004",
            (1, 1, 1),
        );
    }

    // Advisory plus a wrong pin: exit 2, advisory still visible.
    let wrong_overrides: Vec<(&str, OsString)> = vec![("PATH", wrong_first_path(services)?)];
    let (exit, report) = check_at(
        suite,
        services,
        &repo,
        "budget-plus-wrong-pin",
        &base,
        &red,
        &wrong_overrides,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("budget-plus-wrong-pin-exit", exit, 2, "");
        suite.check(
            "budget-plus-wrong-pin-findings",
            findings_by_rule(report, "DEP-004").len() == 1
                && findings_by_rule(report, "CFG-002").len() == 1,
            &format!(
                "findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
        assert_ruff_incomplete(
            suite,
            "budget-plus-wrong-pin-ruff-run",
            report,
            "version_mismatch",
        );
        assert_budget_run(suite, "budget-plus-wrong-pin-budget-run", report);
        expect_counter(
            suite,
            "budget-plus-wrong-pin-dep-counters",
            report,
            "DEP-004",
            (1, 1, 1),
        );
    }
    Ok(())
}
// ---------------------------------------------------------------------
// Doctor mutations on scratch catalogs: receipts cannot be faked.

const DRAFT_RECORD: &str = "\
id = \"DRF-001\"\n\
version = 1\n\
kind = \"hard\"\n\
claim = \"Scratch draft record that must never be replayed or rendered\"\n\
trigger = [\"text\"]\n\
applies = { include = [\"**/*.txt\"], exclude = [] }\n\
verifier = \"check:suppression/bare\"\n\
predicate = \"draft predicate\"\n\
binding = { gate = \"\", required = false, severity = \"error\" }\n\
precedence = \"project\"\n\
verdict = \"code\"\n\
bypass = []\n\
fixtures = {}\n\
evidence = []\n\
status = \"draft\"\n\
owner = \"aw-swe\"\n";

pub(crate) fn doctor_mutations(suite: &mut Suite, services: &Services) -> Result<(), String> {
    // Red payload replaced by the green payload: the replay must
    // fail the fixture, and doctor must not touch the catalog.
    let failing = fresh_catalog(services, "policy-failing")?;
    let red_file = failing.join("fixtures/SUP-002/red/.swe/exceptions.toml");
    fs::create_dir_all(red_file.parent().unwrap_or(&failing))
        .map_err(|err| format!("could not create red fixture dir: {err}"))?;
    fs::copy(
        failing.join("fixtures/SUP-002/green/.swe/exceptions.toml"),
        &red_file,
    )
    .map_err(|err| format!("could not copy green fixture over red: {err}"))?;
    let before = snapshot_rules(&failing.join("rules"))?;
    let out = doctor_at(services, &failing, &services.root, &[], &[])?;
    let after = snapshot_rules(&failing.join("rules"))?;
    if let Some(outcome) = doctor_outcome(suite, "doctor-failing-fixture", &out, 1) {
        suite.check(
            "doctor-failing-fixture-diagnostic",
            diag_codes(&outcome).contains("failing-fixture")
                && replay_pattern(&outcome, "SUP-002")
                    .is_some_and(|(_, red_fired, _, _)| !red_fired),
            &format!(
                "diagnostics: {:?}; SUP-002 replay: {:?}",
                diag_codes(&outcome),
                replay_pattern(&outcome, "SUP-002")
            ),
        );
    }
    suite.check(
        "doctor-failing-fixture-catalog-unchanged",
        before == after,
        "doctor changed the catalog snapshot it was linting",
    );

    // A scratch draft record with no gate is never replayed and
    // never rendered; activating it without a legal gate is
    // rejected as unbound.
    let draft = fresh_catalog(services, "policy-draft")?;
    write_rule(&draft, "DRF-001", DRAFT_RECORD)?;
    let out = doctor_at(services, &draft, &services.root, &[], &[])?;
    if let Some(outcome) = doctor_outcome(suite, "doctor-draft", &out, 0) {
        let replay_ids: BTreeSet<String> = outcome
            .get("replays")
            .and_then(Value::as_array)
            .map(|replays| {
                replays
                    .iter()
                    .filter_map(|replay| replay.get("rule_id"))
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        suite.check(
            "doctor-draft-not-replayed",
            replay_ids == ACTIVE_IDS.iter().map(|id| id.to_string()).collect()
                && !has_error_diag(&outcome),
            &format!(
                "replay ids: {replay_ids:?}; diagnostics: {:?}",
                diag_codes(&outcome)
            ),
        );
    }
    match docs::render_catalog() {
        Ok(rendered) => suite.check(
            "doctor-draft-not-rendered",
            !String::from_utf8_lossy(&rendered).contains("DRF-001"),
            "a scratch draft record leaked into the generated docs",
        ),
        Err(err) => suite.check("doctor-draft-not-rendered", false, &err),
    }
    let activated = DRAFT_RECORD.replace("status = \"draft\"", "status = \"active\"");
    write_rule(&draft, "DRF-001", &activated)?;
    let out = doctor_at(services, &draft, &services.root, &[], &[])?;
    if let Some(outcome) = doctor_outcome(suite, "doctor-draft-activated-unbound", &out, 1) {
        suite.check(
            "doctor-draft-activated-unbound-diagnostic",
            diag_codes(&outcome).contains("unbound"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }

    // The advisory budget rule bound as required/error is a
    // catalog error and its replay no longer proves the binding.
    let dep = fresh_catalog(services, "policy-dep-required")?;
    let text = mutate(
        &rule_text(&dep, "DEP-004")?,
        "required = false, severity = \"advisory\"",
        "required = true, severity = \"error\"",
        "dep required binding",
    )?;
    write_rule(&dep, "DEP-004", &text)?;
    let out = doctor_at(services, &dep, &services.root, &[], &[])?;
    if let Some(outcome) = doctor_outcome(suite, "doctor-dep-required", &out, 1) {
        let codes = diag_codes(&outcome);
        suite.check(
            "doctor-dep-required-diagnostic",
            codes.contains("kind-verdict-mismatch") && codes.contains("failing-fixture"),
            &format!("diagnostics: {codes:?}"),
        );
    }
    Ok(())
}
// ---------------------------------------------------------------------
// Shipped doctor replay: exactly the five active receipts.

pub(crate) fn doctor_shipped(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let out = doctor_at(services, &services.root, &services.root, &[], &[])?;
    let Some(outcome) = doctor_outcome(suite, "doctor-shipped", &out, 0) else {
        return Ok(());
    };
    suite.check(
        "doctor-shipped-no-errors",
        !has_error_diag(&outcome),
        &format!("diagnostics: {:?}", diag_codes(&outcome)),
    );
    let replay_ids: BTreeSet<String> = outcome
        .get("replays")
        .and_then(Value::as_array)
        .map(|replays| {
            replays
                .iter()
                .filter_map(|replay| replay.get("rule_id"))
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let expected_ids: BTreeSet<String> = ACTIVE_IDS.iter().map(|id| id.to_string()).collect();
    suite.check(
        "doctor-shipped-replay-set",
        replay_ids == expected_ids,
        &format!("replay ids: {replay_ids:?}"),
    );
    let expected_verifiers: [(&str, &str); 5] = [
        ("CFG-002", "native:ruff:pin"),
        ("DEP-004", "check:file-budget/lines"),
        ("SCP-001", "check:scope/paths"),
        ("SUP-001", "check:suppression/bare"),
        ("SUP-002", "check:exceptions/grant-data"),
    ];
    for (rule, verifier) in expected_verifiers {
        let replay_verifier = outcome
            .get("replays")
            .and_then(Value::as_array)
            .and_then(|replays| {
                replays
                    .iter()
                    .find(|r| r.get("rule_id").and_then(Value::as_str) == Some(rule))
            })
            .and_then(|replay| replay.get("verifier"))
            .and_then(Value::as_str);
        suite.check(
            &format!("doctor-shipped-replay-{rule}"),
            replay_pattern(&outcome, rule) == Some((true, true, true, false))
                && replay_verifier == Some(verifier),
            &format!(
                "expected complete red/green replay via {verifier} with red firing; \
                 pattern: {:?}, verifier: {replay_verifier:?}",
                replay_pattern(&outcome, rule)
            ),
        );
    }
    Ok(())
}
pub(crate) fn wrong_version(services: &Services) -> Result<String, String> {
    let output = base_command(&services.wrong_ruff_exe)
        .arg("--version")
        .output()
        .map_err(|err| format!("could not start wrong Ruff: {err}"))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    text.strip_prefix("ruff ")
        .map(str::to_string)
        .ok_or_else(|| format!("wrong Ruff reported `{text}`, expected `ruff <version>`"))
}

pub(crate) fn wrong_first_path(services: &Services) -> Result<OsString, String> {
    let wrong_dir = services
        .wrong_ruff_exe
        .parent()
        .ok_or_else(|| "wrong Ruff path has no parent directory".to_string())?
        .to_path_buf();
    let mut entries = vec![wrong_dir];
    entries.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    env::join_paths(&entries).map_err(|err| format!("could not build PATH: {err}"))
}

pub(crate) fn ruff_less_path() -> Result<OsString, String> {
    let ruff_name = if cfg!(windows) { "ruff.exe" } else { "ruff" };
    let git_name = if cfg!(windows) { "git.exe" } else { "git" };
    let entries: Vec<PathBuf> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|entry| !entry.join(ruff_name).is_file())
        .collect();
    if entries.iter().any(|entry| entry.join(ruff_name).is_file()) {
        return Err("could not remove Ruff from child PATH".to_string());
    }
    if !entries.iter().any(|entry| entry.join(git_name).is_file()) {
        return Err("cannot remove Ruff from child PATH while keeping Git; \
             provision Ruff in its own directory and rerun"
            .to_string());
    }
    env::join_paths(&entries).map_err(|err| format!("could not build Ruff-less PATH: {err}"))
}
