use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    pub dir: PathBuf,
}

pub(crate) fn parse(args: &[OsString]) -> Result<crate::Command, String> {
    let Some(subcommand) = args.first() else {
        return Err("missing plugin subcommand; expected `plugin test <dir>`".to_string());
    };
    match subcommand.to_str() {
        Some("test") => {
            let rest = &args[1..];
            if rest.len() == 1 && matches!(rest[0].to_str(), Some("--help" | "-h" | "help")) {
                return Ok(crate::Command::HelpFor(crate::usage::Section::PluginTest));
            }
            if rest.len() != 1 {
                return Err("`plugin test` expects exactly one <dir> argument".to_string());
            }
            Ok(crate::Command::PluginTest(Args {
                dir: PathBuf::from(&rest[0]),
            }))
        }
        Some("--help" | "-h" | "help") if args.len() == 1 => {
            Ok(crate::Command::HelpFor(crate::usage::Section::Plugin))
        }
        _ => Err(format!(
            "unknown plugin command `{}`; expected `plugin test <dir>`",
            subcommand.to_string_lossy()
        )),
    }
}

pub(crate) fn run(args: &Args) -> ExitCode {
    let outcome = swe_app::protected_inputs::plugin_test::run_plugin_test(&args.dir);
    for note in &outcome.notes {
        println!("{note}");
    }
    for diagnostic in &outcome.diagnostics {
        eprintln!("error: {diagnostic}");
    }
    ExitCode::from(outcome.exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_plugin_test_dir() {
        match parse(&args(&["test", "plugins/acme-tools"])) {
            Ok(crate::Command::PluginTest(parsed)) => {
                assert_eq!(parsed.dir, PathBuf::from("plugins/acme-tools"));
            }
            other => panic!("expected PluginTest, got {other:?}"),
        }
    }

    #[test]
    fn rejects_missing_extra_and_unknown_plugin_args() {
        for items in [
            vec![],
            vec!["test"],
            vec!["test", "a", "b"],
            vec!["doctor", "x"],
            vec!["init", "x"],
        ] {
            assert!(
                parse(&args(&items)).is_err(),
                "expected error for {items:?}"
            );
        }
    }

    #[test]
    fn plugin_help_is_help() {
        assert_eq!(
            parse(&args(&["--help"])),
            Ok(crate::Command::HelpFor(crate::usage::Section::Plugin))
        );
        assert_eq!(
            parse(&args(&["test", "--help"])),
            Ok(crate::Command::HelpFor(crate::usage::Section::PluginTest))
        );
    }
}
