//! Read-only git access and per-view observation of the base delta.
//! Index entries and blob objects are read with
//! `ls-files`/`ls-tree`/`cat-file` under `GIT_OPTIONAL_LOCKS=0`, so
//! no clean filter runs, the index file is never refreshed, and no
//! ref moves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use swe_context::git::{repo_root, resolve_commit};
use swe_policy::scope::{ScopeManifest, glob_matches, validate_posix_path};

use super::types::{Context, Result, SnapshotError, View, sha256_hex};

// ---------------------------------------------------------------------------
// Read-only git access
// ---------------------------------------------------------------------------

fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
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
    command.env("GIT_NO_REPLACE_OBJECTS", "1");
    command.env("GIT_TERMINAL_PROMPT", "0");
    // Refuse optional index locks/refreshes: listing commands must
    // never rewrite the index file.
    command.env("GIT_OPTIONAL_LOCKS", "0");
    command.stdin(Stdio::null());
    let output = command.output().map_err(|err| {
        SnapshotError::new(
            "git-unreadable",
            format!("cannot run git {}: {err}", args.join(" ")),
        )
    })?;
    if !output.status.success() {
        return Err(SnapshotError::new(
            "git-unreadable",
            format!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(output.stdout)
}

pub(super) fn resolve_oid(root: &Path, rev: &str, field: &str) -> Result<String> {
    resolve_commit(root, rev).map_err(|err| {
        SnapshotError::new(
            "unresolved-ref",
            format!("{field} {rev:?} does not resolve: {err}"),
        )
    })
}

/// `(mode, blob_oid)` per path in the tree of a resolved commit.
fn ls_tree(root: &Path, commit_oid: &str) -> Result<BTreeMap<String, (String, String)>> {
    let raw = git_bytes(root, &["ls-tree", "-r", "-z", "--full-tree", commit_oid])?;
    let mut entries = BTreeMap::new();
    for record in raw.split(|byte| *byte == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            return Err(SnapshotError::new(
                "git-unreadable",
                "malformed ls-tree record",
            ));
        };
        let meta = String::from_utf8_lossy(&record[..tab]).into_owned();
        let mut fields = meta.split_whitespace();
        let (mode, object_type, blob_oid) = (
            fields.next().unwrap_or_default(),
            fields.next().unwrap_or_default(),
            fields.next().unwrap_or_default(),
        );
        let path = String::from_utf8(record[tab + 1..].to_vec())
            .map_err(|_| SnapshotError::new("non-utf8-path", "tree contains a non-UTF-8 path"))?;
        validate_posix_path(&path).map_err(|err| {
            SnapshotError::new("invalid-path", format!("tree path {path:?}: {err}"))
        })?;
        match (mode, object_type) {
            ("100644" | "100755" | "120000", "blob") => {}
            _ => {
                return Err(SnapshotError::new(
                    "unsupported-entry",
                    format!("path {path:?} has unsupported mode/type {mode} {object_type}"),
                ));
            }
        }
        entries.insert(path, (mode.to_string(), blob_oid.to_string()));
    }
    Ok(entries)
}

pub(super) fn blob_sha256(
    root: &Path,
    blob_oid: &str,
    cache: &mut BTreeMap<String, String>,
) -> Result<String> {
    if let Some(hash) = cache.get(blob_oid) {
        return Ok(hash.clone());
    }
    let bytes = git_bytes(root, &["cat-file", "blob", blob_oid])?;
    let hash = sha256_hex(&bytes);
    cache.insert(blob_oid.to_string(), hash.clone());
    Ok(hash)
}

fn utf8_paths(raw: &[u8], what: &str) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    for chunk in raw.split(|byte| *byte == 0) {
        if chunk.is_empty() {
            continue;
        }
        let path = String::from_utf8(chunk.to_vec()).map_err(|_| {
            SnapshotError::new("non-utf8-path", format!("{what} contains a non-UTF-8 path"))
        })?;
        validate_posix_path(&path).map_err(|err| {
            SnapshotError::new("invalid-path", format!("{what} path {path:?}: {err}"))
        })?;
        paths.push(path);
    }
    Ok(paths)
}

// ---------------------------------------------------------------------------
// Scope preparation
// ---------------------------------------------------------------------------

pub(super) struct Prepared {
    pub(super) root: PathBuf,
    pub(super) manifest: ScopeManifest,
    pub(super) manifest_digest: String,
    pub(super) base_oid: String,
    pub(super) base_tree: BTreeMap<String, (String, String)>,
}

