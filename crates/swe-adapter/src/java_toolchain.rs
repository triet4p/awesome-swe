//! Trusted Java toolchain resolution: pin parsing, location, probing.
//!
//! The caller supplies the trusted Java pin lock text (read at the
//! base snapshot); this module parses the pinned JDK, Maven, and
//! plugin versions, locates that exact JDK and Maven, and probes
//! the executables found there. A verified [`JavaToolchain`]
//! carries the absolute executable paths that were probed plus the
//! exact local-repository artifact paths for the formatter, Error
//! Prone, and Surefire plugins, so format, compile, and stage runs
//! reuse the one probed set: the tool that was probed is the tool
//! that gets called, by the same stored path.
//!
//! Location is explicit and first-candidate authoritative. A
//! given JDK home (`JAVA_HOME`) or Maven home (`MAVEN_HOME` /
//! `M2_HOME`) is used as-is; only when no home is given does the
//! first `javac` / `mvn` on the supplied `PATH` entries win. A
//! version mismatch, a missing home executable, or a missing
//! pinned plugin artifact is terminal for that tool: resolution
//! never retries another candidate, never substitutes another
//! version, and never downloads anything. Plugin artifacts are
//! bound by their exact local-repository path (group, artifact,
//! and pinned version in both directory and file name); they have
//! no standalone version probe, so an absent pinned artifact is
//! reported as a missing component naming the plugin.
//!
//! Callers spawning Maven must set `JAVA_HOME` to
//! [`JavaToolchain::java_home`] so Maven runs on the probed JDK
//! rather than whatever the ambient environment points at.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ruff::absolutize;

/// The Java pin lock shipped with the product. [`embedded_pin`]
/// parses it, so checks and tooling share this one pin set.
pub const JAVA_FLOOR_LOCK: &str = include_str!("../../../tools/java-floor.lock");

/// Tool identity carried by a resolution failure, so a missing
/// JDK, a missing Maven, and a missing plugin artifact are
/// distinct cases for the caller, not one undifferentiated error.
pub const TOOL_JDK: &str = "jdk";
pub const TOOL_MAVEN: &str = "maven";
pub const TOOL_FORMATTER: &str = "formatter";
pub const TOOL_ERROR_PRONE: &str = "error_prone";
pub const TOOL_SUREFIRE: &str = "surefire";

/// Outcome kinds of Java toolchain resolution. `MissingTool`,
/// `VersionMismatch`, and `MissingComponent` are
/// required-incomplete signals for the caller, distinct from a
/// completed resolution; this layer never maps them (or a raw
/// native exit code) to a caller verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JavaProbeStatus {
    /// JDK/Maven absent at the authoritative location.
    MissingTool,
    /// A probed executable's version differs from the pin.
    VersionMismatch,
    /// A pinned plugin artifact is absent from the local repo.
    MissingComponent,
    /// Malformed pin or a probe that could not run.
    Failed,
}

impl JavaProbeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingTool => "missing_tool",
            Self::VersionMismatch => "version_mismatch",
            Self::MissingComponent => "missing_component",
            Self::Failed => "failed",
        }
    }
}

/// Why toolchain resolution failed. `tool` names the tool whose
/// resolution failed when one can be named; `observed` carries a
/// probed version token when one could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaToolchainError {
    pub status: JavaProbeStatus,
    pub tool: Option<&'static str>,
    pub observed: Option<String>,
    pub reason: String,
}

impl JavaToolchainError {
    fn new(
        status: JavaProbeStatus,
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
        Self::new(JavaProbeStatus::Failed, None, None, reason)
    }
}

impl std::fmt::Display for JavaToolchainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status.as_str(), self.reason)
    }
}

impl std::error::Error for JavaToolchainError {}

/// The trusted Java pins: one exact version token per tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaToolchainPin {
    pub jdk: String,
    pub maven: String,
    pub formatter: String,
    pub error_prone: String,
    pub surefire: String,
}

