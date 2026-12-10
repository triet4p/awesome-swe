//! Exception-grant wiring for doctor: read one caller-chosen
//! snapshot, parse grants with the registry's shared typed parse,
//! and validate references/expiry through `swe-policy` with one
//! snapshot clock. Valid grant data is a note only; nothing here
//! accepts a grant, records a disposition, or feeds `check`.

use std::cell::RefCell;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_context::git::{SnapshotBlobKind, read_snapshot_blob, resolve_commit, snapshot_blob_kind};
use swe_policy::exceptions::{BlobKind, CatalogRule, GrantSnapshot, validate_grants};
use swe_registry::{Diagnostic, RuleRecord, Status, parse_grants};

use super::{ReplayOutcome, build_repo, fixture_dir, set_tree};

/// Canonical grant file path inside a user repository snapshot.
pub const EXCEPTIONS_PATH: &str = ".swe/exceptions.toml";
/// Diagnostic code for a valid grant's data-only note.
pub const CODE_GRANT_DATA_VALID: &str = "grant-data-valid";
/// Diagnostic code when the requested exceptions snapshot cannot be
/// resolved or read (doctor exits `2`).
pub const CODE_UNRESOLVED_SNAPSHOT: &str = "unresolved-exceptions-snapshot";

/// One explicit doctor exceptions request: the snapshot-relative
/// path to read and the ref that snapshot is resolved from. Both
/// halves are required; there is no default snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExceptionsRequest {
    pub path: String,
    pub snapshot_ref: String,
}

/// Whole-seconds UTC clock for one doctor invocation.
pub fn now_epoch_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Outcome of reading and validating the grants at one commit:
/// completed diagnostics (possibly empty), or the snapshot could
/// not be read at all.
enum GrantEvaluation {
    Completed(Vec<Diagnostic>),
    Incomplete(String),
}

/// Snapshot lookup over one resolved commit, recording the first
/// lookup failure so a Git error is never read as "absent".
struct CommitSnapshot<'a> {
    dir: &'a Path,
    commit_oid: &'a str,
    failure: RefCell<Option<String>>,
}

impl GrantSnapshot for CommitSnapshot<'_> {
    fn blob_kind(&self, path: &str) -> Option<BlobKind> {
        match snapshot_blob_kind(self.dir, self.commit_oid, path) {
            Ok(Some(SnapshotBlobKind::Regular)) => Some(BlobKind::Regular),
            Ok(Some(_)) => Some(BlobKind::NonRegular),
            Ok(None) => None,
            Err(err) => {
                let mut failure = self.failure.borrow_mut();
                if failure.is_none() {
                    *failure = Some(err.to_string());
                }
                None
            }
        }
    }
}

fn catalog_view(records: &[RuleRecord]) -> Vec<CatalogRule> {
    records
        .iter()
        .map(|r| CatalogRule {
            id: r.id.clone(),
            active: r.status == Status::Active,
            include: r.applies.include.clone(),
            exclude: r.applies.exclude.clone(),
        })
        .collect()
}

/// Read the grants file at one resolved commit and validate it:
/// registry shape parse first, then the policy reference/expiry
/// pass over the shape-valid records. Approval content is never
/// read. A shape-invalid record blocks only itself.
fn evaluate_grants_at(
    dir: &Path,
    commit_oid: &str,
    exceptions_path: &str,
    records: &[RuleRecord],
    now_epoch_seconds: i64,
) -> GrantEvaluation {
    let blob = match read_snapshot_blob(dir, commit_oid, exceptions_path) {
        Ok(blob) => blob,
        Err(err) => {
            return GrantEvaluation::Incomplete(format!(
                "cannot read exceptions file {exceptions_path:?} at {commit_oid}: {err}"
            ));
        }
    };
    let Some(blob) = blob else {
        return GrantEvaluation::Incomplete(format!(
            "exceptions file {exceptions_path:?} is not present at {commit_oid}"
        ));
    };
    if blob.kind != SnapshotBlobKind::Regular {
        return GrantEvaluation::Incomplete(format!(
            "exceptions path {exceptions_path:?} at {commit_oid} is not a regular file"
        ));
    }
    let text = match String::from_utf8(blob.content) {
        Ok(text) => text,
        Err(_) => {
            return GrantEvaluation::Completed(vec![
                Diagnostic::error(
                    "invalid-grant-shape",
                    "exceptions document is not valid UTF-8",
                )
                .with_path(exceptions_path.to_string()),
            ]);
        }
    };
    let parsed = parse_grants(&text);
    let catalog = catalog_view(records);
    let snapshot = CommitSnapshot {
        dir,
        commit_oid,
        failure: RefCell::new(None),
    };
    let inputs: Vec<swe_policy::exceptions::Grant<'_>> = parsed
        .grants
        .iter()
        .map(|g| swe_policy::exceptions::Grant {
            index: g.index,
            rule: &g.rule,
            target: &g.target,
            approval: &g.approval,
            valid_until_epoch_seconds: g.expiry.valid_until_epoch_seconds(),
        })
        .collect();
    let outcome = validate_grants(&inputs, &catalog, &snapshot, now_epoch_seconds);
    if let Some(failure) = snapshot.failure.into_inner() {
        return GrantEvaluation::Incomplete(format!(
            "cannot look up grant references at {commit_oid}: {failure}"
        ));
    }

    let mut diagnostics = parsed.diagnostics;
    let valid: std::collections::BTreeSet<usize> = outcome.valid.iter().copied().collect();
    let rule_of = |index: usize| -> &str {
        parsed
            .grants
            .iter()
            .find(|g| g.index == index)
            .map(|g| g.rule.as_str())
            .unwrap_or_default()
    };
    for issue in &outcome.issues {
        diagnostics.push(
            Diagnostic::error(issue.code, issue.message.clone())
                .with_rule(issue.rule.clone())
                .with_path(format!("grants[{}].{}", issue.index, issue.field)),
        );
    }
    for grant in &parsed.grants {
        if valid.contains(&grant.index) {
            diagnostics.push(
                Diagnostic::note(
                    CODE_GRANT_DATA_VALID,
                    "grant data is valid; this is not a disposition and does not \
                     accept the grant or apply any suppression",
                )
                .with_rule(rule_of(grant.index).to_string())
                .with_path(format!("grants[{}]", grant.index)),
            );
        }
    }
    GrantEvaluation::Completed(diagnostics)
}

