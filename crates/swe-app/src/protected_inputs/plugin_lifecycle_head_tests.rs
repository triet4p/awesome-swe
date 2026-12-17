use super::tests::{PluginSpec, lifecycle, namespaced, plugin_rule_text, repo_with};
use super::*;
use swe_model::RunStatus as ModelRunStatus;

/// Judges an unchanged sibling under context `repo` (fires on
/// `BAD` there); the sibling is not the offered file.
fn script_reads_sibling_bytes(namespaced_id: &str) -> String {
    r#"import json, sys, pathlib
ctx = json.load(sys.stdin)
files = sorted(ctx["files"])
findings = []
if files and "BAD" in pathlib.Path(ctx["repo"], "acme/tools/b.py").read_text():
    findings.append({"rule": "NS", "severity": "error", "locations": [{"role": "primary", "path": files[0], "span": [1, 1]}], "message": "bad sibling", "evidence": {"observed": "BAD", "expected": "no BAD"}, "remediation": {"action": "remove BAD", "verify": "re-run check"}})
result = {"findings": findings, "runs": [{"rule": "NS", "status": "completed", "reason": None, "covered": files}]}
sys.stdout.write(json.dumps(result))
"#
    .replace("NS", namespaced_id)
}

#[test]
fn unchanged_repo_files_come_from_head_not_worktree() {
    let id = namespaced("acme-tools", "LOCAL-001");
    // (head writes, worktree bytes for the sibling, expected):
    // the sibling verdict follows the head tree alone, whether
    // the head change touches the sibling or only the offered
    // file, and a tampered worktree sibling cannot flip it.
    for (head_writes, worktree_bytes, expected) in [
        (vec![("acme/tools/a.py", "VALUE = 9\n")], "BAD = 1\n", 0),
        (
            vec![
                ("acme/tools/a.py", "VALUE = 9\n"),
                ("acme/tools/b.py", "BAD = 1\n"),
            ],
            "VALUE = 2\n",
            1,
        ),
    ] {
        let spec = PluginSpec::new(
            "acme-tools",
            script_reads_sibling_bytes(&id),
            "LOCAL-001",
            plugin_rule_text("LOCAL-001", "error", true),
        );
        let (repo, base, head) = repo_with(&[spec], &head_writes);
        repo.write("acme/tools/b.py", worktree_bytes);
        let outcome = lifecycle(&repo, &base, &head);
        assert!(
            outcome.findings.len() == expected
                && outcome.reasons.is_empty()
                && outcome
                    .runs
                    .iter()
                    .all(|run| run.status == ModelRunStatus::Completed),
            "head_writes={head_writes:?} worktree={worktree_bytes:?}: findings={} reasons={:?}",
            outcome.findings.len(),
            outcome.reasons
        );
    }
}

#[test]
fn offered_missing_head_blob_is_incomplete_not_skipped() {
    let (repo, _base, head) = repo_with(&[], &[("acme/tools/b.py", "VALUE = 22\n")]);
    let ghost = ChangedFile {
        status: ChangedStatus::Modified,
        path: "acme/tools/ghost.py".to_string(),
        old_path: None,
    };
    let deleted = ChangedFile {
        status: ChangedStatus::Deleted,
        path: "acme/tools/gone.py".to_string(),
        old_path: None,
    };
    let patterns = vec!["acme/tools/**".to_string()];
    let (info, reasons) = offered_files(
        &repo.root,
        &head,
        &[ghost, deleted],
        &patterns,
        "acme-tools",
    );
    assert!(info.is_empty());
    assert_eq!(
        reasons.len(),
        1,
        "only the missing blob is incomplete: {reasons:?}"
    );
    assert!(reasons[0].contains("plugin-head-missing"), "{}", reasons[0]);
    assert!(reasons[0].contains("ghost.py"), "{}", reasons[0]);
}
