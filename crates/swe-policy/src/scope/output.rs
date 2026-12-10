use super::glob::validate_posix_path;
use super::{ScopeError, ScopeManifest};
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// Write `bytes` to `relative` inside an approved scratch root, creating
/// parent directories as needed. Refuses absolute/`..` escapes, any
/// symlink component under the root, and any existing output file.
pub fn write_new(
    approved_scratch: &Path,
    relative: &str,
    bytes: &[u8],
) -> Result<PathBuf, ScopeError> {
    validate_posix_path(relative)?;
    let root = approved_scratch.canonicalize().map_err(|e| {
        ScopeError::InvalidOutput(format!("scratch root {}: {e}", approved_scratch.display()))
    })?;
    if !root.is_dir() {
        return Err(ScopeError::InvalidOutput(format!(
            "scratch root is not a directory: {}",
            root.display()
        )));
    }
    let segments: Vec<&str> = relative.split('/').collect();
    let (file, parents) = segments.split_last().expect("validated non-empty path");
    let mut dir = root.clone();
    for seg in parents {
        dir.push(seg);
        match fs::symlink_metadata(&dir) {
            Ok(md) if md.file_type().is_symlink() => {
                return Err(ScopeError::SymlinkEscape(dir.clone()));
            }
            Ok(md) if md.is_dir() => {}
            Ok(_) => {
                return Err(ScopeError::InvalidOutput(format!(
                    "{} is not a directory",
                    dir.display()
                )));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&dir).map_err(ScopeError::Io)?;
                if fs::symlink_metadata(&dir)
                    .map_err(ScopeError::Io)?
                    .file_type()
                    .is_symlink()
                {
                    return Err(ScopeError::SymlinkEscape(dir.clone()));
                }
            }
            Err(e) => return Err(ScopeError::Io(e)),
        }
    }
    let out = dir.join(file);
    if fs::symlink_metadata(&out).is_ok() {
        return Err(ScopeError::AlreadyExists(out));
    }
    let mut handle = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&out)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                ScopeError::AlreadyExists(out.clone())
            } else {
                ScopeError::Io(e)
            }
        })?;
    handle.write_all(bytes).map_err(ScopeError::Io)?;
    Ok(out)
}

/// Write a manifest under `.swe/scope/` inside the approved scratch root.
/// Never overwrites an existing manifest.
pub fn write_manifest_new(
    approved_scratch: &Path,
    manifest: &ScopeManifest,
) -> Result<PathBuf, ScopeError> {
    manifest.validate_structure()?;
    let bytes = manifest.to_toml_string()?;
    write_new(
        approved_scratch,
        &manifest.manifest_path(),
        bytes.as_bytes(),
    )
}
