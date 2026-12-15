//! Trusted C++ toolchain resolution: pin parsing, location, probing.
//!
//! The caller supplies the trusted C++ pin lock text (read at the
//! base snapshot); this module parses the pinned Clang, CMake, and
//! Ninja versions plus the generator name, locates those exact
//! tools, and probes the executables found there. A verified
//! [`CppToolchain`] carries the absolute executable paths that were
//! probed, so configure, extraction, format, compile, and test
//! collection runs reuse the one probed set: the tool that was
//! probed is the tool that gets called, by the same stored path.
//!
//! Location is explicit and first-candidate authoritative. A
//! given LLVM home (`LLVM_HOME`), CMake home (`CMAKE_HOME`), or
//! Ninja home (`NINJA_HOME`) is used as-is (`<home>/bin`); only
//! when no home is given does the first candidate on the supplied
//! `PATH` entries win. The suites bind by location: `clang`,
//! `clang-format`, and `clang-tidy` must live beside the probed
//! `clang++`, and `ctest` must live beside the probed `cmake`. A
//! version mismatch, a missing home executable, or a missing
//! sibling is terminal for that tool: resolution never retries
//! another candidate, never substitutes another version, and
//! never downloads anything.
//!
//! Callers configuring a build through CMake must point CMake at
//! the probed executables (the probed `clang++` as the compiler
//! and the probed Ninja executable as the generator program for
//! the pinned [`generator`](CppToolchain::generator)) so the run
//! uses this toolchain rather than whatever the ambient
//! environment points at.

use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ruff::absolutize;

/// The C++ pin lock shipped with the product. [`embedded_pin`]
/// parses it, so checks and tooling share this one pin set.
pub const CPP_FLOOR_LOCK: &str = include_str!("../../../tools/cpp-floor.lock");

/// Tool identity carried by a resolution failure, so a missing
/// Clang, a missing CMake, and a missing Ninja are distinct cases
/// for the caller, not one undifferentiated error. The compiler
/// and extraction drivers share the `clang` identity because they
/// share one pin.
pub const TOOL_CLANG: &str = "clang";
pub const TOOL_CLANG_FORMAT: &str = "clang_format";
pub const TOOL_CLANG_TIDY: &str = "clang_tidy";
pub const TOOL_CMAKE: &str = "cmake";
pub const TOOL_CTEST: &str = "ctest";
pub const TOOL_NINJA: &str = "ninja";

/// Outcome kinds of C++ toolchain resolution. `MissingTool` and
/// `VersionMismatch` are required-incomplete signals for the
/// caller, distinct from a completed resolution; this layer never
/// maps them (or a raw native exit code) to a caller verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CppProbeStatus {
    /// A required tool is absent at the authoritative location.
    MissingTool,
    /// A probed executable's version differs from the pin.
    VersionMismatch,
    /// Malformed pin or a probe that could not run.
    Failed,
}

impl CppProbeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingTool => "missing_tool",
            Self::VersionMismatch => "version_mismatch",
            Self::Failed => "failed",
        }
    }
}

/// Why toolchain resolution failed. `tool` names the tool whose
/// resolution failed when one can be named; `observed` carries a
/// probed version token when one could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppToolchainError {
    pub status: CppProbeStatus,
    pub tool: Option<&'static str>,
    pub observed: Option<String>,
    pub reason: String,
}

impl CppToolchainError {
    fn new(
        status: CppProbeStatus,
        tool: Option<&'static str>,
        observed: Option<String>,
        reason: String,
    ) -> Self {
        Self {
            status,
            tool,
            observed,
            reason,
        }
    }

    fn failed(reason: String) -> Self {
        Self::new(CppProbeStatus::Failed, None, None, reason)
    }
}

impl std::fmt::Display for CppToolchainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status.as_str(), self.reason)
    }
}

impl std::error::Error for CppToolchainError {}

/// The trusted C++ pins: one exact version token per tool, plus
/// the generator name CMake must invoke.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppToolchainPin {
    pub clang: String,
    pub clang_format: String,
    pub clang_tidy: String,
    pub cmake: String,
    pub ctest: String,
    pub ninja: String,
    pub generator: String,
}

