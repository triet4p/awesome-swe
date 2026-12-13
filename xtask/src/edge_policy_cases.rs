//! Cases for the declared-edge gate: real fixture commits whose
//! base declares an `[edge_policy]` topology, judged by the real
//! binary in protected-inputs mode and through
//! `doctor --coverage`. The Python graph rides the Python floor
//! fixture background (tracked catalog, pins, workflow placed
//! only inside the scratch repository) with the tracked
//! edge-policy fragment merged onto the tracked floor policy;
//! heads overlay only the tracked module under proof. The Cargo
//! graph rides a scratch copy of this workspace's own tracked
//! root and member manifests with the real dogfood policy; heads
//! add exactly one tracked dependency fragment inside the
//! existing `[dependencies]` table of one member manifest.
//!
//! A fixture that cannot be read or committed, or a child that
//! cannot be spawned, is infrastructure (suite exit 2); a child
//! that runs but returns an unexpected exit or payload is
//! evidence (suite exit 1). Topology and binding are read at the
//! base only: a head policy that widens an edge is protected
//! drift, and approved review downgrades that drift without ever
//! waiving a measured edge finding.

use std::fs;

use serde_json::Value;

use crate::protected_inputs::{
    assert_cfg, assert_pair, check_protected_at, head_with, review_record,
};
use crate::python_floor::{
    assert_doctor_covered, assert_finding, assert_finding_count, assert_no_findings,
    assert_run_coverage, assert_run_status, coverage_row, doctor_coverage_at, tracked,
    tracked_text, write_floor_base,
};
use crate::release_support::{GitRepo, Services, Suite, parse_json, run_by_tool};

