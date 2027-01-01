//! Generated documentation.
//!
//! Renders the embedded active catalog through the report renderer
//! and writes the bytes to `docs/rules.md`, or -- with `--check` --
//! compares the file against a fresh render without modifying it.
//! Drift is exit 1; a read or render failure is exit 2.
//!
//! The CLI reference follows the same contract: its generated
//! sections are the real stdout of `aw-swe --help` and of each
//! per-command `<path> --help` (captured from
//! `cargo run -q -p swe-cli -- <path> --help`), framed by
//! hand-written lane guidance that repeats no flags or exit codes.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use swe_registry::{embedded_catalog, parse_record};
use swe_report::{RuleDocView, render_rules_markdown};

/// Run the docs command: render the embedded catalog and either
/// write `docs/rules.md` or, when `check` is set, only compare it.
pub fn run(check: bool) -> i32 {
    let root = workspace_root();
    let rendered = match render_catalog() {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!("docs: {err}");
            return 2;
        }
    };
    finish(
        &target_path(&root),
        &rendered,
        check,
        "cargo xtask docs rules",
    )
}

/// Run the CLI docs command: capture `aw-swe --help` from the real
/// binary and either write `docs/cli.md` or, when `check` is set,
/// only compare it against a fresh capture.
pub fn run_cli(check: bool) -> i32 {
    let root = workspace_root();
    let rendered = match render_cli_docs(&root) {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!("docs: {err}");
            return 2;
        }
    };
    finish(
        &cli_target_path(&root),
        &rendered,
        check,
        "cargo xtask docs cli",
    )
}

/// Write `rendered` to `target`, or when `check` is set only compare
/// it. Drift is exit 1; a read or write failure is exit 2.
fn finish(target: &Path, rendered: &[u8], check: bool, regenerate: &str) -> i32 {
    if check {
        return match check_path(target, rendered) {
            Ok(true) => {
                println!("docs: ok ({})", target.display());
                0
            }
            Ok(false) => {
                eprintln!(
                    "docs: drift: {} does not match a fresh render; \
                     regenerate with `{regenerate}`",
                    target.display()
                );
                1
            }
            Err(err) => {
                eprintln!("docs: {err}");
                2
            }
        };
    }
    if let Some(parent) = target.parent()
        && let Err(err) = fs::create_dir_all(parent)
    {
        eprintln!("docs: could not create {}: {err}", parent.display());
        return 2;
    }
    match fs::write(target, rendered) {
        Ok(()) => {
            println!("docs: wrote {}", target.display());
            0
        }
        Err(err) => {
            eprintln!("docs: could not write {}: {err}", target.display());
            2
        }
    }
}

/// Repository root, derived from this package's manifest directory.
pub(crate) fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The generated file this command owns.
pub(crate) fn target_path(root: &Path) -> PathBuf {
    root.join("docs/rules.md")
}

/// Render the embedded catalog to UTF-8/LF bytes. A record that
/// fails to parse, or parses with error diagnostics, is a render
/// error rather than partial output.
pub(crate) fn render_catalog() -> Result<Vec<u8>, String> {
    let mut views: Vec<RuleDocView> = Vec::new();
    for (name, text) in embedded_catalog() {
        let parsed = parse_record(*name, text);
        let first_error = parsed
            .diagnostics
            .iter()
            .find(|diag| diag.is_error())
            .map(|diag| format!("{}: {}", diag.code, diag.message));
        let record = parsed.record.ok_or_else(|| {
            format!(
                "embedded catalog record {name} did not parse: {}",
                first_error
                    .clone()
                    .unwrap_or_else(|| "unknown error".to_string())
            )
        })?;
        if let Some(error) = first_error {
            return Err(format!(
                "embedded catalog record {name} has an error diagnostic: {error}"
            ));
        }
        views.push(RuleDocView {
            id: record.id.clone(),
            version: record.version,
            kind: record.kind.as_str().to_string(),
            claim: record.claim.clone(),
            trigger: record.trigger.clone(),
            applies_include: record.applies.include.clone(),
            applies_exclude: record.applies.exclude.clone(),
            verifier: record.verifier.clone(),
            predicate: record.predicate.clone(),
            gate: record.binding.gate.clone(),
            required: record.binding.required,
            severity: record.binding.severity.clone(),
            precedence: record.precedence.as_str().to_string(),
            verdict: record.verdict.as_str().to_string(),
            consumer: record.consumer.clone(),
            bypass: record.bypass.clone(),
            fixtures_red: record.fixtures.red.clone(),
            fixtures_green: record.fixtures.green.clone(),
            evidence: record.evidence.clone(),
            status: record.status.as_str().to_string(),
            owner: record.owner.clone(),
            superseded_by: record.superseded_by.clone(),
        });
    }
    let rendered = render_rules_markdown(&views);
    if rendered.contains('\r') {
        return Err("rendered catalog contains CR characters".to_string());
    }
    Ok(rendered.into_bytes())
}

