//! `scope seam derive` command: parse its arguments and run the
//! derivation in the current repository.

use std::ffi::OsString;
use std::process::ExitCode;

use super::{take_once, value_at};

#[derive(Debug, PartialEq)]
pub struct Args {
    pub uc: String,
    pub from: String,
}

/// Parse `seam …` arguments (the tokens after `seam`).
pub fn parse(args: &[OsString]) -> Result<Args, String> {
    let Some(subcommand) = args.first() else {
        return Err("missing seam subcommand; expected `derive`".to_string());
    };
    match subcommand.to_str() {
        Some("derive") => parse_derive(&args[1..]),
        Some("--help") | Some("-h") | Some("help") => {
            Err("`scope seam derive` takes `--uc` and `--from`; see `--help`".to_string())
        }
        _ => Err(format!(
            "unknown seam subcommand `{}`; expected `derive`",
            subcommand.to_string_lossy()
        )),
    }
}

fn parse_derive(args: &[OsString]) -> Result<Args, String> {
    let mut uc: Option<String> = None;
    let mut from: Option<String> = None;

    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--uc" => {
                take_once(&mut uc, "--uc")?;
                uc = Some(value_at(args, index + 1, "--uc")?);
                index += 1;
            }
            "--from" => {
                take_once(&mut from, "--from")?;
                from = Some(value_at(args, index + 1, "--from")?);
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

    let uc = uc.ok_or_else(|| "missing required `--uc <slug>`".to_string())?;
    let from = from.ok_or_else(|| "missing required `--from <base>..<head>`".to_string())?;
    Ok(Args { uc, from })
}

/// Run the derivation in the current directory: create the draft
/// seam file, or report why nothing was created.
pub fn run(args: &Args) -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(err) => {
            eprintln!("error: cannot determine current directory: {err}");
            return ExitCode::from(2);
        }
    };
    match swe_app::seam_derive::derive_seam_draft(&cwd, &args.uc, &args.from) {
        Ok(outcome) => {
            println!("created {}", outcome.seam_path);
            ExitCode::from(0)
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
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
    fn parses_derive_with_uc_and_from() {
        assert_eq!(
            parse(&args(&[
                "derive",
                "--uc",
                "add-parser-variant",
                "--from",
                "main..HEAD",
            ])),
            Ok(Args {
                uc: "add-parser-variant".into(),
                from: "main..HEAD".into(),
            })
        );
    }

    #[test]
    fn full_command_parses_scope_seam_derive() {
        assert_eq!(
            crate::parse(&args(&[
                "scope",
                "seam",
                "derive",
                "--uc",
                "add-parser-variant",
                "--from",
                "main..HEAD",
            ])),
            Ok(crate::Command::ScopeSeamDerive(Args {
                uc: "add-parser-variant".into(),
                from: "main..HEAD".into(),
            }))
        );
        assert_eq!(
            crate::parse(&args(&["scope", "seam", "--help"])),
            Ok(crate::Command::HelpFor(crate::usage::Section::ScopeSeam))
        );
        assert_eq!(
            crate::parse(&args(&["scope", "seam", "derive", "--help"])),
            Ok(crate::Command::HelpFor(
                crate::usage::Section::ScopeSeamDerive
            ))
        );
        for invocation in [
            args(&["scope", "seam"]),
            args(&["scope", "seam", "bogus"]),
            args(&["scope", "seam", "derive"]),
            args(&["scope", "seam", "derive", "--uc", "add-parser-variant"]),
            args(&["scope", "seam", "derive", "--from", "main..HEAD"]),
        ] {
            assert!(crate::parse(&invocation).is_err(), "{invocation:?}");
        }
    }

    #[test]
    fn rejects_incomplete_derive_invocations() {
        for invocation in [
            args(&[]),
            args(&["bogus"]),
            args(&["derive"]),
            args(&["derive", "--uc", "add-parser-variant"]),
            args(&["derive", "--from", "main..HEAD"]),
            args(&["derive", "--uc", "a", "--uc", "b", "--from", "main..HEAD"]),
            args(&["derive", "--uc", "a", "--from", "main..HEAD", "--bogus"]),
            args(&["derive", "--uc", "a", "--from", "main..HEAD", "extra"]),
        ] {
            assert!(parse(&invocation).is_err(), "{invocation:?}");
        }
    }
}
