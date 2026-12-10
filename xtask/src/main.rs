mod docs;
mod doctor_cases;
mod pilot;
mod pilot_policy;
mod pilot_policy_cases;
mod release_support;
mod scope_registry;
mod scope_registry_cases;

use std::ffi::OsString;

const USAGE: &str = "Usage: cargo xtask [--help]\n       cargo xtask release-check pilot\n       cargo xtask release-check pilot-policy\n       cargo xtask release-check scope-registry\n       cargo xtask docs rules [--check]";

enum Decision {
    Help,
    Pilot,
    PilotPolicy,
    ScopeRegistry,
    Docs { check: bool },
    Unsupported(String),
}

fn decide(args: &[OsString]) -> Decision {
    let texts: Vec<Option<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    match texts.as_slice() {
        [] | [Some("--help")] => Decision::Help,
        [Some("release-check"), Some("pilot")] => Decision::Pilot,
        [Some("release-check"), Some("pilot-policy")] => Decision::PilotPolicy,
        [Some("release-check"), Some("scope-registry")] => Decision::ScopeRegistry,
        [Some("docs"), Some("rules")] => Decision::Docs { check: false },
        [Some("docs"), Some("rules"), Some("--check")] => Decision::Docs { check: true },
        [Some("--help"), extra, ..] => Decision::Unsupported(format!(
            "unexpected extra argument: {}",
            extra.unwrap_or("invalid UTF-8 argument")
        )),
        [Some("release-check")] => Decision::Unsupported(
            "missing suite; expected `pilot`, `pilot-policy`, or `scope-registry`".to_string(),
        ),
        [Some("release-check"), Some("pilot"), extra, ..]
        | [Some("release-check"), Some("pilot-policy"), extra, ..]
        | [Some("release-check"), Some("scope-registry"), extra, ..] => {
            Decision::Unsupported(format!(
                "unexpected extra argument: {}",
                extra.unwrap_or("invalid UTF-8 argument")
            ))
        }
        [Some("release-check"), Some(suite)] => Decision::Unsupported(format!(
            "unknown suite `{suite}`; expected `pilot`, `pilot-policy`, or `scope-registry`"
        )),
        [Some("release-check"), None, ..] => {
            Decision::Unsupported("invalid suite argument".to_string())
        }
        [Some("docs")] => {
            Decision::Unsupported("missing docs target; expected `rules`".to_string())
        }
        [Some("docs"), Some("rules"), extra, ..] => Decision::Unsupported(format!(
            "unexpected extra argument: {}",
            extra.unwrap_or("invalid UTF-8 argument")
        )),
        [Some("docs"), Some(target), ..] => {
            Decision::Unsupported(format!("unknown docs target `{target}`; expected `rules`"))
        }
        [Some("docs"), None, ..] => {
            Decision::Unsupported("invalid docs target argument".to_string())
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
        Decision::PilotPolicy => std::process::exit(pilot_policy::run()),
        Decision::ScopeRegistry => std::process::exit(scope_registry::run()),
        Decision::Docs { check } => std::process::exit(docs::run(check)),
        Decision::Unsupported(message) => {
            eprintln!("error: {message}\n{USAGE}");
            std::process::exit(2);
        }
    }
}
