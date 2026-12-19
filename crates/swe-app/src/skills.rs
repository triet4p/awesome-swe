//! Skills bundle install: read a versioned bundle from a local
//! source directory, write its files under the user's skills
//! directory, and record what was installed in a marker file the
//! the status check can later judge drift against.
//!
//! The bundle contract is fixed at both boundaries. The default
//! bundle is embedded in the binary (see [`default_bundle`]); an
//! explicit source directory holds `bundle.json`
//! (`{"version": "...", "files": ["<relative path>", ...]}`)
//! plus the listed payload files. The
//! reader resolves and validates that source; the writer
//! re-validates every path and byte set it is handed, so an
//! embedded bundle goes through the same checks as a loaded one.
//! Installation writes payload files first and the marker last:
//! a failed install never leaves a success marker behind, and
//! files that are not part of the bundle are never touched.

use std::collections::BTreeSet;
use std::env;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub mod default_bundle;
pub mod status;

#[cfg(test)]
mod schema_docs_tests;
#[cfg(test)]
mod tests;

/// Marker file written into the skills directory after a
/// successful install: bundle version plus one SHA-256 per file.
pub const MARKER_FILE: &str = ".aw-swe-skills.json";
/// Manifest a bundle source directory must carry.
pub const BUNDLE_MANIFEST_FILE: &str = "bundle.json";

/// One payload file of a bundle: a bundle-relative path and its
/// exact bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFile {
    pub path: String,
    pub content: Vec<u8>,
}

/// A validated bundle ready to install: its own version (from the
/// source manifest, never borrowed from a default) and payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub version: String,
    pub files: Vec<BundleFile>,
}

/// One installed file as recorded in the marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledFile {
    pub path: String,
    pub sha256: String,
}

/// What an install wrote: the bundle version, the destination
/// directory, and the per-file record now held by the marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    pub version: String,
    pub dest_dir: PathBuf,
    pub files: Vec<InstalledFile>,
}

/// Why an install did not happen. Every variant is a refusal
/// with a reason; none of them falls back to another source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    /// The explicit source does not exist.
    SourceNotFound(PathBuf),
    /// The explicit source exists but is not a directory.
    SourceNotDirectory(PathBuf),
    /// The explicit source names a URL, which this build does
    /// not fetch.
    UnsupportedSource(String),
    /// The source manifest is unreadable or malformed.
    ManifestInvalid(String),
    /// The bundle itself breaks the contract (bad version,
    /// empty or duplicated inventory, a path escaping its root,
    /// a missing payload file).
    InvalidBundle(String),
    /// The source home directory cannot be resolved.
    HomeNotFound,
    /// A filesystem operation failed.
    Io(String),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::SourceNotFound(path) => {
                write!(f, "bundle source `{}` does not exist", path.display())
            }
            InstallError::SourceNotDirectory(path) => {
                write!(f, "bundle source `{}` is not a directory", path.display())
            }
            InstallError::UnsupportedSource(source) => write!(
                f,
                "bundle source `{source}` is a URL; this build installs from a \
                 local bundle directory only"
            ),
            InstallError::ManifestInvalid(detail) => {
                write!(f, "invalid bundle manifest: {detail}")
            }
            InstallError::InvalidBundle(detail) => write!(f, "invalid bundle: {detail}"),
            InstallError::HomeNotFound => {
                write!(
                    f,
                    "cannot resolve the user home directory (`HOME`/`USERPROFILE`)"
                )
            }
            InstallError::Io(detail) => write!(f, "install failed: {detail}"),
        }
    }
}

impl std::error::Error for InstallError {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleManifest {
    version: String,
    files: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    version: String,
    files: Vec<MarkerFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkerFile {
    path: String,
    sha256: String,
}

impl Marker {
    /// Parse and validate marker bytes. This is the single
    /// validation site for the marker schema: a non-blank
    /// version, a non-empty strictly sorted inventory of
    /// normalized bundle-relative paths, and lowercase SHA-256
    /// hex digests. Anything else is an invalid marker, never
    /// a clean install.
    fn parse(bytes: &[u8]) -> Result<Marker, String> {
        let marker: Marker =
            serde_json::from_slice(bytes).map_err(|err| format!("cannot parse marker: {err}"))?;
        marker.validate()?;
        Ok(marker)
    }

