//! Fresh per-snapshot build preparation for the C++ floor:
//! scratch materialization, probed-CMake configure, and
//! compilation-database loading.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use swe_adapter::cpp_compile_db::{
    CppCompileDatabase, CppCompileDbExpectation, load_compile_database,
};
use swe_adapter::cpp_toolchain::CppToolchain;
use swe_policy::cpp_floor::CppFloor;

use super::{CONFIGURE_TIMEOUT, CppFloorContext, PreparedFloor};
use crate::tree_materialize::materialize_tree_at_oid;

static SCRATCH_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Scratch directory beside the shared snapshot, unique to
/// this evaluation: concurrent checks in one process must
/// never share a materialized tree or build path.
pub(super) fn unique_scratch(snapshot_root: &Path, name: &str) -> PathBuf {
    let parent = snapshot_root.parent().unwrap_or(snapshot_root);
    let counter = SCRATCH_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    parent.join(format!(
        ".aw-swe-{name}-{}-{counter}-{nanos}",
        std::process::id()
    ))
}

fn posix(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

enum SpawnOutcome {
    Finished {
        exit_code: Option<i32>,
        stderr: Vec<u8>,
    },
    TimedOut,
    StartFailed(String),
}

/// Spawn `command`, kill it at `timeout`, and collect its
/// stderr through reader threads so a verbose child cannot
/// deadlock on a full pipe.
fn run_with_timeout(command: &mut Command, timeout: Duration) -> SpawnOutcome {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => return SpawnOutcome::StartFailed(err.to_string()),
    };
    let stderr_reader = child.stderr.take().map(|mut pipe| {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            let _ = sender.send(bytes);
        });
        receiver
    });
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
                return SpawnOutcome::StartFailed(err.to_string());
            }
        }
    };
    let stderr = stderr_reader
        .and_then(|receiver| receiver.recv_timeout(Duration::from_millis(250)).ok())
        .unwrap_or_default();
    SpawnOutcome::Finished { exit_code, stderr }
}

/// The CMake source directory of one snapshot: the declared
/// recipe's own directory inside it. Collection identity
/// ties a build tree to exactly this root.
pub(super) fn recipe_source_dir(snapshot_root: &Path, floor: &CppFloor) -> PathBuf {
    let recipe_dir = Path::new(&floor.recipe)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    snapshot_root.join(recipe_dir)
}

/// Configure one materialized snapshot with the probed CMake
/// and the pinned generator, exporting the compilation
/// database into `build_dir`. The source directory is the
/// declared recipe's directory inside this snapshot; the
/// compilers are the probed executables, never candidate
/// choices. Running the recipe is the declared authority's
/// own step — the head snapshot is materialized from git
/// objects into scratch, and a configure failure is
/// incompleteness for every database-dependent leg.
/// The resource compiler CMake needs to enable the Windows
/// Clang platform, when the environment does not already
/// provide one: `rc` on `PATH` is CMake's own search and
/// needs no help, so only the probed suite's sibling
/// `llvm-rc` is offered explicitly.
fn discovered_rc_compiler(toolchain: &CppToolchain) -> Option<PathBuf> {
    if std::env::var_os("RC").is_some_and(|value| !value.is_empty()) {
        return None;
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        let on_path = std::env::split_paths(&path_var)
            .any(|dir| dir.join("rc.exe").is_file() || dir.join("rc").is_file());
        if on_path {
            return None;
        }
    }
    let bin = toolchain.clangxx_executable().parent()?;
    for name in ["llvm-rc.exe", "llvm-rc"] {
        let candidate = bin.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn configure_build(
    toolchain: &CppToolchain,
    snapshot_root: &Path,
    floor: &CppFloor,
    build_dir: &Path,
) -> Result<(), String> {
    let source_dir = recipe_source_dir(snapshot_root, floor);
    let mut command = Command::new(toolchain.cmake_executable());
    command
        .arg("-S")
        .arg(&source_dir)
        .arg("-B")
        .arg(build_dir)
        .arg("-G")
        .arg(toolchain.generator())
        .arg(format!(
            "-DCMAKE_MAKE_PROGRAM={}",
            posix(toolchain.ninja_executable())
        ))
        .arg(format!(
            "-DCMAKE_C_COMPILER={}",
            posix(toolchain.clang_executable())
        ))
        .arg(format!(
            "-DCMAKE_CXX_COMPILER={}",
            posix(toolchain.clangxx_executable())
        ))
        .arg("-DCMAKE_EXPORT_COMPILE_COMMANDS=ON");
    if let Some(rc) = discovered_rc_compiler(toolchain) {
        command.arg(format!("-DCMAKE_RC_COMPILER={}", posix(&rc)));
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    match run_with_timeout(&mut command, CONFIGURE_TIMEOUT) {
        SpawnOutcome::StartFailed(reason) => {
            Err(format!("cmake configure could not start: {reason}"))
        }
        SpawnOutcome::TimedOut => Err(format!(
            "cmake configure timed out after {}ms; no database was read",
            CONFIGURE_TIMEOUT.as_millis()
        )),
        SpawnOutcome::Finished { exit_code, stderr } => {
            if exit_code == Some(0) {
                Ok(())
            } else {
                let detail = String::from_utf8_lossy(&stderr);
                let mut lines: Vec<&str> = detail
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect();
                let tail = lines.split_off(lines.len().saturating_sub(3));
                let detail = if tail.is_empty() {
                    "no stderr".to_string()
                } else {
                    tail.join(" | ")
                };
                let detail = detail.as_str();
                Err(format!(
                    "cmake configure failed (exit {exit_code:?}): {detail}"
                ))
            }
        }
    }
}

/// Materialize one side's tree and configure it into the
/// shared scratch `build_dir`; returns the snapshot root,
/// the build tree, and the loaded database, or the first
/// failure as the side's incompleteness reason. Both sides
/// configure into the same build path (sequentially, after
/// the previous side's database is loaded and its build tree
/// removed): entry directories then spell identically on
/// both sides, which is what pairs equal configurations
/// across snapshots in the include-graph evaluation.
pub(super) fn prepare_side(
    ctx: &CppFloorContext<'_>,
    toolchain: &CppToolchain,
    prepared: &PreparedFloor,
    oid: &str,
    name: &str,
    build_dir: &Path,
) -> Result<(PathBuf, PathBuf, CppCompileDatabase), String> {
    let snapshot_root = unique_scratch(ctx.changeset.snapshot.root(), name);
    let _ = std::fs::remove_dir_all(&snapshot_root);
    let _ = std::fs::remove_dir_all(build_dir);
    materialize_tree_at_oid(ctx.cwd, oid, &snapshot_root)
        .map_err(|err| format!("cannot materialize the {name} snapshot: {err}"))?;
    configure_build(toolchain, &snapshot_root, &prepared.floor, build_dir)
        .map_err(|err| format!("{name} snapshot: {err}"))?;
    let database = load_compile_database(
        toolchain,
        &CppCompileDbExpectation {
            database_path: build_dir.join("compile_commands.json"),
            build_dir: build_dir.to_path_buf(),
            source_root: snapshot_root.clone(),
        },
    )
    .map_err(|err| format!("{name} compilation database: {err}"))?;
    Ok((snapshot_root, build_dir.to_path_buf(), database))
}
