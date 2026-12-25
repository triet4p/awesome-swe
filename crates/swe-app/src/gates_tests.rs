//! Declared gates: manifest validation, bounded execution over
//! materialized head snapshots, classification, the Ruff pin
//! tie-in, and the gates section on the protected report.

use super::*;
use std::fs;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use swe_model::Verdict;

use crate::gate_spawn::OUTPUT_CAP_BYTES;
use crate::gates::check_protected_with_gates;
use crate::protected_inputs::ReviewInput;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn new() -> Self {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "aw-swe-gate-test-{}-{counter}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create test repo dir");
        let repo = TempRepo { root };
        repo.git(&["init", "-q", "--initial-branch=main", "."]);
        repo.git(&["config", "user.email", "test@example.com"]);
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
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.stdin(Stdio::null());
        cmd.args(args);
        let mut child = cmd.spawn().expect("spawn git");
        child.stdin.take();
        let output = child.wait_with_output().expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn write(&self, relative: &str, content: &str) {
        let dest = self.root.join(relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(dest, content).expect("write test file");
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        let out = self.git(&["rev-parse", "HEAD"]);
        String::from_utf8_lossy(&out).trim().to_string()
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn repo_with(
    base_files: &[(&str, &str)],
    head_files: &[(&str, &str)],
) -> (TempRepo, String, String) {
    let repo = TempRepo::new();
    for (path, content) in base_files {
        repo.write(path, content);
    }
    let base = repo.commit("base");
    for (path, content) in head_files {
        repo.write(path, content);
    }
    let head = repo.commit("head");
    (repo, base, head)
}

fn toml_str(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

fn gate_toml(id: &str, argv: &[&str], extra: &str) -> String {
    let args: Vec<String> = argv.iter().map(|arg| toml_str(arg)).collect();
    format!(
        "[[gates]]\nid = {id:?}\nargv = [{}]\n{extra}",
        args.join(", ")
    )
}

fn manifest(gates: &[String]) -> String {
    format!("schema = 1\n\n{}\n", gates.join("\n"))
}

fn python_name() -> Option<String> {
    let exclusion = std::env::temp_dir();
    for name in ["python", "python3"] {
        if resolve_bare_interpreter(name, &exclusion, std::env::var_os("PATH").as_deref()).is_some()
        {
            return Some(name.to_string());
        }
    }
    None
}

fn run_python_gate(code: &str, extra: &str) -> Option<(TempRepo, String, String, String)> {
    let python = python_name()?;
    let gates = manifest(&[gate_toml("stub", &[&python, "-c", code], extra)]);
    let (repo, base, head) = repo_with(
        &[("sample.txt", "one\n"), ("gates.toml", gates.as_str())],
        &[("sample.txt", "two\n")],
    );
    Some((repo, base, head, gates))
}

fn run_gates(repo: &TempRepo, base: &str, head: &str) -> (Vec<GateResult>, Vec<String>) {
    run_gates_at(
        &repo.root,
        base,
        head,
        std::env::var_os("PATH").as_deref(),
        &|name| std::env::var_os(name),
    )
}

fn sha256_hex(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

#[test]
fn gate_manifest_parsing_defaults_cap_and_validation() {
    let defs = parse_manifest(&manifest(&[gate_toml("lint", &["ruff", "check", "."], "")]))
        .expect("valid manifest");
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].timeout_secs, 300);
    assert_eq!(defs[0].expect_exit, vec![0]);
    assert!(defs[0].env.is_empty());

    let clamped = parse_manifest(&manifest(&[gate_toml(
        "slow",
        &["tool"],
        "timeout_secs = 99999\n",
    )]))
    .expect("oversized timeout clamps");
    assert_eq!(clamped[0].timeout_secs, MAX_TIMEOUT_SECS);

    let bad_schema = manifest(&[gate_toml("a", &["tool"], "")]).replace("schema = 1", "schema = 2");
    assert!(parse_manifest(&bad_schema).is_err());
    let duplicate = manifest(&[gate_toml("a", &["tool"], ""), gate_toml("a", &["tool"], "")]);
    assert!(
        parse_manifest(&duplicate).is_err(),
        "duplicate ids must fail"
    );
    let empty_argv = manifest(&[gate_toml("a", &[], "")]);
    assert!(parse_manifest(&empty_argv).is_err(), "empty argv must fail");
    let zero_timeout = manifest(&[gate_toml("a", &["tool"], "timeout_secs = 0\n")]);
    assert!(parse_manifest(&zero_timeout).is_err());
    let bad_env = manifest(&[gate_toml("a", &["tool"], "env = [\"1BAD\"]\n")]);
    assert!(parse_manifest(&bad_env).is_err());
    let unknown = manifest(&[gate_toml("a", &["tool"], "bogus = 1\n")]);
    assert!(
        parse_manifest(&unknown).is_err(),
        "unknown fields must fail"
    );
}

#[test]
fn gate_scrub_replaces_snapshot_roots_and_normalizes_cr() {
    let root = std::env::temp_dir().join("aw-swe-gate-scrub-root");
    let slashed = root.display().to_string().replace('\\', "/");
    let input = format!("{}|{}\r\nnext\rlast", root.display(), slashed);
    let scrubbed = scrub_output(input.as_bytes(), &[root]);
    assert_eq!(scrubbed, "<root>|<root>\nnext\nlast");
    let other = output_digest(b"at /one\n", b"", &[PathBuf::from("/one")]);
    let same = output_digest(b"at /two\n", b"", &[PathBuf::from("/two")]);
    assert_eq!(other, same, "snapshot path must not change the digest");
}

#[test]
fn gate_pass_is_stable_across_runs_and_raw_output_stays_out() {
    let code = "import os; print('RAW-MARKER'); print(os.getcwd())";
    let Some((repo, base, head, _)) = run_python_gate(code, "timeout_secs = 30\n") else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let (first, reasons) = run_gates(&repo, &base, &head);
    let (second, _) = run_gates(&repo, &base, &head);
    assert!(reasons.is_empty(), "{reasons:?}");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].status, "pass");
    assert_eq!(first[0].exit, Some(0));
    assert_eq!(first[0].reason_code, "ok");
    assert_eq!(
        first[0].output_sha256.as_deref(),
        Some(sha256_hex("RAW-MARKER\n<root>\n").as_str())
    );
    assert_eq!(second[0].output_sha256, first[0].output_sha256);
    assert_eq!(second[0].status, first[0].status);
}