/// Parse a Java pin lock text: one `name = "version"` line per
/// pin, `#` comment lines allowed. Every pin (`jdk`, `maven`,
/// `formatter`, `error_prone`, `surefire`) must appear exactly
/// once with a single clean version token; unknown or duplicate
/// keys and malformed values are rejected so a malformed pin can
/// never silently widen a binding.
pub fn parse_java_pin_lock(text: &str) -> Result<JavaToolchainPin, JavaToolchainError> {
    let invalid =
        |message: String| JavaToolchainError::failed(format!("invalid Java pin lock: {message}"));
    let mut slots: [Option<String>; 5] = Default::default();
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
            "jdk" => &mut slots[0],
            "maven" => &mut slots[1],
            "formatter" => &mut slots[2],
            "error_prone" => &mut slots[3],
            "surefire" => &mut slots[4],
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
    let [jdk, maven, formatter, error_prone, surefire] = slots;
    let missing = |name: &str| invalid(format!("missing {name} pin"));
    Ok(JavaToolchainPin {
        jdk: jdk.ok_or_else(|| missing("jdk"))?,
        maven: maven.ok_or_else(|| missing("maven"))?,
        formatter: formatter.ok_or_else(|| missing("formatter"))?,
        error_prone: error_prone.ok_or_else(|| missing("error_prone"))?,
        surefire: surefire.ok_or_else(|| missing("surefire"))?,
    })
}

/// The pinned versions from the lock shipped with the product.
pub fn embedded_pin() -> Result<JavaToolchainPin, JavaToolchainError> {
    parse_java_pin_lock(JAVA_FLOOR_LOCK)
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
/// One verified Java toolchain: absolute JDK and Maven executable
/// paths probed against the pin, plus the exact local-repository
/// artifact path of each pinned plugin. Every path handed to a
/// later run is the path validated here; nothing is re-resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaToolchain {
    pub pin: JavaToolchainPin,
    jdk_home: PathBuf,
    maven_home: PathBuf,
    local_repo: PathBuf,
    java: PathBuf,
    javac: PathBuf,
    jdk_version: String,
    maven: PathBuf,
    maven_version: String,
    formatter_jar: PathBuf,
    error_prone_jar: PathBuf,
    surefire_jar: PathBuf,
}

impl JavaToolchain {
    /// Resolve and probe the pinned toolchain from the process
    /// environment (`JAVA_HOME`, `MAVEN_HOME` / `M2_HOME`, the
    /// default Maven local repository, then process `PATH`).
    pub fn resolve(pin: &JavaToolchainPin) -> Result<Self, JavaToolchainError> {
        let entries: Vec<PathBuf> = env::var_os("PATH")
            .map(|value| env::split_paths(&value).collect())
            .unwrap_or_default();
        let local_repo = detected_local_repo().unwrap_or_default();
        Self::resolve_with(
            pin,
            env_home("JAVA_HOME").as_deref(),
            env_home("MAVEN_HOME")
                .or_else(|| env_home("M2_HOME"))
                .as_deref(),
            &local_repo,
            &entries,
        )
    }

    /// Resolve and probe over explicit sources. A given JDK or
    /// Maven home is authoritative; the `PATH` entries are only
    /// consulted for a tool whose home was not given, and the
    /// first candidate there is probed once — a mismatch or a
    /// missing executable is an error, never a retry with another
    /// candidate and never a download.
    pub fn resolve_with(
        pin: &JavaToolchainPin,
        java_home: Option<&Path>,
        maven_home: Option<&Path>,
        local_repo: &Path,
        path_entries: &[PathBuf],
    ) -> Result<Self, JavaToolchainError> {
        // JDK first: `javac` locates the bin directory, `java`
        // must live beside it, and both must probe at the pin.
        let javac = locate_jdk_executable(java_home, path_entries)?;
        let jdk_bin = javac.parent().map(Path::to_path_buf).ok_or_else(|| {
            JavaToolchainError::new(
                JavaProbeStatus::Failed,
                Some(TOOL_JDK),
                None,
                format!(
                    "javac executable {} has no parent directory",
                    javac.display()
                ),
            )
        })?;
        let jdk_version = probe_pinned(&javac, TOOL_JDK, "javac", &pin.jdk, parse_named_version)?;
        let java = find_in_dir(&jdk_bin, "java").ok_or_else(|| {
            missing_tool(
                TOOL_JDK,
                format!(
                    "java for pinned JDK {} not found beside javac at {}; \
                     install the trusted JDK",
                    pin.jdk,
                    jdk_bin.display()
                ),
            )
        })?;
        let java_version = probe_pinned(&java, TOOL_JDK, "java", &pin.jdk, parse_named_version)?;
        debug_assert_eq!(java_version, jdk_version);

        // Maven next, probed at its own pin.
        let maven = locate_maven_executable(maven_home, path_entries, &pin.maven)?;
        let maven_version =
            probe_pinned(&maven, TOOL_MAVEN, "Maven", &pin.maven, parse_maven_version)?;

        // Plugin artifacts bind by exact local-repository path.
        let formatter_jar = plugin_artifact(
            local_repo,
            TOOL_FORMATTER,
            "com/google/googlejavaformat",
            "google-java-format",
            &pin.formatter,
        )?;
        let error_prone_jar = plugin_artifact(
            local_repo,
            TOOL_ERROR_PRONE,
            "com/google/errorprone",
            "error_prone_core",
            &pin.error_prone,
        )?;
        let surefire_jar = plugin_artifact(
            local_repo,
            TOOL_SUREFIRE,
            "org/apache/maven/plugins",
            "maven-surefire-plugin",
            &pin.surefire,
        )?;

        Ok(Self {
            pin: pin.clone(),
            jdk_home: jdk_bin.parent().map(Path::to_path_buf).unwrap_or_default(),
            maven_home: maven
                .parent()
                .and_then(Path::parent)
                .map(Path::to_path_buf)
                .unwrap_or_default(),
            local_repo: local_repo.to_path_buf(),
            java,
            javac,
            jdk_version,
            maven,
            maven_version,
            formatter_jar,
            error_prone_jar,
            surefire_jar,
        })
    }

