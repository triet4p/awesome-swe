//! Trusted Rust toolchain resolution: pin parsing, location, probing.
//!
//! The caller supplies the trusted `rust-toolchain.toml` text (read
//! at the base snapshot); this module parses its pinned channel and
//! declared components, locates that exact toolchain, and probes
//! the executables found there. Resolution prefers the rustup
//! toolchain directory for the channel (`<channel>-<host>` under
//! the rustup home) so the directory itself binds every component
//! to one toolchain; when no rustup `toolchains` directory exists,
//! the first Cargo on the given `PATH` entries is taken and every
//! component must live beside it. Either way the first candidate
//! is probed once: a version mismatch or a missing toolchain is an
//! error, never a retry with another candidate or version, and
//! nothing is downloaded or installed.
//!
//! A verified [`RustToolchain`] carries absolute executable paths
//! for Cargo and rustc (version-probed against the pin) plus the
//! optional components (`rustfmt`, `cargo-fmt`, `cargo-clippy`,
//! `clippy-driver`) when present and probe-clean in the same bin
//! directory. Callers pass those paths to every native run, so
//! metadata, format, Clippy, and test invocations share the one
//! probed toolchain. A component that is absent or fails its
//! `--version` probe stays `None`; the run that needs it reports
//! [`RustNativeRunStatus::MissingComponent`].

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ruff::absolutize;

/// Outcome kinds shared by toolchain resolution and native runs.
/// `MissingTool`, `VersionMismatch`, and `MissingComponent` are
/// required-incomplete signals for the caller, distinct from a
/// completed measurement; this layer never maps them (or a raw
/// native exit code) to a caller verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RustNativeRunStatus {
    /// The run probed/spawned and its payload was consistent.
    Completed,
    /// No toolchain directory or core executable for the pin.
    MissingTool,
    /// A probed executable's version differs from the pin.
    VersionMismatch,
    /// A component the run needs is absent or unprobeable.
    MissingComponent,
    /// Spawn, scope, exit, or payload failure.
    Failed,
}

impl RustNativeRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::MissingTool => "missing_tool",
            Self::VersionMismatch => "version_mismatch",
            Self::MissingComponent => "missing_component",
            Self::Failed => "failed",
        }
    }
}

/// Why toolchain resolution failed. `status` keeps the failure kind
/// distinct; `observed` carries a probed version token when one
/// could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustToolchainError {
    pub status: RustNativeRunStatus,
    pub observed: Option<String>,
    pub reason: String,
}

impl RustToolchainError {
    fn new(status: RustNativeRunStatus, observed: Option<String>, reason: String) -> Self {
        Self {
            status,
            observed,
            reason,
        }
    }

    fn failed(reason: String) -> Self {
        Self::new(RustNativeRunStatus::Failed, None, reason)
    }
}

impl std::fmt::Display for RustToolchainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status.as_str(), self.reason)
    }
}

impl std::error::Error for RustToolchainError {}

/// The trusted toolchain pin: one channel token plus the declared
/// component names, in declaration order without duplicates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustToolchainPin {
    pub channel: String,
    pub components: Vec<String>,
}

