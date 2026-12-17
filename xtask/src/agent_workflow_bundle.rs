//! Workflow-bundle acceptance gate suite.
//!
//! Builds `aw-swe` from this checkout and proves the one-way
//! local bundle in `plugins/agent-workflow` against its canonical
//! skill tree: the installed inventory, version, and SHA-256
//! digests are compared directly with the canonical source files
//! and with the install marker the binary wrote. Cases run in
//! isolated fixture homes (`HOME` and `USERPROFILE` both point at
//! the trial root for the child only): a canonical install with
//! pre-seeded neighboring sentinels, edited- and missing-file
//! drift, refused wrong explicit sources, and a different pack
//! installed afterwards whose green status must not pass for this
//! bundle under the canonical comparison.
//!
//! Exit codes: 0 when every case ran and matched, 1 when a case
//! ran but its exit or payload mismatched, 2 when a case could
//! not be built or run at all. The `skills status` exit code is
//! evidence this suite asserts on, never its own verdict.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::docs;
use crate::release_support::{ScratchGuard, Suite, build_aw_swe, unique_scratch_root};
use crate::skills_install::{
    MARKER_FILE, MarkerView, check_payload, dest_path, load_marker, run_child, skills_dest,
    status_paths,
};

/// Canonical skill trees inside the bundle source. The bundle
/// inventory must name exactly the regular files under these two
/// trees — nothing at the source root and nothing from outside.
const CANONICAL_TREES: [&str; 2] = ["agent-workflow", "aw-swe-implement-atomic-task"];

const OTHER_VERSION: &str = "fixture-other-1";
const OTHER_FILE: (&str, &[u8]) = ("other-skill/SKILL.md", b"# other pack (fixture payload)\n");

/// Neighboring files pre-seeded in every trial home. An install
/// of this bundle manages only its canonical inventory, so each
/// sentinel must survive every case byte-identical: a
/// CAS-named neighboring skill, a user note in the skills
/// directory, a roles-directory file, and a config file.
const SENTINELS: [(&str, &[u8]); 4] = [
    (
        ".agents/skills/implement-atomic-task/SKILL.md",
        b"neighboring skill sentinel (not part of this bundle)\n",
    ),
    (
        ".agents/skills/operator-notes.md",
        b"the operator's own notes, not a managed skill\n",
    ),
    (
        ".omp/agent/agents/sentinel-role.md",
        b"roles directory sentinel (not part of this bundle)\n",
    ),
    (
        ".agents/config.toml",
        b"# config sentinel (not part of this bundle)\n",
    ),
];

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "workflow-bundle: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("workflow-bundle: FAILED {failure}");
            }
            eprintln!(
                "workflow-bundle: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("workflow-bundle: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("workflow-bundle")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    let binary = copy_binary(&aw_exe, &scratch_root)?;
    let source = root.join("plugins").join("agent-workflow");
    let (version, bundle_files) = bundle_manifest(&source)?;
    let canonical = canonical_inventory(&source)?;
    let mut expected = Vec::with_capacity(canonical.len());
    for relative in &canonical {
        let bytes = fs::read(dest_path(&source, relative)).map_err(|err| {
            format!(
                "could not read canonical file {}: {err}",
                dest_path(&source, relative).display()
            )
        })?;
        expected.push((relative.clone(), bytes));
    }
    let ctx = Ctx {
        binary,
        scratch_root: scratch_root.clone(),
        source,
        version,
        bundle_files,
        canonical,
        expected,
    };
    let mut suite = Suite::new("workflow-bundle");
    case_inventory(&mut suite, &ctx);
    case_install(&mut suite, &ctx)?;
    case_drift(&mut suite, &ctx, true)?;
    case_drift(&mut suite, &ctx, false)?;
    case_wrong_source_missing(&mut suite, &ctx)?;
    case_wrong_source_malformed(&mut suite, &ctx)?;
    case_wrong_source_marker(&mut suite, &ctx)?;
    Ok(suite)
}

