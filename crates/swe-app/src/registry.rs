//! Registry doctor wiring: lint an explicit catalog snapshot, replay
//! each active rule's red/green fixtures through the same execution
//! path and typed binding as `check`, validate lifecycle transitions
//! against caller-supplied evidence, and validate exception-grant
//! data (shape, references, expiry) at a caller-chosen snapshot.
//! The catalog snapshot is only read, never mutated. Replay runs are
//! evidence for this invocation only; they never become production
//! counters.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use swe_model::counters::{Evaluation, consecutive_clean_evaluations};
use swe_registry::{
    Diagnostic, DoctorOptions, DoctorProfile, FixtureReceipt, KNOWN_VERIFIERS, RetirementEvidence,
    RuleRecord, Status, TransitionContext, VERIFIER_BUDGET, VERIFIER_GRANTS, VERIFIER_PIN,
    VERIFIER_SCOPE, VERIFIER_SUPPRESSION, lint_catalog_at_filtered, parse_record,
    validate_against_previous,
};

pub mod budget;
pub mod grants;
pub mod pin;

/// Fixture replay receipt for one active rule, as observed by running
/// its bound predicate over the red and green fixture trees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FixtureReplay {
    pub rule_id: String,
    pub verifier: String,
    pub red_complete: bool,
    pub red_fired: bool,
    pub green_complete: bool,
    pub green_fired: bool,
}

/// Outcome of one doctor invocation. Exit code: `2` when a required
/// replay could not complete (for example a wrong pinned Ruff) or
/// an exceptions snapshot could not be resolved or read,
/// else `1` when any diagnostic is an error, else `0`.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorOutcome {
    pub diagnostics: Vec<Diagnostic>,
    pub replays: Vec<FixtureReplay>,
    /// Verification of `aw-swe.lock` beside the catalog snapshot,
    /// computed from the snapshot files themselves, never from
    /// fixture replay results.
    pub lock: crate::catalog_lock::LockResult,
    pub exit_code: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PinFailure {
    VersionMismatch,
    MissingTool,
    /// A replay precondition (for example a missing or invalid
    /// wrong-version Ruff for the pin replay) was not met, so the
    /// replay could not run at all; doctor exits `2`.
    Precondition(String),
}

struct ReplayOutcome {
    receipt: FixtureReceipt,
    pin: Option<PinFailure>,
}

impl ReplayOutcome {
    fn incomplete(rule_id: &str) -> Self {
        Self {
            receipt: FixtureReceipt {
                rule_id: rule_id.to_string(),
                red_complete: false,
                red_fired: false,
                green_complete: false,
                green_fired: false,
            },
            pin: None,
        }
    }
}

