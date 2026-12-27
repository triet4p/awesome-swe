//! Filtered, read-only Git commands used by snapshot views.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use crate::git::{self, GitError, Result};

pub(crate) fn run_git(dir: &Path, operation: &str, args: &[&str]) -> Result<Vec<u8>> {
    let mut command = git::git_command(dir);
    command.env("GIT_OPTIONAL_LOCKS", "0");
    let output = command.args(args).output()?;
    if !output.status.success() {
        return Err(GitError::Git {
            operation: operation.to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(output.stdout)
}

pub(crate) fn run_git_with_input(
    dir: &Path,
    operation: &str,
    args: &[&str],
    input: &[u8],
) -> Result<Vec<u8>> {
    let mut command = git::git_command(dir);
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let mut stdin = child.stdin.take().expect("Git stdin is piped");
    let write_result = stdin.write_all(input);
    drop(stdin);
    if let Err(err) = write_result {
        let _ = child.wait();
        return Err(GitError::Io(err));
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(GitError::Git {
            operation: operation.to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(output.stdout)
}

/// Compute the Git blob object name for exact bytes without writing an
/// object or applying any configured clean filter.
pub(crate) fn hash_blob_bytes(dir: &Path, bytes: &[u8]) -> Result<String> {
    let output = run_git_with_input(
        dir,
        "hash-object --no-filters --stdin",
        &["hash-object", "--no-filters", "--stdin"],
        bytes,
    )?;
    let oid = String::from_utf8(output).map_err(|err| GitError::Git {
        operation: "hash-object --no-filters --stdin".to_string(),
        stderr: format!("Git returned a non-UTF-8 object name: {err}"),
    })?;
    let oid = oid.trim().to_string();
    if oid.is_empty() || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(GitError::Git {
            operation: "hash-object --no-filters --stdin".to_string(),
            stderr: format!("Git returned an invalid object name {oid:?}"),
        });
    }
    Ok(oid)
}
