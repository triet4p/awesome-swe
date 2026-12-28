use std::ffi::OsString;
use std::io::Read as _;
use std::path::PathBuf;
use std::process::ExitCode;

const MAX_BATCH_BYTES: usize = swe_app::observer_endpoint::MAX_BATCH_BYTES;

#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    pub(crate) root: PathBuf,
}

pub(crate) fn parse(args: &[OsString]) -> Result<crate::Command, String> {
    if args.len() == 1 && crate::is_help_token(args.first()) {
        return Ok(crate::Command::HelpFor(
            crate::usage::Section::ObserverBatch,
        ));
    }
    if args.first().and_then(|arg| arg.to_str()) != Some("batch") {
        return Err("observer requires the `batch` subcommand".to_string());
    }
    if args.len() == 2 && crate::is_help_token(args.get(1)) {
        return Ok(crate::Command::HelpFor(
            crate::usage::Section::ObserverBatch,
        ));
    }

    let mut root = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].to_str() {
            Some("--root") => {
                if root.is_some() {
                    return Err("repeated `--root`; pass it at most once".to_string());
                }
                let value = args
                    .get(index + 1)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "missing value for `--root`".to_string())?;
                if value.to_string_lossy().starts_with('-') {
                    return Err("missing value for `--root`".to_string());
                }
                root = Some(PathBuf::from(value));
                index += 1;
            }
            Some(_) => return Err("unknown observer batch option".to_string()),
            None => return Err("invalid observer batch argument".to_string()),
        }
        index += 1;
    }

    let root = root.ok_or_else(|| "missing required `--root <trusted-root>`".to_string())?;
    Ok(crate::Command::ObserverBatch(Args { root }))
}

pub(crate) fn run(args: &Args) -> ExitCode {
    let mut input = Vec::new();
    if std::io::stdin()
        .lock()
        .take((MAX_BATCH_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .is_err()
    {
        eprintln!("error: observer batch input could not be read");
        return ExitCode::from(2);
    }
    if input.len() > MAX_BATCH_BYTES {
        eprintln!("error: observer batch exceeds the input byte limit");
        return ExitCode::from(2);
    }

    let envelopes = match swe_app::observer_endpoint::decode_batch(&input) {
        Ok(envelopes) => envelopes,
        Err(swe_app::observer_endpoint::EndpointError::InputTooLarge) => {
            eprintln!("error: observer batch exceeds the input byte limit");
            return ExitCode::from(2);
        }
        Err(_) => {
            eprintln!("error: invalid observer batch input");
            return ExitCode::from(2);
        }
    };
    let result = match swe_app::observer_endpoint::reconcile_batch(&args.root, &envelopes) {
        Ok(result) => result,
        Err(
            swe_app::observer_endpoint::EndpointError::InputTooLarge
            | swe_app::observer_endpoint::EndpointError::InvalidEnvelope,
        ) => {
            eprintln!("error: invalid observer batch input");
            return ExitCode::from(2);
        }
        Err(swe_app::observer_endpoint::EndpointError::GitUnavailable) => {
            eprintln!("error: current Git snapshot unavailable under trusted root");
            return ExitCode::from(2);
        }
    };

    match serde_json::to_string_pretty(&result) {
        Ok(output) => {
            println!("{output}");
            ExitCode::from(0)
        }
        Err(_) => {
            eprintln!("error: observer batch result could not be encoded");
            ExitCode::from(2)
        }
    }
}
