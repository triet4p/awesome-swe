//! Pinned Gitleaks secret scan over host-prepared text blobs.
//!
//! The executable is resolved once from `PATH`, probed against the
//! pin in `tools/gitleaks.lock`, and that same path runs the scan
//! once. Blobs are copied to a private scratch under neutral names;
//! the config is built here (`[extend] useDefault = true`, only the
//! declared `--enable-rule` detectors), the scratch ignore is empty,
//! inline `gitleaks:allow` is disregarded, archive/decode are off.
//! The report arrives over a private pipe and is validated in
//! [`report`] before old-match filtering. Never decides exit codes.

#[path = "gitleaks_report.rs"]
pub mod report;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The Gitleaks pin lock shipped with the product; tests assert
/// [`GITLEAKS_VERSION`] equals the token quoted in it.
#[cfg(test)]
const GITLEAKS_LOCK: &str = include_str!("../../../tools/gitleaks.lock");

/// The single pinned Gitleaks version, from `tools/gitleaks.lock`.
/// Probe output must match it exactly.
pub const GITLEAKS_VERSION: &str = "8.30.0";

/// The version token quoted in a Gitleaks pin lock text, or `None`
/// when no non-empty, whitespace-free token is quoted.
pub fn version_from_lock(text: &str) -> Option<String> {
    let start = text.find('"')?;
    let rest = &text[start + 1..];
    let token = &rest[..rest.find('"')?];
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(token.to_string())
}

/// Detector IDs a scan may ever enable; anything else is invalid.
pub const BOUND_RULE_IDS: &[&str] = &["github-pat", "github-fine-grained-pat"];

/// The literal carried by every emitted finding instead of a secret.
pub const REDACTED: &str = "[REDACTED]";

/// Kill a native scan after this long; a timeout is incomplete.
const SCAN_TIMEOUT: Duration = Duration::from_secs(60);

/// Outcome of one required Gitleaks run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GitleaksRunStatus {
    Completed,
    MissingTool,
    VersionMismatch,
    Failed,
}

impl GitleaksRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::MissingTool => "missing_tool",
            Self::VersionMismatch => "version_mismatch",
            Self::Failed => "failed",
        }
    }
}

/// One contiguous range of new head lines (1-based).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GitleaksLineRange {
    pub start: u32,
    pub count: u32,
}

impl GitleaksLineRange {
    fn intersects(self, first: u32, last: u32) -> bool {
        first < self.start.saturating_add(self.count) && self.start <= last
    }
}

/// One regular text blob under its Git path. `new_ranges` are head
/// lines new vs the base; `whole_file` marks added/copied content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitleaksTarget {
    pub path: String,
    pub content: Vec<u8>,
    pub new_ranges: Vec<GitleaksLineRange>,
    pub whole_file: bool,
}

/// One redacted finding; deliberately no secret/match/snippet field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitleaksFinding {
    pub rule_id: String,
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub start_column: u32,
    pub end_column: u32,
    pub redacted: &'static str,
}

/// Result of one run. `findings` holds only new-content matches
/// (completed runs only); unchanged-line matches are `old_matches`.
/// `version`/`targets`/`rule_ids` preserve validated metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitleaksRun {
    pub status: GitleaksRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    pub targets: Vec<String>,
    pub rule_ids: Vec<String>,
    pub findings: Vec<GitleaksFinding>,
    pub old_matches: usize,
    pub reason: Option<String>,
}

/// Run Gitleaks over `targets` in a private scratch under
/// `scratch_root` against the embedded pin. The first `PATH`
/// candidate is probed once and that same path runs the scan.
pub fn run(scratch_root: &Path, targets: &[GitleaksTarget], rule_ids: &[String]) -> GitleaksRun {
    let entries: Vec<PathBuf> = path_entries();
    run_core(&entries, GITLEAKS_VERSION, scratch_root, targets, rule_ids)
}

/// [`run`] over explicit `PATH` entries instead of the process
/// `PATH`, against the embedded pin; the caller's environment is
/// never mutated.
pub fn run_with_path_entries(
    entries: &[PathBuf],
    scratch_root: &Path,
    targets: &[GitleaksTarget],
    rule_ids: &[String],
) -> GitleaksRun {
    run_core(entries, GITLEAKS_VERSION, scratch_root, targets, rule_ids)
}

