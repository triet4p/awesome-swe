//! Scope-registry gate suite.
//!
//! Builds `aw-swe` from this checkout, builds small real Git fixture
//! repositories, and runs the real binary over the scope, doctor,
//! pin, grant, transition, and counter cases. Every case asserts its
//! exit code plus the JSON evidence (findings, runs, diagnostics,
//! replays, counters), not just an exit status.
//!
//! Exit codes: 0 when every assertion matched, 1 when an assertion
//! or evidence mismatched (including a drifted generated docs file),
//! 2 when a case could not be built or run at all (missing Git, a
//! missing or wrong pinned Ruff, a missing wrong-version Ruff for
//! the pin case, a failed build, or a fixture that cannot be
//! committed). A CLI case that exits with its expected code --
//! including expected negative exits 1 and 2 -- never fails the
//! suite by itself.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use swe_adapter::ruff::RUFF_VERSION;

use crate::docs;
use crate::scope_registry_cases;

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Collected assertion outcomes. A failed check is recorded here and
/// reported as suite exit 1; hard infrastructure trouble is returned
/// as `Err` by case builders and reported as exit 2 instead.
#[derive(Default)]
pub(crate) struct Suite {
    pub(crate) failures: Vec<String>,
    checks: usize,
}

impl Suite {
    pub(crate) fn check(&mut self, name: &str, condition: bool, detail: &str) {
        self.checks += 1;
        if condition {
            println!("scope-registry: {name}: ok");
        } else {
            let failure = format!("{name}: {}", truncate(detail, 1200));
            println!("scope-registry: {name}: FAILED");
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
}

/// Services shared by every case: checkout root, built binary, Git,
/// the wrong-version Ruff, and the private scratch directory.
pub(crate) struct Services {
    pub(crate) root: PathBuf,
    pub(crate) aw_exe: PathBuf,
    pub(crate) git_exe: PathBuf,
    pub(crate) wrong_ruff_exe: PathBuf,
    pub(crate) scratch_root: PathBuf,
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

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "scope-registry: ok ({} checks executed and matched)",
                suite.checks
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("scope-registry: FAILED {failure}");
            }
            eprintln!(
                "scope-registry: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks
            );
            1
        }
        Err(err) => {
            eprintln!("scope-registry: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let git_exe = resolve_tool("git")
        .ok_or_else(|| "git not found on PATH; the gate requires Git".to_string())?;
    let pinned_ruff = resolve_tool("ruff")
        .ok_or("pinned Ruff not found on PATH; install the pinned Ruff and put it first on PATH")?;
    probe_version(&pinned_ruff, &format!("ruff {RUFF_VERSION}"))?;
    let wrong_ruff = wrong_version_ruff(&pinned_ruff)?;

    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("scope-registry")?;
    let _guard = ScratchGuard {
        root: scratch_root.clone(),
    };
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;

    let services = Services {
        root: root.clone(),
        aw_exe,
        git_exe,
        wrong_ruff_exe: wrong_ruff.clone(),
        scratch_root: scratch_root.clone(),
    };

    let mut suite = Suite::default();
    check_shipped_catalog(&mut suite, &root, &scratch_root)?;
    scope_registry_cases::scope_cases(&mut suite, &services)?;
    crate::doctor_cases::doctor_cases(&mut suite, &services)?;
    Ok(suite)
}

struct ScratchGuard {
    root: PathBuf,
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn unique_scratch_root(owner: &str) -> Result<PathBuf, String> {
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

// ---------------------------------------------------------------------
// Shipped catalog and generated-docs drift gate.

fn check_shipped_catalog(
    suite: &mut Suite,
    root: &Path,
    scratch_root: &Path,
) -> Result<(), String> {
    let embedded_names: Vec<&str> = swe_registry::embedded_catalog()
        .iter()
        .map(|(name, _)| *name)
        .collect();
    suite.check(
        "catalog-shipped-embedded",
        embedded_names.contains(&"SUP-001.toml") && embedded_names.contains(&"SCP-001.toml"),
        &format!("embedded catalog: {embedded_names:?}"),
    );

    let rules_dir = root.join("rules");
    let mut on_disk: Vec<String> = Vec::new();
    match fs::read_dir(&rules_dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                if entry.path().extension().is_some_and(|ext| ext == "toml") {
                    on_disk.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        Err(err) => suite.failures.push(format!(
            "catalog-shipped-on-disk: could not list {}: {err}",
            rules_dir.display()
        )),
    }
    on_disk.sort();
    suite.check(
        "catalog-shipped-on-disk",
        on_disk.iter().any(|name| name == "SUP-001.toml")
            && on_disk.iter().any(|name| name == "SCP-001.toml"),
        &format!("rules on disk: {on_disk:?}"),
    );

    // Generated docs must byte-match a fresh render of the embedded
    // catalog. Missing or drifted docs are an evidence mismatch (1).
    let rendered = docs::render_catalog()?;
    let target = docs::target_path(root);
    match docs::check_path(&target, &rendered) {
        Ok(true) => suite.check("docs-rules-byte-match", true, ""),
        Ok(false) => suite.check(
            "docs-rules-byte-match",
            false,
            &format!(
                "{} differs from a fresh render; regenerate with `cargo xtask docs rules`",
                target.display()
            ),
        ),
        Err(err) => suite.check("docs-rules-byte-match", false, &err),
    }

    // Drift-injected copy: the check must report drift and leave the
    // file byte-for-byte alone (report, never self-heal).
    let drift_path = scratch_root.join("docs-drift.md");
    let mut drifted = rendered.clone();
    if drifted.is_empty() {
        return Err("rendered catalog is empty".to_string());
    }
    drifted[0] = if drifted[0] == b'#' { b'!' } else { b'#' };
    fs::write(&drift_path, &drifted)
        .map_err(|err| format!("could not write drifted docs copy: {err}"))?;
    let before =
        fs::read(&drift_path).map_err(|err| format!("could not read drifted docs copy: {err}"))?;
    match docs::check_path(&drift_path, &rendered) {
        Ok(drift) => {
            suite.check(
                "docs-drift-reported",
                !drift,
                "drifted copy unexpectedly matched the fresh render",
            );
            let after = fs::read(&drift_path)
                .map_err(|err| format!("could not re-read drifted docs copy: {err}"))?;
            suite.check(
                "docs-drift-not-healed",
                after == before,
                "the drift check modified the file it was checking",
            );
        }
        Err(err) => suite.check("docs-drift-reported", false, &err),
    }
    Ok(())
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
    let mut cmd = base_command(&services.aw_exe);
    cmd.current_dir(cwd).args(args);
    cmd.env("AW_SWE_TEST_WRONG_RUFF", &services.wrong_ruff_exe);
    for (key, value) in env_overrides {
        cmd.env(key, value);
    }
    let output = cmd
        .output()
        .map_err(|err| format!("could not start aw-swe {}: {err}", args.join(" ")))?;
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
        let repo_root = scratch_root.join(name);
        fs::create_dir_all(&repo_root)
            .map_err(|err| format!("could not create {}: {err}", repo_root.display()))?;
        let hooks_dir = scratch_root.join(format!("{name}-hooks"));
        fs::create_dir_all(&hooks_dir)
            .map_err(|err| format!("could not create {}: {err}", hooks_dir.display()))?;
        let init = base_command(git_exe)
            .current_dir(&repo_root)
            .args(["init", "--quiet", "--initial-branch=main"])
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

fn probe_version(exe: &Path, expected: &str) -> Result<(), String> {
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

/// The wrong-version Ruff for the pin case, supplied through the
/// `AW_SWE_TEST_WRONG_RUFF` environment variable. Absent, missing,
/// unprobable, or actually carrying the pinned version is a missing
/// precondition: infrastructure exit 2, never a skip or a green.
fn wrong_version_ruff(pinned_ruff: &Path) -> Result<PathBuf, String> {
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
