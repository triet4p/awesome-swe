//! Change-hygiene gate suite.
//!
//! Builds `aw-swe` from this checkout, builds real Git fixture
//! repositories whose base declares change hygiene in its
//! `.swe/policy.toml` (the tracked catalog and pins, the shared
//! tracked hygiene policy, a Python floor where a case combines
//! the two), and runs the real binary in protected-inputs mode and
//! in `doctor --coverage` mode over real base/head pairs. Heads are
//! assembled from the tracked red/green overlays, changing only
//! the predicate under proof, plus generated scratch-only
//! backgrounds the tracked fixtures cannot carry (a counted line
//! file, an inert synthetic canary spliced into a placeholder, a
//! pre-existing denied path). Every case asserts its exit code
//! plus the JSON evidence: exact findings, runs, versions, OIDs,
//! and coverage rows. The harness invokes only the built `aw-swe`
//! artifact by absolute path; it never runs nested Cargo and never
//! executes candidate code.
//!
//! Exit codes: 0 when every assertion matched, 1 when the binary
//! ran but its exit or payload mismatched, 2 when a case could not
//! be built or run at all (missing Git or Ruff, an unset or
//! invalid `AW_SWE_TEST_WRONG_RUFF`, an unprovisioned pinned
//! Gitleaks, Pyright, or Python interpreter, a failed build or
//! spawn, or a fixture that cannot be committed). A CLI case that
//! exits with its expected code -- including expected negative
//! exits 1 and 2 -- never fails the suite by itself. This suite
//! calls only its own cases through the prepared entry; it does
//! not chain the older gates or invoke nested Cargo.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use serde_json::Value;
use swe_adapter::GITLEAKS_VERSION;

use crate::docs;
use crate::protected_inputs::{assert_pair, check_protected_at};
use crate::python_floor::{check_floor_at, checked_gitleaks, checked_pyright, checked_python};
use crate::release_support::{
    CmdOut, GitRepo, ScratchGuard, Services, Suite, build_aw_swe, checked_tools, findings_by_rule,
    parse_json, read_tracked, run_aw, run_by_tool, services_for, unique_scratch_root,
};

pub(crate) const SECRET_TOOL: &str = "gitleaks";
pub(crate) const HYGIENE_RULES: [&str; 4] = ["SCP-002", "HYG-001", "HYG-002", "HYG-004"];
const CANARY_PLACEHOLDER: &str = "__INERT_CANARY__";

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "change-hygiene: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("change-hygiene: FAILED {failure}");
            }
            eprintln!(
                "change-hygiene: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("change-hygiene: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let tools = checked_tools(true)?;
    let gitleaks_exe = checked_gitleaks()?;
    let pyright_exe = checked_pyright()?;
    let python_exe = checked_python()?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("change-hygiene")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    run_prepared(&services, &gitleaks_exe, &pyright_exe, &python_exe)
}

/// Run the change-hygiene cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact, the
/// probed Git and Ruff tools, and this suite's scratch namespace
/// in `services`, plus the already-resolved pinned Gitleaks,
/// Pyright, and Python interpreter paths separately. The
/// resolved paths are passed in rather than stored on the shared
/// services, so a later aggregate caller can prepare the shared
/// services once and hand each group its own validated tool
/// paths. Failure classification is unchanged: `Err` is
/// infrastructure, a returned suite with failures is evidence
/// mismatch.
pub(crate) fn run_prepared(
    services: &Services,
    gitleaks_exe: &Path,
    pyright_exe: &Path,
    python_exe: &Path,
) -> Result<Suite, String> {
    if !gitleaks_exe.is_file() || !pyright_exe.is_file() || !python_exe.is_file() {
        return Err(format!(
            "validated Gitleaks ({}), Pyright ({}), and Python interpreter ({}) must be \
             existing files; resolve and probe them during preflight first",
            gitleaks_exe.display(),
            pyright_exe.display(),
            python_exe.display()
        ));
    }
    let mut suite = Suite::new("change-hygiene");
    crate::change_hygiene_cases::run_cases(&mut suite, services, pyright_exe)?;
    Ok(suite)
}

pub(crate) fn tracked(services: &Services, rel: &str) -> Result<Vec<u8>, String> {
    read_tracked(&services.root, rel)
}

pub(crate) fn tracked_text(services: &Services, rel: &str) -> Result<String, String> {
    let bytes = tracked(services, rel)?;
    String::from_utf8(bytes).map_err(|_| format!("tracked file {rel} is not valid UTF-8"))
}

