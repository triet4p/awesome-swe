//! Minimum-version Ruff probing, invocation, and JSON decoding.
//!
//! The executable is resolved once from `PATH`, probed, and run by
//! that same absolute path. A run is only [`RuffRunStatus::Completed`]
//! after a successful spawn, a native exit of 0 or 1, and a valid JSON
//! payload consistent with that exit. Probing alone never completes a
//! run, and this module never decides the caller's process exit.

use std::env;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// The Ruff version lock shipped with the product. [`RUFF_VERSION`] is
/// read from it, so checks and tooling share this one minimum
/// version: any newer Ruff satisfies it, an older one does not.
const RUFF_LOCK: &str = include_str!("../../../tools/ruff.lock");

/// The version token quoted in [`RUFF_LOCK`].
const fn lock_version(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() && bytes[start] != b'"' {
        start += 1;
    }
    let mut end = start + 1;
    while end < bytes.len() && bytes[end] != b'"' {
        end += 1;
    }
    let (_, rest) = bytes.split_at(start + 1);
    let (token, _) = rest.split_at(end - start - 1);
    match std::str::from_utf8(token) {
        Ok(version) => version,
        Err(_) => panic!("tools/ruff.lock version token is not UTF-8"),
    }
}

/// The single minimum Ruff version, read from `tools/ruff.lock`.
/// Probe output must be at least this version (`>=`); a newer Ruff
/// on `PATH` is accepted and reported as observed.
pub const RUFF_VERSION: &str = lock_version(RUFF_LOCK);

/// Whether `observed` satisfies the minimum version `minimum`
/// (`observed >= minimum`), comparing dotted numeric components
/// left to right with missing components read as zero. A
/// component keeps its leading digits, so `13rc1` reads as `13`.
/// When either side has a component without leading digits, only
/// an exact string match satisfies.
pub fn version_at_least(observed: &str, minimum: &str) -> bool {
    fn parse(text: &str) -> Option<Vec<u64>> {
        let text = text.trim().strip_prefix('v').unwrap_or(text.trim());
        if text.is_empty() {
            return None;
        }
        text.split('.')
            .map(|part| {
                let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
                if digits.is_empty() {
                    None
                } else {
                    digits.parse().ok()
                }
            })
            .collect()
    }
    match (parse(observed), parse(minimum)) {
        (Some(observed_parts), Some(minimum_parts)) => {
            let len = observed_parts.len().max(minimum_parts.len());
            for i in 0..len {
                let observed_part = observed_parts.get(i).copied().unwrap_or(0);
                let minimum_part = minimum_parts.get(i).copied().unwrap_or(0);
                match observed_part.cmp(&minimum_part) {
                    std::cmp::Ordering::Less => return false,
                    std::cmp::Ordering::Greater => return true,
                    std::cmp::Ordering::Equal => {}
                }
            }
            true
        }
        _ => observed == minimum,
    }
}

/// The version token quoted in a Ruff pin lock text, or `None` when
/// no non-empty, whitespace-free token is quoted. This is the runtime
/// counterpart of [`lock_version`] for lock text read from a tree
/// rather than embedded at build time; it never panics on bad input.
pub fn version_from_lock(text: &str) -> Option<String> {
    let start = text.find('"')?;
    let rest = &text[start + 1..];
    let token = &rest[..rest.find('"')?];
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(token.to_string())
}
/// Rules selected on every native run.
pub const RUFF_RULES: [&str; 2] = ["F401", "RUF100"];

const SELECT_ARG: &str = "F401,RUF100";
pub(crate) const TARGET_VERSION_ARG: &str = "py310";

/// Outcome of one required Ruff run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuffRunStatus {
    /// Spawn ok, native exit 0/1, JSON valid and consistent.
    Completed,
    /// No executable on `PATH`, or it vanished before probing.
    MissingTool,
    /// `--version` failed or reported a version below the minimum.
    VersionMismatch,
    /// Minimum-satisfying tool probed, but check spawn/exit/payload failed.
    Failed,
}

impl RuffRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::MissingTool => "missing_tool",
            Self::VersionMismatch => "version_mismatch",
            Self::Failed => "failed",
        }
    }
}

/// One diagnostic decoded from Ruff JSON. `code` is `None` exactly for
/// diagnostics Ruff emits without a rule code, such as syntax errors;
/// those are still native diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuffDiagnostic {
    pub code: Option<String>,
    /// Repository-relative path with `/` separators.
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl RuffDiagnostic {
    pub fn is_syntax_error(&self) -> bool {
        self.code.is_none()
    }
}

/// Result of one Ruff run. `diagnostics` is populated only when the
/// status is [`RuffRunStatus::Completed`]; other statuses carry
/// `reason`. `version` is the version the executable actually
/// reported (`>=` the expected minimum) on success, and the
/// observed below-minimum version on a mismatch when one could be read.
/// `native_exit` is present only when the check process exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuffRun {
    pub status: RuffRunStatus,
    pub version: Option<String>,
    pub native_exit: Option<i32>,
    /// Repository-relative target paths with `/` separators.
    pub targets: Vec<String>,
    pub diagnostics: Vec<RuffDiagnostic>,
    pub reason: Option<String>,
}

impl RuffRun {
    pub fn is_completed(&self) -> bool {
        self.status == RuffRunStatus::Completed
    }
}

