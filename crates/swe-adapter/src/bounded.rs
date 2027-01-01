//! Bounded direct spawning for planner-owned native measurements.
//!
//! Never uses a shell. stdout and stderr are drained on reader threads into
//! byte-capped captures, and a deadline kills the whole process tree. This is
//! separate from the product's v1 gate runner so existing v1 behavior stays
//! byte-for-byte unchanged.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// The one trusted Ruff check argv: `--isolated`, `--no-cache`, the
/// built-in rule selection, and absolute snapshot paths after `--`.
/// Shared by the v1 and bounded execution paths so argv cannot drift.
pub(crate) fn ruff_check_command(
    executable: &Path,
    snapshot_root: &Path,
    targets: &[PathBuf],
) -> Command {
    use crate::ruff::absolutize;
    let root = absolutize(snapshot_root);
    let argv_paths: Vec<PathBuf> = targets.iter().map(|target| root.join(target)).collect();
    let mut command = Command::new(executable);
    command
        .args(RUFF_TRUSTED_ARGV_FLAGS)
        .args(&argv_paths)
        .stdin(Stdio::null());
    command
}

/// Exact host environment key allowlist copied after `env_clear` for bounded
/// native probes and invokes; values are never published.
pub use crate::python::bounded::SCRUBBED_ENV_KEYS;

/// Exact `--select` argument shared by the trusted check argv and the
/// run-identity config contract digest. Compile-time checked against
/// [`crate::ruff::RUFF_RULES`] and [`crate::ruff::SELECT_ARG`] so neither
/// the rules nor the base select literal can drift.
pub const RUFF_SELECT_ARG: &str = "F401,RUF100";

const _: () = {
    let base = crate::ruff::SELECT_ARG.as_bytes();
    let joined = RUFF_SELECT_ARG.as_bytes();
    assert!(base.len() == joined.len());
    let mut k = 0;
    while k < joined.len() {
        assert!(base[k] == joined[k]);
        k += 1;
    }
    let first = crate::ruff::RUFF_RULES[0].as_bytes();
    let second = crate::ruff::RUFF_RULES[1].as_bytes();
    assert!(joined.len() == first.len() + 1 + second.len());
    let mut i = 0;
    while i < first.len() {
        assert!(joined[i] == first[i]);
        i += 1;
    }
    assert!(joined[first.len()] == b',');
    let mut j = 0;
    while j < second.len() {
        assert!(joined[first.len() + 1 + j] == second[j]);
        j += 1;
    }
};

/// Exact trusted check argv flags selected before `--`, shared by the v1 and
/// bounded Ruff paths and by the run-identity config contract digest.
/// Target version and rule selection come from the same consts used by the
/// format argv and rule set, so executed argv and digest cannot drift.
pub const RUFF_TRUSTED_ARGV_FLAGS: &[&str] = &[
    "check",
    "--isolated",
    "--no-cache",
    "--target-version",
    crate::ruff::TARGET_VERSION_ARG,
    "--select",
    RUFF_SELECT_ARG,
    "--output-format",
    "json",
    "--",
];

/// Exact trusted read-only format argv flags selected before `--`, shared by
/// `format_command` and the run-identity config contract digest.
pub const RUFF_FORMAT_TRUSTED_ARGV_FLAGS: &[&str] = &[
    "format",
    "--check",
    "--isolated",
    "--no-cache",
    "--target-version",
    crate::ruff::TARGET_VERSION_ARG,
    "--",
];

/// Caller/trusted bound for one bounded probe or invoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundedPolicy {
    pub timeout: Duration,
    pub output_cap_bytes: usize,
}

impl BoundedPolicy {
    pub fn is_valid(&self) -> bool {
        !self.timeout.is_zero() && self.output_cap_bytes > 0
    }
}

/// One finished bounded process. `timed_out` and `start_error` are distinct:
/// neither produces an exit code or payload that can be read as a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub start_error: Option<String>,
    pub truncated: bool,
}

struct Capture {
    kept: Vec<u8>,
    truncated: bool,
}

impl Capture {
    fn new(_cap: usize) -> Self {
        Self {
            kept: Vec::new(),
            truncated: false,
        }
    }

    fn push(&mut self, chunk: &[u8], cap: usize) {
        if self.kept.len() + chunk.len() <= cap {
            self.kept.extend_from_slice(chunk);
        } else {
            let remaining = cap.saturating_sub(self.kept.len());
            self.kept.extend_from_slice(&chunk[..remaining]);
            self.truncated = true;
        }
    }
}

