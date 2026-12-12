//! Schema-description parts merged into the protected-inputs verdict.
//!
//! A `[schema_description]` subsection in the base `.swe/policy.toml`
//! registers exact `.json` paths whose required fields must carry a
//! description in the head tree. The declaration and the `DOC-005`
//! catalog binding are loaded from the base tree only; head and
//! worktree bytes never contribute bindings. Each registered path is
//! read as a regular blob from the head tree — changed or not — and
//! judged by the pure schema-description evaluator. No native tool
//! is probed for this analysis. Absent opt-in creates no run; an
//! unloadable binding or unreadable artifact is one failed required
//! run per affected path, keeping its requested path and reason and
//! covering no target.

use std::path::Path;

use swe_check::schema_description::{SchemaDescriptionOutcome, evaluate};
use swe_context::git::{self, SnapshotBlobKind};
use swe_model::{Finding, Report, Run, RunStatus};
use swe_policy::schema_description::SchemaDescription;

use crate::BindingInfo;
use crate::base_bindings::{
    BaseBindingsError, ExpectedBinding, failure, load_strict_binding, read_regular_text_optional,
};

/// Tool name stamped on each per-path schema-description run.
pub(crate) const SCHEMA_DESCRIPTION_TOOL: &str = "doc-005:schema-description";

/// Rule identifier stamped on schema-description findings and runs.
pub(crate) const SCHEMA_DESCRIPTION_RULE: &str = "DOC-005";

const POLICY_PATH: &str = swe_policy::python_floor::POLICY_PATH;

const SCHEMA_DESCRIPTION: ExpectedBinding = ExpectedBinding {
    path: "rules/DOC-005.toml",
    id: SCHEMA_DESCRIPTION_RULE,
    verifier: "check:schema/description",
};

/// One bound schema-description check: the base declaration plus the
/// effective `DOC-005` catalog binding at the base.
#[derive(Debug, Clone)]
pub(crate) struct PreparedSchemaDescription {
    pub declaration: SchemaDescription,
    pub binding: BindingInfo,
}

/// How the schema-description gate resolved at the base. `Failed`
/// keeps the paths the base declared when they are known, so each
/// requested path still records a failed run.
#[derive(Debug, Clone)]
pub(crate) enum SchemaGate {
    Disabled,
    Bound(Box<PreparedSchemaDescription>),
    Failed { reason: String, paths: Vec<String> },
}

/// Schema-description findings, runs, and incompleteness merged into
/// the protected report.
#[derive(Debug, Clone, Default)]
pub(crate) struct SchemaParts {
    pub findings: Vec<Finding>,
    pub runs: Vec<Run>,
    pub reason: Option<String>,
}

fn failed_run(reason: &str, requested: &[String]) -> Run {
    Run {
        tool: SCHEMA_DESCRIPTION_TOOL.to_string(),
        required: true,
        status: RunStatus::Failed,
        rules: vec![SCHEMA_DESCRIPTION_RULE.to_string()],
        targets: Vec::new(),
        requested: requested.to_vec(),
        reason: Some(reason.to_string()),
        ..Default::default()
    }
}

fn completed_run(path: &str) -> Run {
    Run {
        tool: SCHEMA_DESCRIPTION_TOOL.to_string(),
        required: true,
        status: RunStatus::Completed,
        rules: vec![SCHEMA_DESCRIPTION_RULE.to_string()],
        targets: vec![path.to_string()],
        requested: vec![path.to_string()],
        ..Default::default()
    }
}

/// Load the declared schema-description subsection from
/// `.swe/policy.toml` at the base. No regular policy blob, or no
/// `[schema_description]` subsection in it, leaves the check disabled
/// (`Ok(None)`); a present but malformed subsection, or an unreadable
/// or non-regular policy blob, is an error the caller records as
/// incomplete. Head and worktree policy bytes never contribute.
pub(crate) fn load_declaration(
    dir: &Path,
    base_oid: &str,
) -> Result<Option<SchemaDescription>, BaseBindingsError> {
    let Some(text) = read_regular_text_optional(dir, base_oid, POLICY_PATH)? else {
        return Ok(None);
    };
    swe_policy::schema_description::parse_policy(&text)
        .map_err(|err| failure(POLICY_PATH, err.to_string()))
}

