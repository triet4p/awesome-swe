//! Trusted plugin bundles loaded from a resolved base commit.
//!
//! A plugin is a protected input: its manifest, rule records, and
//! every file it would execute are read from the tree of the base
//! commit named by a full OID, and materialized into a scratch
//! directory the candidate cannot reach. Discovery scans only that
//! tree, so a plugin present solely in the head tree or the
//! worktree is never loaded, and a head override, removal, or
//! rename never changes the loaded bytes. Any non-regular entry
//! inside a discovered plugin directory, any referenced file
//! missing at the base, and any command argument that names a
//! path outside the bundle fails the whole load: there is no
//! fallback to head or worktree content, and no partially trusted
//! bundle is returned.
//!
//! The loader consumes the versioned wire contract types from
//! `swe-verifier` and the protected-path classification from
//! `swe-policy`; it spawns nothing and judges no verdict. Keeping
//! the loaded bundles alive keeps their materialized files alive.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use swe_context::git::{self, SnapshotBlobKind};
use swe_policy::protected_inputs as classification;
use swe_policy::scope::validate_posix_path;
use swe_verifier::manifest::{PluginManifest, parse_manifest};
use swe_verifier::wire::WireDiagnostic;

/// Tree holding every trusted plugin directory.
pub const PLUGIN_TREE: &str = ".swe/plugins";

/// Manifest file name inside one plugin directory.
pub const MANIFEST_NAME: &str = "plugin.toml";

/// Why a base tree could not be loaded as trusted plugins. The
/// `code` is stable; `path` names the offending repository entry
/// when one exists. No head or worktree source is ever consulted
/// to recover from any of these failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBundleError {
    pub code: &'static str,
    pub path: Option<String>,
    pub message: String,
}

impl PluginBundleError {
    pub(crate) fn new(
        code: &'static str,
        path: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            path,
            message: message.into(),
        }
    }
}

impl fmt::Display for PluginBundleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for PluginBundleError {}

/// One regular file of a plugin bundle: its repository path at
/// the base, its path relative to the plugin directory, the exact
/// base bytes, and where those bytes were materialized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFile {
    pub repo_path: String,
    pub plugin_rel: String,
    pub content: Vec<u8>,
    pub materialized: PathBuf,
    /// Whether the base entry is an executable regular file
    /// (mode `100755`); the materialized copy carries the same
    /// bit where the platform supports it.
    pub executable: bool,
}

/// One rule record shipped by a plugin, loaded from the base tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRule {
    pub repo_path: String,
    pub plugin_rel: String,
    pub content: Vec<u8>,
}

/// One trusted plugin: the validated manifest, every regular file
/// under its directory at the base (manifest, rules, entrypoint,
/// helpers), the rule records it declares, and the command argv
/// with bundle files rewritten to their materialized paths.
#[derive(Debug, Clone)]
pub struct PluginBundle {
    pub name: String,
    pub dir: String,
    pub manifest_path: String,
    pub manifest: PluginManifest,
    pub files: Vec<BundleFile>,
    pub rules: Vec<BundleRule>,
    resolved_command: Vec<String>,
}

impl PluginBundle {
    /// The argv to spawn when this plugin runs: the interpreter
    /// as declared (a bare name for the host to resolve, or a
    /// bundle file rewritten to its materialized path) followed
    /// by the declared arguments, with every path-like argument
    /// rewritten to the bundle file it names at the base.
    pub fn resolved_command(&self) -> &[String] {
        &self.resolved_command
    }

    /// The bundle file at `plugin_rel`, relative to the plugin
    /// directory, if the base tree shipped one.
    pub fn file(&self, plugin_rel: &str) -> Option<&BundleFile> {
        self.files.iter().find(|file| file.plugin_rel == plugin_rel)
    }

    /// Assemble a bundle from already-resolved parts. The
    /// fixture-local author-test loader uses this so both loaders
    /// share one bundle shape, materialization, and spawn path;
    /// the caller owns materializing `files` and resolving the
    /// command with [`resolve_arg`].
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_parts(
        name: String,
        dir: String,
        manifest_path: String,
        manifest: PluginManifest,
        files: Vec<BundleFile>,
        rules: Vec<BundleRule>,
        resolved_command: Vec<String>,
    ) -> Self {
        Self {
            name,
            dir,
            manifest_path,
            manifest,
            files,
            rules,
            resolved_command,
        }
    }
}

