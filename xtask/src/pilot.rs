//! Pilot release-check suite.
//!
//! Builds `aw-swe` from this checkout, constructs real commits in a
//! private scratch repository from the tracked SUP-001 fixtures, and
//! compares each `aw-swe check` report against a direct native Ruff
//! invocation (never the adapter) on the same commits. The suite
//! passes only when every case runs and matches; missing tools,
//! unbuilt fixtures, or mismatched reports are failures, never skips.

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use swe_adapter::ruff::{RUFF_RULES, RUFF_VERSION};

const SAMPLE: &str = "sample.py";
const SUP_RULE: &str = "SUP-001";
const FIXTURE_NAMES: [&str; 6] = ["base", "red", "green", "stale", "specific", "unsuppressed"];

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

struct CompletedSpec {
    id: &'static str,
    name: &'static str,
    sup_line: Option<u64>,
    expected_native: Vec<(Option<&'static str>, u64)>,
}

/// Run the pilot suite; 0 only when every case executed and matched.
pub fn run() -> i32 {
    match run_inner() {
        Ok(failures) if failures.is_empty() => {
            println!("pilot: ok (all cases V08-V12 executed and matched)");
            0
        }
        Ok(failures) => {
            for failure in &failures {
                eprintln!("pilot: FAILED {failure}");
            }
            eprintln!("pilot: {} case(s) failed", failures.len());
            1
        }
        Err(err) => {
            eprintln!("pilot: infrastructure failure: {err}");
            1
        }
    }
}

fn run_inner() -> Result<Vec<String>, String> {
    let root = workspace_root();
    let fixtures = read_fixtures(&root)?;
    validate_fixture_shape(&fixtures)?;

    let entries = path_entries();
    let git_exe = resolve_in(&entries, &executable_name("git"))
        .ok_or_else(|| "git not found on PATH; the pilot gate requires Git".to_string())?;
    let ruff_exe = resolve_in(&entries, &executable_name("ruff")).ok_or_else(|| {
        format!("pinned Ruff {RUFF_VERSION} not found on PATH; install Ruff {RUFF_VERSION}")
    })?;
    probe_ruff(&ruff_exe)?;
    // Validated up front: the missing-Ruff case must keep Git working.
    let stripped_path = stripped_path(&entries)?;

    let aw_exe = build_aw_swe(&root)?;
    let built = build_scratch_repo(&git_exe, &fixtures)?;
    let ScratchRepo {
        _guard: _scratch,
        repo,
        oids,
    } = built;
    let base = oids["base"].clone();

    let mut failures: Vec<String> = Vec::new();
    let mut run_case = |id: &str, name: &str, result: Result<(), String>| match result {
        Ok(()) => println!("pilot: {id} {name}: ok"),
        Err(err) => failures.push(format!("{id} {name}: {err}")),
    };

    let runner = CaseRunner {
        repo: &repo,
        aw_exe: &aw_exe,
        ruff_exe: &ruff_exe,
        base: &base,
    };
    let red_line = line_of(&fixtures["red"], "import os");
    let red_result = runner.completed(&oids["red"], &fixtures["red"], Some(red_line), Vec::new());
    run_case("V08", "red", red_result.map(|_| ()));
    run_case(
        "V09",
        "red-missing-ruff",
        runner.missing(&oids["red"], Some(red_line), &stripped_path),
    );

    let completed_cases = [
        CompletedSpec {
            id: "V10",
            name: "green",
            sup_line: None,
            expected_native: Vec::new(),
        },
        CompletedSpec {
            id: "V11",
            name: "stale",
            sup_line: None,
            expected_native: vec![(Some("RUF100"), line_of(&fixtures["stale"], "# noqa"))],
        },
        CompletedSpec {
            id: "V12",
            name: "specific",
            sup_line: None,
            expected_native: Vec::new(),
        },
        CompletedSpec {
            id: "V12",
            name: "unsuppressed",
            sup_line: None,
            expected_native: vec![(
                Some("F401"),
                line_of(&fixtures["unsuppressed"], "import os"),
            )],
        },
    ];
    for spec in completed_cases {
        let result = runner
            .completed(
                &oids[spec.name],
                &fixtures[spec.name],
                spec.sup_line,
                spec.expected_native,
            )
            .map(|_| ());
        run_case(spec.id, spec.name, result);
    }

    Ok(failures)
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn executable_name(tool: &str) -> String {
    if cfg!(windows) {
        format!("{tool}.exe")
    } else {
        tool.to_string()
    }
}

fn path_entries() -> Vec<PathBuf> {
    env::var_os("PATH")
        .map(|value| env::split_paths(&value).collect())
        .unwrap_or_default()
}

/// First `<entry>/<name>` that is a regular file, absolutized.
fn resolve_in(entries: &[PathBuf], name: &str) -> Option<PathBuf> {
    for entry in entries {
        let candidate = entry.join(name);
        if !candidate.is_file() {
            continue;
        }
        if candidate.is_absolute() {
            return Some(candidate);
        }
        if let Ok(absolute) = fs::canonicalize(&candidate) {
            return Some(absolute);
        }
        if let Ok(cwd) = env::current_dir() {
            return Some(cwd.join(&candidate));
        }
        return Some(candidate);
    }
    None
}

/// PATH with every entry containing Ruff removed, Git kept. Fails
/// rather than skipping when the two tools share an entry.
fn stripped_path(entries: &[PathBuf]) -> Result<OsString, String> {
    let ruff_name = executable_name("ruff");
    let filtered: Vec<PathBuf> = entries
        .iter()
        .filter(|entry| !entry.join(&ruff_name).is_file())
        .cloned()
        .collect();
    if resolve_in(&filtered, &ruff_name).is_some() {
        return Err("could not remove Ruff from child PATH".to_string());
    }
    if resolve_in(&filtered, &executable_name("git")).is_none() {
        return Err("cannot remove Ruff from child PATH while keeping Git; \
             provision Ruff in its own directory and rerun"
            .to_string());
    }
    env::join_paths(&filtered).map_err(|err| format!("could not build Ruff-less PATH: {err}"))
}

fn base_command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
    ] {
        cmd.env_remove(name);
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdin(Stdio::null());
    cmd
}

fn output_text(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}{stderr}").trim().to_string();
    combined.chars().take(2000).collect()
}

