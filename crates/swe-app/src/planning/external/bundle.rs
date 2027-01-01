//! Trusted base-bundle loading, head-view materialization, and bounded
//! environment binding. All scratch files stay under the caller's scratch
//! root; no head or worktree executable is ever resolved or spawned.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::gate_spawn::{BoundedRun, OUTPUT_CAP_BYTES, SpawnFailure};

use sha2::{Digest, Sha256};
use swe_context::git::SnapshotBlobKind;
use swe_verifier::manifest::parse_manifest;
use swe_verifier::wire::{PROTOCOL_MAJOR, PluginFileInfo};

use super::git_read::{GitReadMeter, git_bytes, read_blob_at_oid};
use super::types::{ExternalContract, FullDiff, OfferedFiles, PermittedExternal};
use crate::protected_inputs::plugin_bundle::{BundleFile, BundleRule, PluginBundle, resolve_arg};
use crate::protected_inputs::plugin_lifecycle::{lang_of, python_imports, sha256_hex};
use crate::protected_inputs::plugin_spawn::resolve_bare_interpreter;
use crate::tree_materialize::{MaterializeStats, materialize_tree_at_oid_counted};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) fn sha256_text(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['/', '\\'])
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

pub(super) fn unique_dir(root: &Path, label: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(root).map_err(|err| format!("cannot create scratch root: {err}"))?;
    for _ in 0..100 {
        let counter = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!("external-{label}-{}-{counter}", std::process::id()));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("cannot create scratch dir: {err}")),
        }
    }
    Err("could not allocate a unique scratch directory".into())
}

/// Head blob information for paths matched by the trusted contract's `applies`
/// patterns. Both ends of a rename/copy are tested against the patterns;
/// unreadable, missing, or non-regular blobs are extraction errors and never
/// turn into an empty offer.
pub(super) fn offered_from_diff(
    repo: &Path,
    diff: &FullDiff,
    applies: &[String],
    meter: Option<&GitReadMeter>,
) -> (OfferedFiles, Vec<String>) {
    use swe_policy::scope::glob_matches;

    let mut offered = BTreeMap::new();
    let mut errors = Vec::new();
    for entry in &diff.entries {
        let matched = entry
            .old_path
            .as_deref()
            .is_some_and(|old| applies.iter().any(|pattern| glob_matches(pattern, old)))
            || applies
                .iter()
                .any(|pattern| glob_matches(pattern, &entry.path));
        if !matched || entry.status == swe_context::scope_diff::ScopeStatus::Deleted {
            continue;
        }
        let path = &entry.path;
        let blob = match offered_blob(repo, &diff.head, path, meter) {
            Ok(Some(blob)) => blob,
            Ok(None) => {
                errors.push(format!(
                    "external-head-missing: {path} is absent at head {}",
                    diff.head
                ));
                continue;
            }
            Err(err) => {
                errors.push(format!(
                    "external-head-unreadable: cannot read {path} at head {}: {err}",
                    diff.head
                ));
                continue;
            }
        };
        if blob.kind != SnapshotBlobKind::Regular {
            errors.push(format!(
                "external-head-nonregular: {path} is not a regular file at head {}",
                diff.head
            ));
            continue;
        }
        let lang = lang_of(path);
        offered.insert(
            path.clone(),
            PluginFileInfo {
                imports: if lang == "python" {
                    python_imports(&blob.content)
                } else {
                    Vec::new()
                },
                lang,
                size: blob.content.len() as u64,
                hash: sha256_hex(&blob.content),
            },
        );
    }
    (offered, errors)
}

fn offered_blob(
    repo: &Path,
    head: &str,
    path: &str,
    meter: Option<&GitReadMeter>,
) -> Result<Option<swe_context::git::SnapshotBlob>, String> {
    let Some(meter) = meter else {
        return swe_context::git::read_snapshot_blob_at_oid(repo, head, path)
            .map_err(|err| err.to_string());
    };
    read_blob_at_oid(repo, head, path, meter)
}

/// Materialized head tree in caller scratch, dropped on scope exit.
pub(super) struct HeadView {
    pub(super) root: PathBuf,
    pub(super) stats: MaterializeStats,
}

impl HeadView {
    pub(super) fn create(repo: &Path, scratch_root: &Path, head_oid: &str) -> Result<Self, String> {
        let root = unique_dir(scratch_root, "head")?;
        match materialize_tree_at_oid_counted(repo, head_oid, &root) {
            Ok(stats) => Ok(Self { root, stats }),
            Err(err) => {
                let _ = fs::remove_dir_all(&root);
                Err(err)
            }
        }
    }
}