struct Ctx {
    binary: PathBuf,
    scratch_root: PathBuf,
    source: PathBuf,
    version: String,
    bundle_files: Vec<String>,
    canonical: Vec<String>,
    expected: Vec<(String, Vec<u8>)>,
}

fn sha256_hex(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

/// Copy the built artifact into the scratch namespace so no case
/// runs the checkout build output directly.
fn copy_binary(aw_exe: &Path, scratch_root: &Path) -> Result<PathBuf, String> {
    if !aw_exe.is_file() {
        return Err(format!(
            "built aw-swe artifact {} is not an existing file",
            aw_exe.display()
        ));
    }
    let bin_dir = scratch_root.join("bin");
    fs::create_dir_all(&bin_dir)
        .map_err(|err| format!("could not create {}: {err}", bin_dir.display()))?;
    let binary_name = aw_exe.file_name().ok_or_else(|| {
        format!(
            "built aw-swe artifact {} has no file name",
            aw_exe.display()
        )
    })?;
    let binary = bin_dir.join(binary_name);
    fs::copy(aw_exe, &binary).map_err(|err| {
        format!(
            "could not copy aw-swe artifact {} to {}: {err}",
            aw_exe.display(),
            binary.display()
        )
    })?;
    Ok(binary)
}

/// The bundle manifest as written in the canonical source: its
/// version and inventory, judged independently of the binary.
fn bundle_manifest(source: &Path) -> Result<(String, Vec<String>), String> {
    let manifest_path = source.join("bundle.json");
    let bytes = fs::read(&manifest_path)
        .map_err(|err| format!("could not read {}: {err}", manifest_path.display()))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|err| format!("could not parse {}: {err}", manifest_path.display()))?;
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            format!(
                "bundle version in {} is not a string",
                manifest_path.display()
            )
        })?
        .to_string();
    let mut files = Vec::new();
    for entry in value
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!(
                "bundle files in {} are not an array",
                manifest_path.display()
            )
        })?
    {
        files.push(
            entry
                .as_str()
                .ok_or_else(|| {
                    format!(
                        "bundle file entry in {} is not a string",
                        manifest_path.display()
                    )
                })?
                .to_string(),
        );
    }
    Ok((version, files))
}

/// Every regular file under the canonical skill trees, as
/// `/`-joined paths relative to the bundle source, sorted. A
/// symlinked entry is refused: the bundle publishes the tree as
/// committed, never a link target outside it.
fn canonical_inventory(source: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for tree in CANONICAL_TREES {
        collect_tree(source, Path::new(tree), &mut found)?;
    }
    found.sort();
    if found.is_empty() {
        return Err(format!(
            "no canonical payload files under {}",
            source.display()
        ));
    }
    Ok(found)
}

