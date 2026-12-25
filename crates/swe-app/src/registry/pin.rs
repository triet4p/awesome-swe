//! Ruff pin replay for doctor: commit the pin fixtures as real
//! commits and run each side through the same check orchestration
//! as production, with explicit `PATH` entries. The red side puts
//! a real wrong-version Ruff first (the pinned Ruff stays later in
//! the same entry list and must not be fallen back to); the green
//! side uses the caller's `PATH` entries. Red is proved only by
//! the observed oracle shape — verdict incomplete, the required
//! run attributed to the pin rule through its fired counter row and
//! not completed, the observed wrong version, no native exit, the
//! pin finding naming expected and observed versions, and no
//! native findings — never by an exit code alone. Green is proved
//! only by a completed pinned run with native exit `0`, no
//! findings, and its clean pin counter row. A missing or invalid
//! wrong-version Ruff, or a green side that cannot run the pinned
//! Ruff, is a replay precondition failure (doctor exit `2`), never
//! a red proof.

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use swe_adapter::ruff::{RUFF_VERSION, version_at_least};
use swe_model::counters::RuleCounters;
use swe_model::{Finding, Report, Run, RunStatus, Verdict};
use swe_registry::{FixtureReceipt, RuleRecord};

use super::{PinFailure, ReplayOutcome, build_repo, fixture_dir, set_tree};

/// The wrong-version Ruff for the red side, supplied through the
/// `AW_SWE_TEST_WRONG_RUFF` environment variable: a real different
/// Ruff executable in its own directory, probed here so the red
/// expectation names the exact observed version.
struct WrongRuff {
    dir: PathBuf,
    version: String,
}

fn wrong_ruff() -> Result<WrongRuff, String> {
    let supplied = env::var_os("AW_SWE_TEST_WRONG_RUFF").ok_or_else(|| {
        "AW_SWE_TEST_WRONG_RUFF is not set; the pin replay requires a real \
         wrong-version Ruff executable supplied through it"
            .to_string()
    })?;
    let exe = PathBuf::from(supplied);
    if !exe.is_file() {
        return Err(format!(
            "AW_SWE_TEST_WRONG_RUFF does not name an existing executable: {}",
            exe.display()
        ));
    }
    let name = exe
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name != "ruff" && name != "ruff.exe" {
        return Err(format!(
            "AW_SWE_TEST_WRONG_RUFF must name a ruff or ruff.exe executable, got {}",
            exe.display()
        ));
    }
    let dir = exe
        .parent()
        .ok_or_else(|| {
            format!(
                "wrong-version Ruff {} has no parent directory",
                exe.display()
            )
        })?
        .to_path_buf();
    let output = Command::new(&exe)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .map_err(|err| {
            format!(
                "could not start wrong-version Ruff at {}: {err}",
                exe.display()
            )
        })?;
    let text = String::from_utf8_lossy(&output.stdout);
    let version = parse_version(&text);
    match (output.status.code(), version) {
        (Some(0), Some(version)) if !version_at_least(&version, RUFF_VERSION) => {
            Ok(WrongRuff { dir, version })
        }
        (Some(0), Some(version)) if version == RUFF_VERSION => Err(format!(
            "AW_SWE_TEST_WRONG_RUFF ({}) is version {version} itself, the minimum \
             version; the pin replay needs an older Ruff",
            exe.display()
        )),
        (Some(0), Some(version)) => Err(format!(
            "AW_SWE_TEST_WRONG_RUFF ({}) is version {version}, which satisfies the \
             minimum >= {RUFF_VERSION}; the pin replay needs an older Ruff",
            exe.display()
        )),
        (code, Some(version)) => Err(format!(
            "wrong-version Ruff probe failed at {}: exit {code:?} reported version {version}",
            exe.display()
        )),
        (code, None) => Err(format!(
            "wrong-version Ruff probe failed at {}: exit {code:?} with no readable \
             version in `{}`",
            exe.display(),
            text.trim()
        )),
    }
}

fn parse_version(text: &str) -> Option<String> {
    let mut tokens = text.lines().next()?.split_whitespace();
    if tokens.next()? != "ruff" {
        return None;
    }
    tokens.next().map(ToString::to_string)
}