const PY_TOOL: &str = "edge-policy/python";
const CARGO_TOOL: &str = "edge-policy/cargo";
const POLICY_PATH: &str = ".swe/policy.toml";
const CHECK_MANIFEST: &str = "crates/swe-check/Cargo.toml";
const SRC_PATHS: [&str; 6] = [
    "src/a.py", "src/b.py", "src/c.py", "src/x.py", "src/y.py", "src/z.py",
];
/// Every member manifest of the tracked root workspace, in the
/// root manifest's declared order.
const MEMBER_MANIFESTS: [&str; 11] = [
    "crates/swe-model/Cargo.toml",
    "crates/swe-registry/Cargo.toml",
    "crates/swe-policy/Cargo.toml",
    "crates/swe-context/Cargo.toml",
    "crates/swe-check/Cargo.toml",
    "crates/swe-adapter/Cargo.toml",
    "crates/swe-verifier/Cargo.toml",
    "crates/swe-app/Cargo.toml",
    "crates/swe-report/Cargo.toml",
    "crates/swe-cli/Cargo.toml",
    "xtask/Cargo.toml",
];

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/DEP-002/base/python-policy.toml",
        "fixtures/DEP-002/base/src/x.py",
        "fixtures/DEP-002/base/src/y.py",
        "fixtures/DEP-002/base/src/z.py",
        "fixtures/DEP-002/red/src/x.py",
        "fixtures/DEP-002/red/cargo-dependency.toml",
        "fixtures/DEP-002/green/src/x.py",
        "fixtures/DEP-002/green/cargo-dependency.toml",
        "fixtures/DEP-002/incomplete/src/x.py",
        "fixtures/DEP-002/tampered/python-policy.toml",
        "fixtures/DEP-001/base/src/a.py",
        "fixtures/DEP-001/base/src/b.py",
        "fixtures/DEP-001/base/src/c.py",
    ];
    let mut fixtures_before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_before.push(tracked(services, rel)?);
    }
    let bytes = |rel: &str| tracked(services, rel);
    let red_x = bytes("fixtures/DEP-002/red/src/x.py")?;
    let green_x = bytes("fixtures/DEP-002/green/src/x.py")?;
    let incomplete_x = bytes("fixtures/DEP-002/incomplete/src/x.py")?;
    let base_policy = merged_policy(services, "fixtures/DEP-002/base/python-policy.toml")?;
    let tampered_policy = merged_policy(services, "fixtures/DEP-002/tampered/python-policy.toml")?;

    // -------------------------------------------------------------
    // Python graph: the floor background declares the floor and
    // the edge topology over one shared import root.
    // -------------------------------------------------------------
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "edge-python")?;
    write_floor_base(services, &repo)?;
    repo.write(POLICY_PATH, base_policy.as_bytes())?;
    write_edge_modules(services, &repo)?;
    let base = repo.commit_all("edge python base")?;

    let red_head = head_with(&repo, &base, "edge into internal module", |repo| {
        repo.write("src/x.py", &red_x)
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "py-red",
        &base,
        &red_head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("py-red-exit", exit, 1, "");
        assert_pair(suite, "py-red", report, &base, &red_head);
        assert_finding_count(suite, "py-red", report, "DEP-002", 1);
        assert_finding(
            suite,
            "py-red",
            report,
            "DEP-002",
            "src/x.py",
            1,
            "python edge x -> z (source -> internal): explicit deny",
        );
        assert_run_coverage(
            suite, "py-red", report, PY_TOOL, None, &SRC_PATHS, &SRC_PATHS,
        );
        assert_no_findings(suite, "py-red", report, "DEP-001");
    }

    let green_head = head_with(&repo, &base, "edge into public module", |repo| {
        repo.write("src/x.py", &green_x)
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "py-green",
        &base,
        &green_head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("py-green-exit", exit, 0, "");
        assert_pair(suite, "py-green", report, &base, &green_head);
        assert_no_findings(suite, "py-green", report, "DEP-002");
        assert_run_coverage(
            suite, "py-green", report, PY_TOOL, None, &SRC_PATHS, &SRC_PATHS,
        );
    }

    // Doctor coverage over the same green pair: the three floor
    // axes are covered and no edge-policy credit is invented.
    let out = doctor_coverage_at(services, &repo, &base, &green_head, &[])?;
    suite.expect_exit("py-doctor-covered-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "py-doctor-covered", &out.stdout) {
        assert_doctor_covered(suite, &report, &base, &green_head);
    }

    // The denied edge is judged at every head, not only when it
    // is new: the red head becomes a secondary base and a later
    // head that only changes the edge's representation (an
    // aliased import of the same module) is still denied.
    // The aliased bytes are built here in scratch so this case
    // never depends on the red fixture's exact spelling.
    let aliased_x: &[u8] = b"import z as zz\n\nVALUE = zz.VALUE\n";
    let head = head_with(&repo, &red_head, "aliased denied edge", |repo| {
        repo.write("src/x.py", aliased_x)
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "py-red-again",
        &red_head,
        &head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("py-red-again-exit", exit, 1, "");
        assert_pair(suite, "py-red-again", report, &red_head, &head);
        assert_finding_count(suite, "py-red-again", report, "DEP-002", 1);
        assert_finding(
            suite,
            "py-red-again",
            report,
            "DEP-002",
            "src/x.py",
            1,
            "python edge x -> z (source -> internal): explicit deny",
        );
        assert_run_coverage(
            suite,
            "py-red-again",
            report,
            PY_TOOL,
            None,
            &SRC_PATHS,
            &SRC_PATHS,
        );
    }

    // Trust: a head policy that widens the denied edge is
    // protected drift. Without review it blocks as CFG-001 and
    // the base topology still denies; with matching approved
    // review the drift is advisory and the deny still blocks.
    let head = head_with(
        &repo,
        &base,
        "widened head policy over denied edge",
        |repo| {
            repo.write("src/x.py", &red_x)?;
            repo.write(POLICY_PATH, tampered_policy.as_bytes())
        },
    )?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "py-trust-red",
        &base,
        &head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("py-trust-red-exit", exit, 1, "");
        assert_cfg(
            suite,
            "py-trust-red",
            report,
            &[POLICY_PATH],
            "error",
            "review required",
        );
        assert_finding_count(suite, "py-trust-red", report, "DEP-002", 1);
        assert_finding(
            suite,
            "py-trust-red",
            report,
            "DEP-002",
            "src/x.py",
            1,
            "python edge x -> z (source -> internal): explicit deny",
        );
    }

    let review = review_record(&base, &head, &[POLICY_PATH], "approved");
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "py-trust-red-approved",
        &base,
        &head,
        &[],
        Some(&review),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("py-trust-red-approved-exit", exit, 1, "");
        assert_cfg(
            suite,
            "py-trust-red-approved",
            report,
            &[POLICY_PATH],
            "advisory",
            "review approved",
        );
        assert_finding_count(suite, "py-trust-red-approved", report, "DEP-002", 1);
        assert_finding(
            suite,
            "py-trust-red-approved",
            report,
            "DEP-002",
            "src/x.py",
            1,
            "python edge x -> z (source -> internal): explicit deny",
        );
    }

    // The same widened head policy over the allowed neighbor
    // passes with the drift left visible as advisory CFG-001.
    let head = head_with(
        &repo,
        &base,
        "widened head policy over allowed edge",
        |repo| {
            repo.write("src/x.py", &green_x)?;
            repo.write(POLICY_PATH, tampered_policy.as_bytes())
        },
    )?;
    let review = review_record(&base, &head, &[POLICY_PATH], "approved");
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "py-trust-green-approved",
        &base,
        &head,
        &[],
        Some(&review),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("py-trust-green-approved-exit", exit, 0, "");
        assert_cfg(
            suite,
            "py-trust-green-approved",
            report,
            &[POLICY_PATH],
            "advisory",
            "review approved",
        );
        assert_no_findings(suite, "py-trust-green-approved", report, "DEP-002");
    }

    // An opt-in that exists only at the head creates no edge
    // run: the base without the declaration governs.
    let plain = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "edge-python-plain",
    )?;
    write_floor_base(services, &plain)?;
    write_edge_modules(services, &plain)?;
    let plain_base = plain.commit_all("plain floor base")?;
    let head = head_with(&plain, &plain_base, "head-only edge opt-in", |repo| {
        repo.write("src/x.py", &red_x)?;
        repo.write(POLICY_PATH, base_policy.as_bytes())
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &plain,
        "py-head-only-opt-in",
        &plain_base,
        &head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("py-head-only-opt-in-exit", exit, 1, "");
        assert_cfg(
            suite,
            "py-head-only-opt-in",
            report,
            &[POLICY_PATH],
            "error",
            "review required",
        );
        assert_no_findings(suite, "py-head-only-opt-in", report, "DEP-002");
        assert_no_run(suite, "py-head-only-opt-in", report, PY_TOOL);
    }

    // Incomplete: an unreadable Python graph is exit 2 with a
    // failed required run naming the requested path and no
    // fabricated finding; doctor reports the cycle axis as a gap
    // over the same pair, never as covered.
    let incomplete_head = head_with(&repo, &base, "unparseable module", |repo| {
        repo.write("src/x.py", &incomplete_x)
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &repo,
        "py-incomplete",
        &base,
        &incomplete_head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("py-incomplete-exit", exit, 2, "");
        assert_pair(suite, "py-incomplete", report, &base, &incomplete_head);
        assert_no_findings(suite, "py-incomplete", report, "DEP-002");
        assert_run_status(suite, "py-incomplete", report, PY_TOOL, "failed");
        let run = run_by_tool(report, PY_TOOL);
        suite.check(
            "py-incomplete-run-scope",
            run.is_some_and(|run| {
                run_strings(run, "requested") == ["src/x.py"]
                    && run_strings(run, "targets").is_empty()
                    && run
                        .get("reason")
                        .and_then(Value::as_str)
                        .is_some_and(|reason| reason.contains("python import graph incomplete"))
            }),
            &format!(
                "expected failed {PY_TOOL} run requested=[src/x.py] with no targets and an \
                 incomplete-graph reason; runs: {}",
                report.get("runs").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    let out = doctor_coverage_at(services, &repo, &base, &incomplete_head, &[])?;
    suite.expect_exit("py-doctor-gap-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "py-doctor-gap", &out.stdout) {
        let row = coverage_row(&report, "DEP-001", "python");
        suite.check(
            "py-doctor-gap-row",
            row.is_some_and(|row| {
                row.get("status").and_then(Value::as_str) == Some("gap")
                    && row
                        .get("gaps")
                        .and_then(Value::as_array)
                        .is_some_and(|gaps| !gaps.is_empty())
            }),
            &format!(
                "expected a DEP-001 gap row; rows: {}",
                report.get("rows").cloned().unwrap_or(Value::Null)
            ),
        );
        suite.check(
            "py-doctor-gap-exit-code",
            report.get("exit_code").and_then(Value::as_i64) == Some(2),
            &format!(
                "expected coverage exit_code 2; got {}",
                report.get("exit_code").cloned().unwrap_or(Value::Null)
            ),
        );
    }

    // -------------------------------------------------------------
    // Cargo graph: this workspace's own tracked manifests under
    // its real dogfood declaration.
    // -------------------------------------------------------------
    let cargo_repo = GitRepo::create(&services.git_exe, &services.scratch_root, "edge-cargo")?;
    write_cargo_base(services, &cargo_repo)?;
    let cargo_base = cargo_repo.commit_all("edge cargo base")?;
    let mut cargo_paths: Vec<&str> = vec!["Cargo.toml"];
    cargo_paths.extend(MEMBER_MANIFESTS);

    let (head, line) = cargo_dep_head(
        services,
        &cargo_repo,
        &cargo_base,
        "fixtures/DEP-002/red/cargo-dependency.toml",
        "denied workspace dependency",
    )?;
    let review = review_record(&cargo_base, &head, &[CHECK_MANIFEST], "approved");
    let (exit, report) = check_protected_at(
        suite,
        services,
        &cargo_repo,
        "cargo-red",
        &cargo_base,
        &head,
        &[],
        Some(&review),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("cargo-red-exit", exit, 1, "");
        assert_pair(suite, "cargo-red", report, &cargo_base, &head);
        assert_cfg(
            suite,
            "cargo-red",
            report,
            &[CHECK_MANIFEST],
            "advisory",
            "review approved",
        );
        assert_finding_count(suite, "cargo-red", report, "DEP-002", 1);
        assert_finding(
            suite,
            "cargo-red",
            report,
            "DEP-002",
            CHECK_MANIFEST,
            line,
            "cargo edge crates/swe-check/Cargo.toml -> crates/swe-adapter/Cargo.toml \
             (swe-check -> swe-adapter): explicit deny",
        );
        assert_run_coverage(
            suite,
            "cargo-red",
            report,
            CARGO_TOOL,
            None,
            &cargo_paths,
            &cargo_paths,
        );
        assert_no_run(suite, "cargo-red", report, PY_TOOL);
    }

    let (head, _line) = cargo_dep_head(
        services,
        &cargo_repo,
        &cargo_base,
        "fixtures/DEP-002/green/cargo-dependency.toml",
        "allowed workspace dependency",
    )?;
    let review = review_record(&cargo_base, &head, &[CHECK_MANIFEST], "approved");
    let (exit, report) = check_protected_at(
        suite,
        services,
        &cargo_repo,
        "cargo-green",
        &cargo_base,
        &head,
        &[],
        Some(&review),
    )?;
    if let Some(report) = &report {
        suite.expect_exit("cargo-green-exit", exit, 0, "");
        assert_cfg(
            suite,
            "cargo-green",
            report,
            &[CHECK_MANIFEST],
            "advisory",
            "review approved",
        );
        assert_no_findings(suite, "cargo-green", report, "DEP-002");
        assert_run_coverage(
            suite,
            "cargo-green",
            report,
            CARGO_TOOL,
            None,
            &cargo_paths,
            &cargo_paths,
        );
        assert_no_run(suite, "cargo-green", report, PY_TOOL);
    }

    // An unchanged dependency graph over an equivalent head is
    // judged clean on the Cargo evidence alone.
    let head = head_with(&cargo_repo, &cargo_base, "unchanged graph", |repo| {
        repo.write("notes.txt", b"fixture note\n")
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &cargo_repo,
        "cargo-unchanged",
        &cargo_base,
        &head,
        &[],
        None,
    )?;
    if let Some(report) = &report {
        suite.expect_exit("cargo-unchanged-exit", exit, 0, "");
        assert_no_findings(suite, "cargo-unchanged", report, "DEP-002");
        assert_run_coverage(
            suite,
            "cargo-unchanged",
            report,
            CARGO_TOOL,
            None,
            &cargo_paths,
            &cargo_paths,
        );
        assert_no_run(suite, "cargo-unchanged", report, PY_TOOL);
    }

    let mut fixtures_after: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        fixtures_after.push(tracked(services, rel)?);
    }
    suite.check(
        "fixtures-unchanged",
        fixtures_after == fixtures_before,
        "tracked fixture bytes changed during the suite",
    );
    Ok(())
}

/// The tracked floor policy bytes with one tracked edge-policy
/// fragment merged after them.
fn merged_policy(services: &Services, fragment_rel: &str) -> Result<String, String> {
    let mut text = tracked_text(services, "fixtures/TST-006/base/.swe/policy.toml")?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push('\n');
    text.push_str(&tracked_text(services, fragment_rel)?);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn write_edge_modules(services: &Services, repo: &GitRepo) -> Result<(), String> {
    for module in ["x.py", "y.py", "z.py"] {
        let rel = format!("fixtures/DEP-002/base/src/{module}");
        repo.write(&format!("src/{module}"), &tracked(services, &rel)?)?;
    }
    Ok(())
}

/// Build the scratch Cargo base: tracked root and every member
/// manifest, the tracked catalog and pins, the tracked empty
/// exception grants, the real dogfood policy, and the fixture
/// workflow placed only inside this scratch repository.
fn write_cargo_base(services: &Services, repo: &GitRepo) -> Result<(), String> {
    repo.write("Cargo.toml", &tracked(services, "Cargo.toml")?)?;
    for rel in MEMBER_MANIFESTS {
        repo.write(rel, &tracked(services, rel)?)?;
    }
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
    repo.write(POLICY_PATH, &tracked(services, ".swe/policy.toml")?)?;
    repo.write(
        ".github/workflows/fixture-stage.yml",
        &tracked(services, "fixtures/TST-006/base/fixture-stage.yml")?,
    )?;
    Ok(())
}

/// One head over `base` whose member manifest gains exactly the
/// tracked dependency fragment inside its existing
/// `[dependencies]` table. Returns the head and the 1-based line
/// the fragment landed on.
fn cargo_dep_head(
    services: &Services,
    repo: &GitRepo,
    base: &str,
    fragment_rel: &str,
    message: &str,
) -> Result<(String, i64), String> {
    let manifest = tracked_text(services, CHECK_MANIFEST)?;
    let mut fragment = tracked_text(services, fragment_rel)?;
    if !fragment.ends_with('\n') {
        fragment.push('\n');
    }
    let header = "[dependencies]\n";
    let at = manifest
        .find(header)
        .ok_or_else(|| format!("tracked {CHECK_MANIFEST} has no [dependencies] table"))?;
    let line = i64::try_from(manifest[..at].matches('\n').count())
        .map_err(|_| "manifest line count overflow".to_string())?
        + 2;
    let mut modified = String::with_capacity(manifest.len() + fragment.len());
    modified.push_str(&manifest[..at + header.len()]);
    modified.push_str(&fragment);
    modified.push_str(&manifest[at + header.len()..]);
    let head = head_with(repo, base, message, |repo| {
        repo.write(CHECK_MANIFEST, modified.as_bytes())
    })?;
    Ok((head, line))
}

fn run_strings(run: &Value, key: &str) -> Vec<String> {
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
}

/// Assert no run carries the given tool name.
fn assert_no_run(suite: &mut Suite, name: &str, report: &Value, tool: &str) {
    suite.check(
        &format!("{name}-no-{tool}-run"),
        run_by_tool(report, tool).is_none(),
        &format!(
            "unexpected {tool} run; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}