fn collect_tree(root: &Path, dir: &Path, found: &mut Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(root.join(dir))
        .map_err(|err| format!("could not list {}: {err}", root.join(dir).display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| {
            format!(
                "could not read an entry of {}: {err}",
                root.join(dir).display()
            )
        })?;
        let kind = entry
            .file_type()
            .map_err(|err| format!("could not stat {}: {err}", entry.path().display()))?;
        if kind.is_symlink() {
            return Err(format!(
                "canonical tree entry {} is a symlink",
                entry.path().display()
            ));
        }
        let relative = dir.join(entry.file_name());
        if kind.is_dir() {
            collect_tree(root, &relative, found)?;
        } else if kind.is_file() {
            found.push(
                relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
    Ok(())
}

/// Create one case's fresh trial home and empty working
/// directory, pre-seeded with the sentinels.
fn make_case(ctx: &Ctx, name: &str) -> Result<(PathBuf, PathBuf), String> {
    let case = ctx.scratch_root.join(name);
    let home = case.join("home");
    let cwd = case.join("cwd");
    fs::create_dir_all(&home)
        .map_err(|err| format!("could not create trial home {}: {err}", home.display()))?;
    fs::create_dir_all(&cwd)
        .map_err(|err| format!("could not create case cwd {}: {err}", cwd.display()))?;
    for (relative, bytes) in SENTINELS {
        write_fixture_file(&dest_path(&home, relative), bytes)?;
    }
    Ok((home, cwd))
}

fn write_fixture_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
    }
    fs::write(path, bytes).map_err(|err| format!("could not write {}: {err}", path.display()))
}

/// Every sentinel still byte-identical in this trial home.
fn check_sentinels(suite: &mut Suite, label: &str, home: &Path) {
    for (relative, bytes) in SENTINELS {
        let path = dest_path(home, relative);
        let intact = fs::read(&path).is_ok_and(|actual| actual.as_slice() == bytes);
        suite.check(
            &format!("{label}: sentinel {relative} unchanged"),
            intact,
            &format!("sentinel {} changed or vanished", path.display()),
        );
    }
}

/// True only when the marker on disk is exactly this bundle:
/// the bundle version, the canonical inventory, digests
/// recomputed from the canonical bytes, and installed bytes
/// equal to the canonical bytes. A marker left by any other
/// pack fails this even when `skills status` is green for it.
fn matches_canonical(ctx: &Ctx, dest: &Path, marker: &MarkerView) -> bool {
    if marker.version != ctx.version {
        return false;
    }
    let mut marker_paths = marker.paths();
    marker_paths.sort();
    if marker_paths != ctx.canonical {
        return false;
    }
    for (path, bytes) in &ctx.expected {
        let recorded = marker
            .files
            .iter()
            .find(|(recorded_path, _)| recorded_path == path)
            .map(|(_, digest)| digest.clone());
        if recorded.as_deref() != Some(sha256_hex(bytes).as_str()) {
            return false;
        }
        match fs::read(dest_path(dest, path)) {
            Ok(actual) if actual == *bytes => {}
            _ => return false,
        }
    }
    true
}

/// Install from an explicit source in one trial home.
fn install_from_source(
    suite: &mut Suite,
    label: &str,
    ctx: &Ctx,
    home: &Path,
    cwd: &Path,
    source: &Path,
    expected_exit: i32,
) -> Result<Option<MarkerView>, String> {
    let source_text = source
        .to_str()
        .ok_or_else(|| format!("source path {} is not valid UTF-8", source.display()))?;
    let out = run_child(
        &ctx.binary,
        cwd,
        home,
        &["skills", "install", "--source", source_text],
    )?;
    suite.expect_exit(
        &format!("{label}: install exits {expected_exit}"),
        out.exit,
        expected_exit,
        &out.combined(),
    );
    if out.exit != 0 {
        return Ok(None);
    }
    match load_marker(&skills_dest(home)) {
        Some(marker) => Ok(Some(marker)),
        None => {
            suite.check(
                &format!("{label}: marker present and parses after install"),
                false,
                &format!(
                    "no readable marker at {}",
                    skills_dest(home).join(MARKER_FILE).display()
                ),
            );
            Ok(None)
        }
    }
}

fn run_status(
    suite: &mut Suite,
    label: &str,
    ctx: &Ctx,
    home: &Path,
    cwd: &Path,
    expected_exit: i32,
) -> Result<String, String> {
    let out = run_child(&ctx.binary, cwd, home, &["skills", "status"])?;
    suite.expect_exit(
        &format!("{label}: status exits {expected_exit}"),
        out.exit,
        expected_exit,
        &out.combined(),
    );
    Ok(out.stdout)
}

fn case_inventory(suite: &mut Suite, ctx: &Ctx) {
    suite.check(
        "inventory: bundle version is present",
        !ctx.version.trim().is_empty(),
        "bundle.json version is empty",
    );
    // Provenance allowed-list: every bundled path lives under
    // one of the canonical trees, and the bundle names exactly
    // the files those trees contain — no second copy, no
    // payload from outside the canonical tree.
    let allowed = ctx.bundle_files.iter().all(|path| {
        CANONICAL_TREES
            .iter()
            .any(|tree| path.starts_with(&format!("{tree}/")))
    });
    suite.check(
        "inventory: every bundle file is under a canonical tree",
        allowed,
        &format!("bundle files {:?}", ctx.bundle_files),
    );
    let unique: BTreeSet<&String> = ctx.bundle_files.iter().collect();
    suite.check(
        "inventory: bundle file list has no repeats",
        unique.len() == ctx.bundle_files.len(),
        &format!("bundle files {:?}", ctx.bundle_files),
    );
    let mut sorted = ctx.bundle_files.clone();
    sorted.sort();
    suite.check(
        "inventory: bundle file list is sorted",
        sorted == ctx.bundle_files,
        &format!("bundle files {:?}", ctx.bundle_files),
    );
    suite.check(
        "inventory: bundle inventory equals the canonical tree inventory",
        ctx.bundle_files == ctx.canonical,
        &format!(
            "bundle {:?} != canonical {:?}",
            ctx.bundle_files, ctx.canonical
        ),
    );
}

fn case_install(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "install";
    let (home, cwd) = make_case(ctx, label)?;
    let dest = skills_dest(&home);
    let Some(marker) = install_from_source(suite, label, ctx, &home, &cwd, &ctx.source, 0)? else {
        return Ok(());
    };
    suite.check(
        "install: marker version is the bundle version",
        marker.version == ctx.version,
        &format!(
            "marker version `{}` != bundle version `{}`",
            marker.version, ctx.version
        ),
    );
    check_payload(suite, label, &dest, &marker, &ctx.expected);
    suite.check(
        "install: marker matches the canonical bundle exactly",
        matches_canonical(ctx, &dest, &marker),
        "marker version, inventory, digests, or installed bytes differ from canonical",
    );
    let stdout = run_status(suite, label, ctx, &home, &cwd, 0)?;
    suite.check(
        "install: status reports the bundle version",
        stdout.contains(&format!("version {}", ctx.version)),
        &stdout,
    );
    check_sentinels(suite, label, &home);
    Ok(())
}

fn case_drift(suite: &mut Suite, ctx: &Ctx, edited_case: bool) -> Result<(), String> {
    let label = if edited_case {
        "drift-edited"
    } else {
        "drift-missing"
    };
    let (home, cwd) = make_case(ctx, label)?;
    let Some(marker) = install_from_source(suite, label, ctx, &home, &cwd, &ctx.source, 0)? else {
        return Ok(());
    };
    run_status(suite, label, ctx, &home, &cwd, 0)?;
    let dest = skills_dest(&home);
    let marker_path = dest.join(MARKER_FILE);
    let marker_before = fs::read(&marker_path)
        .map_err(|err| format!("could not read marker {}: {err}", marker_path.display()))?;
    let target = if edited_case {
        &marker.files[0].0
    } else {
        &marker.files[marker.files.len() - 1].0
    }
    .clone();
    let installed = dest_path(&dest, &target);
    if edited_case {
        let mut bytes = fs::read(&installed)
            .map_err(|err| format!("could not read {} to tamper: {err}", installed.display()))?;
        bytes.extend_from_slice(b"tampered after install\n");
        fs::write(&installed, &bytes)
            .map_err(|err| format!("could not tamper {}: {err}", installed.display()))?;
    } else {
        fs::remove_file(&installed)
            .map_err(|err| format!("could not remove {}: {err}", installed.display()))?;
    }
    let stdout = run_status(suite, label, ctx, &home, &cwd, 1)?;
    if edited_case {
        let paths = status_paths(&stdout, "edited:");
        suite.check(
            &format!("{label}: status names the edited file"),
            paths.iter().any(|path| path == &target),
            &format!("edited paths {paths:?} do not include {target}"),
        );
    } else {
        let paths = status_paths(&stdout, "missing:");
        suite.check(
            &format!("{label}: status names the missing file"),
            paths.iter().any(|path| path == &target),
            &format!("missing paths {paths:?} do not include {target}"),
        );
    }
    let marker_after = fs::read(&marker_path).ok();
    suite.check(
        &format!("{label}: status did not rewrite the marker"),
        marker_after.as_deref() == Some(marker_before.as_slice()),
        "marker bytes changed across a status run",
    );
    check_sentinels(suite, label, &home);
    Ok(())
}

fn assert_install_refused(
    suite: &mut Suite,
    label: &str,
    ctx: &Ctx,
    home: &Path,
    cwd: &Path,
    source: &Path,
) -> Result<(), String> {
    let installed = install_from_source(suite, label, ctx, home, cwd, source, 2)?;
    suite.check(
        &format!("{label}: no marker returned for a refused install"),
        installed.is_none(),
        "refused install reported a marker",
    );
    let dest = skills_dest(home);
    suite.check(
        &format!("{label}: no success marker written"),
        !dest.join(MARKER_FILE).exists(),
        &format!("marker exists at {}", dest.join(MARKER_FILE).display()),
    );
    if let Some(first) = ctx.canonical.first() {
        suite.check(
            &format!("{label}: no fallback payload installed"),
            !dest_path(&dest, first).exists(),
            &format!("{first} was installed although the explicit source failed"),
        );
    }
    check_sentinels(suite, label, home);
    Ok(())
}

fn case_wrong_source_missing(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "wrong-source-missing";
    let (home, cwd) = make_case(ctx, label)?;
    // Deliberately never created.
    let source = ctx.scratch_root.join("wrong-source-missing");
    assert_install_refused(suite, label, ctx, &home, &cwd, &source)
}

fn case_wrong_source_malformed(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "wrong-source-malformed";
    let (home, cwd) = make_case(ctx, label)?;
    let source = ctx.scratch_root.join("wrong-source-malformed");
    fs::create_dir_all(&source)
        .map_err(|err| format!("could not create {}: {err}", source.display()))?;
    // No bundle.json: a directory that is not a bundle source.
    assert_install_refused(suite, label, ctx, &home, &cwd, &source)
}

fn case_wrong_source_marker(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "wrong-source-marker";
    let (home, cwd) = make_case(ctx, label)?;
    let dest = skills_dest(&home);
    let Some(marker) = install_from_source(suite, label, ctx, &home, &cwd, &ctx.source, 0)? else {
        return Ok(());
    };
    suite.check(
        &format!("{label}: canonical comparison passes for this bundle"),
        matches_canonical(ctx, &dest, &marker),
        "fresh canonical install does not match the canonical comparison",
    );
    run_status(suite, label, ctx, &home, &cwd, 0)?;

    // A different pack into the same home: status goes green for
    // that pack and its marker replaces this bundle's marker.
    let other = ctx.scratch_root.join("other-source");
    fs::create_dir_all(&other)
        .map_err(|err| format!("could not create {}: {err}", other.display()))?;
    let manifest = serde_json::json!({
        "version": OTHER_VERSION,
        "files": [OTHER_FILE.0],
    });
    fs::write(other.join("bundle.json"), format!("{manifest}\n"))
        .map_err(|err| format!("could not write other bundle.json: {err}"))?;
    write_fixture_file(&dest_path(&other, OTHER_FILE.0), OTHER_FILE.1)?;
    let Some(other_marker) = install_from_source(suite, label, ctx, &home, &cwd, &other, 0)? else {
        return Ok(());
    };
    suite.check(
        &format!("{label}: other pack marker carries the other version"),
        other_marker.version == OTHER_VERSION,
        &format!("other marker version `{}`", other_marker.version),
    );
    run_status(suite, label, ctx, &home, &cwd, 0)?;
    let Some(current) = load_marker(&dest) else {
        suite.check(
            &format!("{label}: marker present after the other install"),
            false,
            "marker vanished after installing the other pack",
        );
        return Ok(());
    };
    suite.check(
        &format!("{label}: canonical comparison rejects the other pack's marker"),
        !matches_canonical(ctx, &dest, &current),
        "canonical comparison still passes although the marker describes another pack",
    );
    check_sentinels(suite, label, &home);
    Ok(())
}