/// Resolve the schema-description gate at `base_oid` from base-tree
/// bytes only: the opt-in declaration and the strict `DOC-005`
/// catalog binding (active, hard, CI-required, error severity, bound
/// verifier) must both load; nothing falls back to head, worktree,
/// or embedded bytes.
pub(crate) fn load_gate(dir: &Path, base_oid: &str) -> SchemaGate {
    let declaration = match load_declaration(dir, base_oid) {
        Ok(Some(declaration)) => declaration,
        Ok(None) => return SchemaGate::Disabled,
        Err(err) => {
            return SchemaGate::Failed {
                reason: format!(
                    "cannot load the schema-description policy at base {base_oid}: {err}"
                ),
                paths: Vec::new(),
            };
        }
    };
    match load_strict_binding(dir, base_oid, &SCHEMA_DESCRIPTION) {
        Ok(binding) => SchemaGate::Bound(Box::new(PreparedSchemaDescription {
            declaration,
            binding,
        })),
        Err(err) => SchemaGate::Failed {
            reason: format!("cannot load the schema-description binding at base {base_oid}: {err}"),
            paths: declaration.paths.clone(),
        },
    }
}

/// Parts for an unloadable binding: one failed required run per
/// requested path, or a single failed run when the invalid policy
/// named none. No finding is fabricated for bytes never judged.
fn binding_failure_parts(reason: &str, paths: &[String]) -> SchemaParts {
    let runs = if paths.is_empty() {
        vec![failed_run(reason, &[])]
    } else {
        paths
            .iter()
            .map(|path| failed_run(reason, std::slice::from_ref(path)))
            .collect()
    };
    SchemaParts {
        findings: Vec::new(),
        runs,
        reason: Some(reason.to_string()),
    }
}

/// Read one registered artifact as a regular blob from the head tree.
/// Absence, a non-regular entry (symlink, gitlink, tree), or a read
/// failure is an incompleteness reason naming the path.
fn read_head_artifact(dir: &Path, head_oid: &str, path: &str) -> Result<Vec<u8>, String> {
    let blob = git::read_snapshot_blob_at_oid(dir, head_oid, path)
        .map_err(|err| {
            format!("cannot read registered schema artifact {path:?} at head {head_oid}: {err}")
        })?
        .ok_or_else(|| {
            format!("registered schema artifact {path:?} is missing at head {head_oid}")
        })?;
    if blob.kind != SnapshotBlobKind::Regular {
        return Err(format!(
            "registered schema artifact {path:?} is not a regular file at head {head_oid} ({:?} entry)",
            blob.kind
        ));
    }
    Ok(blob.content)
}

/// Judge each registered path once over its head blob, in declared
/// order. A completed artifact contributes its findings and covered
/// target; an unreadable or incomplete artifact contributes a failed
/// run keeping its requested path, and never hides another path's
/// completed findings.
pub(crate) fn run_prepared(
    dir: &Path,
    head_oid: &str,
    prepared: &PreparedSchemaDescription,
) -> SchemaParts {
    let mut parts = SchemaParts::default();
    let mut reasons: Vec<String> = Vec::new();
    for path in &prepared.declaration.paths {
        let bytes = match read_head_artifact(dir, head_oid, path) {
            Ok(bytes) => bytes,
            Err(reason) => {
                parts
                    .runs
                    .push(failed_run(&reason, std::slice::from_ref(path)));
                reasons.push(reason);
                continue;
            }
        };
        match evaluate(&bytes) {
            SchemaDescriptionOutcome::Completed { findings } => {
                parts.runs.push(completed_run(path));
                parts.findings.extend(findings.into_iter().map(|found| Finding {
                    rule_id: SCHEMA_DESCRIPTION_RULE.to_string(),
                    severity: prepared.binding.severity.clone(),
                    path: path.clone(),
                    line: 1,
                    column: 1,
                    message: format!(
                        "schema-description: required field {:?} at #{} lacks a usable description ({})",
                        found.field,
                        found.pointer,
                        found.problem.as_str()
                    ),
                }));
            }
            SchemaDescriptionOutcome::Incomplete {
                kind,
                pointer,
                detail,
            } => {
                let at = if pointer.is_empty() {
                    "#".to_string()
                } else {
                    format!("#{pointer}")
                };
                let reason = format!(
                    "schema-description artifact {path:?} is incomplete at head {head_oid}: {} at {at}: {detail}",
                    kind.as_str()
                );
                parts
                    .runs
                    .push(failed_run(&reason, std::slice::from_ref(path)));
                reasons.push(reason);
            }
        }
    }
    parts.reason = (!reasons.is_empty()).then(|| reasons.join("; "));
    parts
}