/// [`run`] against a caller-supplied expected version from `PATH`.
pub fn run_with_expected_version(
    expected_version: &str,
    scratch_root: &Path,
    targets: &[GitleaksTarget],
    rule_ids: &[String],
) -> GitleaksRun {
    let entries: Vec<PathBuf> = path_entries();
    run_core(&entries, expected_version, scratch_root, targets, rule_ids)
}

fn path_entries() -> Vec<PathBuf> {
    env::var_os("PATH")
        .map(|value| env::split_paths(&value).collect())
        .unwrap_or_default()
}

fn run_core(
    entries: &[PathBuf],
    expected_version: &str,
    scratch_root: &Path,
    targets: &[GitleaksTarget],
    rule_ids: &[String],
) -> GitleaksRun {
    let target_strings: Vec<String> = targets.iter().map(|t| t.path.clone()).collect();
    let rule_strings: Vec<String> = rule_ids.to_vec();
    let failed = |status, version, reason: String| GitleaksRun {
        status,
        version,
        native_exit: None,
        targets: target_strings.clone(),
        rule_ids: rule_strings.clone(),
        findings: Vec::new(),
        old_matches: 0,
        reason: Some(reason),
    };
    if expected_version.trim().is_empty()
        || expected_version
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        let reason = "expected Gitleaks version is empty or malformed".into();
        return failed(GitleaksRunStatus::Failed, None, reason);
    }
    if let Err(reason) = validate_inputs(targets, rule_ids) {
        return failed(GitleaksRunStatus::Failed, None, reason);
    }
    let Some(executable) = resolve_in(entries) else {
        let reason = format!("pinned Gitleaks {expected_version} not found on PATH; install it");
        return failed(GitleaksRunStatus::MissingTool, None, reason);
    };
    let version = match probe_executable(&executable, expected_version) {
        Ok(version) => version,
        Err(f) => return failed(f.status, f.observed_version, f.reason),
    };
    let Some(scratch) = Scratch::prepare(scratch_root, targets) else {
        let reason = "could not prepare the Gitleaks scratch directory".into();
        return failed(GitleaksRunStatus::Failed, Some(version), reason);
    };
    let outcome = execute_scan(&executable, &scratch, rule_ids);
    let scan_root_text = normalized(&scratch.scan_dir);
    scratch.cleanup();
    match outcome {
        Err(SpawnFailure::NotFound) => failed(
            GitleaksRunStatus::MissingTool,
            Some(version),
            "pinned Gitleaks could not be started; install it".into(),
        ),
        Err(SpawnFailure::Other) => failed(
            GitleaksRunStatus::Failed,
            Some(version),
            "could not start the Gitleaks scan".into(),
        ),
        Ok(outcome) => report::evaluate(
            outcome.exit_code,
            &outcome.stdout,
            outcome.timed_out,
            version,
            targets,
            rule_ids,
            &scan_root_text,
        ),
    }
}

fn validate_inputs(targets: &[GitleaksTarget], rule_ids: &[String]) -> Result<(), String> {
    if targets.is_empty() {
        return Err("no scan targets supplied; an empty set is never a completed scan".into());
    }
    let mut paths: Vec<&str> = Vec::with_capacity(targets.len());
    for target in targets {
        let bad_range = target
            .new_ranges
            .iter()
            .any(|r| r.start == 0 || r.count == 0);
        if !valid_git_path(&target.path) || paths.contains(&target.path.as_str()) || bad_range {
            return Err("a Gitleaks target path or range is invalid or duplicated".into());
        }
        paths.push(&target.path);
    }
    let bad_rules = rule_ids.is_empty()
        || rule_ids.len() > BOUND_RULE_IDS.len()
        || rule_ids
            .iter()
            .any(|id| !BOUND_RULE_IDS.contains(&id.as_str()))
        || rule_ids
            .iter()
            .enumerate()
            .any(|(i, id)| rule_ids[..i].contains(id));
    if bad_rules {
        return Err("detector selection is empty, duplicated, or outside the bound set".into());
    }
    Ok(())
}

fn valid_git_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.chars().any(|c| c.is_control())
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != ".." && s != ".")
}

pub(crate) fn executable_name() -> &'static str {
    if cfg!(windows) {
        "gitleaks.exe"
    } else {
        "gitleaks"
    }
}

/// First `<entry>/<executable>` that is a regular file, absolutized.
pub(crate) fn resolve_in(entries: &[PathBuf]) -> Option<PathBuf> {
    for entry in entries {
        let candidate = entry.join(executable_name());
        if !candidate.is_file() {
            continue;
        }
        if candidate.is_absolute() {
            return Some(candidate);
        }
        let absolute = fs::canonicalize(&candidate)
            .ok()
            .or_else(|| env::current_dir().ok().map(|cwd| cwd.join(&candidate)));
        return Some(absolute.unwrap_or(candidate));
    }
    None
}

