use super::*;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use swe_model::Verdict;
use swe_registry::embedded_catalog;

use crate::protected_inputs::{ReviewInput, check_protected};

static COUNTER: AtomicU64 = AtomicU64::new(0);
const POLICY: &str = "\
[change_hygiene]\ntracked_deny = [\"build/**\"]\nshipped_paths = [\"build/shipped.txt\"]\n\
secret_paths = [\"secrets/**\"]\nsecret_rule_ids = [\"github-pat\", \"github-fine-grained-pat\"]\n\
[[change_hygiene.absolute_forms]]\nid = \"home\"\npaths = [\"config/**\"]\nprefix = \"/home/alice/\"\n\
[[change_hygiene.deployment_allow]]\nform = \"home\"\npath = \"config/deploy.txt\"\nliteral = \"/home/alice/deploy/\"\n";

struct TestRepo {
    root: PathBuf,
}
impl TestRepo {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("aw-swe-hygiene-{}-{n}", std::process::id()));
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
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.root);
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            cmd.env_remove(name);
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .args(args);
        let out = cmd.output().expect("run git");
        assert!(out.status.success(), "git {args:?} failed");
        out.stdout
    }
    fn write(&self, path: &str, content: &[u8]) {
        let dest = self.root.join(path);
        fs::create_dir_all(dest.parent().expect("parent")).expect("mkdir");
        fs::write(dest, content).expect("write file");
    }
    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        String::from_utf8_lossy(&self.git(&["rev-parse", "HEAD"]))
            .trim()
            .to_string()
    }
}

fn fixture(policy: Option<&str>, pin: bool) -> (TestRepo, String) {
    let repo = TestRepo::new();
    for (name, text) in embedded_catalog() {
        repo.write(&format!("rules/{name}"), text.as_bytes());
    }
    repo.write("tools/ruff.lock", b"ruff = \"9.9.9\"\n");
    if pin {
        repo.write("tools/gitleaks.lock", b"gitleaks = \"8.30.0\"\n");
    }
    if let Some(text) = policy {
        repo.write(".swe/policy.toml", text.as_bytes());
    }
    repo.write("notes.txt", b"clean\n");
    let base = repo.commit("base");
    (repo, base)
}

fn findings_of<'a>(report: &'a Report, rule_id: &str) -> Vec<&'a Finding> {
    report
        .findings()
        .iter()
        .filter(|f| f.rule_id == rule_id)
        .collect()
}
fn run_of<'a>(report: &'a Report, tool: &str) -> Option<&'a Run> {
    report.runs().iter().find(|run| run.tool == tool)
}
fn check(repo: &TestRepo, base: &str, head: &str) -> crate::CheckOutcome {
    check_protected(&repo.root, base, head, None, ReviewInput::Absent)
}

/// A wholly synthetic classic-PAT-shaped token from a fixed
/// splitmix64 stream: high-entropy enough for the pinned
/// `github-pat` detector to match, and issued to nobody.
fn synthetic_github_pat() -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut state = 0x5EED_u64;
    let mut token = String::from("ghp_");
    for _ in 0..36 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        token.push(ALPHABET[(z % ALPHABET.len() as u64) as usize] as char);
    }
    token
}

#[test]
fn absent_opt_in_adds_no_hygiene_run_and_acquires_no_scanner() {
    let (repo, base) = fixture(None, false);
    repo.write("config/settings.toml", b"home = \"/home/alice/x\"\n");
    repo.write("build/local.txt", b"scratch\n");
    let outcome = check(&repo, &base, &repo.commit("head"));
    assert_eq!(outcome.report.verdict(), Verdict::Pass, "{outcome:?}");
    assert!(
        outcome
            .report
            .runs()
            .iter()
            .all(|run| run.tool == "cfg-001:protected-inputs"),
        "a hygiene run was fabricated without opt-in"
    );
}

#[test]
fn base_policy_bindings_and_pin_drive_hygiene_and_cfg_review_does_not_waive_it() {
    let (repo, base) = fixture(Some(POLICY), true);
    let gate = load_gate(&repo.root, &base);
    assert!(matches!(&gate, HygieneGate::Bound(p) if p.gitleaks_pin.as_deref() == Some("8.30.0")));
    repo.write(
        ".swe/policy.toml",
        POLICY.replace("/home/alice/", "/srv/other/").as_bytes(),
    );
    let hyg = embedded_catalog()
        .iter()
        .find(|(n, _)| *n == "HYG-001.toml")
        .expect("record")
        .1;
    let tampered = hyg.replace("severity = \"error\"", "severity = \"advisory\"");
    repo.write("rules/HYG-001.toml", tampered.as_bytes());
    repo.write("tools/gitleaks.lock", b"gitleaks = \"0.0.0\"\n");
    repo.write("config/settings.toml", b"home = \"/home/alice/x\"\n");
    repo.write("build/local.txt", b"scratch\n");
    let head = repo.commit("tampered head");
    let drift = [
        ".swe/policy.toml",
        "rules/HYG-001.toml",
        "tools/gitleaks.lock",
    ];
    let paths = serde_json::to_string(&drift).expect("paths json");
    let review = format!(
        "{{\"schema_version\":1,\"base\":\"{base}\",\"head\":\"{head}\",\"paths\":{paths},\"review_id\":\"r1\",\"reviewer\":\"t\",\"disposition\":\"approved\"}}"
    );
    let outcome = check_protected(
        &repo.root,
        &base,
        &head,
        None,
        ReviewInput::Bytes(review.as_bytes()),
    );
    let absolute = findings_of(&outcome.report, "HYG-001");
    assert_eq!(absolute.len(), 1, "{outcome:?}");
    assert_eq!(absolute[0].severity, "error");
    assert!(!absolute[0].message.contains("/home/alice/"));
    assert_eq!(
        findings_of(&outcome.report, "HYG-004")[0].path,
        "build/local.txt"
    );
    let cfg = findings_of(&outcome.report, "CFG-001");
    assert_eq!(cfg.len(), drift.len());
    assert!(cfg.iter().all(|finding| finding.severity == "advisory"));
    assert_eq!(outcome.report.verdict(), Verdict::Blocked);
}