/// Every trusted plugin discovered at one base commit, plus the
/// scratch root holding their materialized files. Dropping this
/// value removes the scratch root.
#[derive(Debug)]
pub struct TrustedPlugins {
    pub base_oid: String,
    pub bundles: Vec<PluginBundle>,
    scratch_root: PathBuf,
}

impl TrustedPlugins {
    /// The scratch directory the bundles were materialized into.
    /// It sits outside the candidate repository and is removed
    /// when this value drops.
    pub fn scratch_root(&self) -> &Path {
        &self.scratch_root
    }

    /// The bundle for one plugin name, if the base tree shipped it.
    pub fn bundle(&self, name: &str) -> Option<&PluginBundle> {
        self.bundles.iter().find(|bundle| bundle.name == name)
    }
}

impl Drop for TrustedPlugins {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch_root);
    }
}

/// The plugin-tree paths among `paths` that the protected-input
/// classification selects, sorted and deduplicated. Callers pass
/// every endpoint of each diff entry, so a rename/copy reports
/// both ends when either end sits under the plugin tree.
pub fn plugin_drift_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let prefix = format!("{PLUGIN_TREE}/");
    classification::protected_paths(paths)
        .into_iter()
        .filter(|path| path.starts_with(&prefix))
        .collect()
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>, PluginBundleError> {
    let mut command = Command::new("git");
    command.arg("-C").arg(root).args(args);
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
        command.env_remove(name);
    }
    for (key, _) in std::env::vars_os() {
        let key = key.to_string_lossy();
        if key.starts_with("GIT_CONFIG_KEY_") || key.starts_with("GIT_CONFIG_VALUE_") {
            command.env_remove(key.as_ref());
        }
    }
    command.env("GIT_CONFIG_NOSYSTEM", "1");
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.stdin(Stdio::null());
    let output = command.output().map_err(|err| {
        PluginBundleError::new(
            "plugin-tree-unreadable",
            None,
            format!("cannot run git {}: {err}", args.join(" ")),
        )
    })?;
    if !output.status.success() {
        return Err(PluginBundleError::new(
            "plugin-tree-unreadable",
            None,
            format!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(output.stdout)
}

struct TreeEntry {
    path: String,
    mode: String,
}

/// Every entry below the plugin tree in the tree of the resolved
/// base commit, from `ls-tree` output only. Paths outside the
/// tree are skipped on their raw bytes so unrelated entries are
/// never decoded.
fn plugin_tree_entries(cwd: &Path, base_oid: &str) -> Result<Vec<TreeEntry>, PluginBundleError> {
    let root = git::repo_root(cwd).map_err(|err| {
        PluginBundleError::new(
            "plugin-tree-unreadable",
            None,
            format!("cannot locate the repository containing {cwd:?}: {err}"),
        )
    })?;
    let raw = git_bytes(&root, &["ls-tree", "-r", "-z", "--full-tree", base_oid])?;
    let prefix = format!("{PLUGIN_TREE}/");
    let mut entries = Vec::new();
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
        let path = String::from_utf8(record[tab + 1..].to_vec()).map_err(|_| {
            PluginBundleError::new(
                "plugin-tree-unreadable",
                None,
                "the base tree holds a non-UTF-8 path under the plugin tree",
            )
        })?;
        let meta = String::from_utf8_lossy(&record[..tab]).into_owned();
        let mode = meta
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
        entries.push(TreeEntry { path, mode });
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

fn read_regular_at_base(
    cwd: &Path,
    base_oid: &str,
    path: &str,
) -> Result<Vec<u8>, PluginBundleError> {
    let blob = git::read_snapshot_blob_at_oid(cwd, base_oid, path)
        .map_err(|err| {
            PluginBundleError::new(
                "plugin-tree-unreadable",
                Some(path.to_string()),
                format!("cannot read {path:?} at base {base_oid}: {err}"),
            )
        })?
        .ok_or_else(|| {
            PluginBundleError::new(
                "plugin-missing",
                Some(path.to_string()),
                format!("{path:?} is missing at base {base_oid}"),
            )
        })?;
    if blob.kind != SnapshotBlobKind::Regular {
        return Err(PluginBundleError::new(
            "plugin-nonregular",
            Some(path.to_string()),
            format!("{path:?} is not a regular file at base {base_oid}"),
        ));
    }
    Ok(blob.content)
}

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn create_scratch_dir() -> Result<PathBuf, PluginBundleError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let counter = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aw-swe-plugin-bundle-{}-{counter}-{nanos}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(PluginBundleError::new(
                    "plugin-scratch",
                    None,
                    format!("cannot create {}: {err}", dir.display()),
                ));
            }
        }
    }
    Err(PluginBundleError::new(
        "plugin-scratch",
        None,
        "could not create a unique plugin bundle directory",
    ))
}