/// Parse a C++ pin lock text: one `name = "version"` line per
/// pin, `#` comment lines allowed. Every pin (`clang`,
/// `clang_format`, `clang_tidy`, `cmake`, `ctest`, `ninja`,
/// `generator`) must appear exactly once with a single clean
/// version token; unknown or duplicate keys and malformed values
/// are rejected so a malformed pin can never silently widen a
/// binding.
pub fn parse_cpp_pin_lock(text: &str) -> Result<CppToolchainPin, CppToolchainError> {
    let invalid =
        |message: String| CppToolchainError::failed(format!("invalid C++ pin lock: {message}"));
    let mut slots: [Option<String>; 7] = Default::default();
    for (index, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line_no = index + 1;
        let Some((key, rest)) = line.split_once('=') else {
            return Err(invalid(format!("line {line_no}: bad pin line")));
        };
        let token = pin_token(rest.trim())
            .ok_or_else(|| invalid(format!("line {line_no}: bad pin value")))?;
        let slot = match key.trim() {
            "clang" => &mut slots[0],
            "clang_format" => &mut slots[1],
            "clang_tidy" => &mut slots[2],
            "cmake" => &mut slots[3],
            "ctest" => &mut slots[4],
            "ninja" => &mut slots[5],
            "generator" => &mut slots[6],
            other => return Err(invalid(format!("line {line_no}: unknown pin {other:?}"))),
        };
        if slot.is_some() {
            return Err(invalid(format!(
                "line {line_no}: duplicate pin {:?}",
                key.trim()
            )));
        }
        *slot = Some(token);
    }
    let [
        clang,
        clang_format,
        clang_tidy,
        cmake,
        ctest,
        ninja,
        generator,
    ] = slots;
    let missing = |name: &str| invalid(format!("missing {name} pin"));
    Ok(CppToolchainPin {
        clang: clang.ok_or_else(|| missing("clang"))?,
        clang_format: clang_format.ok_or_else(|| missing("clang_format"))?,
        clang_tidy: clang_tidy.ok_or_else(|| missing("clang_tidy"))?,
        cmake: cmake.ok_or_else(|| missing("cmake"))?,
        ctest: ctest.ok_or_else(|| missing("ctest"))?,
        ninja: ninja.ok_or_else(|| missing("ninja"))?,
        generator: generator.ok_or_else(|| missing("generator"))?,
    })
}

/// The pinned versions from the lock shipped with the product.
pub fn embedded_pin() -> Result<CppToolchainPin, CppToolchainError> {
    parse_cpp_pin_lock(CPP_FLOOR_LOCK)
}

fn pin_token(rest: &str) -> Option<String> {
    let token = rest.strip_prefix('"')?.strip_suffix('"')?;
    if token.is_empty()
        || token.contains('"')
        || !token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
    {
        return None;
    }
    Some(token.to_string())
}

/// One verified C++ toolchain: absolute executable paths probed
/// against the pins. Every path handed to a later run is the path
/// validated here; nothing is re-resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppToolchain {
    pub pin: CppToolchainPin,
    llvm_home: PathBuf,
    cmake_home: PathBuf,
    clang: PathBuf,
    clang_version: String,
    clangxx: PathBuf,
    clang_format: PathBuf,
    clang_format_version: String,
    clang_tidy: PathBuf,
    clang_tidy_version: String,
    cmake: PathBuf,
    cmake_version: String,
    ctest: PathBuf,
    ctest_version: String,
    ninja: PathBuf,
    ninja_version: String,
}