    /// The JDK home of the probed JDK; set `JAVA_HOME` to this for
    /// Maven runs so they use the probed JDK, not an ambient one.
    pub fn java_home(&self) -> &Path {
        &self.jdk_home
    }

    /// The probed `java` executable (the exact path probed).
    pub fn java_executable(&self) -> &Path {
        &self.java
    }

    /// The probed `javac` executable (the exact path probed).
    pub fn javac_executable(&self) -> &Path {
        &self.javac
    }

    /// The probed JDK version token (the pin, once verified).
    pub fn jdk_version(&self) -> &str {
        &self.jdk_version
    }

    /// The probed `mvn` executable (the exact path probed).
    pub fn maven_executable(&self) -> &Path {
        &self.maven
    }

    /// The probed Maven version token (the pin, once verified).
    pub fn maven_version(&self) -> &str {
        &self.maven_version
    }

    /// The pinned formatter artifact (google-java-format jar).
    pub fn formatter_jar(&self) -> &Path {
        &self.formatter_jar
    }

    /// The pinned formatter version token.
    pub fn formatter_version(&self) -> &str {
        &self.pin.formatter
    }

    /// The pinned Error Prone artifact (`error_prone_core` jar).
    pub fn error_prone_jar(&self) -> &Path {
        &self.error_prone_jar
    }

    /// The pinned Error Prone version token.
    pub fn error_prone_version(&self) -> &str {
        &self.pin.error_prone
    }

    /// The pinned Surefire artifact (`maven-surefire-plugin` jar).
    pub fn surefire_jar(&self) -> &Path {
        &self.surefire_jar
    }

    /// The pinned Surefire version token.
    pub fn surefire_version(&self) -> &str {
        &self.pin.surefire
    }

    /// The Maven local repository the plugin artifacts were
    /// bound in.
    pub fn local_repo(&self) -> &Path {
        &self.local_repo
    }
}

fn missing_tool(tool: &'static str, reason: String) -> JavaToolchainError {
    JavaToolchainError::new(JavaProbeStatus::MissingTool, Some(tool), None, reason)
}

fn env_home(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(|value| absolutize(&PathBuf::from(value)))
}

/// The default-user Maven local repository (`~/.m2/repository`).
fn detected_local_repo() -> Option<PathBuf> {
    let home = env::var_os("USERPROFILE")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("HOME").filter(|value| !value.is_empty()))?;
    Some(
        absolutize(&PathBuf::from(home))
            .join(".m2")
            .join("repository"),
    )
}

