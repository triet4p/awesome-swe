//! Doctor gate cases: catalog linting, fixture replays, lifecycle
//! transitions, retirement counters, the Ruff pin boundary, and
//! exception-grant data at caller-chosen snapshots, all through the
//! real binary over mutated copies of the shipped catalog.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::scope_registry::{
    CmdOut, GitRepo, Services, Suite, copy_tree, parse_json, run_aw, snapshot_rules,
};
use crate::scope_registry_cases::{diag_codes, has_error_diag, replay_pattern};

// ---------------------------------------------------------------------
// Doctor cases.

fn fresh_catalog(services: &Services, name: &str) -> Result<PathBuf, String> {
    let dest = services.scratch_root.join("catalogs").join(name);
    copy_tree(&services.root.join("rules"), &dest.join("rules"))?;
    copy_tree(&services.root.join("fixtures"), &dest.join("fixtures"))?;
    Ok(dest)
}

fn rule_text(catalog: &Path, rule: &str) -> Result<String, String> {
    let path = catalog.join("rules").join(format!("{rule}.toml"));
    fs::read_to_string(&path).map_err(|err| format!("could not read {}: {err}", path.display()))
}

fn write_rule(catalog: &Path, rule: &str, text: &str) -> Result<(), String> {
    let path = catalog.join("rules").join(format!("{rule}.toml"));
    fs::write(&path, text).map_err(|err| format!("could not write {}: {err}", path.display()))
}

fn mutate(text: &str, needle: &str, replacement: &str, what: &str) -> Result<String, String> {
    if !text.contains(needle) {
        return Err(format!(
            "fixture shape changed: {what} needle {needle:?} not found"
        ));
    }
    Ok(text.replacen(needle, replacement, 1))
}

fn doctor(
    services: &Services,
    catalog: &Path,
    previous: Option<&Path>,
    counters: Option<&Path>,
    exceptions: Option<(&Path, &str, &Path)>,
    env_overrides: &[(&str, OsString)],
) -> Result<CmdOut, String> {
    let mut own_args: Vec<String> = vec![
        "doctor".to_string(),
        "--catalog".to_string(),
        catalog.to_string_lossy().into_owned(),
        "--json".to_string(),
    ];
    if let Some(prev) = previous {
        own_args.push("--previous-catalog".to_string());
        own_args.push(prev.to_string_lossy().into_owned());
    }
    if let Some(file) = counters {
        own_args.push("--counters".to_string());
        own_args.push(file.to_string_lossy().into_owned());
    }
    let cwd: PathBuf = match exceptions {
        Some((file, snapshot_ref, cwd)) => {
            own_args.push("--exceptions".to_string());
            own_args.push(file.to_string_lossy().into_owned());
            own_args.push("--exceptions-ref".to_string());
            own_args.push(snapshot_ref.to_string());
            cwd.to_path_buf()
        }
        None => services.root.clone(),
    };
    let refs: Vec<&str> = own_args.iter().map(String::as_str).collect();
    run_aw(services, &cwd, &refs, env_overrides)
}

fn doctor_json(suite: &mut Suite, name: &str, out: &CmdOut) -> Option<Value> {
    parse_json(suite, name, &out.stdout)
}