/// Parse the `[toolchain]` table of a trusted `rust-toolchain.toml`
/// text. `channel` is required exactly once; `components` at most
/// once (absent means none declared); other keys (`profile`,
/// `targets`, ...) are ignored because they do not change which
/// executables a run spawns. Duplicate keys, an unterminated
/// array, unquoted values, and dirty tokens are rejected so a
/// malformed pin can never silently widen a binding.
pub fn parse_toolchain_pin(text: &str) -> Result<RustToolchainPin, RustToolchainError> {
    let invalid = |message: String| {
        RustToolchainError::failed(format!("invalid rust-toolchain.toml: {message}"))
    };
    let mut in_toolchain = false;
    let mut channel: Option<String> = None;
    let mut components: Option<Vec<String>> = None;
    let mut lines = text.lines();
    while let Some(raw) = lines.next() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if !line.ends_with(']') || line.len() < 3 {
                return Err(invalid(format!("malformed table header '{line}'")));
            }
            in_toolchain = line == "[toolchain]";
            continue;
        }
        if !in_toolchain {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(invalid(format!(
                "expected key = value inside [toolchain], got '{line}'"
            )));
        };
        match key.trim() {
            "channel" => {
                if channel.is_some() {
                    return Err(invalid("duplicate channel key".to_string()));
                }
                let parsed = parse_quoted(value.trim())?;
                if !is_clean_token(&parsed) {
                    return Err(invalid(format!("invalid channel token '{parsed}'")));
                }
                channel = Some(parsed);
            }
            "components" => {
                if components.is_some() {
                    return Err(invalid("duplicate components key".to_string()));
                }
                let mut acc = value.trim().to_string();
                while !acc.contains(']') {
                    let Some(next) = lines.next() else {
                        return Err(invalid("unterminated components array".to_string()));
                    };
                    acc.push('\n');
                    acc.push_str(strip_comment(next).trim());
                }
                components = Some(parse_string_array(&acc)?);
            }
            _ => {}
        }
    }
    let Some(channel) = channel else {
        return Err(invalid("missing channel in [toolchain]".to_string()));
    };
    let mut declared: Vec<String> = Vec::new();
    for component in components.unwrap_or_default() {
        if !is_clean_token(&component) {
            return Err(invalid(format!("invalid component token '{component}'")));
        }
        if !declared.contains(&component) {
            declared.push(component);
        }
    }
    Ok(RustToolchainPin {
        channel,
        components: declared,
    })
}

fn parse_quoted(value: &str) -> Result<String, RustToolchainError> {
    let invalid = |message: String| {
        RustToolchainError::failed(format!("invalid rust-toolchain.toml: {message}"))
    };
    let inner = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|inner| !inner.contains('"'))
        .ok_or_else(|| invalid(format!("expected a quoted string, got '{value}'")))?;
    Ok(inner.to_string())
}

fn parse_string_array(value: &str) -> Result<Vec<String>, RustToolchainError> {
    let invalid = |message: String| {
        RustToolchainError::failed(format!("invalid rust-toolchain.toml: {message}"))
    };
    let inner = value
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(|| invalid(format!("expected a string array, got '{value}'")))?;
    let mut items = Vec::new();
    let mut rest = inner.trim();
    while !rest.is_empty() {
        let Some(after_open) = rest.strip_prefix('"') else {
            return Err(invalid(format!(
                "expected a quoted string in components array, got '{rest}'"
            )));
        };
        let Some(end) = after_open.find('"') else {
            return Err(invalid(
                "unterminated string in components array".to_string(),
            ));
        };
        items.push(after_open[..end].to_string());
        rest = after_open[end + 1..].trim_start();
        if let Some(after_comma) = rest.strip_prefix(',') {
            rest = after_comma.trim_start();
        } else if !rest.is_empty() {
            return Err(invalid(format!(
                "expected ',' in components array, got '{rest}'"
            )));
        }
    }
    Ok(items)
}

/// Drop a `#` comment that starts outside a quoted string.
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        match ch {
            '\\' if in_string => escaped = !escaped,
            '"' if !escaped => in_string = !in_string,
            '#' if !in_string => return &line[..index],
            _ => escaped = false,
        }
    }
    line
}

