//! Skills-install acceptance gate suite.
//!
//! Builds `aw-swe` from this checkout, copies the built artifact
//! into the granted scratch namespace, and runs the real binary
//! against isolated fixture homes — never the caller's home and
//! never the checkout tree. Each case gets a fresh home (both
//! `HOME` and `USERPROFILE` point at it for the child only) and
//! an empty working directory outside the repository, and the
//! cases run in this order: the embedded default install with a
//! clean status, an explicit `--source` override install with a
//! clean status, edited-file and missing-file drift judged by
//! path, and refused explicit sources. Expectations are derived
//! from the install marker and recomputed independently: the
//! marker version is compared with the workspace version or the
//! source version, its inventory with the checkout `skills/`
//! inventory or the override expectation, and every recorded
//! digest is recomputed from the installed bytes here.
//!
//! Exit codes: 0 when every case ran and matched, 1 when the
//! binary ran but its exit or payload mismatched, 2 when a case
//! could not be built or run at all (a failed build, a scratch
//! root or fixture home that cannot be created, or a child that
//! cannot be spawned). The `skills status` exit code is evidence
//! this suite asserts on, never its own verdict: status exit 1
//! is the expected outcome of the drift cases, while a mismatch
//! against any expectation is suite exit 1. This suite calls
//! only its own cases through the prepared entry and never
//! invokes nested Cargo or a standalone suite.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::docs;
use crate::release_support::{
    CmdOut, ScratchGuard, Suite, base_command, build_aw_swe, unique_scratch_root,
};

/// Marker file a successful install leaves in the skills
/// directory. The literal is duplicated here on purpose: the
/// suite must judge the marker the binary wrote without asking
/// the binary's own crates what it should contain.
pub(crate) const MARKER_FILE: &str = ".aw-swe-skills.json";

const USER_FILE: &str = "operator-notes.md";
const USER_BYTES: &[u8] = b"the operator's own notes, not a managed skill\n";

const OVERRIDE_VERSION: &str = "fixture-override-1";
const OVERRIDE_FILES: [(&str, &[u8]); 2] = [
    ("override-alpha.md", b"# override alpha (fixture payload)\n"),
    (
        "nested/override-beta.md",
        b"# override beta (fixture payload)\nsecond line\n",
    ),
];

/// Independent expectation for the override payload. These
/// literals intentionally duplicate the writer payload above:
/// a counter-proof that changes the override source bytes in a
/// QA copy must be caught here, so the expectation must never
/// be derived from the writer.
const EXPECTED_OVERRIDE_VERSION: &str = "fixture-override-1";
const EXPECTED_OVERRIDE_FILES: [(&str, &[u8]); 2] = [
    ("override-alpha.md", b"# override alpha (fixture payload)\n"),
    (
        "nested/override-beta.md",
        b"# override beta (fixture payload)\nsecond line\n",
    ),
];

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "skills-install: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("skills-install: FAILED {failure}");
            }
            eprintln!(
                "skills-install: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("skills-install: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("skills-install")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;
    run_prepared(&aw_exe, &root, &scratch_root)
}

/// Run the skills-install cases over shared setup: the caller
/// supplies the built `aw-swe` artifact, the checkout root, and
/// this suite's scratch namespace. Nothing is built or probed
/// again here, and no standalone suite is chained. Failure
/// classification is unchanged: `Err` is infrastructure, a
/// returned suite with failures is evidence mismatch.
pub(crate) fn run_prepared(
    aw_exe: &Path,
    root: &Path,
    scratch_root: &Path,
) -> Result<Suite, String> {
    if !aw_exe.is_file() {
        return Err(format!(
            "built aw-swe artifact {} is not an existing file",
            aw_exe.display()
        ));
    }
    fs::create_dir_all(scratch_root).map_err(|err| {
        format!(
            "could not create scratch dir {}: {err}",
            scratch_root.display()
        )
    })?;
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
    let ctx = Ctx {
        binary,
        root: root.to_path_buf(),
        scratch_root: scratch_root.to_path_buf(),
        version: workspace_version(root)?,
        inventory: default_inventory(root)?,
    };
    let mut suite = Suite::new("skills-install");
    case_default(&mut suite, &ctx)?;
    case_override(&mut suite, &ctx)?;
    case_drift(&mut suite, &ctx, true)?;
    case_drift(&mut suite, &ctx, false)?;
    case_invalid_missing(&mut suite, &ctx)?;
    case_invalid_bundle(&mut suite, &ctx)?;
    Ok(suite)
}

