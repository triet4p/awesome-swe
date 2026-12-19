//! Skills-content acceptance gate suite.
//!
//! Builds `aw-swe` from this checkout, copies the built artifact
//! into this suite's own scratch namespace, and runs the real
//! binary's default install (never an explicit `--source`) in a
//! fresh fixture home whose working directory holds no source
//! tree. It then judges the installed payload itself: the
//! inventory is exactly the checkout `skills/` tree (one folder
//! per skill, plus `references/` files), the marker inventories
//! the same paths and every digest recomputes from the installed
//! bytes matching the checkout bytes, and each installed
//! `SKILL.md` carries the required shape — front matter whose
//! `name` equals its folder, a `Use when …` description, a body
//! within its line cap (router 30, domain skills 60), and every
//! internal `references/…` pointer — same-skill or cross-skill
//! (`../<skill>/…`) — resolving inside the installed skills
//! root to an installed file, plus the `aw-swe-schema`
//! reference-map coverage check (map targets exactly the files
//! under its `references/`) and a check that every domain flow
//! skill (every folder except the router and the schema skill)
//! carries at least one `../aw-swe-schema/references/` pointer.
//! A clean `skills status` is checked against those
//! hashes, then one installed file is hand-edited and status
//! must report drift for exactly that path.
//!
//! The expected inventory is derived from the checkout `skills/`
//! tree at runtime (the same walk the skills-install gate uses),
//! not from a second hard-coded copy: the binary-level unit test
//! pins the embedded inventory independently, while this suite
//! proves the installed bytes and shape in an isolated home.
//!
//! Exit codes: 0 when every case ran and matched, 1 when the
//! binary ran but its exit or payload mismatched, 2 when a case
//! could not be built or run at all (a failed build, a scratch
//! root or fixture home that cannot be created, or a child that
//! cannot be spawned). The `skills status` exit code is evidence
//! this suite asserts on, never its own verdict. This suite
//! calls only its own cases through the prepared entry and
//! never invokes nested Cargo or a standalone suite.

use std::fs;
use std::path::{Path, PathBuf};

use crate::docs;
use crate::release_support::{ScratchGuard, Suite, build_aw_swe, unique_scratch_root};
use crate::skills_install::{
    MARKER_FILE, check_payload, default_inventory, dest_path, load_marker, run_child, skills_dest,
    status_paths,
};

/// The single installed file hand-edited for the drift case.
const DRIFT_TARGET: &str = "aw-swe-check/SKILL.md";

/// The router skill folder; its body cap is tighter than the
/// domain skills' cap.
const ROUTER_SKILL: &str = "aw-swe-cli";
const ROUTER_MAX_BODY_LINES: usize = 30;

/// Maximum skill body lines after the front matter, per domain
/// skill.
const MAX_BODY_LINES: usize = 60;

/// The schema skill folder whose `SKILL.md` reference map must
/// cover exactly the files under its `references/`.
const SCHEMA_SKILL: &str = "aw-swe-schema";

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "skills-content: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("skills-content: FAILED {failure}");
            }
            eprintln!(
                "skills-content: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("skills-content: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let aw_exe = build_aw_swe(&root)?;
    let scratch_root = unique_scratch_root("skills-content")?;
    let _guard = ScratchGuard::new(scratch_root.clone());
    fs::create_dir_all(&scratch_root)
        .map_err(|err| format!("could not create scratch dir: {err}"))?;
    run_prepared(&aw_exe, &root, &scratch_root)
}

/// Run the skills-content cases over shared setup: the caller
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
        inventory: default_inventory(root)?,
    };
    let mut suite = Suite::new("skills-content");
    case_content(&mut suite, &ctx)?;
    Ok(suite)
}

struct Ctx {
    binary: PathBuf,
    root: PathBuf,
    scratch_root: PathBuf,
    inventory: Vec<String>,
}

