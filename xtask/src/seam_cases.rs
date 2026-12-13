//! Cases for the seam gate: real fixture commits whose approved
//! scope manifest declares a use case, judged by the real
//! binary's scope check over the approved snapshot, plus seam
//! derivation from a real reference diff. Heads come from the
//! tracked seam fixture overlays and small suite-written
//! paths, changing only the predicate under proof, with the
//! wide scope green wherever the seam leg is isolated. A
//! fixture that cannot be committed is infrastructure (exit 2).

use std::fs;

use serde_json::Value;

use crate::pilot_policy_cases::mutate;
use crate::protected_inputs::head_with;
use crate::python_floor::{tracked, tracked_text};
use crate::release_support::{
    CmdOut, GitRepo, Services, Suite, counter_row, expect_counter, finding_kinds, findings_by_rule,
    has_finding, parse_json, run_aw, run_by_tool, run_status, truncate,
};

use crate::seam::{SEAM_REL, TASK, UC, approve, approve_seam_at, plain_approval};
const PARSER_SRC: &str = "src/parser/source.txt";
const OTHER_SRC: &str = "src/other/source.txt";
const EXTENSION_TEXT: &str = "\n[[extension]]\npaths = [\n    \"src/other/**\",\n]\n\
     reason = \"the approved seam widens to the other tree\"\n\
     approved_by = \"fixture approver\"\n\
     at = \"2026-01-01T00:00:00Z\"\n";

pub(crate) fn run_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    check_cases(suite, services)?;
    derive_cases(suite, services)?;
    widen_cases(suite, services)?;
    crate::seam::doctor_cases(suite, services)
}

