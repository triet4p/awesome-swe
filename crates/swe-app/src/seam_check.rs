//! Trusted seam leg for an approved scope manifest that declares a
//! use case (`uc`).
//!
//! Authority comes only from the approved snapshot: the seam for
//! `uc` is read at the caller-supplied approved scope commit, never
//! from the candidate head or the worktree, and the approved commit
//! must differ from the candidate head. A `uc` with no seam in that
//! snapshot is incomplete (`no-seam`); a seam that cannot be read,
//! has the wrong shape or slug, or comes from the candidate itself
//! is likewise incomplete, never a silent pass. With no `uc` there
//! is no seam leg at all.
//!
//! The predicate runs over the caller's already-collected changed
//! paths (both ends of rename/copy entries), so the seam and the
//! scope check share one diff. `exclude` removes a path from the
//! seam check only; the scope check still judges it.
//!
//! Widening is judged against the seam recorded at the manifest
//! base: adding an `allow` glob, removing a `deny` glob, or adding
//! an `exclude` glob opens the path set. A widened seam takes
//! effect only when the approved manifest carries an extension
//! (its `reason` and `approved_by` are validated when the manifest
//! is parsed), recorded by a `seam-widened` counter row; without
//! one, the widening openings are denied while the approved
//! tightening still applies. Tightening needs no reason. A first
//! seam with no baseline is an initial grant, not widening.

use std::path::Path;

use swe_check::seam::{SeamBinding, SeamFinding, SeamFindingKind, check_seam};
use swe_model::seam::Seam;
use swe_policy::scope::{ScopeManifest, parse_seam_for_uc};

use crate::scope::show_bytes;

/// Rule identifier stamped on seam findings and counters. The
/// catalog binding in the registry is wired separately; until it
/// resolves through the catalog this leg stamps the hard rule id
/// and severity directly.
pub(crate) const SEAM_RULE_ID: &str = "SCP-004";
pub(crate) const SEAM_SEVERITY: &str = "error";
pub(crate) const SEAM_COUNTER_VERSION: &str = "1";
/// Rule identifier of the counter row recording a granted seam
/// widening. Counters are the machine-readable report channel, so
/// widening evidence travels there, not only in warnings.
pub(crate) const SEAM_WIDENED_COUNTER_ID: &str = "seam-widened";