impl CppToolchain {
    /// Resolve and probe the pinned toolchain from the process
    /// environment (`LLVM_HOME`, `CMAKE_HOME`, `NINJA_HOME`, then
    /// process `PATH`).
    pub fn resolve(pin: &CppToolchainPin) -> Result<Self, CppToolchainError> {
        let entries: Vec<PathBuf> = env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect())
            .unwrap_or_default();
        Self::resolve_with(
            pin,
            env_home("LLVM_HOME").as_deref(),
            env_home("CMAKE_HOME").as_deref(),
            env_home("NINJA_HOME").as_deref(),
            &entries,
        )
    }

    /// Resolve and probe over explicit sources. A given LLVM,
    /// CMake, or Ninja home is authoritative; the `PATH` entries
    /// are only consulted for a tool whose home was not given,
    /// and the first candidate there is probed once — a mismatch
    /// or a missing executable is an error, never a retry with
    /// another candidate and never a download.
    pub fn resolve_with(
        pin: &CppToolchainPin,
        llvm_home: Option<&Path>,
        cmake_home: Option<&Path>,
        ninja_home: Option<&Path>,
        path_entries: &[PathBuf],
    ) -> Result<Self, CppToolchainError> {
        // The Clang suite first: `clang++` anchors the bin
        // directory, the other Clang tools must live beside it,
        // and every one of them must probe at its pin.
        let clangxx = locate_executable(
            llvm_home,
            "LLVM_HOME",
            path_entries,
            "clang++",
            TOOL_CLANG,
            &pin.clang,
        )?;
        let llvm_bin = parent_dir(&clangxx, TOOL_CLANG, "clang++")?;
        let clang = sibling(&llvm_bin, "clang", TOOL_CLANG, &pin.clang, "clang++")?;
        let clang_format = sibling(
            &llvm_bin,
            "clang-format",
            TOOL_CLANG_FORMAT,
            &pin.clang_format,
            "clang++",
        )?;
        let clang_tidy = sibling(
            &llvm_bin,
            "clang-tidy",
            TOOL_CLANG_TIDY,
            &pin.clang_tidy,
            "clang++",
        )?;
        let clangxx_version = probe_pinned(
            &clangxx,
            TOOL_CLANG,
            "clang++",
            "clang",
            &pin.clang,
            parse_versioned_name,
        )?;
        let clang_version = probe_pinned(
            &clang,
            TOOL_CLANG,
            "clang",
            "clang",
            &pin.clang,
            parse_versioned_name,
        )?;
        debug_assert_eq!(clang_version, clangxx_version);
        let clang_format_version = probe_pinned(
            &clang_format,
            TOOL_CLANG_FORMAT,
            "clang-format",
            "clang-format",
            &pin.clang_format,
            parse_versioned_name,
        )?;
        let clang_tidy_version = probe_pinned(
            &clang_tidy,
            TOOL_CLANG_TIDY,
            "clang-tidy",
            "clang-tidy",
            &pin.clang_tidy,
            parse_llvm_version,
        )?;

        // CMake next, with `ctest` beside it.
        let cmake = locate_executable(
            cmake_home,
            "CMAKE_HOME",
            path_entries,
            "cmake",
            TOOL_CMAKE,
            &pin.cmake,
        )?;
        let cmake_bin = parent_dir(&cmake, TOOL_CMAKE, "cmake")?;
        let ctest = sibling(&cmake_bin, "ctest", TOOL_CTEST, &pin.ctest, "cmake")?;
        let cmake_version = probe_pinned(
            &cmake,
            TOOL_CMAKE,
            "cmake",
            "cmake",
            &pin.cmake,
            parse_versioned_name,
        )?;
        let ctest_version = probe_pinned(
            &ctest,
            TOOL_CTEST,
            "ctest",
            "ctest",
            &pin.ctest,
            parse_versioned_name,
        )?;

        // The pinned generator's executable last.
        let ninja = locate_executable(
            ninja_home,
            "NINJA_HOME",
            path_entries,
            "ninja",
            TOOL_NINJA,
            &pin.ninja,
        )?;
        let ninja_version = probe_pinned(
            &ninja,
            TOOL_NINJA,
            "ninja",
            "ninja",
            &pin.ninja,
            parse_bare_version,
        )?;

        Ok(Self {
            pin: pin.clone(),
            llvm_home: llvm_bin.parent().map(Path::to_path_buf).unwrap_or_default(),
            cmake_home: cmake_bin
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
            clang,
            clang_version,
            clangxx,
            clang_format,
            clang_format_version,
            clang_tidy,
            clang_tidy_version,
            cmake,
            cmake_version,
            ctest,
            ctest_version,
            ninja,
            ninja_version,
        })
    }

    /// The LLVM home of the probed Clang suite.
    pub fn llvm_home(&self) -> &Path {
        &self.llvm_home
    }

    /// The CMake home of the probed CMake suite.
    pub fn cmake_home(&self) -> &Path {
        &self.cmake_home
    }

    /// The pinned generator name CMake must invoke.
    pub fn generator(&self) -> &str {
        &self.pin.generator
    }

    /// The probed `clang` executable (the exact path probed).
    pub fn clang_executable(&self) -> &Path {
        &self.clang
    }

    /// The probed `clang++` executable (the exact path probed).
    pub fn clangxx_executable(&self) -> &Path {
        &self.clangxx
    }

    /// The probed Clang version token (the pin, once verified).
    pub fn clang_version(&self) -> &str {
        &self.clang_version
    }

    /// The probed `clang-format` executable (the exact path probed).
    pub fn clang_format_executable(&self) -> &Path {
        &self.clang_format
    }

    /// The probed `clang-format` version token.
    pub fn clang_format_version(&self) -> &str {
        &self.clang_format_version
    }

    /// The probed `clang-tidy` executable (the exact path probed).
    pub fn clang_tidy_executable(&self) -> &Path {
        &self.clang_tidy
    }

    /// The probed `clang-tidy` version token.
    pub fn clang_tidy_version(&self) -> &str {
        &self.clang_tidy_version
    }

    /// The probed `cmake` executable (the exact path probed).
    pub fn cmake_executable(&self) -> &Path {
        &self.cmake
    }

    /// The probed `cmake` version token (the pin, once verified).
    pub fn cmake_version(&self) -> &str {
        &self.cmake_version
    }

    /// The probed `ctest` executable (the exact path probed).
    pub fn ctest_executable(&self) -> &Path {
        &self.ctest
    }

    /// The probed `ctest` version token (the pin, once verified).
    pub fn ctest_version(&self) -> &str {
        &self.ctest_version
    }

    /// The probed `ninja` executable (the exact path probed).
    pub fn ninja_executable(&self) -> &Path {
        &self.ninja
    }

    /// The probed `ninja` version token (the pin, once verified).
    pub fn ninja_version(&self) -> &str {
        &self.ninja_version
    }
}

