//! Python floor gate suite.
//!
//! Builds `aw-swe` from this checkout, builds real Git fixture
//! repositories whose base declares the Python floor in its
//! `.swe/policy.toml` (tracked catalog and pins, the fixture
//! workflow placed only inside the scratch repository), and runs
//! the real binary in protected-inputs mode and in
//! `doctor --coverage` mode over real base/head pairs. Heads are
//! assembled from the tracked base/red/green overlays, changing
//! only the predicate under proof, and every case asserts its exit
//! code plus the JSON evidence: exact findings, runs, versions,
//! and coverage rows.
//!
//! Exit codes: 0 when every assertion matched, 1 when the binary
//! ran but its exit or payload mismatched, 2 when a case could not
//! be built or run at all (missing Git or Ruff, an unset or
//! invalid `AW_SWE_TEST_WRONG_RUFF`, an unprovisioned pinned
//! Pyright or Python interpreter, a failed build or spawn, or a
//! fixture that cannot be committed). A CLI case that exits with
//! its expected code -- including expected negative exits 1 and 2
//! -- never fails the suite by itself. This suite calls only its
//! own cases through the prepared entry; it does not chain the
//! older gates or invoke nested Cargo.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use swe_adapter::GITLEAKS_VERSION;
use swe_adapter::python::{PYRIGHT_VERSION, PYTEST_VERSION};

use crate::docs;
use crate::release_support::{
    CmdOut, GitRepo, ScratchGuard, Services, Suite, base_command, build_aw_swe, checked_tools,
    findings_by_rule, parse_json, read_tracked, resolve_tool, run_aw, run_by_tool, services_for,
    unique_scratch_root,
};

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "python-floor: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("python-floor: FAILED {failure}");
            }
            eprintln!(
                "python-floor: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("python-floor: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let tools = checked_tools(true)?;
    let pyright_exe = checked_pyright()?;
    let python_exe = checked_python()?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("python-floor")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let mut services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    services.pyright_exe = Some(pyright_exe);
    services.python_exe = Some(python_exe);
    run_prepared(&services)
}

/// Run the Python floor cases over shared setup: the caller
/// supplies the checkout root, the built `aw-swe` artifact, the
/// probed tools (including the validated Pyright executable and
/// Python interpreter), and this suite's scratch namespace in
/// `services`. Failure classification is unchanged: `Err` is
/// infrastructure, a returned suite with failures is evidence
/// mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    if services.pyright_exe.is_none() || services.python_exe.is_none() {
        return Err(
            "pinned Pyright and the Python interpreter were not validated during preflight"
                .to_string(),
        );
    }
    let mut suite = Suite::new("python-floor");
    crate::python_floor_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}

/// Resolve Pyright from `PATH` and probe the pinned version.
/// Success needs exit 0 and the exact version token on the first
/// output line; later notice lines carry no version claim. Any
/// failure is infrastructure, never a skipped case.
pub(crate) fn checked_pyright() -> Result<PathBuf, String> {
    let exe = resolve_tool("pyright").ok_or_else(|| {
        format!(
            "pinned Pyright {PYRIGHT_VERSION} not found on PATH; provision it and put it on PATH"
        )
    })?;
    let output = base_command(&exe)
        .arg("--version")
        .output()
        .map_err(|err| format!("could not start Pyright probe at {}: {err}", exe.display()))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let observed = text
        .lines()
        .next()
        .and_then(|line| {
            let mut tokens = line.split_whitespace();
            (tokens.next() == Some("pyright")).then(|| tokens.next())
        })
        .flatten();
    if output.status.code() != Some(0) || observed != Some(PYRIGHT_VERSION) {
        return Err(format!(
            "Pyright at {} reported version {:?} (exit {:?}); expected pinned {PYRIGHT_VERSION}",
            exe.display(),
            observed,
            output.status.code()
        ));
    }
    Ok(exe)
}

/// Resolve the pinned Gitleaks from `PATH` and probe its version.
/// Success needs exit 0 and the exact version token after the
/// `gitleaks version` words on the first output line. Any failure
/// is infrastructure, never a skipped case.
pub(crate) fn checked_gitleaks() -> Result<PathBuf, String> {
    let exe = resolve_tool("gitleaks").ok_or_else(|| {
        format!(
            "pinned Gitleaks {GITLEAKS_VERSION} not found on PATH; provision \
             the pinned artifact and put it on PATH"
        )
    })?;
    let output = base_command(&exe)
        .arg("--version")
        .output()
        .map_err(|err| format!("could not start Gitleaks probe at {}: {err}", exe.display()))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let observed = text.lines().next().and_then(|line| {
        let mut tokens = line.split_whitespace();
        (tokens.next() == Some("gitleaks") && tokens.next() == Some("version"))
            .then(|| tokens.next())
            .flatten()
    });
    if output.status.code() != Some(0) || observed != Some(GITLEAKS_VERSION) {
        return Err(format!(
            "Gitleaks at {} reported version {:?} (exit {:?}); expected pinned {GITLEAKS_VERSION}",
            exe.display(),
            observed,
            output.status.code()
        ));
    }
    Ok(exe)
}