/// One filesystem operation of a candidate head.
enum Op {
    Write(&'static str, Vec<u8>),
    Remove(&'static str),
}

fn w(path: &'static str, bytes: &[u8]) -> Op {
    Op::Write(path, bytes.to_vec())
}

fn rm(path: &'static str) -> Op {
    Op::Remove(path)
}

/// One candidate head judged against an approved snapshot: the
/// operations that build it, its expected child exit, and the
/// seam evidence the report must carry.
#[derive(Default)]
struct HeadCase {
    name: &'static str,
    message: &'static str,
    expected: i32,
    ops: Vec<Op>,
    finding: Option<(&'static str, &'static str)>,
    scope_finding: Option<(&'static str, &'static str)>,
    no_seam_at: Option<&'static str>,
    only_seam_path: Option<&'static str>,
    failed_reason: Option<&'static str>,
    no_leg: bool,
    quiet: bool,
    counter: Option<(&'static str, (u64, u64, u64))>,
    no_widened_counter: bool,
    runs_completed: bool,
}

fn hc(name: &'static str, message: &'static str, expected: i32, ops: Vec<Op>) -> HeadCase {
    HeadCase {
        name,
        message,
        expected,
        ops,
        ..HeadCase::default()
    }
}

impl HeadCase {
    fn finding(mut self, path: &'static str, needle: &'static str) -> Self {
        self.finding = Some((path, needle));
        self
    }
    fn scope_finding(mut self, path: &'static str, kind: &'static str) -> Self {
        self.scope_finding = Some((path, kind));
        self
    }
    fn counter(mut self, rule: &'static str, triple: (u64, u64, u64)) -> Self {
        self.counter = Some((rule, triple));
        self
    }
    fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }
    fn runs(mut self) -> Self {
        self.runs_completed = true;
        self
    }
    fn no_widened(mut self) -> Self {
        self.no_widened_counter = true;
        self
    }
    fn only(mut self, path: &'static str) -> Self {
        self.only_seam_path = Some(path);
        self
    }
    fn no_seam_at(mut self, path: &'static str) -> Self {
        self.no_seam_at = Some(path);
        self
    }
    fn failed(mut self, reason: &'static str) -> Self {
        self.failed_reason = Some(reason);
        self
    }
    fn no_leg(mut self) -> Self {
        self.no_leg = true;
        self
    }
}

/// Build one candidate head from the approved snapshot and judge
/// it with the scope check. A binary that cannot start is
/// infrastructure: the Err propagates and the suite exits 2.
fn run_head<F>(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    name: &str,
    approved: &str,
    message: &str,
    apply: F,
) -> Result<(i32, Option<Value>), String>
where
    F: FnOnce(&GitRepo) -> Result<(), String>,
{
    let head = head_with(repo, approved, message, apply)?;
    let out = run_aw(
        services,
        &repo.root,
        &[
            "scope",
            "check",
            "--task",
            TASK,
            "--scope-ref",
            approved,
            "--head",
            &head,
            "--json",
        ],
        &[],
    )?;
    let report = parse_json(suite, name, &out.stdout);
    Ok((out.exit, report))
}

fn expect_code(suite: &mut Suite, name: &str, code: i32, expected: i32, report: Option<&Value>) {
    let detail = report
        .map(|report| truncate(&report.to_string(), 400))
        .unwrap_or_default();
    suite.expect_exit(&format!("{name}-exit"), code, expected, &detail);
}

fn assert_run(suite: &mut Suite, name: &str, report: &Value, tool: &str, status: &str) {
    suite.check(
        &format!("{name}-run-{tool}"),
        run_status(report, tool).as_deref() == Some(status),
        &format!(
            "expected run {tool} to be {status}; runs: {}",
            report.get("runs").cloned().unwrap_or(Value::Null)
        ),
    );
}

fn assert_seam_finding(suite: &mut Suite, name: &str, report: &Value, path: &str, needle: &str) {
    let hit = findings_by_rule(report, "SCP-004").iter().any(|finding| {
        finding.get("path").and_then(Value::as_str) == Some(path)
            && finding
                .get("message")
                .and_then(Value::as_str)
                .is_some_and(|message| message.contains(needle))
    });
    suite.check(
        &format!("{name}-seam-finding"),
        hit,
        &format!(
            "expected an SCP-004 finding at {path} containing {needle:?}; findings: {:?}",
            finding_kinds(report)
        ),
    );
}

fn assert_no_seam_finding_at(suite: &mut Suite, name: &str, report: &Value, path: &str) {
    let hit = findings_by_rule(report, "SCP-004")
        .iter()
        .any(|finding| finding.get("path").and_then(Value::as_str) == Some(path));
    suite.check(
        &format!("{name}-no-seam-finding"),
        !hit,
        &format!(
            "expected no SCP-004 finding at {path}; findings: {:?}",
            finding_kinds(report)
        ),
    );
}

/// Judge every table case against one approved snapshot.
fn run_table(
    suite: &mut Suite,
    services: &Services,
    repo: &GitRepo,
    approved: &str,
    cases: &[HeadCase],
) -> Result<(), String> {
    for case in cases {
        let ops = &case.ops;
        let (code, report) = run_head(
            suite,
            services,
            repo,
            case.name,
            approved,
            case.message,
            |repo| {
                for op in ops {
                    match op {
                        Op::Write(path, bytes) => repo.write(path, bytes)?,
                        Op::Remove(path) => repo.remove(path)?,
                    }
                }
                Ok(())
            },
        )?;
        if let Some(report) = &report {
            expect_code(suite, case.name, code, case.expected, Some(report));
            if case.runs_completed {
                assert_run(suite, case.name, report, "scope:task-parser", "completed");
                assert_run(suite, case.name, report, &format!("seam:{UC}"), "completed");
            }
            if let Some((path, needle)) = case.finding {
                assert_seam_finding(suite, case.name, report, path, needle);
            }
            if let Some((path, kind)) = case.scope_finding {
                suite.check(
                    &format!("{}-scope-finding", case.name),
                    has_finding(report, path, kind),
                    &format!("findings: {:?}", finding_kinds(report)),
                );
            }
            if let Some(path) = case.no_seam_at {
                assert_no_seam_finding_at(suite, case.name, report, path);
            }
            if let Some(path) = case.only_seam_path {
                let paths: Vec<String> = findings_by_rule(report, "SCP-004")
                    .iter()
                    .filter_map(|f| f.get("path").and_then(Value::as_str).map(str::to_string))
                    .collect();
                suite.check(
                    &format!("{}-only-seam-finding", case.name),
                    paths == [path],
                    &format!(
                        "expected only the seam finding at {path}; findings: {:?}",
                        finding_kinds(report)
                    ),
                );
            }
            if let Some(reason) = case.failed_reason {
                let tool = format!("seam:{UC}");
                let run = run_by_tool(report, &tool);
                let failed = run_status(report, &tool).as_deref() == Some("failed")
                    && run.is_some_and(|run| {
                        run.get("required").and_then(Value::as_bool) == Some(true)
                            && run
                                .get("reason")
                                .and_then(Value::as_str)
                                .is_some_and(|text| text.contains(reason))
                    });
                suite.check(
                    &format!("{}-seam-run-failed", case.name),
                    failed,
                    &format!(
                        "expected failed seam run ({reason:?}); runs: {}",
                        report.get("runs").cloned().unwrap_or(Value::Null)
                    ),
                );
            }
            if case.no_leg {
                suite.check(
                    &format!("{}-no-seam-leg", case.name),
                    run_status(report, &format!("seam:{UC}")).is_none()
                        && counter_row(report, "SCP-004").is_none()
                        && findings_by_rule(report, "SCP-004").is_empty(),
                    &format!(
                        "expected no seam leg; runs: {}, findings: {:?}",
                        report.get("runs").cloned().unwrap_or(Value::Null),
                        finding_kinds(report)
                    ),
                );
            }
            if case.quiet {
                suite.check(
                    &format!("{}-no-seam-findings", case.name),
                    findings_by_rule(report, "SCP-004").is_empty(),
                    &format!("findings: {:?}", finding_kinds(report)),
                );
            }
            if let Some((rule, triple)) = case.counter {
                expect_counter(
                    suite,
                    &format!("{}-counters", case.name),
                    report,
                    rule,
                    triple,
                );
            }
            if case.no_widened_counter {
                suite.check(
                    &format!("{}-no-widened-counter", case.name),
                    counter_row(report, "seam-widened").is_none(),
                    "no granted widening may be recorded for this case",
                );
            }
        }
    }
    Ok(())
}

struct Fixture {
    plan: Vec<u8>,
    base_parser: Vec<u8>,
    base_other: Vec<u8>,
    green_parser: Vec<u8>,
    red_other: Vec<u8>,
    seam: String,
}

fn fixture(services: &Services) -> Result<Fixture, String> {
    Ok(Fixture {
        plan: tracked(services, "fixtures/SCP-004/base/plan.md")?,
        base_parser: tracked(services, "fixtures/SCP-004/base/src/parser/source.txt")?,
        base_other: tracked(services, "fixtures/SCP-004/base/src/other/source.txt")?,
        green_parser: tracked(services, "fixtures/SCP-004/green/src/parser/source.txt")?,
        red_other: tracked(services, "fixtures/SCP-004/red/src/other/source.txt")?,
        seam: tracked_text(
            services,
            "fixtures/SCP-004/base/.swe/seams/add-parser-variant.toml",
        )?,
    })
}

fn check_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fx = fixture(services)?;
    let seam_text = mutate(
        &fx.seam,
        "deny = []",
        "deny = [\n    \"src/parser/locked.txt\",\n    \"src/parser/vault/**\",\n]",
        "fixture seam deny",
    )?;
    let seam_text = mutate(
        &seam_text,
        "exclude = []",
        "exclude = [\n    \"src/generated/**\",\n    \"src/forbidden/**\",\n]",
        "fixture seam exclude",
    )?;

    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "seam-check")?;
    repo.write("plan.md", &fx.plan)?;
    repo.write(SEAM_REL, seam_text.as_bytes())?;
    repo.write(PARSER_SRC, &fx.base_parser)?;
    repo.write(OTHER_SRC, &fx.base_other)?;
    repo.write("src/parser/locked.txt", b"locked parser source\n")?;
    repo.write("src/generated/data.txt", b"generated data one\n")?;
    repo.write("src/forbidden/secret.txt", b"forbidden secret one\n")?;
    let base = repo.commit_all("seam fixture base")?;
    let approval = plain_approval(Some(UC), &["src/**", SEAM_REL], "src/forbidden/**");
    let Some(approved) = approve(suite, services, &repo, "seam", &base, approval)? else {
        return Ok(());
    };

