//! Skills-content acceptance gate suite.
//!
//! Builds `aw-swe` from this checkout, copies the built artifact
//! into this suite's own scratch namespace, and runs the real
//! binary's default install (never an explicit `--source`) in a
//! fresh fixture home whose working directory holds no source
//! tree. It then judges the installed payload itself: the
//! inventory is exactly the six managed skill files, the marker
//! inventories the same six, every marker digest recomputes
//! from the installed bytes and matches the checkout bytes, and
//! each installed file carries the required shape — front
//! matter naming its slug with a concrete `Use when …`
//! description trigger, a body within budget, a non-binding
//! statement, a pointer to `aw-swe --help` for verifier usage
//! with no stale `aw-swe explain` reference, an instruction to
//! set `base` before verifying, and the verify command as the
//! final part of the file. A clean
//! `skills status` is checked against those hashes, then one
//! installed file is hand-edited and status must report drift
//! for exactly that path.
//!
//! The final verify line is an explicit contract decision: the
//! last non-empty line of the final fenced block must be
//! exactly `aw-swe check --changed "$base"`. The bare stem
//! `aw-swe check --changed` without `"$base"` is the negative
//! case: the CLI requires a base value, so the bare form cannot
//! run as shown and mismatches here, naming the file. Each
//! shipped skill's preamble tells the reader to set the shell
//! variable `base` to the intended commit or ref and run from
//! the target repository. The `aw-swe --help` pointer and the
//! absence of any `aw-swe explain` reference are judged as
//! installed text only; this suite never runs `aw-swe explain`.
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
    MARKER_FILE, check_payload, dest_path, load_marker, run_child, skills_dest, status_paths,
};

/// The exact installed inventory: file name and the rule ID its
/// front matter must name. These literals
/// intentionally duplicate the payload the binary embeds: an
/// expectation derived from the checkout or the binary could
/// never catch a missing, extra, or misnamed installed file.
const EXPECTED_SKILLS: [(&str, &str); 6] = [
    ("DEP-006.md", "DEP-006"),
    ("DEP-007.md", "DEP-007"),
    ("DOC-002.md", "DOC-002"),
    ("DOC-004.md", "DOC-004"),
    ("TST-003.md", "TST-003"),
    ("TST-005.md", "TST-005"),
];

/// The one accepted final verify line; see the module docs.
/// The bare command without `"$base"` is a mismatch.
const FINAL_VERIFY_LINE: &str = "aw-swe check --changed \"$base\"";

/// The single installed file hand-edited for the drift case.
const DRIFT_TARGET: &str = "TST-005.md";

/// Maximum skill body lines after the front matter.
const MAX_BODY_LINES: usize = 60;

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
    };
    let mut suite = Suite::new("skills-content");
    case_content(&mut suite, &ctx)?;
    Ok(suite)
}

struct Ctx {
    binary: PathBuf,
    root: PathBuf,
    scratch_root: PathBuf,
}

/// Create this case's fresh fixture home and empty working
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
    let expected_names: Vec<String> = EXPECTED_SKILLS
        .iter()
        .map(|(name, _)| (*name).to_string())
        .collect();
    let mut marker_paths = marker.paths();
    marker_paths.sort();
    let installed_names = installed_inventory(&dest)?;
    suite.check(
        "content: installed and marker inventories are exactly the six expected skills",
        installed_names == expected_names && marker_paths == expected_names,
        &format!(
            "installed {installed_names:?} marker {marker_paths:?} != expected {expected_names:?}"
        ),
    );

    let mut expected = Vec::new();
    for name in &expected_names {
        let bytes = fs::read(ctx.root.join("skills").join(name))
            .map_err(|err| format!("could not read checkout skill {name}: {err}"))?;
        expected.push((name.clone(), bytes));
    }
    check_payload(suite, label, &dest, &marker, &expected);

    for (name, id) in EXPECTED_SKILLS {
        let installed = dest_path(&dest, name);
        match fs::read_to_string(&installed) {
            Ok(text) => check_shape(suite, name, id, &text),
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
                .contains(&format!("{} file(s) matched", EXPECTED_SKILLS.len())),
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

/// The Markdown files present in the installed skills directory,
/// sorted. A directory that cannot be listed is infrastructure.
fn installed_inventory(dest: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let entries =
        fs::read_dir(dest).map_err(|err| format!("could not list {}: {err}", dest.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|err| format!("could not read an entry of {}: {err}", dest.display()))?;
        let path = entry.path();
        if path.is_file() && path.extension().is_some_and(|ext| ext == "md") {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Judge one installed skill's shape: front matter, trigger,
/// body budget, non-binding statement, `aw-swe --help` pointer
/// text with no stale `aw-swe explain` reference, the `base`
/// instruction, and the final verify line. Specificity of the trigger and
/// the soundness of each decision remain a reviewer's judgment;
/// these checks only pin the observable form.
fn check_shape(suite: &mut Suite, name: &str, id: &str, text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let front_matter = front_matter(&lines);
    let slug_ok = front_matter.as_deref().is_some_and(|body| {
        body.iter().any(|line| {
            line.trim()
                .strip_prefix("name:")
                .map(str::trim)
                .is_some_and(|value| value == id.to_lowercase())
        })
    });
    suite.check(
        &format!("content: {name}: front matter names the expected slug"),
        slug_ok,
        &format!("no `name: {}` line in front matter", id.to_lowercase()),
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
        &format!("content: {name}: front matter description is a Use when trigger"),
        trigger_ok,
        "no `description: Use when …` line in front matter",
    );
    let body_ok = front_matter
        .is_some_and(|body| lines.len().saturating_sub(body.len() + 2) <= MAX_BODY_LINES);
    suite.check(
        &format!("content: {name}: body is within {MAX_BODY_LINES} lines"),
        body_ok,
        "no parseable front matter or body over budget",
    );
    suite.check(
        &format!("content: {name}: states the guidance is non-binding"),
        text.contains("Non-binding guidance"),
        "no non-binding statement in installed text",
    );
    suite.check(
        &format!("content: {name}: points to `aw-swe --help` for verifier usage"),
        text.contains("For verifier usage, run `aw-swe --help`"),
        "no `For verifier usage, run `aw-swe --help`` pointer in installed text",
    );
    suite.check(
        &format!("content: {name}: carries no stale `aw-swe explain` pointer"),
        !text.contains("aw-swe explain"),
        "stale `aw-swe explain` pointer in installed text",
    );
    suite.check(
        &format!("content: {name}: tells the reader to set `base` before verifying"),
        text.contains("Set `base`"),
        "no instruction to set `base` in installed text",
    );
    suite.check(
        &format!("content: {name}: final verify line is exactly `{FINAL_VERIFY_LINE}`"),
        final_verify_is_last(&lines),
        "final fenced block does not end the file with the exact verify line",
    );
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

/// True when the file's last fenced block is its final content
/// and that block's last non-empty line is exactly the final
/// verify line.
fn final_verify_is_last(lines: &[&str]) -> bool {
    let Some(close) = lines.iter().rposition(|line| !line.trim().is_empty()) else {
        return false;
    };
    if !lines[close].trim_start().starts_with("```") {
        return false;
    }
    let Some(open) = lines[..close]
        .iter()
        .rposition(|line| line.trim_start().starts_with("```"))
    else {
        return false;
    };
    lines[open + 1..close]
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .is_some_and(|index| lines[open + 1 + index].trim() == FINAL_VERIFY_LINE)
}