/// Resolve the repository, read the approved manifest at the scope
/// commit, and load the base tree. The manifest's own base must
/// equal the context base; the candidate's manifest copy is never
/// consulted.
pub(super) fn prepare(cwd: &Path, ctx: &Context) -> Result<Prepared> {
    let root = repo_root(cwd).map_err(|err| {
        SnapshotError::new(
            "repo-unreadable",
            format!("cannot locate the repository: {err}"),
        )
    })?;
    let base_oid = resolve_oid(&root, &ctx.base_oid, "base_oid")?;
    let scope_oid = resolve_oid(&root, &ctx.scope.oid, "scope.oid")?;
    let manifest_path = format!(".swe/scope/{}.toml", ctx.scope.task);
    let blob = swe_context::git::read_snapshot_blob_at_oid(&root, &scope_oid, &manifest_path)
        .map_err(|err| {
            SnapshotError::new(
                "scope-unreadable",
                format!("cannot read the scope manifest: {err}"),
            )
        })?;
    let Some(blob) = blob else {
        return Err(SnapshotError::new(
            "scope-unreadable",
            format!("no scope manifest at {manifest_path:?} in the scope commit"),
        ));
    };
    if blob.kind != swe_context::git::SnapshotBlobKind::Regular {
        return Err(SnapshotError::new(
            "scope-unreadable",
            format!("scope manifest at {manifest_path:?} is not a regular file"),
        ));
    }
    let digest = sha256_hex(&blob.content);
    let text = String::from_utf8(blob.content)
        .map_err(|_| SnapshotError::new("invalid-manifest", "scope manifest is not valid UTF-8"))?;
    let manifest = ScopeManifest::parse(&text).map_err(|err| {
        SnapshotError::new(
            "invalid-manifest",
            format!("scope manifest is invalid: {err}"),
        )
    })?;
    if manifest.task != ctx.scope.task {
        return Err(SnapshotError::new(
            "invalid-context",
            format!(
                "scope task {:?} does not match the manifest task {:?}",
                ctx.scope.task, manifest.task
            ),
        ));
    }
    if manifest.base != base_oid {
        return Err(SnapshotError::new(
            "bad-base",
            format!(
                "manifest base {} does not match context base {base_oid}",
                manifest.base
            ),
        ));
    }
    let base_tree = ls_tree(&root, &base_oid)?;
    Ok(Prepared {
        root,
        manifest,
        manifest_digest: digest,
        base_oid,
        base_tree,
    })
}

// ---------------------------------------------------------------------------
// View observation: path -> Some((mode, sha256)) present, None absent
// ---------------------------------------------------------------------------

pub(super) type Observed = BTreeMap<String, Option<(String, String)>>;

/// `(in_scope, forbidden)` for one path under the approved manifest;
/// forbidden wins, mirroring the scope predicate: allow globs and
/// approved extension paths admit.
pub(super) fn classify(manifest: &ScopeManifest, path: &str) -> (bool, bool) {
    if manifest.forbid.iter().any(|g| glob_matches(g, path)) {
        return (false, true);
    }
    let in_scope = manifest.allow.iter().any(|g| glob_matches(g, path))
        || manifest
            .extensions
            .iter()
            .flat_map(|e| &e.paths)
            .any(|g| glob_matches(g, path));
    (in_scope, false)
}