fn is_clean_token(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

/// A dotted-numeric channel (`1.100.0`) pins an exact version
/// token; a named channel (`stable`, `nightly-2026-01-01`) is
/// pinned by its toolchain directory instead.
fn is_version_like(channel: &str) -> bool {
    channel.chars().next().is_some_and(|c| c.is_ascii_digit())
        && channel.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// One verified toolchain: absolute Cargo/rustc paths probed
/// against the pin, plus each optional component found
/// probe-clean beside them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustToolchain {
    pub pin: RustToolchainPin,
    pub cargo: PathBuf,
    pub rustc: PathBuf,
    pub cargo_version: String,
    pub rustc_version: String,
    pub rustfmt: Option<PathBuf>,
    pub cargo_fmt: Option<PathBuf>,
    pub cargo_clippy: Option<PathBuf>,
    pub clippy_driver: Option<PathBuf>,
}

impl RustToolchain {
    /// Resolve and probe the pinned toolchain from the process
    /// environment (rustup home detection, then process `PATH`).
    pub fn resolve(pin: &RustToolchainPin) -> Result<Self, RustToolchainError> {
        let entries: Vec<PathBuf> = env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect())
            .unwrap_or_default();
        Self::resolve_with(pin, None, &entries)
    }

    /// Resolve and probe over an explicit rustup home (or `None`
    /// for detection) and explicit `PATH` entries. When a rustup
    /// `toolchains` directory exists it is authoritative and the
    /// `PATH` entries are not consulted; otherwise the first Cargo
    /// among `entries` wins and is probed once.
    pub fn resolve_with(
        pin: &RustToolchainPin,
        rustup_home: Option<&Path>,
        path_entries: &[PathBuf],
    ) -> Result<Self, RustToolchainError> {
        let home = rustup_home
            .map(Path::to_path_buf)
            .or_else(detected_rustup_home);
        if let Some(home) = home
            && let Some(bin_dir) = rustup_bin_dir(pin, &home)?
        {
            return Self::resolve_in_bin_dir(pin, absolutize(&bin_dir));
        }
        let Some(cargo) = resolve_named_in(path_entries, "cargo") else {
            return Err(RustToolchainError::new(
                RustNativeRunStatus::MissingTool,
                None,
                format!(
                    "pinned Rust toolchain '{}' not found: no rustup toolchain directory \
                     and no cargo on PATH; install the trusted toolchain",
                    pin.channel
                ),
            ));
        };
        let Some(bin_dir) = cargo.parent().map(Path::to_path_buf) else {
            return Err(RustToolchainError::failed(format!(
                "Cargo executable {} has no parent directory",
                cargo.display()
            )));
        };
        Self::resolve_in_bin_dir(pin, bin_dir)
    }

    fn resolve_in_bin_dir(
        pin: &RustToolchainPin,
        bin_dir: PathBuf,
    ) -> Result<Self, RustToolchainError> {
        let cargo = bin_dir.join(executable_name("cargo"));
        if !cargo.is_file() {
            return Err(RustToolchainError::new(
                RustNativeRunStatus::MissingTool,
                None,
                format!(
                    "Cargo for pinned Rust toolchain '{}' not found at {}; \
                     install the trusted toolchain",
                    pin.channel,
                    cargo.display()
                ),
            ));
        }
        let cargo_version = probe_pinned(&cargo, "cargo", pin)?;
        let rustc = bin_dir.join(executable_name("rustc"));
        if !rustc.is_file() {
            return Err(RustToolchainError::new(
                RustNativeRunStatus::MissingTool,
                Some(cargo_version),
                format!(
                    "rustc for pinned Rust toolchain '{}' not found at {}; \
                     install the trusted toolchain",
                    pin.channel,
                    rustc.display()
                ),
            ));
        }
        let rustc_version = probe_pinned(&rustc, "rustc", pin)?;
        Ok(Self {
            pin: pin.clone(),
            cargo,
            rustc,
            cargo_version,
            rustc_version,
            rustfmt: component_in(&bin_dir, "rustfmt", "rustfmt"),
            cargo_fmt: component_in(&bin_dir, "cargo-fmt", "rustfmt"),
            cargo_clippy: component_in(&bin_dir, "cargo-clippy", "clippy"),
            clippy_driver: component_in(&bin_dir, "clippy-driver", "clippy"),
        })
    }

    pub fn cargo_executable(&self) -> &Path {
        &self.cargo
    }

    pub fn rustc_executable(&self) -> &Path {
        &self.rustc
    }

    /// The probed Cargo version token (the pin channel for a
    /// version-like channel).
    pub fn version(&self) -> &str {
        &self.cargo_version
    }

    /// Directory holding every probed executable of this toolchain.
    pub fn toolchain_dir(&self) -> &Path {
        self.cargo.parent().unwrap_or_else(|| Path::new(""))
    }
}

