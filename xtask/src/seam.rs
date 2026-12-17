//! Seam gate suite.
//!
//! Builds `aw-swe` from this checkout and judges real Git
//! fixture repositories whose approved scope manifest declares
//! a use case: derivation of a seam draft from a reference diff,
//! the seam leg over candidate heads (allow, deny, exclude,
//! rename/copy ends, missing seam, no use case, widening), and
//! two-language `doctor --coverage` over the shared floor base
//! with each language on its own workflow path. Every case
//! asserts its exit code plus the JSON evidence: exact findings,
//! required runs, reasons, and counters.
//!
//! Exit codes: 0 when every assertion matched, 1 when the binary
//! ran but its exit or payload mismatched, 2 when a case could
//! not be built or run at all (missing Git, pinned Ruff, Pyright,
//! or Python interpreter, an unset or invalid
//! `AW_SWE_TEST_WRONG_RUFF`, an unresolvable pinned Rust
//! toolchain, a failed build or spawn, or a fixture that cannot
//! be committed). A CLI case that exits with its expected code
//! -- including expected negative exits 1 and 2 -- never fails
//! the suite by itself. This suite calls only its own cases
//! through the prepared entry; it does not chain the older gates
//! or invoke nested Cargo beyond the product's own native legs.

use std::fs;

use serde_json::Value;

use crate::docs;
use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::head_with;
use crate::python_floor::{
    assert_doctor_covered, checked_pyright, checked_python, coverage_row, doctor_coverage_at,
    tracked, tracked_text,
};
use crate::release_support::{
    GitRepo, Services, Suite, build_aw_swe, checked_tools, parse_json, run_aw, services_for,
    unique_scratch_root,
};
use crate::rust_floor::{assert_rust_row_covered, checked_rust_toolchain, write_rust_floor_base};

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!("seam: ok ({} checks executed and matched)", suite.checks());
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("seam: FAILED {failure}");
            }
            eprintln!(
                "seam: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("seam: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let tools = checked_tools(true)?;
    let pyright_exe = checked_pyright()?;
    let python_exe = checked_python()?;
    checked_rust_toolchain(&root)?;
    let wrong_ruff = tools
        .wrong_ruff_exe
        .clone()
        .ok_or_else(|| "wrong-version Ruff was not validated during preflight".to_string())?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("seam")?;
    let _guard = crate::release_support::ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let mut services = services_for(root, aw_exe, &tools, wrong_ruff, scratch_root);
    services.pyright_exe = Some(pyright_exe);
    services.python_exe = Some(python_exe);
    run_prepared(&services)
}

/// Run the seam cases over shared setup: the caller supplies the
/// checkout root, the built `aw-swe` artifact, the probed tools
/// (including the validated Pyright executable, Python
/// interpreter, and wrong-version Ruff counter-proof), and this
/// suite's scratch namespace in `services`. The pinned Rust
/// toolchain named by the checkout's `rust-toolchain.toml` is
/// resolved and probed here as well, because the doctor cases
/// reuse the two-language floor base. Failure classification is
/// unchanged: `Err` is infrastructure, a returned suite with
/// failures is evidence mismatch.
pub(crate) fn run_prepared(services: &Services) -> Result<Suite, String> {
    if services.pyright_exe.is_none() || services.python_exe.is_none() {
        return Err(
            "pinned Pyright and the Python interpreter were not validated during preflight"
                .to_string(),
        );
    }
    checked_rust_toolchain(&services.root)?;
    let mut suite = Suite::new("seam");
    crate::seam_cases::run_cases(&mut suite, services)?;
    Ok(suite)
}

pub(crate) const TASK: &str = "task-parser";
pub(crate) const UC: &str = "add-parser-variant";
pub(crate) const SEAM_REL: &str = ".swe/seams/add-parser-variant.toml";
const MANIFEST_REL: &str = ".swe/scope/task-parser.toml";