fn probe_ruff(ruff_exe: &Path) -> Result<(), String> {
    let output = base_command(ruff_exe)
        .arg("--version")
        .output()
        .map_err(|err| {
            format!(
                "could not start pinned Ruff at {}: {err}",
                ruff_exe.display()
            )
        })?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let expected = format!("ruff {RUFF_VERSION}");
    if output.status.code() != Some(0) || text != expected {
        return Err(format!(
            "pinned Ruff probe failed: expected `{expected}`, got exit {:?} `{text}`; \
             install Ruff {RUFF_VERSION} on PATH",
            output.status.code()
        ));
    }
    Ok(())
}

fn build_aw_swe(root: &Path) -> Result<PathBuf, String> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let mut cmd = Command::new(&cargo);
    cmd.args([
        "build",
        "--locked",
        "-p",
        "swe-cli",
        "--bin",
        "aw-swe",
        "--message-format=json",
    ]);
    cmd.current_dir(root);
    cmd.stdin(Stdio::null());
    let output = cmd
        .output()
        .map_err(|err| format!("could not run cargo build for aw-swe: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo build --locked -p swe-cli --bin aw-swe failed (exit {:?}): {}",
            output.status.code(),
            output_text(&output)
        ));
    }
    let mut found: Option<PathBuf> = None;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("reason").and_then(Value::as_str) != Some("compiler-artifact") {
            continue;
        }
        let is_aw = value
            .get("target")
            .and_then(|target| target.get("name"))
            .and_then(Value::as_str)
            == Some("aw-swe");
        if !is_aw {
            continue;
        }
        if let Some(exe) = value.get("executable").and_then(Value::as_str)
            && !exe.is_empty()
        {
            found = Some(PathBuf::from(exe));
        }
    }
    let exe = found.ok_or_else(|| {
        "cargo artifact message for aw-swe contained no executable path".to_string()
    })?;
    if !exe.is_file() {
        return Err(format!(
            "cargo-reported aw-swe executable does not exist: {}",
            exe.display()
        ));
    }
    Ok(exe)
}

fn read_fixtures(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut fixtures = BTreeMap::new();
    for name in FIXTURE_NAMES {
        let path = root.join("fixtures/SUP-001").join(name).join(SAMPLE);
        let bytes = fs::read(&path)
            .map_err(|err| format!("could not read tracked fixture {}: {err}", path.display()))?;
        validate_bytes(&path, &bytes)?;
        fixtures.insert(name.to_string(), bytes);
    }
    Ok(fixtures)
}

fn validate_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(format!(
            "fixture {} must be UTF-8 without BOM",
            path.display()
        ));
    }
    if bytes.contains(&b'\r') {
        return Err(format!(
            "fixture {} must use LF line endings",
            path.display()
        ));
    }
    if std::str::from_utf8(bytes).is_err() {
        return Err(format!("fixture {} is not valid UTF-8", path.display()));
    }
    Ok(())
}

fn fixture_lines(fixtures: &BTreeMap<String, Vec<u8>>, name: &str) -> Vec<String> {
    String::from_utf8_lossy(&fixtures[name])
        .lines()
        .map(str::to_string)
        .collect()
}