fn parent_path_entries() -> Vec<PathBuf> {
    env::var_os("PATH")
        .map(|value| env::split_paths(&value).collect())
        .unwrap_or_default()
}

fn fixture_targets() -> Vec<String> {
    vec!["sample.py".to_string()]
}

fn ruff_run(report: &Report) -> Option<&Run> {
    report.runs().iter().find(|run| run.tool == "ruff")
}

fn pin_findings<'a>(report: &'a Report, rule_id: &str) -> Vec<&'a Finding> {
    report
        .findings()
        .iter()
        .filter(|finding| finding.rule_id == rule_id)
        .collect()
}

/// The required Ruff run's pin evaluation, attributed to the pin
/// rule's counter row for this side.
fn pin_counter_is(
    counters: &[RuleCounters],
    record: &RuleRecord,
    executed: u64,
    fired: u64,
) -> bool {
    counters
        .iter()
        .find(|row| row.rule_id == record.id)
        .is_some_and(|row| {
            row.project == crate::COUNTER_PROJECT
                && row.rule_version == record.version.to_string()
                && row.applicable == 1
                && row.executed == executed
                && row.fired == fired
        })
}

/// The exact red oracle: only the evaluation of the pin predicate
/// is complete; the required native run is not.
fn red_proves(
    report: &Report,
    counters: &[RuleCounters],
    record: &RuleRecord,
    wrong_version: &str,
) -> bool {
    if report.verdict() != Verdict::Incomplete {
        return false;
    }
    let Some(run) = ruff_run(report) else {
        return false;
    };
    if !run.required
        || run.status != RunStatus::VersionMismatch
        || run.version.as_deref() != Some(wrong_version)
        || version_at_least(wrong_version, RUFF_VERSION)
        || run.native_exit.is_some()
        || run.targets != fixture_targets()
    {
        return false;
    }
    let pins = pin_findings(report, &record.id);
    if pins.len() != 1 || report.findings().len() != 1 {
        return false;
    }
    let finding = pins[0];
    finding.severity == record.binding.severity
        && finding.path == "sample.py"
        && finding.message.contains(RUFF_VERSION)
        && finding.message.contains(wrong_version)
        && pin_counter_is(counters, record, 1, 1)
}

/// The exact green oracle: the pinned Ruff actually ran clean.
fn green_proves(report: &Report, counters: &[RuleCounters], record: &RuleRecord) -> bool {
    if report.verdict() != Verdict::Pass || !report.findings().is_empty() {
        return false;
    }
    let Some(run) = ruff_run(report) else {
        return false;
    };
    run.required
        && run.status == RunStatus::Completed
        && run
            .version
            .as_deref()
            .is_some_and(|version| version_at_least(version, RUFF_VERSION))
        && run.native_exit == Some(0)
        && run.targets == fixture_targets()
        && pin_findings(report, &record.id).is_empty()
        && pin_counter_is(counters, record, 1, 0)
}