impl Drop for HeadView {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Trusted plugin bundle loaded from the exact base commit and materialized
/// into caller scratch. The manifest, rules, and executable bytes are checked
/// against the contract digest before any spawn is possible.
pub(super) struct TrustedBundle {
    pub(super) bundle: PluginBundle,
    scratch: PathBuf,
}

impl Drop for TrustedBundle {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

pub(super) fn load_trusted_bundle(
    repo: &Path,
    contract: &ExternalContract,
    permitted: &PermittedExternal,
    scratch_root: &Path,
) -> Result<TrustedBundle, String> {
    let base_oid = &permitted.base_oid;
    if !is_full_oid(base_oid) {
        return Err("base OID must be a full commit OID".into());
    }
    let prefix = format!(".swe/plugins/{}/", contract.name);
    let raw = git_bytes(
        repo,
        &["ls-tree", "-r", "-z", "--full-tree", base_oid],
        None,
    )?;
    let mut entries: BTreeMap<String, String> = BTreeMap::new();
    for record in raw.split(|byte| *byte == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        if !record[tab + 1..].starts_with(prefix.as_bytes()) {
            continue;
        }
        let path = String::from_utf8(record[tab + 1..].to_vec())
            .map_err(|_| "non-UTF-8 path under the trusted plugin tree".to_string())?;
        let meta = String::from_utf8_lossy(&record[..tab]).into_owned();
        let mode = meta.split_whitespace().next().unwrap_or_default();
        if mode != "100644" && mode != "100755" {
            return Err(format!(
                "non-regular base entry {path} in trusted plugin tree"
            ));
        }
        let rel = path[prefix.len()..].to_string();
        if !safe_relative(&rel) {
            return Err(format!("unsafe plugin path {path:?}"));
        }
        entries.insert(rel, mode.to_string());
    }
    if entries.is_empty() {
        return Err(format!(
            "trusted plugin {} is absent at base {base_oid}",
            contract.name
        ));
    }
    if !entries.contains_key("plugin.toml") {
        return Err("trusted plugin manifest is absent at base".into());
    }
    let manifest_rel = "plugin.toml".to_string();
    let scratch = unique_dir(scratch_root, "bundle")?;
    let load = (|| -> Result<PluginBundle, String> {
        let mut files: Vec<BundleFile> = Vec::new();
        for (rel, mode) in &entries {
            let repo_path = format!("{prefix}{rel}");
            let blob = swe_context::git::read_snapshot_blob_at_oid(repo, base_oid, &repo_path)
                .map_err(|err| err.to_string())?
                .ok_or_else(|| format!("trusted plugin file {repo_path} is absent at base"))?;
            if blob.kind != swe_context::git::SnapshotBlobKind::Regular {
                return Err(format!("trusted plugin file {repo_path} is not regular"));
            }
            let materialized = scratch.join(rel);
            if let Some(parent) = materialized.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("cannot create bundle directory: {err}"))?;
            }
            fs::write(&materialized, &blob.content)
                .map_err(|err| format!("cannot materialize {repo_path}: {err}"))?;
            files.push(BundleFile {
                repo_path,
                plugin_rel: rel.clone(),
                content: blob.content,
                materialized,
                executable: mode == "100755",
            });
        }
        let manifest_bytes = &files
            .iter()
            .find(|file| file.plugin_rel == manifest_rel)
            .expect("manifest listed")
            .content;
        if sha256_text(manifest_bytes) != contract.contract_digest {
            return Err("base manifest bytes do not match the bound contract digest".into());
        }
        let parsed = parse_manifest(&String::from_utf8_lossy(manifest_bytes));
        if parsed.has_errors() || parsed.manifest.is_none() {
            return Err("base plugin manifest failed v1 validation".into());
        }
        let manifest = parsed.manifest.expect("checked above");
        if manifest.name != contract.name
            || manifest.protocol != PROTOCOL_MAJOR
            || manifest.applies != contract.applies
            || manifest.timeout_ms != contract.timeout_millis
        {
            return Err("base manifest differs from the bound trusted contract".into());
        }

        let mut rules: Vec<BundleRule> = Vec::new();
        for rule_rel in &manifest.rules {
            if !safe_relative(rule_rel) {
                return Err(format!("unsafe rule path {rule_rel:?}"));
            }
            let file = files
                .iter()
                .find(|file| file.plugin_rel == *rule_rel)
                .ok_or_else(|| format!("rule record {rule_rel} missing from base bundle"))?;
            rules.push(BundleRule {
                repo_path: file.repo_path.clone(),
                plugin_rel: rule_rel.clone(),
                content: file.content.clone(),
            });
        }

        if manifest.command.is_empty() || manifest.command != contract.argv {
            return Err("base manifest command differs from the bound trusted argv".into());
        }
        let bundle_dir = format!(".swe/plugins/{}", manifest.name);
        let mut command = Vec::with_capacity(manifest.command.len());
        let mut program = permitted.executable.clone();
        for (position, arg) in manifest.command.iter().enumerate() {
            if position == 0 && !arg.contains('/') && !arg.contains('\\') {
                let tool_dir = permitted
                    .executable
                    .parent()
                    .ok_or_else(|| "permitted executable has no parent".to_string())?;
                let resolved = resolve_bare_permitted(arg, tool_dir, &permitted.executable)
                    .ok_or_else(|| {
                        format!("bare interpreter {arg:?} not found in the permitted tool root")
                    })?;
                if !same_executable(&resolved, &permitted.executable) {
                    return Err("resolved argv[0] differs from the permitted executable".into());
                }
                command.push(program.to_string_lossy().into_owned());
            } else {
                let resolved = resolve_arg(&bundle_dir, &files, arg, position)
                    .map_err(|err| err.to_string())?;
                if position == 0 {
                    program = PathBuf::from(&resolved);
                }
                command.push(resolved);
            }
        }
        if !same_executable(&program, &permitted.executable) {
            return Err("resolved argv[0] differs from the permitted executable".into());
        }
        Ok(PluginBundle::from_parts(
            manifest.name.clone(),
            bundle_dir,
            format!("{prefix}{manifest_rel}"),
            manifest,
            files,
            rules,
            command,
        ))
    })();
    match load {
        Ok(bundle) => Ok(TrustedBundle { bundle, scratch }),
        Err(err) => {
            let _ = fs::remove_dir_all(&scratch);
            Err(err)
        }
    }
}