#[test]
fn budget_advisory_passes_blocker_blocks_and_incomplete_outranks_blocker() {
    for (added, severity, verdict) in [
        (900, "advisory", Verdict::Pass),
        (2001, "error", Verdict::Blocked),
    ] {
        let (repo, base) = fixture(Some(POLICY), true);
        repo.write("big.txt", "line\n".repeat(added).as_bytes());
        let head = repo.commit("budget case");
        let outcome = check(&repo, &base, &head);
        let budget = findings_of(&outcome.report, "SCP-002");
        assert_eq!(budget.len(), 1, "{outcome:?}");
        assert_eq!(budget[0].severity, severity);
        assert!(budget[0].message.contains(&head));
        assert_eq!(outcome.report.verdict(), verdict);
    }
    let (repo, base) = fixture(Some(POLICY), true);
    repo.write("huge.txt", "line\n".repeat(2001).as_bytes());
    repo.write("config/blob.bin", &[0xff, 0xfe, b'\n']);
    let outcome = check(&repo, &base, &repo.commit("blocker plus undecodable"));
    assert_eq!(findings_of(&outcome.report, "SCP-002").len(), 1);
    let run = run_of(&outcome.report, ABSOLUTE_PATHS_TOOL).expect("absolute run");
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
}

#[test]
fn no_secret_target_builds_no_native_receipt_and_secret_target_never_echoes_token() {
    let (repo, base) = fixture(Some(POLICY), true);
    repo.write("build/shipped.txt", b"artifact\n");
    let outcome = check(&repo, &base, &repo.commit("clean head"));
    assert_eq!(outcome.report.verdict(), Verdict::Pass, "{outcome:?}");
    assert!(run_of(&outcome.report, SECRET_SCAN_TOOL).is_none());
    let token = synthetic_github_pat();
    repo.write(
        "secrets/app.env",
        format!("token = \"{token}\"\n").as_bytes(),
    );
    let outcome = check(&repo, &base, &repo.commit("secret target"));
    let run = run_of(&outcome.report, SECRET_SCAN_TOOL).expect("scanner run");
    assert_eq!(run.targets, ["secrets/app.env"]);
    let json = outcome.report.to_json_string().expect("json");
    assert!(!json.contains(token.as_str()));
    for finding in findings_of(&outcome.report, "HYG-002") {
        assert!(
            finding.message.contains("[REDACTED]"),
            "{}",
            finding.message
        );
    }
    if run.is_completed() {
        assert!(!findings_of(&outcome.report, "HYG-002").is_empty());
        assert_eq!(run.rules, ["github-pat", "github-fine-grained-pat"]);
        assert_eq!(run.version.as_deref(), Some("8.30.0"));
        assert_eq!(outcome.report.verdict(), Verdict::Blocked);
    } else {
        assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
    }
}

#[test]
fn rename_into_form_scope_is_judged_whole_but_rename_within_scope_is_not() {
    let (repo, base) = fixture(Some(POLICY), true);
    repo.write("draft/settings.toml", b"home = \"/home/alice/x\"\n");
    let entered_base = repo.commit("draft outside scope");
    repo.write("config/settings.toml", b"home = \"/home/alice/x\"\n");
    fs::remove_file(repo.root.join("draft/settings.toml")).expect("remove draft");
    let outcome = check(&repo, &entered_base, &repo.commit("rename into scope"));
    assert_eq!(
        findings_of(&outcome.report, "HYG-001").len(),
        1,
        "{outcome:?}"
    );
    repo.git(&["reset", "-q", "--hard", &base]);
    repo.git(&["clean", "-fdq"]);
    repo.write("config/a.toml", b"home = \"/home/alice/x\"\n");
    let within_base = repo.commit("inside scope at base");
    repo.write("config/b.toml", b"home = \"/home/alice/x\"\n");
    fs::remove_file(repo.root.join("config/a.toml")).expect("remove a");
    let outcome = check(&repo, &within_base, &repo.commit("rename within scope"));
    assert!(
        findings_of(&outcome.report, "HYG-001").is_empty(),
        "{outcome:?}"
    );
}

#[test]
fn malformed_declaration_and_missing_pin_fail_the_binding_run() {
    let malformed = format!("{}\nbogus_key = true\n", POLICY.trim_end());
    let (repo, base) = fixture(Some(&malformed), true);
    repo.write("other.txt", b"clean\n");
    let outcome = check(&repo, &base, &repo.commit("head"));
    assert_eq!(outcome.report.verdict(), Verdict::Incomplete, "{outcome:?}");
    assert_eq!(
        run_of(&outcome.report, BINDING_TOOL)
            .expect("binding run")
            .status,
        RunStatus::Failed
    );
    assert!(run_of(&outcome.report, SECRET_SCAN_TOOL).is_none());
}
