//! Spawning one trusted plugin bundle under its manifest
//! timeout: bare-interpreter resolution that never consults the
//! candidate tree, context JSON on stdin, result JSON on stdout,
//! stderr as log. The child is killed and reaped at the deadline.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use swe_verifier::wire::{ParsedResult, PluginContext, parse_result};

use super::plugin_bundle::PluginBundle;
/// Resolve the spawn argv's first element. A path-like argv0 is
/// the bundle's materialized path from the loader and passes
/// through; a bare interpreter name resolves on the host `PATH`
/// only through absolute entries outside the candidate
/// repository, so a `python` planted in the candidate tree (or
/// named by a relative `PATH` entry resolved against it) can
/// never be executed instead of the host interpreter.
fn resolve_argv0(arg0: &str, repo_root: &Path) -> Result<PathBuf, String> {
    if arg0.contains('/') || arg0.contains('\\') {
        return Ok(PathBuf::from(arg0));
    }
    resolve_bare_interpreter(arg0, repo_root, std::env::var_os("PATH").as_deref()).ok_or_else(
        || format!("bare interpreter {arg0:?} not found on PATH outside the candidate repository"),
    )
}

pub(crate) fn resolve_bare_interpreter(
    name: &str,
    repo_root: &Path,
    path_var: Option<&OsStr>,
) -> Option<PathBuf> {
    let path_var = path_var?;
    if name.is_empty() || name.contains('/') || name.contains('\\') {
        return None;
    }
    let root_canonical = repo_root.canonicalize().ok();
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() || !dir.is_absolute() {
            continue;
        }
        if dir == repo_root || dir.starts_with(repo_root) {
            continue;
        }
        if let (Some(root), Ok(canonical)) = (&root_canonical, dir.canonicalize())
            && (canonical == *root || canonical.starts_with(root))
        {
            continue;
        }
        for candidate in interpreter_candidates(name) {
            let path = dir.join(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(windows)]
fn interpreter_candidates(name: &str) -> Vec<String> {
    let mut candidates = vec![name.to_string()];
    if !name.contains('.') {
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        for ext in pathext.split(';') {
            let ext = ext.trim();
            if !ext.is_empty() {
                candidates.push(format!("{name}{ext}"));
            }
        }
    }
    candidates
}

#[cfg(not(windows))]
fn interpreter_candidates(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

pub(crate) enum TurnOutcome {
    Result {
        parsed: ParsedResult,
        stderr: String,
    },
    Timeout,
    SpawnFailed(String),
    Exited {
        code: Option<i32>,
        stderr: String,
    },
    Unfinished,
}

pub(crate) fn spawn_turn(
    bundle: &PluginBundle,
    repo_root: &Path,
    context: &PluginContext,
) -> TurnOutcome {
    let argv = bundle.resolved_command();
    let Some((arg0, rest)) = argv.split_first() else {
        return TurnOutcome::SpawnFailed(format!(
            "plugin {} declares an empty command",
            bundle.name
        ));
    };
    let program = match resolve_argv0(arg0, repo_root) {
        Ok(program) => program,
        Err(detail) => {
            return TurnOutcome::SpawnFailed(format!("plugin {}: {detail}", bundle.name));
        }
    };
    let input = match serde_json::to_string(context) {
        Ok(input) => input,
        Err(err) => {
            return TurnOutcome::SpawnFailed(format!(
                "plugin {}: cannot serialize its context: {err}",
                bundle.name
            ));
        }
    };
    let mut command = Command::new(program);
    command
        .args(rest)
        .current_dir(repo_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("PYTHONPATH");
    let timeout = Duration::from_millis(bundle.manifest.timeout_ms.max(1));
    match run_with_timeout(&mut command, input.as_bytes(), timeout) {
        SpawnOutcome::Finished {
            exit_code: Some(0),
            stdout,
            stderr,
        } => TurnOutcome::Result {
            parsed: parse_result(&String::from_utf8_lossy(&stdout)),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        },
        SpawnOutcome::Finished {
            exit_code, stderr, ..
        } => TurnOutcome::Exited {
            code: exit_code,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        },
        SpawnOutcome::TimedOut => TurnOutcome::Timeout,
        SpawnOutcome::StartFailed(message) => TurnOutcome::SpawnFailed(message),
        SpawnOutcome::OutputUnfinished => TurnOutcome::Unfinished,
    }
}

enum SpawnOutcome {
    Finished {
        exit_code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    TimedOut,
    StartFailed(String),
    OutputUnfinished,
}

/// Spawn `command`, feed `input` on stdin, and wait under a
/// deadline, draining both pipes on threads so a full pipe
/// cannot deadlock the wait. On timeout the child is killed and
/// reaped; reader threads are detached rather than joined, so
/// no grandchild still holding a pipe can extend the wait.
fn run_with_timeout(command: &mut Command, input: &[u8], timeout: Duration) -> SpawnOutcome {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => return SpawnOutcome::StartFailed(err.to_string()),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let data = input.to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&data);
            let _ = stdin.flush();
        });
    }
    let stdout_reader = child.stdout.take().map(spawn_reader);
    let stderr_reader = child.stderr.take().map(spawn_reader);
    let started = Instant::now();
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return SpawnOutcome::TimedOut;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return SpawnOutcome::StartFailed(err.to_string());
            }
        }
    };
    let collect = |receiver: Option<mpsc::Receiver<Vec<u8>>>| {
        receiver.and_then(|r| r.recv_timeout(Duration::from_millis(250)).ok())
    };
    match (collect(stdout_reader), collect(stderr_reader)) {
        (Some(stdout), Some(stderr)) => SpawnOutcome::Finished {
            exit_code,
            stdout,
            stderr,
        },
        _ => SpawnOutcome::OutputUnfinished,
    }
}

fn spawn_reader<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = reader.read_to_end(&mut buffer);
        let _ = sender.send(buffer);
    });
    receiver
}