fn inside(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

fn same_executable(left: &Path, right: &Path) -> bool {
    left == right
        || match (left.canonicalize(), right.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

fn resolve_bare_permitted(name: &str, dir: &Path, permitted: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let candidates = {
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
    };
    #[cfg(not(windows))]
    let candidates = vec![name.to_string()];
    candidates
        .into_iter()
        .map(|candidate| dir.join(candidate))
        .find(|path| path.is_file() && same_executable(path, permitted))
}

/// Scrubbed PATH containing only absolute host entries outside the head view,
/// fixture repository, and scratch root.
pub(super) fn filtered_path(
    fixture_root: &Path,
    scratch_root: &Path,
    head_view: &Path,
) -> OsString {
    let kept: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| {
            std::env::split_paths(&value)
                .filter(|dir| {
                    dir.is_absolute()
                        && !dir.as_os_str().is_empty()
                        && !inside(dir, fixture_root)
                        && !inside(dir, scratch_root)
                        && !inside(dir, head_view)
                })
                .collect()
        })
        .unwrap_or_default();
    std::env::join_paths(kept).unwrap_or_default()
}

/// Resolve a declared gate argv[0] against the caller's exact permitted
/// executable, never against the head view or candidate tree.
pub(super) fn resolve_permitted_program(
    arg0: &str,
    head_view: &Path,
    fixture_root: &Path,
    scratch_root: &Path,
    permitted: &Path,
    path_var: &OsStr,
) -> Result<PathBuf, String> {
    let program = if arg0.contains('/') || arg0.contains('\\') {
        let path = Path::new(arg0);
        if !path.is_absolute() {
            return Err("relative gate argv[0] is refused".into());
        }
        path.to_path_buf()
    } else {
        resolve_bare_interpreter(arg0, head_view, Some(path_var))
            .ok_or_else(|| format!("gate argv[0] {arg0:?} not found on scrubbed PATH"))?
    };
    if inside(&program, head_view)
        || inside(&program, fixture_root)
        || inside(&program, scratch_root)
    {
        return Err("gate program resolves inside a candidate or scratch tree".into());
    }
    if !same_executable(&program, permitted) {
        return Err("resolved gate program differs from the permitted executable".into());
    }
    Ok(permitted.to_path_buf())
}

/// Interpreter startup, import-search, and module-loading variables. Never
/// forwarded into external spawns, even when a trusted contract names them:
/// `PYTHONPATH=.` would otherwise let a head-view module shadow stdlib/base
/// code despite `python -P`.
fn denied_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("PYTHON")
        || matches!(
            upper.as_str(),
            "NODE_PATH"
                | "NODE_OPTIONS"
                | "RUBYLIB"
                | "RUBYOPT"
                | "PERL5LIB"
                | "PERL5OPT"
                | "CLASSPATH"
                | "JAVA_TOOL_OPTIONS"
                | "JDK_JAVA_OPTIONS"
                | "GEM_PATH"
                | "GEM_HOME"
                | "LUA_PATH"
                | "LUA_CPATH"
                | "HOME"
                | "USERPROFILE"
                | "APPDATA"
                | "LOCALAPPDATA"
        )
        || upper.starts_with("R_LIBS")
}

/// Fixed, scrubbed environment allowlist: no candidate config, no interpreter
/// interference variables, only host PATH/PATHEXT and safe named caller env.
pub(super) fn scrubbed_env(
    fixture_root: &Path,
    scratch_root: &Path,
    head_view: &Path,
    names: &[String],
) -> Vec<(String, OsString)> {
    scrubbed_env_from(fixture_root, scratch_root, head_view, names, &|name| {
        std::env::var_os(name)
    })
}

fn scrubbed_env_from(
    fixture_root: &Path,
    scratch_root: &Path,
    head_view: &Path,
    names: &[String],
    lookup: &dyn Fn(&str) -> Option<OsString>,
) -> Vec<(String, OsString)> {
    let mut envs = vec![(
        "PATH".to_string(),
        filtered_path(fixture_root, scratch_root, head_view),
    )];
    #[cfg(windows)]
    if let Some(pathext) = lookup("PATHEXT") {
        envs.push(("PATHEXT".to_string(), pathext));
    }
    for name in names {
        if name == "PATH"
            || denied_env_name(name)
            || envs.iter().any(|(existing, _)| existing == name)
        {
            continue;
        }
        if let Some(value) = lookup(name) {
            envs.push((name.clone(), value));
        }
    }
    envs
}

/// Bounded direct spawn with context JSON on stdin. Uses the same output-cap,
/// deadline, and process-tree kill contract as `gate_spawn::run_bounded`, with
/// a caller-owned cap ceiling and no shell.
pub(super) fn run_bounded_stdin(
    program: &Path,
    args: &[String],
    cwd: &Path,
    envs: &[(String, OsString)],
    timeout: Duration,
    output_cap_bytes: usize,
    stdin_data: &[u8],
) -> BoundedRun {
    let cap = output_cap_bytes.min(OUTPUT_CAP_BYTES);
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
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
    if let Some(mut stdin) = child.stdin.take() {
        let data = stdin_data.to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&data);
            let _ = stdin.flush();
        });
    }
    let stdout_rx = child.stdout.take().map(chunk_reader);
    let stderr_rx = child.stderr.take().map(chunk_reader);
    let mut stdout_cap = Capture {
        kept: Vec::new(),
        total: 0,
        cap,
    };
    let mut stderr_cap = Capture {
        kept: Vec::new(),
        total: 0,
        cap,
    };
    let mut stdout_closed = stdout_rx.is_none();
    let mut stderr_closed = stderr_rx.is_none();
    let started = Instant::now();
    let mut timed_out = false;
    let exit_code = loop {
        drain(&stdout_rx, &mut stdout_cap, &mut stdout_closed);
        drain(&stderr_rx, &mut stderr_cap, &mut stderr_closed);
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    kill_tree(child.id(), &mut child);
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                kill_tree(child.id(), &mut child);
                let _ = child.wait();
                break None;
            }
        }
    };
    let grace = Instant::now() + Duration::from_millis(250);
    while !(stdout_closed && stderr_closed) && Instant::now() < grace {
        drain(&stdout_rx, &mut stdout_cap, &mut stdout_closed);
        drain(&stderr_rx, &mut stderr_cap, &mut stderr_closed);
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

struct Capture {
    kept: Vec<u8>,
    total: u64,
    cap: usize,
}

impl Capture {
    fn push(&mut self, chunk: &[u8]) {
        self.total += chunk.len() as u64;
        let room = self.cap.saturating_sub(self.kept.len());
        if room > 0 {
            self.kept.extend_from_slice(&chunk[..chunk.len().min(room)]);
        }
    }

    fn truncated(&self) -> bool {
        self.total > self.cap as u64
    }
}

fn chunk_reader<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<Vec<u8>> {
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

fn drain(receiver: &Option<mpsc::Receiver<Vec<u8>>>, capture: &mut Capture, closed: &mut bool) {
    let Some(receiver) = receiver else {
        *closed = true;
        return;
    };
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

fn kill_tree(pid: u32, child: &mut Child) {
    #[cfg(windows)]
    {
        let taskkill = std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("System32").join("taskkill.exe"))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| PathBuf::from("taskkill"));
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
#[cfg(test)]
#[path = "bundle_tests.rs"]
mod tests;
