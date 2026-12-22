//! Schema-docs acceptance gate suite.
//!
//! The suite guards the two published descriptions of the same
//! contracts against drift:
//!
//! - Leg A runs the in-crate `schema_docs_*` tests
//!   (`cargo test --workspace schema_docs`). Those tests build
//!   exhaustive literals of the serde structs behind every
//!   documented surface, serialize real key sets, and compare
//!   them with the field tables in
//!   `skills/aw-swe-schema/references/` (plus the shipped
//!   `schema/*.json` property sets and the schema version
//!   constants), so adding, renaming, or removing a field,
//!   enum value, or version string breaks the build or the
//!   comparison.
//! - Leg B builds `aw-swe` and runs the global and per-command
//!   `--help` paths: every help text must exit 0, the top-level
//!   help must contain every lane section heading (the single
//!   source the per-command texts are composed from) and the
//!   `--gates`/lock mentions pinned per lane (check, doctor,
//!   catalog init), every
//!   repository pointer named in help (`skills/aw-swe-schema/
//!   references/<file>.md`, `schema/context.schema.json`,
//!   `schema/result.schema.json`, `plugins/acme-tools`) must
//!   resolve to an existing file, and `docs/cli.md` must match
//!   fresh captures (the same render the `docs cli` command
//!   checks).
//!
//! Leg B needs only Cargo/Rust. Exit codes: 0 when every leg
//! ran and matched, 1 when a case ran but mismatched, 2 when a
//! case could not be built or run at all. This is a standalone
//! suite: it is not part of any `r1`-`r6` aggregate.

use std::env;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::docs;
use crate::release_support::{Suite, build_aw_swe};

/// Section headings every lane section in the top-level help
/// opens with. The parent paths (`scope`, `plugin`, `skills`,
/// `receipt`, `catalog`) print their child sections, so the
/// twelve leaf headings cover all seventeen captured paths.
const SECTION_HEADINGS: &[&str] = &[
    "check:\n",
    "scope init:\n",
    "scope check:\n",
    "scope seam derive:\n",
    "doctor:\n",
    "audit:\n",
    "catalog init:\n",
    "plugin test:\n",
    "skills install:\n",
    "skills status:\n",
    "receipt capture:\n",
    "receipt verify:\n",
];

/// Minimum number of `schema_docs_*` tests Leg A must execute:
/// at least one per documented surface.
const MIN_LEG_A_TESTS: usize = 16;

/// Help mentions the lock/gates surfaces must keep in their lane
/// texts. The per-command captures (`check`, `doctor`,
/// `catalog init`) are the same texts the top-level help composes
/// the `CHECK`/`DOCTOR`/`CATALOG_INIT` sections from, so pinning
/// the captures pins the parents too.
const CHECK_HELP_MENTIONS: &[&str] = &[
    "--gates",
    "gates.toml at the base",
    "aw-swe.lock",
    "isolated runner with no credentials and no network",
    "incomplete gate",
];
const DOCTOR_HELP_MENTIONS: &[&str] = &["aw-swe.lock", "structured lock result", "not_pinned"];
const CATALOG_INIT_HELP_MENTIONS: &[&str] = &[
    "aw-swe.lock",
    "written only when the run is conflict-free",
    "not updated",
];

/// Run the gate suite; see the module docs for exit codes.
pub fn run() -> i32 {
    match run_inner() {
        Ok(suite) if suite.failures.is_empty() => {
            println!(
                "schema-docs: ok ({} checks executed and matched)",
                suite.checks()
            );
            0
        }
        Ok(suite) => {
            for failure in &suite.failures {
                eprintln!("schema-docs: FAILED {failure}");
            }
            eprintln!(
                "schema-docs: {} of {} check(s) failed",
                suite.failures.len(),
                suite.checks()
            );
            1
        }
        Err(err) => {
            eprintln!("schema-docs: infrastructure failure: {err}");
            2
        }
    }
}

fn run_inner() -> Result<Suite, String> {
    let root = docs::workspace_root();
    let mut suite = Suite::new("schema-docs");
    leg_a(&mut suite, &root)?;
    leg_b(&mut suite, &root)?;
    Ok(suite)
}

/// Leg A: run the workspace `schema_docs_*` tests and count the
/// tests that actually executed, so a filter that matches
/// nothing can never pass silently.
fn leg_a(suite: &mut Suite, root: &Path) -> Result<(), String> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .current_dir(root)
        .args(["test", "--workspace", "schema_docs"])
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("could not run `cargo test --workspace schema_docs`: {err}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let executed = executed_test_count(&text);
    let name = format!("leg-a: cargo test --workspace schema_docs ran {executed} test(s)");
    suite.check(
        &name,
        output.status.success() && executed >= MIN_LEG_A_TESTS,
        &format!(
            "exit {:?}; executed {executed} schema_docs test(s), need at least \
             {MIN_LEG_A_TESTS}; output tail: {}",
            output.status.code(),
            tail(&text, 2000)
        ),
    );
    Ok(())
}