/// Evaluate one explicit `--exceptions`/`--exceptions-ref` request:
/// resolve the ref once in the current repository, then read and
/// validate only that snapshot. Returns the diagnostics plus
/// whether the snapshot could not be resolved/read (doctor `2`).
pub fn evaluate_exceptions_request(
    request: &ExceptionsRequest,
    records: &[RuleRecord],
    now_epoch_seconds: i64,
) -> (Vec<Diagnostic>, bool) {
    let cwd = match env::current_dir() {
        Ok(cwd) => cwd,
        Err(err) => {
            return (
                vec![Diagnostic::error(
                    CODE_UNRESOLVED_SNAPSHOT,
                    format!("cannot determine current directory: {err}"),
                )],
                true,
            );
        }
    };
    let commit_oid = match resolve_commit(&cwd, &request.snapshot_ref) {
        Ok(oid) => oid,
        Err(err) => {
            return (
                vec![
                    Diagnostic::error(
                        CODE_UNRESOLVED_SNAPSHOT,
                        format!(
                            "cannot resolve exceptions ref {:?}: {err}",
                            request.snapshot_ref
                        ),
                    )
                    .with_path(request.path.clone()),
                ],
                true,
            );
        }
    };
    match evaluate_grants_at(&cwd, &commit_oid, &request.path, records, now_epoch_seconds) {
        GrantEvaluation::Completed(diagnostics) => (diagnostics, false),
        GrantEvaluation::Incomplete(message) => (
            vec![
                Diagnostic::error(CODE_UNRESOLVED_SNAPSHOT, message)
                    .with_path(request.path.clone()),
            ],
            true,
        ),
    }
}

/// Fixture files under `dir` as `(repo-relative POSIX path, bytes)`
/// overlays over the base tree, sorted by path.
fn collect_overlays(dir: &Path) -> Option<Vec<(String, Vec<u8>)>> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Option<()> {
        for entry in fs::read_dir(dir).ok()?.flatten() {
            let from = entry.path();
            if from.is_dir() && !from.is_symlink() {
                walk(base, &from, out)?;
            } else if from.is_file() {
                let rel = from
                    .strip_prefix(base)
                    .ok()?
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, fs::read(&from).ok()?));
            }
        }
        Some(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Some(out)
}

/// Replay a grant-data binding: commit the base tree, overlay each
pub(super) fn replay_grants(
    root: &Path,
    record: &RuleRecord,
    records: &[RuleRecord],
    now_epoch_seconds: i64,
) -> ReplayOutcome {
    let incomplete = || ReplayOutcome::incomplete(&record.id);
    let (Some(red_dir), Some(green_dir)) = (
        fixture_dir(root, record, true),
        fixture_dir(root, record, false),
    ) else {
        return incomplete();
    };
    let base_dir: PathBuf = root.join("fixtures").join(&record.id).join("base");
    let (Some(red_overlays), Some(green_overlays)) =
        (collect_overlays(&red_dir), collect_overlays(&green_dir))
    else {
        return incomplete();
    };

    let run = |base_dir: &Path,
               red_overlays: &[(String, Vec<u8>)],
               green_overlays: &[(String, Vec<u8>)]|
     -> Option<ReplayOutcome> {
        let (repo, base_oid) = build_repo(base_dir)?;
        let red_oid = set_tree(&repo, base_dir, red_overlays)?;
        repo.git(&["reset", "-q", "--hard", &base_oid]).ok()?;
        let green_oid = set_tree(&repo, base_dir, green_overlays)?;
        let side = |head: &str| match evaluate_grants_at(
            &repo.root,
            head,
            EXCEPTIONS_PATH,
            records,
            now_epoch_seconds,
        ) {
            GrantEvaluation::Completed(diagnostics) => {
                (true, diagnostics.iter().any(Diagnostic::is_error))
            }
            GrantEvaluation::Incomplete(_) => (false, false),
        };
        let (red_complete, red_fired) = side(&red_oid);
        let (green_complete, green_fired) = side(&green_oid);
        Some(ReplayOutcome {
            receipt: swe_registry::FixtureReceipt {
                rule_id: record.id.clone(),
                red_complete,
                red_fired,
                green_complete,
                green_fired,
            },
            pin: None,
        })
    };
    run(&base_dir, &red_overlays, &green_overlays).unwrap_or_else(incomplete)
}