#[derive(Debug)]
pub(crate) struct ProbeFailure {
    pub(crate) status: GitleaksRunStatus,
    pub(crate) observed_version: Option<String>,
    pub(crate) reason: String,
}

/// Probe `executable` once. Success requires exit 0 and an exact
/// version token; reasons are fixed and never quote native output.
pub(crate) fn probe_executable(
    executable: &Path,
    expected_version: &str,
) -> Result<String, ProbeFailure> {
    let fail = |status, reason: &str| ProbeFailure {
        status,
        observed_version: None,
        reason: reason.into(),
    };
    let output = match Command::new(executable)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
    {
        Ok(output) => output,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(fail(
                GitleaksRunStatus::MissingTool,
                "pinned Gitleaks could not be started; install it",
            ));
        }
        Err(_) => {
            return Err(fail(
                GitleaksRunStatus::Failed,
                "could not start the Gitleaks probe",
            ));
        }
    };
    classify_probe_output(expected_version, output.status.code(), &output.stdout)
}

/// Pure probe classification, so exit/token agreement is testable
/// without spawning anything.
fn classify_probe_output(
    expected_version: &str,
    exit_code: Option<i32>,
    stdout: &[u8],
) -> Result<String, ProbeFailure> {
    let observed = parse_version_output(&String::from_utf8_lossy(stdout));
    let fail = |reason: String| ProbeFailure {
        status: GitleaksRunStatus::VersionMismatch,
        observed_version: observed.clone(),
        reason,
    };
    if exit_code != Some(0) {
        return Err(fail(format!(
            "Gitleaks --version failed; expected {expected_version}"
        )));
    }
    match observed.as_deref() {
        Some(version) if version == expected_version => Ok(expected_version.to_string()),
        Some(_) => Err(fail(format!(
            "Gitleaks version does not match pinned {expected_version}"
        ))),
        None => Err(fail(format!(
            "could not read a Gitleaks version; expected pinned {expected_version}"
        ))),
    }
}

