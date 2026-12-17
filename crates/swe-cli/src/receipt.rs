//! `aw-swe receipt capture|verify`: freeze a candidate snapshot over
//! the worktree, index, or head tree, and verify a frozen receipt
//! against a fresh caller-supplied context. Capture prints the
//! receipt JSON; verify prints a JSON diagnostic. Both are pure
//! reads of the repository: nothing is staged, written, or committed.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use swe_app::receipt::snapshot::{self, Context, Receipt, SnapshotError, View};

#[derive(Debug, PartialEq)]
pub(crate) enum Kind {
    Capture {
        context: PathBuf,
        view: View,
        head: Option<String>,
    },
    Verify {
        context: PathBuf,
        receipt: PathBuf,
        phase: String,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    pub kind: Kind,
}

pub(crate) fn parse(args: &[OsString]) -> Result<crate::Command, String> {
    let Some(subcommand) = args.first() else {
        return Err(
            "missing receipt subcommand; expected `receipt capture` or `receipt verify`"
                .to_string(),
        );
    };
    match subcommand.to_str() {
        Some("capture") => parse_capture(&args[1..]),
        Some("verify") => parse_verify(&args[1..]),
        Some("--help" | "-h" | "help") if args.len() == 1 => Ok(crate::Command::Help),
        _ => Err(format!(
            "unknown receipt command `{}`; expected `receipt capture` or `receipt verify`",
            subcommand.to_string_lossy()
        )),
    }
}

fn flag_value(args: &[OsString], index: &mut usize, flag: &str) -> Result<PathBuf, String> {
    let value = args
        .get(*index + 1)
        .ok_or_else(|| format!("missing value for `{flag}`"))?;
    if value.is_empty() {
        return Err(format!("missing value for `{flag}`"));
    }
    *index += 1;
    Ok(PathBuf::from(value))
}

fn parse_capture(args: &[OsString]) -> Result<crate::Command, String> {
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h" | "help")) {
        return Ok(crate::Command::Help);
    }
    let mut context: Option<PathBuf> = None;
    let mut view: Option<View> = None;
    let mut head: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--context" => {
                if context.is_some() {
                    return Err("repeated `--context`; pass it at most once".to_string());
                }
                context = Some(flag_value(args, &mut index, "--context")?);
            }
            "--view" => {
                if view.is_some() {
                    return Err("repeated `--view`; pass it at most once".to_string());
                }
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "missing value for `--view`".to_string())?;
                let parsed = value.to_str().and_then(View::parse).ok_or_else(|| {
                    format!(
                        "invalid `--view` value `{}`; expected worktree, index, or head",
                        value.to_string_lossy()
                    )
                })?;
                view = Some(parsed);
                index += 1;
            }
            "--head" => {
                if head.is_some() {
                    return Err("repeated `--head`; pass it at most once".to_string());
                }
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "missing value for `--head`".to_string())?;
                if value.is_empty() {
                    return Err("missing value for `--head`".to_string());
                }
                head = Some(value.to_string_lossy().into_owned());
                index += 1;
            }
            _ if arg.starts_with('-') => return Err(format!("unknown option `{arg}`")),
            _ => return Err(format!("unexpected argument `{arg}`")),
        }
        index += 1;
    }
    let context = context.ok_or_else(|| "missing `--context <file>`".to_string())?;
    let view = view.ok_or_else(|| "missing `--view worktree|index|head`".to_string())?;
    if head.is_some() && view != View::Head {
        return Err("`--head` is only valid with `--view head`".to_string());
    }
    Ok(crate::Command::Receipt(Args {
        kind: Kind::Capture {
            context,
            view,
            head,
        },
    }))
}