/// Create this case's fresh fixture home and empty working
/// directory under the namespace. A directory that cannot be
/// created is infrastructure, never evidence.
fn make_case(ctx: &Ctx, name: &str) -> Result<(PathBuf, PathBuf), String> {
    let case = ctx.scratch_root.join(name);
    let home = case.join("home");
    let cwd = case.join("cwd");
    fs::create_dir_all(&home)
        .map_err(|err| format!("could not create {}: {err}", home.display()))?;
    fs::create_dir_all(&cwd).map_err(|err| format!("could not create {}: {err}", cwd.display()))?;
    Ok((home, cwd))
}

fn case_content(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let label = "content";
    let (home, cwd) = make_case(ctx, label)?;
    let dest = skills_dest(&home);

    let out = run_child(&ctx.binary, &cwd, &home, &["skills", "install"])?;
    suite.expect_exit("content: install exits 0", out.exit, 0, &out.combined());
    if out.exit != 0 {
        return Ok(());
    }
    let Some(marker) = load_marker(&dest) else {
        suite.check(
            "content: marker present and parses after install",
            false,
            &format!("no readable marker at {}", dest.join(MARKER_FILE).display()),
        );
        return Ok(());
    };
    let expected_names = ctx.inventory.clone();
    let mut marker_paths = marker.paths();
    marker_paths.sort();
    let installed_names = installed_inventory(&dest)?;
    suite.check(
        "content: installed and marker inventories are exactly the checkout skills tree",
        installed_names == expected_names && marker_paths == expected_names,
        &format!(
            "installed {installed_names:?} marker {marker_paths:?} != expected {expected_names:?}"
        ),
    );

    let mut expected = Vec::new();
    for name in &expected_names {
        let bytes = fs::read(dest_path(&ctx.root.join("skills"), name))
            .map_err(|err| format!("could not read checkout skill {name}: {err}"))?;
        expected.push((name.clone(), bytes));
    }
    check_payload(suite, label, &dest, &marker, &expected);

    for name in &expected_names {
        if !name.ends_with("/SKILL.md") {
            continue;
        }
        let installed = dest_path(&dest, name);
        match fs::read_to_string(&installed) {
            Ok(text) => check_shape(suite, &dest, name, &text),
            Err(err) => suite.check(
                &format!("content: {name}: installed file readable for shape checks"),
                false,
                &format!("could not read {}: {err}", installed.display()),
            ),
        }
    }

    let clean = run_child(&ctx.binary, &cwd, &home, &["skills", "status"])?;
    suite.expect_exit(
        "content: status exits 0 (clean) after install",
        clean.exit,
        0,
        &clean.combined(),
    );
    suite.check(
        "content: clean status reports every installed file matched",
        clean.stdout.contains("skills clean")
            && clean
                .stdout
                .contains(&format!("{} file(s) matched", expected_names.len())),
        &clean.combined(),
    );

    let marker_path = dest.join(MARKER_FILE);
    let marker_before = fs::read(&marker_path)
        .map_err(|err| format!("could not read marker {}: {err}", marker_path.display()))?;
    let installed = dest_path(&dest, DRIFT_TARGET);
    // A missing tamper target is evidence the inventory checks
    // above already recorded, so it stays a mismatch (exit 1)
    // rather than escalating the whole case to infrastructure.
    let Ok(mut bytes) = fs::read(&installed) else {
        suite.check(
            "content: tamper target readable for the drift case",
            false,
            &format!("could not read {} to tamper", installed.display()),
        );
        return Ok(());
    };
    bytes.extend_from_slice(b"tampered after install\n");
    fs::write(&installed, &bytes)
        .map_err(|err| format!("could not tamper {}: {err}", installed.display()))?;

    let status = run_child(&ctx.binary, &cwd, &home, &["skills", "status"])?;
    suite.expect_exit(
        "content: status exits 1 (its own drift code) after tampering",
        status.exit,
        1,
        &status.combined(),
    );
    let edited_paths = status_paths(&status.stdout, "edited:");
    let missing_paths = status_paths(&status.stdout, "missing:");
    suite.check(
        "content: status names only the tampered path as edited",
        edited_paths == [DRIFT_TARGET.to_string()],
        &format!("edited paths {edited_paths:?} != [{DRIFT_TARGET}]"),
    );
    suite.check(
        "content: status reports no missing path",
        missing_paths.is_empty(),
        &format!("missing paths {missing_paths:?}"),
    );
    let marker_after = fs::read(&marker_path).ok();
    suite.check(
        "content: status did not rewrite the marker",
        marker_after.as_deref() == Some(marker_before.as_slice()),
        "marker bytes changed across a status run",
    );
    Ok(())
}