fn make_run(
    status: RuffRunStatus,
    version: Option<String>,
    native_exit: Option<i32>,
    targets: Vec<String>,
    diagnostics: Vec<RuffDiagnostic>,
    reason: Option<String>,
) -> RuffRun {
    RuffRun {
        status,
        version,
        native_exit,
        targets,
        diagnostics,
        reason,
    }
}
/// Run Ruff over `targets` (relative to `snapshot_root`) against the
/// embedded minimum version. The first `PATH` candidate is probed
/// once and that same absolute path runs the check; a below-minimum
/// version is never skipped for another candidate. Argv goes
/// directly to the executable, never a shell.
pub fn run(snapshot_root: &Path, targets: &[PathBuf]) -> RuffRun {
    let entries: Vec<PathBuf> = env::var_os("PATH")
        .map(|value| env::split_paths(&value).collect())
        .unwrap_or_default();
    run_with_path_entries(&entries, snapshot_root, targets)
}

/// [`run`] over an explicit list of `PATH` entries instead of the
/// process `PATH`, against the embedded minimum version. Resolution,
/// probing, and execution are identical; the caller's process
/// environment is never mutated. Replay uses this entry point so a
/// red side can place a below-minimum Ruff first while a satisfying
/// Ruff remains later in the same list.
pub fn run_with_path_entries(
    entries: &[PathBuf],
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> RuffRun {
    run_core(entries, RUFF_VERSION, snapshot_root, targets)
}

/// [`run`] against a caller-supplied minimum version instead of
/// the embedded minimum, resolved from the process `PATH`.
pub fn run_with_expected_version(
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> RuffRun {
    let entries: Vec<PathBuf> = env::var_os("PATH")
        .map(|value| env::split_paths(&value).collect())
        .unwrap_or_default();
    run_core(&entries, expected_version, snapshot_root, targets)
}

/// [`run_with_path_entries`] against a caller-supplied minimum
/// version instead of the embedded minimum.
pub fn run_with_path_entries_and_expected_version(
    entries: &[PathBuf],
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> RuffRun {
    run_core(entries, expected_version, snapshot_root, targets)
}

fn run_core(
    entries: &[PathBuf],
    expected_version: &str,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> RuffRun {
    let target_strings = match validate_targets(targets) {
        Ok(strings) => strings,
        Err(reason) => return failed(RuffRunStatus::Failed, None, Vec::new(), reason),
    };
    if expected_version.trim().is_empty() {
        return failed(
            RuffRunStatus::Failed,
            None,
            target_strings,
            "expected Ruff version is empty; a Ruff run needs a minimum \
             version to probe against"
                .to_string(),
        );
    }
    let Some(executable) = resolve_in(entries) else {
        return failed(
            RuffRunStatus::MissingTool,
            None,
            target_strings,
            format!(
                "Ruff >= {expected_version} not found on PATH ({}); install it",
                executable_name()
            ),
        );
    };
    match probe_executable(&executable, expected_version) {
        Err(f) => failed(f.status, f.observed_version, target_strings, f.reason),
        Ok(version) => execute_check(&executable, version, snapshot_root, targets, target_strings),
    }
}

fn failed(
    status: RuffRunStatus,
    version: Option<String>,
    targets: Vec<String>,
    reason: String,
) -> RuffRun {
    make_run(status, version, None, targets, Vec::new(), Some(reason))
}

pub(crate) fn executable_name() -> &'static str {
    if cfg!(windows) { "ruff.exe" } else { "ruff" }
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

#[derive(Debug)]
pub struct ProbeFailure {
    pub status: RuffRunStatus,
    pub observed_version: Option<String>,
    pub reason: String,
}

pub(crate) fn probe_executable(
    executable: &Path,
    expected_version: &str,
) -> Result<String, ProbeFailure> {
    let fail = |status, reason| ProbeFailure {
        status,
        observed_version: None,
        reason,
    };
    let output = match Command::new(executable)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
    {
        Ok(output) => output,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(fail(
                RuffRunStatus::MissingTool,
                format!(
                    "Ruff {} could not be started: {err}; install Ruff >= {expected_version}",
                    executable.display()
                ),
            ));
        }
        Err(err) => {
            return Err(fail(
                RuffRunStatus::Failed,
                format!(
                    "could not start Ruff probe at {}: {err}",
                    executable.display()
                ),
            ));
        }
    };
    classify_probe_output(
        expected_version,
        output.status.code(),
        &output.stdout,
        &output.stderr,
    )
}

/// Success requires exit 0 and a version token at least the
/// expected minimum (`>=`); the observed version is returned.
pub fn classify_probe_output(
    expected_version: &str,
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<String, ProbeFailure> {
    let text = String::from_utf8_lossy(stdout);
    let observed = parse_version_output(&text);
    let fail = |reason| ProbeFailure {
        status: RuffRunStatus::VersionMismatch,
        observed_version: observed.clone(),
        reason,
    };
    if exit_code != Some(0) {
        return Err(fail(format!(
            "Ruff --version did not succeed (exit {exit_code:?}); expected \
             minimum version {expected_version}; stdout: {}; stderr: {}",
            snippet(&text),
            snippet(&String::from_utf8_lossy(stderr))
        )));
    }
    match observed.as_deref() {
        Some(version) if version_at_least(version, expected_version) => Ok(version.to_string()),
        Some(version) => Err(fail(format!(
            "Ruff version {version} on PATH is below the minimum required \
             version {expected_version}; install Ruff >= {expected_version}"
        ))),
        None => Err(fail(format!(
            "could not read a Ruff version from --version output; expected \
             minimum version {expected_version}; stdout: {}; stderr: {}",
            snippet(&text),
            snippet(&String::from_utf8_lossy(stderr))
        ))),
    }
}

fn parse_version_output(text: &str) -> Option<String> {
    let mut tokens = text.lines().next()?.split_whitespace();
    if tokens.next()? != "ruff" {
        return None;
    }
    tokens.next().map(ToString::to_string)
}

pub(crate) fn execute_check(
    executable: &Path,
    version: String,
    snapshot_root: &Path,
    targets: &[PathBuf],
    target_strings: Vec<String>,
) -> RuffRun {
    let root = absolutize(snapshot_root);
    let argv_paths: Vec<PathBuf> = targets.iter().map(|target| root.join(target)).collect();
    let spawned = Command::new(executable)
        .args([
            "check",
            "--isolated",
            "--no-cache",
            "--target-version",
            TARGET_VERSION_ARG,
            "--select",
            SELECT_ARG,
            "--output-format",
            "json",
            "--",
        ])
        .args(&argv_paths)
        .stdin(Stdio::null())
        .output();
    match spawned {
        Ok(output) => evaluate_check_output(
            output.status.code(),
            &output.stdout,
            &output.stderr,
            &root,
            &target_strings,
            version,
        ),
        Err(err) => make_run(
            RuffRunStatus::Failed,
            Some(version),
            None,
            target_strings,
            Vec::new(),
            Some(format!("could not start Ruff check: {err}")),
        ),
    }
}

/// Decide a run's status from one finished check process. Pure, so
/// exit/payload agreement is testable without spawning anything.
fn evaluate_check_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
    snapshot_root: &Path,
    target_strings: &[String],
    version: String,
) -> RuffRun {
    let make = |status, native_exit, diagnostics, reason| {
        make_run(
            status,
            Some(version.clone()),
            native_exit,
            target_strings.to_vec(),
            diagnostics,
            reason,
        )
    };
    let err_text = snippet(&String::from_utf8_lossy(stderr));
    let failed =
        |native_exit, reason| make(RuffRunStatus::Failed, native_exit, Vec::new(), Some(reason));
    match exit_code {
        Some(0) | Some(1) => match parse_diagnostics(stdout, snapshot_root) {
            Err(message) => failed(
                exit_code,
                format!(
                    "Ruff exit {exit_code:?} with invalid JSON payload: {message}; stderr: {err_text}"
                ),
            ),
            Ok(diagnostics) if (exit_code == Some(0)) == diagnostics.is_empty() => {
                make(RuffRunStatus::Completed, exit_code, diagnostics, None)
            }
            Ok(diagnostics) => failed(
                exit_code,
                format!(
                    "Ruff exit {exit_code:?} inconsistent with {} diagnostic(s)",
                    diagnostics.len()
                ),
            ),
        },
        Some(other) => failed(
            Some(other),
            format!("Ruff check unexpected exit {other}; expected 0 or 1; stderr: {err_text}"),
        ),
        None => failed(
            None,
            format!("Ruff check gave no exit code; stderr: {err_text}"),
        ),
    }
}

/// Targets must be normalized paths relative to the snapshot root.
pub(crate) fn validate_targets(targets: &[PathBuf]) -> Result<Vec<String>, String> {
    if targets.is_empty() {
        return Err("no snapshot targets supplied for the Ruff run".to_string());
    }
    targets
        .iter()
        .map(|target| {
            path_to_repo_string(target).ok_or_else(|| {
                format!(
                    "snapshot target '{}' is not a normalized relative path",
                    target.display()
                )
            })
        })
        .collect()
}

pub(crate) fn path_to_repo_string(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?),
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

pub(crate) fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

pub(crate) fn snippet(text: &str) -> String {
    const LIMIT: usize = 300;
    let trimmed = text.trim();
    if trimmed.chars().count() <= LIMIT {
        trimmed.to_string()
    } else {
        format!("{}...", trimmed.chars().take(LIMIT).collect::<String>())
    }
}

/// Express a Ruff-reported filename relative to the snapshot root.
/// Absolute paths outside the root are rejected, never guessed.
pub(crate) fn normalize_snapshot_path(filename: &str, snapshot_root: &Path) -> Option<String> {
    let root = absolutize(snapshot_root);
    let normalized = filename.replace('\\', "/");
    let root_text = root.to_string_lossy().replace('\\', "/");
    let root_trimmed = root_text.trim_end_matches('/');
    if !root_trimmed.is_empty()
        && normalized.len() > root_trimmed.len()
        && normalized.is_char_boundary(root_trimmed.len())
        && normalized[..root_trimmed.len()].eq_ignore_ascii_case(root_trimmed)
        && normalized[root_trimmed.len()..].starts_with('/')
    {
        return path_to_repo_string(Path::new(&normalized[root_trimmed.len() + 1..]));
    }
    let raw = Path::new(filename);
    if let Ok(relative) = raw
        .strip_prefix(&root)
        .or_else(|_| raw.strip_prefix(snapshot_root))
    {
        return path_to_repo_string(relative);
    }
    if let Ok(file) = fs::canonicalize(raw)
        && let Ok(root) = fs::canonicalize(&root)
        && let Ok(relative) = file.strip_prefix(&root)
    {
        return path_to_repo_string(relative);
    }
    if !raw.is_absolute() {
        return path_to_repo_string(raw);
    }
    None
}

// ---------------------------------------------------------------------
// Streaming JSON reader for Ruff's diagnostic array (std only).
// Unknown fields are skipped; required fields are type-checked.
// ---------------------------------------------------------------------

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Result<u8, String> {
        self.bytes
            .get(self.pos)
            .copied()
            .ok_or_else(|| "unexpected end of JSON".to_string())
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.peek()? == byte {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", byte as char, self.pos))
        }
    }

    /// After a value: consume ',' (more follow) or the closing byte.
    fn next_or_done(&mut self, close: u8) -> Result<bool, String> {
        self.skip_ws();
        match self.peek()? {
            b',' => {
                self.pos += 1;
                self.skip_ws();
                Ok(true)
            }
            byte if byte == close => {
                self.pos += 1;
                Ok(false)
            }
            byte => Err(format!(
                "expected ',' or '{}' at byte {}, found '{}'",
                close as char, self.pos, byte as char
            )),
        }
    }

    fn literal(&mut self, text: &str) -> Result<(), String> {
        if self.bytes[self.pos..].starts_with(text.as_bytes()) {
            self.pos += text.len();
            Ok(())
        } else {
            Err(format!("invalid literal at byte {}", self.pos))
        }
    }

    fn number_raw(&mut self) -> Result<String, String> {
        let start = self.pos;
        while self.pos < self.bytes.len()
            && matches!(
                self.bytes[self.pos],
                b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
            )
        {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(format!("expected a number at byte {start}"));
        }
        Ok(String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned())
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            match self.peek()? {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    self.escape(&mut out)?;
                }
                0x00..=0x1F => {
                    return Err(format!("control character in string at byte {}", self.pos));
                }
                _ => {
                    let rest = std::str::from_utf8(&self.bytes[self.pos..])
                        .map_err(|_| "invalid UTF-8 in string".to_string())?;
                    let ch = rest
                        .chars()
                        .next()
                        .ok_or_else(|| "unexpected end of string".to_string())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<(), String> {
        let byte = self.peek()?;
        self.pos += 1;
        match byte {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{0008}'),
            b'f' => out.push('\u{000C}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let first = self.hex4()?;
                if (0xD800..0xDC00).contains(&first) {
                    if !self.bytes[self.pos..].starts_with(b"\\u") {
                        return Err("unpaired high surrogate in string escape".to_string());
                    }
                    self.pos += 2;
                    let second = self.hex4()?;
                    if !(0xDC00..0xE000).contains(&second) {
                        return Err("invalid low surrogate in string escape".to_string());
                    }
                    let combined = 0x1_0000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                    out.push(char::from_u32(combined).ok_or("invalid surrogate pair")?);
                } else if (0xDC00..0xE000).contains(&first) {
                    return Err("unpaired low surrogate in string escape".to_string());
                } else {
                    out.push(char::from_u32(first).ok_or("invalid \\u escape in string")?);
                }
            }
            _ => return Err(format!("invalid escape at byte {}", self.pos - 1)),
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut value: u32 = 0;
        for _ in 0..4 {
            let digit = (self.peek()? as char)
                .to_digit(16)
                .ok_or_else(|| format!("invalid hex digit at byte {}", self.pos))?;
            value = value * 16 + digit;
            self.pos += 1;
        }
        Ok(value)
    }

    fn skip_value(&mut self, depth: usize) -> Result<(), String> {
        const MAX_DEPTH: usize = 100;
        if depth > MAX_DEPTH {
            return Err("JSON nesting is too deep".to_string());
        }
        self.skip_ws();
        match self.peek()? {
            b'"' => {
                self.string()?;
            }
            b'{' | b'[' => {
                let close = if self.peek()? == b'{' { b'}' } else { b']' };
                let object = close == b'}';
                self.pos += 1;
                self.skip_ws();
                if self.peek()? == close {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    if object {
                        self.skip_ws();
                        self.string()?;
                        self.skip_ws();
                        self.expect(b':')?;
                    }
                    self.skip_value(depth + 1)?;
                    if !self.next_or_done(close)? {
                        return Ok(());
                    }
                }
            }
            b't' => self.literal("true")?,
            b'f' => self.literal("false")?,
            b'n' => self.literal("null")?,
            _ => {
                self.number_raw()?;
            }
        }
        Ok(())
    }

    fn positive_int(&mut self, field: &str) -> Result<u32, String> {
        let raw = self
            .number_raw()
            .map_err(|_| format!("'{field}' is not a number"))?;
        let value: i64 = raw
            .parse()
            .map_err(|_| format!("'{field}' is not an integer: {raw}"))?;
        u32::try_from(value)
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| format!("'{field}' is not positive: {raw}"))
    }

    fn location(&mut self) -> Result<(u32, u32), String> {
        self.skip_ws();
        self.expect(b'{')?;
        let (mut row, mut column) = (None, None);
        self.skip_ws();
        if self.peek()? != b'}' {
            loop {
                self.skip_ws();
                let key = self.string()?;
                self.skip_ws();
                self.expect(b':')?;
                self.skip_ws();
                match key.as_str() {
                    "row" => row = Some(self.positive_int("location.row")?),
                    "column" => column = Some(self.positive_int("location.column")?),
                    _ => self.skip_value(0)?,
                }
                if !self.next_or_done(b'}')? {
                    break;
                }
            }
        } else {
            self.pos += 1;
        }
        match (row, column) {
            (Some(row), Some(column)) => Ok((row, column)),
            _ => Err("diagnostic location is missing 'row' or 'column'".to_string()),
        }
    }
}

fn parse_diagnostics(stdout: &[u8], snapshot_root: &Path) -> Result<Vec<RuffDiagnostic>, String> {
    let text =
        std::str::from_utf8(stdout).map_err(|err| format!("stdout is not valid UTF-8: {err}"))?;
    let mut cursor = Cursor::new(text);
    let mut diagnostics = Vec::new();
    cursor.skip_ws();
    cursor.expect(b'[')?;
    cursor.skip_ws();
    if cursor.peek()? != b']' {
        loop {
            diagnostics.push(parse_one_diagnostic(&mut cursor, snapshot_root)?);
            if !cursor.next_or_done(b']')? {
                break;
            }
        }
    } else {
        cursor.pos += 1;
    }
    cursor.skip_ws();
    if cursor.pos != cursor.bytes.len() {
        return Err(format!("trailing characters at byte {}", cursor.pos));
    }
    Ok(diagnostics)
}

fn parse_one_diagnostic(
    cursor: &mut Cursor,
    snapshot_root: &Path,
) -> Result<RuffDiagnostic, String> {
    cursor.skip_ws();
    cursor.expect(b'{')?;
    let (mut code, mut filename, mut location, mut message) = (None, None, None, None);
    let mut code_seen = false;
    cursor.skip_ws();
    if cursor.peek()? != b'}' {
        loop {
            cursor.skip_ws();
            let key = cursor.string()?;
            cursor.skip_ws();
            cursor.expect(b':')?;
            cursor.skip_ws();
            match key.as_str() {
                "code" => {
                    code_seen = true;
                    code = match cursor.peek()? {
                        b'n' => {
                            cursor.literal("null")?;
                            None
                        }
                        b'"' => Some(cursor.string()?),
                        _ => return Err("diagnostic 'code' is neither a string nor null".into()),
                    };
                }
                "filename" => filename = Some(cursor.string()?),
                "message" => message = Some(cursor.string()?),
                "location" => location = Some(cursor.location()?),
                _ => cursor.skip_value(0)?,
            }
            if !cursor.next_or_done(b'}')? {
                break;
            }
        }
    } else {
        cursor.pos += 1;
    }
    let (filename, (line, column), message) = match (filename, location, message) {
        (Some(filename), Some(location), Some(message)) if code_seen => {
            (filename, location, message)
        }
        _ => {
            return Err(
                "diagnostic is missing 'code', 'filename', 'location', or 'message'".into(),
            );
        }
    };
    if filename.is_empty() {
        return Err("diagnostic has an empty filename".to_string());
    }
    let path = normalize_snapshot_path(&filename, snapshot_root).ok_or_else(|| {
        format!(
            "diagnostic filename '{filename}' is outside the snapshot root '{}'",
            snapshot_root.display()
        )
    })?;
    Ok(RuffDiagnostic {
        code,
        path,
        line,
        column,
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn root() -> PathBuf {
        PathBuf::from(if cfg!(windows) {
            r"C:\snapshot"
        } else {
            "/snapshot"
        })
    }

    fn diag_json(code: &str, dir: &Path) -> String {
        format!(
            r#"[{{"code":{code},"filename":"{}/sample.py","location":{{"row":1,"column":8}},"message":"`os` imported but unused","fix":{{"edits":[{{"location":{{"row":1,"column":1}}}}]}}}}]"#,
            dir.display().to_string().replace('\\', "/")
        )
    }

    fn evaluate(exit: Option<i32>, stdout: &[u8]) -> RuffRun {
        let targets = vec!["sample.py".to_string()];
        evaluate_check_output(
            exit,
            stdout,
            b"",
            &root(),
            &targets,
            RUFF_VERSION.to_string(),
        )
    }

    #[test]
    fn version_parsing_requires_at_least_the_minimum() {
        assert_eq!(
            parse_version_output("ruff 0.11.13\n").as_deref(),
            Some(RUFF_VERSION)
        );
        assert_eq!(parse_version_output("ruff\n"), None);
        assert_eq!(parse_version_output("other 0.11.13\n"), None);
        // The minimum itself and anything newer satisfies `>=`; the
        // observed version is what a successful probe returns.
        let pinned = classify_probe_output(RUFF_VERSION, Some(0), b"ruff 0.11.13\n", b"").unwrap();
        assert_eq!(pinned, RUFF_VERSION);
        for newer in ["0.11.14", "0.17.6", "1.0.0"] {
            let accepted = classify_probe_output(
                RUFF_VERSION,
                Some(0),
                format!("ruff {newer}\n").as_bytes(),
                b"",
            )
            .unwrap();
            assert_eq!(accepted, newer);
        }
        for stdout in [
            b"ruff 0.11.12\n".as_slice(),
            b"ruff 0.10.99\n".as_slice(),
            b"hello\n".as_slice(),
        ] {
            let failure = classify_probe_output(RUFF_VERSION, Some(0), stdout, b"").unwrap_err();
            assert_eq!(failure.status, RuffRunStatus::VersionMismatch);
        }
        let wrong =
            classify_probe_output(RUFF_VERSION, Some(0), b"ruff 0.11.12\n", b"").unwrap_err();
        assert_eq!(wrong.observed_version.as_deref(), Some("0.11.12"));
        assert!(wrong.reason.contains(RUFF_VERSION));
        assert!(wrong.reason.contains("minimum"), "{}", wrong.reason);
        let crashed =
            classify_probe_output(RUFF_VERSION, Some(2), b"ruff 0.11.13\n", b"boom").unwrap_err();
        assert_eq!(crashed.status, RuffRunStatus::VersionMismatch);
        assert!(crashed.reason.contains("boom"));
        // Dotted comparison is numeric per component, padded with
        // zeros, and falls back to exact equality off-shape.
        assert!(version_at_least("0.11.13", "0.11.13"));
        assert!(version_at_least("0.12", "0.11.13"));
        assert!(version_at_least("1.0.0", "0.11.13"));
        assert!(!version_at_least("0.11.12", "0.11.13"));
        assert!(!version_at_least("0.11", "0.11.13"));
        assert!(!version_at_least("nightly", "0.11.13"));
        assert!(version_at_least("nightly", "nightly"));
    }

    #[test]
    fn passed_in_expected_version_drives_probe_classification() {
        // The embedded pin is just one expected value: a different
        // expected version accepts its own probe output and rejects
        // the embedded pin's output as a mismatch naming the expected.
        let accepted = classify_probe_output("9.9.9", Some(0), b"ruff 9.9.9\n", b"").unwrap();
        assert_eq!(accepted, "9.9.9");
        let rejected = classify_probe_output("9.9.9", Some(0), b"ruff 0.11.13\n", b"").unwrap_err();
        assert_eq!(rejected.status, RuffRunStatus::VersionMismatch);
        assert_eq!(rejected.observed_version.as_deref(), Some(RUFF_VERSION));
        assert!(rejected.reason.contains("9.9.9"), "{}", rejected.reason);
        let crashed = classify_probe_output("9.9.9", Some(2), b"", b"boom").unwrap_err();
        assert!(crashed.reason.contains("9.9.9"), "{}", crashed.reason);
        assert!(crashed.reason.contains("boom"));
    }

    #[test]
    fn lock_version_parsing_rejects_empty_and_unquoted_tokens() {
        assert_eq!(version_from_lock(RUFF_LOCK).as_deref(), Some(RUFF_VERSION));
        assert_eq!(
            version_from_lock("# comment\nruff = \"9.9.9\"\n").as_deref(),
            Some("9.9.9")
        );
        assert_eq!(version_from_lock("ruff = \"\"\n"), None);
        assert_eq!(version_from_lock("ruff = \" 9.9.9\"\n"), None);
        assert_eq!(version_from_lock("ruff = 9.9.9\n"), None);
        assert_eq!(version_from_lock(""), None);
    }

    #[test]
    fn expected_version_threads_through_missing_and_empty_runs() {
        let snapshot = unique_temp_dir("expected-missing");
        let missing = run_with_path_entries_and_expected_version(
            &[],
            "9.9.9",
            &snapshot,
            &[PathBuf::from("sample.py")],
        );
        assert_eq!(missing.status, RuffRunStatus::MissingTool);
        assert!(
            missing
                .reason
                .as_deref()
                .unwrap_or_default()
                .contains("9.9.9"),
            "{missing:?}"
        );
        let empty = run_with_path_entries_and_expected_version(
            &[],
            "  ",
            &snapshot,
            &[PathBuf::from("sample.py")],
        );
        assert_eq!(empty.status, RuffRunStatus::Failed);
        assert!(!empty.is_completed());
        assert!(
            empty
                .reason
                .as_deref()
                .unwrap_or_default()
                .contains("empty")
        );
        let _ = fs::remove_dir_all(&snapshot);
    }

    #[test]
    fn expected_version_mismatch_against_real_executable_is_reported() {
        let on_path = env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect::<Vec<_>>())
            .unwrap_or_default();
        if resolve_in(&on_path).is_none() {
            eprintln!("skipping real expected-version check: no Ruff on PATH");
            return;
        }
        let snapshot = unique_temp_dir("expected-real");
        fs::write(snapshot.join("sample.py"), "VALUE = 2\n").unwrap();
        let run = run_with_expected_version("9.9.9", &snapshot, &[PathBuf::from("sample.py")]);
        assert_eq!(run.status, RuffRunStatus::VersionMismatch, "{run:?}");
        assert_eq!(run.version.as_deref(), Some(RUFF_VERSION));
        assert!(
            run.reason.as_deref().unwrap_or_default().contains("9.9.9"),
            "{run:?}"
        );
        assert_eq!(run.native_exit, None);
        assert!(run.diagnostics.is_empty());
        let _ = fs::remove_dir_all(&snapshot);
    }

    #[test]
    fn expected_version_matching_wrong_executable_completes() {
        let Some(supplied) = env::var_os("AW_SWE_TEST_WRONG_RUFF") else {
            return;
        };
        let wrong_exe = PathBuf::from(supplied);
        assert!(wrong_exe.is_file(), "wrong Ruff must be a real file");
        let probe = Command::new(&wrong_exe)
            .arg("--version")
            .output()
            .expect("wrong Ruff probe must spawn");
        let observed = parse_version_output(&String::from_utf8_lossy(&probe.stdout))
            .expect("wrong Ruff probe must report a version");
        assert!(
            !version_at_least(&observed, RUFF_VERSION),
            "wrong Ruff {observed} must be below the minimum {RUFF_VERSION}"
        );
        let wrong_dir = wrong_exe
            .parent()
            .expect("wrong Ruff must live in a directory")
            .to_path_buf();
        let snapshot = unique_temp_dir("expected-wrong-completes");
        fs::write(snapshot.join("sample.py"), "VALUE = 2\n").unwrap();
        let run = run_with_path_entries_and_expected_version(
            &[wrong_dir],
            &observed,
            &snapshot,
            &[PathBuf::from("sample.py")],
        );
        assert_eq!(run.status, RuffRunStatus::Completed, "{run:?}");
        assert_eq!(run.version.as_deref(), Some(observed.as_str()));
        let _ = fs::remove_dir_all(&snapshot);
    }

    #[test]
    fn resolve_first_candidate_wins_and_missing_is_none() {
        let first = unique_temp_dir("resolve-first");
        let second = unique_temp_dir("resolve-second");
        fs::write(first.join(executable_name()), b"").unwrap();
        fs::write(second.join(executable_name()), b"").unwrap();
        assert_eq!(
            resolve_in(&[first.clone(), second.clone()]),
            Some(first.join(executable_name()))
        );
        assert_eq!(
            resolve_in(&[second.clone(), first.clone()]),
            Some(second.join(executable_name()))
        );
        assert_eq!(resolve_in(&[]), None);
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
    }

    #[test]
    fn missing_and_empty_runs_are_never_completed() {
        let snapshot = unique_temp_dir("missing");
        let missing = run_with_path_entries(&[], &snapshot, &[PathBuf::from("sample.py")]);
        assert_eq!(missing.status, RuffRunStatus::MissingTool);
        assert_eq!(missing.status.as_str(), "missing_tool");
        assert_eq!(missing.version, None);
        assert_eq!(missing.native_exit, None);
        assert!(missing.diagnostics.is_empty() && missing.reason.unwrap().contains("Ruff"));
        assert_eq!(missing.targets, vec!["sample.py".to_string()]);
        let empty = run_with_path_entries(&[], &snapshot, &[]);
        assert_eq!(empty.status, RuffRunStatus::Failed);
        assert!(!empty.is_completed());
        let _ = fs::remove_dir_all(&snapshot);
    }

    #[test]
    fn evaluate_only_completes_on_consistent_exit_and_payload() {
        let clean = evaluate(Some(0), b"[]");
        assert!(clean.is_completed() && clean.native_exit == Some(0));
        let flagged = evaluate(Some(1), diag_json(r#""F401""#, &root()).as_bytes());
        assert!(flagged.is_completed() && flagged.native_exit == Some(1));
        assert_eq!(flagged.diagnostics[0].code.as_deref(), Some("F401"));
        assert_eq!(flagged.diagnostics[0].path, "sample.py");
        assert_eq!(
            (flagged.diagnostics[0].line, flagged.diagnostics[0].column),
            (1, 8)
        );

        // Exit/diagnostics disagreement, in both directions.
        assert_eq!(
            evaluate(Some(0), diag_json(r#""F401""#, &root()).as_bytes()).status,
            RuffRunStatus::Failed
        );
        assert_eq!(evaluate(Some(1), b"[]").status, RuffRunStatus::Failed);
        // Non-0/1 exits and invalid payloads never complete.
        for exit in [2, 3, 101] {
            let run = evaluate(Some(exit), b"[]");
            assert_eq!(run.status, RuffRunStatus::Failed);
            assert_eq!(run.native_exit, Some(exit));
        }
        assert_eq!(evaluate(None, b"[]").status, RuffRunStatus::Failed);
        for (exit, stdout) in [
            (0, &b"not json"[..]),
            (1, &b"{}"[..]),
            (0, &b"[] x"[..]),
            (1, &b""[..]),
        ] {
            let run = evaluate(Some(exit), stdout);
            assert_eq!(run.status, RuffRunStatus::Failed, "exit {exit}");
            assert!(run.diagnostics.is_empty());
        }
    }

    #[test]
    fn parse_handles_null_code_and_rejects_bad_shapes() {
        let payload = format!(
            r#"[{{"code":null,"filename":"{}/pkg/mod.py","location":{{"row":3,"column":2}},"message":"SyntaxError: \"broken\" \\","fix":null}}]"#,
            root().display().to_string().replace('\\', "/")
        );
        let diagnostics = parse_diagnostics(payload.as_bytes(), &root()).unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].is_syntax_error());
        assert_eq!(diagnostics[0].path, "pkg/mod.py");
        assert_eq!((diagnostics[0].line, diagnostics[0].column), (3, 2));
        assert_eq!(diagnostics[0].message, "SyntaxError: \"broken\" \\");

        let outside = PathBuf::from(if cfg!(windows) {
            r"C:\elsewhere"
        } else {
            "/elsewhere"
        });
        let err =
            parse_diagnostics(diag_json(r#""F401""#, &outside).as_bytes(), &root()).unwrap_err();
        assert!(err.contains("outside the snapshot root"), "{err}");
        for payload in [
            r#"[{"code":"F401","filename":"x.py","location":{"row":0,"column":1},"message":"m"}]"#,
            r#"[{"code":"F401","filename":"x.py","message":"m"}]"#,
            r#"[{"code":7,"filename":"x.py","location":{"row":1,"column":1},"message":"m"}]"#,
            r#"[{"code":"F401","filename":"x.py","location":{"row":1.5,"column":1},"message":"m"}]"#,
        ] {
            assert!(
                parse_diagnostics(payload.as_bytes(), &root()).is_err(),
                "{payload}"
            );
        }
    }

    // Real invocations: pinned Ruff must be on PATH.

    struct TestSnapshot {
        root: PathBuf,
    }
    impl Drop for TestSnapshot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn real_run(label: &str, content: &str) -> (TestSnapshot, RuffRun) {
        let root = unique_temp_dir(label);
        fs::write(root.join("sample.py"), content).unwrap();
        let snapshot = TestSnapshot { root };
        let on_path = env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect::<Vec<_>>())
            .unwrap_or_default();
        assert!(
            resolve_in(&on_path).is_some(),
            "pinned Ruff {RUFF_VERSION} must be on PATH for real invocation tests"
        );
        let run = run(&snapshot.root, &[PathBuf::from("sample.py")]);
        (snapshot, run)
    }

    #[test]
    fn real_clean_unused_stale_and_syntax_cases() {
        let (snapshot, clean) = real_run("clean", "VALUE = 2\n");
        assert_eq!(clean.status, RuffRunStatus::Completed, "{clean:?}");
        assert_eq!(
            (clean.native_exit, clean.version.as_deref()),
            (Some(0), Some(RUFF_VERSION))
        );
        assert!(clean.diagnostics.is_empty());
        assert_eq!(clean.targets, vec!["sample.py".to_string()]);
        drop(snapshot);

        let (_snapshot, unused) = real_run("unused", "import os\nVALUE = 2\n");
        assert_eq!(unused.status, RuffRunStatus::Completed, "{unused:?}");
        assert_eq!(unused.native_exit, Some(1));
        assert_eq!(unused.diagnostics.len(), 1);
        assert_eq!(unused.diagnostics[0].code.as_deref(), Some("F401"));
        assert_eq!(
            (
                unused.diagnostics[0].path.as_str(),
                unused.diagnostics[0].line
            ),
            ("sample.py", 1)
        );

        let (_snapshot, stale) = real_run("stale", "VALUE = 2  # noqa: F401\n");
        assert_eq!(stale.status, RuffRunStatus::Completed, "{stale:?}");
        assert_eq!(stale.native_exit, Some(1));
        assert_eq!(stale.diagnostics.len(), 1);
        assert_eq!(stale.diagnostics[0].code.as_deref(), Some("RUF100"));
        assert_eq!(
            (
                stale.diagnostics[0].path.as_str(),
                stale.diagnostics[0].line
            ),
            ("sample.py", 1)
        );
        let (_snapshot, syntax) = real_run("syntax", "def broken(:\n");
        assert_eq!(syntax.status, RuffRunStatus::Completed, "{syntax:?}");
        assert_eq!(syntax.native_exit, Some(1));
        assert!(!syntax.diagnostics.is_empty());
        assert!(
            syntax
                .diagnostics
                .iter()
                .all(|d| d.is_syntax_error() && d.path == "sample.py")
        );
    }

    #[test]
    fn explicit_entries_wrong_first_is_never_skipped_for_pinned_later() {
        let Some(supplied) = env::var_os("AW_SWE_TEST_WRONG_RUFF") else {
            return;
        };
        let wrong_exe = PathBuf::from(supplied);
        assert!(wrong_exe.is_file(), "wrong Ruff must be a real file");
        let probe = Command::new(&wrong_exe)
            .arg("--version")
            .output()
            .expect("wrong Ruff probe must spawn");
        let observed = parse_version_output(&String::from_utf8_lossy(&probe.stdout))
            .expect("wrong Ruff probe must report a version");
        assert!(
            !version_at_least(&observed, RUFF_VERSION),
            "wrong Ruff {observed} must be below the minimum {RUFF_VERSION}"
        );
        let wrong_dir = wrong_exe
            .parent()
            .expect("wrong Ruff must live in a directory")
            .to_path_buf();
        let snapshot = unique_temp_dir("explicit-wrong-first");
        fs::write(snapshot.join("sample.py"), "VALUE = 2\n").unwrap();
        let parent: Vec<PathBuf> = env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect())
            .unwrap_or_default();
        let mut entries = vec![wrong_dir];
        entries.extend(parent.iter().cloned());
        let run = run_with_path_entries(&entries, &snapshot, &[PathBuf::from("sample.py")]);
        assert_eq!(run.status, RuffRunStatus::VersionMismatch, "{run:?}");
        assert_eq!(run.version.as_deref(), Some(observed.as_str()));
        assert_eq!(run.native_exit, None);
        assert!(run.diagnostics.is_empty());
        assert_eq!(run.targets, vec!["sample.py".to_string()]);
        let pinned = run_with_path_entries(&parent, &snapshot, &[PathBuf::from("sample.py")]);
        assert_eq!(pinned.status, RuffRunStatus::Completed, "{pinned:?}");
        assert_eq!(
            (pinned.native_exit, pinned.version.as_deref()),
            (Some(0), Some(RUFF_VERSION))
        );
        let _ = fs::remove_dir_all(&snapshot);
    }
    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        for _ in 0..100 {
            let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = env::temp_dir().join(format!(
                "aw-swe-ruff-test-{label}-{}-{counter}-{nanos}",
                std::process::id()
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return dir,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("could not create test dir {}: {err}", dir.display()),
            }
        }
        panic!("could not create a unique test dir for {label}");
    }
}
