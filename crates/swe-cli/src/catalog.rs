//! `catalog init` command: parse its arguments and vendor the
//! embedded catalog through `swe-app`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use swe_app::catalog_init::{CatalogInitError, CatalogInitReport, CatalogSelection};

use super::{is_help_token, take_once, value_at};

#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    pub root: Option<PathBuf>,
    pub selection: CatalogSelection,
    pub force: bool,
    pub json: bool,
}

pub(crate) fn parse(args: &[OsString]) -> Result<crate::Command, String> {
    let Some(subcommand) = args.first() else {
        return Err("missing catalog subcommand; expected `init`".to_string());
    };
    match subcommand.to_str() {
        Some("init") => parse_init(&args[1..]),
        Some("--help") | Some("-h") | Some("help") if args.len() == 1 => {
            Ok(crate::Command::HelpFor(crate::usage::Section::CatalogInit))
        }
        _ => Err(format!(
            "unknown catalog subcommand `{}`; expected `init`",
            subcommand.to_string_lossy()
        )),
    }
}

fn split_values(flag: &str, value: &str) -> Result<Vec<String>, String> {
    let mut values = Vec::new();
    for element in value.split(',') {
        let trimmed = element.trim();
        if trimmed.is_empty() {
            return Err(format!("empty element in `{flag}` value `{value}`"));
        }
        values.push(trimmed.to_string());
    }
    Ok(values)
}

fn parse_init(args: &[OsString]) -> Result<crate::Command, String> {
    if args.len() == 1 && is_help_token(args.first()) {
        return Ok(crate::Command::HelpFor(crate::usage::Section::CatalogInit));
    }
    let mut root: Option<String> = None;
    let mut only: Option<Vec<String>> = None;
    let mut triggers: Vec<String> = Vec::new();
    let mut force = false;
    let mut json = false;

    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--root" => {
                take_once(&mut root, "--root")?;
                root = Some(value_at(args, index + 1, "--root")?);
                index += 1;
            }
            "--only" => {
                if only.is_some() {
                    return Err("repeated `--only`".to_string());
                }
                let value = value_at(args, index + 1, "--only")?;
                only = Some(split_values("--only", &value)?);
                index += 1;
            }
            "--trigger" => {
                let value = value_at(args, index + 1, "--trigger")?;
                triggers.extend(split_values("--trigger", &value)?);
                index += 1;
            }
            "--force" => {
                if force {
                    return Err("repeated `--force`; pass it at most once".to_string());
                }
                force = true;
            }
            "--json" => {
                if json {
                    return Err("repeated `--json`; pass it at most once".to_string());
                }
                json = true;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown option `{arg}`"));
            }
            _ => {
                return Err(format!("unexpected argument `{arg}`"));
            }
        }
        index += 1;
    }

    if only.is_some() && !triggers.is_empty() {
        return Err("`--only` and `--trigger` must not be combined; choose one".to_string());
    }
    let selection = match only {
        Some(ids) => CatalogSelection::Only(ids),
        None if !triggers.is_empty() => CatalogSelection::Trigger(triggers),
        None => CatalogSelection::All,
    };
    swe_app::catalog_init::validate_selection(&selection).map_err(|err| err.to_string())?;

    Ok(crate::Command::CatalogInit(Args {
        root: root.map(PathBuf::from),
        selection,
        force,
        json,
    }))
}