#[test]
fn gate_exit_one_fails_and_exit_three_is_unclassified() {
    let Some((repo, base, head, _)) =
        run_python_gate("import sys; sys.exit(1)", "timeout_secs = 30\n")
    else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let (results, reasons) = run_gates(&repo, &base, &head);
    assert_eq!(results[0].status, "failed");
    assert_eq!(results[0].reason_code, "exit_failed");
    assert_eq!(results[0].exit, Some(1));
    assert!(
        reasons.is_empty(),
        "a failed gate blocks, not incomplete: {reasons:?}"
    );

    let Some((repo, base, head, _)) =
        run_python_gate("import sys; sys.exit(3)", "timeout_secs = 30\n")
    else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let (results, reasons) = run_gates(&repo, &base, &head);
    assert_eq!(results[0].status, "incomplete");
    assert_eq!(results[0].reason_code, "unclassified_exit");
    assert_eq!(results[0].exit, Some(3));
    assert!(reasons[0].contains("stub"), "{reasons:?}");
}

#[test]
fn gate_missing_binary_and_relative_argv0_are_incomplete() {
    let gates = manifest(&[
        gate_toml(
            "absent",
            &["aw-swe-no-such-gate-tool-xyz"],
            "timeout_secs = 30\n",
        ),
        gate_toml("planted", &["./tool"], "timeout_secs = 30\n"),
    ]);
    let (repo, base, head) = repo_with(
        &[
            ("sample.txt", "one\n"),
            ("tool", "not a gate program\n"),
            ("gates.toml", gates.as_str()),
        ],
        &[("sample.txt", "two\n")],
    );
    let (results, reasons) = run_gates(&repo, &base, &head);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].status, "incomplete");
    assert_eq!(results[0].reason_code, "missing_binary");
    assert_eq!(results[0].output_sha256, None);
    assert_eq!(results[1].status, "incomplete");
    assert_eq!(results[1].reason_code, "invalid_argv0");
    assert!(
        reasons.iter().any(|reason| reason.contains("absent")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|reason| reason.contains("planted")),
        "{reasons:?}"
    );
}

