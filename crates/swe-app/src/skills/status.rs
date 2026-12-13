//! Status for an installed skills directory: judge the files
//! the install marker recorded, and nothing else. Re-reading
//! the marker and rehashing the recorded paths reports a clean
//! install or drift by path without modifying any bytes.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::{MARKER_FILE, Marker, bundle_relative_path, sha256_hex, skills_dir};

#[cfg(test)]
mod tests;

/// Per-path result of judging an install against its marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    /// Bundle version recorded in the marker.
    pub version: String,
    /// Directory the marker judges files under.
    pub dest_dir: PathBuf,
    /// Marker file that was read.
    pub marker_path: PathBuf,
    /// Recorded paths whose installed bytes still hash to the
    /// recorded digest.
    pub matched: Vec<String>,
    /// Recorded paths whose current bytes differ, or that no
    /// longer resolve to a regular file inside the directory.
    pub edited: Vec<String>,
    /// Recorded paths that are gone.
    pub missing: Vec<String>,
}

impl StatusReport {
    /// True only when every recorded path still matches.
    pub fn is_clean(&self) -> bool {
        self.edited.is_empty() && self.missing.is_empty()
    }
}

/// Outcome of a status check. A missing or invalid marker is
/// a first-class outcome and is never reported clean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusOutcome {
    /// Every recorded file matches the marker.
    Clean(StatusReport),
    /// The marker is valid but recorded files differ or are gone.
    Drifted(StatusReport),
    /// No marker exists in the skills directory.
    MarkerMissing { marker_path: PathBuf },
    /// A marker exists but cannot be read or fails validation.
    MarkerInvalid {
        marker_path: PathBuf,
        detail: String,
    },
}

impl StatusOutcome {
    /// True only for a valid marker whose files all match.
    pub fn is_clean(&self) -> bool {
        matches!(self, StatusOutcome::Clean(_))
    }
}

/// Judge `home`'s installed skills directory against the
/// marker left by the last install. Only marker-listed paths
/// are examined: files outside the marker are neither drift
/// nor managed. This check never writes, installs, or
/// rewrites the marker, so payload bytes left newer than the
/// marker by an interrupted install simply report drift.
pub fn status(home: &Path) -> StatusOutcome {
    let dest_dir = skills_dir(home);
    let marker_path = dest_dir.join(MARKER_FILE);
    let marker_bytes = match fs::read(&marker_path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return StatusOutcome::MarkerMissing { marker_path };
        }
        Err(err) => {
            return StatusOutcome::MarkerInvalid {
                marker_path: marker_path.clone(),
                detail: format!("cannot read `{}`: {err}", marker_path.display()),
            };
        }
    };
    let marker = match Marker::parse(&marker_bytes) {
        Ok(marker) => marker,
        Err(detail) => {
            return StatusOutcome::MarkerInvalid {
                marker_path,
                detail,
            };
        }
    };

    let dest_root = fs::canonicalize(&dest_dir).unwrap_or_else(|_| dest_dir.clone());
    let mut report = StatusReport {
        version: marker.version.clone(),
        dest_dir: dest_dir.clone(),
        marker_path,
        matched: Vec::new(),
        edited: Vec::new(),
        missing: Vec::new(),
    };
    for file in &marker.files {
        let Ok((_, relative)) = bundle_relative_path(&file.path) else {
            report.edited.push(file.path.clone());
            continue;
        };
        let target = dest_dir.join(&relative);
        let resolved = match fs::canonicalize(&target) {
            Ok(resolved) => resolved,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                report.missing.push(file.path.clone());
                continue;
            }
            Err(_) => {
                report.edited.push(file.path.clone());
                continue;
            }
        };
        if !resolved.starts_with(&dest_root) || !resolved.is_file() {
            report.edited.push(file.path.clone());
            continue;
        }
        match fs::read(&resolved) {
            Ok(content) if sha256_hex(&content) == file.sha256 => {
                report.matched.push(file.path.clone());
            }
            _ => report.edited.push(file.path.clone()),
        }
    }

    if report.is_clean() {
        StatusOutcome::Clean(report)
    } else {
        StatusOutcome::Drifted(report)
    }
}