fn validate_fixture_shape(fixtures: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    let expected: [(&str, &[&str]); 6] = [
        ("base", &["VALUE = 1"]),
        ("red", &["import os  # noqa", "VALUE = 2"]),
        ("green", &["VALUE = 2"]),
        ("stale", &["VALUE = 2  # noqa: F401"]),
        ("specific", &["import os  # noqa: F401", "VALUE = 2"]),
        ("unsuppressed", &["import os", "VALUE = 2"]),
    ];
    for (name, lines) in expected {
        let actual = fixture_lines(fixtures, name);
        if actual.iter().map(String::as_str).collect::<Vec<_>>() != lines {
            return Err(format!(
                "tracked fixture {name}/sample.py does not match the pilot contract: {actual:?}"
            ));
        }
    }
    Ok(())
}

fn line_of(content: &[u8], needle: &str) -> u64 {
    // Fixture shape was validated, so the needle is always present.
    String::from_utf8_lossy(content)
        .lines()
        .position(|line| line.contains(needle))
        .map(|index| index as u64 + 1)
        .unwrap_or(0)
}

struct ScratchGuard {
    root: PathBuf,
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct GitRepo {
    exe: PathBuf,
    root: PathBuf,
}

impl GitRepo {
    fn run(&self, args: &[&str]) -> Result<Output, String> {
        let mut cmd = base_command(&self.exe);
        cmd.current_dir(&self.root).args(args);
        cmd.output()
            .map_err(|err| format!("git {} could not start: {err}", args.join(" ")))
    }

    fn ok(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let output = self.run(args)?;
        if !output.status.success() {
            return Err(format!(
                "git {} failed (exit {:?}): {}",
                args.join(" "),
                output.status.code(),
                output_text(&output)
            ));
        }
        Ok(output.stdout)
    }

    fn text(&self, args: &[&str]) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.ok(args)?).trim().to_string())
    }

    fn commit_sample(&self, content: &[u8], message: &str) -> Result<String, String> {
        fs::write(self.root.join(SAMPLE), content)
            .map_err(|err| format!("could not write scratch sample.py: {err}"))?;
        self.ok(&["add", "--", SAMPLE])?;
        self.ok(&["commit", "--quiet", "-m", message])?;
        self.text(&["rev-parse", "--verify", "HEAD^{commit}"])
    }
}

struct ScratchRepo {
    _guard: ScratchGuard,
    repo: GitRepo,
    oids: BTreeMap<String, String>,
}

fn build_scratch_repo(
    git_exe: &Path,
    fixtures: &BTreeMap<String, Vec<u8>>,
) -> Result<ScratchRepo, String> {
    let scratch_root = create_scratch_dir()?;
    let guard = ScratchGuard {
        root: scratch_root.clone(),
    };
    let repo_root = scratch_root.join("repo");
    fs::create_dir(&repo_root)
        .map_err(|err| format!("could not create scratch repo dir: {err}"))?;
    let hooks_dir = scratch_root.join("hooks");
    fs::create_dir(&hooks_dir).map_err(|err| format!("could not create hooks dir: {err}"))?;

    // Init inside the repo dir so commits hold sample.py at the root.
    let hooks_str = hooks_dir
        .to_str()
        .ok_or_else(|| "scratch hooks path is not valid UTF-8".to_string())?
        .to_string();
    let init_output = base_command(git_exe)
        .current_dir(&repo_root)
        .args(["init", "--quiet", "--initial-branch=main"])
        .output()
        .map_err(|err| format!("git init could not start: {err}"))?;
    if !init_output.status.success() {
        return Err(format!(
            "git init failed (exit {:?}): {}",
            init_output.status.code(),
            output_text(&init_output)
        ));
    }
    let repo = GitRepo {
        exe: git_exe.to_path_buf(),
        root: repo_root,
    };
    for (key, value) in [
        ("user.name", "Pilot Fixture"),
        ("user.email", "pilot@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", hooks_str.as_str()),
    ] {
        repo.ok(&["config", key, value])?;
    }

    let mut oids: BTreeMap<String, String> = BTreeMap::new();
    let base = repo.commit_sample(&fixtures["base"], "base")?;
    oids.insert("base".to_string(), base.clone());
    let red = repo.commit_sample(&fixtures["red"], "red")?;
    oids.insert("red".to_string(), red.clone());
    let green = repo.commit_sample(&fixtures["green"], "green")?;
    oids.insert("green".to_string(), green.clone());

    for name in ["stale", "specific", "unsuppressed"] {
        repo.ok(&["reset", "--hard", "--quiet", &base])?;
        let oid = repo.commit_sample(&fixtures[name], name)?;
        oids.insert(name.to_string(), oid);
    }

    // Topology and content assertions before any binary is trusted.
    assert_parent(&repo, &oids["red"], &base)?;
    assert_parent(&repo, &oids["green"], &oids["red"])?;
    for name in ["stale", "specific", "unsuppressed"] {
        assert_parent(&repo, &oids[name], &base)?;
    }
    for (name, oid) in &oids {
        let blob = repo.ok(&["show", &format!("{oid}:{SAMPLE}")])?;
        if blob != fixtures[name] {
            return Err(format!(
                "scratch commit for {name} does not contain the tracked fixture bytes"
            ));
        }
    }
    for name in ["red", "green", "stale", "specific", "unsuppressed"] {
        assert_diff_contains(&repo, &base, &oids[name])?;
    }

    Ok(ScratchRepo {
        _guard: guard,
        repo,
        oids,
    })
}