pub(crate) fn executable_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

/// First `<entry>/<name>` that is a regular file, absolutized.
pub(crate) fn resolve_named_in(entries: &[PathBuf], stem: &str) -> Option<PathBuf> {
    for entry in entries {
        let candidate = entry.join(executable_name(stem));
        if candidate.is_file() {
            return Some(absolutize(&candidate));
        }
    }
    None
}

fn detected_rustup_home() -> Option<PathBuf> {
    if let Some(value) = env::var_os("RUSTUP_HOME")
        && !value.is_empty()
    {
        return Some(absolutize(&PathBuf::from(value)));
    }
    let home = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("USERPROFILE").filter(|value| !value.is_empty()))?;
    Some(absolutize(&PathBuf::from(home).join(".rustup")))
}

/// The bin directory of the one installed toolchain for the pin
/// channel, or `None` when no rustup `toolchains` directory exists
/// at all (the caller then falls back to `PATH`). A present
/// `toolchains` directory without the channel is `MissingTool`,
/// never a `PATH` retry with another version.
fn rustup_bin_dir(
    pin: &RustToolchainPin,
    rustup_home: &Path,
) -> Result<Option<PathBuf>, RustToolchainError> {
    let toolchains = rustup_home.join("toolchains");
    if !toolchains.is_dir() {
        return Ok(None);
    }
    let prefix = format!("{}-", pin.channel);
    let mut matches: Vec<PathBuf> = Vec::new();
    let entries = match fs::read_dir(&toolchains) {
        Ok(entries) => entries,
        Err(err) => {
            return Err(RustToolchainError::failed(format!(
                "could not list rustup toolchains at {}: {err}",
                toolchains.display()
            )));
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == pin.channel.as_str() || name.starts_with(&prefix) {
            let bin = entry.path().join("bin");
            if bin.join(executable_name("cargo")).is_file() {
                matches.push(bin);
            }
        }
    }
    matches.sort();
    match matches.len() {
        0 => Err(RustToolchainError::new(
            RustNativeRunStatus::MissingTool,
            None,
            format!(
                "pinned Rust toolchain '{}' is not installed under {}; \
                 install the trusted toolchain",
                pin.channel,
                toolchains.display()
            ),
        )),
        1 => Ok(matches.into_iter().next()),
        _ => Err(RustToolchainError::failed(format!(
            "multiple installed rustup toolchains match pinned channel '{}': {}; \
             refusing to guess one",
            pin.channel,
            matches
                .iter()
                .map(|bin| bin.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn run_version_probe(executable: &Path) -> Result<std::process::Output, io::Error> {
    Command::new(executable)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
}

fn parse_named_version(text: &str, name: &str) -> Option<String> {
    let mut tokens = text.lines().next()?.split_whitespace();
    (tokens.next()? == name).then(|| tokens.next().map(ToString::to_string))?
}

/// Probe one core executable against the pin. Spawn failure and
/// unreadable output are failures; a successful probe whose
/// version token differs from a version-like channel is a
/// mismatch. The probed executable is never replaced.
fn probe_pinned(
    executable: &Path,
    name: &str,
    pin: &RustToolchainPin,
) -> Result<String, RustToolchainError> {
    let output = match run_version_probe(executable) {
        Ok(output) => output,
        Err(err) => {
            let status = if err.kind() == io::ErrorKind::NotFound {
                RustNativeRunStatus::MissingTool
            } else {
                RustNativeRunStatus::Failed
            };
            return Err(RustToolchainError::new(
                status,
                None,
                format!("could not start {name} at {}: {err}", executable.display()),
            ));
        }
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let observed = parse_named_version(&text, name);
    let mismatch = |observed: Option<String>, reason: String| {
        RustToolchainError::new(RustNativeRunStatus::VersionMismatch, observed, reason)
    };
    if output.status.code() != Some(0) {
        return Err(mismatch(
            observed.clone(),
            format!(
                "{name} --version did not succeed (exit {:?}) at {}; stdout: {}; stderr: {}",
                output.status.code(),
                executable.display(),
                crate::ruff::snippet(&text),
                crate::ruff::snippet(&String::from_utf8_lossy(&output.stderr)),
            ),
        ));
    }
    let Some(observed) = observed else {
        return Err(mismatch(
            None,
            format!(
                "could not read a {name} version from --version output at {}; stdout: {}",
                executable.display(),
                crate::ruff::snippet(&text),
            ),
        ));
    };
    if is_version_like(&pin.channel) && observed != pin.channel {
        return Err(mismatch(
            Some(observed.clone()),
            format!(
                "{name} version {observed} at {} does not match pinned Rust toolchain \
             channel {}; install the trusted toolchain",
                executable.display(),
                pin.channel
            ),
        ));
    }
    Ok(observed)
}

/// A component beside the core executables counts only when it is
/// a regular file whose `--version` probe succeeds with the
/// expected tool name; anything else stays missing for the run
/// that needs it. Versions are not compared token-wise: sharing
/// the probed toolchain bin directory is the binding.
fn component_in(bin_dir: &Path, stem: &str, probe_name: &str) -> Option<PathBuf> {
    let candidate = bin_dir.join(executable_name(stem));
    if !candidate.is_file() {
        return None;
    }
    let output = run_version_probe(&candidate).ok()?;
    if output.status.code() != Some(0) {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_named_version(&text, probe_name)?;
    Some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    const PIN_TEXT: &str = include_str!("../../../rust-toolchain.toml");

    fn pin(channel: &str) -> RustToolchainPin {
        RustToolchainPin {
            channel: channel.to_string(),
            components: Vec::new(),
        }
    }

    #[test]
    fn parse_valid_pin() {
        let parsed = parse_toolchain_pin(PIN_TEXT).expect("repo pin parses");
        assert!(!parsed.channel.is_empty());
        assert!(parsed.components.contains(&"rustfmt".to_string()));
        assert!(parsed.components.contains(&"clippy".to_string()));

        let text = "[toolchain]\nchannel = \"1.100.0\" # pinned\ncomponents = [\n  \"rustfmt\",\n  \"clippy\",\n]\nprofile = \"minimal\"\n";
        let parsed = parse_toolchain_pin(text).expect("multiline components parse");
        assert_eq!(parsed.channel, "1.100.0");
        assert_eq!(
            parsed.components,
            ["rustfmt".to_string(), "clippy".to_string()]
        );
    }

    #[test]
    fn parse_rejects_malformed_pins() {
        for text in [
            // Missing channel.
            "[toolchain]\ncomponents = [\"rustfmt\"]\n",
            // Duplicate channel.
            "[toolchain]\nchannel = \"1.100.0\"\nchannel = \"1.100.0\"\n",
            // Unterminated components array.
            "[toolchain]\nchannel = \"1.100.0\"\ncomponents = [\"rustfmt\"\n",
            // Unquoted channel.
            "[toolchain]\nchannel = 1.100.0\n",
            // Whitespace inside the channel token.
            "[toolchain]\nchannel = \"1.100.0 beta\"\n",
        ] {
            let err = parse_toolchain_pin(text).expect_err("malformed pin rejected");
            assert_eq!(err.status, RustNativeRunStatus::Failed, "{text}");
        }
    }

    #[test]
    fn resolve_real_pinned_toolchain() {
        let parsed = parse_toolchain_pin(PIN_TEXT).expect("repo pin parses");
        let toolchain = RustToolchain::resolve(&parsed).expect("pinned toolchain resolves");
        assert!(toolchain.cargo.is_absolute());
        assert_eq!(toolchain.cargo_version, parsed.channel);
        assert_eq!(toolchain.rustc_version, parsed.channel);
        assert!(toolchain.rustfmt.as_ref().is_some_and(|p| p.is_absolute()));
        assert!(
            toolchain
                .cargo_clippy
                .as_ref()
                .is_some_and(|p| p.is_absolute())
        );
        for executable in [
            &toolchain.rustc,
            toolchain.rustfmt.as_ref().expect("rustfmt"),
            toolchain.cargo_fmt.as_ref().expect("cargo-fmt"),
            toolchain.cargo_clippy.as_ref().expect("cargo-clippy"),
            toolchain.clippy_driver.as_ref().expect("clippy-driver"),
        ] {
            assert_eq!(
                executable.parent(),
                toolchain.cargo.parent(),
                "{} shares the toolchain bin directory",
                executable.display()
            );
        }
    }

    #[test]
    fn resolve_missing_toolchain_is_missing_tool() {
        let home = unique_temp_dir("missing-home");
        fs::create_dir_all(home.join("toolchains")).expect("toolchains dir");
        let err = RustToolchain::resolve_with(&pin("1.100.0"), Some(&home), &[])
            .expect_err("uninstalled channel is missing");
        assert_eq!(err.status, RustNativeRunStatus::MissingTool);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn resolve_version_mismatch_never_falls_back() {
        let parsed = parse_toolchain_pin(PIN_TEXT).expect("repo pin parses");
        let real = RustToolchain::resolve(&parsed).expect("pinned toolchain resolves");
        // A fake first candidate (empty Cargo file) followed by the
        // real toolchain dir: resolution must fail on the first
        // candidate instead of skipping to the matching second one.
        let first = unique_temp_dir("first-candidate");
        fs::write(first.join(executable_name("cargo")), b"").expect("fake cargo");
        let home = unique_temp_dir("no-rustup-home");
        let err = RustToolchain::resolve_with(
            &parsed,
            Some(&home),
            &[first.clone(), {
                real.cargo.parent().expect("bin dir").to_path_buf()
            }],
        )
        .expect_err("first candidate mismatch is terminal");
        assert_ne!(err.status, RustNativeRunStatus::Completed, "{err:?}");

        // Wrong-version pin against the real PATH toolchain.
        let entries: Vec<PathBuf> = env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect())
            .unwrap_or_default();
        let err = RustToolchain::resolve_with(&pin("0.0.0"), Some(&home), &entries)
            .expect_err("wrong pin mismatches");
        assert_eq!(err.status, RustNativeRunStatus::VersionMismatch, "{err:?}");
        assert!(
            err.observed.as_deref().is_some_and(|v| v.contains('.')),
            "observed {observed:?} is reported",
            observed = err.observed
        );
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn resolve_records_missing_components() {
        let parsed = parse_toolchain_pin(PIN_TEXT).expect("repo pin parses");
        let real = RustToolchain::resolve(&parsed).expect("pinned toolchain resolves");
        let home = unique_temp_dir("partial-home");
        let bin = home
            .join("toolchains")
            .join(format!("{}-testhost", parsed.channel))
            .join("bin");
        fs::create_dir_all(&bin).expect("bin dir");
        for source in [&real.cargo, &real.rustc] {
            let stem = source
                .file_stem()
                .expect("exe stem")
                .to_string_lossy()
                .into_owned();
            link_or_copy(source, &bin.join(executable_name(&stem)));
        }
        let toolchain = RustToolchain::resolve_with(&parsed, Some(&home), &[])
            .expect("core-only toolchain still resolves");
        assert_eq!(toolchain.rustfmt, None);
        assert_eq!(toolchain.cargo_fmt, None);
        assert_eq!(toolchain.cargo_clippy, None);
        assert_eq!(toolchain.clippy_driver, None);
        let _ = fs::remove_dir_all(&home);
    }

    fn link_or_copy(source: &Path, target: &Path) {
        if fs::hard_link(source, target).is_err() {
            fs::copy(source, target).expect("copy fixture executable");
        }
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
                "aw-swe-rust-toolchain-test-{label}-{}-{counter}-{nanos}",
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