fn parse_verify(args: &[OsString]) -> Result<crate::Command, String> {
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h" | "help")) {
        return Ok(crate::Command::Help);
    }
    let mut context: Option<PathBuf> = None;
    let mut receipt: Option<PathBuf> = None;
    let mut phase: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--context" => {
                if context.is_some() {
                    return Err("repeated `--context`; pass it at most once".to_string());
                }
                context = Some(flag_value(args, &mut index, "--context")?);
            }
            "--receipt" => {
                if receipt.is_some() {
                    return Err("repeated `--receipt`; pass it at most once".to_string());
                }
                receipt = Some(flag_value(args, &mut index, "--receipt")?);
            }
            "--phase" => {
                if phase.is_some() {
                    return Err("repeated `--phase`; pass it at most once".to_string());
                }
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "missing value for `--phase`".to_string())?;
                let text = value.to_str().unwrap_or_default();
                if !matches!(
                    text,
                    "candidate" | "review" | "pre-checkpoint" | "post-checkpoint"
                ) {
                    return Err(format!(
                        "invalid `--phase` value `{}`; expected candidate, review, pre-checkpoint, or post-checkpoint",
                        value.to_string_lossy()
                    ));
                }
                phase = Some(text.to_string());
                index += 1;
            }
            _ if arg.starts_with('-') => return Err(format!("unknown option `{arg}`")),
            _ => return Err(format!("unexpected argument `{arg}`")),
        }
        index += 1;
    }
    let context = context.ok_or_else(|| "missing `--context <file>`".to_string())?;
    let receipt = receipt.ok_or_else(|| "missing `--receipt <file>`".to_string())?;
    let phase = phase.ok_or_else(|| "missing `--phase <phase>`".to_string())?;
    Ok(crate::Command::Receipt(Args {
        kind: Kind::Verify {
            context,
            receipt,
            phase,
        },
    }))
}

fn print_diagnostic(command: &str, err: &SnapshotError) {
    let diagnostic = serde_json::json!({
        "schema": "aw-swe-receipt-diagnostic-v1",
        "command": command,
        "verdict": "incomplete",
        "reason": err.reason,
        "detail": err.detail,
    });
    println!("{diagnostic}");
}

fn read_context(path: &PathBuf, command: &str) -> Result<Context, ExitCode> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            print_diagnostic(
                command,
                &SnapshotError {
                    reason: "context-unreadable".to_string(),
                    detail: format!("cannot read context file {}: {err}", path.display()),
                },
            );
            return Err(ExitCode::from(2));
        }
    };
    snapshot::parse_context(&text).map_err(|err| {
        print_diagnostic(command, &err);
        ExitCode::from(2)
    })
}

pub(crate) fn run(args: &Args) -> ExitCode {
    match &args.kind {
        Kind::Capture {
            context,
            view,
            head,
        } => run_capture(context, *view, head.as_deref()),
        Kind::Verify {
            context,
            receipt,
            phase,
        } => run_verify(context, receipt, phase),
    }
}

fn run_capture(context_path: &PathBuf, view: View, head: Option<&str>) -> ExitCode {
    let ctx = match read_context(context_path, "capture") {
        Ok(ctx) => ctx,
        Err(code) => return code,
    };
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(err) => {
            eprintln!("error: cannot determine current directory: {err}");
            return ExitCode::from(2);
        }
    };
    match snapshot::capture(&cwd, &ctx, view, head) {
        Ok(receipt) => {
            match serde_json::to_string(&receipt) {
                Ok(text) => println!("{text}"),
                Err(err) => {
                    eprintln!("error: cannot serialize receipt: {err}");
                    return ExitCode::from(2);
                }
            }
            ExitCode::from(0)
        }
        Err(err) => {
            print_diagnostic("capture", &err);
            ExitCode::from(2)
        }
    }
}

fn run_verify(context_path: &PathBuf, receipt_path: &PathBuf, phase: &str) -> ExitCode {
    if phase != "candidate" {
        print_diagnostic(
            "verify",
            &SnapshotError {
                reason: "unsupported-phase".to_string(),
                detail: format!(
                    "phase {phase:?} is not available yet; only the candidate phase is implemented"
                ),
            },
        );
        return ExitCode::from(2);
    }
    let ctx = match read_context(context_path, "verify") {
        Ok(ctx) => ctx,
        Err(code) => return code,
    };
    let text = match std::fs::read_to_string(receipt_path) {
        Ok(text) => text,
        Err(err) => {
            print_diagnostic(
                "verify",
                &SnapshotError {
                    reason: "receipt-unreadable".to_string(),
                    detail: format!("cannot read receipt file {}: {err}", receipt_path.display()),
                },
            );
            return ExitCode::from(2);
        }
    };
    let receipt: Receipt = match snapshot::parse_receipt(&text) {
        Ok(receipt) => receipt,
        Err(err) => {
            print_diagnostic("verify", &err);
            return ExitCode::from(2);
        }
    };
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(err) => {
            eprintln!("error: cannot determine current directory: {err}");
            return ExitCode::from(2);
        }
    };
    let report = snapshot::verify(&cwd, &ctx, &receipt);
    match serde_json::to_string(&report) {
        Ok(text) => println!("{text}"),
        Err(err) => {
            eprintln!("error: cannot serialize verify report: {err}");
            return ExitCode::from(2);
        }
    }
    ExitCode::from(report.exit_code())
}