/// Merge the gated schema-description parts into one protected report.
pub(crate) fn apply_schema_description(
    report: Report,
    gate: &SchemaGate,
    dir: &Path,
    head_oid: &str,
) -> Report {
    let parts = match gate {
        SchemaGate::Disabled => return report,
        SchemaGate::Failed { reason, paths } => binding_failure_parts(reason, paths),
        SchemaGate::Bound(prepared) => run_prepared(dir, head_oid, prepared),
    };
    let reasons: Vec<String> = parts.reason.iter().cloned().collect();
    report.merge_parts(parts.findings, parts.runs, &reasons)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};

    use swe_model::Verdict;
    use swe_registry::embedded_catalog;

    use crate::protected_inputs::{ReviewInput, check_protected};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const OUTBOUND: &str = "schemas/outbound.schema.json";
    const SECOND: &str = "schemas/second.schema.json";
    const GREEN: &str = r##"{"$defs":{"Payload":{"properties":{"code":{"description":"stable code","type":"string"},"note":{"type":"string"}},"required":["code"],"type":"object"}},"properties":{"payload":{"$ref":"#/$defs/Payload","description":"payload"}},"required":["payload"],"type":"object"}"##;

    fn red() -> String {
        GREEN.replace(
            "\"code\":{\"description\":\"stable code\",\"type\":\"string\"}",
            "\"code\":{\"type\":\"string\"}",
        )
    }

    fn policy(paths: &[&str]) -> String {
        let listed = paths
            .iter()
            .map(|path| format!("\"{path}\""))
            .collect::<Vec<_>>()
            .join(", ");
        format!("[schema_description]\npaths = [{listed}]\n")
    }

    fn doc005_record(verifier: &str) -> String {
        format!(
            "id = \"DOC-005\"\nversion = 1\nkind = \"hard\"\n\
             claim = \"registered schema required fields carry descriptions\"\n\
             trigger = [\"git\"]\napplies = {{ include = [\"**\"], exclude = [] }}\n\
             verifier = \"{verifier}\"\npredicate = \"head artifacts are judged\"\n\
             binding = {{ gate = \"CI\", required = true, severity = \"error\" }}\n\
             precedence = \"floor\"\nverdict = \"code\"\nbypass = []\n\
             fixtures = {{ red = \"fixtures/DOC-005/red\", green = \"fixtures/DOC-005/green\" }}\n\
             evidence = []\nstatus = \"active\"\nowner = \"aw-swe\"\n"
        )
    }

    struct TestRepo {
        root: PathBuf,
    }

    impl TestRepo {
        fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "aw-swe-schema-description-{}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create repo");
            let repo = TestRepo { root };
            repo.git(&["init", "-q", "--initial-branch=main", "."]);
            repo.git(&["config", "user.email", "t@example.com"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }
        fn git(&self, args: &[&str]) -> Vec<u8> {
            self.git_stdin(args, None)
        }
        fn git_stdin(&self, args: &[&str], stdin: Option<&[u8]>) -> Vec<u8> {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.root);
            for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                cmd.env_remove(name);
            }
            cmd.env("GIT_TERMINAL_PROMPT", "0").args(args);
            if let Some(input) = stdin {
                cmd.stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let mut child = cmd.spawn().expect("spawn git");
                child
                    .stdin
                    .as_mut()
                    .expect("git stdin")
                    .write_all(input)
                    .ok();
                let out = child.wait_with_output().expect("run git");
                assert!(out.status.success(), "git {args:?} failed");
                return out.stdout;
            }
            cmd.stdin(Stdio::null());
            let out = cmd.output().expect("run git");
            assert!(out.status.success(), "git {args:?} failed");
            out.stdout
        }
        fn text(&self, args: &[&str]) -> String {
            String::from_utf8_lossy(&self.git(args)).trim().to_string()
        }
        fn write(&self, path: &str, content: &[u8]) {
            let dest = self.root.join(path);
            fs::create_dir_all(dest.parent().expect("parent")).expect("mkdir");
            fs::write(dest, content).expect("write file");
        }
        fn remove(&self, path: &str) {
            fs::remove_file(self.root.join(path)).expect("remove file");
        }
        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
            self.text(&["rev-parse", "HEAD"])
        }
        /// Commit one plumbing entry (symlink or gitlink) at `path`
        /// without staging the worktree file over it.
        fn commit_entry(&self, mode: &str, object: &str, path: &str, message: &str) -> String {
            self.git(&[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("{mode},{object},{path}"),
            ]);
            let tree = self.text(&["write-tree"]);
            let parent = self.text(&["rev-parse", "HEAD"]);
            let commit = self.text(&["commit-tree", &tree, "-p", &parent, "-m", message]);
            self.git(&["update-ref", "HEAD", &commit]);
            commit
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn fixture(
        pol: Option<String>,
        record: Option<String>,
        schemas: &[(&str, &str)],
    ) -> (TestRepo, String) {
        let repo = TestRepo::new();
        for (name, text) in embedded_catalog() {
            if *name == "DOC-005.toml" {
                continue;
            }
            repo.write(&format!("rules/{name}"), text.as_bytes());
        }
        repo.write("tools/ruff.lock", b"ruff = \"9.9.9\"\n");
        if let Some(record) = &record {
            repo.write("rules/DOC-005.toml", record.as_bytes());
        }
        if let Some(pol) = &pol {
            repo.write(".swe/policy.toml", pol.as_bytes());
        }
        for (path, text) in schemas {
            repo.write(path, text.as_bytes());
        }
        repo.write("notes.txt", b"clean\n");
        let base = repo.commit("base");
        (repo, base)
    }

    fn bound_fixture(paths: &[&str]) -> (TestRepo, String) {
        fixture(
            Some(policy(paths)),
            Some(doc005_record("check:schema/description")),
            &[(OUTBOUND, GREEN), (SECOND, GREEN)],
        )
    }

    fn check(repo: &TestRepo, base: &str, head: &str) -> crate::CheckOutcome {
        check_protected(&repo.root, base, head, None, ReviewInput::Absent)
    }

    fn doc_runs(report: &Report) -> Vec<&Run> {
        report
            .runs()
            .iter()
            .filter(|run| run.tool == SCHEMA_DESCRIPTION_TOOL)
            .collect()
    }

    fn doc_findings(report: &Report) -> Vec<&Finding> {
        report
            .findings()
            .iter()
            .filter(|f| f.rule_id == SCHEMA_DESCRIPTION_RULE)
            .collect()
    }

    #[test]
    fn disabled_at_base_adds_no_run_even_with_red_head() {
        let (repo, base) = fixture(
            Some("enabled = true\n".to_string()),
            Some(doc005_record("check:schema/description")),
            &[(OUTBOUND, GREEN)],
        );
        repo.write(OUTBOUND, red().as_bytes());
        let outcome = check(&repo, &base, &repo.commit("red head"));
        assert_eq!(outcome.report.verdict(), Verdict::Pass, "{outcome:?}");
        assert!(doc_runs(&outcome.report).is_empty(), "{outcome:?}");
        assert!(doc_findings(&outcome.report).is_empty(), "{outcome:?}");
    }

    #[test]
    fn green_unchanged_at_head_completes_covering_the_registered_path() {
        let (repo, base) = bound_fixture(&[OUTBOUND]);
        repo.write("notes.txt", b"changed\n");
        let outcome = check(&repo, &base, &repo.commit("head"));
        assert_eq!(outcome.report.verdict(), Verdict::Pass, "{outcome:?}");
        let runs = doc_runs(&outcome.report);
        assert_eq!(runs.len(), 1, "{outcome:?}");
        assert_eq!(runs[0].status, RunStatus::Completed);
        assert!(runs[0].required);
        assert_eq!(runs[0].rules, [SCHEMA_DESCRIPTION_RULE.to_string()]);
        assert_eq!(runs[0].targets, [OUTBOUND.to_string()]);
        assert_eq!(runs[0].requested, [OUTBOUND.to_string()]);
        assert_eq!(runs[0].native_exit, None);
        assert!(doc_findings(&outcome.report).is_empty(), "{outcome:?}");
    }

    #[test]
    fn red_at_head_blocks_with_pointer_finding_and_worktree_green_is_ignored() {
        let (repo, base) = bound_fixture(&[OUTBOUND]);
        repo.write(OUTBOUND, red().as_bytes());
        let head = repo.commit("red head");
        repo.write(OUTBOUND, GREEN.as_bytes());
        let outcome = check(&repo, &base, &head);
        assert_eq!(outcome.report.verdict(), Verdict::Blocked, "{outcome:?}");
        assert_eq!(outcome.report.verdict().code(), 1);
        let found = doc_findings(&outcome.report);
        assert_eq!(found.len(), 1, "{outcome:?}");
        assert_eq!(found[0].severity, "error");
        assert_eq!(found[0].path, OUTBOUND);
        assert_eq!((found[0].line, found[0].column), (1, 1));
        assert!(found[0].message.contains("\"code\""), "{found:?}");
        assert!(
            found[0].message.contains("#/$defs/Payload/properties/code"),
            "{found:?}"
        );
        let runs = doc_runs(&outcome.report);
        assert_eq!(runs.len(), 1, "{outcome:?}");
        assert_eq!(runs[0].status, RunStatus::Completed);
        assert_eq!(runs[0].targets, [OUTBOUND.to_string()]);
    }

    #[test]
    fn head_opt_out_does_not_disarm_the_base_binding() {
        let (repo, base) = bound_fixture(&[OUTBOUND]);
        repo.write(".swe/policy.toml", b"enabled = true\n");
        repo.write(OUTBOUND, red().as_bytes());
        let outcome = check(&repo, &base, &repo.commit("opt-out head"));
        assert_eq!(doc_findings(&outcome.report).len(), 1, "{outcome:?}");
        let runs = doc_runs(&outcome.report);
        assert_eq!(runs.len(), 1, "{outcome:?}");
        assert_eq!(runs[0].status, RunStatus::Completed);
    }

    #[test]
    fn renamed_out_artifact_is_incomplete_without_a_fake_finding() {
        let (repo, base) = bound_fixture(&[OUTBOUND]);
        repo.write("schemas/renamed.schema.json", red().as_bytes());
        repo.remove(OUTBOUND);
        let outcome = check(&repo, &base, &repo.commit("rename out"));
        assert_eq!(outcome.report.verdict(), Verdict::Incomplete, "{outcome:?}");
        assert_eq!(outcome.report.verdict().code(), 2);
        let runs = doc_runs(&outcome.report);
        assert_eq!(runs.len(), 1, "{outcome:?}");
        assert_eq!(runs[0].status, RunStatus::Failed);
        assert_eq!(runs[0].requested, [OUTBOUND.to_string()]);
        assert!(runs[0].targets.is_empty(), "{outcome:?}");
        assert!(
            runs[0]
                .reason
                .as_deref()
                .is_some_and(|r| r.contains(OUTBOUND)),
            "{outcome:?}"
        );
        assert!(doc_findings(&outcome.report).is_empty(), "{outcome:?}");
    }

    #[test]
    fn malformed_artifact_is_incomplete_keeping_requested_without_targets() {
        let (repo, base) = bound_fixture(&[OUTBOUND]);
        repo.write(OUTBOUND, b"{not json\n");
        let outcome = check(&repo, &base, &repo.commit("malformed head"));
        assert_eq!(outcome.report.verdict(), Verdict::Incomplete, "{outcome:?}");
        let runs = doc_runs(&outcome.report);
        assert_eq!(runs.len(), 1, "{outcome:?}");
        assert_eq!(runs[0].status, RunStatus::Failed);
        assert_eq!(runs[0].requested, [OUTBOUND.to_string()]);
        assert!(runs[0].targets.is_empty(), "{outcome:?}");
        assert!(
            runs[0]
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("malformed-json")),
            "{outcome:?}"
        );
        assert!(doc_findings(&outcome.report).is_empty(), "{outcome:?}");
    }

    #[test]
    fn completed_finding_survives_another_incomplete_artifact() {
        let (repo, base) = bound_fixture(&[OUTBOUND, SECOND]);
        repo.write(OUTBOUND, red().as_bytes());
        repo.write(SECOND, b"{broken\n");
        let outcome = check(&repo, &base, &repo.commit("mixed head"));
        assert_eq!(outcome.report.verdict(), Verdict::Incomplete, "{outcome:?}");
        assert_eq!(doc_findings(&outcome.report).len(), 1, "{outcome:?}");
        assert_eq!(doc_findings(&outcome.report)[0].path, OUTBOUND);
        let runs = doc_runs(&outcome.report);
        assert_eq!(runs.len(), 2, "{outcome:?}");
        assert_eq!(runs[0].targets, [OUTBOUND.to_string()]);
        assert_eq!(runs[0].status, RunStatus::Completed);
        assert_eq!(runs[1].requested, [SECOND.to_string()]);
        assert!(runs[1].targets.is_empty(), "{outcome:?}");
        assert_eq!(runs[1].status, RunStatus::Failed);
    }

    #[test]
    fn invalid_policy_at_base_is_a_failed_run_without_findings() {
        let (repo, base) = fixture(
            Some("[schema_description]\npaths = []\n".to_string()),
            Some(doc005_record("check:schema/description")),
            &[(OUTBOUND, GREEN)],
        );
        repo.write("notes.txt", b"changed\n");
        let outcome = check(&repo, &base, &repo.commit("head"));
        assert_eq!(outcome.report.verdict(), Verdict::Incomplete, "{outcome:?}");
        let runs = doc_runs(&outcome.report);
        assert_eq!(runs.len(), 1, "{outcome:?}");
        assert_eq!(runs[0].status, RunStatus::Failed);
        assert!(
            runs[0].requested.is_empty() && runs[0].targets.is_empty(),
            "{outcome:?}"
        );
        assert!(
            runs[0]
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("schema-description")),
            "{outcome:?}"
        );
        assert!(doc_findings(&outcome.report).is_empty(), "{outcome:?}");
    }

    #[test]
    fn missing_or_wrong_record_at_base_fails_each_requested_path() {
        for record in [None, Some(doc005_record("check:other/verifier"))] {
            let (repo, base) = fixture(Some(policy(&[OUTBOUND])), record, &[(OUTBOUND, GREEN)]);
            repo.write("notes.txt", b"changed\n");
            let outcome = check(&repo, &base, &repo.commit("head"));
            assert_eq!(outcome.report.verdict(), Verdict::Incomplete, "{outcome:?}");
            let runs = doc_runs(&outcome.report);
            assert_eq!(runs.len(), 1, "{outcome:?}");
            assert_eq!(runs[0].status, RunStatus::Failed);
            assert_eq!(runs[0].requested, [OUTBOUND.to_string()]);
            assert!(runs[0].targets.is_empty(), "{outcome:?}");
            assert!(
                runs[0]
                    .reason
                    .as_deref()
                    .is_some_and(|r| r.contains("DOC-005")),
                "{outcome:?}"
            );
            assert!(doc_findings(&outcome.report).is_empty(), "{outcome:?}");
        }
    }

    #[test]
    fn symlink_and_gitlink_at_head_are_never_covered() {
        let (repo, base) = bound_fixture(&[OUTBOUND, SECOND]);
        let blob = String::from_utf8_lossy(&repo.git_stdin(
            &["hash-object", "-w", "--stdin"],
            Some(b"schemas/target.json"),
        ))
        .trim()
        .to_string();
        repo.commit_entry("120000", &blob, OUTBOUND, "symlink head");
        let head = repo.commit_entry("160000", &base, SECOND, "gitlink head");
        let outcome = check(&repo, &base, &head);
        assert_eq!(outcome.report.verdict(), Verdict::Incomplete, "{outcome:?}");
        let runs = doc_runs(&outcome.report);
        assert_eq!(runs.len(), 2, "{outcome:?}");
        for (run, path) in runs.iter().zip([OUTBOUND, SECOND]) {
            assert_eq!(run.status, RunStatus::Failed, "{outcome:?}");
            assert_eq!(run.requested, [path.to_string()]);
            assert!(run.targets.is_empty(), "{outcome:?}");
        }
        assert!(doc_findings(&outcome.report).is_empty(), "{outcome:?}");
    }
}
