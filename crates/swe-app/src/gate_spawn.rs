//! Bounded direct spawning for one declared gate: no shell,
//! byte-capped stdout/stderr capture on reader threads, and a
//! deadline kill of the whole process tree.

use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Retained bytes per output stream; excess is drained and dropped.
pub(crate) const OUTPUT_CAP_BYTES: usize = 64 * 1024;
/// How long pipe draining may linger after the gate process exits
/// or is killed, in case a surviving grandchild holds a pipe.
const DRAIN_GRACE: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub(crate) struct SpawnFailure {
    pub(crate) message: String,
    pub(crate) not_found: bool,
}

#[derive(Debug)]
pub(crate) struct BoundedRun {
    pub(crate) exit_code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) truncated: bool,
    pub(crate) timed_out: bool,
    pub(crate) spawn_failure: Option<SpawnFailure>,
}

struct Capture {
    kept: Vec<u8>,
    total: u64,
}

impl Capture {
    fn push(&mut self, chunk: &[u8]) {
        self.total += chunk.len() as u64;
        let room = OUTPUT_CAP_BYTES.saturating_sub(self.kept.len());
        if room > 0 {
            self.kept.extend_from_slice(&chunk[..chunk.len().min(room)]);
        }
    }

    fn truncated(&self) -> bool {
        self.total > OUTPUT_CAP_BYTES as u64
    }
}

fn spawn_chunk_reader<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if sender.send(buffer[..count].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    receiver
}

fn drain_available(receiver: &mpsc::Receiver<Vec<u8>>, capture: &mut Capture, closed: &mut bool) {
    loop {
        match receiver.try_recv() {
            Ok(chunk) => capture.push(&chunk),
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => {
                *closed = true;
                break;
            }
        }
    }
}

/// Kill the whole process tree rooted at `child`.
///
/// Unix: the gate is spawned as a process-group leader, so the
/// deadline kill signals the negative pid (the group). Windows:
/// `taskkill /PID <pid> /T /F` terminates the tree by enumeration.
/// The direct child is killed as a fallback in every case. This
/// relies on no extra crate and no Job Object handle plumbing;
/// a grandchild created in the instant around the deadline is a
/// documented residual risk of the `taskkill` enumeration.
fn kill_process_tree(pid: u32, child: &mut Child) {
    #[cfg(windows)]
    {
        use std::path::PathBuf;

        let taskkill = {
            let from_root = std::env::var_os("SystemRoot")
                .map(|root| PathBuf::from(root).join("System32").join("taskkill.exe"))
                .filter(|path| path.is_file());
            from_root
                .unwrap_or_else(|| PathBuf::from("taskkill"))
                .to_string_lossy()
                .into_owned()
        };
        let _ = Command::new(taskkill)
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Spawn one program directly (never a shell), drain stdout and
/// stderr on reader threads into byte-capped captures, and wait
/// under a deadline. On timeout the whole process tree is killed
/// and reaped. Reader threads stream chunks; after the process
/// ends, draining lingers only for [`DRAIN_GRACE`] so a surviving
/// grandchild holding a pipe cannot extend the wait.
pub(crate) fn run_bounded(
    program: &Path,
    args: &[String],
    cwd: &Path,
    envs: &[(String, OsString)],
    timeout: Duration,
) -> BoundedRun {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .envs(
            envs.iter()
                .map(|(name, value)| (name.as_str(), value.clone())),
        );
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            return BoundedRun {
                exit_code: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
                truncated: false,
                timed_out: false,
                spawn_failure: Some(SpawnFailure {
                    not_found: err.kind() == std::io::ErrorKind::NotFound,
                    message: err.to_string(),
                }),
            };
        }
    };
    let pid = child.id();
    let stdout_rx = child.stdout.take().map(spawn_chunk_reader);
    let stderr_rx = child.stderr.take().map(spawn_chunk_reader);
    let mut stdout_cap = Capture {
        kept: Vec::new(),
        total: 0,
    };
    let mut stderr_cap = Capture {
        kept: Vec::new(),
        total: 0,
    };
    let mut stdout_closed = stdout_rx.is_none();
    let mut stderr_closed = stderr_rx.is_none();
    let started = Instant::now();
    let mut timed_out = false;
    let exit_code = loop {
        if let Some(rx) = &stdout_rx {
            drain_available(rx, &mut stdout_cap, &mut stdout_closed);
        }
        if let Some(rx) = &stderr_rx {
            drain_available(rx, &mut stderr_cap, &mut stderr_closed);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    kill_process_tree(pid, &mut child);
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                kill_process_tree(pid, &mut child);
                let _ = child.wait();
                break None;
            }
        }
    };
    let grace_deadline = Instant::now() + DRAIN_GRACE;
    while !(stdout_closed && stderr_closed) && Instant::now() < grace_deadline {
        if let Some(rx) = &stdout_rx {
            drain_available(rx, &mut stdout_cap, &mut stdout_closed);
        }
        if let Some(rx) = &stderr_rx {
            drain_available(rx, &mut stderr_cap, &mut stderr_closed);
        }
        if !(stdout_closed && stderr_closed) {
            thread::sleep(Duration::from_millis(2));
        }
    }
    BoundedRun {
        truncated: stdout_cap.truncated() || stderr_cap.truncated(),
        exit_code,
        timed_out,
        stdout: stdout_cap.kept,
        stderr: stderr_cap.kept,
        spawn_failure: None,
    }
}
