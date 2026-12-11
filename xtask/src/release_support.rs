//! Shared harness for the release-check suites: building `aw-swe`,
//! running it and Git in private scratch repositories, and asserting
//! on the JSON evidence its commands return.
//!
//! A failed assertion is recorded on the [`Suite`] and reported as
//! suite exit 1; trouble that prevents a case from being built or
//! run at all (missing Git or Ruff, a failed build, a fixture that
//! cannot be committed, a command that cannot be spawned) is
//! returned as `Err` by the builders here and reported as suite
//! exit 2. A child command that runs and returns JSON with an
//! unexpected exit code or payload is evidence, never
//! infrastructure: the calling case asserts it and a mismatch is
//! exit 1.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use swe_adapter::ruff::RUFF_VERSION;

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Collected assertion outcomes for one suite. A failed check is
/// recorded here and reported as suite exit 1; hard infrastructure
/// trouble is returned as `Err` by case builders instead.
pub(crate) struct Suite {
    pub(crate) label: &'static str,
    pub(crate) failures: Vec<String>,
    checks: usize,
}

impl Suite {
    pub(crate) fn new(label: &'static str) -> Self {
        Self {
            label,
            failures: Vec::new(),
            checks: 0,
        }
    }

    pub(crate) fn check(&mut self, name: &str, condition: bool, detail: &str) {
        self.checks += 1;
        if condition {
            println!("{}: {name}: ok", self.label);
        } else {
            let failure = format!("{name}: {}", truncate(detail, 1200));
            println!("{}: {name}: FAILED", self.label);
            self.failures.push(failure);
        }
    }

    pub(crate) fn expect_exit(&mut self, name: &str, actual: i32, expected: i32, detail: &str) {
        self.check(
            name,
            actual == expected,
            &format!("expected exit {expected}, got {actual}; {detail}"),
        );
    }

    pub(crate) fn checks(&self) -> usize {
        self.checks
    }
}

impl Default for Suite {
    fn default() -> Self {
        Self::new("scope-registry")
    }
}

/// Services shared by every case: checkout root, built binary, Git,
/// the pinned and wrong-version Ruff executables, and the private
/// scratch directory.
pub(crate) struct Services {
    pub(crate) root: PathBuf,
    pub(crate) aw_exe: PathBuf,
    pub(crate) git_exe: PathBuf,
    pub(crate) pinned_ruff_exe: PathBuf,
    pub(crate) wrong_ruff_exe: PathBuf,
    pub(crate) scratch_root: PathBuf,
    /// Pinned Pyright executable validated during the Python floor
    /// suite preflight; `None` for suites that never opt in.
    pub(crate) pyright_exe: Option<PathBuf>,
    /// Runner Python interpreter validated during the Python floor
    /// suite preflight; `None` for suites that never opt in.
    pub(crate) python_exe: Option<PathBuf>,
}

/// External tools resolved and probed once for a suite run. The
/// wrong-version Ruff is counter-proof evidence, not a product
/// input: suites whose cases need it require it during preflight
/// so a missing counter-proof fails closed (exit 2) instead of
/// being treated as a pass or a skip.
pub(crate) struct Tools {
    pub(crate) git_exe: PathBuf,
    pub(crate) pinned_ruff_exe: PathBuf,
    pub(crate) wrong_ruff_exe: Option<PathBuf>,
}

/// Resolve Git and the pinned Ruff from `PATH`, probe the pinned
/// Ruff version, and — when `require_wrong` — also validate the
/// wrong-version Ruff from `AW_SWE_TEST_WRONG_RUFF`. Any failure
/// is infrastructure returned as `Err`.
pub(crate) fn checked_tools(require_wrong: bool) -> Result<Tools, String> {
    let git_exe = resolve_tool("git")
        .ok_or_else(|| "git not found on PATH; the gate requires Git".to_string())?;
    let pinned_ruff_exe = resolve_tool("ruff")
        .ok_or("pinned Ruff not found on PATH; install the pinned Ruff and put it first on PATH")?;
    probe_version(&pinned_ruff_exe, &format!("ruff {RUFF_VERSION}"))?;
    let wrong_ruff_exe = if require_wrong {
        Some(wrong_version_ruff(&pinned_ruff_exe)?)
    } else {
        None
    };
    Ok(Tools {
        git_exe,
        pinned_ruff_exe,
        wrong_ruff_exe,
    })
}