pub(crate) fn doctor_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    // Shipped catalog: clean lint, every active rule replays red/green.
    let shipped = doctor(services, &services.root, None, None, None, &[])?;
    suite.expect_exit("doctor-shipped-exit", shipped.exit, 0, &shipped.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-shipped", &shipped) {
        suite.check(
            "doctor-shipped-no-errors",
            !has_error_diag(&outcome),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
        suite.check(
            "doctor-shipped-replays",
            replay_pattern(&outcome, "SUP-001") == Some((true, true, true, false))
                && replay_pattern(&outcome, "SCP-001") == Some((true, true, true, false))
                && replay_pattern(&outcome, "SUP-002") == Some((true, true, true, false)),
            &format!(
                "SUP {:?} SCP {:?} SUP2 {:?}",
                replay_pattern(&outcome, "SUP-001"),
                replay_pattern(&outcome, "SCP-001"),
                replay_pattern(&outcome, "SUP-002")
            ),
        );
    }

    // Unknown keys, root and nested, warn but never fail or mask.
    let unknown = fresh_catalog(services, "doctor-unknown")?;
    let text = mutate(
        &rule_text(&unknown, "SUP-001")?,
        "binding = { gate =",
        "binding = { bogus_nested = true, gate =",
        "unknown-key nested",
    )?;
    write_rule(&unknown, "SUP-001", &format!("{text}\nbogus_key = 1\n"))?;
    let out = doctor(services, &unknown, None, None, None, &[])?;
    suite.expect_exit("doctor-unknown-key-exit", out.exit, 0, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-unknown-key", &out) {
        suite.check(
            "doctor-unknown-key-diagnostic",
            diag_codes(&outcome).contains("unknown-key"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }

    // Unknown key plus a real error: both are reported, exit 1.
    let duplicate = fresh_catalog(services, "doctor-duplicate")?;
    fs::copy(
        duplicate.join("rules/SUP-001.toml"),
        duplicate.join("rules/SUP-001-copy.toml"),
    )
    .map_err(|err| format!("could not duplicate rule file: {err}"))?;
    let scp_text = format!("{}\nbogus_key = 1\n", rule_text(&duplicate, "SCP-001")?);
    write_rule(&duplicate, "SCP-001", &scp_text)?;
    let out = doctor(services, &duplicate, None, None, None, &[])?;
    suite.expect_exit("doctor-duplicate-exit", out.exit, 1, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-duplicate", &out) {
        let codes = diag_codes(&outcome);
        suite.check(
            "doctor-duplicate-diagnostics",
            codes.contains("duplicate-id") && codes.contains("unknown-key"),
            &format!("diagnostics: {codes:?}"),
        );
    }

    // Orphan verifier binding.
    let orphan = fresh_catalog(services, "doctor-orphan")?;
    let text = mutate(
        &rule_text(&orphan, "SCP-001")?,
        "verifier = \"check:scope/paths\"",
        "verifier = \"check:bogus/x\"",
        "orphan verifier",
    )?;
    write_rule(&orphan, "SCP-001", &text)?;
    let out = doctor(services, &orphan, None, None, None, &[])?;
    suite.expect_exit("doctor-orphan-exit", out.exit, 1, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-orphan", &out) {
        suite.check(
            "doctor-orphan-diagnostic",
            diag_codes(&outcome).contains("orphan-rule"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }

    // Missing fixture tree.
    let missing = fresh_catalog(services, "doctor-missing")?;
    fs::remove_dir_all(missing.join("fixtures/SCP-001/red"))
        .map_err(|err| format!("could not remove red fixture: {err}"))?;
    let out = doctor(services, &missing, None, None, None, &[])?;
    suite.expect_exit("doctor-missing-fixture-exit", out.exit, 1, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-missing-fixture", &out) {
        suite.check(
            "doctor-missing-fixture-diagnostic",
            diag_codes(&outcome).contains("missing-fixture"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }

    // Unbound gate.
    let unbound = fresh_catalog(services, "doctor-unbound")?;
    let text = mutate(
        &rule_text(&unbound, "SCP-001")?,
        "gate = \"pre-commit\"",
        "gate = \"\"",
        "unbound gate",
    )?;
    write_rule(&unbound, "SCP-001", &text)?;
    let out = doctor(services, &unbound, None, None, None, &[])?;
    suite.expect_exit("doctor-unbound-exit", out.exit, 1, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-unbound", &out) {
        suite.check(
            "doctor-unbound-diagnostic",
            diag_codes(&outcome).contains("unbound"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }

    // Red payload replaced by the green payload: replay must fail,
    // and doctor must not touch the catalog it was given.
    let failing = fresh_catalog(services, "doctor-failing")?;
    let red_dir = failing.join("fixtures/SCP-001/red");
    fs::remove_dir_all(&red_dir).map_err(|err| format!("could not remove red fixture: {err}"))?;
    copy_tree(&failing.join("fixtures/SCP-001/green"), &red_dir)?;
    let before = snapshot_rules(&failing.join("rules"))?;
    let out = doctor(services, &failing, None, None, None, &[])?;
    let after = snapshot_rules(&failing.join("rules"))?;
    suite.expect_exit("doctor-failing-fixture-exit", out.exit, 1, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-failing-fixture", &out) {
        suite.check(
            "doctor-failing-fixture-diagnostic",
            diag_codes(&outcome).contains("failing-fixture"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }
    suite.check(
        "doctor-does-not-mutate-catalog",
        before == after,
        "doctor changed the catalog snapshot it was linting",
    );

    transition_cases(suite, services, &failing)?;
    pin_and_grant_cases(suite, services)?;

    // Advisory rule bound as required is a catalog error.
    let advisory = fresh_catalog(services, "doctor-advisory")?;
    let text = mutate(
        &rule_text(&advisory, "SUP-001")?,
        "kind = \"hard\"",
        "kind = \"advisory\"",
        "advisory kind",
    )?;
    write_rule(&advisory, "SUP-001", &text)?;
    let out = doctor(services, &advisory, None, None, None, &[])?;
    suite.expect_exit(
        "doctor-advisory-required-exit",
        out.exit,
        1,
        &out.combined(),
    );
    if let Some(outcome) = doctor_json(suite, "doctor-advisory-required", &out) {
        suite.check(
            "doctor-advisory-required-error",
            has_error_diag(&outcome),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }
    Ok(())
}

fn transition_cases(suite: &mut Suite, services: &Services, failing: &Path) -> Result<(), String> {
    // Promotion draft -> active is accepted only with real replay.
    let prev_draft = fresh_catalog(services, "prev-promotion")?;
    let text = mutate(
        &rule_text(&prev_draft, "SUP-001")?,
        "status = \"active\"",
        "status = \"draft\"",
        "draft status",
    )?;
    write_rule(&prev_draft, "SUP-001", &text)?;
    let out = doctor(services, &services.root, Some(&prev_draft), None, None, &[])?;
    suite.expect_exit("doctor-promotion-exit", out.exit, 0, &out.combined());

    // The same promotion with a red payload that does not fire.
    let out = doctor(services, failing, Some(&prev_draft), None, None, &[])?;
    suite.expect_exit(
        "doctor-promotion-red-not-fire-exit",
        out.exit,
        1,
        &out.combined(),
    );

    // Valid supersession: active -> deprecated with superseded_by.
    let prev_shipped = fresh_catalog(services, "prev-supersession")?;
    let superseded = fresh_catalog(services, "doctor-superseded")?;
    let text = mutate(
        &rule_text(&superseded, "SCP-001")?,
        "status = \"active\"",
        "status = \"deprecated\"",
        "deprecated status",
    )?;
    write_rule(
        &superseded,
        "SCP-001",
        &format!("{text}\nsuperseded_by = \"SUP-001\"\n"),
    )?;
    let out = doctor(services, &superseded, Some(&prev_shipped), None, None, &[])?;
    suite.expect_exit("doctor-supersession-exit", out.exit, 0, &out.combined());

    // Retirement: dead needs a full window of consecutive clean,
    // completed evaluations for the same rule.
    let dead = fresh_catalog(services, "doctor-dead")?;
    let text = mutate(
        &rule_text(&dead, "SCP-001")?,
        "status = \"active\"",
        "status = \"dead\"",
        "dead status",
    )?;
    write_rule(&dead, "SCP-001", &text)?;
    let work = services.scratch_root.join("work");
    fs::create_dir_all(&work)
        .map_err(|err| format!("could not create {}: {err}", work.display()))?;
    let clean: Vec<Value> = (0..10)
        .map(|_| {
            json!({
                "rule_id": "SCP-001",
                "project": "aw-swe",
                "rule_version": "1",
                "outcome": {"completed": {"fired": 0}}
            })
        })
        .collect();
    let stats_ok = work.join("stats-ok.json");
    fs::write(
        &stats_ok,
        serde_json::to_string(&clean).map_err(|err| format!("could not encode counters: {err}"))?,
    )
    .map_err(|err| format!("could not write {}: {err}", stats_ok.display()))?;
    let out = doctor(
        services,
        &dead,
        Some(&prev_shipped),
        Some(&stats_ok),
        None,
        &[],
    )?;
    suite.expect_exit("doctor-dead-sufficient-exit", out.exit, 0, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-dead-sufficient", &out) {
        suite.check(
            "doctor-dead-diagnostic",
            diag_codes(&outcome).contains("dead"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }

    let mut broken = clean.clone();
    broken.push(json!({
        "rule_id": "SCP-001",
        "project": "aw-swe",
        "rule_version": "1",
        "outcome": {"completed": {"fired": 1}}
    }));
    let stats_bad = work.join("stats-bad.json");
    fs::write(
        &stats_bad,
        serde_json::to_string(&broken)
            .map_err(|err| format!("could not encode counters: {err}"))?,
    )
    .map_err(|err| format!("could not write {}: {err}", stats_bad.display()))?;
    let out = doctor(
        services,
        &dead,
        Some(&prev_shipped),
        Some(&stats_bad),
        None,
        &[],
    )?;
    suite.expect_exit(
        "doctor-dead-insufficient-exit",
        out.exit,
        1,
        &out.combined(),
    );
    if let Some(outcome) = doctor_json(suite, "doctor-dead-insufficient", &out) {
        suite.check(
            "doctor-dead-insufficient-diagnostic",
            diag_codes(&outcome).contains("invalid-transition"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }

    // Active -> draft is not a legal transition.
    let wrong = fresh_catalog(services, "doctor-wrong-transition")?;
    let text = mutate(
        &rule_text(&wrong, "SCP-001")?,
        "status = \"active\"",
        "status = \"draft\"",
        "draft status",
    )?;
    write_rule(&wrong, "SCP-001", &text)?;
    let out = doctor(services, &wrong, Some(&prev_shipped), None, None, &[])?;
    suite.expect_exit("doctor-wrong-transition-exit", out.exit, 1, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-wrong-transition", &out) {
        suite.check(
            "doctor-wrong-transition-diagnostic",
            diag_codes(&outcome).contains("invalid-transition"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }
    Ok(())
}

fn pin_and_grant_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    // Wrong Ruff version first on PATH: the required replay cannot
    // complete, so doctor exits 2 and no fixture is recognized.
    let wrong_dir = services
        .wrong_ruff_exe
        .parent()
        .ok_or_else(|| "wrong Ruff path has no parent directory".to_string())?
        .to_path_buf();
    let mut path_entries = vec![wrong_dir];
    path_entries.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let path_value = env::join_paths(&path_entries)
        .map_err(|err| format!("could not build PATH for pin case: {err}"))?;
    let overrides: Vec<(&str, OsString)> = vec![
        ("PATH", path_value),
        (
            "AW_SWE_TEST_WRONG_RUFF",
            services.wrong_ruff_exe.clone().into_os_string(),
        ),
    ];
    let out = doctor(services, &services.root, None, None, None, &overrides)?;
    suite.expect_exit("doctor-wrong-pin-exit", out.exit, 2, &out.combined());
    if let Some(outcome) = doctor_json(suite, "doctor-wrong-pin", &out) {
        suite.check(
            "doctor-wrong-pin-diagnostic",
            diag_codes(&outcome).contains("version_mismatch"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
        suite.check(
            "doctor-wrong-pin-replay-incomplete",
            replay_pattern(&outcome, "SUP-001")
                .is_some_and(|(red_complete, _, _, _)| !red_complete),
            &format!("SUP replay: {:?}", replay_pattern(&outcome, "SUP-001")),
        );
    }

    // Exception grants: data only, read at the caller's snapshot
    // ref. Missing approval is a shape error; complete records
    // earn a grant-data-valid note and nothing more.
    let grant_repo = GitRepo::create(&services.git_exe, &services.scratch_root, "doctor-grants")?;
    grant_repo.write("src/x.py", b"VALUE = 1\n")?;
    grant_repo.write("reviews/ref.md", b"# Review reference\n")?;
    let grant_text = |rule: &str, expiry: &str, approval: Option<&str>| {
        let approval_line = approval.map_or_else(String::new, |a| format!("approval = \"{a}\"\n"));
        format!(
            "[[grants]]\nrule = \"{rule}\"\ntarget = \"src/x.py\"\nrationale = \"r\"\n\
             expiry = \"{expiry}\"\n{approval_line}"
        )
    };
    let grant_cases: Vec<(&str, String, i32, &str)> = vec![
        (
            "doctor-grant-missing-approval",
            grant_text("SUP-001", "2099-12-31", None),
            1,
            "invalid-grant-shape",
        ),
        (
            "doctor-grant-data-valid",
            grant_text("SUP-001", "2099-12-31", Some("reviews/ref.md")),
            0,
            "grant-data-valid",
        ),
        (
            "doctor-grant-unknown-rule",
            grant_text("NOPE-9", "2099-12-31", Some("reviews/ref.md")),
            1,
            "invalid-grant-reference",
        ),
        (
            "doctor-grant-expired",
            grant_text("SUP-001", "2000-01-01", Some("reviews/ref.md")),
            1,
            "stale-grant",
        ),
    ];
    let mut grant_refs: Vec<String> = Vec::new();
    for (name, text, expected_exit, expected_code) in &grant_cases {
        grant_repo.write(".swe/exceptions.toml", text.as_bytes())?;
        let snapshot_ref = grant_repo.commit_all("grant snapshot")?;
        let out = doctor(
            services,
            &services.root,
            None,
            None,
            Some((
                Path::new(".swe/exceptions.toml"),
                &snapshot_ref,
                &grant_repo.root,
            )),
            &[],
        )?;
        suite.expect_exit(
            &format!("{name}-exit"),
            out.exit,
            *expected_exit,
            &out.combined(),
        );
        if let Some(outcome) = doctor_json(suite, name, &out) {
            suite.check(
                &format!("{name}-diagnostic"),
                diag_codes(&outcome).contains(*expected_code),
                &format!("diagnostics: {:?}", diag_codes(&outcome)),
            );
        }
        grant_refs.push(snapshot_ref);
    }
    // A dirty worktree edit never changes the snapshot that is read.
    grant_repo.write(".swe/exceptions.toml", b"garbage = [\n")?;
    let out = doctor(
        services,
        &services.root,
        None,
        None,
        Some((
            Path::new(".swe/exceptions.toml"),
            &grant_refs[1],
            &grant_repo.root,
        )),
        &[],
    )?;
    suite.expect_exit(
        "doctor-grant-snapshot-not-worktree-exit",
        out.exit,
        0,
        &out.combined(),
    );
    if let Some(outcome) = doctor_json(suite, "doctor-grant-snapshot-not-worktree", &out) {
        suite.check(
            "doctor-grant-snapshot-not-worktree-diagnostic",
            diag_codes(&outcome).contains("grant-data-valid"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }
    // An unresolvable snapshot ref is incomplete (2), as is a lone flag.
    let out = doctor(
        services,
        &services.root,
        None,
        None,
        Some((
            Path::new(".swe/exceptions.toml"),
            "no-such-ref",
            &grant_repo.root,
        )),
        &[],
    )?;
    suite.expect_exit(
        "doctor-grant-unresolved-ref-exit",
        out.exit,
        2,
        &out.combined(),
    );
    if let Some(outcome) = doctor_json(suite, "doctor-grant-unresolved-ref", &out) {
        suite.check(
            "doctor-grant-unresolved-ref-diagnostic",
            diag_codes(&outcome).contains("unresolved-exceptions-snapshot"),
            &format!("diagnostics: {:?}", diag_codes(&outcome)),
        );
    }
    let catalog_arg = services.root.to_string_lossy().into_owned();
    let lone_args: Vec<String> = vec![
        "doctor".to_string(),
        "--catalog".to_string(),
        catalog_arg,
        "--exceptions".to_string(),
        ".swe/exceptions.toml".to_string(),
        "--json".to_string(),
    ];
    let lone_refs: Vec<&str> = lone_args.iter().map(String::as_str).collect();
    let out = run_aw(services, &grant_repo.root, &lone_refs, &[])?;
    suite.expect_exit("doctor-grant-lone-flag-exit", out.exit, 2, &out.combined());
    Ok(())
}