pub(crate) fn run(args: &Args) -> ExitCode {
    let root = match &args.root {
        Some(root) => root.clone(),
        None => match std::env::current_dir() {
            Ok(cwd) => cwd,
            Err(err) => {
                eprintln!("error: cannot determine current directory: {err}");
                return ExitCode::from(2);
            }
        },
    };
    let version = env!("CARGO_PKG_VERSION");
    let report =
        match swe_app::catalog_init::init_catalog(&root, &args.selection, args.force, version) {
            Ok(report) => report,
            Err(CatalogInitError::Usage(message)) => {
                eprintln!("error: {message}\n\n{}", crate::usage::full_usage());
                return ExitCode::from(2);
            }
            Err(CatalogInitError::Incomplete(message)) => {
                eprintln!("error: {message}");
                return ExitCode::from(2);
            }
        };

    if args.json {
        match serde_json::to_string_pretty(&report) {
            Ok(output) => println!("{output}"),
            Err(err) => {
                eprintln!("error: failed to format catalog report as JSON: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", report_text(&report));
    }
    if report.has_conflicts() {
        ExitCode::from(1)
    } else {
        ExitCode::from(0)
    }
}

fn report_text(report: &CatalogInitReport) -> String {
    let mut out = String::new();
    out.push_str(&format!("root: {}\n", report.root.display()));
    out.push_str(&format!("version: {}\n", report.version));
    match &report.lock {
        Some(lock) => out.push_str(&format!(
            "lock: {} digest={}\n",
            lock.path.display(),
            lock.digest
        )),
        None => out.push_str("lock: not updated\n"),
    }
    for (heading, entries) in [
        ("written", &report.written),
        ("unchanged", &report.unchanged),
        ("conflicts", &report.conflicts),
    ] {
        out.push_str(&format!("{heading}: {}\n", entries.len()));
        for entry in entries {
            out.push_str(&format!("  {} {}\n", entry.id, entry.path.display()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use swe_app::catalog_init::CatalogFileEntry;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn catalog_init_args(items: &[&str]) -> Args {
        match parse(&args(items)) {
            Ok(crate::Command::CatalogInit(parsed)) => parsed,
            other => panic!("expected CatalogInit command, got {other:?}"),
        }
    }

    #[test]
    fn parses_defaults_and_flags() {
        let parsed = catalog_init_args(&["init"]);
        assert_eq!(parsed.root, None);
        assert_eq!(parsed.selection, CatalogSelection::All);
        assert!(!parsed.force);
        assert!(!parsed.json);

        let parsed = catalog_init_args(&[
            "init",
            "--root",
            "some/root",
            "--only",
            " DEP-004, SCP-001 ",
            "--force",
            "--json",
        ]);
        assert_eq!(parsed.root, Some(PathBuf::from("some/root")));
        assert_eq!(
            parsed.selection,
            CatalogSelection::Only(vec!["DEP-004".to_string(), "SCP-001".to_string()])
        );
        assert!(parsed.force);
        assert!(parsed.json);
    }

    #[test]
    fn trigger_values_accumulate_across_flag_and_commas() {
        let parsed = catalog_init_args(&["init", "--trigger", "git, python", "--trigger", "cargo"]);
        assert_eq!(
            parsed.selection,
            CatalogSelection::Trigger(vec![
                "git".to_string(),
                "python".to_string(),
                "cargo".to_string()
            ])
        );
    }

    #[test]
    fn catalog_help_tokens_print_the_init_section() {
        for argv in [
            args(&["--help"]),
            args(&["-h"]),
            args(&["help"]),
            args(&["init", "--help"]),
            args(&["init", "-h"]),
            args(&["init", "help"]),
        ] {
            assert_eq!(
                parse(&argv),
                Ok(crate::Command::HelpFor(crate::usage::Section::CatalogInit)),
                "{argv:?}"
            );
            assert_eq!(
                crate::parse(
                    &[OsString::from("catalog")]
                        .into_iter()
                        .chain(argv.iter().cloned())
                        .collect::<Vec<_>>()
                ),
                Ok(crate::Command::HelpFor(crate::usage::Section::CatalogInit)),
                "full path {argv:?}"
            );
        }
    }

    #[test]
    fn rejects_bad_selections_and_invocations() {
        for input in [
            args(&[]),
            args(&["bogus"]),
            args(&["init", "--only"]),
            args(&["init", "--root"]),
            args(&["init", "--only", "DEP-004,,SCP-001"]),
            args(&["init", "--only", "DEP-004,"]),
            args(&["init", "--trigger", ""]),
            args(&["init", "--only", "DEP-004", "--trigger", "git"]),
            args(&["init", "--only", "NOPE-1"]),
            args(&["init", "--trigger", "cobol"]),
            args(&["init", "--root", "a", "--root", "b"]),
            args(&["init", "--only", "DEP-004", "--only", "SCP-001"]),
            args(&["init", "--force", "--force"]),
            args(&["init", "--json", "--json"]),
            args(&["init", "--bogus"]),
            args(&["init", "extra"]),
            args(&["init", "--help", "extra"]),
        ] {
            assert!(parse(&input).is_err(), "expected error for {input:?}");
        }

        let unknown_id =
            parse(&args(&["init", "--only", "NOPE-1"])).expect_err("unknown id rejected");
        assert!(unknown_id.contains("valid ids"), "{unknown_id}");
        assert!(unknown_id.contains("DEP-004"), "{unknown_id}");
        let unknown_trigger =
            parse(&args(&["init", "--trigger", "cobol"])).expect_err("unknown trigger rejected");
        assert!(
            unknown_trigger.contains("valid triggers"),
            "{unknown_trigger}"
        );
        assert!(unknown_trigger.contains("git"), "{unknown_trigger}");
        let combined = parse(&args(&["init", "--only", "DEP-004", "--trigger", "git"]))
            .expect_err("combined selection rejected");
        assert!(combined.contains("must not be combined"), "{combined}");
    }

    #[test]
    fn report_text_lists_root_version_and_every_entry() {
        let entry = CatalogFileEntry {
            id: "DEP-004".to_string(),
            path: PathBuf::from("root/rules/DEP-004.toml"),
        };
        let report = CatalogInitReport {
            root: PathBuf::from("root"),
            version: "1.2.3".to_string(),
            written: vec![entry.clone()],
            unchanged: Vec::new(),
            conflicts: vec![entry],
            lock: Some(swe_app::catalog_lock::CatalogLockEntry {
                path: PathBuf::from("root/aw-swe.lock"),
                digest: "abc123".to_string(),
            }),
            lock_conflict: false,
        };
        let text = report_text(&report);
        assert!(text.contains("root: root\n"), "{text}");
        assert!(text.contains("version: 1.2.3\n"), "{text}");
        assert!(
            text.contains("lock: root/aw-swe.lock digest=abc123\n"),
            "{text}"
        );
        assert!(text.contains("written: 1\n"), "{text}");
        assert!(
            text.contains("  DEP-004 root/rules/DEP-004.toml\n"),
            "{text}"
        );
        assert!(text.contains("conflicts: 1\n"), "{text}");
        assert!(text.contains("unchanged: 0\n"), "{text}");

        let conflicted = CatalogInitReport {
            lock: None,
            lock_conflict: true,
            ..report
        };
        let text = report_text(&conflicted);
        assert!(text.contains("lock: not updated\n"), "{text}");
    }
}