    // Self-widening at the head grants nothing: authority is the
    // approved snapshot, so the other tree still blocks.
    let self_widened = mutate(
        &seam_text,
        "\"src/parser/**\",",
        "\"src/parser/**\",\n    \"src/other/**\",",
        "candidate seam self-widening",
    )?;
    let cases = vec![
        // Green: only a seam-allowed path changes.
        hc(
            "seam-green",
            "green candidate",
            0,
            vec![w(PARSER_SRC, &fx.green_parser)],
        )
        .runs()
        .quiet()
        .counter("SCP-004", (1, 1, 0)),
        // Red: inside the wide scope, outside the seam.
        hc(
            "seam-red",
            "red candidate",
            1,
            vec![w(OTHER_SRC, &fx.red_other)],
        )
        .finding(OTHER_SRC, "outside the seam")
        .runs()
        .counter("SCP-004", (1, 1, 1)),
        // Deny wins over allow inside the seam.
        hc(
            "seam-deny",
            "denied candidate",
            1,
            vec![w(
                "src/parser/locked.txt",
                b"locked parser source changed\n",
            )],
        )
        .finding("src/parser/locked.txt", "denied pattern"),
        // An excluded path inside the wide scope passes the seam leg.
        hc(
            "seam-excluded",
            "excluded candidate",
            0,
            vec![w("src/generated/data.txt", b"generated data two\n")],
        )
        .quiet(),
        // Exclusion never excuses the scope check.
        hc(
            "seam-excluded-forbidden",
            "excluded but forbidden",
            1,
            vec![w("src/forbidden/secret.txt", b"forbidden secret two\n")],
        )
        .scope_finding("src/forbidden/secret.txt", "forbidden-path")
        .no_seam_at("src/forbidden/secret.txt"),
        // Rename between two allowed paths: both ends judged.
        hc(
            "seam-rename-inside",
            "rename inside seam",
            0,
            vec![rm(PARSER_SRC), w("src/parser/moved.txt", &fx.base_parser)],
        )
        .quiet(),
        // Rename into a denied path blocks at that end alone.
        hc(
            "seam-rename-denied",
            "rename into deny",
            1,
            vec![
                rm(PARSER_SRC),
                w("src/parser/vault/source.txt", &fx.base_parser),
            ],
        )
        .finding("src/parser/vault/source.txt", "denied pattern")
        .only("src/parser/vault/source.txt"),
        // Copy from outside: the source end is judged too.
        hc(
            "seam-copy-outside",
            "copy from outside",
            1,
            vec![
                w("src/parser/copied.txt", &fx.base_other),
                w(OTHER_SRC, &fx.red_other),
            ],
        )
        .finding(OTHER_SRC, "outside the seam"),
        hc(
            "seam-self-widen",
            "self-widening candidate",
            1,
            vec![
                w(SEAM_REL, self_widened.as_bytes()),
                w(OTHER_SRC, &fx.red_other),
            ],
        )
        .finding(OTHER_SRC, "outside the seam")
        .only(OTHER_SRC),
    ];
    run_table(suite, services, &repo, &approved, &cases)?;