/// Sum the `passed` counts from every cargo test summary line.
fn executed_test_count(output: &str) -> usize {
    let mut total = 0usize;
    for line in output.lines() {
        let Some(rest) = line.trim().strip_prefix("test result:") else {
            continue;
        };
        for part in rest.split(';') {
            let part = part.trim();
            if let Some(count) = part.strip_suffix("passed").and_then(|count| {
                count
                    .trim()
                    .rsplit(' ')
                    .next()
                    .and_then(|count| count.parse::<usize>().ok())
            }) {
                total += count;
            }
        }
    }
    total
}

fn tail(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let start = text
        .char_indices()
        .rev()
        .nth(max_chars - 1)
        .map(|(index, _)| index)
        .unwrap_or(0);
    text[start..].to_string()
}

/// Leg B: build the binary, run every help path, resolve the
/// pointers help names, and compare `docs/cli.md` with fresh
/// captures.
fn leg_b(suite: &mut Suite, root: &Path) -> Result<(), String> {
    let aw_exe = build_aw_swe(root)?;

    let (code, global) = run_help(&aw_exe, root, &["--help"])?;
    suite.expect_exit("leg-b: `aw-swe --help` exits 0", code, 0, &global);
    suite.check(
        "leg-b: global help starts with the usage header and carries exit codes",
        global.starts_with("Usage: aw-swe") && global.contains("\nExit codes:\n"),
        "global help does not look like the binary usage text",
    );
    let missing_headings = missing_section_headings(&global, SECTION_HEADINGS);
    suite.check(
        "leg-b: top-level help contains every section heading",
        missing_headings.is_empty(),
        &format!("missing section heading(s): {missing_headings:?}"),
    );
    let missing_global_mentions =
        missing_mentions(&global, &["--gates", "gates.toml", "aw-swe.lock"]);
    suite.check(
        "leg-b: top-level help carries the --gates and lock mentions",
        missing_global_mentions.is_empty(),
        &format!("missing help mention(s): {missing_global_mentions:?}"),
    );

    let mut texts: Vec<String> = vec![global];
    let mut lane_texts: Vec<(String, String)> = Vec::new();
    for path in docs::CLI_HELP_PATHS {
        let label = path.join(" ");
        let mut args: Vec<&str> = path.to_vec();
        args.push("--help");
        let (code, text) = run_help(&aw_exe, root, &args)?;
        suite.expect_exit(
            &format!("leg-b: `aw-swe {label} --help` exits 0"),
            code,
            0,
            &text,
        );
        let first_line = text.lines().next().unwrap_or_default();
        suite.check(
            &format!("leg-b: `aw-swe {label} --help` prints its own section"),
            first_line.ends_with(':') && text.contains("\nExit codes:\n"),
            &format!("unexpected help shape, first line: {first_line:?}"),
        );
        lane_texts.push((label.clone(), text.clone()));
        texts.push(text);
    }

    for (label, mentions) in [
        ("check", CHECK_HELP_MENTIONS),
        ("doctor", DOCTOR_HELP_MENTIONS),
        ("catalog init", CATALOG_INIT_HELP_MENTIONS),
    ] {
        let Some((_, text)) = lane_texts.iter().find(|(seen, _)| seen == label) else {
            suite.check(
                &format!("leg-b: `aw-swe {label} --help` was captured"),
                false,
                "lane help not captured",
            );
            continue;
        };
        let missing = missing_mentions(text, mentions);
        suite.check(
            &format!("leg-b: `aw-swe {label} --help` carries its lock/gates mentions"),
            missing.is_empty(),
            &format!("missing help mention(s) in `{label}` help: {missing:?}"),
        );
    }

    let missing = missing_pointers(root, &texts);
    suite.check(
        "leg-b: every pointer named in help resolves to an existing file",
        missing.is_empty(),
        &format!("unresolved help pointer(s): {missing:?}"),
    );

    let rendered = docs::render_cli_docs(root)?;
    let matches = docs::check_path(&docs::cli_target_path(root), &rendered)?;
    suite.check(
        "leg-b: docs/cli.md matches fresh global and per-command captures",
        matches,
        "run `cargo xtask docs cli` to regenerate docs/cli.md",
    );
    Ok(())
}

