//! Authentication of trusted file-local skip clauses and host-bound gate
//! argv. Both read only commit objects from the trusted contract revision;
//! neither spawns a verifier or materializes a head tree.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use swe_context::git::SnapshotBlobKind;

use super::bundle::{safe_relative, sha256_text, unique_dir};
use super::git_read::{GitReadMeter, read_blob_at_oid};
use super::types::ExternalContract;

/// Authenticate a file-local empty-skip clause from the trusted contract
/// revision. The clause must live at its declared repo-relative locator, its
/// bytes must hash to `clause.contract_digest`, and its declared plugin name,
/// granularity, applies patterns, and rule ids must bind the exact contract.
/// Any mismatch refuses the skip with a gap instead of trusting a bare string.
pub(super) fn load_skip_clause(
    repo: &Path,
    contract: &ExternalContract,
    meter: &GitReadMeter,
) -> Result<(), String> {
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Clause {
        name: String,
        granularity: String,
        file_local_empty_skip: bool,
        skip_clause: String,
        applies: Vec<String>,
        rules: Vec<String>,
    }

    let clause = contract
        .empty_skip
        .as_ref()
        .ok_or_else(|| "no file-local skip clause was declared".to_string())?;
    if !safe_relative(&clause.locator) || clause.locator.contains('\\') {
        return Err("skip clause locator must be a normalized repo-relative path".into());
    }
    let blob = read_blob_at_oid(repo, &contract.revision, &clause.locator, meter)
        .map_err(|err| format!("cannot read skip clause {}: {err}", clause.locator))?
        .ok_or_else(|| {
            format!(
                "skip clause {} is absent at {}",
                clause.locator, contract.revision
            )
        })?;
    if blob.kind != SnapshotBlobKind::Regular {
        return Err("skip clause is not a regular file".into());
    }
    if sha256_text(&blob.content) != clause.contract_digest {
        return Err(format!(
            "skip clause {} digest does not match its bound bytes",
            clause.locator
        ));
    }
    let text = String::from_utf8(blob.content)
        .map_err(|_| "skip clause is not valid UTF-8".to_string())?;
    let parsed: Clause = toml::from_str(&text)
        .map_err(|err| format!("invalid skip clause {}: {err}", clause.locator))?;
    let mut declared_rules: Vec<String> = contract
        .declared
        .iter()
        .map(|rule| rule.namespaced.clone())
        .collect();
    declared_rules.sort();
    let mut clause_rules = parsed.rules.clone();
    clause_rules.sort();
    if parsed.name != contract.name
        || parsed.granularity != "file-local"
        || !parsed.file_local_empty_skip
        || parsed.skip_clause != clause.locator
        || parsed.applies != contract.applies
        || clause_rules != declared_rules
    {
        return Err(format!(
            "skip clause {} does not bind contract {} (applies/rules/granularity mismatch)",
            clause.locator, contract.name
        ));
    }
    Ok(())
}

/// Fixed flags that cannot load code from the spawn working directory.
const SAFE_GATE_FLAGS: &[&str] = &[
    "-I",
    "-B",
    "-E",
    "-s",
    "-P",
    "--isolated",
    "--no-cache",
    "--version",
    "--check",
];

fn safe_gate_arg(arg: &str) -> bool {
    SAFE_GATE_FLAGS.contains(&arg)
}

/// Pure string check on a declared argv before any commit-object read.
/// Every argument after argv[0] must be a fixed safe flag or a normalized
/// repo-relative path; bare script/module names resolve against head cwd.
pub(super) fn declared_argv_host_bound(argv: &[String]) -> Result<(), String> {
    let Some((_, args)) = argv.split_first() else {
        return Err("declared argv is empty".into());
    };
    for arg in args {
        if safe_gate_arg(arg) {
            continue;
        }
        if !safe_relative(arg) || arg.contains('\\') || !arg.contains('/') {
            return Err(format!(
                "gate argument {arg:?} can resolve against head cwd without mandatory isolation"
            ));
        }
    }
    Ok(())
}

/// Whether every argument after argv[0] is either a fixed safe flag or a
/// normalized path naming a regular file at `revision`. Bare script/module
/// names and code-loading flags resolve against head cwd and are refused.
pub(super) fn gate_argv_host_bound(
    repo: &Path,
    revision: &str,
    argv: &[String],
    meter: &GitReadMeter,
) -> Result<(), String> {
    declared_argv_host_bound(argv)?;
    for arg in argv.iter().skip(1) {
        if safe_gate_arg(arg) {
            continue;
        }
        let blob = read_blob_at_oid(repo, revision, arg, meter)
            .map_err(|err| format!("cannot inspect gate argument {arg:?}: {err}"))?;
        if !blob.is_some_and(|blob| blob.kind == SnapshotBlobKind::Regular) {
            return Err(format!(
                "gate argument {arg:?} does not name a regular file at base {revision}"
            ));
        }
    }
    Ok(())
}

/// Scratch directory holding base-bound gate scripts, removed on drop.
pub(super) struct GateArgvScratch {
    dir: PathBuf,
}

impl Drop for GateArgvScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Resolve gate arguments from `revision` into caller scratch so head-authored
/// files can never supply the executed code. Returns argv[1..] plus its
/// scratch guard; argv[0] stays the caller-permitted executable.
pub(super) fn prepare_gate_argv(
    repo: &Path,
    revision: &str,
    argv: &[String],
    scratch_root: &Path,
    meter: &GitReadMeter,
) -> Result<(Vec<String>, GateArgvScratch), String> {
    gate_argv_host_bound(repo, revision, argv, meter)?;
    let dir = unique_dir(scratch_root, "gate-argv")?;
    let mut args = Vec::with_capacity(argv.len().saturating_sub(1));
    for (index, arg) in argv.iter().enumerate().skip(1) {
        if safe_gate_arg(arg) {
            args.push(arg.clone());
            continue;
        }
        let blob = read_blob_at_oid(repo, revision, arg, meter)
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("base gate file {arg:?} is absent"))?;
        let dest = dir.join(format!("arg-{index}"));
        fs::write(&dest, &blob.content)
            .map_err(|err| format!("cannot materialize base gate file {arg:?}: {err}"))?;
        args.push(dest.to_string_lossy().into_owned());
    }
    Ok((args, GateArgvScratch { dir }))
}