    // Declared uc with no seam at the approved ref: required
    // incomplete, never a pass and never a disabled leg.
    repo.reset_hard(&base)?;
    repo.remove(SEAM_REL)?;
    let approval = plain_approval(Some(UC), &["src/**", SEAM_REL], "src/forbidden/**");
    let Some(no_seam) = approve(suite, services, &repo, "seam-missing", &base, approval)? else {
        return Ok(());
    };
    let cases = vec![
        hc(
            "seam-missing",
            "candidate without seam",
            2,
            vec![w(PARSER_SRC, &fx.green_parser)],
        )
        .failed("no-seam")
        .quiet(),
    ];
    run_table(suite, services, &repo, &no_seam, &cases)?;

    // The same surface with no uc declared: no seam leg at all,
    // and the wide scope alone passes the other tree.
    repo.reset_hard(&base)?;
    let approval = plain_approval(None, &["src/**"], "src/forbidden/**");
    let Some(no_uc) = approve(suite, services, &repo, "seam-no-uc", &base, approval)? else {
        return Ok(());
    };
    let cases = vec![
        hc(
            "seam-no-uc",
            "candidate without uc",
            0,
            vec![w(OTHER_SRC, &fx.red_other)],
        )
        .no_leg(),
    ];
    run_table(suite, services, &repo, &no_uc, &cases)
}