/// Outcome of the trusted seam leg over one changed-path set.
pub(crate) enum SeamOutcome {
    /// The manifest declares no `uc`: no seam leg applies.
    NotApplicable,
    /// The predicate ran over the effective trusted seam.
    Ran {
        findings: Vec<SeamFinding>,
        /// True only for an approved widening granted by a reasoned
        /// extension in the approved manifest.
        widened: bool,
    },
    /// The seam leg could not complete; the caller records a
    /// required incomplete run with this stable code.
    Incomplete { code: &'static str, detail: String },
}

/// Evaluate the seam named by `manifest.uc` for `changed_paths`.
/// `scope_oid` is the approved scope commit and `head_oid` the
/// candidate head, both already resolved by the caller; the seam
/// is read at `scope_oid` only.
pub(crate) fn evaluate_seam_leg(
    root: &Path,
    scope_oid: &str,
    head_oid: &str,
    manifest: &ScopeManifest,
    changed_paths: &[String],
) -> SeamOutcome {
    let Some(uc) = manifest.uc.as_deref() else {
        return SeamOutcome::NotApplicable;
    };
    let seam_path = Seam::seam_path(uc);
    if scope_oid == head_oid {
        return SeamOutcome::Incomplete {
            code: "seam-same-ref",
            detail: format!(
                "approved seam ref {scope_oid} is the candidate head; \
                 seam authority must come from a snapshot independent \
                 of the candidate ({seam_path})"
            ),
        };
    }
    let approved = match read_seam(root, scope_oid, uc) {
        None => {
            return SeamOutcome::Incomplete {
                code: "no-seam",
                detail: format!(
                    "uc {uc:?} requires a seam at {seam_path} in the \
                     approved scope ref, but none is present"
                ),
            };
        }
        Some(Err(detail)) => {
            return SeamOutcome::Incomplete {
                code: "invalid-seam",
                detail,
            };
        }
        Some(Ok(seam)) => seam,
    };
    let baseline = match read_seam(root, &manifest.base, uc) {
        None => None,
        Some(Err(detail)) => {
            return SeamOutcome::Incomplete {
                code: "invalid-seam",
                detail: format!("baseline seam at manifest base: {detail}"),
            };
        }
        Some(Ok(seam)) => Some(seam),
    };
    let (effective, widened) = match &baseline {
        None => (approved, false),
        Some(baseline) if widens(&approved, baseline) => {
            if manifest.extensions.is_empty() {
                // Unreasoned widening is not granted: openings are
                // denied, but approved tightening still applies.
                (deny_widening(&approved, baseline), false)
            } else {
                (approved, true)
            }
        }
        Some(_) => (approved, false),
    };
    let binding = SeamBinding {
        rule_id: SEAM_RULE_ID,
        severity: SEAM_SEVERITY,
    };
    let findings = check_seam(
        changed_paths,
        &effective.allow,
        &effective.deny,
        &effective.exclude,
        &binding,
    );
    SeamOutcome::Ran { findings, widened }
}

/// The approved seam with its widening openings denied against the
/// baseline: uncovered `allow` and `exclude` globs are dropped and
/// baseline `deny` globs no approved `deny` covers are restored,
/// while every approved tightening (added `deny`, removed
/// `allow`/`exclude`) is kept.
fn deny_widening(approved: &Seam, baseline: &Seam) -> Seam {
    let mut effective = approved.clone();
    effective
        .allow
        .retain(|g| baseline.allow.iter().any(|b| glob_covers(b, g)));
    for denied in &baseline.deny {
        if !approved.deny.iter().any(|a| glob_covers(a, denied)) {
            effective.deny.push(denied.clone());
        }
    }
    effective
        .exclude
        .retain(|g| baseline.exclude.iter().any(|b| glob_covers(b, g)));
    effective
}

/// Whether `approved` opens the path set relative to `baseline` at
/// the pattern level: an `allow` glob not covered by any baseline
/// `allow` glob, a baseline `deny` glob no longer covered by any
/// approved `deny` glob, or an `exclude` glob not covered by any
/// baseline `exclude` glob. Removing `allow`/`exclude` globs or
/// adding `deny` globs is tightening, never widening.
fn widens(approved: &Seam, baseline: &Seam) -> bool {
    approved
        .allow
        .iter()
        .any(|g| !baseline.allow.iter().any(|b| glob_covers(b, g)))
        || baseline
            .deny
            .iter()
            .any(|d| !approved.deny.iter().any(|a| glob_covers(a, d)))
        || approved
            .exclude
            .iter()
            .any(|g| !baseline.exclude.iter().any(|b| glob_covers(b, g)))
}

/// Syntactic coverage between two globs: `coverer` covers
/// `covered` when they are equal, when `coverer` is `**`, or when
/// `coverer` is a `dir/**` glob and `covered` names a path or glob
/// below `dir/`. Partial-segment wildcards never cover, so the
/// comparison stays conservative (it may over-report widening for
/// exotic overlaps, never under-report a plain opening).
fn glob_covers(coverer: &str, covered: &str) -> bool {
    if coverer == covered || coverer == "**" {
        return true;
    }
    match coverer.strip_suffix("/**") {
        Some(prefix) => covered.starts_with(&format!("{prefix}/")),
        None => false,
    }
}

/// Read and validate the seam for `uc` at one commit. `None` means
/// no seam file is present there; `Some(Err)` means a present seam
/// is unreadable, malformed, or belongs to another `uc`.
fn read_seam(root: &Path, commit: &str, uc: &str) -> Option<Result<Seam, String>> {
    let seam_path = Seam::seam_path(uc);
    let bytes = show_bytes(root, commit, &seam_path)?;
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            return Some(Err(format!(
                "approved seam {seam_path} at {commit} is not UTF-8"
            )));
        }
    };
    Some(
        parse_seam_for_uc(&text, uc)
            .map_err(|e| format!("approved seam {seam_path} at {commit} is invalid: {e}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use swe_model::Verdict;
    use swe_policy::scope::{ScopeExtension, plan_section_hash, seam_to_toml_string};

    const PLAN: &str = "# Plan\n\n## Task scope\n\nbody line\n";
    const TASK: &str = "task-parser";
    const UC: &str = "add-parser-variant";
    const MANIFEST_PATH: &str = ".swe/scope/task-parser.toml";
    const SEAM_PATH: &str = ".swe/seams/add-parser-variant.toml";

    fn seam(allow: &[&str], deny: &[&str], exclude: &[&str]) -> Seam {
        Seam {
            uc: UC.into(),
            allow: allow.iter().map(|s| (*s).to_string()).collect(),
            deny: deny.iter().map(|s| (*s).to_string()).collect(),
            exclude: exclude.iter().map(|s| (*s).to_string()).collect(),
            derived_from: None,
        }
    }

    fn seam_text(allow: &[&str], deny: &[&str], exclude: &[&str]) -> String {
        seam_to_toml_string(&seam(allow, deny, exclude)).expect("seam serializes")
    }

    /// Seam allow patterns that also cover the approval files the
    /// test heads inherit, so only the candidate paths under test
    /// can fire.
    fn allow_with_approval_files(extra: &[&'static str]) -> Vec<&'static str> {
        let mut allow = vec!["src/parser/**", MANIFEST_PATH, SEAM_PATH];
        allow.extend(extra.iter().copied());
        allow
    }

    #[test]
    fn widening_is_pattern_level_opening_only() {
        let base = seam(&["src/**"], &["src/old/**"], &["gen/**"]);
        assert!(!widens(&base, &base));
        let added_allow = seam(&["src/**", "docs/**"], &["src/old/**"], &["gen/**"]);
        assert!(widens(&added_allow, &base));
        let removed_deny = seam(&["src/**"], &[], &["gen/**"]);
        assert!(widens(&removed_deny, &base));
        let added_exclude = seam(&["src/**"], &["src/old/**"], &["gen/**", "snap/**"]);
        assert!(widens(&added_exclude, &base));
        let tightened = seam(&["src/parser/**"], &["src/old/**", "src/new/**"], &[]);
        assert!(!widens(&tightened, &base));
    }

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestRepo {
        root: PathBuf,
    }

    use std::path::PathBuf;

    impl TestRepo {
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-seam-check-test-{}-{counter}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create test repo dir");
            let repo = TestRepo { root };
            repo.git(&["init", "-q", "--initial-branch=main", "."]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn git(&self, args: &[&str]) {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            cmd.env("GIT_CONFIG_NOSYSTEM", "1");
            cmd.env("GIT_TERMINAL_PROMPT", "0");
            cmd.stdin(Stdio::null());
            cmd.args(args);
            let output = cmd.output().expect("run git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        fn write(&self, relative: &str, content: &str) {
            let dest = self.root.join(relative);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(&dest, content).expect("write test file");
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.rev_parse("HEAD")
        }

        fn rev_parse(&self, rev: &str) -> String {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root).args(["rev-parse", rev]);
            let output = cmd.output().expect("run git rev-parse");
            assert!(output.status.success());
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn manifest_text(base: &str, uc: Option<&str>, forbid: &[&str], extension: bool) -> String {
        let manifest = ScopeManifest {
            task: TASK.into(),
            base: base.to_string(),
            created_at: "2026-01-02T03:04:05Z".into(),
            plan: "docs/plan.md".into(),
            section: "Task scope".into(),
            plan_hash: plan_section_hash(PLAN, "Task scope").expect("plan hash"),
            allow: vec!["src/**".into(), MANIFEST_PATH.into(), SEAM_PATH.into()],
            forbid: forbid.iter().map(|s| (*s).to_string()).collect(),
            criteria: Vec::new(),
            uc: uc.map(str::to_string),
            extensions: if extension {
                vec![ScopeExtension {
                    paths: vec!["src/extra/**".into()],
                    reason: "approved widening".into(),
                    approved_by: "owner".into(),
                    at: "2026-01-03T00:00:00Z".into(),
                }]
            } else {
                Vec::new()
            },
        };
        manifest.to_toml_string().expect("manifest serializes")
    }

    /// Base commit (plan and sources, optional baseline seam), then
    /// an approved commit carrying the manifest and optional seam.
    fn setup(
        seam_at_base: Option<String>,
        seam_at_approved: Option<String>,
        uc: Option<&str>,
        extension: bool,
        forbid: &[&str],
    ) -> (TestRepo, String, String) {
        let repo = TestRepo::new();
        repo.write("docs/plan.md", PLAN);
        repo.write("src/parser/a.rs", "a\n");
        repo.write("src/legacy/a.rs", "legacy\n");
        repo.write("src/restricted/a.rs", "restricted\n");
        if let Some(text) = &seam_at_base {
            repo.write(SEAM_PATH, text);
        }
        let base = repo.commit("base");
        repo.write(MANIFEST_PATH, &manifest_text(&base, uc, forbid, extension));
        if let Some(text) = &seam_at_approved {
            repo.write(SEAM_PATH, text);
        }
        let approved = repo.commit("approved scope");
        (repo, base, approved)
    }

    fn head(repo: &TestRepo, files: &[(&str, &str)]) -> String {
        for (path, content) in files {
            repo.write(path, content);
        }
        repo.commit("candidate")
    }

    fn evaluate(repo: &TestRepo, approved: &str, head_oid: &str) -> crate::scope::ScopeRunOutcome {
        crate::scope::evaluate_scope(
            &repo.root,
            &crate::scope::ScopeRequest {
                task: TASK,
                scope_ref: approved,
            },
            head_oid,
            None,
        )
    }

    fn parts(eval: &crate::scope::ScopeRunOutcome) -> crate::ScopeParts {
        crate::scope_parts(
            eval,
            Some(&crate::BindingInfo {
                rule_id: "SCP-001".into(),
                severity: "error".into(),
                version: "1".into(),
            }),
        )
    }

    fn verdict_of(eval: &crate::scope::ScopeRunOutcome) -> Verdict {
        let p = parts(eval);
        swe_model::Report::new(
            eval.base_oid.clone(),
            eval.head_oid.clone(),
            p.findings.clone(),
            p.runs(),
            p.reason.clone(),
        )
        .verdict()
    }

    #[test]
    fn path_inside_scope_but_outside_seam_blocks() {
        let allow = allow_with_approval_files(&[]);
        let text = seam_text(&allow, &[], &[]);
        let (repo, _base, approved) =
            setup(None, Some(text), Some(UC), false, &["src/restricted/**"]);
        let head_oid = head(&repo, &[("src/other.rs", "other\n")]);
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.incomplete_code, None, "{eval:?}");
        assert_eq!(eval.seam_findings.len(), 1, "{eval:?}");
        assert_eq!(eval.seam_findings[0].path, "src/other.rs");
        let p = parts(&eval);
        assert_eq!(verdict_of(&eval), Verdict::Blocked);
        assert_eq!(p.findings.len(), 1);
        assert_eq!(p.findings[0].rule_id, "SCP-004");
        assert!(p.findings[0].message.contains(SEAM_PATH));
        let seam = p.seam.expect("seam leg present");
        let run = &seam.run;
        assert_eq!(run.tool, format!("seam:{UC}"));
        assert_eq!(run.status, swe_model::RunStatus::Completed);
        let counter = &seam.counter;
        assert_eq!(
            (counter.rule_id.as_str(), counter.executed, counter.fired),
            ("SCP-004", 1, 1)
        );
    }

    #[test]
    fn uc_without_seam_is_required_incomplete() {
        let (repo, _base, approved) = setup(None, None, Some(UC), false, &["src/restricted/**"]);
        let head_oid = head(&repo, &[("src/parser/b.rs", "b\n")]);
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.incomplete_code.as_deref(), Some("no-seam"));
        assert!(eval.seam_findings.is_empty());
        let p = parts(&eval);
        assert_eq!(verdict_of(&eval), Verdict::Incomplete);
        assert!(p.findings.is_empty(), "incomplete suppresses findings");
        let seam = p.seam.expect("seam leg present");
        let run = &seam.run;
        assert_eq!(run.status, swe_model::RunStatus::Failed);
        assert!(
            run.reason
                .as_deref()
                .unwrap_or_default()
                .contains("no-seam"),
            "{run:?}"
        );
        let counter = &seam.counter;
        assert_eq!(
            (counter.rule_id.as_str(), counter.executed, counter.fired),
            ("SCP-004", 0, 0)
        );
    }

    #[test]
    fn no_uc_has_no_seam_leg() {
        let (repo, _base, approved) = setup(None, None, None, false, &["src/restricted/**"]);
        let head_oid = head(&repo, &[("src/other.rs", "other\n")]);
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.incomplete_code, None, "{eval:?}");
        assert_eq!(eval.seam_uc, None);
        let p = parts(&eval);
        assert!(p.seam.is_none());
        assert_eq!(verdict_of(&eval), Verdict::Pass);
    }

    #[test]
    fn excluded_path_still_violates_scope_forbid() {
        let allow = allow_with_approval_files(&[]);
        let text = seam_text(&allow, &[], &["src/gen/**"]);
        let (repo, _base, approved) = setup(None, Some(text), Some(UC), false, &["src/gen/**"]);
        let head_oid = head(&repo, &[("src/gen/x.rs", "gen\n")]);
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.incomplete_code, None, "{eval:?}");
        assert!(eval.seam_findings.is_empty(), "excluded from seam only");
        assert_eq!(eval.findings.len(), 1, "{eval:?}");
        let p = parts(&eval);
        assert_eq!(verdict_of(&eval), Verdict::Blocked);
        assert_eq!(p.findings.len(), 1);
        assert_eq!(p.findings[0].rule_id, "SCP-001");
        assert_eq!(p.findings[0].path, "src/gen/x.rs");
    }

    #[test]
    fn self_widened_seam_at_head_and_worktree_is_ignored() {
        let allow = allow_with_approval_files(&[]);
        let approved_text = seam_text(&allow, &[], &[]);
        let (repo, _base, approved) = setup(
            None,
            Some(approved_text),
            Some(UC),
            false,
            &["src/restricted/**"],
        );
        let head_oid = head(
            &repo,
            &[
                ("src/other.rs", "other\n"),
                (SEAM_PATH, &seam_text(&["src/**"], &[], &[])),
            ],
        );
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.seam_findings.len(), 1, "{eval:?}");
        assert_eq!(eval.seam_findings[0].path, "src/other.rs");
        // A dirty worktree widening changes nothing either.
        repo.write(SEAM_PATH, &seam_text(&["**"], &[], &[]));
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.seam_findings.len(), 1, "{eval:?}");
        assert_eq!(verdict_of(&eval), Verdict::Blocked);
    }

    #[test]
    fn approved_widening_with_reason_is_granted_and_recorded() {
        let base_allow = allow_with_approval_files(&[]);
        let base_text = seam_text(&base_allow, &[], &[]);
        let wide_allow = allow_with_approval_files(&["src/extra/**"]);
        let wide_text = seam_text(&wide_allow, &[], &[]);
        let (repo, _base, approved) = setup(
            Some(base_text),
            Some(wide_text),
            Some(UC),
            true,
            &["src/restricted/**"],
        );
        let head_oid = head(&repo, &[("src/extra/new.rs", "new\n")]);
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.incomplete_code, None, "{eval:?}");
        assert!(eval.seam_findings.is_empty(), "{eval:?}");
        assert!(eval.seam_widened);
        let p = parts(&eval);
        assert!(p.warnings.iter().any(|w| w == "seam-widened"), "{p:?}");
        let widened_rows: Vec<_> = p
            .counters()
            .into_iter()
            .filter(|row| row.rule_id == "seam-widened")
            .collect();
        assert_eq!(widened_rows.len(), 1, "{p:?}");
        assert_eq!(
            (
                widened_rows[0].applicable,
                widened_rows[0].executed,
                widened_rows[0].fired
            ),
            (1, 1, 1)
        );
        assert_eq!(verdict_of(&eval), Verdict::Pass);
    }

    #[test]
    fn approved_widening_without_reason_is_not_granted() {
        let base_allow = allow_with_approval_files(&[]);
        let base_text = seam_text(&base_allow, &[], &[]);
        let wide_allow = allow_with_approval_files(&["src/extra/**"]);
        let wide_text = seam_text(&wide_allow, &[], &[]);
        let (repo, _base, approved) = setup(
            Some(base_text),
            Some(wide_text),
            Some(UC),
            false,
            &["src/restricted/**"],
        );
        let head_oid = head(&repo, &[("src/extra/new.rs", "new\n")]);
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.incomplete_code, None, "{eval:?}");
        assert!(!eval.seam_widened);
        assert_eq!(eval.seam_findings.len(), 1, "{eval:?}");
        let p = parts(&eval);
        assert!(!p.warnings.iter().any(|w| w == "seam-widened"));
        assert!(
            !p.counters().iter().any(|row| row.rule_id == "seam-widened"),
            "{p:?}"
        );
        assert_eq!(verdict_of(&eval), Verdict::Blocked);
    }

    #[test]
    fn mixed_tighten_and_widen_keeps_tightening_only() {
        // Baseline denies src/parser/old/**; the approved seam adds
        // that path back (widening), opens src/extra/** (widening),
        // and newly denies src/parser/secret/** (tightening), all
        // without an extension reason.
        let base_allow = allow_with_approval_files(&[]);
        let base_text = seam_text(&base_allow, &["src/parser/old/**"], &[]);
        let wide_allow = allow_with_approval_files(&["src/extra/**"]);
        let wide_text = seam_text(&wide_allow, &["src/parser/secret/**"], &[]);
        let (repo, _base, approved) = setup(
            Some(base_text),
            Some(wide_text),
            Some(UC),
            false,
            &["src/restricted/**"],
        );
        let head_oid = head(
            &repo,
            &[
                ("src/extra/new.rs", "new\n"),
                ("src/parser/secret/x.rs", "secret\n"),
                ("src/parser/old/x.rs", "old\n"),
            ],
        );
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.incomplete_code, None, "{eval:?}");
        assert!(!eval.seam_widened);
        let by_path: std::collections::BTreeMap<&str, (SeamFindingKind, Option<&str>)> = eval
            .seam_findings
            .iter()
            .map(|f| (f.path.as_str(), (f.kind, f.pattern.as_deref())))
            .collect();
        assert_eq!(
            by_path.get("src/extra/new.rs"),
            Some(&(SeamFindingKind::OutsideSeam, None)),
            "{eval:?}"
        );
        assert_eq!(
            by_path.get("src/parser/secret/x.rs"),
            Some(&(SeamFindingKind::Denied, Some("src/parser/secret/**"))),
            "approved tightening applies: {eval:?}"
        );
        assert_eq!(
            by_path.get("src/parser/old/x.rs"),
            Some(&(SeamFindingKind::Denied, Some("src/parser/old/**"))),
            "removed deny is restored: {eval:?}"
        );
        let p = parts(&eval);
        assert!(
            !p.counters().iter().any(|row| row.rule_id == "seam-widened"),
            "{p:?}"
        );
        assert_eq!(verdict_of(&eval), Verdict::Blocked);
    }

    #[test]
    fn tightening_seam_needs_no_reason() {
        let base_allow = allow_with_approval_files(&["src/legacy/**"]);
        let base_text = seam_text(&base_allow, &[], &[]);
        let tight_allow = allow_with_approval_files(&[]);
        let tight_text = seam_text(&tight_allow, &[], &[]);
        let (repo, _base, approved) = setup(
            Some(base_text),
            Some(tight_text),
            Some(UC),
            false,
            &["src/restricted/**"],
        );
        let head_oid = head(&repo, &[("src/legacy/b.rs", "b\n")]);
        let eval = evaluate(&repo, &approved, &head_oid);
        assert!(!eval.seam_widened);
        assert_eq!(eval.seam_findings.len(), 1, "{eval:?}");
        assert_eq!(verdict_of(&eval), Verdict::Blocked);
    }

    #[test]
    fn approved_ref_equal_to_head_is_incomplete() {
        let allow = allow_with_approval_files(&[]);
        let text = seam_text(&allow, &[], &[]);
        let (repo, _base, _approved) =
            setup(None, Some(text), Some(UC), false, &["src/restricted/**"]);
        let head_oid = head(&repo, &[("src/parser/b.rs", "b\n")]);
        let eval = evaluate(&repo, &head_oid, &head_oid);
        assert_eq!(eval.incomplete_code.as_deref(), Some("seam-same-ref"));
        assert!(eval.seam_findings.is_empty());
        assert_eq!(verdict_of(&eval), Verdict::Incomplete);
    }

    #[test]
    fn stale_scope_dominates_seam_leg() {
        let allow = allow_with_approval_files(&[]);
        let text = seam_text(&allow, &[], &[]);
        let (repo, _base, approved) =
            setup(None, Some(text), Some(UC), false, &["src/restricted/**"]);
        let head_oid = head(
            &repo,
            &[
                ("src/other.rs", "other\n"),
                ("docs/plan.md", "# Plan\n\n## Task scope\n\nchanged body\n"),
            ],
        );
        let eval = evaluate(&repo, &approved, &head_oid);
        assert_eq!(eval.incomplete_code.as_deref(), Some("stale"), "{eval:?}");
        let p = parts(&eval);
        assert!(
            p.findings.is_empty(),
            "scope incomplete suppresses seam findings"
        );
        assert_eq!(verdict_of(&eval), Verdict::Incomplete);
        let seam = p.seam.expect("seam leg present");
        let run = &seam.run;
        assert_eq!(run.status, swe_model::RunStatus::Failed);
        assert!(
            run.reason.as_deref().unwrap_or_default().contains("stale"),
            "{run:?}"
        );
    }
}