/// Run one help invocation, returning its exit code and combined
/// stdout (help only). A spawn failure is infrastructure.
fn run_help(aw_exe: &Path, root: &Path, args: &[&str]) -> Result<(i32, String), String> {
    let output = Command::new(aw_exe)
        .current_dir(root)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| {
            format!(
                "could not run {} {}: {err}",
                aw_exe.display(),
                args.join(" ")
            )
        })?;
    Ok((
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
    ))
}

/// The literal mentions from `expected` that `text` does not
/// contain, in order.
fn missing_mentions<'a>(text: &str, expected: &[&'a str]) -> Vec<&'a str> {
    expected
        .iter()
        .copied()
        .filter(|mention| !text.contains(mention))
        .collect()
}

/// The section headings from `expected` that `global` does not
/// contain, in order.
fn missing_section_headings<'a>(global: &str, expected: &[&'a str]) -> Vec<&'a str> {
    expected
        .iter()
        .copied()
        .filter(|heading| !global.contains(heading))
        .collect()
}

/// Every distinct repository pointer named in any of `texts`
/// (a schema reference file, a shipped JSON schema, or the
/// example plugin tree) whose path under `root` does not exist.
fn missing_pointers(root: &Path, texts: &[String]) -> Vec<String> {
    let mut missing = Vec::new();
    for pointer in help_pointers(texts) {
        if !root.join(&pointer).exists() {
            missing.push(pointer);
        }
    }
    missing
}

/// Every distinct repository pointer named in the texts: a
/// `skills/aw-swe-schema/references/<file>.md` reference, one
/// of the two shipped `schema/<name>.schema.json` files, or the
/// `plugins/acme-tools` example tree (a path under it counts as
/// the tree itself).
fn help_pointers(texts: &[String]) -> Vec<String> {
    fn is_path_char(ch: char) -> bool {
        ch.is_alphanumeric() || matches!(ch, '/' | '-' | '_' | '.')
    }
    fn is_pointer(candidate: &str) -> bool {
        (candidate.starts_with("skills/aw-swe-schema/references/") && candidate.ends_with(".md"))
            || candidate == "schema/context.schema.json"
            || candidate == "schema/result.schema.json"
            || candidate == "plugins/acme-tools"
            || candidate.starts_with("plugins/acme-tools/")
    }
    let mut pointers: Vec<String> = Vec::new();
    for text in texts {
        let mut token = String::new();
        for ch in text.chars().chain([' ']) {
            if is_path_char(ch) {
                token.push(ch);
                continue;
            }
            let candidate = token.trim_end_matches('.');
            if is_pointer(candidate) && !pointers.iter().any(|seen| seen == candidate) {
                pointers.push(candidate.to_string());
            }
            token.clear();
        }
    }
    pointers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangling_help_pointer_is_reported_missing() {
        let root = docs::workspace_root();
        let texts = vec![
            "Schema: skills/aw-swe-schema/references/seam.md and \
             skills/aw-swe-schema/references/nope.md; schema/context.schema.json; \
             plugins/acme-tools/plugin.toml here."
                .to_string(),
        ];
        assert_eq!(
            missing_pointers(&root, &texts),
            ["skills/aw-swe-schema/references/nope.md"]
        );
    }

    #[test]
    fn missing_help_mention_is_reported() {
        let text =
            "check help --gates gates.toml isolated runner with no credentials and no network";
        assert_eq!(
            missing_mentions(text, &["--gates", "aw-swe.lock"]),
            ["aw-swe.lock"]
        );
        assert!(missing_mentions(text, &["--gates"]).is_empty());
    }

    #[test]
    fn missing_section_heading_is_reported() {
        let global = "Usage: aw-swe <command> [options]\n\ncheck:\n  x\n\naudit:\n  y\n";
        assert_eq!(
            missing_section_headings(global, &["check:\n", "doctor:\n", "audit:\n"]),
            ["doctor:\n"]
        );
    }

    #[test]
    fn tail_keeps_only_the_last_chars() {
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(tail("abcdef", 6), "abcdef");
        assert_eq!(tail("abcdef", 99), "abcdef");
        assert_eq!(tail("abcdef", 0), "");
        assert_eq!(tail("aébc", 2), "bc");
    }

    #[test]
    fn executed_count_sums_cargo_test_summaries_and_ignores_noise() {
        let output = "running 3 tests\ntest result: ok. 3 passed; 0 failed; 0 ignored\n\
                      running 0 tests\ntest result: ok. 0 passed; 0 failed\n\
                      test result: FAILED. 1 passed; 2 failed\n";
        assert_eq!(executed_test_count(output), 4);
        assert_eq!(executed_test_count("no summaries here\n"), 0);
    }
}