fn is_regular_mode(mode: &str) -> bool {
    mode == "100644" || mode == "100755"
}

pub(crate) fn materialize(file: &BundleFile) -> Result<(), PluginBundleError> {
    let dest = &file.materialized;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            PluginBundleError::new(
                "plugin-scratch",
                Some(file.repo_path.clone()),
                format!("cannot create {}: {err}", parent.display()),
            )
        })?;
    }
    let mut out = fs::File::create(dest).map_err(|err| {
        PluginBundleError::new(
            "plugin-scratch",
            Some(file.repo_path.clone()),
            format!("cannot write {}: {err}", dest.display()),
        )
    })?;
    out.write_all(&file.content).map_err(|err| {
        PluginBundleError::new(
            "plugin-scratch",
            Some(file.repo_path.clone()),
            format!("cannot write {}: {err}", dest.display()),
        )
    })?;
    if file.executable {
        set_executable(dest).map_err(|err| {
            PluginBundleError::new(
                "plugin-scratch",
                Some(file.repo_path.clone()),
                format!("cannot mark {} executable: {err}", dest.display()),
            )
        })?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// A scratch tree holding a materialized head tree, removed on
/// drop. The plugin spawn runs with this as its working
/// directory and context `repo`, so every byte it reads — the
/// offered files and the unchanged repository files a check
/// reads around them — comes from the named head tree, never
/// from the candidate working tree.
pub(crate) struct HeadView(pub(crate) PathBuf);

impl Drop for HeadView {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Create a fresh empty scratch directory for a head view. The
/// caller materializes the head tree into it; a failure anywhere
/// in materialization removes the scratch tree on drop, so no
/// partial view is ever handed to a spawn.
pub(crate) fn create_head_view() -> Result<HeadView, String> {
    let root = create_scratch_dir()
        .map_err(|err| format!("plugin-head-view: cannot create scratch directory: {err}"))?;
    Ok(HeadView(root))
}

/// Rewrite one declared command argument against the bundle. A
/// bundle file named relative to the plugin directory or by its
/// repository path becomes its materialized path. Position 0 may
/// instead be a bare interpreter name (no path separator, and no
/// file-name suffix: `python3.11` passes, `checks.py` does not —
/// a script must be a bundle file). From position 1 on, only flag
/// arguments (starting with `-`) pass through unmatched; every
/// other argument must name a bundle file. Anything else — a
/// plain-word script or module name, a bundle file missing at
/// the base, a parent escape, or an absolute form — fails
/// closed, because the spawn runs in a host-materialized tree
/// and an unmatched name could resolve to host or other
/// candidate content there.
pub(crate) fn resolve_arg(
    bundle_dir: &str,
    files: &[BundleFile],
    arg: &str,
    position: usize,
) -> Result<String, PluginBundleError> {
    let by_plugin_rel = files.iter().find(|file| file.plugin_rel == arg);
    let by_repo_path = files.iter().find(|file| file.repo_path == arg);
    if let Some(file) = by_plugin_rel.or(by_repo_path) {
        return Ok(file.materialized.to_string_lossy().into_owned());
    }
    let bare_interpreter =
        position == 0 && !arg.contains('/') && !arg.contains('\\') && !has_filename_suffix(arg);
    if arg.starts_with('-') || bare_interpreter {
        return Ok(arg.to_string());
    }
    let shown = if arg.starts_with(bundle_dir) {
        format!("{arg:?} is not shipped by the bundle at the base")
    } else {
        format!("{arg:?} does not name a file shipped by the bundle")
    };
    Err(PluginBundleError::new(
        "plugin-command-unresolved",
        Some(arg.to_string()),
        format!("plugin command argument {shown}; refusing to resolve it outside the base bundle"),
    ))
}

/// Whether `arg` ends in an alphabetic file-name suffix such as
/// `.py`: a script name, not a bare interpreter name. A purely
/// numeric suffix (`python3.11`) stays an interpreter name.
fn has_filename_suffix(arg: &str) -> bool {
    arg.rsplit_once('.').is_some_and(|(_, suffix)| {
        !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_alphabetic())
    })
}

fn load_one_plugin(
    cwd: &Path,
    base_oid: &str,
    scratch_root: &Path,
    dir_name: &str,
    entries: &[TreeEntry],
) -> Result<PluginBundle, PluginBundleError> {
    let dir = format!("{PLUGIN_TREE}/{dir_name}");
    let prefix = format!("{dir}/");
    let manifest_path = format!("{prefix}{MANIFEST_NAME}");

    let mut contained: Vec<&TreeEntry> = Vec::new();
    for entry in entries {
        if entry.path == dir || entry.path.starts_with(&prefix) {
            contained.push(entry);
        }
    }
    for entry in &contained {
        if !is_regular_mode(&entry.mode) {
            return Err(PluginBundleError::new(
                "plugin-nonregular",
                Some(entry.path.clone()),
                format!("{:?} is not a regular file at base {base_oid}", entry.path),
            ));
        }
        if !classification::is_protected_path(&entry.path) {
            return Err(PluginBundleError::new(
                "plugin-path-unprotected",
                Some(entry.path.clone()),
                format!(
                    "{:?} under {dir:?} is not classified as a protected input",
                    entry.path
                ),
            ));
        }
    }

    let manifest_bytes = read_regular_at_base(cwd, base_oid, &manifest_path)?;
    let manifest_text = String::from_utf8(manifest_bytes).map_err(|_| {
        PluginBundleError::new(
            "plugin-manifest-invalid",
            Some(manifest_path.clone()),
            format!("{manifest_path:?} is not valid UTF-8 at base {base_oid}"),
        )
    })?;
    let parsed = parse_manifest(&manifest_text);
    if parsed.has_errors() {
        let detail = parsed
            .diagnostics
            .iter()
            .filter(|diag| diag.is_error())
            .map(|diag: &WireDiagnostic| format!("{}: {}", diag.code, diag.message))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(PluginBundleError::new(
            "plugin-manifest-invalid",
            Some(manifest_path.clone()),
            format!("{manifest_path:?} at base {base_oid} is invalid: {detail}"),
        ));
    }
    let manifest = parsed.manifest.ok_or_else(|| {
        PluginBundleError::new(
            "plugin-manifest-invalid",
            Some(manifest_path.clone()),
            format!("{manifest_path:?} at base {base_oid} could not be parsed"),
        )
    })?;
    if manifest.name != dir_name {
        return Err(PluginBundleError::new(
            "plugin-name-mismatch",
            Some(manifest_path.clone()),
            format!(
                "manifest name {:?} does not match plugin directory {dir_name:?} at base {base_oid}",
                manifest.name
            ),
        ));
    }

    let mut files: Vec<BundleFile> = Vec::with_capacity(contained.len());
    for entry in &contained {
        let content = read_regular_at_base(cwd, base_oid, &entry.path)?;
        let plugin_rel = entry
            .path
            .strip_prefix(&prefix)
            .ok_or_else(|| {
                PluginBundleError::new(
                    "plugin-path-invalid",
                    Some(entry.path.clone()),
                    format!("{:?} is not below {dir:?}", entry.path),
                )
            })?
            .to_string();
        if validate_posix_path(&plugin_rel).is_err() {
            return Err(PluginBundleError::new(
                "plugin-path-invalid",
                Some(entry.path.clone()),
                format!("{:?} is not a normalized relative path", entry.path),
            ));
        }
        files.push(BundleFile {
            repo_path: entry.path.clone(),
            plugin_rel,
            content,
            materialized: scratch_root.join(&entry.path),
            executable: entry.mode == "100755",
        });
    }
    files.sort_by(|left, right| left.repo_path.cmp(&right.repo_path));

    let mut rules: Vec<BundleRule> = Vec::with_capacity(manifest.rules.len());
    for rule in &manifest.rules {
        let Some(file) = files.iter().find(|file| &file.plugin_rel == rule) else {
            let repo_path = format!("{prefix}{rule}");
            return Err(PluginBundleError::new(
                "plugin-missing",
                Some(repo_path),
                format!("declared rule {rule:?} is missing at base {base_oid}"),
            ));
        };
        rules.push(BundleRule {
            repo_path: file.repo_path.clone(),
            plugin_rel: file.plugin_rel.clone(),
            content: file.content.clone(),
        });
    }

    let mut resolved_command: Vec<String> = Vec::with_capacity(manifest.command.len());
    for (position, arg) in manifest.command.iter().enumerate() {
        resolved_command.push(resolve_arg(&dir, &files, arg, position)?);
    }

    let bundle = PluginBundle {
        name: manifest.name.clone(),
        dir: dir.clone(),
        manifest_path,
        manifest,
        files,
        rules,
        resolved_command,
    };
    for file in &bundle.files {
        materialize(file)?;
    }
    Ok(bundle)
}

/// Load every trusted plugin bundle from the tree of the resolved
/// base commit `base_oid` in the repository containing `cwd`.
///
/// `base_oid` must be a full commit OID (40 or 64 hex digits)
/// naming a commit in that repository; refs, short forms, and
/// `HEAD` inference are rejected, and the head tree and worktree
/// are never consulted. Discovery, manifest, rules, and code all
/// come from the base tree, and the bytes are materialized into
/// a scratch directory outside the candidate repository. The
/// first plugin that fails any check fails the whole load and
/// leaves no materialized bundle behind.
pub fn load_plugin_bundles(
    cwd: &Path,
    base_oid: &str,
) -> Result<TrustedPlugins, PluginBundleError> {
    if !is_full_oid(base_oid) {
        return Err(PluginBundleError::new(
            "plugin-base-invalid",
            None,
            format!(
                "plugin bundles require a full base commit OID (40 or 64 hex digits); got {base_oid:?}"
            ),
        ));
    }
    let entries = plugin_tree_entries(cwd, base_oid)?;
    let mut dirs: BTreeMap<String, ()> = BTreeMap::new();
    let manifest_suffix = format!("/{MANIFEST_NAME}");
    for entry in &entries {
        let Some(rest) = entry.path.strip_prefix(&format!("{PLUGIN_TREE}/")) else {
            continue;
        };
        let Some((name, _)) = rest.split_once('/') else {
            continue;
        };
        if entry.path == format!("{PLUGIN_TREE}/{name}{manifest_suffix}") {
            dirs.insert(name.to_string(), ());
        }
    }
    let scratch_root = create_scratch_dir()?;
    let loaded = load_bundles(cwd, base_oid, &scratch_root, &dirs, &entries);
    match loaded {
        Ok(bundles) => Ok(TrustedPlugins {
            base_oid: base_oid.to_string(),
            bundles,
            scratch_root,
        }),
        Err(err) => {
            let _ = fs::remove_dir_all(&scratch_root);
            Err(err)
        }
    }
}

fn load_bundles(
    cwd: &Path,
    base_oid: &str,
    scratch_root: &Path,
    dirs: &BTreeMap<String, ()>,
    entries: &[TreeEntry],
) -> Result<Vec<PluginBundle>, PluginBundleError> {
    let mut bundles = Vec::with_capacity(dirs.len());
    for dir_name in dirs.keys() {
        bundles.push(load_one_plugin(
            cwd,
            base_oid,
            scratch_root,
            dir_name,
            entries,
        )?);
    }
    Ok(bundles)
}

#[cfg(test)]
#[path = "plugin_bundle_tests.rs"]
mod tests;