/// Resolve the runner Python interpreter from `AW_SWE_PYTHON`
/// (an existing absolute path) and probe the pinned pytest
/// version through it. Any failure is infrastructure.
pub(crate) fn checked_python() -> Result<PathBuf, String> {
    let supplied = env::var_os("AW_SWE_PYTHON")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            "AW_SWE_PYTHON is not set; the floor cases require the absolute path \
             of the interpreter carrying the pinned pytest"
                .to_string()
        })?;
    let exe = PathBuf::from(supplied);
    if !exe.is_absolute() || !exe.is_file() {
        return Err(format!(
            "AW_SWE_PYTHON must name an existing absolute interpreter path: {}",
            exe.display()
        ));
    }
    let output = base_command(&exe)
        .args(["-m", "pytest", "--version"])
        .output()
        .map_err(|err| format!("could not start Python probe at {}: {err}", exe.display()))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let expected = format!("pytest {PYTEST_VERSION}");
    if output.status.code() != Some(0) || text != expected {
        return Err(format!(
            "interpreter at {} reported `{text}` (exit {:?}); expected `{expected}`",
            exe.display(),
            output.status.code()
        ));
    }
    Ok(exe)
}

pub(crate) fn tracked(services: &Services, rel: &str) -> Result<Vec<u8>, String> {
    read_tracked(&services.root, rel)
}

pub(crate) fn tracked_text(services: &Services, rel: &str) -> Result<String, String> {
    let bytes = tracked(services, rel)?;
    String::from_utf8(bytes).map_err(|_| format!("tracked file {rel} is not valid UTF-8"))
}

/// Run the built binary in protected-inputs mode over one pair.
/// A spawn failure is infrastructure; any exit it returns is
/// evidence the calling case asserts.
pub(crate) fn check_floor_at(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    base: &str,
    head: &str,
    overrides: &[(&str, OsString)],
) -> Result<(i32, Option<Value>), String> {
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
    Ok((out.exit, report))
}

/// Run `doctor --coverage` over one pair. Its exit and JSON rows
/// are evidence the calling case asserts.
pub(crate) fn doctor_coverage_at(
    services: &Services,
    repo: &GitRepo,
    base: &str,
    head: &str,
    overrides: &[(&str, OsString)],
) -> Result<CmdOut, String> {
    let args = [
        "doctor",
        "--coverage",
        "--changed",
        base,
        "--head",
        head,
        "--json",
    ];
    run_aw(services, &repo.root, &args, overrides)
}

/// Build the fixture base in `repo`: the checkout's tracked rule
/// catalog and pins, the tracked exception file, the fixture
/// Python floor policy, the fixture workflow placed under
/// `.github/workflows/` inside this scratch repository only, the
/// tracked import-graph base modules, and the green stage text
/// and typed module as the background every case starts from.
pub(crate) fn write_floor_base(services: &Services, repo: &GitRepo) -> Result<(), String> {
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
        "tools/python-floor.lock",
    ] {
        repo.write(rel, &tracked(services, rel)?)?;
    }
    repo.write(
        ".swe/exceptions.toml",
        &tracked(services, "fixtures/CFG-001/base/.swe/exceptions.toml")?,
    )?;
    repo.write(
        ".swe/policy.toml",
        &tracked(services, "fixtures/TST-006/base/.swe/policy.toml")?,
    )?;
    repo.write(
        ".github/workflows/fixture-stage.yml",
        &tracked(services, "fixtures/TST-006/base/fixture-stage.yml")?,
    )?;
    for module in ["a.py", "b.py", "c.py"] {
        let rel = format!("fixtures/DEP-001/base/src/{module}");
        repo.write(&format!("src/{module}"), &tracked(services, &rel)?)?;
    }
    repo.write(
        "tests/test_stage.txt",
        &tracked(services, "fixtures/TST-006/green/tests/test_stage.txt")?,
    )?;
    repo.write(
        "typed/type_error.py",
        &tracked(services, "fixtures/TST-006/green/typed/type_error.py")?,
    )?;
    Ok(())
}

