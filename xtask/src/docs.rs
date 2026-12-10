//! Generated rule-catalog documentation.
//!
//! Renders the embedded active catalog through the report renderer
//! and writes the bytes to `docs/rules.md`, or -- with `--check` --
//! compares the file against a fresh render without modifying it.
//! Drift is exit 1; a read or render failure is exit 2.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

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
    let target = target_path(&root);
    if check {
        return match check_path(&target, &rendered) {
            Ok(true) => {
                println!("docs: ok ({})", target.display());
                0
            }
            Ok(false) => {
                eprintln!(
                    "docs: drift: {} does not match a fresh render; \
                     regenerate with `cargo xtask docs rules`",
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
    match fs::write(&target, &rendered) {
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
}
