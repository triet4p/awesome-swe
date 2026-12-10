mod pilot;

use std::ffi::OsString;

const USAGE: &str = "Usage: cargo xtask [--help]\n       cargo xtask release-check pilot";

enum Decision {
    Help,
    Pilot,
    Unsupported(String),
}

fn decide(args: &[OsString]) -> Decision {
    let texts: Vec<Option<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    match texts.as_slice() {
        [] | [Some("--help")] => Decision::Help,
        [Some("release-check"), Some("pilot")] => Decision::Pilot,
        [Some("--help"), extra, ..] => Decision::Unsupported(format!(
            "unexpected extra argument: {}",
            extra.unwrap_or("invalid UTF-8 argument")
        )),
        [Some("release-check")] => {
            Decision::Unsupported("missing suite; expected `pilot`".to_string())
        }
        [Some("release-check"), Some("pilot"), extra, ..] => Decision::Unsupported(format!(
            "unexpected extra argument: {}",
            extra.unwrap_or("invalid UTF-8 argument")
        )),
        [Some("release-check"), Some(suite)] => {
            Decision::Unsupported(format!("unknown suite `{suite}`; expected `pilot`"))
        }
        [Some("release-check"), None, ..] => {
            Decision::Unsupported("invalid suite argument".to_string())
        }
        [Some(first), ..] => Decision::Unsupported(format!("unsupported argument: {first}")),
        [None, ..] => Decision::Unsupported("unsupported argument".to_string()),
    }
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match decide(&args) {
        Decision::Help => println!("{USAGE}"),
        Decision::Pilot => std::process::exit(pilot::run()),
        Decision::Unsupported(message) => {
            eprintln!("error: {message}\n{USAGE}");
            std::process::exit(2);
        }
    }
}