/// A `PATH` for one child that keeps the pinned Ruff and Git but
/// offers no Pyright, so the typed leg fails while measured
/// findings elsewhere survive. An environment where Ruff or Git
/// shares a directory with Pyright cannot build it and is
/// infrastructure, never a silent pass.
pub(crate) fn pyright_less_path(services: &Services) -> Result<OsString, String> {
    let pyright_name = if cfg!(windows) {
        "pyright.exe"
    } else {
        "pyright"
    };
    let ruff_dir = services
        .pinned_ruff_exe
        .parent()
        .ok_or_else(|| "pinned Ruff path has no parent directory".to_string())?;
    let git_dir = services
        .git_exe
        .parent()
        .ok_or_else(|| "Git path has no parent directory".to_string())?;
    for dir in [ruff_dir, git_dir] {
        if dir.join(pyright_name).is_file() {
            return Err(format!(
                "cannot remove Pyright from child PATH while keeping Ruff and Git in {}",
                dir.display()
            ));
        }
    }
    env::join_paths([ruff_dir.to_path_buf(), git_dir.to_path_buf()])
        .map_err(|err| format!("could not build Pyright-less PATH: {err}"))
}

/// A `PATH` for one child that keeps Git, the pinned Ruff, and
/// the validated Pyright (`pyright_exe`), but offers no Gitleaks,
/// so the secret leg reports its tool missing while every
/// measured finding elsewhere survives. An environment sharing a
/// directory between Gitleaks and a kept tool cannot build it and
/// is infrastructure, never a silent pass.
pub(crate) fn gitleaks_less_path(
    services: &Services,
    pyright_exe: &Path,
) -> Result<OsString, String> {
    let gitleaks_name = if cfg!(windows) {
        "gitleaks.exe"
    } else {
        "gitleaks"
    };
    let ruff_dir = services
        .pinned_ruff_exe
        .parent()
        .ok_or_else(|| "pinned Ruff path has no parent directory".to_string())?;
    let git_dir = services
        .git_exe
        .parent()
        .ok_or_else(|| "Git path has no parent directory".to_string())?;
    let mut dirs = vec![ruff_dir.to_path_buf(), git_dir.to_path_buf()];
    if let Some(pyright_dir) = pyright_exe.parent() {
        dirs.push(pyright_dir.to_path_buf());
    }
    for dir in &dirs {
        if dir.join(gitleaks_name).is_file() {
            return Err(format!(
                "cannot remove Gitleaks from child PATH while keeping tools in {}",
                dir.display()
            ));
        }
    }
    env::join_paths(dirs).map_err(|err| format!("could not build Gitleaks-less PATH: {err}"))
}

/// Assert the named tool run exists, is required, and carries the
/// expected status.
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