fn executable_candidates(stem: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![
            format!("{stem}.cmd"),
            format!("{stem}.exe"),
            stem.to_string(),
        ]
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

/// The authoritative `javac`: under the given JDK home when one
/// was given, else the first `javac` on the supplied entries.
/// Absence is a missing JDK, never a guess at another install.
fn locate_jdk_executable(
    java_home: Option<&Path>,
    path_entries: &[PathBuf],
) -> Result<PathBuf, JavaToolchainError> {
    if let Some(home) = java_home {
        let bin = home.join("bin");
        return find_in_dir(&bin, "javac").ok_or_else(|| {
            missing_tool(
                TOOL_JDK,
                format!(
                    "javac for pinned JDK not found under JAVA_HOME {}; \
                     install the trusted JDK",
                    bin.display()
                ),
            )
        });
    }
    find_in_entries(path_entries, "javac").ok_or_else(|| {
        missing_tool(
            TOOL_JDK,
            "pinned JDK not found: no JAVA_HOME given and no javac on the \
             supplied PATH entries; install the trusted JDK"
                .to_string(),
        )
    })
}

/// The authoritative `mvn`: under the given Maven home when one
/// was given, else the first `mvn` on the supplied entries.
fn locate_maven_executable(
    maven_home: Option<&Path>,
    path_entries: &[PathBuf],
    pin_maven: &str,
) -> Result<PathBuf, JavaToolchainError> {
    if let Some(home) = maven_home {
        let bin = home.join("bin");
        return find_in_dir(&bin, "mvn").ok_or_else(|| {
            missing_tool(
                TOOL_MAVEN,
                format!(
                    "mvn for pinned Maven {pin_maven} not found under Maven home {}; \
                     install the trusted Maven",
                    bin.display()
                ),
            )
        });
    }
    find_in_entries(path_entries, "mvn").ok_or_else(|| {
        missing_tool(
            TOOL_MAVEN,
            format!(
                "pinned Maven {pin_maven} not found: no Maven home given and no mvn on \
                 the supplied PATH entries; install the trusted Maven"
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

fn parse_named_version(text: &str, name: &str) -> Option<String> {
    let mut tokens = text.lines().next()?.split_whitespace();
    (tokens.next()? == name).then(|| tokens.next().map(ToString::to_string))?
}

fn parse_maven_version(text: &str, _name: &str) -> Option<String> {
    for line in text.lines() {
        let mut tokens = line.split_whitespace();
        if tokens.next() == Some("Apache") && tokens.next() == Some("Maven") {
            return tokens.next().map(ToString::to_string);
        }
    }
    None
}

/// Probe one core executable against its pin. Spawn failure and
/// unreadable output are failures; a successful probe whose
/// version token differs from the pin is a mismatch. The probed
/// executable is never replaced by another candidate.
fn probe_pinned(
    executable: &Path,
    tool: &'static str,
    name: &str,
    expected: &str,
    parse: fn(&str, &str) -> Option<String>,
) -> Result<String, JavaToolchainError> {
    let output = match run_version_probe(executable) {
        Ok(output) => output,
        Err(err) => {
            let status = if err.kind() == io::ErrorKind::NotFound {
                JavaProbeStatus::MissingTool
            } else {
                JavaProbeStatus::Failed
            };
            return Err(JavaToolchainError::new(
                status,
                Some(tool),
                None,
                format!("could not start {name} at {}: {err}", executable.display()),
            ));
        }
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let observed = parse(&text, name);
    let mismatch = |observed: Option<String>, reason: String| {
        JavaToolchainError::new(
            JavaProbeStatus::VersionMismatch,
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

/// The exact local-repository artifact for one pinned plugin: a
/// non-empty regular file at
/// `<repo>/<group path>/<artifact>/<version>/<artifact>-<version>.jar`.
/// Anything else — including a different version sitting in the
/// cache — is a missing component; nothing is downloaded.
fn plugin_artifact(
    local_repo: &Path,
    tool: &'static str,
    group_path: &str,
    artifact: &str,
    version: &str,
) -> Result<PathBuf, JavaToolchainError> {
    let path = local_repo
        .join(group_path)
        .join(artifact)
        .join(version)
        .join(format!("{artifact}-{version}.jar"));
    let present = fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() > 0);
    if !present {
        return Err(JavaToolchainError::new(
            JavaProbeStatus::MissingComponent,
            Some(tool),
            None,
            format!(
                "{tool} artifact {artifact} {version} not found at {}; \
                 provision the pinned artifact in the Maven local repository \
                 (nothing was downloaded)",
                path.display()
            ),
        ));
    }
    Ok(absolutize(&path))
}

#[cfg(test)]
#[path = "java_toolchain_tests.rs"]
mod tests;