/// Compare `path` against `expected` bytes. `Ok(false)` is drift;
/// the file is only read, never written.
pub(crate) fn check_path(path: &Path, expected: &[u8]) -> Result<bool, String> {
    let actual =
        fs::read(path).map_err(|err| format!("could not read {}: {err}", path.display()))?;
    Ok(actual == expected)
}

/// The generated CLI file this command owns.
pub(crate) fn cli_target_path(root: &Path) -> PathBuf {
    root.join("docs/cli.md")
}

/// Every per-command help path captured into `docs/cli.md`, in
/// page order. Parent paths capture their child sections exactly
/// as the binary prints them.
pub(crate) const CLI_HELP_PATHS: &[&[&str]] = &[
    &["check"],
    &["scope"],
    &["scope", "init"],
    &["scope", "check"],
    &["scope", "seam", "derive"],
    &["doctor"],
    &["audit"],
    &["preview"],
    &["plan"],
    &["catalog"],
    &["catalog", "init"],
    &["plugin"],
    &["plugin", "test"],
    &["skills"],
    &["skills", "install"],
    &["skills", "status"],
    &["receipt"],
    &["receipt", "capture"],
    &["receipt", "verify"],
];

/// Render `docs/cli.md`: hand-written lane guidance framing the
/// captured global and per-command `--help` stdout between
/// generated markers.
pub(crate) fn render_cli_docs(root: &Path) -> Result<Vec<u8>, String> {
    let help = capture_help(root, &["--help"])?;
    let mut captures = Vec::with_capacity(CLI_HELP_PATHS.len());
    for path in CLI_HELP_PATHS {
        let mut args: Vec<&str> = path.to_vec();
        args.push("--help");
        let text = capture_help(root, &args)?;
        captures.push((path.join(" "), text));
    }
    render_cli_with_captures(&help, &captures)
}

/// Frame the captured global help plus per-command captures as
/// `docs/cli.md`. The global help must look like the binary's own
/// usage (usage header plus the exit-code section), and each
/// per-command capture must open with its section heading and
/// carry its own exit-code lines; anything else is a capture
/// failure, not a page to publish.
pub(crate) fn render_cli_with_captures(
    help: &str,
    captures: &[(String, String)],
) -> Result<Vec<u8>, String> {
    fn normalized(text: &str) -> String {
        let text = text.replace("\r\n", "\n");
        if text.ends_with('\n') {
            text
        } else {
            format!("{text}\n")
        }
    }
    let help = normalized(help);
    if !help.starts_with("Usage: aw-swe") || !help.contains("\nExit codes:\n") {
        return Err(
            "captured `aw-swe --help` output does not look like the binary usage text".to_string(),
        );
    }
    let mut rendered = format!(
        "{CLI_GUIDE}<!-- BEGIN GENERATED: stdout of `aw-swe --help`; \
         do not edit by hand -- regenerate with `cargo xtask docs cli` -->\n\
         ```text\n{help}```\n\
         <!-- END GENERATED -->\n"
    );
    if !captures.is_empty() {
        rendered.push_str("\n## Per-command help\n");
        for (label, text) in captures {
            let text = normalized(text);
            let first_line = text.lines().next().unwrap_or_default();
            if !first_line.ends_with(':') || !text.contains("\nExit codes:\n") {
                return Err(format!(
                    "captured `aw-swe {label} --help` output does not look like \
                     a lane help section (section heading plus exit codes)"
                ));
            }
            rendered.push_str(&format!(
                "\n### `aw-swe {label} --help`\n\n\
                 <!-- BEGIN GENERATED: stdout of `aw-swe {label} --help`; \
                 do not edit by hand -- regenerate with `cargo xtask docs cli` -->\n\
                 ```text\n{text}```\n\
                 <!-- END GENERATED -->\n"
            ));
        }
    }
    rendered.push_str(
        "\n## Regenerating and checking\n\n\
         Regenerate this file from the current binary:\n\n\
         ```text\ncargo xtask docs cli\n```\n\n\
         Check it without modifying it (drift exits 1, a capture or read\n\
         failure exits 2):\n\n\
         ```text\ncargo xtask docs cli --check\n```\n",
    );
    if rendered.contains('\r') {
        return Err("rendered CLI reference contains CR characters".to_string());
    }
    Ok(rendered.into_bytes())
}