fn create_scratch_dir() -> Result<PathBuf, String> {
    let base = env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let counter = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!(
            "aw-swe-pilot-{}-{counter}-{nanos}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("could not create scratch dir: {err}")),
        }
    }
    Err("could not create a unique scratch directory".to_string())
}

fn assert_parent(repo: &GitRepo, oid: &str, parent: &str) -> Result<(), String> {
    let actual = repo.text(&["rev-parse", "--verify", &format!("{oid}^")])?;
    if actual != parent {
        return Err(format!(
            "commit {oid} parent is {actual}, expected {parent}"
        ));
    }
    Ok(())
}

fn assert_diff_contains(repo: &GitRepo, base: &str, head: &str) -> Result<(), String> {
    let diff = repo.text(&["diff", "--name-only", base, head])?;
    if !diff.lines().any(|line| line.trim() == SAMPLE) {
        return Err(format!("diff {base}..{head} does not contain {SAMPLE}"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NativeDiag {
    code: Option<String>,
    path: String,
    line: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NativeOutcome {
    exit: i32,
    diags: Vec<NativeDiag>,
}

fn normalize_native_path(filename: &str, repo_root: &Path) -> String {
    let path = filename.replace('\\', "/");
    let root = repo_root.to_string_lossy().replace('\\', "/");
    if root.is_empty() {
        return path;
    }
    let prefix = format!("{root}/");
    path.strip_prefix(&prefix)
        .map(str::to_string)
        .unwrap_or(path)
}

fn parse_native(stdout: &[u8], exit: i32, repo_root: &Path) -> Result<NativeOutcome, String> {
    let text = std::str::from_utf8(stdout)
        .map_err(|_| "native Ruff output is not valid UTF-8".to_string())?;
    let value: Value = serde_json::from_str(text)
        .map_err(|err| format!("native Ruff output is not valid JSON: {err}"))?;
    let items = value
        .as_array()
        .ok_or_else(|| "native Ruff output is not a JSON array".to_string())?;
    let mut diags = Vec::with_capacity(items.len());
    for item in items {
        let code = match item.get("code") {
            None | Some(Value::Null) => None,
            Some(Value::String(code)) => Some(code.clone()),
            Some(_) => return Err("native Ruff diagnostic code is not a string".to_string()),
        };
        let filename = item
            .get("filename")
            .and_then(Value::as_str)
            .ok_or_else(|| "native Ruff diagnostic missing filename".to_string())?;
        let row = item
            .get("location")
            .and_then(|loc| loc.get("row"))
            .and_then(Value::as_u64)
            .ok_or_else(|| "native Ruff diagnostic missing location.row".to_string())?;
        diags.push(NativeDiag {
            code,
            path: normalize_native_path(filename, repo_root),
            line: row,
        });
    }
    if exit == 0 && !diags.is_empty() {
        return Err("native Ruff exit 0 with diagnostics is inconsistent".to_string());
    }
    if exit == 1 && diags.is_empty() {
        return Err("native Ruff exit 1 without diagnostics is inconsistent".to_string());
    }
    Ok(NativeOutcome { exit, diags })
}

fn native_oracle(ruff_exe: &Path, repo: &GitRepo, content: &[u8]) -> Result<NativeOutcome, String> {
    fs::write(repo.root.join(SAMPLE), content)
        .map_err(|err| format!("could not write scratch sample.py for native Ruff: {err}"))?;
    let output = base_command(ruff_exe)
        .current_dir(&repo.root)
        .args([
            "check",
            "--isolated",
            "--no-cache",
            "--target-version",
            "py310",
            "--select",
            "F401,RUF100",
            "--output-format",
            "json",
            "--",
            SAMPLE,
        ])
        .output()
        .map_err(|err| format!("direct native Ruff could not start: {err}"))?;
    let exit = output
        .status
        .code()
        .ok_or_else(|| "direct native Ruff was terminated by a signal".to_string())?;
    if exit != 0 && exit != 1 {
        return Err(format!(
            "direct native Ruff exit {exit}: {}",
            output_text(&output)
        ));
    }
    parse_native(&output.stdout, exit, &repo.root)
}

fn run_aw(
    aw_exe: &Path,
    repo: &GitRepo,
    base: &str,
    head: &str,
    path_override: Option<&OsStr>,
) -> Result<(i32, Value), String> {
    let mut cmd = base_command(aw_exe);
    cmd.current_dir(&repo.root)
        .args(["check", "--changed", base, "--head", head, "--json"]);
    if let Some(path) = path_override {
        cmd.env("PATH", path);
    }
    let output = cmd
        .output()
        .map_err(|err| format!("aw-swe could not start: {err}"))?;
    let exit = output
        .status
        .code()
        .ok_or_else(|| "aw-swe was terminated by a signal".to_string())?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|err| {
        format!(
            "aw-swe stdout is not one JSON report ({err}): stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        )
    })?;
    Ok((exit, report))
}

struct CaseRunner<'a> {
    repo: &'a GitRepo,
    aw_exe: &'a Path,
    ruff_exe: &'a Path,
    base: &'a str,
}

impl CaseRunner<'_> {
    fn completed(
        &self,
        head: &str,
        content: &[u8],
        sup_line: Option<u64>,
        expected_native: Vec<(Option<&str>, u64)>,
    ) -> Result<NativeOutcome, String> {
        let native = native_oracle(self.ruff_exe, self.repo, content)?;
        let expected_exit: i32 = if expected_native.is_empty() { 0 } else { 1 };
        if native.exit != expected_exit {
            return Err(format!(
                "direct native Ruff exit {} does not match expected {expected_exit} (diags {:?})",
                native.exit, native.diags
            ));
        }
        let mut actual_native: Vec<(Option<String>, String, u64)> = native
            .diags
            .iter()
            .map(|diag| (diag.code.clone(), diag.path.clone(), diag.line))
            .collect();
        let mut wanted_native: Vec<(Option<String>, String, u64)> = expected_native
            .iter()
            .map(|(code, line)| (code.map(str::to_string), SAMPLE.to_string(), *line))
            .collect();
        actual_native.sort();
        wanted_native.sort();
        if actual_native != wanted_native {
            return Err(format!(
                "direct native Ruff diagnostics {actual_native:?} do not match expected {wanted_native:?}"
            ));
        }
        let (process_exit, report) = run_aw(self.aw_exe, self.repo, self.base, head, None)?;
        validate_completed(&report, process_exit, self.base, head, &native, sup_line)?;
        Ok(native)
    }

    fn missing(
        &self,
        head: &str,
        sup_line: Option<u64>,
        stripped_path: &OsString,
    ) -> Result<(), String> {
        // The stripped child PATH must still run Git; otherwise an
        // aw-swe failure would prove nothing about Ruff.
        let git_probe = {
            let mut cmd = Command::new("git");
            cmd.env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
            cmd.current_dir(&self.repo.root)
                .env("PATH", stripped_path)
                .stdin(Stdio::null())
                .arg("--version")
                .output()
                .map_err(|err| format!("git probe in Ruff-less PATH could not start: {err}"))?
        };
        if !git_probe.status.success() {
            return Err(format!(
                "git is not usable in the Ruff-less child PATH (exit {:?}): {}",
                git_probe.status.code(),
                output_text(&git_probe)
            ));
        }
        let (process_exit, report) = run_aw(
            self.aw_exe,
            self.repo,
            self.base,
            head,
            Some(stripped_path.as_os_str()),
        )?;
        validate_missing(&report, process_exit, self.base, head, sup_line)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FindingLite {
    rule_id: String,
    severity: String,
    path: String,
    line: u64,
}

fn report_run(report: &Value) -> Result<&Value, String> {
    let runs = report
        .get("runs")
        .and_then(Value::as_array)
        .ok_or_else(|| "report missing runs[]".to_string())?;
    let mut ruff_runs = runs
        .iter()
        .filter(|run| run.get("tool").and_then(Value::as_str) == Some("ruff"));
    let run = ruff_runs
        .next()
        .ok_or_else(|| "runs[] has no Ruff run".to_string())?;
    if ruff_runs.next().is_some() {
        return Err("runs[] has more than one Ruff run".to_string());
    }
    if run.get("required").and_then(Value::as_bool) != Some(true) {
        return Err("report run is not required".to_string());
    }
    let expected_rules: Vec<Value> = RUFF_RULES
        .iter()
        .map(|rule| Value::String(rule.to_string()))
        .collect();
    if run.get("rules") != Some(&Value::Array(expected_rules)) {
        return Err(format!(
            "report run rules {:?} do not match pinned rules {RUFF_RULES:?}",
            run.get("rules")
        ));
    }
    let expected_targets = vec![Value::String(SAMPLE.to_string())];
    if run.get("targets") != Some(&Value::Array(expected_targets)) {
        return Err(format!(
            "report run targets {:?} do not include {SAMPLE} as its only target",
            run.get("targets")
        ));
    }
    Ok(run)
}

fn report_findings(report: &Value) -> Result<Vec<FindingLite>, String> {
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or_else(|| "report missing findings[]".to_string())?;
    let mut out = Vec::with_capacity(findings.len());
    for finding in findings {
        let get_str = |key: &str| {
            finding
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("finding missing string {key}"))
        };
        let line = finding
            .get("line")
            .and_then(Value::as_u64)
            .ok_or_else(|| "finding missing numeric line".to_string())?;
        out.push(FindingLite {
            rule_id: get_str("rule_id")?,
            severity: get_str("severity")?,
            path: get_str("path")?,
            line,
        });
    }
    Ok(out)
}

fn check_common(
    report: &Value,
    process_exit: i32,
    base: &str,
    head: &str,
    expected_verdict: i64,
) -> Result<(), String> {
    if report.get("base").and_then(Value::as_str) != Some(base) {
        return Err(format!(
            "report base {:?} does not match resolved base {base}",
            report.get("base")
        ));
    }
    if report.get("head").and_then(Value::as_str) != Some(head) {
        return Err(format!(
            "report head {:?} does not match resolved head {head}",
            report.get("head")
        ));
    }
    let verdict = report
        .get("verdict")
        .and_then(Value::as_i64)
        .ok_or_else(|| "report missing numeric verdict".to_string())?;
    if verdict != expected_verdict {
        return Err(format!(
            "report verdict {verdict} does not match expected verdict {expected_verdict}"
        ));
    }
    if i64::from(process_exit) != verdict {
        return Err(format!(
            "process exit {process_exit} contradicts report verdict {verdict}"
        ));
    }
    Ok(())
}

fn check_sup_findings(findings: &[FindingLite], sup_line: Option<u64>) -> Result<(), String> {
    let sup: Vec<&FindingLite> = findings.iter().filter(|f| f.rule_id == SUP_RULE).collect();
    match sup_line {
        Some(line) => {
            if sup.len() != 1 || sup[0].path != SAMPLE || sup[0].line != line {
                return Err(format!(
                    "expected exactly one {SUP_RULE} finding at {SAMPLE}:{line}, got {sup:?}"
                ));
            }
        }
        None => {
            if !sup.is_empty() {
                return Err(format!("unexpected {SUP_RULE} finding(s): {sup:?}"));
            }
        }
    }
    Ok(())
}

fn validate_completed(
    report: &Value,
    process_exit: i32,
    base: &str,
    head: &str,
    native: &NativeOutcome,
    sup_line: Option<u64>,
) -> Result<(), String> {
    if native.exit != 0 && native.exit != 1 {
        return Err(format!("native oracle exit {} is not 0/1", native.exit));
    }
    let expected_verdict: i64 = if native.exit == 1 || sup_line.is_some() {
        1
    } else {
        0
    };
    check_common(report, process_exit, base, head, expected_verdict)?;
    let run = report_run(report)?;
    if run.get("status").and_then(Value::as_str) != Some("completed") {
        return Err(format!(
            "report run status {:?} is not completed",
            run.get("status")
        ));
    }
    if run.get("version").and_then(Value::as_str) != Some(RUFF_VERSION) {
        return Err(format!(
            "report run version {:?} does not match pinned Ruff {RUFF_VERSION}",
            run.get("version")
        ));
    }
    match run.get("native_exit").and_then(Value::as_i64) {
        Some(value) if value == i64::from(native.exit) => {}
        other => {
            return Err(format!(
                "report native_exit {other:?} does not match direct native Ruff exit {}",
                native.exit
            ));
        }
    }
    if let Some(reason) = run.get("reason")
        && !reason.is_null()
    {
        return Err(format!("completed run carries unexpected reason {reason}"));
    }
    let findings = report_findings(report)?;
    if findings.iter().any(|finding| finding.severity != "error") {
        return Err("report finding severity is not error".to_string());
    }
    check_sup_findings(&findings, sup_line)?;
    let mut actual_native: Vec<(String, String, u64)> = findings
        .iter()
        .filter(|finding| finding.rule_id != SUP_RULE)
        .map(|finding| (finding.rule_id.clone(), finding.path.clone(), finding.line))
        .collect();
    let mut expected_native: Vec<(String, String, u64)> = native
        .diags
        .iter()
        .map(|diag| {
            (
                diag.code.clone().unwrap_or_else(|| "syntax".to_string()),
                diag.path.clone(),
                diag.line,
            )
        })
        .collect();
    actual_native.sort();
    expected_native.sort();
    if actual_native != expected_native {
        return Err(format!(
            "report native findings {actual_native:?} do not match direct Ruff oracle {expected_native:?}"
        ));
    }
    Ok(())
}

fn validate_missing(
    report: &Value,
    process_exit: i32,
    base: &str,
    head: &str,
    sup_line: Option<u64>,
) -> Result<(), String> {
    check_common(report, process_exit, base, head, 2)?;
    let run = report_run(report)?;
    if run.get("status").and_then(Value::as_str) != Some("missing_tool") {
        return Err(format!(
            "report run status {:?} is not missing_tool",
            run.get("status")
        ));
    }
    if let Some(native_exit) = run.get("native_exit")
        && !native_exit.is_null()
    {
        return Err(format!(
            "missing-tool run must not fabricate native_exit, got {native_exit}"
        ));
    }
    if let Some(version) = run.get("version")
        && !version.is_null()
    {
        return Err(format!(
            "missing-tool run must not carry a version, got {version}"
        ));
    }
    let reason = run
        .get("reason")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing-tool run missing reason".to_string())?;
    if !reason.to_ascii_lowercase().contains("ruff") {
        return Err(format!("missing-tool reason does not name Ruff: {reason}"));
    }
    let findings = report_findings(report)?;
    if findings.iter().any(|finding| finding.severity != "error") {
        return Err("report finding severity is not error".to_string());
    }
    check_sup_findings(&findings, sup_line)?;
    if findings.iter().any(|finding| finding.rule_id != SUP_RULE) {
        return Err(format!(
            "missing-tool report has unexpected native findings: {findings:?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BASE: &str = "1111111111111111111111111111111111111111";
    const HEAD: &str = "2222222222222222222222222222222222222222";

    fn completed_run(native_exit: i64) -> Value {
        json!({
            "tool": "ruff",
            "required": true,
            "status": "completed",
            "rules": ["F401", "RUF100"],
            "targets": ["sample.py"],
            "version": RUFF_VERSION,
            "native_exit": native_exit,
        })
    }

    fn missing_run() -> Value {
        json!({
            "tool": "ruff",
            "required": true,
            "status": "missing_tool",
            "rules": ["F401", "RUF100"],
            "targets": ["sample.py"],
            "reason": "pinned Ruff 0.11.13 not found on PATH",
        })
    }

    fn finding(rule: &str, line: u64) -> Value {
        json!({
            "rule_id": rule,
            "severity": "error",
            "path": "sample.py",
            "line": line,
            "column": 12,
            "message": "x",
        })
    }

    fn report(verdict: i64, findings: Value, run: Value) -> Value {
        json!({
            "base": BASE,
            "head": HEAD,
            "verdict": verdict,
            "findings": findings,
            "runs": [run],
        })
    }

    fn native(exit: i32, diags: Vec<(&str, u64)>) -> NativeOutcome {
        NativeOutcome {
            exit,
            diags: diags
                .into_iter()
                .map(|(code, line)| NativeDiag {
                    code: Some(code.to_string()),
                    path: "sample.py".to_string(),
                    line,
                })
                .collect(),
        }
    }

    #[test]
    fn completed_red_and_clean_reports_pass() {
        let red = report(1, json!([finding("SUP-001", 1)]), completed_run(0));
        validate_completed(&red, 1, BASE, HEAD, &native(0, vec![]), Some(1))
            .expect("red report matches native exit 0 plus SUP-001");
        let clean = report(0, json!([]), completed_run(0));
        validate_completed(&clean, 0, BASE, HEAD, &native(0, vec![]), None)
            .expect("clean report passes");
        let stale = report(1, json!([finding("RUF100", 1)]), completed_run(1));
        validate_completed(&stale, 1, BASE, HEAD, &native(1, vec![("RUF100", 1)]), None)
            .expect("stale report matches native RUF100");
    }

    #[test]
    fn missing_tool_report_passes() {
        let report = report(2, json!([finding("SUP-001", 1)]), missing_run());
        validate_missing(&report, 2, BASE, HEAD, Some(1)).expect("missing-tool report passes");
    }

    #[test]
    fn report_without_run_is_rejected() {
        let mut bad = report(0, json!([]), completed_run(0));
        bad["runs"] = json!([]);
        let err = validate_completed(&bad, 0, BASE, HEAD, &native(0, vec![]), None)
            .expect_err("empty runs[] must never pass");
        assert!(err.contains("runs[]"), "{err}");
    }

    #[test]
    fn report_without_target_is_rejected() {
        let mut run = completed_run(0);
        run["targets"] = json!([]);
        let bad = report(0, json!([]), run);
        let err = validate_completed(&bad, 0, BASE, HEAD, &native(0, vec![]), None)
            .expect_err("missing target must be rejected");
        assert!(err.contains("targets"), "{err}");
    }

    #[test]
    fn wrong_version_and_native_exit_are_rejected() {
        let mut run = completed_run(0);
        run["version"] = json!("0.0.0");
        let bad_version = report(0, json!([]), run);
        let err = validate_completed(&bad_version, 0, BASE, HEAD, &native(0, vec![]), None)
            .expect_err("wrong pinned version must be rejected");
        assert!(err.contains("version"), "{err}");

        let bad_exit = report(0, json!([]), completed_run(1));
        let err = validate_completed(&bad_exit, 0, BASE, HEAD, &native(0, vec![]), None)
            .expect_err("native_exit mismatch with the oracle must be rejected");
        assert!(err.contains("native_exit"), "{err}");
    }

    #[test]
    fn verdict_contradicting_process_exit_is_rejected() {
        // Fabricated pass: findings block, but the report claims 0.
        let fabricated = report(0, json!([finding("SUP-001", 1)]), completed_run(0));
        let err = validate_completed(&fabricated, 0, BASE, HEAD, &native(0, vec![]), Some(1))
            .expect_err("fabricated verdict 0 must be rejected");
        assert!(err.contains("verdict"), "{err}");

        // Report verdict disagrees with the actual process exit.
        let mismatch = report(1, json!([finding("SUP-001", 1)]), completed_run(0));
        let err = validate_completed(&mismatch, 0, BASE, HEAD, &native(0, vec![]), Some(1))
            .expect_err("process/verdict mismatch must be rejected");
        assert!(err.contains("contradicts"), "{err}");
    }

    #[test]
    fn missing_tool_shape_negatives_are_rejected() {
        let mut run = missing_run();
        run["native_exit"] = json!(0);
        let fabricated = report(2, json!([finding("SUP-001", 1)]), run);
        let err = validate_missing(&fabricated, 2, BASE, HEAD, Some(1))
            .expect_err("fabricated native_exit must be rejected");
        assert!(err.contains("native_exit"), "{err}");

        let mut run = missing_run();
        run["reason"] = json!("tool unavailable");
        let vague = report(2, json!([finding("SUP-001", 1)]), run);
        let err = validate_missing(&vague, 2, BASE, HEAD, Some(1))
            .expect_err("reason not naming Ruff must be rejected");
        assert!(err.contains("Ruff"), "{err}");

        let no_sup = report(2, json!([]), missing_run());
        let err = validate_missing(&no_sup, 2, BASE, HEAD, Some(1))
            .expect_err("missing SUP-001 on the red import line must be rejected");
        assert!(err.contains("SUP-001"), "{err}");
    }

    #[test]
    fn native_finding_mismatch_is_rejected() {
        let bad = report(1, json!([finding("F401", 1)]), completed_run(1));
        let err = validate_completed(&bad, 1, BASE, HEAD, &native(1, vec![("RUF100", 1)]), None)
            .expect_err("native findings differing from the oracle must be rejected");
        assert!(err.contains("oracle"), "{err}");
    }

    #[test]
    fn parse_native_decodes_diags_and_rejects_inconsistent_exit() {
        let stdout = br#"[{"code":"F401","filename":"sample.py","message":"x","location":{"row":1,"column":8}}]"#;
        let parsed = parse_native(stdout, 1, Path::new("")).expect("valid native JSON parses");
        assert_eq!(parsed.diags.len(), 1);
        assert_eq!(parsed.diags[0].code.as_deref(), Some("F401"));
        assert_eq!(parsed.diags[0].line, 1);
        assert!(
            parse_native(stdout, 0, Path::new("")).is_err(),
            "exit 0 with diagnostics is inconsistent"
        );
        assert!(
            parse_native(b"[]", 1, Path::new("")).is_err(),
            "exit 1 without diagnostics is inconsistent"
        );
        assert!(parse_native(b"not json", 0, Path::new("")).is_err());
        let absolute = br#"[{"code":"RUF100","filename":"C:/tmp/repo/sample.py","location":{"row":1,"column":13}}]"#;
        let normalized = parse_native(absolute, 1, Path::new("C:/tmp/repo"))
            .expect("absolute native path normalizes");
        assert_eq!(normalized.diags[0].path, "sample.py");
    }
}