    fn validate(&self) -> Result<(), String> {
        if self.version.trim().is_empty() {
            return Err("marker version is empty".to_string());
        }
        if self.files.is_empty() {
            return Err("marker file list is empty".to_string());
        }
        let mut previous: Option<&str> = None;
        for file in &self.files {
            let (display, _) = bundle_relative_path(&file.path).map_err(|err| match err {
                InstallError::InvalidBundle(detail) => detail,
                other => other.to_string(),
            })?;
            if display != file.path {
                return Err(format!(
                    "marker file path `{}` is not in normalized form",
                    file.path
                ));
            }
            match previous {
                Some(prev) if prev == file.path.as_str() => {
                    return Err(format!("marker file list repeats `{}`", file.path));
                }
                Some(prev) if prev > file.path.as_str() => {
                    return Err("marker file list is not sorted".to_string());
                }
                _ => {}
            }
            let digest_ok = file.sha256.len() == 64
                && file
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
            if !digest_ok {
                return Err(format!(
                    "marker file `{}` has an invalid sha256 digest",
                    file.path
                ));
            }
            previous = Some(&file.path);
        }
        Ok(())
    }
}

/// The user's home directory from the process environment:
/// `HOME` first, then `USERPROFILE`, ignoring empty values.
pub fn user_home() -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

/// The directory skills are installed into for a given home:
/// `<home>/.agents/skills`.
pub fn skills_dir(home: &Path) -> PathBuf {
    home.join(".agents").join("skills")
}

fn sha256_hex(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

fn io_error(context: &str, err: &std::io::Error) -> InstallError {
    InstallError::Io(format!("{context}: {err}"))
}

/// Remove a symlink standing at `target` so the following write
/// creates a regular file inside the destination instead of
/// following the link out of it. A missing or non-symlink target
/// is left alone.
fn remove_symlink_at(target: &Path) -> Result<(), InstallError> {
    if fs::symlink_metadata(target)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        fs::remove_file(target)
            .map_err(|err| io_error(&format!("cannot replace `{}`", target.display()), &err))?;
    }
    Ok(())
}

/// Validate one bundle-relative path and return its normalized
/// form: `/`-joined normal components. Absolute paths, parent or
/// current-directory components, backslash separators, and the
/// reserved manifest/marker names are rejected, so a validated
/// path can never escape the directory it is joined onto.
fn bundle_relative_path(raw: &str) -> Result<(String, PathBuf), InstallError> {
    let invalid = |reason: &str| InstallError::InvalidBundle(format!("file path `{raw}` {reason}"));
    if raw.is_empty() || raw.ends_with('/') {
        return Err(invalid("is not a file path"));
    }
    if raw.contains('\\') {
        return Err(invalid("uses a backslash separator; use `/`"));
    }
    let mut normalized = PathBuf::new();
    let mut display = String::new();
    for component in Path::new(raw).components() {
        let Component::Normal(part) = component else {
            return Err(invalid("is not a bundle-relative path"));
        };
        let part = part.to_string_lossy();
        if !display.is_empty() {
            display.push('/');
        }
        display.push_str(&part);
        normalized.push(part.as_ref());
    }
    if normalized.as_os_str().is_empty() {
        return Err(invalid("is not a file path"));
    }
    if normalized.components().count() == 1 {
        let name = normalized
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if name == MARKER_FILE || name == BUNDLE_MANIFEST_FILE {
            return Err(invalid("uses a reserved bundle file name"));
        }
    }
    Ok((display, normalized))
}

/// Writer-side bundle validation: version present, inventory
/// non-empty, every path bundle-relative and unique. Returns the
/// normalized `(display path, relative path, bytes)` triples.
type BundleFiles<'a> = Vec<(String, PathBuf, &'a [u8])>;

fn validate_bundle(bundle: &Bundle) -> Result<BundleFiles<'_>, InstallError> {
    if bundle.version.trim().is_empty() {
        return Err(InstallError::InvalidBundle(
            "bundle version is empty".to_string(),
        ));
    }
    if bundle.files.is_empty() {
        return Err(InstallError::InvalidBundle(
            "bundle file list is empty".to_string(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut entries = Vec::with_capacity(bundle.files.len());
    for file in &bundle.files {
        let (display, relative) = bundle_relative_path(&file.path)?;
        if !seen.insert(display.clone()) {
            return Err(InstallError::InvalidBundle(format!(
                "bundle file list repeats `{display}`"
            )));
        }
        entries.push((display, relative, file.content.as_slice()));
    }
    Ok(entries)
}

/// Read and validate a local bundle source directory. The
/// manifest names the version and the payload inventory; every
/// listed file must exist as a regular file inside the source
/// (a symlink resolving outside the source is rejected).
pub fn read_source_bundle(source: &Path) -> Result<Bundle, InstallError> {
    let metadata = fs::metadata(source).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            InstallError::SourceNotFound(source.to_path_buf())
        } else {
            io_error(
                &format!("cannot read bundle source `{}`", source.display()),
                &err,
            )
        }
    })?;
    if !metadata.is_dir() {
        return Err(InstallError::SourceNotDirectory(source.to_path_buf()));
    }
    let manifest_path = source.join(BUNDLE_MANIFEST_FILE);
    let manifest_bytes = fs::read(&manifest_path).map_err(|err| {
        InstallError::ManifestInvalid(format!("cannot read `{}`: {err}", manifest_path.display()))
    })?;
    let manifest: BundleManifest = serde_json::from_slice(&manifest_bytes).map_err(|err| {
        InstallError::ManifestInvalid(format!("cannot parse `{}`: {err}", manifest_path.display()))
    })?;
    let source_root = fs::canonicalize(source).map_err(|err| {
        io_error(
            &format!("cannot resolve bundle source `{}`", source.display()),
            &err,
        )
    })?;
    let mut files = Vec::with_capacity(manifest.files.len());
    for entry in &manifest.files {
        let (_, relative) = bundle_relative_path(entry)?;
        let payload_path = source.join(&relative);
        let resolved = fs::canonicalize(&payload_path).map_err(|err| {
            InstallError::InvalidBundle(format!("bundle file `{entry}` cannot be read: {err}"))
        })?;
        if !resolved.starts_with(&source_root) {
            return Err(InstallError::InvalidBundle(format!(
                "bundle file `{entry}` resolves outside the bundle source"
            )));
        }
        if !resolved.is_file() {
            return Err(InstallError::InvalidBundle(format!(
                "bundle file `{entry}` is not a regular file"
            )));
        }
        let content = fs::read(&resolved).map_err(|err| {
            InstallError::InvalidBundle(format!("bundle file `{entry}` cannot be read: {err}"))
        })?;
        files.push(BundleFile {
            path: entry.clone(),
            content,
        });
    }
    let bundle = Bundle {
        version: manifest.version,
        files,
    };
    // The reader and the writer share one validation, so a
    // bundle accepted here is exactly what the writer accepts.
    validate_bundle(&bundle)?;
    Ok(bundle)
}

/// Install an explicit local bundle source into `home`'s skills
/// directory. There is no fallback: a missing, malformed, or
/// URL source is an error and installs nothing.
pub fn install_from_source(source: &Path, home: &Path) -> Result<InstallOutcome, InstallError> {
    let source_text = source.to_string_lossy();
    if source_text.contains("://") {
        return Err(InstallError::UnsupportedSource(source_text.into_owned()));
    }
    let bundle = read_source_bundle(source)?;
    install_bundle(&bundle, home)
}

/// Install the default bundle embedded in this binary into
/// `home`'s skills directory. The payload ships inside the
/// binary at this binary's version, so no source tree and no
/// network are involved; it goes through the same
/// [`install_bundle`] path as an explicit source.
pub fn install_default(home: &Path) -> Result<InstallOutcome, InstallError> {
    install_bundle(&default_bundle::bundle(), home)
}

/// Install a validated bundle into `home`'s skills directory:
/// write every payload file, then the marker recording the
/// bundle version and each file's SHA-256. Files outside the
/// bundle are left exactly as they are.
pub fn install_bundle(bundle: &Bundle, home: &Path) -> Result<InstallOutcome, InstallError> {
    let entries = validate_bundle(bundle)?;
    let dest_dir = skills_dir(home);
    fs::create_dir_all(&dest_dir)
        .map_err(|err| io_error(&format!("cannot create `{}`", dest_dir.display()), &err))?;
    let dest_root = fs::canonicalize(&dest_dir)
        .map_err(|err| io_error(&format!("cannot resolve `{}`", dest_dir.display()), &err))?;

    let mut installed: Vec<InstalledFile> = Vec::with_capacity(entries.len());
    for (display, relative, content) in &entries {
        let target = dest_dir.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| io_error(&format!("cannot create `{}`", parent.display()), &err))?;
            let parent_root = fs::canonicalize(parent)
                .map_err(|err| io_error(&format!("cannot resolve `{}`", parent.display()), &err))?;
            if !parent_root.starts_with(&dest_root) {
                return Err(InstallError::InvalidBundle(format!(
                    "file `{display}` resolves outside the skills directory"
                )));
            }
        }
        remove_symlink_at(&target)?;
        fs::write(&target, content)
            .map_err(|err| io_error(&format!("cannot write `{}`", target.display()), &err))?;
        installed.push(InstalledFile {
            path: display.to_string(),
            sha256: sha256_hex(content),
        });
    }

    installed.sort_by(|a, b| a.path.cmp(&b.path));
    let marker = Marker {
        version: bundle.version.clone(),
        files: installed
            .iter()
            .map(|file| MarkerFile {
                path: file.path.clone(),
                sha256: file.sha256.clone(),
            })
            .collect(),
    };
    let marker_json = serde_json::to_string_pretty(&marker)
        .map_err(|err| InstallError::Io(format!("cannot encode the install marker: {err}")))?;
    let marker_path = dest_dir.join(MARKER_FILE);
    remove_symlink_at(&marker_path)?;
    fs::write(&marker_path, format!("{marker_json}\n"))
        .map_err(|err| io_error(&format!("cannot write `{}`", marker_path.display()), &err))?;

    Ok(InstallOutcome {
        version: bundle.version.clone(),
        dest_dir,
        files: installed,
    })
}
