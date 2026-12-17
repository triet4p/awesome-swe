//! Cases for the change-hygiene gate: real fixture commits whose
//! base declares hygiene, judged by the real binary in
//! protected-inputs mode and through `doctor --coverage` where a
//! case combines the Python floor. Heads are assembled from the
//! tracked base/red/green overlays, changing only the predicate
//! under proof; generated scratch backgrounds (counted lines,
//! spliced inert canaries, a pre-existing denied path) exist only
//! inside the Git scratch repositories. A fixture that cannot be
//! read or committed, or a child that cannot be spawned, is
//! infrastructure (suite exit 2); a child that runs but returns an
//! unexpected exit or payload is evidence (suite exit 1).

use std::{fs, path::Path};

use serde_json::Value;

use crate::change_hygiene::{
    assert_budget_finding, assert_budget_oid, assert_gitleaks_run, assert_hyg001, assert_hyg002,
    assert_hyg004, assert_no_canary, assert_no_hygiene, assert_no_run, assert_run_status,
    check_hygiene_at, check_hygiene_text_at, count_finding, expect, fine_grained_canary, floor,
    generated_lines, github_pat_canary, hygiene_policy_text, hygiene_subsection, protected,
    row_ids, run_reason, splice_canary, tracked, tracked_text, write_hygiene_base,
};
use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::{
    assert_cfg, assert_pair, check_protected_at, head_with, review_record, write_base,
};
use crate::python_floor::{
    assert_doctor_covered, assert_no_findings, coverage_row, doctor_coverage_at,
    gitleaks_less_path, write_floor_base,
};
use crate::release_support::{GitRepo, Services, Suite, parse_json};