/// Replay a pin binding: commit the base tree, then judge the red
/// head with the wrong Ruff first on the entry list and the green
/// head with the caller's entries, both through the production
/// check path.
pub(super) fn replay_pin(root: &Path, record: &RuleRecord) -> ReplayOutcome {
    let incomplete = || ReplayOutcome::incomplete(&record.id);
    let (Some(red_dir), Some(green_dir)) = (
        fixture_dir(root, record, true),
        fixture_dir(root, record, false),
    ) else {
        return incomplete();
    };
    let base_dir = root.join("fixtures").join(&record.id).join("base");
    let wrong = match wrong_ruff() {
        Ok(wrong) => wrong,
        Err(reason) => {
            return ReplayOutcome {
                receipt: FixtureReceipt {
                    rule_id: record.id.clone(),
                    red_complete: false,
                    red_fired: false,
                    green_complete: false,
                    green_fired: false,
                },
                pin: Some(PinFailure::Precondition(reason)),
            };
        }
    };
    let parent_entries = parent_path_entries();
    let mut red_entries = vec![wrong.dir.clone()];
    red_entries.extend(parent_entries.iter().cloned());

    let run = |base_dir: &Path, red_dir: &Path, green_dir: &Path| -> Option<ReplayOutcome> {
        let (repo, base_oid) = build_repo(base_dir)?;
        let red_oid = set_tree(&repo, red_dir, &[])?;
        repo.git(&["reset", "-q", "--hard", &base_oid]).ok()?;
        let green_oid = set_tree(&repo, green_dir, &[])?;
        let side = |head: &str, entries: &[PathBuf]| {
            crate::check_with_record_and_path_entries(
                &repo.root,
                &base_oid,
                Some(head),
                record,
                entries,
            )
        };
        let red_outcome = side(&red_oid, &red_entries);
        let green_outcome = side(&green_oid, &parent_entries);
        let red_report = &red_outcome.report;
        let green_report = &green_outcome.report;
        let red_complete = red_proves(red_report, &red_outcome.counters, record, &wrong.version);
        let red_fired = !pin_findings(red_report, &record.id).is_empty();
        let green_complete = green_proves(green_report, &green_outcome.counters, record);
        let green_fired = !pin_findings(green_report, &record.id).is_empty();

        // A side that could not run its Ruff at all is a missing
        // replay precondition, not evidence about the fixtures. A
        // side that ran but matches no oracle shape is left as an
        // incomplete receipt so doctor reports the fixture itself.
        let mut pin = None;
        if !red_complete {
            pin = match ruff_run(red_report) {
                Some(run) => match run.status {
                    RunStatus::MissingTool => Some(PinFailure::MissingTool),
                    RunStatus::VersionMismatch
                        if run.version.as_deref() == Some(wrong.version.as_str()) =>
                    {
                        None
                    }
                    RunStatus::VersionMismatch => Some(PinFailure::Precondition(format!(
                        "red pin replay observed Ruff version {:?}, expected the \
                         wrong version {} supplied through AW_SWE_TEST_WRONG_RUFF",
                        run.version, wrong.version
                    ))),
                    RunStatus::Completed => Some(PinFailure::Precondition(
                        "red pin replay completed instead of observing the supplied \
                         wrong-version Ruff"
                            .to_string(),
                    )),
                    RunStatus::Failed => Some(PinFailure::Precondition(format!(
                        "red pin replay Ruff run failed: {}",
                        run.reason.as_deref().unwrap_or("unknown reason")
                    ))),
                },
                None => Some(PinFailure::Precondition(
                    "red pin replay produced no Ruff run".to_string(),
                )),
            };
        }
        if pin.is_none() && !green_complete {
            pin = match ruff_run(green_report) {
                Some(run) => match run.status {
                    RunStatus::MissingTool => Some(PinFailure::MissingTool),
                    RunStatus::VersionMismatch => Some(PinFailure::VersionMismatch),
                    RunStatus::Failed => Some(PinFailure::Precondition(format!(
                        "green pin replay Ruff run failed: {}",
                        run.reason.as_deref().unwrap_or("unknown reason")
                    ))),
                    RunStatus::Completed => None,
                },
                None => Some(PinFailure::Precondition(
                    "green pin replay produced no Ruff run".to_string(),
                )),
            };
        }
        Some(ReplayOutcome {
            receipt: FixtureReceipt {
                rule_id: record.id.clone(),
                red_complete,
                red_fired,
                green_complete,
                green_fired,
            },
            pin,
        })
    };
    run(&base_dir, &red_dir, &green_dir).unwrap_or_else(incomplete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use swe_registry::parse_record;

    const RECORD: &str = r#"
id = "CFG-002"
version = 1
kind = "hard"
claim = "pin"
trigger = ["python"]
applies = { include = ["**/*.py"], exclude = [] }
verifier = "native:ruff:pin"
predicate = "pin"
binding = { gate = "CI", required = true, severity = "error" }
precedence = "floor"
verdict = "code"
bypass = []
fixtures = { red = "fixtures/CFG-002/red", green = "fixtures/CFG-002/green" }
evidence = []
status = "active"
owner = "aw-swe"
"#;

    fn record() -> RuleRecord {
        parse_record("CFG-002.toml", RECORD)
            .record
            .expect("valid pin record")
    }

    fn run(status: RunStatus, version: Option<&str>, native_exit: Option<i32>) -> Run {
        Run {
            tool: "ruff".to_string(),
            required: true,
            status,
            rules: vec!["F401".to_string(), "RUF100".to_string()],
            targets: fixture_targets(),
            requested: Vec::new(),
            unsupported: Vec::new(),
            version: version.map(str::to_string),
            native_exit,
            reason: None,
        }
    }

    fn pin_finding(severity: &str, message: String) -> Finding {
        Finding {
            rule_id: "CFG-002".to_string(),
            severity: severity.to_string(),
            path: "sample.py".to_string(),
            line: 1,
            column: 1,
            message,
        }
    }

    fn counters(executed: u64, fired: u64) -> Vec<RuleCounters> {
        let mut row = RuleCounters::new("CFG-002", crate::COUNTER_PROJECT, "1");
        row.applicable = 1;
        row.executed = executed;
        row.fired = fired;
        vec![row]
    }

    #[test]
    fn red_proves_only_the_exact_observed_oracle() {
        let record = record();
        let message = format!(
            "Ruff version mismatch: expected minimum version {RUFF_VERSION} (>= {RUFF_VERSION}), observed 0.11.12"
        );
        let exact = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            vec![pin_finding("error", message.clone())],
            vec![run(RunStatus::VersionMismatch, Some("0.11.12"), None)],
            None,
        );
        assert_eq!(exact.verdict(), Verdict::Incomplete);
        assert!(red_proves(&exact, &counters(1, 1), &record, "0.11.12"));
        assert!(!red_proves(&exact, &counters(1, 0), &record, "0.11.12"));

        // A fabricated native exit, the pinned version, a missing
        // finding, or a native finding alongside the pin finding
        // each break the oracle; exit shape alone proves nothing.
        let with_exit = Report::new(
            None,
            None,
            vec![pin_finding("error", message.clone())],
            vec![run(RunStatus::VersionMismatch, Some("0.11.12"), Some(0))],
            None,
        );
        assert!(!red_proves(&with_exit, &counters(1, 1), &record, "0.11.12"));
        let pinned = Report::new(
            None,
            None,
            vec![pin_finding("error", message.clone())],
            vec![run(RunStatus::Completed, Some(RUFF_VERSION), Some(0))],
            None,
        );
        assert!(!red_proves(&pinned, &counters(1, 1), &record, "0.11.12"));
        let no_finding = Report::new(
            None,
            None,
            Vec::new(),
            vec![run(RunStatus::VersionMismatch, Some("0.11.12"), None)],
            None,
        );
        assert!(!red_proves(
            &no_finding,
            &counters(1, 1),
            &record,
            "0.11.12"
        ));
        let mut extra = pin_finding("error", message);
        extra.rule_id = "F401".to_string();
        let with_native = Report::new(
            None,
            None,
            vec![
                pin_finding(
                    "error",
                    format!(
                        "Ruff version mismatch: expected minimum version {RUFF_VERSION} (>= {RUFF_VERSION}), observed 0.11.12"
                    ),
                ),
                extra,
            ],
            vec![run(RunStatus::VersionMismatch, Some("0.11.12"), None)],
            None,
        );
        assert!(!red_proves(
            &with_native,
            &counters(1, 1),
            &record,
            "0.11.12"
        ));
    }

    #[test]
    fn green_proves_only_a_completed_pinned_clean_run() {
        let record = record();
        let exact = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            Vec::new(),
            vec![run(RunStatus::Completed, Some(RUFF_VERSION), Some(0))],
            None,
        );
        assert_eq!(exact.verdict(), Verdict::Pass);
        assert!(green_proves(&exact, &counters(1, 0), &record));

        let flagged = Report::new(
            Some("base".to_string()),
            Some("head".to_string()),
            vec![Finding {
                rule_id: "F401".to_string(),
                severity: "error".to_string(),
                path: "sample.py".to_string(),
                line: 1,
                column: 1,
                message: "unused".to_string(),
            }],
            vec![run(RunStatus::Completed, Some(RUFF_VERSION), Some(1))],
            None,
        );
        assert!(!green_proves(&flagged, &counters(1, 0), &record));
        let wrong = Report::new(
            None,
            None,
            Vec::new(),
            vec![run(RunStatus::VersionMismatch, Some("0.11.12"), None)],
            None,
        );
        assert!(!green_proves(&wrong, &counters(1, 0), &record));
    }
}
