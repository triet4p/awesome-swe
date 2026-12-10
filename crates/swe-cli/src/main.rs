use std::ffi::OsString;
use std::process::ExitCode;

const USAGE: &str = "Usage: aw-swe check --changed <base> [--head <head>] [--json]";

#[derive(Debug)]
struct Args {
    base: String,
    head: Option<String>,
    json: bool,
}

fn parse(args: &[OsString]) -> Result<Args, String> {
    let Some(command) = args.first() else {
        return Err("missing subcommand; expected `check`".to_string());
    };
    if command.to_str() != Some("check") {
        return Err(format!(
            "unknown command `{}`; expected `check`",
            command.to_string_lossy()
        ));
    }

    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut json = false;

    let mut index = 1;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--changed" => {
                if base.is_some() {
                    return Err("repeated `--changed`; pass exactly one base".to_string());
                }
                base = Some(value_at(args, index + 1, "--changed")?);
                index += 1;
            }
            "--head" => {
                if head.is_some() {
                    return Err("repeated `--head`; pass at most one head".to_string());
                }
                head = Some(value_at(args, index + 1, "--head")?);
                index += 1;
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

    let Some(base) = base else {
        return Err("missing required `--changed <base>`".to_string());
    };
    Ok(Args { base, head, json })
}

fn value_at(args: &[OsString], index: usize, flag: &str) -> Result<String, String> {
    let Some(raw) = args.get(index) else {
        return Err(format!("missing value for `{flag}`"));
    };
    let Some(value) = raw.to_str() else {
        return Err(format!(
            "invalid value for `{flag}`: `{}`",
            raw.to_string_lossy()
        ));
    };
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("missing value for `{flag}`"));
    }
    Ok(value.to_string())
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let parsed = match parse(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("error: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    let report = swe_app::check_current(&parsed.base, parsed.head.as_deref());
    let code = report.verdict().code();
    if parsed.json {
        match swe_report::to_json(&report) {
            Ok(output) => println!("{output}"),
            Err(err) => {
                eprintln!("error: failed to format report as JSON: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", swe_report::to_text(&report));
    }
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_changed_head_and_json() {
        let parsed = parse(&args(&[
            "check",
            "--changed",
            "base",
            "--head",
            "head",
            "--json",
        ]))
        .expect("valid invocation parses");
        assert_eq!(parsed.base, "base");
        assert_eq!(parsed.head.as_deref(), Some("head"));
        assert!(parsed.json);
    }

    #[test]
    fn parses_changed_without_head_or_json() {
        let parsed =
            parse(&args(&["check", "--changed", "HEAD"])).expect("valid invocation parses");
        assert_eq!(parsed.base, "HEAD");
        assert_eq!(parsed.head, None);
        assert!(!parsed.json);
    }

    #[test]
    fn rejects_missing_and_unknown_arguments() {
        for invocation in [
            args(&[]),
            args(&["check"]),
            args(&["check", "--changed"]),
            args(&["check", "--head", "head"]),
            args(&["check", "--changed", "HEAD", "--unknown"]),
            args(&["check", "--changed", "HEAD", "extra"]),
            args(&["checked", "--changed", "HEAD"]),
            args(&["check", "--changed", "--json"]),
        ] {
            assert!(parse(&invocation).is_err(), "{invocation:?}");
        }
    }

    #[test]
    fn rejects_repeated_options() {
        for invocation in [
            args(&["check", "--changed", "a", "--changed", "b"]),
            args(&["check", "--changed", "a", "--head", "h1", "--head", "h2"]),
            args(&["check", "--changed", "a", "--json", "--json"]),
        ] {
            let message = parse(&invocation).expect_err("repeated option must be rejected");
            assert!(message.contains("repeated"), "{message}");
        }
    }
}