struct Ctx {
    binary: PathBuf,
    root: PathBuf,
    scratch_root: PathBuf,
    version: String,
    inventory: Vec<String>,
}

fn sha256_hex(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

/// The workspace package version from the checkout manifest:
/// the version the embedded default bundle must carry.
fn workspace_version(root: &Path) -> Result<String, String> {
    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest)
        .map_err(|err| format!("could not read {}: {err}", manifest.display()))?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[workspace.package]";
            continue;
        }
        if in_package && let Some(rest) = line.strip_prefix("version") {
            let value = rest
                .trim()
                .strip_prefix('=')
                .map(str::trim)
                .and_then(|text| text.strip_prefix('"'))
                .and_then(|text| text.strip_suffix('"'));
            return value.map(str::to_string).ok_or_else(|| {
                format!(
                    "workspace version in {} is not a plain quoted string",
                    manifest.display()
                )
            });
        }
    }
    Err(format!(
        "no [workspace.package] version found in {}",
        manifest.display()
    ))
}

/// The default payload inventory from the checkout `skills/`
/// directory: every Markdown file under it, as a `/`-joined
/// relative path, sorted. The tree holds one folder per skill
/// (`<skill>/SKILL.md`, plus any `references/` files), and the
/// embedded default bundle carries exactly this inventory.
pub(crate) fn default_inventory(root: &Path) -> Result<Vec<String>, String> {
    fn collect(dir: &Path, base: &Path, out: &mut Vec<String>) -> Result<(), String> {
        let entries =
            fs::read_dir(dir).map_err(|err| format!("could not list {}: {err}", dir.display()))?;
        for entry in entries {
            let entry = entry
                .map_err(|err| format!("could not read an entry of {}: {err}", dir.display()))?;
            let path = entry.path();
            if path.is_dir() {
                collect(&path, base, out)?;
            } else if path.extension().is_some_and(|ext| ext == "md") {
                out.push(
                    path.strip_prefix(base)
                        .map_err(|err| {
                            format!("{} is not under {}: {err}", path.display(), base.display())
                        })?
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
        Ok(())
    }
    let dir = root.join("skills");
    let mut names = Vec::new();
    collect(&dir, &dir, &mut names)?;
    names.sort();
    if names.is_empty() {
        return Err(format!("no default skill files under {}", dir.display()));
    }
    Ok(names)
}

/// Create one case's fresh fixture home and empty working
/// directory under the namespace. A directory that cannot be
/// created is infrastructure, never evidence.
fn make_case(ctx: &Ctx, name: &str) -> Result<(PathBuf, PathBuf), String> {
    let case = ctx.scratch_root.join(name);
    let home = case.join("home");
    let cwd = case.join("cwd");
    fs::create_dir_all(&home)
        .map_err(|err| format!("could not create fixture home {}: {err}", home.display()))?;
    fs::create_dir_all(&cwd)
        .map_err(|err| format!("could not create case cwd {}: {err}", cwd.display()))?;
    Ok((home, cwd))
}

pub(crate) fn skills_dest(home: &Path) -> PathBuf {
    home.join(".agents").join("skills")
}

pub(crate) fn dest_path(dest: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(dest.to_path_buf(), |buf, part| buf.join(part))
}

/// Run the copied binary in one fixture home. Both home
/// variables point at the fixture for this child only; the
/// caller's environment is never modified. A spawn failure is
/// infrastructure; any exit the child returns is evidence.
pub(crate) fn run_child(
    binary: &Path,
    cwd: &Path,
    home: &Path,
    args: &[&str],
) -> Result<CmdOut, String> {
    let mut cmd = base_command(binary);
    cmd.current_dir(cwd).args(args);
    cmd.env("HOME", home);
    cmd.env("USERPROFILE", home);
    let output = cmd.output().map_err(|err| {
        format!(
            "could not start {} {}: {err}",
            binary.display(),
            args.join(" ")
        )
    })?;
    Ok(CmdOut {
        exit: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// The marker as written on disk, judged independently of the
/// binary's own reporting.
pub(crate) struct MarkerView {
    pub(crate) version: String,
    pub(crate) files: Vec<(String, String)>,
}

impl MarkerView {
    pub(crate) fn paths(&self) -> Vec<String> {
        self.files.iter().map(|(path, _)| path.clone()).collect()
    }
}

pub(crate) fn load_marker(dest: &Path) -> Option<MarkerView> {
    let bytes = fs::read(dest.join(MARKER_FILE)).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let version = value.get("version")?.as_str()?.to_string();
    let mut files = Vec::new();
    for file in value.get("files")?.as_array()? {
        files.push((
            file.get("path")?.as_str()?.to_string(),
            file.get("sha256")?.as_str()?.to_string(),
        ));
    }
    Some(MarkerView { version, files })
}

/// Judge installed bytes and marker digests against expected
/// payload bytes held by the harness, recomputing every digest
/// from the installed file rather than trusting any report.
pub(crate) fn check_payload(
    suite: &mut Suite,
    label: &str,
    dest: &Path,
    marker: &MarkerView,
    expected: &[(String, Vec<u8>)],
) {
    let mut marker_paths = marker.paths();
    marker_paths.sort();
    let mut expected_paths: Vec<String> = expected.iter().map(|(path, _)| path.clone()).collect();
    expected_paths.sort();
    suite.check(
        &format!("{label}: marker inventory matches the expected inventory"),
        marker_paths == expected_paths,
        &format!("marker {marker_paths:?} != expected {expected_paths:?}"),
    );
    for (path, bytes) in expected {
        let installed = dest_path(dest, path);
        let recorded = marker
            .files
            .iter()
            .find(|(recorded_path, _)| recorded_path == path)
            .map(|(_, digest)| digest.clone());
        match fs::read(&installed) {
            Ok(actual) => {
                suite.check(
                    &format!("{label}: installed bytes match expected bytes for {path}"),
                    actual == *bytes,
                    &format!(
                        "installed {} bytes differ from the expected {} bytes",
                        actual.len(),
                        bytes.len()
                    ),
                );
                suite.check(
                    &format!("{label}: marker sha256 recomputes from installed bytes for {path}"),
                    recorded.as_deref() == Some(sha256_hex(&actual).as_str()),
                    &format!(
                        "marker records {:?}, recomputed {}",
                        recorded,
                        sha256_hex(&actual)
                    ),
                );
            }
            Err(err) => {
                suite.check(
                    &format!("{label}: installed bytes match expected bytes for {path}"),
                    false,
                    &format!("could not read {}: {err}", installed.display()),
                );
                suite.check(
                    &format!("{label}: marker sha256 recomputes from installed bytes for {path}"),
                    false,
                    "no installed bytes to recompute from",
                );
            }
        }
    }
}

pub(crate) fn status_paths(stdout: &str, prefix: &str) -> Vec<String> {
    let mut paths: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter_map(|line| {
            line.strip_prefix(prefix)
                .map(|path| path.trim().to_string())
        })
        .collect();
    paths.sort();
    paths
}

/// Install the embedded default into a fresh case home and
/// return its marker when the install reported success.
fn install_default(
    suite: &mut Suite,
    label: &str,
    ctx: &Ctx,
    home: &Path,
    cwd: &Path,
) -> Result<Option<MarkerView>, String> {
    let out = run_child(&ctx.binary, cwd, home, &["skills", "install"])?;
    suite.expect_exit(
        &format!("{label}: install exits 0"),
        out.exit,
        0,
        &out.combined(),
    );
    if out.exit != 0 {
        return Ok(None);
    }
    Ok(load_marker(&skills_dest(home)))
}

fn case_default(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "default";
    let (home, cwd) = make_case(ctx, label)?;
    let dest = skills_dest(&home);
    fs::create_dir_all(&dest)
        .map_err(|err| format!("could not create skills dir {}: {err}", dest.display()))?;
    fs::write(dest.join(USER_FILE), USER_BYTES)
        .map_err(|err| format!("could not write user file in {}: {err}", dest.display()))?;

    let out = run_child(&ctx.binary, &cwd, &home, &["skills", "install"])?;
    suite.expect_exit("default: install exits 0", out.exit, 0, &out.combined());
    let Some(marker) = load_marker(&dest) else {
        suite.check(
            "default: marker present and parses after install",
            false,
            &format!("no readable marker at {}", dest.join(MARKER_FILE).display()),
        );
        return Ok(());
    };
    suite.check(
        "default: marker version is the workspace (binary) version",
        marker.version == ctx.version,
        &format!(
            "marker version `{}` != workspace version `{}`",
            marker.version, ctx.version
        ),
    );
    let mut expected = Vec::new();
    for name in &ctx.inventory {
        let bytes = fs::read(ctx.root.join("skills").join(name))
            .map_err(|err| format!("could not read checkout skill {name}: {err}"))?;
        expected.push((name.clone(), bytes));
    }
    check_payload(suite, label, &dest, &marker, &expected);
    suite.check(
        "default: user file preserved and not managed",
        fs::read(dest.join(USER_FILE)).is_ok_and(|bytes| bytes.as_slice() == USER_BYTES)
            && !marker.paths().iter().any(|path| path == USER_FILE),
        "user file changed or became a managed skill",
    );

    let status = run_child(&ctx.binary, &cwd, &home, &["skills", "status"])?;
    suite.expect_exit(
        "default: status exits 0 (clean)",
        status.exit,
        0,
        &status.combined(),
    );
    suite.check(
        "default: status reports the marker version",
        status
            .stdout
            .contains(&format!("version {}", marker.version)),
        &status.combined(),
    );
    Ok(())
}

fn case_override(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "override";
    let (home, cwd) = make_case(ctx, label)?;
    let source = ctx.scratch_root.join("override-source");
    fs::create_dir_all(&source).map_err(|err| {
        format!(
            "could not create override source {}: {err}",
            source.display()
        )
    })?;
    let manifest = serde_json::json!({
        "version": OVERRIDE_VERSION,
        "files": OVERRIDE_FILES.iter().map(|(path, _)| *path).collect::<Vec<_>>(),
    });
    fs::write(source.join("bundle.json"), format!("{manifest}\n"))
        .map_err(|err| format!("could not write override bundle.json: {err}"))?;
    for (path, bytes) in OVERRIDE_FILES {
        write_fixture_file(&dest_path(&source, path), bytes)?;
    }

    let dest = skills_dest(&home);
    let Some(marker) = install_from_source(suite, label, ctx, &home, &cwd, &source)? else {
        return Ok(());
    };
    suite.check(
        "override: marker version is the source version",
        marker.version == EXPECTED_OVERRIDE_VERSION,
        &format!(
            "marker version `{}` != source version `{EXPECTED_OVERRIDE_VERSION}`",
            marker.version
        ),
    );
    suite.check(
        "override: marker version is not the binary version",
        marker.version != ctx.version,
        &format!(
            "marker version `{}` equals workspace version",
            marker.version
        ),
    );
    let expected: Vec<(String, Vec<u8>)> = EXPECTED_OVERRIDE_FILES
        .iter()
        .map(|(path, bytes)| ((*path).to_string(), bytes.to_vec()))
        .collect();
    check_payload(suite, label, &dest, &marker, &expected);
    if let Some(absent) = ctx.inventory.iter().find(|path| {
        !expected
            .iter()
            .any(|(expected_path, _)| expected_path == *path)
    }) {
        suite.check(
            "override: default payload not installed",
            !dest_path(&dest, absent).exists(),
            &format!("{absent} was installed although the source never listed it"),
        );
    } else {
        suite.check(
            "override: default payload not installed",
            false,
            "no default-only path exists to probe",
        );
    }

    let status = run_child(&ctx.binary, &cwd, &home, &["skills", "status"])?;
    suite.expect_exit(
        "override: status exits 0 (clean)",
        status.exit,
        0,
        &status.combined(),
    );
    Ok(())
}

fn install_from_source(
    suite: &mut Suite,
    label: &str,
    ctx: &Ctx,
    home: &Path,
    cwd: &Path,
    source: &Path,
) -> Result<Option<MarkerView>, String> {
    let source_text = source.to_str().ok_or_else(|| {
        format!(
            "override source path {} is not valid UTF-8",
            source.display()
        )
    })?;
    let out = run_child(
        &ctx.binary,
        cwd,
        home,
        &["skills", "install", "--source", source_text],
    )?;
    suite.expect_exit(
        &format!("{label}: install exits 0"),
        out.exit,
        0,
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

fn write_fixture_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
    }
    fs::write(path, bytes).map_err(|err| format!("could not write {}: {err}", path.display()))
}

fn case_drift(suite: &mut Suite, ctx: &Ctx, edited_case: bool) -> Result<(), String> {
    let label = if edited_case {
        "drift-edited"
    } else {
        "drift-missing"
    };
    let (home, cwd) = make_case(ctx, label)?;
    let Some(marker) = install_default(suite, label, ctx, &home, &cwd)? else {
        suite.check(
            &format!("{label}: marker present and parses after install"),
            false,
            "install reported success but no marker could be read",
        );
        return Ok(());
    };
    let clean = run_child(&ctx.binary, &cwd, &home, &["skills", "status"])?;
    suite.expect_exit(
        &format!("{label}: status exits 0 (clean) before tampering"),
        clean.exit,
        0,
        &clean.combined(),
    );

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

    let status = run_child(&ctx.binary, &cwd, &home, &["skills", "status"])?;
    suite.expect_exit(
        &format!("{label}: status exits 1 (its own drift code)"),
        status.exit,
        1,
        &status.combined(),
    );
    let edited_paths = status_paths(&status.stdout, "edited:");
    let missing_paths = status_paths(&status.stdout, "missing:");
    if edited_case {
        suite.check(
            &format!("{label}: status names only the edited path"),
            edited_paths == [target.clone()],
            &format!("edited paths {edited_paths:?} != [{target}]"),
        );
        suite.check(
            &format!("{label}: status reports no missing path"),
            missing_paths.is_empty(),
            &format!("missing paths {missing_paths:?}"),
        );
    } else {
        suite.check(
            &format!("{label}: status names only the missing path"),
            missing_paths == [target.clone()],
            &format!("missing paths {missing_paths:?} != [{target}]"),
        );
        suite.check(
            &format!("{label}: status reports no edited path"),
            edited_paths.is_empty(),
            &format!("edited paths {edited_paths:?}"),
        );
    }
    let marker_after = fs::read(&marker_path).ok();
    suite.check(
        &format!("{label}: status did not rewrite the marker"),
        marker_after.as_deref() == Some(marker_before.as_slice()),
        "marker bytes changed across a status run",
    );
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
    let source_text = source.to_str().ok_or_else(|| {
        format!(
            "explicit source path {} is not valid UTF-8",
            source.display()
        )
    })?;
    let out = run_child(
        &ctx.binary,
        cwd,
        home,
        &["skills", "install", "--source", source_text],
    )?;
    suite.expect_exit(
        &format!("{label}: install exits 2"),
        out.exit,
        2,
        &out.combined(),
    );
    suite.check(
        &format!("{label}: install gives a diagnostic"),
        !out.combined().trim().is_empty(),
        "refused install produced no output",
    );
    let dest = skills_dest(home);
    suite.check(
        &format!("{label}: no success marker written"),
        !dest.join(MARKER_FILE).exists(),
        &format!("marker exists at {}", dest.join(MARKER_FILE).display()),
    );
    if let Some(first) = ctx.inventory.first() {
        suite.check(
            &format!("{label}: no default fallback installed"),
            !dest_path(&dest, first).exists(),
            &format!("{first} was installed although the explicit source failed"),
        );
    }
    Ok(())
}

fn case_invalid_missing(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "invalid-missing";
    let (home, cwd) = make_case(ctx, label)?;
    // The source directory is deliberately never created.
    let source = ctx.scratch_root.join("invalid-missing-source");
    assert_install_refused(suite, label, ctx, &home, &cwd, &source)
}

fn case_invalid_bundle(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "invalid-bundle";
    let (home, cwd) = make_case(ctx, label)?;
    let source = ctx.scratch_root.join("invalid-bundle-source");
    fs::create_dir_all(&source).map_err(|err| {
        format!(
            "could not create invalid source {}: {err}",
            source.display()
        )
    })?;
    // The manifest is well-formed but lists a payload file that
    // does not exist, so the bundle itself is invalid.
    let manifest = serde_json::json!({
        "version": "fixture-invalid-1",
        "files": ["ghost.md"],
    });
    fs::write(source.join("bundle.json"), format!("{manifest}\n"))
        .map_err(|err| format!("could not write invalid bundle.json: {err}"))?;
    assert_install_refused(suite, label, ctx, &home, &cwd, &source)
}