fn derive_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fx = fixture(services)?;
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "seam-derive")?;
    repo.write("plan.md", &fx.plan)?;
    repo.write(PARSER_SRC, &fx.base_parser)?;
    repo.write(OTHER_SRC, &fx.base_other)?;
    let base = repo.commit_all("derive fixture base")?;

    // Reference head: three files in one directory collapse to
    // one glob; the single other file stays exact.
    let reference = head_with(&repo, &base, "reference change", |repo| {
        repo.write(PARSER_SRC, &fx.green_parser)?;
        repo.write("src/parser/extra_a.txt", b"parser extra a\n")?;
        repo.write("src/parser/extra_b.txt", b"parser extra b\n")?;
        repo.write(OTHER_SRC, &fx.red_other)
    })?;

    let seam_file = repo.root.join(SEAM_REL);
    let bad_from = format!("no-such-ref..{reference}");
    let bad = run_derive(services, &repo, &bad_from)?;
    suite.expect_exit("seam-derive-bad-ref-exit", bad.exit, 2, &bad.combined());
    suite.check(
        "seam-derive-bad-ref-no-file",
        !seam_file.exists(),
        "broken range produced a draft",
    );

    let range = format!("{base}..{reference}");
    let good = run_derive(services, &repo, &range)?;
    suite.expect_exit("seam-derive-exit", good.exit, 0, &good.combined());
    suite.check(
        "seam-derive-created",
        good.stdout.contains(&format!("created {SEAM_REL}")),
        "derive stdout lacked the created path",
    );
    let draft = fs::read_to_string(&seam_file)
        .map_err(|err| format!("could not read derived seam draft: {err}"))?;
    suite.check(
        "seam-derive-shape",
        draft.contains(&format!("uc = \"{UC}\""))
            && draft.contains("\"src/parser/**\"")
            && draft.contains("\"src/other/source.txt\"")
            && draft.contains(&base)
            && draft.contains(&reference),
        &format!("derived draft: {}", truncate(&draft, 400)),
    );
    // Derivation proposes only: the draft is an uncommitted
    // worktree file and grants no authority over any snapshot.
    let status = repo.text(&["status", "--porcelain", "--untracked-files=all"])?;
    let tree = repo.text(&["ls-tree", "-r", "--name-only", "HEAD"])?;
    suite.check(
        "seam-derive-not-committed",
        status.contains(SEAM_REL) && !tree.contains(SEAM_REL),
        &format!("status: {status}; HEAD tree never names the draft"),
    );
    let again = run_derive(services, &repo, &range)?;
    suite.expect_exit("seam-derive-repeat-exit", again.exit, 2, &again.combined());
    let draft_after = fs::read_to_string(&seam_file)
        .map_err(|err| format!("could not re-read derived seam draft: {err}"))?;
    suite.check(
        "seam-derive-repeat-no-overwrite",
        draft_after == draft,
        "a repeated derive rewrote the existing draft",
    );

    // An approver commits the draft as the approved seam; only
    // then does it judge candidates.
    repo.reset_hard(&base)?;
    // The approver completes the draft with the approval files
    // themselves, as every approved seam lists them.
    let approved_seam = mutate(
        &draft,
        "allow = [",
        "allow = [\n    \".swe/scope/task-parser.toml\",\n    \".swe/seams/add-parser-variant.toml\",",
        "approver completes the derived seam",
    )?;
    repo.write(SEAM_REL, approved_seam.as_bytes())?;
    let mut approval = plain_approval(Some(UC), &["src/**"], "plan.md");
    approval.extra_allow = Some(SEAM_REL);
    let Some(approved) = approve(suite, services, &repo, "seam-derived", &base, approval)? else {
        return Ok(());
    };
    let cases = vec![
        hc(
            "seam-derived-green",
            "derived green candidate",
            0,
            vec![w(PARSER_SRC, &fx.green_parser)],
        )
        .runs(),
        hc(
            "seam-derived-red",
            "derived red candidate",
            1,
            vec![w("src/other/evil.txt", b"outside the derived seam\n")],
        )
        .finding("src/other/evil.txt", "outside the seam"),
    ];
    run_table(suite, services, &repo, &approved, &cases)
}