/// Run the doctor over the catalog snapshot at `catalog_root` (a
/// product root holding `rules/` and `fixtures/`). When
/// `previous_catalog` is given, lifecycle transitions from that
/// snapshot are validated against the replay receipts and the
/// retirement evidence derived from `counters` (a JSON array of
/// `swe-model` evaluations). `exceptions`, when given, is read and
/// validated as grant data at the caller's chosen snapshot ref; it
/// never accepts a grant.
pub fn doctor(
    catalog_root: &Path,
    previous_catalog: Option<&Path>,
    counters: Option<&Path>,
    exceptions: Option<&grants::ExceptionsRequest>,
) -> DoctorOutcome {
    // The default doctor judges the legacy profile only: records
    // bound to the default verifiers, replayed through their
    // existing bindings. Python-floor records are judged by the
    // coverage surface, never acquired or replayed here. A
    // standalone catalog must bind every known verifier. In a
    // transition review (`--previous-catalog`), retiring the sole
    // rule for a verifier is the change under review, so the
    // orphan-check lint would mask the transition verdict.
    let options = DoctorOptions {
        check_all_verifiers_bound: previous_catalog.is_none(),
        ..DoctorOptions::default()
    };
    let mut diagnostics =
        lint_catalog_at_filtered(catalog_root, DoctorProfile::Legacy, &options).diagnostics;
    let (lock, lock_reason) = crate::catalog_lock::verify_directory(catalog_root);
    if let Some(reason) = &lock_reason {
        let code = if lock.status == "mismatch" {
            "lock-mismatch"
        } else {
            "lock-invalid"
        };
        diagnostics.push(
            Diagnostic::error(code, reason.clone()).with_path(crate::catalog_lock::LOCK_PATH),
        );
    }
    let records = legacy_records(read_records(catalog_root));
    let (retirement, counters_diag) = retirement_evidence(&records, counters);
    if let Some(diag) = counters_diag {
        diagnostics.push(diag);
    }

    let mut replays: Vec<FixtureReplay> = Vec::new();
    let mut receipts: Vec<FixtureReceipt> = Vec::new();
    let mut pin_incomplete = false;
    let now_epoch_seconds = grants::now_epoch_seconds();
    for record in records.iter().filter(|r| r.status == Status::Active) {
        let outcome = match record.verifier.as_str() {
            VERIFIER_SUPPRESSION => replay_suppression(catalog_root, record),
            VERIFIER_SCOPE => replay_scope(catalog_root, record),
            VERIFIER_GRANTS => {
                grants::replay_grants(catalog_root, record, &records, now_epoch_seconds)
            }
            VERIFIER_PIN => pin::replay_pin(catalog_root, record),
            VERIFIER_BUDGET => budget::replay_budget(catalog_root, record),
            _ => continue,
        };
        let receipt = outcome.receipt.clone();
        replays.push(FixtureReplay {
            rule_id: record.id.clone(),
            verifier: record.verifier.clone(),
            red_complete: receipt.red_complete,
            red_fired: receipt.red_fired,
            green_complete: receipt.green_complete,
            green_fired: receipt.green_fired,
        });
        receipts.push(receipt.clone());
        if let Some(pin) = outcome.pin {
            pin_incomplete = true;
            let (code, message): (&str, String) = match pin {
                PinFailure::VersionMismatch => (
                    "version_mismatch",
                    "fixture replay did not complete: the Ruff on PATH is below the \
                     minimum version, so no fixture result is recognized"
                        .to_string(),
                ),
                PinFailure::MissingTool => (
                    "missing-tool",
                    "fixture replay did not complete: no Ruff satisfying the minimum \
                     version was found on PATH"
                        .to_string(),
                ),
                PinFailure::Precondition(reason) => (
                    "pin-replay-precondition",
                    format!("fixture replay did not complete: {reason}"),
                ),
            };
            diagnostics.push(Diagnostic::error(code, message).with_rule(record.id.clone()));
        } else if !receipt.proves_promotion() {
            diagnostics.push(
                Diagnostic::error(
                    "failing-fixture",
                    format!(
                        "fixture replay for {} did not prove the binding: {}",
                        record.id,
                        receipt_gaps(&receipt)
                    ),
                )
                .with_rule(record.id.clone())
                .with_path(
                    record
                        .fixtures
                        .red
                        .clone()
                        .unwrap_or_else(|| format!("fixtures/{}/red", record.id)),
                ),
            );
        }
    }

    if let Some(previous_root) = previous_catalog {
        let previous = legacy_records(read_records(previous_root));
        let ctx = TransitionContext {
            known_verifiers: KNOWN_VERIFIERS.iter().map(|s| s.to_string()).collect(),
            receipts,
            retirement_evidence: retirement,
            active_rule_ids: BTreeSet::new(),
        };
        diagnostics.extend(validate_against_previous(&previous, &records, &ctx));
    }

    let mut grants_incomplete = false;
    if let Some(request) = exceptions {
        let (grant_diagnostics, incomplete) =
            grants::evaluate_exceptions_request(request, &records, now_epoch_seconds);
        diagnostics.extend(grant_diagnostics);
        grants_incomplete = incomplete;
    }

    let exit_code = if pin_incomplete || grants_incomplete {
        2
    } else if diagnostics.iter().any(Diagnostic::is_error) {
        1
    } else {
        0
    };
    DoctorOutcome {
        diagnostics,
        replays,
        lock,
        exit_code,
    }
}

fn receipt_gaps(receipt: &FixtureReceipt) -> String {
    let mut gaps = Vec::new();
    if !receipt.red_complete {
        gaps.push("red replay did not complete");
    }
    if !receipt.red_fired {
        gaps.push("red fixture did not fire the rule");
    }
    if !receipt.green_complete {
        gaps.push("green replay did not complete");
    }
    if receipt.green_fired {
        gaps.push("green fixture fired the rule");
    }
    if gaps.is_empty() {
        gaps.push("receipt does not prove promotion");
    }
    gaps.join("; ")
}

fn read_records(root: &Path) -> Vec<RuleRecord> {
    let rules_dir = root.join("rules");
    let Ok(entries) = fs::read_dir(&rules_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|name| {
            let text = fs::read_to_string(rules_dir.join(name)).ok()?;
            parse_record(name.clone(), &text).record
        })
        .collect()
}

/// Records the default doctor profile judges: those bound to a
/// default-profile verifier.
fn legacy_records(records: Vec<RuleRecord>) -> Vec<RuleRecord> {
    records
        .into_iter()
        .filter(|record| DoctorProfile::Legacy.includes(record))
        .collect()
}