/// Capture the real binary's help stdout for `args` (a lane path
/// plus `--help`, or just `--help`) via
/// `cargo run -q -p swe-cli -- <args>` at the workspace root.
fn capture_help(root: &Path, args: &[&str]) -> Result<String, String> {
    let label = args.join(" ");
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root)
        .args(["run", "-q", "-p", "swe-cli", "--"])
        .args(args);
    let output = cmd
        .output()
        .map_err(|err| format!("could not run `cargo run -q -p swe-cli -- {label}`: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "could not capture `aw-swe {label}` ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|err| format!("`aw-swe {label}` output is not UTF-8: {err}"))
}

/// Hand-written part of `docs/cli.md`: choosing a lane by intent.
/// Command names only -- exact flags and exit codes live solely in
/// the generated help text below, and examples plus the trust
/// boundary live in the guide (`docs/guide.md`).
const CLI_GUIDE: &str = "\
# `aw-swe` CLI reference

Command index for the `aw-swe` binary, generated from its own
`--help` output. This page answers \"which command\" and \"what are
its exact flags and exit codes\"; the guide (`docs/guide.md`) keeps the worked
examples and the trust guidance, and is not repeated here.

## Choosing a lane

Pick by intent, then read that command's exact spelling in the
generated reference below:

| Intent | Lane |
|---|---|
| Verify a change against committed policy | `check` |
| Create an approved scope manifest (commit it before relying on it) | `scope init` |
| Judge a head against an approved scope manifest | `scope check` |
| Derive a seam draft from a range (a draft, never an approval) | `scope seam derive` |
| Lint a catalog snapshot and replay its fixtures | `doctor` |
| Report metrics only; this lane never gates | `audit` |
| Preview a repository read-only without running gates or writing | `preview` |
| Vendor the rule catalog embedded in this binary into a repository | `catalog init` |
| Test a plugin locally as trusted code (not a sandbox) | `plugin test` |
| Install a skills bundle into the home directory | `skills install` |
| Report drift against the last install marker; never writes | `skills status` |
| Freeze a candidate receipt from an approved context | `receipt capture` |
| Verify a frozen receipt against its context later | `receipt verify` |

Field tables for the formats these commands read and write
(manifests, policies, reports, receipts) live in the
`aw-swe-schema` skill references -- `skills/aw-swe-schema/references/*.md`
in the checkout, installed under `~/.agents/skills/aw-swe-schema/references/`
after `aw-swe skills install` -- and are not repeated here.

## Generated reference