fn missing_tool(tool: &'static str, reason: String) -> CppToolchainError {
    CppToolchainError::new(CppProbeStatus::MissingTool, Some(tool), None, reason)
}

fn parent_dir(
    executable: &Path,
    tool: &'static str,
    name: &str,
) -> Result<PathBuf, CppToolchainError> {
    executable.parent().map(Path::to_path_buf).ok_or_else(|| {
        CppToolchainError::new(
            CppProbeStatus::Failed,
            Some(tool),
            None,
            format!(
                "{name} executable {} has no parent directory",
                executable.display()
            ),
        )
    })
}

fn env_home(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(|value| absolutize(&PathBuf::from(value)))
}

fn executable_candidates(stem: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![format!("{stem}.exe"), stem.to_string()]
    } else {
        vec![stem.to_string()]
    }
}

/// First candidate `<dir>/<name>` that is a regular file,
/// absolutized.
fn find_in_dir(dir: &Path, stem: &str) -> Option<PathBuf> {
    executable_candidates(stem)
        .iter()
        .map(|name| dir.join(name))
        .find(|candidate| candidate.is_file())
        .map(|candidate| absolutize(&candidate))
}

/// First `<entry>/<name>` that is a regular file, absolutized.
fn find_in_entries(entries: &[PathBuf], stem: &str) -> Option<PathBuf> {
    entries.iter().find_map(|entry| find_in_dir(entry, stem))
}