fn retirement_evidence(
    records: &[RuleRecord],
    counters: Option<&Path>,
) -> (Vec<RetirementEvidence>, Option<Diagnostic>) {
    let Some(path) = counters else {
        return (Vec::new(), None);
    };
    let bad = |message: String| {
        (
            Vec::new(),
            Some(
                Diagnostic::error("invalid-counters", message)
                    .with_path(path.display().to_string()),
            ),
        )
    };
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            return bad(format!(
                "cannot read counters artifact {}: {e}",
                path.display()
            ));
        }
    };
    let evaluations: Vec<Evaluation> = match serde_json::from_str(&text) {
        Ok(evaluations) => evaluations,
        Err(e) => {
            return bad(format!(
                "cannot parse counters artifact {} as a JSON array of evaluations: {e}",
                path.display()
            ));
        }
    };
    let mut evidence = Vec::new();
    for record in records {
        let mut dimensions: Vec<(String, String)> = Vec::new();
        for evaluation in &evaluations {
            if evaluation.rule_id == record.id {
                let dim = (evaluation.project.clone(), evaluation.rule_version.clone());
                if !dimensions.contains(&dim) {
                    dimensions.push(dim);
                }
            }
        }
        if dimensions.is_empty() {
            continue;
        }
        let streak = dimensions
            .iter()
            .map(|(project, version)| {
                consecutive_clean_evaluations(&evaluations, &record.id, project, version)
            })
            .max()
            .unwrap_or(0);
        evidence.push(RetirementEvidence::new(record.id.clone(), streak));
    }
    (evidence, None)
}

fn fixture_dir(root: &Path, record: &RuleRecord, red: bool) -> Option<PathBuf> {
    let rel = if red {
        &record.fixtures.red
    } else {
        &record.fixtures.green
    };
    rel.as_ref().map(|r| root.join(r))
}