#[test]
fn gate_timeout_kills_the_process_tree_within_a_bound() {
    let Some(python) = python_name() else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let repo = TempRepo::new();
    let marker = repo.root.join("grandchild-wrote.txt");
    let grandchild = format!(
        "import time; time.sleep(2); open({:?}, 'w').write('alive')",
        marker.display().to_string()
    );
    let code = format!(
        "import subprocess, sys, time; \
         subprocess.Popen([sys.executable, '-c', {grandchild:?}]); time.sleep(60)"
    );
    let gates = manifest(&[gate_toml(
        "hang",
        &[&python, "-c", &code],
        "timeout_secs = 1\n",
    )]);
    repo.write("sample.txt", "one\n");
    repo.write("gates.toml", &gates);
    let base = repo.commit("base");
    repo.write("sample.txt", "two\n");
    let head = repo.commit("head");
    let started = Instant::now();
    let (results, reasons) = run_gates(&repo, &base, &head);
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(15), "gate hung: {elapsed:?}");
    assert_eq!(results[0].status, "incomplete");
    assert_eq!(results[0].reason_code, "timeout");
    assert!(results[0].duration_ms >= 900, "{results:?}");
    assert!(reasons[0].contains("hang"), "{reasons:?}");
    // The grandchild would write the marker about a second after
    // the deadline if only the direct child had been killed.
    thread::sleep(Duration::from_secs(3));
    assert!(
        !marker.exists(),
        "grandchild survived the timeout kill and wrote {marker:?}"
    );
}

#[test]
fn gate_output_capture_is_bounded_and_marked_truncated() {
    let Some((repo, base, head, _)) =
        run_python_gate("print('x' * 70000, end='')", "timeout_secs = 30\n")
    else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let (results, _) = run_gates(&repo, &base, &head);
    assert_eq!(results[0].status, "pass");
    assert!(results[0].output_truncated);
    let expected = hex(&Sha256::digest("x".repeat(OUTPUT_CAP_BYTES).as_bytes()));
    assert_eq!(results[0].output_sha256.as_deref(), Some(expected.as_str()));
}

#[test]
fn gate_env_allowlist_inherits_named_values_only() {
    let Some(python) = python_name() else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let code = "import os; print(os.environ.get('MY_GATE_TOKEN')); \
                print(os.environ.get('OTHER_TOKEN')); print('PATH' in os.environ)";
    let gates = manifest(&[gate_toml(
        "envy",
        &[&python, "-c", code],
        "timeout_secs = 30\nenv = [\"MY_GATE_TOKEN\"]\n",
    )]);
    let (repo, base, head) = repo_with(
        &[("sample.txt", "one\n"), ("gates.toml", gates.as_str())],
        &[("sample.txt", "two\n")],
    );
    let lookup = |name: &str| match name {
        "MY_GATE_TOKEN" => Some(OsString::from("s3cr3t-value")),
        "OTHER_TOKEN" => Some(OsString::from("other-value")),
        _ => std::env::var_os(name),
    };
    let (results, reasons) = run_gates_at(
        &repo.root,
        &base,
        &head,
        std::env::var_os("PATH").as_deref(),
        &lookup,
    );
    assert!(reasons.is_empty(), "{reasons:?}");
    assert_eq!(results[0].status, "pass");
    assert_eq!(
        results[0].output_sha256.as_deref(),
        Some(sha256_hex("s3cr3t-value\nNone\nTrue\n").as_str())
    );
}

fn compile_ruff_stub(version: &str, dir: &Path) -> Option<PathBuf> {
    fs::create_dir_all(dir).ok()?;
    let log = dir.join("invocations.log");
    let source = format!(
        "fn main() {{\n\
         let args: Vec<String> = std::env::args().collect();\n\
         let joined = args.join(\" \");\n\
         let _ = std::fs::write({:?}, format!(\"{{joined}}\\n\"));\n\
         if args.iter().any(|a| a == \"--version\") {{ println!(\"ruff {version}\"); }}\n\
         }}\n",
        log.display().to_string()
    );
    let source_path = dir.join("stub.rs");
    fs::write(&source_path, source).ok()?;
    let exe_name = if cfg!(windows) { "ruff.exe" } else { "ruff" };
    let exe = dir.join(exe_name);
    let output = Command::new("rustc")
        .arg(&source_path)
        .arg("-o")
        .arg(&exe)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        eprintln!(
            "skipping ruff stub compile: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        return None;
    }
    Some(exe)
}