";

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn render_covers_every_embedded_active_rule_sorted() {
        let bytes = render_catalog().expect("embedded catalog renders");
        let text = String::from_utf8(bytes).expect("UTF-8");
        for (name, _) in embedded_catalog() {
            let id = name.trim_end_matches(".toml");
            assert!(text.contains(&format!("## {id}")), "{text}");
        }
        let scp = text.find("## SCP-001").expect("SCP section");
        let sup = text.find("## SUP-001").expect("SUP section");
        assert!(scp < sup, "sections sorted by id: {text}");
        assert!(!text.contains('\r'), "LF only: {text}");
    }

    #[test]
    fn check_reports_drift_without_modifying_the_file() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|dur| dur.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!(
            "aw-swe-docs-check-{}-{nanos}.md",
            std::process::id()
        ));
        let expected = b"expected\n".to_vec();
        let drifted = b"expectedX\n".to_vec();
        fs::write(&path, &drifted).expect("write drifted file");
        assert_eq!(check_path(&path, &expected), Ok(false));
        assert_eq!(fs::read(&path).expect("read back"), drifted);
        fs::write(&path, &expected).expect("write matching file");
        assert_eq!(check_path(&path, &expected), Ok(true));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn cli_render_frames_help_between_generated_markers() {
        let help = "Usage: aw-swe <command> [options]\n\nExit codes:\n  check: 0 pass\n";
        let bytes = render_cli_with_captures(help, &[]).expect("help frames");
        let text = String::from_utf8(bytes).expect("UTF-8");
        let guide = text.find("## Choosing a lane").expect("lane guide");
        let begin = text.find("<!-- BEGIN GENERATED").expect("begin marker");
        let end = text.find("<!-- END GENERATED -->").expect("end marker");
        assert!(guide < begin && begin < end, "{text}");
        assert!(
            text.contains(
                "```text\nUsage: aw-swe <command> [options]\n\nExit codes:\n  check: 0 pass\n```\n"
            ),
            "{text}"
        );
        assert!(text.contains("cargo xtask docs cli --check"), "{text}");
        assert!(!text.contains('\r'), "LF only: {text}");
    }

    #[test]
    fn cli_render_rejects_help_without_usage_shape() {
        assert!(render_cli_with_captures("not usage\n", &[]).is_err());
        assert!(render_cli_with_captures("Usage: aw-swe\nno exits\n", &[]).is_err());
        assert!(render_cli_with_captures("", &[]).is_err());
    }

    #[test]
    fn cli_render_frames_per_command_captures_under_their_own_markers() {
        let help = "Usage: aw-swe <command> [options]\n\nExit codes:\n  check: 0 pass\n";
        let captures = vec![
            (
                "check".to_string(),
                "check:\n  Verify things.\n\nExit codes:\n  check: 0 pass\n".to_string(),
            ),
            (
                "receipt verify".to_string(),
                "receipt verify:\n  Verify a receipt.\n\nExit codes:\n  receipt verify: 0 pass\n"
                    .to_string(),
            ),
        ];
        let bytes = render_cli_with_captures(help, &captures).expect("per-command captures frame");
        let text = String::from_utf8(bytes).expect("UTF-8");
        let global = text.find("```text\nUsage: aw-swe").expect("global capture");
        let per_command = text
            .find("## Per-command help")
            .expect("per-command section");
        let check = text
            .find("### `aw-swe check --help`")
            .expect("check capture");
        let receipt = text
            .find("### `aw-swe receipt verify --help`")
            .expect("receipt capture");
        let regen = text
            .find("## Regenerating and checking")
            .expect("regen section");
        assert!(
            global < per_command && per_command < check && check < receipt && receipt < regen,
            "{text}"
        );
        assert!(
            text.contains("<!-- BEGIN GENERATED: stdout of `aw-swe receipt verify --help`"),
            "{text}"
        );
        assert!(text.contains("`receipt capture`"), "lane table: {text}");
        assert!(text.contains("`receipt verify`"), "lane table: {text}");
        assert!(text.contains("`catalog init`"), "lane table: {text}");
        assert!(
            text.contains("aw-swe-schema/references/"),
            "schema pointer: {text}"
        );
        assert_eq!(text.matches("<!-- BEGIN GENERATED").count(), 3, "{text}");
        assert!(!text.contains('\r'), "LF only: {text}");
    }

    #[test]
    fn cli_render_rejects_per_command_help_without_lane_shape() {
        let help = "Usage: aw-swe <command> [options]\n\nExit codes:\n  check: 0 pass\n";
        // No exit-code lines in the per-command capture.
        let no_exits = vec![("check".to_string(), "check:\n  Verify.\n".to_string())];
        assert!(render_cli_with_captures(help, &no_exits).is_err());
        // No section heading opening the per-command capture.
        let no_heading = vec![(
            "check".to_string(),
            "Usage: aw-swe\n\nExit codes:\n  check: 0 pass\n".to_string(),
        )];
        assert!(render_cli_with_captures(help, &no_heading).is_err());
        assert_eq!(CLI_HELP_PATHS.len(), 18);
    }
}
