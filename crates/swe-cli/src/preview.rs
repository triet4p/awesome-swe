//! `aw-swe preview`: read-only discovery report over a caller-authorized
//! root. The caller may select a base/head pair of full commit OIDs;
//! a ref, short OID, or unpaired value is never an implicit base and
//! never grants approval. Nothing here runs a gate, tool, plugin, or
//! consumer, writes to the repository or home, or reports a check
//! verdict.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use swe_app::preview::authority::{AuthorityMode, AuthorityRequest};
use swe_report::preview::{self, PreviewReport};

#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    root: PathBuf,
    base: Option<String>,
    head: Option<String>,
    json: bool,
}

pub(crate) fn parse(args: &[OsString]) -> Result<crate::Command, String> {
    if args.len() == 1 && crate::is_help_token(args.first()) {
        return Ok(crate::Command::HelpFor(crate::usage::Section::Preview));
    }
    let mut root: Option<String> = None;
    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut json = false;

    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err("invalid argument in `preview`".to_string());
        };
        match arg {
            "--root" => {
                crate::take_once(&mut root, "--root")?;
                root = Some(crate::value_at(args, index + 1, "--root")?);
                index += 1;
            }
            "--base" => {
                crate::take_once(&mut base, "--base")?;
                base = Some(crate::value_at(args, index + 1, "--base")?);
                index += 1;
            }
            "--head" => {
                crate::take_once(&mut head, "--head")?;
                head = Some(crate::value_at(args, index + 1, "--head")?);
                index += 1;
            }
            "--json" => {
                if json {
                    return Err("repeated `--json`; pass it at most once".to_string());
                }
                json = true;
            }
            _ if arg.starts_with('-') => return Err(format!("unknown option `{arg}`")),
            _ => return Err(format!("unexpected argument `{arg}`")),
        }
        index += 1;
    }

    let Some(root) = root else {
        return Err("`preview` requires `--root <dir>`".to_string());
    };
    if base.is_some() != head.is_some() {
        return Err(
            "`--base` and `--head` must be given together; no implicit base is derived from head"
                .to_string(),
        );
    }
    if let (Some(base), Some(head)) = (&base, &head) {
        if !crate::is_full_oid(base) || !crate::is_full_oid(head) {
            return Err(
                "`--base` and `--head` require full commit OIDs (40 or 64 hex digits); refs and short forms are not authority or approval"
                    .to_string(),
            );
        }
    }
    Ok(crate::Command::Preview(Args {
        root: PathBuf::from(root),
        base,
        head,
        json,
    }))
}

pub(crate) fn run(args: &Args) -> ExitCode {
    let root = match std::fs::canonicalize(&args.root) {
        Ok(path) if path.is_dir() => path,
        _ => {
            eprintln!("error: `preview --root` must name an existing readable directory");
            return ExitCode::from(2);
        }
    };
    let pair = match (&args.base, &args.head) {
        (Some(base), Some(head)) => Some((base.as_str(), head.as_str())),
        (None, None) => None,
        _ => {
            eprintln!("error: `preview --base` and `--head` must be given together");
            return ExitCode::from(2);
        }
    };
    if let Some((base, head)) = pair
        && (!crate::is_full_oid(base) || !crate::is_full_oid(head))
    {
        eprintln!(
            "error: `preview --base` and `--head` require full commit OIDs; refs and short forms are not authority or approval"
        );
        return ExitCode::from(2);
    }

    let mode = match pair {
        Some((base, head)) => AuthorityMode::BaseHead {
            base,
            head: Some(head),
            sources: Vec::new(),
        },
        None => AuthorityMode::Local {
            directory: Some(root.as_path()),
            sources: Vec::new(),
        },
    };
    let authority = swe_app::preview::authority::resolve(AuthorityRequest {
        root: root.as_path(),
        mode,
        ruff_applicable: pair.is_some(),
        scope_ref: None,
    });
    if pair.is_some() && (authority.base_oid.is_none() || authority.head_oid.is_none()) {
        eprintln!(
            "error: `preview` could not resolve the required base/head full OIDs in `--root`"
        );
        return ExitCode::from(2);
    }

    let explanation = swe_app::preview::selection::explain(&root, &authority, false);
    let report = PreviewReport {
        schema: preview::SCHEMA.to_string(),
        explanation: explanation.view(),
        extensions: BTreeMap::new(),
    };
    if args.json {
        match preview::to_report_json(&report) {
            Ok(json) => match preview::validate_v1(&json) {
                Ok(validated) if validated == report => println!("{json}"),
                _ => {
                    eprintln!("error: `preview` produced an invalid preview report");
                    return ExitCode::from(2);
                }
            },
            Err(err) => {
                eprintln!("error: `preview` could not format JSON: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", preview::to_report_text(&report));
    }
    ExitCode::from(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;
    use std::path::Path;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn requires_root_and_a_complete_full_oid_pair() {
        assert_eq!(
            parse(&args(&[])),
            Err("`preview` requires `--root <dir>`".to_string())
        );
        assert_eq!(
            parse(&args(&["--root", ".", "--head", &"a".repeat(40)])),
            Err(
                "`--base` and `--head` must be given together; no implicit base is derived from head"
                    .to_string()
            )
        );
        assert_eq!(
            parse(&args(&["--root", ".", "--base", &"a".repeat(40)])),
            Err(
                "`--base` and `--head` must be given together; no implicit base is derived from head"
                    .to_string()
            )
        );
        assert!(matches!(
            parse(&args(&[
                "--root",
                ".",
                "--base",
                "main",
                "--head",
                &"b".repeat(40)
            ])),
            Err(message) if message.contains("full commit OIDs")
        ));
    }

    #[test]
    fn local_and_base_head_shapes_are_accepted() {
        match parse(&args(&["--root", ".", "--json"])) {
            Ok(Command::Preview(parsed)) => {
                assert_eq!(parsed.root, Path::new("."));
                assert_eq!((parsed.base, parsed.head), (None, None));
                assert!(parsed.json);
            }
            other => panic!("expected preview command, got {other:?}"),
        }
        match parse(&args(&[
            "--root",
            ".",
            "--base",
            &"a".repeat(40),
            "--head",
            &"b".repeat(40),
        ])) {
            Ok(Command::Preview(parsed)) => {
                assert_eq!(parsed.base.as_deref(), Some("a".repeat(40).as_str()));
                assert_eq!(parsed.head.as_deref(), Some("b".repeat(40).as_str()));
            }
            other => panic!("expected preview command, got {other:?}"),
        }
        assert_eq!(
            parse(&args(&["--help"])),
            Ok(Command::HelpFor(crate::usage::Section::Preview))
        );
    }
}