pub(crate) fn run_cases(
    suite: &mut Suite,
    services: &Services,
    pyright_exe: &Path,
) -> Result<(), String> {
    let fixture_rels = [
        "fixtures/SCP-002/red/added-lines.txt",
        "fixtures/SCP-002/green/added-lines.txt",
        "fixtures/HYG-001/base/.swe/policy.toml",
        "fixtures/HYG-001/red/config/settings.toml",
        "fixtures/HYG-001/green/config/settings.toml",
        "fixtures/HYG-002/red/config/settings.env",
        "fixtures/HYG-002/green/config/settings.env",
        "fixtures/HYG-004/red/build/local.txt",
        "fixtures/HYG-004/green/build/shipped.txt",
    ];
    let mut before: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        before.push(tracked(services, rel)?);
    }
    let parse_count = |rel: &str| -> Result<u64, String> {
        tracked_text(services, rel)?
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("tracked file {rel} does not declare a line count"))
    };
    let (clean_count, red_count) = (parse_count(fixture_rels[1])?, parse_count(fixture_rels[0])?);
    if clean_count >= red_count {
        return Err("SCP-002 fixture counts do not bracket the budgets".to_string());
    }
    let hyg001_red = tracked_text(services, "fixtures/HYG-001/red/config/settings.toml")?;
    let hyg001_green = tracked(services, "fixtures/HYG-001/green/config/settings.toml")?;
    let hyg002_red_text = tracked_text(services, "fixtures/HYG-002/red/config/settings.env")?;
    let hyg002_green = tracked(services, "fixtures/HYG-002/green/config/settings.env")?;
    let hyg004_red = tracked(services, "fixtures/HYG-004/red/build/local.txt")?;
    let hyg004_green = tracked(services, "fixtures/HYG-004/green/build/shipped.txt")?;
    let pat_canary = github_pat_canary();
    let fine_canary = fine_grained_canary();
    let pat_env = splice_canary(&hyg002_red_text, &pat_canary)?;
    let fine_env = splice_canary(&hyg002_red_text, &fine_canary)?;
    let allow_env = format!(
        "{} # gitleaks:allow\n",
        String::from_utf8_lossy(&pat_env).trim_end()
    );
    let allow_env_bytes = allow_env.as_bytes().to_vec();
    // Fixture repository: the base declares hygiene.
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "change-hygiene")?;
    write_hygiene_base(services, &repo)?;
    let base = repo.commit_all("fixture base")?;
    suite.check(
        "base-full-oid",
        base.len() == 40 && base.bytes().all(|b| b.is_ascii_hexdigit()),
        &format!("expected a full SHA-1 base OID; got {base}"),
    );
    // Per-commit budget: tracked counts bracket the bands; the
    // adjacent generated counts prove both advisory edges.
    for (count, expected, severity) in [
        (clean_count, 0, None),
        (clean_count + 1, 0, Some("advisory")),
        (red_count - 1, 0, Some("advisory")),
        (red_count, 1, Some("error")),
    ] {
        let name = format!("scp-{count}");
        let head = head_with(&repo, &base, &format!("budget {count}"), |repo| {
            repo.write("added-lines.txt", &generated_lines(count, "budget"))
        })?;
        let out = check_hygiene_at(suite, services, &repo, &name, &base, &head, &[])?;
        if let Some(report) = expect(suite, &name, &out, expected, &base, &head) {
            match severity {
                Some(severity) => {
                    assert_budget_finding(suite, &name, report, &head, count, severity)
                }
                None => count_finding(suite, &name, report, "SCP-002", 0),
            }
            for rule in ["HYG-001", "HYG-002", "HYG-004"] {
                assert_no_findings(suite, &name, report, rule);
            }
            assert_run_status(suite, &name, report, "commit-budget", "completed");
        }
    }

    // A blocking commit later reverted still blocks at its own OID.
    let revert_first = head_with(&repo, &base, "budget blocker", |repo| {
        repo.write("added-lines.txt", &generated_lines(red_count, "budget"))
    })?;
    let revert_head = head_with(&repo, &revert_first, "budget revert", |repo| {
        repo.write("added-lines.txt", b"reverted\n")
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "scp-revert",
        &base,
        &revert_head,
        &[],
    )?;
    if let Some(report) = expect(suite, "scp-revert", &out, 1, &base, &revert_head) {
        assert_budget_finding(
            suite,
            "scp-revert",
            report,
            &revert_first,
            red_count,
            "error",
        );
    }

    // Three clean commits whose sum exceeds the limit stay clean.
    let mut current = base.clone();
    let mut content: Vec<u8> = Vec::new();
    for chunk in 1..=3u64 {
        content.extend(generated_lines(
            clean_count - 100,
            &format!("budget-chunk{chunk}"),
        ));
        let next = content.clone();
        current = head_with(&repo, &current, &format!("budget chunk {chunk}"), |repo| {
            repo.write("added-lines.txt", &next)
        })?;
    }
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "scp-three-chunks",
        &base,
        &current,
        &[],
    )?;
    if let Some(report) = expect(suite, "scp-three-chunks", &out, 0, &base, &current) {
        count_finding(suite, "scp-three-chunks", report, "SCP-002", 0);
    }

    // Merge: side commit measured; merge measured vs first parent.
    repo.reset_hard(&base)?;
    repo.ok(&["checkout", "-b", "side"])?;
    repo.write("added-lines.txt", &generated_lines(red_count, "side"))?;
    let side_oid = repo.commit_all("side budget")?;
    repo.ok(&["checkout", "main"])?;
    repo.write("notes/main.txt", b"main side\n")?;
    repo.commit_all("main small")?;
    repo.ok(&["merge", "--no-ff", "--no-edit", "side"])?;
    let merge_oid = repo.text(&["rev-parse", "HEAD^{commit}"])?;
    let out = check_hygiene_at(suite, services, &repo, "scp-merge", &base, &merge_oid, &[])?;
    if let Some(report) = expect(suite, "scp-merge", &out, 1, &base, &merge_oid) {
        assert_budget_oid(suite, "scp-merge", report, &side_oid, "error");
        assert_budget_oid(suite, "scp-merge", report, &merge_oid, "error");
        count_finding(suite, "scp-merge", report, "SCP-002", 2);
    }
    repo.ok(&["checkout", "main"])?;
    repo.ok(&["branch", "-D", "side"])?;

    // Binary adds, deletions, and a pure rename add no text lines.
    let head = head_with(&repo, &base, "binary delete rename", |repo| {
        repo.ok(&["mv", "docs/big.txt", "docs/big-renamed.txt"])?;
        repo.remove("docs/gone.txt")?;
        repo.write("docs/blob.bin", &[0, 1, 2, 3, 0, 255, 10, 13])?;
        Ok(())
    })?;
    let out = check_hygiene_at(suite, services, &repo, "scp-binary", &base, &head, &[])?;
    if let Some(report) = expect(suite, "scp-binary", &out, 0, &base, &head) {
        assert_no_hygiene(suite, "scp-binary", report);
        assert_run_status(suite, "scp-binary", report, "commit-budget", "completed");
    }

    // Declared absolute-path forms, both rooted spellings.
    let head = head_with(&repo, &base, "absolute forms red", |repo| {
        repo.write("config/settings.toml", hyg001_red.as_bytes())
    })?;
    let out = check_hygiene_at(suite, services, &repo, "hyg001-red", &base, &head, &[])?;
    if let Some(report) = expect(suite, "hyg001-red", &out, 1, &base, &head) {
        assert_hyg001(
            suite,
            "hyg001-red",
            report,
            "config/settings.toml",
            2,
            "home",
        );
        assert_hyg001(
            suite,
            "hyg001-red",
            report,
            "config/settings.toml",
            3,
            "win-home",
        );
        count_finding(suite, "hyg001-red", report, "HYG-001", 2);
        assert_gitleaks_run(suite, "hyg001-red", report, "completed", Some(0));
    }
    suite.check(
        "hyg001-red-no-literal",
        !out.stdout.contains("alice") && !out.stderr.contains("alice"),
        "declared absolute literal leaked into output",
    );

    let head = head_with(&repo, &base, "absolute forms green", |repo| {
        repo.write("config/settings.toml", &hyg001_green)
    })?;
    let out = check_hygiene_at(suite, services, &repo, "hyg001-green", &base, &head, &[])?;
    if let Some(report) = expect(suite, "hyg001-green", &out, 0, &base, &head) {
        assert_no_hygiene(suite, "hyg001-green", report);
        assert_gitleaks_run(suite, "hyg001-green", report, "completed", Some(0));
    }

    // Unchanged literal not re-judged; rename in is judged whole;
    // rename within scope is not; outside scope never fires.
    let literal_base = head_with(&repo, &base, "literal base", |repo| {
        repo.write("config/settings.toml", hyg001_red.as_bytes())
    })?;
    let changed = format!("{hyg001_red}note = \"changed\"\n");
    let head = head_with(&repo, &literal_base, "literal unchanged", |repo| {
        repo.write("config/settings.toml", changed.as_bytes())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "hyg001-unchanged",
        &literal_base,
        &head,
        &[],
    )?;
    if let Some(report) = expect(suite, "hyg001-unchanged", &out, 0, &literal_base, &head) {
        assert_no_findings(suite, "hyg001-unchanged", report, "HYG-001");
    }
    let head = head_with(&repo, &base, "rename into scope", |repo| {
        repo.ok(&["mv", "notes/home-note.txt", "config/moved.toml"])?;
        Ok(())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "hyg001-rename-in",
        &base,
        &head,
        &[],
    )?;
    if let Some(report) = expect(suite, "hyg001-rename-in", &out, 1, &base, &head) {
        assert_hyg001(
            suite,
            "hyg001-rename-in",
            report,
            "config/moved.toml",
            1,
            "home",
        );
    }
    let head = head_with(&repo, &literal_base, "rename within scope", |repo| {
        repo.ok(&["mv", "config/settings.toml", "config/renamed.toml"])?;
        Ok(())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "hyg001-rename-within",
        &literal_base,
        &head,
        &[],
    )?;
    if let Some(report) = expect(suite, "hyg001-rename-within", &out, 0, &literal_base, &head) {
        assert_no_findings(suite, "hyg001-rename-within", report, "HYG-001");
        assert_no_run(suite, "hyg001-rename-within", report, "gitleaks");
    }
    let head = head_with(&repo, &base, "literal outside scope", |repo| {
        repo.write(
            "notes/outside.txt",
            b"home_dir = \"/home/alice/work/settings.toml\"\n",
        )
    })?;
    let out = check_hygiene_at(suite, services, &repo, "hyg001-outside", &base, &head, &[])?;
    if let Some(report) = expect(suite, "hyg001-outside", &out, 0, &base, &head) {
        assert_no_findings(suite, "hyg001-outside", report, "HYG-001");
        assert_no_run(suite, "hyg001-outside", report, "gitleaks");
    }
    // Pinned secret scan: each detector spliced into the same
    // red placeholder, the clean twin, and a candidate allow pair
    // the host-built scan must ignore.
    let mut pat_head: Option<String> = None;
    for (name, env, detector, expected, native, canary) in [
        (
            "sec-pat-red",
            &pat_env,
            "github-pat",
            1,
            23,
            Some(&pat_canary),
        ),
        (
            "sec-fine-red",
            &fine_env,
            "github-fine-grained-pat",
            1,
            23,
            Some(&fine_canary),
        ),
        ("sec-green", &hyg002_green, "", 0, 0, None),
        (
            "sec-allow-red",
            &allow_env_bytes,
            "github-pat",
            1,
            23,
            Some(&pat_canary),
        ),
    ] {
        let head = head_with(&repo, &base, name, |repo| {
            repo.write("config/settings.env", env)?;
            if name == "sec-allow-red" {
                repo.write(".gitleaksignore", b"config/settings.env\n")?;
            }
            Ok(())
        })?;
        if name == "sec-pat-red" {
            pat_head = Some(head.clone());
        }
        let out = check_hygiene_at(suite, services, &repo, name, &base, &head, &[])?;
        if let Some(report) = expect(suite, name, &out, expected, &base, &head) {
            if detector.is_empty() {
                assert_no_hygiene(suite, name, report);
            } else {
                assert_hyg002(suite, name, report, "config/settings.env", 1, detector);
            }
            assert_gitleaks_run(suite, name, report, "completed", Some(native));
        }
        if let Some(canary) = canary {
            assert_no_canary(suite, &format!("{name}-out"), &out.stdout, canary);
            assert_no_canary(suite, &format!("{name}-err"), &out.stderr, canary);
        }
    }
    let text = check_hygiene_text_at(
        services,
        &repo,
        &base,
        pat_head.as_deref().expect("pat head"),
    )?;
    suite.expect_exit("sec-pat-text-exit", text.exit, 1, "");
    suite.check(
        "sec-pat-text-redacted",
        text.stdout.contains("[REDACTED]"),
        "text rendering carries no redaction marker",
    );
    assert_no_canary(suite, "sec-pat-text-out", &text.stdout, &pat_canary);
    assert_no_canary(suite, "sec-pat-text-err", &text.stderr, &pat_canary);

    // An unchanged-line match stays native evidence only; no
    // target builds no run; a shipped artifact in scope scans.
    let sec_base = head_with(&repo, &base, "secret old base", |repo| {
        repo.write(
            "config/settings.env",
            format!("token = \"{pat_canary}\"\nnote = \"base\"\n").as_bytes(),
        )
    })?;
    let sec_changed = format!("token = \"{pat_canary}\"\nnote = \"base\"\nextra = \"changed\"\n");
    let head = head_with(&repo, &sec_base, "secret old match", |repo| {
        repo.write("config/settings.env", sec_changed.as_bytes())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "sec-old-match",
        &sec_base,
        &head,
        &[],
    )?;
    if let Some(report) = expect(suite, "sec-old-match", &out, 0, &sec_base, &head) {
        assert_no_findings(suite, "sec-old-match", report, "HYG-002");
        assert_gitleaks_run(suite, "sec-old-match", report, "completed", Some(23));
    }
    let head = head_with(&repo, &base, "secret no target", |repo| {
        repo.write("notes/readme.txt", b"clean note\n")
    })?;
    let out = check_hygiene_at(suite, services, &repo, "sec-no-target", &base, &head, &[])?;
    if let Some(report) = expect(suite, "sec-no-target", &out, 0, &base, &head) {
        assert_no_run(suite, "sec-no-target", report, "gitleaks");
        assert_no_hygiene(suite, "sec-no-target", report);
    }
    let shipped_canary = format!("token = \"{pat_canary}\"\n");
    let head = head_with(&repo, &base, "shipped canary", |repo| {
        repo.write("build/shipped.txt", shipped_canary.as_bytes())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "sec-shipped-canary",
        &base,
        &head,
        &[],
    )?;
    if let Some(report) = expect(suite, "sec-shipped-canary", &out, 1, &base, &head) {
        assert_hyg002(
            suite,
            "sec-shipped-canary",
            report,
            "build/shipped.txt",
            1,
            "github-pat",
        );
        assert_no_findings(suite, "sec-shipped-canary", report, "HYG-004");
    }
    assert_no_canary(suite, "sec-shipped-canary-out", &out.stdout, &pat_canary);

    // Denied tracked destinations: add, exact ship, near sibling.
    for (name, path, bytes, expected) in [
        ("hyg004-red", "build/local.txt", &hyg004_red, 1),
        ("hyg004-green", "build/shipped.txt", &hyg004_green, 0),
        ("hyg004-near", "build/shipped.txt.bak", &hyg004_red, 1),
    ] {
        let head = head_with(&repo, &base, name, |repo| repo.write(path, bytes))?;
        let out = check_hygiene_at(suite, services, &repo, name, &base, &head, &[])?;
        if let Some(report) = expect(suite, name, &out, expected, &base, &head) {
            if expected == 1 {
                assert_hyg004(suite, name, report, path);
            } else {
                assert_no_hygiene(suite, name, report);
            }
        }
    }
    let head = head_with(&repo, &base, "rename into deny", |repo| {
        fs::create_dir_all(repo.root.join("build"))
            .map_err(|err| format!("could not create build dir: {err}"))?;
        repo.ok(&["mv", "notes/artifact.txt", "build/local.txt"])?;
        Ok(())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "hyg004-rename-in",
        &base,
        &head,
        &[],
    )?;
    if let Some(report) = expect(suite, "hyg004-rename-in", &out, 1, &base, &head) {
        assert_hyg004(suite, "hyg004-rename-in", report, "build/local.txt");
    }
    let deny_base = head_with(&repo, &base, "deny base", |repo| {
        repo.write("build/local.txt", &hyg004_red)
    })?;
    let head = head_with(&repo, &deny_base, "rename out of deny", |repo| {
        repo.ok(&["mv", "build/local.txt", "notes/local.txt"])?;
        Ok(())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "hyg004-rename-out",
        &deny_base,
        &head,
        &[],
    )?;
    if let Some(r) = expect(suite, "hyg004-rename-out", &out, 0, &deny_base, &head) {
        assert_no_findings(suite, "hyg004-rename-out", r, "HYG-004");
    }
    let head = head_with(&repo, &deny_base, "edit tracked denied", |repo| {
        repo.write("build/local.txt", b"edited artifact\n")
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "hyg004-edit-tracked",
        &deny_base,
        &head,
        &[],
    )?;
    if let Some(r) = expect(suite, "hyg004-edit-tracked", &out, 0, &deny_base, &head) {
        assert_no_findings(suite, "hyg004-edit-tracked", r, "HYG-004");
    }
    let clean_head = head_with(&repo, &base, "untracked background", |repo| {
        repo.write("notes/untracked-base.txt", b"clean note\n")
    })?;
    repo.write("build/local.txt", &hyg004_red)?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "hyg004-untracked",
        &base,
        &clean_head,
        &[],
    )?;
    if let Some(report) = expect(suite, "hyg004-untracked", &out, 0, &base, &clean_head) {
        assert_no_findings(suite, "hyg004-untracked", report, "HYG-004");
    }
    repo.remove("build/local.txt")?;

    // Trust: head tampering earns review; the base still judges.
    let trust_policy = mutate(
        &hygiene_policy_text(services)?,
        "shipped_paths = [\"build/shipped.txt\"]",
        "shipped_paths = [\"build/shipped.txt\", \"build/local.txt\"]",
        "trust shipped_paths",
    )?;
    let downgraded = mutate(
        &tracked_text(services, "rules/HYG-001.toml")?,
        "severity = \"error\"",
        "severity = \"advisory\"",
        "trust rule severity",
    )?;
    let drift = [
        ".swe/policy.toml",
        "rules/HYG-001.toml",
        "tools/gitleaks.lock",
    ];
    let trust_head = head_with(&repo, &base, "trust tamper", |repo| {
        repo.write(".swe/policy.toml", trust_policy.as_bytes())?;
        repo.write("rules/HYG-001.toml", downgraded.as_bytes())?;
        repo.write("tools/gitleaks.lock", b"gitleaks = \"0.0.0\"\n")?;
        repo.write("config/settings.toml", hyg001_red.as_bytes())?;
        repo.write("build/local.txt", &hyg004_red)?;
        Ok(())
    })?;
    for (name, severity, needle, approved) in [
        ("trust-no-review", "error", "review required", false),
        ("trust-review", "advisory", "review approved", true),
    ] {
        let record = review_record(&base, &trust_head, &drift, "approved");
        let stdin = approved.then_some(record.as_slice());
        let (exit, report) = protected(suite, services, &repo, name, &base, &trust_head, stdin)?;
        suite.expect_exit(&format!("{name}-exit"), exit, 1, "");
        if let Some(report) = &report {
            if !approved {
                assert_pair(suite, name, report, &base, &trust_head);
            }
            assert_cfg(suite, name, report, &drift, severity, needle);
            assert_hyg001(suite, name, report, "config/settings.toml", 2, "home");
            assert_hyg004(suite, name, report, "build/local.txt");
        }
    }

    // Scanner unreachable in-process: incomplete, blocker kept.
    let broken_head = head_with(&repo, &base, "broken scanner pair", |repo| {
        repo.write("config/settings.env", &pat_env)?;
        repo.write("build/local.txt", &hyg004_red)?;
        Ok(())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &repo,
        "broken-scanner",
        &base,
        &broken_head,
        &[("PATH", gitleaks_less_path(services, pyright_exe)?)],
    )?;
    if let Some(report) = expect(suite, "broken-scanner", &out, 2, &base, &broken_head) {
        assert_hyg004(suite, "broken-scanner", report, "build/local.txt");
        assert_no_findings(suite, "broken-scanner", report, "HYG-002");
        assert_gitleaks_run(suite, "broken-scanner", report, "missing_tool", None);
        run_reason(
            suite,
            "broken-scanner",
            report,
            "gitleaks",
            "not found on PATH",
        );
    }
    assert_no_canary(suite, "broken-scanner-out", &out.stdout, &pat_canary);

    // A base pin disagreeing with the scanner is incomplete.
    let pin_base = head_with(&repo, &base, "wrong pin base", |repo| {
        repo.write("tools/gitleaks.lock", b"gitleaks = \"0.0.0\"\n")
    })?;
    let head = head_with(&repo, &pin_base, "wrong pin head", |repo| {
        repo.write("config/settings.env", &pat_env)
    })?;
    let out = check_hygiene_at(suite, services, &repo, "wrong-pin", &pin_base, &head, &[])?;
    if let Some(report) = expect(suite, "wrong-pin", &out, 2, &pin_base, &head) {
        assert_gitleaks_run(suite, "wrong-pin", report, "version_mismatch", None);
        run_reason(suite, "wrong-pin", report, "gitleaks", "pinned 0.0.0");
        assert_no_findings(suite, "wrong-pin", report, "HYG-002");
    }
    assert_no_canary(suite, "wrong-pin-out", &out.stdout, &pat_canary);
    assert_no_canary(suite, "wrong-pin-err", &out.stderr, &pat_canary);

    // No opt-in: no hygiene leg, and no scanner required.
    let plain = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "change-hygiene-no-optin",
    )?;
    write_base(
        services,
        &plain,
        &tracked(services, "tools/ruff.lock")?,
        None,
    )?;
    let plain_base = plain.commit_all("plain base")?;
    let plain_head = head_with(&plain, &plain_base, "plain head", |repo| {
        repo.write("config/settings.toml", hyg001_red.as_bytes())?;
        repo.write("build/local.txt", &hyg004_red)?;
        Ok(())
    })?;
    let (exit, report) = check_protected_at(
        suite,
        services,
        &plain,
        "no-optin",
        &plain_base,
        &plain_head,
        &[("PATH", gitleaks_less_path(services, pyright_exe)?)],
        None,
    )?;
    suite.expect_exit("no-optin-exit", exit, 0, "");
    if let Some(report) = &report {
        assert_pair(suite, "no-optin", report, &plain_base, &plain_head);
        assert_no_hygiene(suite, "no-optin", report);
        assert_no_run(suite, "no-optin", report, "gitleaks");
        assert_no_run(suite, "no-optin", report, "commit-budget");
    }

    // Combined Python floor: hygiene rides along, adds no row.
    let frepo = GitRepo::create(
        &services.git_exe,
        &services.scratch_root,
        "change-hygiene-python",
    )?;
    write_floor_base(services, &frepo)?;
    let floor_policy = tracked_text(services, "fixtures/TST-006/base/.swe/policy.toml")?;
    let subsection = hygiene_subsection(&hygiene_policy_text(services)?)?.to_string();
    let merged_policy = format!("{}\n{}", floor_policy.trim_end(), subsection);
    frepo.write(".swe/policy.toml", merged_policy.as_bytes())?;
    frepo.write(
        "tools/gitleaks.lock",
        &tracked(services, "tools/gitleaks.lock")?,
    )?;
    let fbase = frepo.commit_all("floor hygiene base")?;
    let sup_green = tracked(services, "fixtures/SUP-001/green/sample.py")?;
    let fhead = head_with(&frepo, &fbase, "floor hygiene green", |repo| {
        repo.write("config/settings.toml", &hyg001_green)?;
        repo.write("src/sample.py", &sup_green)?;
        Ok(())
    })?;
    let (exit, report) = floor(suite, services, &frepo, "floor-green", &fbase, &fhead)?;
    suite.expect_exit("floor-green-exit", exit, 0, "");
    if let Some(report) = &report {
        assert_pair(suite, "floor-green", report, &fbase, &fhead);
        assert_no_hygiene(suite, "floor-green", report);
        assert_gitleaks_run(suite, "floor-green", report, "completed", Some(0));
    }
    let out = doctor_coverage_at(services, &frepo, &fbase, &fhead, &[])?;
    suite.expect_exit("doctor-hygiene-covered-exit", out.exit, 0, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-hygiene-covered", &out.stdout) {
        assert_doctor_covered(suite, &report, &fbase, &fhead);
    }
    let py_policy = mutate(
        &merged_policy,
        "paths = [\"tests/test_stage.txt\"]",
        "paths = [\"tests/test_stage.py\"]",
        "hygiene unsupported stage paths",
    )?;
    let py_workflow = mutate(
        &tracked_text(services, "fixtures/TST-006/base/fixture-stage.yml")?,
        "tests/test_stage.txt",
        "tests/test_stage.py",
        "hygiene unsupported workflow run",
    )?;
    let gap_base = head_with(&frepo, &fbase, "hygiene unsupported base", |repo| {
        repo.write(".swe/policy.toml", py_policy.as_bytes())?;
        repo.write(
            ".github/workflows/fixture-stage.yml",
            py_workflow.as_bytes(),
        )?;
        Ok(())
    })?;
    let gap_py = tracked(services, "fixtures/TST-006/unsupported/tests/test_stage.py")?;
    let ghead = head_with(&frepo, &gap_base, "hygiene unsupported head", |repo| {
        repo.write("tests/test_stage.py", &gap_py)?;
        repo.write("config/settings.toml", &hyg001_green)?;
        Ok(())
    })?;
    let (exit, report) = floor(suite, services, &frepo, "floor-gap", &gap_base, &ghead)?;
    suite.expect_exit("floor-gap-exit", exit, 2, "");
    if let Some(report) = &report {
        assert_no_hygiene(suite, "floor-gap", report);
    }
    let out = doctor_coverage_at(services, &frepo, &gap_base, &ghead, &[])?;
    suite.expect_exit("doctor-hygiene-gap-exit", out.exit, 2, &out.combined());
    if let Some(report) = parse_json(suite, "doctor-hygiene-gap", &out.stdout) {
        let row = coverage_row(&report, "TST-006", "python");
        let gap = row.is_some_and(|row| {
            row.get("status").and_then(Value::as_str) == Some("gap")
                && row
                    .get("gaps")
                    .and_then(Value::as_array)
                    .is_some_and(|g| !g.is_empty())
        });
        suite.check("doctor-gap-row", gap, "expected a TST-006 gap row");
        let rows_ok = row_ids(&report) == ["DEP-001", "SUP-001", "SUP-003", "TST-006"]
            && report.get("exit_code").and_then(Value::as_i64) == Some(2);
        suite.check(
            "doctor-gap-rows",
            rows_ok,
            "expected exactly the four Python rows, exit_code 2",
        );
    }

    // Critical trust and rename pairs under Git SHA-256.
    let r256 = GitRepo::create_with_object_format(
        &services.git_exe,
        &services.scratch_root,
        "change-hygiene-sha256",
        "sha256",
    )?;
    write_hygiene_base(services, &r256)?;
    let b256 = r256.commit_all("sha256 base")?;
    suite.check(
        "sha256-base-oid",
        b256.len() == 64 && b256.bytes().all(|b| b.is_ascii_hexdigit()),
        &format!("expected a full SHA-256 base OID; got {b256}"),
    );
    let h256 = head_with(&r256, &b256, "sha256 rename into deny", |repo| {
        fs::create_dir_all(repo.root.join("build"))
            .map_err(|err| format!("could not create build dir: {err}"))?;
        repo.ok(&["mv", "notes/artifact.txt", "build/local.txt"])?;
        Ok(())
    })?;
    let out = check_hygiene_at(
        suite,
        services,
        &r256,
        "sha256-rename-in",
        &b256,
        &h256,
        &[],
    )?;
    if let Some(report) = expect(suite, "sha256-rename-in", &out, 1, &b256, &h256) {
        assert_hyg004(suite, "sha256-rename-in", report, "build/local.txt");
    }
    let t256 = head_with(&r256, &b256, "sha256 trust tamper", |repo| {
        repo.write(".swe/policy.toml", trust_policy.as_bytes())?;
        repo.write("build/local.txt", &hyg004_red)?;
        Ok(())
    })?;
    let (exit, report) = protected(suite, services, &r256, "sha256-trust", &b256, &t256, None)?;
    suite.expect_exit("sha256-trust-exit", exit, 1, "");
    if let Some(report) = &report {
        assert_pair(suite, "sha256-trust", report, &b256, &t256);
        assert_cfg(
            suite,
            "sha256-trust",
            report,
            &[".swe/policy.toml"],
            "error",
            "review required",
        );
        assert_hyg004(suite, "sha256-trust", report, "build/local.txt");
    }

    let mut after: Vec<Vec<u8>> = Vec::new();
    for rel in fixture_rels {
        after.push(tracked(services, rel)?);
    }
    suite.check(
        "fixtures-unchanged",
        after == before,
        "tracked fixture bytes changed during the suite",
    );
    Ok(())
}