fn stub_path_var(stub_dir: &Path) -> OsString {
    let mut entries = vec![stub_dir.to_path_buf()];
    if let Some(path_var) = std::env::var_os("PATH") {
        entries.extend(std::env::split_paths(&path_var));
    }
    std::env::join_paths(entries).expect("join stub PATH")
}

#[test]
fn gate_ruff_pin_mismatch_is_incomplete_before_the_gate_runs() {
    let stub_root = std::env::temp_dir().join(format!(
        "aw-swe-gate-ruff-stub-{}-{}",
        std::process::id(),
        TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let wrong_dir = stub_root.join("wrong");
    let right_dir = stub_root.join("right");
    let (Some(_), Some(_)) = (
        compile_ruff_stub("0.0.0-stub", &wrong_dir),
        compile_ruff_stub("9.9.9", &right_dir),
    ) else {
        return;
    };
    let lock = "schema = 1\naw_swe = \"1.0.4\"\n\n[catalog]\ndigest = \"00\"\nfiles = 0\n\n[tools.ruff]\nversion = \"9.9.9\"\n";
    let gates = manifest(&[gate_toml(
        "ruffgate",
        &["ruff", "check", "."],
        "timeout_secs = 30\n",
    )]);
    let (repo, base, head) = repo_with(
        &[
            ("sample.txt", "one\n"),
            ("aw-swe.lock", lock),
            ("gates.toml", gates.as_str()),
        ],
        &[("sample.txt", "two\n")],
    );
    let (results, reasons) = run_gates_at(
        &repo.root,
        &base,
        &head,
        Some(&stub_path_var(&wrong_dir)),
        &|name| std::env::var_os(name),
    );
    assert_eq!(results[0].status, "incomplete");
    assert_eq!(results[0].reason_code, "pin_mismatch");
    assert_eq!(results[0].output_sha256, None);
    let reason = reasons.join("; ");
    assert!(reason.contains("ruffgate"), "{reason}");
    assert!(reason.contains("expected 9.9.9"), "{reason}");
    assert!(reason.contains("0.0.0-stub"), "{reason}");
    let wrong_log =
        fs::read_to_string(wrong_dir.join("invocations.log")).expect("wrong stub was probed");
    assert!(wrong_log.contains("--version"), "{wrong_log}");
    assert!(
        !wrong_log.contains("check"),
        "the gate itself must not run on a pin mismatch: {wrong_log}"
    );

    let (results, reasons) = run_gates_at(
        &repo.root,
        &base,
        &head,
        Some(&stub_path_var(&right_dir)),
        &|name| std::env::var_os(name),
    );
    assert!(reasons.is_empty(), "{reasons:?}");
    assert_eq!(results[0].status, "pass");
    let right_log = fs::read_to_string(right_dir.join("invocations.log")).expect("right stub ran");
    assert!(right_log.contains("check"), "{right_log}");
    let _ = fs::remove_dir_all(&stub_root);
}

#[test]
fn gate_wrapper_pass_no_gates_key_and_missing_manifest() {
    let Some(python) = python_name() else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let code = "print('RAW-MARKER')";
    let gates = manifest(&[gate_toml(
        "stub",
        &[&python, "-c", code],
        "timeout_secs = 30\n",
    )]);
    let (repo, base, head) = repo_with(
        &[("sample.txt", "one\n"), ("gates.toml", gates.as_str())],
        &[("sample.txt", "two\n")],
    );
    let gated =
        check_protected_with_gates(&repo.root, &base, &head, None, ReviewInput::Absent, true);
    assert_eq!(gated.report.verdict(), Verdict::Pass, "{gated:?}");
    let section = gated.report.gates().expect("gates section present");
    assert_eq!(section.len(), 1);
    assert_eq!(section[0].status, "pass");
    let json = gated.report.to_json_string().expect("serialize");
    assert!(json.contains("\"gates\""), "{json}");
    assert!(!json.contains("RAW-MARKER"), "raw output leaked: {json}");

    let plain =
        check_protected_with_gates(&repo.root, &base, &head, None, ReviewInput::Absent, false);
    assert!(plain.report.gates().is_none());
    let plain_json = plain.report.to_json_string().expect("serialize");
    assert!(!plain_json.contains("\"gates\""), "{plain_json}");

    let (bare, bare_base, bare_head) =
        repo_with(&[("sample.txt", "one\n")], &[("sample.txt", "two\n")]);
    let missing = check_protected_with_gates(
        &bare.root,
        &bare_base,
        &bare_head,
        None,
        ReviewInput::Absent,
        true,
    );
    assert_eq!(missing.report.verdict(), Verdict::Incomplete);
    let reason = missing.report.reason().expect("reason recorded");
    assert!(reason.contains("gates.toml"), "{reason}");
    let json = missing.report.to_json_string().expect("serialize");
    assert!(json.contains("\"gates\": []"), "{json}");
}

#[test]
fn gate_wrapper_failed_and_incomplete_mix_keeps_failed_named() {
    let Some(python) = python_name() else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let gates = manifest(&[
        gate_toml(
            "failer",
            &[&python, "-c", "import sys; sys.exit(1)"],
            "timeout_secs = 30\n",
        ),
        gate_toml(
            "absent",
            &["aw-swe-no-such-gate-tool-xyz"],
            "timeout_secs = 30\n",
        ),
    ]);
    let (repo, base, head) = repo_with(
        &[("sample.txt", "one\n"), ("gates.toml", gates.as_str())],
        &[("sample.txt", "two\n")],
    );
    let outcome =
        check_protected_with_gates(&repo.root, &base, &head, None, ReviewInput::Absent, true);
    assert_eq!(outcome.report.verdict(), Verdict::Incomplete);
    let section = outcome.report.gates().expect("gates section present");
    assert_eq!(section.len(), 2);
    assert_eq!(section[0].id, "failer");
    assert_eq!(section[0].status, "failed");
    assert_eq!(section[1].id, "absent");
    assert_eq!(section[1].status, "incomplete");
    let reason = outcome.report.reason().expect("reason recorded");
    assert!(reason.contains("absent"), "{reason}");
}

#[test]
fn gate_wrapper_drives_blocked_on_exit_one() {
    let Some(python) = python_name() else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let gates = manifest(&[gate_toml(
        "failer",
        &[&python, "-c", "import sys; sys.exit(1)"],
        "timeout_secs = 30\n",
    )]);
    let (repo, base, head) = repo_with(
        &[("sample.txt", "one\n"), ("gates.toml", gates.as_str())],
        &[("sample.txt", "two\n")],
    );
    let outcome =
        check_protected_with_gates(&repo.root, &base, &head, None, ReviewInput::Absent, true);
    assert_eq!(outcome.report.verdict(), Verdict::Blocked);
    assert_eq!(outcome.report.gates().expect("gates")[0].status, "failed");
}

#[test]
fn gate_edit_at_head_is_protected_drift() {
    let Some(python) = python_name() else {
        eprintln!("skipping: no python on PATH");
        return;
    };
    let base_gates = manifest(&[gate_toml(
        "stub",
        &[&python, "-c", "pass"],
        "timeout_secs = 30\n",
    )]);
    let head_gates = manifest(&[gate_toml(
        "stub",
        &[&python, "-c", "pass"],
        "timeout_secs = 31\n",
    )]);
    let (repo, base, head) = repo_with(
        &[("sample.txt", "one\n"), ("gates.toml", base_gates.as_str())],
        &[("gates.toml", head_gates.as_str())],
    );
    let outcome =
        check_protected_with_gates(&repo.root, &base, &head, None, ReviewInput::Absent, true);
    assert_eq!(outcome.report.verdict(), Verdict::Blocked, "{outcome:?}");
    assert!(
        outcome
            .report
            .findings()
            .iter()
            .any(|finding| finding.rule_id == "CFG-001" && finding.path == "gates.toml"),
        "{:?}",
        outcome.report.findings()
    );
}