/// One finished protected-inputs JSON run: its exit, parsed
/// report, and raw streams for redaction assertions. Raw stream
/// text is never copied into a failure detail.
pub(crate) struct CheckOut {
    pub exit: i32,
    pub report: Option<Value>,
    pub stdout: String,
    pub stderr: String,
}

/// Run the built binary in protected-inputs mode over one pair.
/// A spawn failure is infrastructure; any exit it returns is
/// evidence the calling case asserts.
pub(crate) fn check_hygiene_at(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    overrides: &[(&str, OsString)],
) -> Result<CheckOut, String> {
    let args = [
        "check",
        "--changed",
        base,
        "--head",
        head,
        "--protected-inputs",
        "--json",
    ];
    let out = run_aw(services, &repo.root, &args, overrides)?;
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
    Ok(CheckOut {
        exit: out.exit,
        report,
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

/// Run the built binary in protected-inputs text mode over one
/// pair, for redaction assertions on the human rendering.
pub(crate) fn check_hygiene_text_at(
    services: &Services,
    repo: &GitRepo,
    base: &str,
    head: &str,
) -> Result<CmdOut, String> {
    let args = [
        "check",
        "--changed",
        base,
        "--head",
        head,
        "--protected-inputs",
    ];
    run_aw(services, &repo.root, &args, &[])
}

/// The shared tracked hygiene policy text.
pub(crate) fn hygiene_policy_text(services: &Services) -> Result<String, String> {
    tracked_text(services, "fixtures/HYG-001/base/.swe/policy.toml")
}

/// The `[change_hygiene]` subsection slice of a policy text, so a
/// combined floor-and-hygiene policy can append exactly the
/// declared subsection to another tracked policy.
pub(crate) fn hygiene_subsection(text: &str) -> Result<&str, String> {
    let start = text.find("[change_hygiene]").ok_or_else(|| {
        "shared hygiene policy declares no [change_hygiene] subsection".to_string()
    })?;
    Ok(&text[start..])
}

/// `count` distinct text lines, generated in scratch only.
pub(crate) fn generated_lines(count: u64, tag: &str) -> Vec<u8> {
    let mut text = String::new();
    for index in 1..=count {
        text.push_str(&format!("{tag} line {index}\n"));
    }
    text.into_bytes()
}

/// One inert canary body of `len` characters from a fixed seed.
/// The splitmix64 stream keeps the bytes high-entropy enough for
/// the pinned detectors while no credential-shaped literal is
/// ever committed: the token exists only in the Git scratch head
/// this suite builds, and matches no issued credential.
pub(crate) fn inert_canary(prefix: &str, len: usize, seed: u64) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut state = seed;
    let mut body = String::with_capacity(len);
    for _ in 0..len {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        body.push(ALPHABET[(z % ALPHABET.len() as u64) as usize] as char);
    }
    format!("{prefix}{body}")
}

/// The classic-PAT inert canary spliced into the red overlay.
pub(crate) fn github_pat_canary() -> String {
    inert_canary("ghp_", 36, 0x00C0_FFEE)
}

/// The fine-grained-PAT inert canary spliced into the red overlay.
pub(crate) fn fine_grained_canary() -> String {
    inert_canary("github_pat_", 82, 0xBADD_CAFE)
}

/// Replace the red overlay placeholder with one generated canary.
pub(crate) fn splice_canary(fixture_text: &str, canary: &str) -> Result<Vec<u8>, String> {
    if !fixture_text.contains(CANARY_PLACEHOLDER) {
        return Err("red secret fixture declares no canary placeholder".to_string());
    }
    Ok(fixture_text
        .replacen(CANARY_PLACEHOLDER, canary, 1)
        .into_bytes())
}

/// Build the hygiene fixture base in `repo`: the checkout's
/// tracked rule catalog and pins (Ruff and Gitleaks), the tracked
/// exception file and real workflow, the shared hygiene policy, a
/// clean tracked sample, and the scratch-only backgrounds the
/// cases start from (a base config, a home-literal note outside
/// every scope, a rename payload, and a large deletable text).
pub(crate) fn write_hygiene_base(services: &Services, repo: &GitRepo) -> Result<(), String> {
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
        repo.write(&rel, &tracked(services, &rel)?)?;
    }
    for rel in [
        "tools/ruff.lock",
        "tools/ruff-fixture.lock",
        "tools/gitleaks.lock",
    ] {
        repo.write(rel, &tracked(services, rel)?)?;
    }
    repo.write(
        ".github/workflows/aw-swe.yml",
        &tracked(services, ".github/workflows/aw-swe.yml")?,
    )?;
    repo.write(
        ".swe/exceptions.toml",
        &tracked(services, "fixtures/CFG-001/base/.swe/exceptions.toml")?,
    )?;
    repo.write(
        ".swe/policy.toml",
        &tracked(services, "fixtures/HYG-001/base/.swe/policy.toml")?,
    )?;
    repo.write(
        "sample.py",
        &tracked(services, "fixtures/CFG-001/base/sample.py")?,
    )?;
    repo.write(
        "config/settings.toml",
        b"# fixture settings\nmode = \"base\"\n",
    )?;
    repo.write(
        "config/settings.env",
        b"token = \"base-value\"\nnote = \"base\"\n",
    )?;
    repo.write(
        "notes/home-note.txt",
        b"home_dir = \"/home/alice/work/settings.toml\"\n",
    )?;
    repo.write("notes/artifact.txt", b"artifact payload\n")?;
    repo.write("docs/big.txt", &generated_lines(900, "big"))?;
    repo.write("docs/gone.txt", &generated_lines(5, "gone"))?;
    Ok(())
}

/// Assert no finding carries any hygiene rule id.
pub(crate) fn assert_no_hygiene(suite: &mut Suite, name: &str, report: &Value) {
    for rule in HYGIENE_RULES {
        suite.check(
            &format!("{name}-no-{rule}"),
            findings_by_rule(report, rule).is_empty(),
            &format!(
                "unexpected {rule} findings: {}",
                report.get("findings").cloned().unwrap_or(Value::Null)
            ),
        );
    }
}

/// Assert the single budget finding names `oid` and `count` at
/// the repository location with `severity`.
pub(crate) fn assert_budget_finding(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    oid: &str,
    count: u64,
    severity: &str,
) {
    let findings = findings_by_rule(report, "SCP-002");
    suite.check(
        &format!("{name}-scp-finding"),
        findings.len() == 1
            && findings.iter().all(|finding| {
                finding.get("path").and_then(Value::as_str) == Some(".")
                    && finding.get("severity").and_then(Value::as_str) == Some(severity)
                    && finding
                        .get("message")
                        .and_then(Value::as_str)
                        .is_some_and(|message| {
                            message.contains(oid) && message.contains(&count.to_string())
                        })
            }),
        &format!(
            "expected one SCP-002 {severity} finding naming commit {oid} and {count} lines; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert a budget finding exists whose message names `oid`.
pub(crate) fn assert_budget_oid(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    oid: &str,
    severity: &str,
) {
    let findings = findings_by_rule(report, "SCP-002");
    suite.check(
        &format!("{name}-scp-oid"),
        findings.iter().any(|finding| {
            finding.get("severity").and_then(Value::as_str) == Some(severity)
                && finding
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains(oid))
        }),
        &format!(
            "expected an SCP-002 {severity} finding naming commit {oid}; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert one `HYG-001` error at `path`:`line` naming form `form`.
pub(crate) fn assert_hyg001(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    path: &str,
    line: i64,
    form: &str,
) {
    let findings = findings_by_rule(report, "HYG-001");
    suite.check(
        &format!("{name}-hyg001-finding"),
        findings.iter().any(|finding| {
            finding.get("path").and_then(Value::as_str) == Some(path)
                && finding.get("line").and_then(Value::as_i64) == Some(line)
                && finding.get("severity").and_then(Value::as_str) == Some("error")
                && finding
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains(&format!("\"{form}\"")))
        }),
        &format!(
            "expected HYG-001 error at {path}:{line} for form {form:?}; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert one `HYG-002` error at `path`:`line` naming `detector`
/// with the redaction marker and no token text.
pub(crate) fn assert_hyg002(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    path: &str,
    line: i64,
    detector: &str,
) {
    let findings = findings_by_rule(report, "HYG-002");
    suite.check(
        &format!("{name}-hyg002-finding"),
        findings.iter().any(|finding| {
            finding.get("path").and_then(Value::as_str) == Some(path)
                && finding.get("line").and_then(Value::as_i64) == Some(line)
                && finding.get("severity").and_then(Value::as_str) == Some("error")
                && finding
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| {
                        message.contains(detector) && message.contains("[REDACTED]")
                    })
        }),
        &format!(
            "expected HYG-002 error at {path}:{line} for detector {detector} redacted; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert one `HYG-004` error at destination `path`.
pub(crate) fn assert_hyg004(suite: &mut Suite, name: &str, report: &Value, path: &str) {
    let findings = findings_by_rule(report, "HYG-004");
    suite.check(
        &format!("{name}-hyg004-finding"),
        findings.iter().any(|finding| {
            finding.get("path").and_then(Value::as_str) == Some(path)
                && finding.get("severity").and_then(Value::as_str) == Some("error")
                && finding
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains(path))
        }),
        &format!(
            "expected HYG-004 error at newly tracked {path}; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert the Gitleaks run exists, is required, carries `status`,
/// and -- when given -- the pinned version and native exit.
pub(crate) fn assert_gitleaks_run(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    status: &str,
    native_exit: Option<i64>,
) {
    let run = run_by_tool(report, SECRET_TOOL);
    suite.check(
        &format!("{name}-gitleaks-run"),
        run.is_some_and(|run| {
            run.get("required").and_then(Value::as_bool) == Some(true)
                && run.get("status").and_then(Value::as_str) == Some(status)
                && (status != "completed"
                    || run.get("version").and_then(Value::as_str) == Some(GITLEAKS_VERSION))
                && native_exit.is_none_or(|expected| {
                    run.get("native_exit").and_then(Value::as_i64) == Some(expected)
                })
        }),
        &format!(
            "expected required gitleaks run status {status} native_exit {native_exit:?}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert no run for `tool` exists in the report.
pub(crate) fn assert_no_run(suite: &mut Suite, name: &str, report: &Value, tool: &str) {
    suite.check(
        &format!("{name}-no-{tool}-run"),
        run_by_tool(report, tool).is_none(),
        &format!(
            "unexpected {tool} run; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert `tool`'s run is required with `status`.
pub(crate) fn assert_run_status(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    tool: &str,
    status: &str,
) {
    let run = run_by_tool(report, tool);
    suite.check(
        &format!("{name}-{tool}-run"),
        run.is_some_and(|run| {
            run.get("required").and_then(Value::as_bool) == Some(true)
                && run.get("status").and_then(Value::as_str) == Some(status)
        }),
        &format!(
            "expected required {tool} run with status {status}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert `text` carries no `canary`; the detail never quotes it.
pub(crate) fn assert_no_canary(suite: &mut Suite, name: &str, text: &str, canary: &str) {
    suite.check(
        &format!("{name}-no-canary"),
        !text.contains(canary),
        "generated canary leaked into output",
    );
}

/// Assert a finished run's exit and verdict pair, returning the
/// parsed report for the case's own evidence assertions.
pub(crate) fn expect<'a>(
    suite: &mut Suite,
    name: &str,
    out: &'a CheckOut,
    exit: i32,
    base: &str,
    head: &str,
) -> Option<&'a Value> {
    suite.expect_exit(&format!("{name}-exit"), out.exit, exit, "");
    let report = out.report.as_ref();
    if let Some(report) = report {
        assert_pair(suite, name, report, base, head);
    }
    report
}

/// Assert exactly `expected` findings carry `rule`.
pub(crate) fn count_finding(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    expected: usize,
) {
    let actual = findings_by_rule(report, rule).len();
    suite.check(
        &format!("{name}-{rule}-count"),
        actual == expected,
        &format!("expected {expected} {rule} finding(s); got {actual}"),
    );
}

/// Assert `tool`'s run reason mentions `needle`.
pub(crate) fn run_reason(suite: &mut Suite, name: &str, report: &Value, tool: &str, needle: &str) {
    let ok = run_by_tool(report, tool)
        .and_then(|run| run.get("reason"))
        .and_then(Value::as_str)
        .is_some_and(|reason| reason.contains(needle));
    suite.check(
        &format!("{name}-{tool}-reason"),
        ok,
        &format!(
            "expected {tool} run reason containing {needle:?}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Protected-inputs run with no environment overrides.
#[allow(clippy::too_many_arguments)]
pub(crate) fn protected(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    stdin: Option<&[u8]>,
) -> Result<(i32, Option<Value>), String> {
    check_protected_at(suite, services, repo, name, base, head, &[], stdin)
}

/// Sorted Python `rule_id`s of a coverage report's rows.
pub(crate) fn row_ids(report: &Value) -> Vec<String> {
    let mut ids: Vec<String> = report
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter(|row| row.get("language").and_then(Value::as_str) == Some("python"))
                .filter_map(|row| row.get("rule_id").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids
}

/// Protected-inputs JSON run with no environment overrides.
#[allow(clippy::too_many_arguments)]
pub(crate) fn floor(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
) -> Result<(i32, Option<Value>), String> {
    check_floor_at(suite, services, repo, name, base, head, &[])
}
