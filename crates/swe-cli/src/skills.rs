use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, PartialEq)]
pub(crate) enum Kind {
    Install { source: Option<PathBuf> },
    Status,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    pub kind: Kind,
}

pub(crate) fn parse(args: &[OsString]) -> Result<crate::Command, String> {
    let Some(subcommand) = args.first() else {
        return Err(
            "missing skills subcommand; expected `skills install [--source <dir>]` or `skills status`"
                .to_string(),
        );
    };
    match subcommand.to_str() {
        Some("install") => parse_install(&args[1..]),
        Some("status") => parse_status(&args[1..]),
        Some("--help" | "-h" | "help") if args.len() == 1 => {
            Ok(crate::Command::HelpFor(crate::usage::Section::Skills))
        }
        _ => Err(format!(
            "unknown skills command `{}`; expected `skills install [--source <dir>]` or `skills status`",
            subcommand.to_string_lossy()
        )),
    }
}

fn parse_status(args: &[OsString]) -> Result<crate::Command, String> {
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h" | "help")) {
        return Ok(crate::Command::HelpFor(crate::usage::Section::SkillsStatus));
    }
    if let Some(arg) = args.first() {
        if arg.to_str().is_some_and(|text| text.starts_with('-')) {
            return Err(format!("unknown option `{}`", arg.to_string_lossy()));
        }
        return Err(format!("unexpected argument `{}`", arg.to_string_lossy()));
    }
    Ok(crate::Command::Skills(Args { kind: Kind::Status }))
}

fn parse_install(args: &[OsString]) -> Result<crate::Command, String> {
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h" | "help")) {
        return Ok(crate::Command::HelpFor(
            crate::usage::Section::SkillsInstall,
        ));
    }
    let mut source: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--source" => {
                if source.is_some() {
                    return Err("repeated `--source`; pass it at most once".to_string());
                }
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "missing value for `--source`".to_string())?;
                if value.is_empty() {
                    return Err("missing value for `--source`".to_string());
                }
                source = Some(PathBuf::from(value));
                index += 1;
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
    Ok(crate::Command::Skills(Args {
        kind: Kind::Install { source },
    }))
}

pub(crate) fn run(args: &Args) -> ExitCode {
    let Some(home) = swe_app::skills::user_home() else {
        eprintln!("error: {}", swe_app::skills::InstallError::HomeNotFound);
        return ExitCode::from(2);
    };
    match &args.kind {
        Kind::Install { source } => run_install(source.as_deref(), &home),
        Kind::Status => run_status(&home),
    }
}

fn run_install(source: Option<&Path>, home: &Path) -> ExitCode {
    // Default and explicit dispatch share one install path and
    // one outcome report; an explicit source is installed
    // exactly as given and never falls back to the default.
    let result = match source {
        Some(source) => swe_app::skills::install_from_source(source, home),
        None => swe_app::skills::install_default(home),
    };
    match result {
        Ok(outcome) => {
            println!(
                "installed {} skill file(s) (version {}) into {}",
                outcome.files.len(),
                outcome.version,
                outcome.dest_dir.display()
            );
            ExitCode::from(0)
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(2)
        }
    }
}

fn run_status(home: &Path) -> ExitCode {
    use swe_app::skills::status::{StatusOutcome, status};

    match status(home) {
        StatusOutcome::Clean(report) => {
            println!(
                "skills clean: version {}, {} file(s) matched in {}",
                report.version,
                report.matched.len(),
                report.dest_dir.display()
            );
            ExitCode::from(0)
        }
        StatusOutcome::Drifted(report) => {
            println!(
                "skills drift: version {} in {}",
                report.version,
                report.dest_dir.display()
            );
            for path in &report.edited {
                println!("  edited: {path}");
            }
            for path in &report.missing {
                println!("  missing: {path}");
            }
            ExitCode::from(1)
        }
        StatusOutcome::MarkerMissing { marker_path } => {
            eprintln!(
                "error: no install marker at `{}`; skills status never reports clean without a marker",
                marker_path.display()
            );
            ExitCode::from(1)
        }
        StatusOutcome::MarkerInvalid {
            marker_path,
            detail,
        } => {
            eprintln!(
                "error: invalid install marker at `{}`: {detail}",
                marker_path.display()
            );
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_install_source() {
        match parse(&args(&["install", "--source", "path/to/bundle"])) {
            Ok(crate::Command::Skills(parsed)) => {
                assert_eq!(
                    parsed.kind,
                    Kind::Install {
                        source: Some(PathBuf::from("path/to/bundle")),
                    }
                );
            }
            other => panic!("expected Skills install, got {other:?}"),
        }
    }

    #[test]
    fn parses_install_without_source_as_default() {
        assert_eq!(
            parse(&args(&["install"])),
            Ok(crate::Command::Skills(Args {
                kind: Kind::Install { source: None }
            }))
        );
    }

    #[test]
    fn parses_status() {
        assert_eq!(
            parse(&args(&["status"])),
            Ok(crate::Command::Skills(Args { kind: Kind::Status }))
        );
    }

    #[test]
    fn rejects_missing_repeated_and_unknown_skills_args() {
        for items in [
            vec![],
            vec!["install", "--source"],
            vec!["install", "--source", "a", "--source", "b"],
            vec!["install", "--source", "a", "extra"],
            vec!["install", "--home", "a"],
            vec!["status", "extra"],
            vec!["status", "--source", "a"],
            vec!["status", "--help", "extra"],
            vec!["doctor", "x"],
        ] {
            assert!(
                parse(&args(&items)).is_err(),
                "expected error for {items:?}"
            );
        }
    }

    #[test]
    fn skills_help_is_help() {
        assert_eq!(
            parse(&args(&["--help"])),
            Ok(crate::Command::HelpFor(crate::usage::Section::Skills))
        );
        assert_eq!(
            parse(&args(&["install", "--help"])),
            Ok(crate::Command::HelpFor(
                crate::usage::Section::SkillsInstall
            ))
        );
        assert_eq!(
            parse(&args(&["status", "--help"])),
            Ok(crate::Command::HelpFor(crate::usage::Section::SkillsStatus))
        );
    }
}