fn run_derive(services: &Services, repo: &GitRepo, range: &str) -> Result<CmdOut, String> {
    run_aw(
        services,
        &repo.root,
        &["scope", "seam", "derive", "--uc", UC, "--from", range],
        &[],
    )
}

fn widen_cases(suite: &mut Suite, services: &Services) -> Result<(), String> {
    let fx = fixture(services)?;
    let widened_seam = mutate(
        &fx.seam,
        "\"src/parser/**\",",
        "\"src/parser/**\",\n    \"src/other/**\",",
        "approved seam widening",
    )?;
    let repo = GitRepo::create(&services.git_exe, &services.scratch_root, "seam-widen")?;
    repo.write("plan.md", &fx.plan)?;
    repo.write(SEAM_REL, fx.seam.as_bytes())?;
    repo.write(PARSER_SRC, &fx.base_parser)?;
    repo.write(OTHER_SRC, &fx.base_other)?;
    let base = repo.commit_all("widening fixture base")?;

    // Unreasoned widening in the approved snapshot is not
    // granted: the opening is denied and the new path blocks.
    let Some(unreasoned) = approve_seam_at(
        suite,
        services,
        &repo,
        &base,
        "seam-widen-unreasoned",
        &widened_seam,
        None,
    )?
    else {
        return Ok(());
    };
    let cases = vec![
        hc(
            "seam-widen-unreasoned",
            "unreasoned widening candidate",
            1,
            vec![w(OTHER_SRC, &fx.red_other)],
        )
        .finding(OTHER_SRC, "outside the seam")
        .no_widened(),
    ];
    run_table(suite, services, &repo, &unreasoned, &cases)?;

    // The same widening with a reasoned extension in the
    // approved manifest is granted and recorded.
    let Some(reasoned) = approve_seam_at(
        suite,
        services,
        &repo,
        &base,
        "seam-widen-reasoned",
        &widened_seam,
        Some(EXTENSION_TEXT),
    )?
    else {
        return Ok(());
    };
    let cases = vec![
        hc(
            "seam-widen-reasoned",
            "reasoned widening candidate",
            0,
            vec![w(OTHER_SRC, &fx.red_other)],
        )
        .quiet()
        .counter("seam-widened", (1, 1, 1)),
    ];
    run_table(suite, services, &repo, &reasoned, &cases)?;

    // Tightening the seam needs no reason.
    let tightened_seam = mutate(
        &fx.seam,
        "deny = []",
        "deny = [\n    \"src/parser/locked.txt\",\n]",
        "approved seam tightening",
    )?;
    let Some(tightened) = approve_seam_at(
        suite,
        services,
        &repo,
        &base,
        "seam-tightened",
        &tightened_seam,
        None,
    )?
    else {
        return Ok(());
    };
    let cases = vec![
        hc(
            "seam-tightened",
            "tightened seam candidate",
            0,
            vec![w(PARSER_SRC, &fx.green_parser)],
        )
        .no_widened(),
    ];
    run_table(suite, services, &repo, &tightened, &cases)
}
