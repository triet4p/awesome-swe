//! Scrubbed `git` process construction and observed start counting.

use std::env;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static GIT_PROCESS_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Number of `git` subprocesses started through this module since process start.
/// Used by native materialization to report observed process counts.
pub fn observed_git_processes() -> u64 {
    GIT_PROCESS_COUNTER.load(Ordering::Relaxed)
}

pub(crate) fn git_command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);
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
    for (key, _) in env::vars_os() {
        let key = key.to_string_lossy();
        if key.starts_with("GIT_CONFIG_KEY_") || key.starts_with("GIT_CONFIG_VALUE_") {
            cmd.env_remove(key.as_ref());
        }
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdin(Stdio::null());
    cmd
}

/// Start one scrubbed `git` process and count the attempt.
pub(crate) fn spawn(dir: &Path, args: &[&str]) -> std::io::Result<Output> {
    GIT_PROCESS_COUNTER.fetch_add(1, Ordering::Relaxed);
    git_command(dir).args(args).output()
}