fn parse_version_output(text: &str) -> Option<String> {
    let mut tokens = text.lines().next()?.split_whitespace();
    if tokens.next()? != "gitleaks" || tokens.next()? != "version" {
        return None;
    }
    let token = tokens.next()?;
    let plain = token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if token.is_empty() || token.len() > 64 || !plain {
        return None;
    }
    Some(token.to_string())
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

struct Scratch {
    root: PathBuf,
    scan_dir: PathBuf,
    config_path: PathBuf,
    ignore_path: PathBuf,
}

impl Scratch {
    fn prepare(parent: &Path, targets: &[GitleaksTarget]) -> Option<Self> {
        let parent = crate::ruff::absolutize(parent);
        let _ = fs::create_dir_all(&parent);
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let nanos = now_nanos();
        let mut created = None;
        for _ in 0..100 {
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = parent.join(format!("g-{pid}-{counter}-{nanos}"));
            match fs::create_dir(&root) {
                Ok(()) => {
                    created = Some(root);
                    break;
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
            }
        }
        let root = created?;
        let scratch = Self {
            scan_dir: root.join("scan"),
            config_path: root.join("config.toml"),
            ignore_path: root.join("scan").join(".gitleaksignore"),
            root,
        };
        // Trusted config outside the scan tree; empty ignore inside it.
        let prepared = fs::create_dir(&scratch.scan_dir).is_ok()
            && fs::write(&scratch.config_path, "[extend]\nuseDefault = true\n").is_ok()
            && fs::write(&scratch.ignore_path, b"").is_ok()
            && targets.iter().enumerate().all(|(i, t)| {
                fs::write(scratch.scan_dir.join(report::neutral_name(i)), &t.content).is_ok()
            });
        if prepared {
            Some(scratch)
        } else {
            scratch.cleanup();
            None
        }
    }

    fn cleanup(&self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

enum SpawnFailure {
    NotFound,
    Other,
}

struct ScanOutcome {
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    timed_out: bool,
}

fn execute_scan(
    executable: &Path,
    scratch: &Scratch,
    rule_ids: &[String],
) -> Result<ScanOutcome, SpawnFailure> {
    let os = |s: &str| OsString::from(s);
    let path_os = |p: &Path| p.as_os_str().to_os_string();
    let mut argv: Vec<OsString> = vec![
        os("dir"),
        path_os(&scratch.scan_dir),
        os("--config"),
        path_os(&scratch.config_path),
    ];
    for rule_id in rule_ids {
        argv.push(os("--enable-rule"));
        argv.push(OsString::from(rule_id));
    }
    argv.push(os("--gitleaks-ignore-path"));
    argv.push(path_os(&scratch.ignore_path));
    let tail = "--exit-code 23 --redact=100 --report-format json --report-path - --ignore-gitleaks-allow --max-archive-depth 0 --max-decode-depth 0 --no-banner --no-color";
    argv.extend(tail.split_whitespace().map(&os));
    // Scrubbed environment: no caller config can be picked up.
    let mut child = Command::new(executable)
        .args(&argv)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(&scratch.root)
        .env_clear()
        .spawn()
        .map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                SpawnFailure::NotFound
            } else {
                SpawnFailure::Other
            }
        })?;
    // Drain both pipes concurrently; stderr is discarded.
    let stdout_thread = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let stderr_thread = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let deadline = Instant::now() + SCAN_TIMEOUT;
    let mut timed_out = false;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                timed_out = Instant::now() >= deadline;
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = stdout_thread
        .and_then(|t| t.join().ok())
        .unwrap_or_default();
    if let Some(thread) = stderr_thread {
        let _ = thread.join();
    }
    Ok(ScanOutcome {
        exit_code,
        stdout,
        timed_out,
    })
}

/// Absolute `/`-normalized text form of a path, for report mapping.
fn normalized(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    absolute.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: &str, content: &str, ranges: &[(u32, u32)], whole: bool) -> GitleaksTarget {
        GitleaksTarget {
            path: path.to_string(),
            content: content.as_bytes().to_vec(),
            new_ranges: ranges
                .iter()
                .map(|(s, c)| GitleaksLineRange {
                    start: *s,
                    count: *c,
                })
                .collect(),
            whole_file: whole,
        }
    }

    fn eval(
        exit: Option<i32>,
        stdout: &str,
        targets: &[GitleaksTarget],
        rules: &[&str],
    ) -> GitleaksRun {
        let rules: Vec<String> = rules.iter().map(|r| r.to_string()).collect();
        report::evaluate(
            exit,
            stdout.as_bytes(),
            false,
            GITLEAKS_VERSION.into(),
            targets,
            &rules,
            "SCAN",
        )
    }

    /// One native match object. Its snippet field carries a
    /// canary-shaped string on purpose: output must never retain it.
    fn matched(file: &str, rule: &str, sl: u32, el: u32, sc: u32, ec: u32) -> String {
        format!(
            r#"{{"RuleID":"{rule}","File":"{file}","StartLine":{sl},"EndLine":{el},"StartColumn":{sc},"EndColumn":{ec},"Match":"REDACTED","Secret":"REDACTED","Fingerprint":"x:y:1","Line":"ghp_CANARYLEAKED000000000000000000"}}"#
        )
    }

    fn one(file: &str, sl: u32, el: u32) -> String {
        format!("[{}]", matched(file, "github-pat", sl, el, 1, 5))
    }

    fn probe_failure(exit: Option<i32>, out: &[u8]) -> ProbeFailure {
        classify_probe_output(GITLEAKS_VERSION, exit, out).expect_err("bad probe must fail")
    }

    #[test]
    fn lock_pin_bound_set_and_probe_contract() {
        assert_eq!(GITLEAKS_VERSION, "8.30.0");
        let lock = version_from_lock(GITLEAKS_LOCK);
        assert_eq!(lock.as_deref(), Some(GITLEAKS_VERSION));
        assert_eq!(version_from_lock("gitleaks = \"\"\n"), None);
        assert_eq!(version_from_lock("gitleaks = \"8.30.0 beta\"\n"), None);
        assert_eq!(BOUND_RULE_IDS, &["github-pat", "github-fine-grained-pat"]);
        assert_eq!(REDACTED, "[REDACTED]");
        let pv = parse_version_output;
        assert_eq!(pv("gitleaks version 8.30.0\n").as_deref(), Some("8.30.0"));
        assert_eq!(pv("gitleaks version ../evil\n"), None);
        assert_eq!(pv("ghp_CANARYLEAKED000000000000000000\n"), None);
        let mismatch = probe_failure(Some(0), b"gitleaks version 8.29.0\n");
        assert_eq!(mismatch.observed_version.as_deref(), Some("8.29.0"));
        for (exit, out) in [
            (Some(1), b"gitleaks version 8.30.0\n".as_slice()),
            (Some(0), b"ghp_CANARYLEAKED000000000000000000\n".as_slice()),
            (None, b"".as_slice()),
        ] {
            let failure = probe_failure(exit, out);
            assert_ne!(failure.status, GitleaksRunStatus::Completed);
            assert!(!failure.reason.contains("CANARYLEAKED"));
        }
    }

    #[test]
    fn missing_tool_and_invalid_inputs_are_never_completed() {
        let targets = vec![target("config/a.env", "VALUE = 2\n", &[(1, 1)], false)];
        let rules = vec!["github-pat".to_string()];
        let scratch = PathBuf::from("scratch-unused");
        let status =
            |t: &[GitleaksTarget], r: &[String]| run_with_path_entries(&[], &scratch, t, r).status;
        let missing = run_with_path_entries(&[], &scratch, &targets, &rules);
        assert_eq!(missing.status, GitleaksRunStatus::MissingTool);
        assert_eq!(missing.targets, vec!["config/a.env".to_string()]);
        assert!(missing.findings.is_empty());
        assert_eq!(status(&[], &rules), GitleaksRunStatus::Failed);
        let duplicated = vec![
            target("config/a.env", "x\n", &[(1, 1)], false),
            target("config/a.env", "y\n", &[(1, 1)], false),
        ];
        let escaping = vec![target("../escape.env", "x\n", &[(1, 1)], false)];
        assert_eq!(status(&duplicated, &rules), GitleaksRunStatus::Failed);
        assert_eq!(status(&escaping, &rules), GitleaksRunStatus::Failed);
        for bad_rules in [
            vec![],
            vec!["github-pat".to_string(); 2],
            vec!["aws-access-key".to_string()],
        ] {
            assert_eq!(
                status(&targets, &bad_rules),
                GitleaksRunStatus::Failed,
                "{bad_rules:?}"
            );
        }
    }

    #[test]
    fn exit_and_report_must_agree_and_timeouts_fail() {
        let targets = vec![target("config/a.env", "l1\nl2\nl3\n", &[(1, 3)], false)];
        let rules = &["github-pat"];
        for stdout in ["[]", "", "  \n"] {
            let run = eval(Some(0), stdout, &targets, rules);
            assert_eq!(run.status, GitleaksRunStatus::Completed, "{run:?}");
            assert_eq!(run.native_exit, Some(0));
            assert_eq!(run.version.as_deref(), Some(GITLEAKS_VERSION));
            assert_eq!(run.targets, vec!["config/a.env".to_string()]);
            assert!(run.findings.is_empty() && run.old_matches == 0);
        }
        let valid = one("SCAN/blob0000", 1, 1);
        let cases: Vec<(Option<i32>, String)> = vec![
            (Some(23), "[]".into()),
            (Some(23), String::new()),
            (Some(0), valid.clone()),
            (Some(1), valid.clone()),
            (Some(2), "[]".into()),
            (None, "[]".into()),
            (Some(23), "not json".into()),
            (Some(23), "{}".into()),
        ];
        for (exit, stdout) in cases {
            let run = eval(exit, &stdout, &targets, rules);
            assert_eq!(run.status, GitleaksRunStatus::Failed, "{run:?}");
            assert!(run.findings.is_empty() && !format!("{run:?}").contains("CANARYLEAKED"));
        }
        let rules_owned = vec!["github-pat".to_string()];
        let version = GITLEAKS_VERSION.to_string();
        let timed_out = report::evaluate(None, b"", true, version, &targets, &rules_owned, "SCAN");
        assert_eq!(timed_out.status, GitleaksRunStatus::Failed);
        assert_eq!(timed_out.reason.as_deref(), Some("Gitleaks scan timed out"));
    }

    #[test]
    fn mixed_old_and_new_matches_are_distinguished() {
        let targets = vec![target(
            "config/a.env",
            "old1\nnew2\nnew3\nkeep4\nold5\n",
            &[(2, 2)],
            false,
        )];
        let rules = &["github-pat"];
        let run = eval(Some(23), &one("SCAN/blob0000", 5, 5), &targets, rules);
        assert_eq!(run.status, GitleaksRunStatus::Completed, "{run:?}");
        assert_eq!(
            run.native_exit,
            Some(23),
            "native metadata preserved after validation"
        );
        assert!(run.findings.is_empty(), "old-only native 23 stays clean");
        assert_eq!(run.old_matches, 1);
        let new_match = matched("SCAN\\\\blob0000", "github-pat", 2, 3, 4, 9);
        let mixed = format!(
            "[{},{}]",
            matched("SCAN/blob0000", "github-pat", 1, 1, 1, 5),
            new_match
        );
        let run = eval(Some(23), &mixed, &targets, rules);
        assert_eq!(run.status, GitleaksRunStatus::Completed, "{run:?}");
        assert_eq!(run.old_matches, 1);
        assert_eq!(run.findings.len(), 1);
        let f = &run.findings[0];
        assert_eq!(f.path, "config/a.env");
        assert_eq!((f.start_line, f.end_line), (2, 3));
        assert_eq!(f.redacted, "[REDACTED]");
        assert!(!format!("{f:?}").contains("CANARYLEAKED"), "{f:?}");
        let copied = vec![target("config/copy.env", "a\nb\n", &[], true)];
        let fg = format!(
            "[{}]",
            matched("SCAN/blob0000", "github-fine-grained-pat", 2, 2, 1, 4)
        );
        let run = eval(Some(23), &fg, &copied, &["github-fine-grained-pat"]);
        assert_eq!(run.findings.len(), 1, "{run:?}");
        let renamed = vec![target("config/moved.env", "a\nb\n", &[], false)];
        let run = eval(Some(23), &one("SCAN/blob0000", 1, 1), &renamed, rules);
        assert!(run.findings.is_empty() && run.old_matches == 1);
    }

    #[test]
    fn out_of_contract_matches_fail_without_leaking() {
        let targets = vec![target("config/a.env", "l1\nl2\n", &[(1, 2)], false)];
        let rules = &["github-pat"];
        let cases = [
            format!("[{}]", matched("SCAN/blob0000", "aws-access-key", 1, 1, 1, 5)),
            one("SCAN/../config.toml", 1, 1),
            one("SCAN/blob9999", 1, 1),
            one("SCAN/blob0000", 3, 3),
            one("SCAN/blob0000", 2, 1),
            format!("[{}]", matched("SCAN/blob0000", "github-pat", 1, 1, 0, 5)),
            format!("[{}]", matched("SCAN/blob0000", "github-pat", 1, 1, 6, 5)),
            r#"[{"RuleID":"github-pat","File":"SCAN/blob0000","StartLine":1}]"#.to_string(),
            r#"[{"RuleID":"github-pat","File":"SCAN/blob0000","StartLine":1,"EndLine":1,"StartColumn":1,"EndColumn":5,"Secret":"ghp_CANARYLEAKED000000000000000000"}]"#.to_string(),
        ];
        for stdout in cases {
            let run = eval(Some(23), &stdout, &targets, rules);
            assert_eq!(run.status, GitleaksRunStatus::Failed, "{stdout} -> {run:?}");
            assert!(
                run.findings.is_empty() && !format!("{run:?}").contains("CANARYLEAKED"),
                "{run:?}"
            );
        }
    }

    #[test]
    fn real_clean_run_when_pinned_binary_is_provisioned() {
        if resolve_in(&path_entries()).is_none() {
            // Not provisioned on this host; real-detector evidence
            // belongs to the environment that provisions the pin.
            return;
        }
        static REAL_COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = now_nanos();
        let counter = REAL_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("gitleaks-test-{}-{counter}-{nanos}", std::process::id());
        let scratch = env::temp_dir().join(name);
        fs::create_dir_all(&scratch).unwrap();
        let targets = vec![target("config/a.env", "VALUE = 2\n", &[(1, 1)], false)];
        let clean_run = run(&scratch, &targets, &["github-pat".to_string()]);
        let _ = fs::remove_dir_all(&scratch);
        assert_eq!(
            clean_run.status,
            GitleaksRunStatus::Completed,
            "{clean_run:?}"
        );
        assert_eq!(clean_run.native_exit, Some(0));
        assert_eq!(clean_run.version.as_deref(), Some(GITLEAKS_VERSION));
        assert_eq!(clean_run.rule_ids, vec!["github-pat".to_string()]);
        assert!(clean_run.findings.is_empty());
        let relative = PathBuf::from("gitleaks-relative-scratch");
        let _ = fs::remove_dir_all(&relative);
        fs::create_dir_all(&relative).unwrap();
        let relative_run = run(&relative, &targets, &["github-pat".to_string()]);
        let _ = fs::remove_dir_all(&relative);
        assert_eq!(
            relative_run.status,
            GitleaksRunStatus::Completed,
            "{relative_run:?}"
        );
    }
}