/// Assemble the per-suite `Services` view over shared setup: one
/// checkout root, one built `aw-swe` artifact and one set of tools,
/// with a scratch namespace belonging to a single suite.
pub(crate) fn services_for(
    root: PathBuf,
    aw_exe: PathBuf,
    tools: &Tools,
    wrong_ruff_exe: PathBuf,
    scratch_root: PathBuf,
) -> Services {
    Services {
        root,
        aw_exe,
        git_exe: tools.git_exe.clone(),
        pinned_ruff_exe: tools.pinned_ruff_exe.clone(),
        wrong_ruff_exe,
        scratch_root,
        pyright_exe: None,
        python_exe: None,
    }
}

/// One finished external command.
pub(crate) struct CmdOut {
    pub(crate) exit: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl CmdOut {
    pub(crate) fn combined(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

/// A unique scratch directory under the system temp dir, removed
/// when the guard drops. Creating it is infrastructure: failure is
/// returned as `Err`.
pub(crate) fn unique_scratch_root(owner: &str) -> Result<PathBuf, String> {
    let base = env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let counter = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!(
            "aw-swe-{owner}-{}-{counter}-{nanos}",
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

/// Removes its scratch directory tree on drop.
pub(crate) struct ScratchGuard {
    root: PathBuf,
}

impl ScratchGuard {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

// ---------------------------------------------------------------------
// External commands: the real binary and Git.

/// Run the built `aw-swe` binary. A spawn failure is infrastructure
/// (exit 2 at suite level); any exit code it returns is evidence the
/// calling case asserts. The wrong-version Ruff validated during
/// preflight is propagated to every child through
/// `AW_SWE_TEST_WRONG_RUFF` unless a case overrides it, so the
/// doctor pin replay in each child sees the same real executable
/// without relying on inherited process environment.
pub(crate) fn run_aw(
    services: &Services,
    cwd: &Path,
    args: &[&str],
    env_overrides: &[(&str, OsString)],
) -> Result<CmdOut, String> {
    run_aw_with_stdin(services, cwd, args, env_overrides, None)
}

/// Run the built `aw-swe` binary, optionally feeding `stdin_bytes`
/// to its standard input and closing the pipe after the write.
/// With no bytes the child inherits the null stdin of the shared
/// harness, exactly as [`run_aw`] has always behaved. A spawn or
/// stdin-write failure is infrastructure; any exit code the child
/// returns is evidence for the calling case to assert.
pub(crate) fn run_aw_with_stdin(
    services: &Services,
    cwd: &Path,
    args: &[&str],
    env_overrides: &[(&str, OsString)],
    stdin_bytes: Option<&[u8]>,
) -> Result<CmdOut, String> {
    let mut cmd = base_command(&services.aw_exe);
    cmd.current_dir(cwd).args(args);
    cmd.env("AW_SWE_TEST_WRONG_RUFF", &services.wrong_ruff_exe);
    for (key, value) in env_overrides {
        cmd.env(key, value);
    }
    let output = match stdin_bytes {
        Some(bytes) => {
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|err| format!("could not start aw-swe {}: {err}", args.join(" ")))?;
            if let Some(mut input) = child.stdin.take() {
                input
                    .write_all(bytes)
                    .map_err(|err| format!("could not write aw-swe stdin: {err}"))?;
            }
            child
                .wait_with_output()
                .map_err(|err| format!("could not wait for aw-swe {}: {err}", args.join(" ")))?
        }
        None => cmd
            .output()
            .map_err(|err| format!("could not start aw-swe {}: {err}", args.join(" ")))?,
    };
    Ok(CmdOut {
        exit: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// A scratch Git repository whose commits are the fixture heads.
pub(crate) struct GitRepo {
    exe: PathBuf,
    pub(crate) root: PathBuf,
}

impl GitRepo {
    pub(crate) fn create(git_exe: &Path, scratch_root: &Path, name: &str) -> Result<Self, String> {
        Self::create_internal(git_exe, scratch_root, name, None)
    }

    /// Create a scratch repository with an explicit object format
    /// (`sha1` or `sha256`), so a case can prove full-OID handling
    /// in the format it was handed. Failure is infrastructure.
    pub(crate) fn create_with_object_format(
        git_exe: &Path,
        scratch_root: &Path,
        name: &str,
        object_format: &str,
    ) -> Result<Self, String> {
        Self::create_internal(git_exe, scratch_root, name, Some(object_format))
    }

    fn create_internal(
        git_exe: &Path,
        scratch_root: &Path,
        name: &str,
        object_format: Option<&str>,
    ) -> Result<Self, String> {
        let repo_root = scratch_root.join(name);
        fs::create_dir_all(&repo_root)
            .map_err(|err| format!("could not create {}: {err}", repo_root.display()))?;
        let hooks_dir = scratch_root.join(format!("{name}-hooks"));
        fs::create_dir_all(&hooks_dir)
            .map_err(|err| format!("could not create {}: {err}", hooks_dir.display()))?;
        let mut init_args: Vec<String> = vec![
            "init".to_string(),
            "--quiet".to_string(),
            "--initial-branch=main".to_string(),
        ];
        if let Some(format) = object_format {
            init_args.push(format!("--object-format={format}"));
        }
        let init_refs: Vec<&str> = init_args.iter().map(String::as_str).collect();
        let init = base_command(git_exe)
            .current_dir(&repo_root)
            .args(&init_refs)
            .output()
            .map_err(|err| format!("git init could not start: {err}"))?;
        if !init.status.success() {
            return Err(format!(
                "git init failed (exit {:?}): {}",
                init.status.code(),
                output_text(&init)
            ));
        }
        let repo = GitRepo {
            exe: git_exe.to_path_buf(),
            root: repo_root,
        };
        let hooks = hooks_dir.to_str().ok_or_else(|| {
            format!(
                "scratch hooks path is not valid UTF-8: {}",
                hooks_dir.display()
            )
        })?;
        for (key, value) in [
            ("user.name", "Gate Fixture"),
            ("user.email", "gate@example.invalid"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", hooks),
            ("core.autocrlf", "false"),
        ] {
            repo.ok(&["config", key, value])?;
        }
        Ok(repo)
    }

    fn run(&self, args: &[&str]) -> Result<Output, String> {
        let mut cmd = base_command(&self.exe);
        cmd.current_dir(&self.root).args(args);
        cmd.output()
            .map_err(|err| format!("git {} could not start: {err}", args.join(" ")))
    }

    /// Git must succeed to build a fixture head; failure here is a
    /// fixture build failure (suite exit 2), never an assertion.
    pub(crate) fn ok(&self, args: &[&str]) -> Result<Vec<u8>, String> {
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

    pub(crate) fn text(&self, args: &[&str]) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.ok(args)?).trim().to_string())
    }

    pub(crate) fn write(&self, rel: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
        }
        fs::write(&path, bytes).map_err(|err| format!("could not write {}: {err}", path.display()))
    }

    pub(crate) fn remove(&self, rel: &str) -> Result<(), String> {
        let path = self.root.join(rel);
        if path.is_dir() && !path.is_symlink() {
            fs::remove_dir_all(&path)
        } else if path.exists() || path.is_symlink() {
            fs::remove_file(&path)
        } else {
            return Ok(());
        }
        .map_err(|err| format!("could not remove {}: {err}", path.display()))
    }

    pub(crate) fn commit_all(&self, message: &str) -> Result<String, String> {
        self.ok(&["add", "-A"])?;
        self.ok(&["commit", "--quiet", "-m", message])?;
        self.text(&["rev-parse", "--verify", "HEAD^{commit}"])
    }

    pub(crate) fn reset_hard(&self, oid: &str) -> Result<(), String> {
        self.ok(&["reset", "--hard", "--quiet", oid])?;
        self.ok(&["clean", "-fdq"])?;
        Ok(())
    }
}

// ---------------------------------------------------------------------
// Tools, build, and file helpers.

fn executable_name(tool: &str) -> String {
    if cfg!(windows) {
        format!("{tool}.exe")
    } else {
        tool.to_string()
    }
}

/// First `<entry>/<name>` on PATH that is a regular file.
pub(crate) fn resolve_tool(tool: &str) -> Option<PathBuf> {
    let name = executable_name(tool);
    for entry in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        let candidate = entry.join(&name);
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

pub(crate) fn base_command(program: &Path) -> Command {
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

pub(crate) fn probe_version(exe: &Path, expected: &str) -> Result<(), String> {
    let output = base_command(exe)
        .arg("--version")
        .output()
        .map_err(|err| format!("could not start {}: {err}", exe.display()))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.code() != Some(0) || text != expected {
        return Err(format!(
            "tool at {} reported `{text}` (exit {:?}); expected `{expected}`",
            exe.display(),
            output.status.code()
        ));
    }
    Ok(())
}

/// The wrong-version Ruff for the pin cases, supplied through the
/// `AW_SWE_TEST_WRONG_RUFF` environment variable. Absent, missing,
/// unprobable, or actually carrying the pinned version is a missing
/// precondition: infrastructure exit 2, never a skip or a green.
pub(crate) fn wrong_version_ruff(pinned_ruff: &Path) -> Result<PathBuf, String> {
    let supplied = env::var_os("AW_SWE_TEST_WRONG_RUFF").ok_or_else(|| {
        "AW_SWE_TEST_WRONG_RUFF is not set; the pin case requires a real \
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
    let output = base_command(&exe)
        .arg("--version")
        .output()
        .map_err(|err| format!("could not start {}: {err}", exe.display()))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.code() != Some(0) || !text.starts_with("ruff ") {
        return Err(format!(
            "wrong-version Ruff probe failed at {}: exit {:?} `{text}`",
            exe.display(),
            output.status.code()
        ));
    }
    if text == format!("ruff {RUFF_VERSION}") {
        return Err(format!(
            "AW_SWE_TEST_WRONG_RUFF ({}) is version {RUFF_VERSION} itself; \
             the pin case needs a different version",
            exe.display()
        ));
    }
    if exe == pinned_ruff {
        return Err("AW_SWE_TEST_WRONG_RUFF resolves to the pinned Ruff on PATH".to_string());
    }
    Ok(exe)
}

/// Build `aw-swe` from this checkout and locate the artifact the
/// compiler reports. A failed build is infrastructure (exit 2).
pub(crate) fn build_aw_swe(root: &Path) -> Result<PathBuf, String> {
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
            .and_then(|t| t.get("name"))
            .and_then(Value::as_str)
            == Some("aw-swe");
        if is_aw
            && let Some(exe) = value.get("executable").and_then(Value::as_str)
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

pub(crate) fn output_text(output: &Output) -> String {
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    combined.trim().chars().take(2000).collect()
}

/// Read a tracked text fixture as LF UTF-8 without a BOM. A
/// checkout that converted line endings gets CRLF normalized back
/// to LF, matching the `text eol=lf` pinning for fixtures; a bare
/// CR or a malformed fixture is reported by the caller as evidence.
pub(crate) fn read_tracked(root: &Path, rel: &str) -> Result<Vec<u8>, String> {
    let path = root.join(rel);
    let bytes =
        fs::read(&path).map_err(|err| format!("could not read tracked file {rel}: {err}"))?;
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(format!("tracked file {rel} has a UTF-8 BOM"));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| format!("tracked file {rel} is not valid UTF-8"))?;
    let normalized = text.replace("\r\n", "\n");
    if normalized.contains('\r') {
        return Err(format!("tracked file {rel} contains bare CR characters"));
    }
    Ok(normalized.into_bytes())
}

/// Recursively copy a directory tree of regular files.
pub(crate) fn copy_tree(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|err| format!("could not create {}: {err}", dst.display()))?;
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            fs::read_dir(&dir).map_err(|err| format!("could not list {}: {err}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("could not read an entry: {err}"))?;
            let from = entry.path();
            let rel = from
                .strip_prefix(src)
                .map_err(|_| format!("entry {} escapes {}", from.display(), src.display()))?;
            let to = dst.join(rel);
            let kind = entry
                .file_type()
                .map_err(|err| format!("could not stat {}: {err}", from.display()))?;
            if kind.is_dir() {
                fs::create_dir_all(&to)
                    .map_err(|err| format!("could not create {}: {err}", to.display()))?;
                stack.push(from);
            } else if kind.is_file() {
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
                }
                fs::copy(&from, &to).map_err(|err| {
                    format!(
                        "could not copy {} to {}: {err}",
                        from.display(),
                        to.display()
                    )
                })?;
            } else {
                return Err(format!(
                    "unsupported non-file entry in fixture tree: {}",
                    from.display()
                ));
            }
        }
    }
    Ok(())
}

/// Snapshot every `*.toml` under a rules directory, for the
/// catalog-immutability assertions.
pub(crate) fn snapshot_rules(rules_dir: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut snapshot = BTreeMap::new();
    let entries = fs::read_dir(rules_dir)
        .map_err(|err| format!("could not list {}: {err}", rules_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("could not read an entry: {err}"))?;
        if entry.path().extension().is_some_and(|ext| ext == "toml") {
            let name = entry.file_name().to_string_lossy().into_owned();
            let bytes = fs::read(entry.path())
                .map_err(|err| format!("could not read {}: {err}", entry.path().display()))?;
            snapshot.insert(name, bytes);
        }
    }
    Ok(snapshot)
}

/// Truncate a detail string for one-line failure reports.
pub(crate) fn truncate(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c == '\n' { ' ' } else { c })
        .collect();
    if flat.chars().count() <= max {
        flat
    } else {
        let kept: String = flat.chars().take(max).collect();
        format!("{kept}...")
    }
}

/// Parse a command's stdout as JSON. Failure is an evidence
/// mismatch recorded by the caller, never infrastructure.
pub(crate) fn parse_json(suite: &mut Suite, name: &str, stdout: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(stdout) {
        Ok(value) => Some(value),
        Err(err) => {
            suite.check(
                &format!("{name}-json"),
                false,
                &format!("stdout is not JSON ({err}): {stdout}"),
            );
            None
        }
    }
}

// ---------------------------------------------------------------------
// JSON evidence helpers shared by the suites.

pub(crate) fn finding_kinds(report: &Value) -> BTreeSet<(String, String)> {
    let mut kinds = BTreeSet::new();
    if let Some(findings) = report.get("findings").and_then(Value::as_array) {
        for finding in findings {
            let path = finding
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let message = finding
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let kind = message.split(':').next().unwrap_or_default().to_string();
            kinds.insert((path, kind));
        }
    }
    kinds
}

pub(crate) fn has_finding(report: &Value, path: &str, kind: &str) -> bool {
    finding_kinds(report).contains(&(path.to_string(), kind.to_string()))
}

pub(crate) fn findings_by_rule<'a>(report: &'a Value, rule: &str) -> Vec<&'a Value> {
    report
        .get("findings")
        .and_then(Value::as_array)
        .map(|findings| {
            findings
                .iter()
                .filter(|f| f.get("rule_id").and_then(Value::as_str) == Some(rule))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn all_findings_rule(report: &Value, rule: &str) -> bool {
    report
        .get("findings")
        .and_then(Value::as_array)
        .is_some_and(|findings| {
            !findings.is_empty()
                && findings
                    .iter()
                    .all(|f| f.get("rule_id").and_then(Value::as_str) == Some(rule))
        })
}

pub(crate) fn run_by_tool<'a>(report: &'a Value, tool: &str) -> Option<&'a Value> {
    report
        .get("runs")
        .and_then(Value::as_array)
        .and_then(|runs| {
            runs.iter()
                .find(|run| run.get("tool").and_then(Value::as_str) == Some(tool))
        })
}

pub(crate) fn run_status(report: &Value, tool: &str) -> Option<String> {
    run_by_tool(report, tool)
        .and_then(|run| run.get("status"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub(crate) fn counter_row<'a>(report: &'a Value, rule: &str) -> Option<&'a Value> {
    report
        .get("counters")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("rule_id").and_then(Value::as_str) == Some(rule))
        })
}

pub(crate) fn counter_triple(report: &Value, rule: &str) -> Option<(u64, u64, u64)> {
    let row = counter_row(report, rule)?;
    Some((
        row.get("applicable")?.as_u64()?,
        row.get("executed")?.as_u64()?,
        row.get("fired")?.as_u64()?,
    ))
}

pub(crate) fn dispositions_absent(report: &Value, rule: &str) -> bool {
    counter_row(report, rule).is_some_and(|row| {
        ["suppressed", "fixed", "false_pos", "baseline"]
            .iter()
            .all(|key| row.get(*key).is_none())
    })
}

pub(crate) fn reason_contains(report: &Value, needle: &str) -> bool {
    report
        .get("reason")
        .and_then(Value::as_str)
        .is_some_and(|reason| reason.contains(needle))
}

pub(crate) fn diag_codes(outcome: &Value) -> BTreeSet<String> {
    outcome
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(|diags| {
            diags
                .iter()
                .filter_map(|d| d.get("code"))
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn has_error_diag(outcome: &Value) -> bool {
    outcome
        .get("diagnostics")
        .and_then(Value::as_array)
        .is_some_and(|diags| {
            diags
                .iter()
                .any(|d| d.get("severity").and_then(Value::as_str) == Some("error"))
        })
}

pub(crate) fn replay_pattern(outcome: &Value, rule: &str) -> Option<(bool, bool, bool, bool)> {
    outcome
        .get("replays")
        .and_then(Value::as_array)
        .and_then(|replays| {
            replays
                .iter()
                .find(|r| r.get("rule_id").and_then(Value::as_str) == Some(rule))
        })
        .map(|r| {
            (
                r.get("red_complete")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                r.get("red_fired").and_then(Value::as_bool).unwrap_or(false),
                r.get("green_complete")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                r.get("green_fired")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )
        })
}

pub(crate) fn expect_counter(
    suite: &mut Suite,
    name: &str,
    report: &Value,
    rule: &str,
    expected: (u64, u64, u64),
) {
    let actual = counter_triple(report, rule);
    suite.check(
        name,
        actual == Some(expected) && dispositions_absent(report, rule),
        &format!(
            "expected {rule} counters applicable/executed/fired = {expected:?} with no \
             disposition keys; got {actual:?} from {}",
            report.get("counters").cloned().unwrap_or(Value::Null)
        ),
    );
}