fn observe_worktree(prepared: &Prepared) -> Result<Observed> {
    let root = &prepared.root;
    let cached = utf8_paths(&git_bytes(root, &["ls-files", "-z"])?, "index listing")?;
    let untracked = utf8_paths(
        &git_bytes(root, &["ls-files", "--others", "--exclude-standard", "-z"])?,
        "untracked listing",
    )?;
    let mut universe: BTreeSet<String> = prepared.base_tree.keys().cloned().collect();
    universe.extend(cached);
    universe.extend(untracked);
    // Ignored untracked files are invisible to the listing above, so
    // a brand-new in-scope file that happens to match .gitignore
    // would silently drop out of the candidate. Include ignored
    // paths only when the approved scope (or its forbid list) covers
    // them; out-of-scope ignored noise never becomes delta.
    let ignored_raw = git_bytes(
        root,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ],
    )?;
    for chunk in ignored_raw.split(|byte| *byte == 0) {
        if chunk.is_empty() || chunk.ends_with(b"/") {
            continue;
        }
        let path = String::from_utf8(chunk.to_vec()).map_err(|_| {
            SnapshotError::new("non-utf8-path", "ignored listing contains a non-UTF-8 path")
        })?;
        validate_posix_path(&path).map_err(|err| {
            SnapshotError::new(
                "invalid-path",
                format!("ignored listing path {path:?}: {err}"),
            )
        })?;
        let (in_scope, forbidden) = classify(&prepared.manifest, &path);
        if in_scope || forbidden {
            universe.insert(path);
        }
    }
    let mut observed = Observed::new();
    for path in universe {
        let abs = root.join(&path);
        let metadata = match std::fs::symlink_metadata(&abs) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                observed.insert(path, None);
                continue;
            }
            Err(err) => {
                return Err(SnapshotError::new(
                    "worktree-unreadable",
                    format!("cannot stat {path:?}: {err}"),
                ));
            }
        };
        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            let target = std::fs::read_link(&abs).map_err(|err| {
                SnapshotError::new(
                    "worktree-unreadable",
                    format!("cannot read link {path:?}: {err}"),
                )
            })?;
            #[cfg(unix)]
            let bytes = {
                use std::os::unix::ffi::OsStrExt;
                target.as_os_str().as_bytes().to_vec()
            };
            #[cfg(not(unix))]
            let bytes = target.to_string_lossy().into_owned().into_bytes();
            observed.insert(path, Some(("120000".to_string(), sha256_hex(&bytes))));
        } else if file_type.is_file() {
            let bytes = std::fs::read(&abs).map_err(|err| {
                SnapshotError::new(
                    "worktree-unreadable",
                    format!("cannot read {path:?}: {err}"),
                )
            })?;
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o111 != 0 {
                    "100755"
                } else {
                    "100644"
                }
            };
            #[cfg(not(unix))]
            let mode = "100644";
            observed.insert(path, Some((mode.to_string(), sha256_hex(&bytes))));
        } else {
            return Err(SnapshotError::new(
                "unsupported-entry",
                format!("path {path:?} is not a regular file or symlink in the worktree"),
            ));
        }
    }
    Ok(observed)
}

fn observe_index(prepared: &Prepared) -> Result<Observed> {
    let root = &prepared.root;
    let raw = git_bytes(root, &["ls-files", "-s", "-z"])?;
    let mut observed = Observed::new();
    let mut cache = BTreeMap::new();
    for record in raw.split(|byte| *byte == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            return Err(SnapshotError::new(
                "git-unreadable",
                "malformed ls-files record",
            ));
        };
        let meta = String::from_utf8_lossy(&record[..tab]).into_owned();
        let mut fields = meta.split_whitespace();
        let (mode, blob_oid) = (
            fields.next().unwrap_or_default(),
            fields.next().unwrap_or_default(),
        );
        let path = String::from_utf8(record[tab + 1..].to_vec())
            .map_err(|_| SnapshotError::new("non-utf8-path", "index contains a non-UTF-8 path"))?;
        validate_posix_path(&path).map_err(|err| {
            SnapshotError::new("invalid-path", format!("index path {path:?}: {err}"))
        })?;
        if observed.contains_key(&path) {
            return Err(SnapshotError::new(
                "ambiguous-index",
                format!("path {path:?} has multiple index stages (unmerged)"),
            ));
        }
        if !matches!(mode, "100644" | "100755" | "120000") {
            return Err(SnapshotError::new(
                "unsupported-entry",
                format!("staged path {path:?} has unsupported mode {mode}"),
            ));
        }
        // `cat-file blob` returns the staged object bytes exactly as
        // stored; clean filters ran when the blob was written, never
        // on this read.
        let hash = blob_sha256(root, blob_oid, &mut cache)?;
        observed.insert(path, Some((mode.to_string(), hash)));
    }
    for path in prepared.base_tree.keys() {
        observed.entry(path.clone()).or_insert(None);
    }
    Ok(observed)
}

fn observe_head(prepared: &Prepared, head_oid: &str) -> Result<Observed> {
    let root = &prepared.root;
    let tree = ls_tree(root, head_oid)?;
    let mut cache = BTreeMap::new();
    let mut observed = Observed::new();
    for (path, (mode, blob_oid)) in &tree {
        let hash = blob_sha256(root, blob_oid, &mut cache)?;
        observed.insert(path.clone(), Some((mode.clone(), hash)));
    }
    for path in prepared.base_tree.keys() {
        observed.entry(path.clone()).or_insert(None);
    }
    Ok(observed)
}

pub(super) fn observe_for_view(
    prepared: &Prepared,
    view: View,
    head_oid: &str,
) -> Result<Observed> {
    match view {
        View::Worktree => observe_worktree(prepared),
        View::Index => observe_index(prepared),
        View::Head => observe_head(prepared, head_oid),
    }
}
