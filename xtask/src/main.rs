use std::ffi::OsString;

const USAGE: &str =
    "Usage: cargo xtask [--help]\nInternal tooling entry point; no commands are implemented yet.";

enum Decision {
    Help,
    Unsupported(String),
}

fn decide(args: &[OsString]) -> Decision {
    match args.len() {
        0 => Decision::Help,
        1 if args[0].to_str() == Some("--help") => Decision::Help,
        _ if args[0].to_str() == Some("--help") => Decision::Unsupported(format!(
            "unexpected extra argument: {}",
            args[1].to_string_lossy()
        )),
        _ => Decision::Unsupported(format!(
            "unsupported argument: {}",
            args[0].to_string_lossy()
        )),
    }
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match decide(&args) {
        Decision::Help => println!("{USAGE}"),
        Decision::Unsupported(message) => {
            eprintln!("error: {message}\n{USAGE}");
            std::process::exit(2);
        }
    }
}
