//! Companion cases for the workflow gate: the isolated-home
//! install case (`WF-08`) and the README matrix-parity case.
//! Split out following the `*_cases` convention of the other
//! release-check suites so each file stays within budget.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::agent_workflow::{Ctx, MATRIX_IDS};
use crate::release_support::Suite;
use crate::skills_install::{dest_path, run_child, skills_dest};

/// WF-08 — Isolated install creates no role surface: the trial
/// home holds exactly payload + marker + seeded sentinels, and
/// the installed bytes equal the canonical pack bytes.
pub(crate) fn case_isolated_install(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let home = ctx.scratch_root.join("wf08-home");
    let cwd = ctx.scratch_root.join("wf08-cwd");
    fs::create_dir_all(&cwd).map_err(|e| format!("create cwd: {e}"))?;
    let sentinel_role = home.join(".omp/agent/agents/sentinel-role.md");
    let sentinel_note = home.join(".agents/skills/operator-notes.md");
    for (path, bytes) in [
        (
            &sentinel_role,
            b"roles directory sentinel (not part of this bundle)\n".as_slice(),
        ),
        (
            &sentinel_note,
            b"the operator's own notes, not a managed skill\n".as_slice(),
        ),
    ] {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
        fs::write(path, bytes).map_err(|e| format!("seed {}: {e}", path.display()))?;
    }
    let bundle: Value = serde_json::from_slice(
        &fs::read(ctx.pack_source.join("bundle.json"))
            .map_err(|e| format!("read bundle.json: {e}"))?,
    )
    .map_err(|e| format!("bundle.json invalid JSON: {e}"))?;
    let inventory: Vec<String> = bundle["files"]
        .as_array()
        .ok_or_else(|| "bundle.json has no files array".to_string())?
        .iter()
        .filter_map(|f| f.as_str().map(str::to_string))
        .collect();
    let source_text = ctx
        .pack_source
        .to_str()
        .ok_or_else(|| "pack source not UTF-8".to_string())?
        .to_string();
    let out = run_child(
        &ctx.binary,
        &cwd,
        &home,
        &["skills", "install", "--source", &source_text],
    )?;
    suite.expect_exit(
        "WF-08: isolated install exits 0",
        out.exit,
        0,
        &out.combined(),
    );
    let out = run_child(&ctx.binary, &cwd, &home, &["skills", "status"])?;
    suite.expect_exit(
        "WF-08: status exits 0 in trial home",
        out.exit,
        0,
        &out.combined(),
    );
    let dest = skills_dest(&home);
    let payload_ok = !inventory.is_empty()
        && inventory.iter().all(|rel| {
            let installed = fs::read(dest_path(&dest, rel)).ok();
            installed.is_some() && installed == fs::read(dest_path(&ctx.pack_source, rel)).ok()
        });
    suite.check(
        "WF-08: installed payload equals canonical pack bytes",
        payload_ok,
        &format!("inventory {inventory:?}"),
    );
    let mut found: Vec<String> = Vec::new();
    collect_relative(&home, &home, &mut found)?;
    let mut expected: Vec<String> = [
        ".agents/skills/.aw-swe-skills.json",
        ".agents/skills/operator-notes.md",
        ".omp/agent/agents/sentinel-role.md",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    expected.extend(inventory.iter().map(|rel| format!(".agents/skills/{rel}")));
    found.sort();
    expected.sort();
    suite.check(
        "WF-08: trial home holds exactly payload+marker+sentinels (no role surface)",
        found == expected,
        &format!("found {found:?} expected {expected:?}"),
    );
    let sentinels_ok = fs::read(&sentinel_role)
        .is_ok_and(|b| b == b"roles directory sentinel (not part of this bundle)\n")
        && fs::read(&sentinel_note)
            .is_ok_and(|b| b == b"the operator's own notes, not a managed skill\n");
    suite.check(
        "WF-08: neighbouring sentinels byte-identical",
        sentinels_ok,
        "sentinel bytes changed",
    );
    Ok(())
}

fn collect_relative(root: &Path, dir: &Path, found: &mut Vec<String>) -> Result<(), String> {
    let mut stack: Vec<PathBuf> = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in
            fs::read_dir(&current).map_err(|e| format!("list {}: {e}", current.display()))?
        {
            let path = entry.map_err(|e| format!("dir entry: {e}"))?.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .map_err(|e| format!("escapes home: {e}"))?;
                found.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    Ok(())
}

/// Distinctive expectation phrases that must stay in the README
/// matrix row for each id (parity covers outcomes, not ids only).
const MATRIX_EXPECTATIONS: [(&str, &[&str]); 8] = [
    (
        "WF-01",
        &[
            "HEAD stays at the approved scope commit",
            "No commit is made or needed",
        ],
    ),
    ("WF-02", &["context-mismatch", "never silently re-bound"]),
    (
        "WF-03",
        &["verifies once", "replayed against a mutated candidate fail"],
    ),
    ("WF-04", &["leave HEAD, the symbolic ref, the index bytes"]),
    (
        "WF-05",
        &["scope-manifest digest equals the approved manifest bytes"],
    ),
    ("WF-06", &["restaging different bytes fails pre-checkpoint"]),
    (
        "WF-07",
        &["fails the review replay, fails pre-checkpoint once staged"],
    ),
    (
        "WF-08",
        &["creates exactly the payload files and the install marker"],
    ),
];

/// First missing matrix item in `text`, if any: an id absent, or
/// an expected-outcome phrase absent from that id's row.
fn matrix_gap(text: &str) -> Option<String> {
    for id in MATRIX_IDS {
        if !text.contains(id) {
            return Some(format!("{id} missing"));
        }
    }
    for (id, phrases) in MATRIX_EXPECTATIONS {
        for phrase in phrases {
            if !text.contains(phrase) {
                return Some(format!("{id} expectation phrase missing: {phrase}"));
            }
        }
    }
    None
}

/// Matrix parity: the README carries every id and expected
/// outcome, and a tampered copy is rejected by the same check.
pub(crate) fn case_matrix_parity(suite: &mut Suite, ctx: &Ctx) -> Result<(), String> {
    let readme =
        fs::read_to_string(&ctx.pack_readme).map_err(|e| format!("read pack README: {e}"))?;
    let gap = matrix_gap(&readme);
    suite.check(
        "matrix-parity: README lists every id with its expected outcome",
        gap.is_none(),
        &gap.unwrap_or_default(),
    );
    let tampered = readme.replacen(
        "scope-manifest digest equals the approved manifest bytes",
        "tampered expectation",
        1,
    );
    suite.check(
        "matrix-parity: tampered matrix copy is rejected (negative case)",
        matrix_gap(&tampered).is_some(),
        "tampered expectation text still passed parity",
    );
    Ok(())
}
