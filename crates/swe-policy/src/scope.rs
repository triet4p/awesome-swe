//! Approved scope manifest, portable globs, and the path predicate.
//!
//! The caller supplies every input as snapshot data: the manifest, the
//! resolved base OID, the current plan text, and the changed paths (both
//! ends of rename/copy entries). This module never reads a repository or
//! candidate manifest on its own, so a diff cannot widen its own scope.

mod glob;
mod manifest;
mod output;
mod plan;
mod predicate;
mod seam;

pub use glob::{glob_matches, validate_glob, validate_posix_path};
pub use manifest::{ScopeExtension, ScopeManifest};
pub use output::{write_manifest_new, write_new};
pub use plan::plan_section_hash;
pub use predicate::{
    FindingKind, IncompleteReason, ScopeCheck, ScopeFinding, ScopeOutcome, ScopeVerdict,
    ScopeWarning, evaluate,
};
pub use seam::{
    parse_seam, parse_seam_for_uc, seam_to_toml_string, validate_seam, validate_seam_for_uc,
};
pub use swe_model::seam::{DerivedFrom, Seam};

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Errors that prevent producing or applying a scope manifest.
#[derive(Debug)]
pub enum ScopeError {
    InvalidTaskId(String),
    InvalidManifest(String),
    InvalidExtension(String),
    InvalidSeam(String),
    InvalidPath(String),
    InvalidGlob(String),
    UselessGlob(String),
    EmptyForbid,
    SectionNotFound(String),
    AmbiguousSection(String),
    AlreadyExists(PathBuf),
    SymlinkEscape(PathBuf),
    InvalidOutput(String),
    Io(io::Error),
}

impl ScopeError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidManifest(message.into())
    }
}

impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTaskId(v) => write!(f, "invalid task id: {v:?}"),
            Self::InvalidManifest(v) => write!(f, "invalid scope manifest: {v}"),
            Self::InvalidExtension(v) => write!(f, "invalid scope extension: {v}"),
            Self::InvalidSeam(v) => write!(f, "invalid seam: {v}"),
            Self::InvalidPath(v) => write!(f, "invalid repo-relative POSIX path: {v:?}"),
            Self::InvalidGlob(v) => write!(f, "invalid glob pattern: {v:?}"),
            Self::UselessGlob(v) => write!(f, "glob matches no path at base: {v:?}"),
            Self::EmptyForbid => write!(f, "forbid must not be empty"),
            Self::SectionNotFound(v) => write!(f, "plan section not found: {v:?}"),
            Self::AmbiguousSection(v) => write!(f, "plan section heading is not unique: {v:?}"),
            Self::AlreadyExists(v) => write!(f, "output already exists: {}", v.display()),
            Self::SymlinkEscape(v) => write!(f, "output path escapes via symlink: {}", v.display()),
            Self::InvalidOutput(v) => write!(f, "invalid output location: {v}"),
            Self::Io(e) => write!(f, "scope io error: {e}"),
        }
    }
}

impl std::error::Error for ScopeError {}

impl From<io::Error> for ScopeError {
    fn from(err: io::Error) -> Self {
        ScopeError::Io(err)
    }
}

#[cfg(test)]
mod tests;