/// The payload files present under the installed skills
/// directory, as `/`-joined paths relative to it, sorted; the
/// install marker itself is not payload. A directory that
/// cannot be listed is infrastructure.
fn installed_inventory(dest: &Path) -> Result<Vec<String>, String> {
    fn collect(dir: &Path, base: &Path, out: &mut Vec<String>) -> Result<(), String> {
        let entries =
            fs::read_dir(dir).map_err(|err| format!("could not list {}: {err}", dir.display()))?;
        for entry in entries {
            let entry = entry
                .map_err(|err| format!("could not read an entry of {}: {err}", dir.display()))?;
            let path = entry.path();
            if path.is_dir() {
                collect(&path, base, out)?;
            } else {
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
    if !dest.is_dir() {
        return Err(format!(
            "installed skills dir {} is missing",
            dest.display()
        ));
    }
    let mut names = Vec::new();
    collect(dest, dest, &mut names)?;
    names.retain(|name| name != MARKER_FILE);
    names.sort();
    Ok(names)
}

/// Judge one installed skill's shape: front matter naming its
/// folder, a `Use when …` description, its body line cap, and
/// every internal `references/…` pointer resolving to an
/// installed file. Specificity of the trigger and the soundness
/// of each decision remain a reviewer's judgment; these checks
/// only pin the observable form.
fn check_shape(suite: &mut Suite, dest: &Path, rel_path: &str, text: &str) {
    let folder = rel_path.rsplit('/').nth(1).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let front_matter = front_matter(&lines);
    let slug_ok = front_matter.as_deref().is_some_and(|body| {
        body.iter().any(|line| {
            line.trim()
                .strip_prefix("name:")
                .map(str::trim)
                .is_some_and(|value| value == folder)
        })
    });
    suite.check(
        &format!("content: {rel_path}: front matter name equals its folder"),
        slug_ok,
        &format!("no `name: {folder}` line in front matter"),
    );
    let trigger_ok = front_matter.as_deref().is_some_and(|body| {
        body.iter().any(|line| {
            line.trim()
                .strip_prefix("description:")
                .map(str::trim)
                .and_then(|value| value.strip_prefix("Use when "))
                .is_some_and(|rest| rest.trim().len() >= 10)
        })
    });
    suite.check(
        &format!("content: {rel_path}: front matter description is a Use when trigger"),
        trigger_ok,
        "no `description: Use when …` line in front matter",
    );
    let cap = if folder == ROUTER_SKILL {
        ROUTER_MAX_BODY_LINES
    } else {
        MAX_BODY_LINES
    };
    let body_ok = front_matter
        .as_ref()
        .is_some_and(|body| lines.len().saturating_sub(body.len() + 2) <= cap);
    suite.check(
        &format!("content: {rel_path}: body is within {cap} lines"),
        body_ok,
        "no parseable front matter or body over budget",
    );
    for target in skill_pointers(text) {
        match resolve_pointer(folder, &target) {
            Some(resolved) => {
                let resolved_path = dest_path(dest, &resolved);
                suite.check(
                    &format!("content: {rel_path}: internal reference `{target}` resolves"),
                    resolved_path.is_file(),
                    &format!("{} does not exist", resolved_path.display()),
                );
            }
            None => suite.check(
                &format!("content: {rel_path}: internal reference `{target}` resolves"),
                false,
                &format!("pointer `{target}` escapes the installed skills root"),
            ),
        }
    }
    if folder == SCHEMA_SKILL {
        check_reference_map(suite, dest, rel_path, text);
    }
    if folder != ROUTER_SKILL && folder != SCHEMA_SKILL {
        suite.check(
            &format!("content: {rel_path}: domain skill points at the aw-swe-schema references"),
            has_schema_reference_pointer(text),
            "no `../aw-swe-schema/references/…` pointer in this domain skill",
        );
    }
}

/// Whether the text carries at least one cross-skill pointer
/// into the schema references (`../aw-swe-schema/references/…`).
fn has_schema_reference_pointer(text: &str) -> bool {
    skill_pointers(text)
        .iter()
        .any(|pointer| pointer.starts_with("../aw-swe-schema/references/"))
}

/// The `aw-swe-schema` reference-map coverage check: the set of
/// `references/…` targets named in its map must equal the set
/// of files actually installed under its `references/` — no
/// orphan file left off the map, no map target without a file.
fn check_reference_map(suite: &mut Suite, dest: &Path, rel_path: &str, text: &str) {
    let refs_dir = dest_path(dest, &format!("{SCHEMA_SKILL}/references"));
    let entries = match fs::read_dir(&refs_dir) {
        Ok(entries) => entries,
        Err(err) => {
            suite.check(
                &format!("content: {rel_path}: reference map matches installed references"),
                false,
                &format!("could not list {}: {err}", refs_dir.display()),
            );
            return;
        }
    };
    let mut actual: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        if entry.path().is_file() {
            actual.push(format!(
                "references/{}",
                entry.file_name().to_string_lossy()
            ));
        }
    }
    actual.sort();
    let prefix = format!("{SCHEMA_SKILL}/");
    let map_targets: Vec<String> = skill_pointers(text)
        .iter()
        .filter_map(|pointer| resolve_pointer(SCHEMA_SKILL, pointer))
        .filter_map(|resolved| resolved.strip_prefix(&prefix).map(str::to_string))
        .filter(|resolved| resolved.starts_with("references/"))
        .collect();
    match reference_map_coverage(&map_targets, &actual) {
        Ok(()) => suite.check(
            &format!("content: {rel_path}: reference map matches installed references"),
            true,
            "",
        ),
        Err(detail) => suite.check(
            &format!("content: {rel_path}: reference map matches installed references"),
            false,
            &detail,
        ),
    }
}

/// Every skill-relative pointer named in the text, in order of
/// first appearance, without duplicates: same-skill
/// `references/<file>.md` and cross-skill
/// `../<skill>/references/<file>.md` / `../<skill>/SKILL.md`.
fn skill_pointers(text: &str) -> Vec<String> {
    fn is_path_char(ch: char) -> bool {
        ch.is_alphanumeric() || matches!(ch, '/' | '-' | '_' | '.')
    }
    let mut pointers: Vec<String> = Vec::new();
    let mut token = String::new();
    for ch in text.chars().chain([' ']) {
        if is_path_char(ch) {
            token.push(ch);
            continue;
        }
        let candidate = token.trim_end_matches('.');
        let is_pointer = candidate.ends_with(".md")
            && (candidate.starts_with("references/") || candidate.starts_with("../"));
        if is_pointer && !pointers.iter().any(|seen| seen == candidate) {
            pointers.push(candidate.to_string());
        }
        token.clear();
    }
    pointers
}

/// Resolve a skill-relative pointer against its skill folder,
/// returning the normalized path relative to the installed
/// skills root. `..` segments pop one folder level; a pointer
/// that would escape the root, or is absolute or malformed,
/// returns `None`.
fn resolve_pointer(skill_folder: &str, pointer: &str) -> Option<String> {
    if pointer.starts_with('/') || pointer.contains('\\') || pointer.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = vec![skill_folder];
    for part in pointer.split('/') {
        match part {
            "" => return None,
            "." => {}
            ".." => {
                parts.pop()?;
            }
            segment => parts.push(segment),
        }
    }
    if parts.len() < 2 {
        return None;
    }
    // A cross-skill hop must land in a sibling skill, and a
    // same-skill pointer must stay under its own folder: both
    // are exactly the normalized join, so only the escape
    // above (or a bare folder) can fail here.
    Some(parts.join("/"))
}

/// Compare a reference map's targets with the files actually
/// present, both as `references/<file>` strings. `Ok` only
/// when the sets are equal; otherwise the error names files
/// missing from the map and map targets with no file.
fn reference_map_coverage(map_targets: &[String], actual_files: &[String]) -> Result<(), String> {
    let map: std::collections::BTreeSet<&str> = map_targets.iter().map(String::as_str).collect();
    let actual: std::collections::BTreeSet<&str> =
        actual_files.iter().map(String::as_str).collect();
    if map == actual {
        return Ok(());
    }
    let missing_from_map: Vec<&str> = actual.difference(&map).copied().collect();
    let without_file: Vec<&str> = map.difference(&actual).copied().collect();
    Err(format!(
        "reference map mismatch: files missing from map {missing_from_map:?}; \
         map targets with no file {without_file:?}"
    ))
}

/// The lines between the opening and closing front-matter
/// fences, or `None` when the file has no such pair.
fn front_matter<'a>(lines: &[&'a str]) -> Option<Vec<&'a str>> {
    if lines.first().is_none_or(|line| line.trim() != "---") {
        return None;
    }
    let closing = lines[1..]
        .iter()
        .position(|line| line.trim() == "---")
        .map(|index| index + 1)?;
    Some(lines[1..closing].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_skill_pointers_resolve_from_the_installed_root() {
        let text = "See `../aw-swe-check/references/protected-inputs.md` and \
                    `../aw-swe-schema/SKILL.md`, plus `references/seam.md` here.";
        let pointers = skill_pointers(text);
        assert_eq!(
            pointers,
            [
                "../aw-swe-check/references/protected-inputs.md",
                "../aw-swe-schema/SKILL.md",
                "references/seam.md",
            ]
        );
        assert_eq!(
            resolve_pointer("aw-swe-schema", &pointers[0]).as_deref(),
            Some("aw-swe-check/references/protected-inputs.md")
        );
        assert_eq!(
            resolve_pointer("aw-swe-check", &pointers[1]).as_deref(),
            Some("aw-swe-schema/SKILL.md")
        );
        assert_eq!(
            resolve_pointer("aw-swe-schema", &pointers[2]).as_deref(),
            Some("aw-swe-schema/references/seam.md")
        );
    }

    #[test]
    fn pointers_escaping_the_skills_root_are_rejected() {
        assert_eq!(resolve_pointer("aw-swe-schema", "../../CHANGELOG.md"), None);
        assert_eq!(
            resolve_pointer("aw-swe-schema", "../aw-swe-check/../../etc/passwd.md"),
            None
        );
        assert_eq!(resolve_pointer("aw-swe-schema", "/etc/passwd.md"), None);
        assert_eq!(
            skill_pointers("Escape `../../outside.md` here."),
            ["../../outside.md"]
        );
    }

    #[test]
    fn domain_pointer_check_requires_a_references_pointer() {
        assert!(has_schema_reference_pointer(
            "See `../aw-swe-schema/references/seam.md` here."
        ));
        // A same-skill pointer alone does not count.
        assert!(!has_schema_reference_pointer(
            "See `references/seam.md` here."
        ));
        // Pointing at the schema skill itself is not a reference pointer.
        assert!(!has_schema_reference_pointer(
            "See `../aw-swe-schema/SKILL.md` here."
        ));
        assert!(!has_schema_reference_pointer("No pointers at all."));
    }

    #[test]
    fn reference_map_must_match_the_actual_reference_files() {
        let actual = vec![
            "references/seam.md".to_string(),
            "references/policy.md".to_string(),
        ];
        let exact_reversed = vec![
            "references/policy.md".to_string(),
            "references/seam.md".to_string(),
        ];
        assert!(reference_map_coverage(&exact_reversed, &actual).is_ok());
        // A file left off the map (orphan) fails.
        let missing_one = vec!["references/seam.md".to_string()];
        let err = reference_map_coverage(&missing_one, &actual).expect_err("expect mismatch");
        assert!(err.contains("references/policy.md"), "{err}");
        // A map target with no file behind it fails.
        let mut extra = actual.clone();
        extra.push("references/gone.md".to_string());
        let err = reference_map_coverage(&extra, &actual).expect_err("expect mismatch");
        assert!(err.contains("references/gone.md"), "{err}");
    }
}