/// Assert a completed run carries the expected version and that
/// its requested and covered target sets match exactly.
pub(crate) fn assert_run_coverage(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    tool: &str,
    version: Option<&str>,
    requested: &[&str],
    targets: &[&str],
) {
    let run = run_by_tool(report, tool);
    let strings = |run: &Value, key: &str| -> Vec<String> {
        run.get(key)
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut expected_requested: Vec<String> = requested.iter().map(|s| s.to_string()).collect();
    expected_requested.sort();
    let mut expected_targets: Vec<String> = targets.iter().map(|s| s.to_string()).collect();
    expected_targets.sort();
    let ok = run.is_some_and(|run| {
        let mut actual_requested = strings(run, "requested");
        actual_requested.sort();
        let mut actual_targets = strings(run, "targets");
        actual_targets.sort();
        run.get("status").and_then(Value::as_str) == Some("completed")
            && version
                .is_none_or(|expected| run.get("version").and_then(Value::as_str) == Some(expected))
            && actual_requested == expected_requested
            && actual_targets == expected_targets
            && run.get("unsupported").is_none()
    });
    suite.check(
        &format!("{name}-{tool}-coverage"),
        ok,
        &format!(
            "expected completed {tool} run version={version:?} requested={requested:?} \
             targets={targets:?} with nothing unsupported; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert no finding carries the given rule id.
pub(crate) fn assert_no_findings(suite: &mut Suite, name: &str, report: &Value, rule: &str) {
    suite.check(
        &format!("{name}-no-{rule}"),
        findings_by_rule(report, rule).is_empty(),
        &format!(
            "unexpected {rule} findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// One finding of `rule` at `path` and `line` whose message
/// contains `needle`, with error severity.
pub(crate) fn assert_finding(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    path: &str,
    line: i64,
    needle: &str,
) {
    let findings = findings_by_rule(report, rule);
    suite.check(
        &format!("{name}-{rule}-finding"),
        findings.iter().any(|finding| {
            finding.get("path").and_then(Value::as_str) == Some(path)
                && finding.get("line").and_then(Value::as_i64) == Some(line)
                && finding.get("severity").and_then(Value::as_str) == Some("error")
                && finding
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains(needle))
        }),
        &format!(
            "expected {rule} error at {path}:{line} containing {needle:?}; findings: {}",
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert exactly `count` findings carry the given rule id.
pub(crate) fn assert_finding_count(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    count: usize,
) {
    let findings = findings_by_rule(report, rule);
    suite.check(
        &format!("{name}-{rule}-count"),
        findings.len() == count,
        &format!(
            "expected {count} {rule} finding(s); got {}: {}",
            findings.len(),
            report.get("findings").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert the report reason mentions `needle` (an incomplete
/// verdict with its measured cause kept visible).
pub(crate) fn assert_reason_contains(suite: &mut Suite, name: &str, report: &Value, needle: &str) {
    suite.check(
        &format!("{name}-reason"),
        report
            .get("reason")
            .and_then(Value::as_str)
            .is_some_and(|reason| reason.contains(needle)),
        &format!(
            "expected report reason containing {needle:?}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// Assert one tool run exited natively with `expected`.
pub(crate) fn assert_native_exit(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    tool: &str,
    expected: i64,
) {
    let run = run_by_tool(report, tool);
    suite.check(
        &format!("{name}-{tool}-native-exit"),
        run.is_some_and(|run| run.get("native_exit").and_then(Value::as_i64) == Some(expected)),
        &format!(
            "expected {tool} native_exit {expected}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

/// One coverage row by rule id and language: shared rule ids
/// appear once per declared language, so the language is part
/// of the lookup.
pub(crate) fn coverage_row<'a>(report: &'a Value, rule: &str, language: &str) -> Option<&'a Value> {
    report
        .get("rows")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter().find(|row| {
                row.get("rule_id").and_then(Value::as_str) == Some(rule)
                    && row.get("language").and_then(Value::as_str) == Some(language)
            })
        })
}

fn row_strings(row: &Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Assert a coverage report covers all three axes over the pair:
/// exit code 0, no catalog diagnostics, and requested targets
/// fully covered on every row.
pub(crate) fn assert_doctor_covered(suite: &mut Suite, report: &Value, base: &str, head: &str) {
    suite.check(
        "doctor-covered-pair",
        report.get("base").and_then(Value::as_str) == Some(base)
            && report.get("head").and_then(Value::as_str) == Some(head)
            && report.get("exit_code").and_then(Value::as_i64) == Some(0),
        &format!(
            "expected coverage over {base}..{head} with exit_code 0; got {}",
            report.get("exit_code").cloned().unwrap_or(Value::Null)
        ),
    );
    suite.check(
        "doctor-covered-diagnostics",
        report
            .get("diagnostics")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty),
        &format!(
            "expected no catalog diagnostics; got {}",
            report.get("diagnostics").cloned().unwrap_or(Value::Null)
        ),
    );
    let rows = report
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let python_rows: Vec<&Value> = rows
        .iter()
        .filter(|row| row.get("language").and_then(Value::as_str) == Some("python"))
        .collect();
    let mut covered_ids: Vec<String> = python_rows
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) == Some("covered"))
        .filter_map(|row| row.get("rule_id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    covered_ids.sort();
    suite.check(
        "doctor-covered-rows",
        python_rows.len() == 4 && covered_ids == ["DEP-001", "SUP-001", "SUP-003", "TST-006"],
        &format!(
            "expected four covered Python rows DEP-001/TST-006/SUP-001/SUP-003; rows: {}",
            report.get("rows").cloned().unwrap_or(Value::Null)
        ),
    );
    if let Some(row) = coverage_row(report, "TST-006", "python") {
        suite.check(
            "doctor-covered-stage-targets",
            row_strings(row, "requested") == ["tests/test_stage.txt"]
                && row_strings(row, "covered") == ["tests/test_stage.txt"],
            &format!("expected stage requested=covered=[tests/test_stage.txt]; row: {row}"),
        );
    }
    if let Some(row) = coverage_row(report, "DEP-001", "python") {
        suite.check(
            "doctor-covered-cycle-targets",
            row_strings(row, "requested").contains(&"src/a.py".to_string())
                && row_strings(row, "covered") == row_strings(row, "requested"),
            &format!("expected cycle targets fully covered; row: {row}"),
        );
    }
    if let Some(row) = coverage_row(report, "SUP-003", "python") {
        suite.check(
            "doctor-covered-stale-targets",
            !row_strings(row, "requested").is_empty()
                && row_strings(row, "covered") == row_strings(row, "requested"),
            &format!("expected stale targets fully covered; row: {row}"),
        );
    }
    if let Some(row) = coverage_row(report, "SUP-001", "python") {
        suite.check(
            "doctor-covered-suppression-targets",
            !row_strings(row, "requested").is_empty()
                && row_strings(row, "covered") == row_strings(row, "requested"),
            &format!("expected suppression targets fully covered; row: {row}"),
        );
    }
}