/// One approved snapshot to commit: the manifest fields scope
/// init cannot take from the fixture alone.
pub(crate) struct Approval<'a> {
    pub(crate) uc: Option<&'a str>,
    pub(crate) allow: &'a [&'a str],
    pub(crate) forbid: &'a str,
    pub(crate) extension: Option<&'a str>,
    pub(crate) extra_allow: Option<&'a str>,
}

pub(crate) fn plain_approval<'a>(
    uc: Option<&'a str>,
    allow: &'a [&'a str],
    forbid: &'a str,
) -> Approval<'a> {
    Approval {
        uc,
        allow,
        forbid,
        extension: None,
        extra_allow: None,
    }
}

/// Run scope init as the approving harness and commit the
/// manifest (plus any approval edit) as the approved snapshot
/// later checks are judged against.
pub(crate) fn approve(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    tag: &str,
    base: &str,
    approval: Approval,
) -> Result<Option<String>, String> {
    let mut args: Vec<String> = [
        "scope",
        "init",
        "--task",
        TASK,
        "--base",
        base,
        "--plan",
        "plan.md",
        "--section",
        "Task scope",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for glob in approval.allow {
        args.push("--allow".to_string());
        args.push(glob.to_string());
    }
    args.push("--forbid".to_string());
    args.push(approval.forbid.to_string());
    if let Some(uc) = approval.uc {
        args.push("--uc".to_string());
        args.push(uc.to_string());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let init = run_aw(services, &repo.root, &refs, &[])?;
    suite.expect_exit(&format!("{tag}-init"), init.exit, 0, &init.combined());
    if init.exit != 0 {
        return Ok(None);
    }
    if approval.extra_allow.is_some() || approval.extension.is_some() {
        let manifest_path = repo.root.join(MANIFEST_REL);
        let mut text = fs::read_to_string(&manifest_path)
            .map_err(|err| format!("could not read manifest for approval edit: {err}"))?;
        if let Some(glob) = approval.extra_allow {
            text = text.replacen("allow = [", &format!("allow = [\n    \"{glob}\","), 1);
        }
        if let Some(extension) = approval.extension {
            text.push_str(extension);
        }
        repo.write(MANIFEST_REL, text.as_bytes())?;
    }
    Ok(Some(repo.commit_all(&format!("{tag} approval"))?))
}

/// Approve a seam variant at the base, optionally carrying a
/// reasoned extension record in the committed manifest.
pub(crate) fn approve_seam_at(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    base: &str,
    tag: &str,
    seam: &str,
    extension: Option<&str>,
) -> Result<Option<String>, String> {
    repo.reset_hard(base)?;
    repo.write(SEAM_REL, seam.as_bytes())?;
    let mut approval = plain_approval(Some(UC), &["src/**", SEAM_REL], "plan.md");
    approval.extension = extension;
    approve(suite, services, repo, tag, base, approval)
}

const C_RS: &str = "src/c.rs";
const COLLECTION_TOKENS: [&str; 5] = [
    "stage:rust-unit",
    "job:test",
    "step:cargo-test",
    "feature:fixture",
    "target:any",
];
const COLLECTION_TARGETS: [&str; 2] = ["src/lib.rs", "tests/fixture_test.rs"];
const GRAPH_PATHS: [&str; 4] = ["src/a.rs", "src/b.rs", "src/c.rs", "src/lib.rs"];

/// Two-language `doctor --coverage` over the shared floor base:
/// the Python floor on its workflow, the Rust floor on a
/// different workflow path, so rows stay attributable per
/// language. The clean pair covers all six rows; one broken
/// axis gaps only its own language.
pub(crate) fn doctor_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let bytes = |rel: &str| tracked(services, rel);
    let text = |rel: &str| tracked_text(services, rel);
    let base_c = text("fixtures/rust-floor/base/src/c.rs")?;
    let note_c = mutate(
        &base_c,
        "    3\n",
        "    // fixture note\n    3\n",
        "base c.rs body",
    )?;
    let cargo_toml = text("fixtures/rust-floor/base/Cargo.toml")?;
    let broken_toml = mutate(
        &cargo_toml,
        "name = \"rust-floor-fixture\"\n",
        "",
        "fixture manifest name",
    )?;
    let green_a = bytes("fixtures/DEP-001/green/src/a.py")?;
    let green_sample = bytes("fixtures/SUP-001/green/sample.py")?;

    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "seam-doctor")?;
    write_rust_floor_base(services, &repo)?;
    let base = repo.commit_all("seam doctor base")?;

    let clean_head = head_with(&repo, &base, "doctor clean head", |repo| {
        repo.write("src/a.py", &green_a)?;
        repo.write("src/sample.py", &green_sample)?;
        repo.write(C_RS, note_c.as_bytes())
    })?;
    let out = doctor_coverage_at(services, &repo, &base, &clean_head, &[])?;
    suite.expect_exit("seam-doctor-clean-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "seam-doctor-clean", &out.stdout) {
        assert_doctor_covered(suite, &report, &base, &clean_head);
        let rows = report
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        suite.check(
            "seam-doctor-clean-row-count",
            rows.len() == 7,
            &format!(
                "expected seven coverage rows; rows: {:?}",
                Value::Array(rows.clone())
            ),
        );
        assert_rust_row_covered(suite, &report, "DEP-001", &GRAPH_PATHS, &GRAPH_PATHS);
        assert_rust_row_covered(
            suite,
            &report,
            "TST-006",
            &COLLECTION_TOKENS,
            &COLLECTION_TARGETS,
        );
        assert_rust_row_covered(suite, &report, "SUP-001", &[C_RS], &[C_RS]);
    }

    // One broken axis gaps only its own language rows; the
    // other language stays covered on its own workflow.
    let gap_head = head_with(&repo, &base, "doctor rust gap head", |repo| {
        repo.write("src/a.py", &green_a)?;
        repo.write("src/sample.py", &green_sample)?;
        repo.write(C_RS, note_c.as_bytes())?;
        repo.write("Cargo.toml", broken_toml.as_bytes())
    })?;
    let out = doctor_coverage_at(services, &repo, &base, &gap_head, &[])?;
    suite.expect_exit("seam-doctor-rust-gap-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "seam-doctor-rust-gap", &out.stdout) {
        assert_row_gap(suite, "seam-doctor-rust-gap", &report, "TST-006", "rust");
        for rule in ["DEP-001", "TST-006", "SUP-001", "SUP-003"] {
            assert_row_covered_status(suite, "seam-doctor-rust-gap", &report, rule, "python");
        }
        suite.check(
            "seam-doctor-rust-gap-exit-code",
            report.get("exit_code").and_then(Value::as_i64) == Some(2),
            &format!(
                "expected coverage exit_code 2; got {}",
                report.get("exit_code").cloned().unwrap_or(Value::Null)
            ),
        );
    }
    Ok(())
}

fn assert_row_gap(suite: &mut Suite, name: &str, report: &Value, rule: &str, language: &str) {
    let row = coverage_row(report, rule, language);
    suite.check(
        &format!("{name}-{language}-{rule}-gap"),
        row.is_some_and(|row| {
            row.get("status").and_then(Value::as_str) == Some("gap")
                && row
                    .get("gaps")
                    .and_then(Value::as_array)
                    .is_some_and(|gaps| !gaps.is_empty())
        }),
        &format!(
            "expected a {language} {rule} gap row with reasons; rows: {}",
            report.get("rows").cloned().unwrap_or(Value::Null)
        ),
    );
}

fn assert_row_covered_status(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    language: &str,
) {
    let row = coverage_row(report, rule, language);
    suite.check(
        &format!("{name}-{language}-{rule}-covered"),
        row.is_some_and(|row| row.get("status").and_then(Value::as_str) == Some("covered")),
        &format!(
            "expected a covered {language} {rule} row; rows: {}",
            report.get("rows").cloned().unwrap_or(Value::Null)
        ),
    );
}