/// The authoritative `<stem>`: under the given home's `bin`
/// directory when a home was given, else the first candidate on
/// the supplied entries. Absence is a missing tool, never a
/// guess at another install.
fn locate_executable(
    home: Option<&Path>,
    home_env: &str,
    path_entries: &[PathBuf],
    stem: &str,
    tool: &'static str,
    pin_version: &str,
) -> Result<PathBuf, CppToolchainError> {
    if let Some(home) = home {
        let bin = home.join("bin");
        return find_in_dir(&bin, stem).ok_or_else(|| {
            missing_tool(
                tool,
                format!(
                    "{stem} for pinned version {pin_version} not found under \
                     {home_env} {}; install the trusted tool",
                    bin.display()
                ),
            )
        });
    }
    find_in_entries(path_entries, stem).ok_or_else(|| {
        missing_tool(
            tool,
            format!(
                "pinned {stem} {pin_version} not found: no {home_env} given and no \
                 {stem} on the supplied PATH entries; install the trusted tool"
            ),
        )
    })
}

/// A tool that must live beside its suite anchor. Absence beside
/// the anchor is terminal; another copy elsewhere is never used.
fn sibling(
    anchor_bin: &Path,
    stem: &str,
    tool: &'static str,
    pin_version: &str,
    anchor_name: &str,
) -> Result<PathBuf, CppToolchainError> {
    find_in_dir(anchor_bin, stem).ok_or_else(|| {
        missing_tool(
            tool,
            format!(
                "{stem} for pinned version {pin_version} not found beside \
                 {anchor_name} at {}; install the trusted tool suite",
                anchor_bin.display()
            ),
        )
    })
}

fn run_version_probe(executable: &Path) -> Result<std::process::Output, io::Error> {
    Command::new(executable)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
}

/// `<name> version <token>` on the first output line, as printed
/// by `clang`, `clang++` (which reports as `clang`), `clang-format`,
/// `cmake`, and `ctest`.
fn parse_versioned_name(text: &str, name: &str) -> Option<String> {
    let mut tokens = text.lines().next()?.split_whitespace();
    if tokens.next()? != name || tokens.next()? != "version" {
        return None;
    }
    tokens.next().map(ToString::to_string)
}

/// `LLVM version <token>` on its own line, as printed by
/// `clang-tidy --version`.
fn parse_llvm_version(text: &str, _name: &str) -> Option<String> {
    for line in text.lines() {
        let mut tokens = line.split_whitespace();
        if tokens.next() == Some("LLVM") && tokens.next() == Some("version") {
            return tokens.next().map(ToString::to_string);
        }
    }
    None
}

/// A bare version token on its own line, as printed by
/// `ninja --version`.
fn parse_bare_version(text: &str, _name: &str) -> Option<String> {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .and_then(|line| line.split_whitespace().next().map(ToString::to_string))
}

/// Probe one executable against its pin. Spawn failure and
/// unreadable output are failures; a successful probe whose
/// version token differs from the pin is a mismatch. The probed
/// executable is never replaced by another candidate.
fn probe_pinned(
    executable: &Path,
    tool: &'static str,
    name: &str,
    parse_name: &str,
    expected: &str,
    parse: fn(&str, &str) -> Option<String>,
) -> Result<String, CppToolchainError> {
    let output = match run_version_probe(executable) {
        Ok(output) => output,
        Err(err) => {
            let status = if err.kind() == io::ErrorKind::NotFound {
                CppProbeStatus::MissingTool
            } else {
                CppProbeStatus::Failed
            };
            return Err(CppToolchainError::new(
                status,
                Some(tool),
                None,
                format!("could not start {name} at {}: {err}", executable.display()),
            ));
        }
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let observed = parse(&text, parse_name);
    let mismatch = |observed: Option<String>, reason: String| {
        CppToolchainError::new(
            CppProbeStatus::VersionMismatch,
            Some(tool),
            observed,
            reason,
        )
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
    if observed != expected {
        return Err(mismatch(
            Some(observed.clone()),
            format!(
                "{name} version {observed} at {} does not match the pinned version \
                 {expected}; install the trusted tool",
                executable.display()
            ),
        ));
    }
    Ok(observed)
}

#[cfg(test)]
#[path = "cpp_toolchain_tests.rs"]
mod tests;