/// Replay a suppression binding: build the fixture trees as real
/// commits and run the same check orchestration as production.
fn replay_suppression(root: &Path, record: &RuleRecord) -> ReplayOutcome {
    let (Some(base_dir), Some(red_dir), Some(green_dir)) = (
        fixture_dir(root, record, true)
            .map(|_| root.join("fixtures").join(&record.id).join("base")),
        fixture_dir(root, record, true),
        fixture_dir(root, record, false),
    ) else {
        return ReplayOutcome::incomplete(&record.id);
    };
    let run = |base_dir: &Path, red_dir: &Path, green_dir: &Path| -> Option<ReplayOutcome> {
        let (repo, base_oid) = build_repo(base_dir)?;
        let red_oid = set_tree(&repo, red_dir, &[])?;
        repo.git(&["reset", "-q", "--hard", &base_oid]).ok()?;
        let green_oid = set_tree(&repo, green_dir, &[])?;
        let mut pin = None;
        let mut side = |head: &str| {
            let outcome = crate::check_with_record(&repo.root, &base_oid, Some(head), record);
            let report = &outcome.report;
            for run in report.runs() {
                if run.tool == "ruff" {
                    match run.status {
                        swe_model::RunStatus::VersionMismatch => {
                            pin = Some(PinFailure::VersionMismatch);
                        }
                        swe_model::RunStatus::MissingTool => pin = Some(PinFailure::MissingTool),
                        _ => {}
                    }
                }
            }
            let complete = report.reason().is_none()
                && !report.runs().is_empty()
                && report.runs().iter().all(|r| r.is_completed());
            let fired = report
                .findings()
                .iter()
                .any(|finding| finding.rule_id == record.id);
            (complete, fired)
        };
        let (red_complete, red_fired) = side(&red_oid);
        let (green_complete, green_fired) = side(&green_oid);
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
    run(&base_dir, &red_dir, &green_dir).unwrap_or_else(|| ReplayOutcome::incomplete(&record.id))
}

/// Replay a scope binding: commit the base tree, create the approval
/// manifest through the same init path as `scope init` (allow =
/// `applies.include`, forbid = `applies.exclude`), commit it as the
/// approved ref, then judge red/green heads through the same scope
/// evaluation as `scope check`. Candidate trees are composed with
/// the base plan bytes and the unchanged approved manifest.
fn replay_scope(root: &Path, record: &RuleRecord) -> ReplayOutcome {
    let incomplete = || ReplayOutcome::incomplete(&record.id);
    let (Some(red_dir), Some(green_dir)) = (
        fixture_dir(root, record, true),
        fixture_dir(root, record, false),
    ) else {
        return incomplete();
    };
    let base_dir = root.join("fixtures").join(&record.id).join("base");
    let Some(plan_rel) = find_plan_rel(&base_dir) else {
        return incomplete();
    };
    let Ok(plan_bytes) = fs::read(base_dir.join(&plan_rel)) else {
        return incomplete();
    };
    let Ok(plan_text) = String::from_utf8(plan_bytes.clone()) else {
        return incomplete();
    };
    let Some(section) = first_heading(&plan_text) else {
        return incomplete();
    };

    let run = |base_dir: &Path, red_dir: &Path, green_dir: &Path| -> Option<ReplayOutcome> {
        let (repo, base_oid) = build_repo(base_dir)?;
        let task = "doctor-replay";
        let init = crate::scope::init_manifest(
            &repo.root,
            &crate::scope::ScopeInitRequest {
                task: task.to_string(),
                base: base_oid.clone(),
                plan: plan_rel.clone(),
                section: section.clone(),
                allow: record.applies.include.clone(),
                forbid: record.applies.exclude.clone(),
                criteria: Vec::new(),
                uc: None,
            },
        )
        .ok()?;
        let manifest_bytes = fs::read(&init.path).ok()?;
        let approved_oid = commit_all(&repo, "approved scope")?;
        let overlays = [
            (plan_rel.clone(), plan_bytes.clone()),
            (init.manifest_path.clone(), manifest_bytes),
        ];
        let red_oid = set_tree(&repo, red_dir, &overlays)?;
        repo.git(&["reset", "-q", "--hard", &approved_oid]).ok()?;
        let green_oid = set_tree(&repo, green_dir, &overlays)?;
        let side = |head: &str| {
            let eval = crate::scope::evaluate_scope(
                &repo.root,
                &crate::scope::ScopeRequest {
                    task,
                    scope_ref: &approved_oid,
                },
                head,
                None,
            );
            (eval.incomplete_code.is_none(), !eval.findings.is_empty())
        };
        let (red_complete, red_fired) = side(&red_oid);
        let (green_complete, green_fired) = side(&green_oid);
        Some(ReplayOutcome {
            receipt: FixtureReceipt {
                rule_id: record.id.clone(),
                red_complete,
                red_fired,
                green_complete,
                green_fired,
            },
            pin: None,
        })
    };
    run(&base_dir, &red_dir, &green_dir).unwrap_or_else(incomplete)
}

fn find_plan_rel(base_dir: &Path) -> Option<String> {
    if base_dir.join("plan.md").is_file() {
        return Some("plan.md".to_string());
    }
    let mut names: Vec<String> = fs::read_dir(base_dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names.into_iter().next()
}

fn first_heading(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix('#') {
            let heading = rest.trim_start_matches('#').trim();
            if !heading.is_empty() {
                return Some(heading.to_string());
            }
        }
    }
    None
}

/// A scratch Git repository removed on drop.
struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create() -> Option<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-doctor-{}-{counter}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).ok()?;
        let repo = Self { root };
        repo.git(&["init", "-q", "--initial-branch=main", "."])
            .ok()?;
        repo.git(&["config", "user.email", "doctor@example.com"])
            .ok()?;
        repo.git(&["config", "user.name", "aw-swe doctor"]).ok()?;
        repo.git(&["config", "commit.gpgsign", "false"]).ok()?;
        repo.git(&["config", "core.autocrlf", "false"]).ok()?;
        Some(repo)
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.root).args(args);
        for name in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        ] {
            command.env_remove(name);
        }
        command.env("GIT_TERMINAL_PROMPT", "0");
        command.stdin(Stdio::null());
        let output = command
            .output()
            .map_err(|e| format!("cannot run git {}: {e}", args.join(" ")))?;
        if !output.status.success() {
            return Err(format!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn build_repo(base_tree: &Path) -> Option<(TempRepo, String)> {
    let repo = TempRepo::create()?;
    copy_tree(base_tree, &repo.root)?;
    let base_oid = commit_all(&repo, "fixture base")?;
    Some((repo, base_oid))
}

fn commit_all(repo: &TempRepo, message: &str) -> Option<String> {
    repo.git(&["add", "-A"]).ok()?;
    repo.git(&["commit", "-q", "-m", message]).ok()?;
    repo.git(&["rev-parse", "HEAD"]).ok()
}

/// Replace the worktree with `tree`'s contents, write overlay files,
/// and commit on the current HEAD.
fn set_tree(repo: &TempRepo, tree: &Path, overlays: &[(String, Vec<u8>)]) -> Option<String> {
    clear_tree(&repo.root)?;
    copy_tree(tree, &repo.root)?;
    for (relative, bytes) in overlays {
        let dest = repo.root.join(relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).ok()?;
        }
        fs::write(&dest, bytes).ok()?;
    }
    commit_all(repo, "fixture candidate")
}

fn clear_tree(root: &Path) -> Option<()> {
    for entry in fs::read_dir(root).ok()?.flatten() {
        if entry.file_name() == ".git" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            fs::remove_dir_all(&path).ok()?;
        } else {
            fs::remove_file(&path).ok()?;
        }
    }
    Some(())
}

fn copy_tree(src: &Path, dst: &Path) -> Option<()> {
    for entry in fs::read_dir(src).ok()?.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            fs::create_dir_all(&to).ok()?;
            copy_tree(&from, &to)?;
        } else if from.is_file() {
            fs::copy(&from, &to).ok()?;
        }
    }
    Some(())
}