/// Bounded channel gives backpressure to the reader thread so continuous
/// output cannot grow an unbounded queue while the main loop waits.
fn spawn_reader<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::sync_channel(4);
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if sender.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    receiver
}

/// Drain at most `slice`, so a stream of output can never starve the deadline
/// check in the caller's loop.
fn drain_for(
    receiver: &mpsc::Receiver<Vec<u8>>,
    capture: &mut Capture,
    cap: usize,
    closed: &mut bool,
    slice: Duration,
) {
    let until = Instant::now() + slice;
    while !*closed {
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match receiver.recv_timeout(remaining) {
            Ok(chunk) => capture.push(&chunk, cap),
            Err(mpsc::RecvTimeoutError::Timeout) => break,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                *closed = true;
                break;
            }
        }
    }
}

/// Kill the process tree rooted at `child`. Windows uses `taskkill /T /F` for
/// descendants and also kills the direct child; Unix kills the direct child.
fn kill_process_tree(pid: u32, child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
    #[cfg(not(windows))]
    {
        let _ = child.kill();
        let _ = child.wait();
        let _ = pid;
    }
}

/// Run one already-configured command directly, bounded by `policy`.
pub fn run_command_bounded(command: &mut Command, policy: &BoundedPolicy) -> BoundedOutput {
    let fail = |message: String| BoundedOutput {
        exit_code: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
        timed_out: false,
        start_error: Some(message),
        truncated: false,
    };
    if !policy.is_valid() {
        return fail("invalid bounded execution policy".into());
    }
    let mut child = match command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => return fail(format!("could not start process: {err}")),
    };
    let stdout_receiver = spawn_reader(child.stdout.take().expect("stdout piped"));
    let stderr_receiver = spawn_reader(child.stderr.take().expect("stderr piped"));
    let mut out = Capture::new(policy.output_cap_bytes);
    let mut err = Capture::new(policy.output_cap_bytes);
    let mut out_closed = false;
    let mut err_closed = false;
    let deadline = Instant::now() + policy.timeout;
    let mut timed_out = false;
    let mut exit_code = None;

    loop {
        drain_for(
            &stdout_receiver,
            &mut out,
            policy.output_cap_bytes,
            &mut out_closed,
            Duration::from_millis(20),
        );
        drain_for(
            &stderr_receiver,
            &mut err,
            policy.output_cap_bytes,
            &mut err_closed,
            Duration::from_millis(20),
        );
        if let Some(status) = child.try_wait().expect("wait on bounded child") {
            exit_code = status.code();
            break;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            kill_process_tree(child.id(), &mut child);
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    // Bounded drain grace only: a surviving grandchild holding a pipe must
    // never block the main thread indefinitely. If a reader stays open past
    // the grace, output is incomplete and reported as truncated.
    let grace = Duration::from_millis(250);
    let drain_until = Instant::now() + grace;
    while (!out_closed || !err_closed) && Instant::now() < drain_until {
        if !out_closed {
            drain_for(
                &stdout_receiver,
                &mut out,
                policy.output_cap_bytes,
                &mut out_closed,
                grace,
            );
        }
        if !err_closed {
            drain_for(
                &stderr_receiver,
                &mut err,
                policy.output_cap_bytes,
                &mut err_closed,
                grace,
            );
        }
        if !out_closed || !err_closed {
            thread::sleep(Duration::from_millis(10));
        }
    }
    let tail_unknown = !out_closed || !err_closed;

    BoundedOutput {
        exit_code: if timed_out { None } else { exit_code },
        stdout: out.kept,
        stderr: err.kept,
        timed_out,
        start_error: None,
        truncated: out.truncated || err.truncated || tail_unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn noisy_command() -> Command {
        let mut command =
            Command::new(std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into()));
        command.args([
            "/C",
            "for /L %i in (1,1,200000) do @echo continuous-output-chunk",
        ]);
        command
    }

    #[cfg(not(windows))]
    fn noisy_command() -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "while true; do echo continuous-output-chunk; done"]);
        command
    }

    #[test]
    fn continuous_output_hits_deadline_and_output_cap() {
        let policy = BoundedPolicy {
            timeout: Duration::from_millis(200),
            output_cap_bytes: 64,
        };
        let start = Instant::now();
        let output = run_command_bounded(&mut noisy_command(), &policy);
        assert!(
            output.timed_out,
            "deadline must stop continuous output: {output:?}"
        );
        assert!(
            output.truncated,
            "capped output must be reported truncated: {output:?}"
        );
        assert!(output.stdout.len() <= policy.output_cap_bytes);
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
