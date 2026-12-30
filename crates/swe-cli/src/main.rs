use std::ffi::OsString;
use std::io::Read as _;
use std::path::Path;
use std::process::ExitCode;
mod audit;
mod catalog;
mod coverage;
mod observer;
mod plan;
mod plugin;
mod preview;
mod receipt;
mod seam_derive;
mod skills;
mod usage;

#[derive(Debug, PartialEq)]
enum Command {
    Check(CheckArgs),
    ScopeInit(ScopeInitArgs),
    ScopeCheck(ScopeCheckArgs),
    ScopeSeamDerive(seam_derive::Args),
    Doctor(DoctorArgs),
    Audit(audit::Args),
    ObserverBatch(observer::Args),
    Preview(preview::Args),
    Plan(plan::Args),
    PluginTest(plugin::Args),
    Skills(skills::Args),
    Receipt(receipt::Args),
    CatalogInit(catalog::Args),
    Help,
    HelpFor(usage::Section),
    Version,
}

/// The one-line version banner printed for `--version` / `-V`.
/// The version comes from the package manifest, never a literal.
fn version_string() -> String {
    format!("aw-swe {}", env!("CARGO_PKG_VERSION"))
}
#[derive(Debug, PartialEq)]
struct CheckArgs {
    base: String,
    head: Option<String>,
    json: bool,
    scope_task: Option<String>,
    scope_ref: Option<String>,
    protected_inputs: bool,
    protected_review_stdin: bool,
    gates: bool,
}

#[derive(Debug, PartialEq)]
struct ScopeInitArgs {
    task: String,
    base: String,
    plan: String,
    section: String,
    allow: Vec<String>,
    forbid: Vec<String>,
    criteria: Vec<String>,
    uc: Option<String>,
}

#[derive(Debug, PartialEq)]
struct ScopeCheckArgs {
    task: String,
    scope_ref: String,
    head: Option<String>,
    json: bool,
}

#[derive(Debug, PartialEq)]
struct DoctorArgs {
    catalog: Option<String>,
    previous_catalog: Option<String>,
    counters: Option<String>,
    exceptions: Option<String>,
    exceptions_ref: Option<String>,
    coverage: bool,
    changed: Option<String>,
    head: Option<String>,
    json: bool,
}

fn parse(args: &[OsString]) -> Result<Command, String> {
    let Some(command) = args.first() else {
        return Err("missing subcommand; expected a command (see --help)".to_string());
    };
    if matches!(command.to_str(), Some("--version") | Some("-V")) {
        if args.len() == 1 {
            return Ok(Command::Version);
        }
        return Err(format!(
            "unexpected extra argument `{}` after `{}`",
            args[1].to_string_lossy(),
            command.to_string_lossy()
        ));
    }
    if matches!(command.to_str(), Some("--help") | Some("-h") | Some("help")) {
        if args.len() == 1 {
            return Ok(Command::Help);
        }
        return Err(format!(
            "unexpected extra argument `{}` after `{}`",
            args[1].to_string_lossy(),
            command.to_string_lossy()
        ));
    }
    match command.to_str() {
        Some("check") => parse_check(&args[1..]),
        Some("scope") => parse_scope(&args[1..]),
        Some("doctor") => parse_doctor(&args[1..]),
        Some("audit") => audit::parse(&args[1..]),
        Some("observer") => observer::parse(&args[1..]),
        Some("preview") => preview::parse(&args[1..]),
        Some("plan") => plan::parse(&args[1..]),
        Some("plugin") => plugin::parse(&args[1..]),
        Some("skills") => skills::parse(&args[1..]),
        Some("receipt") => receipt::parse(&args[1..]),
        Some("catalog") => catalog::parse(&args[1..]),
        _ => Err(format!(
            "unknown command `{}`; expected `check`, `scope`, `doctor`, `audit`, `observer`, `preview`, `plan`, `plugin`, `skills`, `receipt`, or `catalog`",
            command.to_string_lossy()
        )),
    }
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_help_token(arg: Option<&OsString>) -> bool {
    matches!(
        arg.and_then(|value| value.to_str()),
        Some("--help" | "-h" | "help")
    )
}

fn parse_check(args: &[OsString]) -> Result<Command, String> {
    if args.len() == 1 && is_help_token(args.first()) {
        return Ok(Command::HelpFor(usage::Section::Check));
    }
    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut scope_task: Option<String> = None;
    let mut scope_ref: Option<String> = None;
    let mut json = false;
    let mut protected_inputs = false;
    let mut protected_review_stdin = false;
    let mut gates = false;

    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--changed" => {
                take_once(&mut base, "--changed")?;
                base = Some(value_at(args, index + 1, "--changed")?);
                index += 1;
            }
            "--head" => {
                take_once(&mut head, "--head")?;
                head = Some(value_at(args, index + 1, "--head")?);
                index += 1;
            }
            "--scope-task" => {
                take_once(&mut scope_task, "--scope-task")?;
                scope_task = Some(value_at(args, index + 1, "--scope-task")?);
                index += 1;
            }
            "--scope-ref" => {
                take_once(&mut scope_ref, "--scope-ref")?;
                scope_ref = Some(value_at(args, index + 1, "--scope-ref")?);
                index += 1;
            }
            "--protected-inputs" => {
                if protected_inputs {
                    return Err("repeated `--protected-inputs`; pass it at most once".to_string());
                }
                protected_inputs = true;
            }
            "--protected-review-stdin" => {
                if protected_review_stdin {
                    return Err(
                        "repeated `--protected-review-stdin`; pass it at most once".to_string()
                    );
                }
                protected_review_stdin = true;
            }
            "--gates" => {
                if gates {
                    return Err("repeated `--gates`; pass it at most once".to_string());
                }
                gates = true;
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
    if scope_task.is_some() != scope_ref.is_some() {
        return Err("`--scope-task` and `--scope-ref` must be given together".to_string());
    }
    if protected_review_stdin && !protected_inputs {
        return Err("`--protected-review-stdin` requires `--protected-inputs`".to_string());
    }
    if gates && !protected_inputs {
        return Err("`--gates` requires `--protected-inputs`".to_string());
    }
    if protected_inputs {
        let Some(head_value) = &head else {
            return Err("`--protected-inputs` requires `--head <head-oid>`".to_string());
        };
        for (flag, value) in [("--changed", &base), ("--head", head_value)] {
            if !is_full_oid(value) {
                return Err(format!(
                    "`{flag}` must be a full commit OID (40 or 64 hex digits) \
                     in protected-inputs mode"
                ));
            }
        }
    }
    Ok(Command::Check(CheckArgs {
        base,
        head,
        json,
        scope_task,
        scope_ref,
        protected_inputs,
        protected_review_stdin,
        gates,
    }))
}

fn parse_scope(args: &[OsString]) -> Result<Command, String> {
    let Some(subcommand) = args.first() else {
        return Err("missing scope subcommand; expected `init`, `check`, or `seam`".to_string());
    };
    match subcommand.to_str() {
        Some("init") => parse_scope_init(&args[1..]),
        Some("check") => parse_scope_check(&args[1..]),
        Some("seam") if args.len() == 2 && is_help_token(args.get(1)) => {
            Ok(Command::HelpFor(usage::Section::ScopeSeam))
        }
        Some("seam")
            if args.len() == 3
                && args[1].to_str() == Some("derive")
                && is_help_token(args.get(2)) =>
        {
            Ok(Command::HelpFor(usage::Section::ScopeSeamDerive))
        }
        Some("seam") => seam_derive::parse(&args[1..]).map(Command::ScopeSeamDerive),
        Some("--help") | Some("-h") | Some("help") if args.len() == 1 => {
            Ok(Command::HelpFor(usage::Section::Scope))
        }
        _ => Err(format!(
            "unknown scope subcommand `{}`; expected `init`, `check`, or `seam`",
            subcommand.to_string_lossy()
        )),
    }
}

fn parse_scope_init(args: &[OsString]) -> Result<Command, String> {
    if args.len() == 1 && is_help_token(args.first()) {
        return Ok(Command::HelpFor(usage::Section::ScopeInit));
    }
    let mut task: Option<String> = None;
    let mut base: Option<String> = None;
    let mut plan: Option<String> = None;
    let mut section: Option<String> = None;
    let mut uc: Option<String> = None;
    let mut allow: Vec<String> = Vec::new();
    let mut forbid: Vec<String> = Vec::new();
    let mut criteria: Vec<String> = Vec::new();

    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--task" => {
                take_once(&mut task, "--task")?;
                task = Some(value_at(args, index + 1, "--task")?);
                index += 1;
            }
            "--base" => {
                take_once(&mut base, "--base")?;
                base = Some(value_at(args, index + 1, "--base")?);
                index += 1;
            }
            "--plan" => {
                take_once(&mut plan, "--plan")?;
                plan = Some(value_at(args, index + 1, "--plan")?);
                index += 1;
            }
            "--section" => {
                take_once(&mut section, "--section")?;
                section = Some(value_at(args, index + 1, "--section")?);
                index += 1;
            }
            "--allow" => {
                allow.push(value_at(args, index + 1, "--allow")?);
                index += 1;
            }
            "--forbid" => {
                forbid.push(value_at(args, index + 1, "--forbid")?);
                index += 1;
            }
            "--criterion" => {
                criteria.push(value_at(args, index + 1, "--criterion")?);
                index += 1;
            }
            "--uc" => {
                take_once(&mut uc, "--uc")?;
                uc = Some(value_at(args, index + 1, "--uc")?);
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

    let task = task.ok_or_else(|| "missing required `--task <id>`".to_string())?;
    let base = base.ok_or_else(|| "missing required `--base <ref>`".to_string())?;
    let plan = plan.ok_or_else(|| "missing required `--plan <path>`".to_string())?;
    let section = section.ok_or_else(|| "missing required `--section <heading>`".to_string())?;
    if allow.is_empty() {
        return Err("missing required `--allow <glob>`".to_string());
    }
    if forbid.is_empty() {
        return Err("missing required `--forbid <glob>`".to_string());
    }
    Ok(Command::ScopeInit(ScopeInitArgs {
        task,
        base,
        plan,
        section,
        allow,
        forbid,
        criteria,
        uc,
    }))
}

fn parse_scope_check(args: &[OsString]) -> Result<Command, String> {
    if args.len() == 1 && is_help_token(args.first()) {
        return Ok(Command::HelpFor(usage::Section::ScopeCheck));
    }
    let mut task: Option<String> = None;
    let mut scope_ref: Option<String> = None;
    let mut head: Option<String> = None;
    let mut json = false;

    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--task" => {
                take_once(&mut task, "--task")?;
                task = Some(value_at(args, index + 1, "--task")?);
                index += 1;
            }
            "--scope-ref" => {
                take_once(&mut scope_ref, "--scope-ref")?;
                scope_ref = Some(value_at(args, index + 1, "--scope-ref")?);
                index += 1;
            }
            "--head" => {
                take_once(&mut head, "--head")?;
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

    let task = task.ok_or_else(|| "missing required `--task <id>`".to_string())?;
    let scope_ref =
        scope_ref.ok_or_else(|| "missing required `--scope-ref <approved-oid>`".to_string())?;
    Ok(Command::ScopeCheck(ScopeCheckArgs {
        task,
        scope_ref,
        head,
        json,
    }))
}

fn parse_doctor(args: &[OsString]) -> Result<Command, String> {
    if args.len() == 1 && is_help_token(args.first()) {
        return Ok(Command::HelpFor(usage::Section::Doctor));
    }
    let mut catalog: Option<String> = None;
    let mut previous_catalog: Option<String> = None;
    let mut counters: Option<String> = None;
    let mut exceptions: Option<String> = None;
    let mut exceptions_ref: Option<String> = None;
    let mut coverage = false;
    let mut changed: Option<String> = None;
    let mut head: Option<String> = None;
    let mut json = false;

    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            return Err(format!(
                "invalid argument `{}`",
                args[index].to_string_lossy()
            ));
        };
        match arg {
            "--catalog" => {
                take_once(&mut catalog, "--catalog")?;
                catalog = Some(value_at(args, index + 1, "--catalog")?);
                index += 1;
            }
            "--previous-catalog" => {
                take_once(&mut previous_catalog, "--previous-catalog")?;
                previous_catalog = Some(value_at(args, index + 1, "--previous-catalog")?);
                index += 1;
            }
            "--counters" => {
                take_once(&mut counters, "--counters")?;
                counters = Some(value_at(args, index + 1, "--counters")?);
                index += 1;
            }
            "--exceptions" => {
                take_once(&mut exceptions, "--exceptions")?;
                exceptions = Some(value_at(args, index + 1, "--exceptions")?);
                index += 1;
            }
            "--exceptions-ref" => {
                take_once(&mut exceptions_ref, "--exceptions-ref")?;
                exceptions_ref = Some(value_at(args, index + 1, "--exceptions-ref")?);
                index += 1;
            }
            "--coverage" => {
                if coverage {
                    return Err("repeated `--coverage`; pass it at most once".to_string());
                }
                coverage = true;
            }
            "--changed" => {
                take_once(&mut changed, "--changed")?;
                changed = Some(value_at(args, index + 1, "--changed")?);
                index += 1;
            }
            "--head" => {
                take_once(&mut head, "--head")?;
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

    if exceptions.is_some() != exceptions_ref.is_some() {
        return Err("`--exceptions` and `--exceptions-ref` must be given together".to_string());
    }

    if coverage && changed.is_none() {
        return Err("`--coverage` requires `--changed <base>`".to_string());
    }
    if !coverage && (changed.is_some() || head.is_some()) {
        return Err("`--changed` and `--head` are only valid with `--coverage`".to_string());
    }

    Ok(Command::Doctor(DoctorArgs {
        catalog,
        previous_catalog,
        counters,
        exceptions,
        exceptions_ref,
        coverage,
        changed,
        head,
        json,
    }))
}

fn take_once(slot: &mut Option<String>, flag: &str) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("repeated `{flag}`"));
    }
    Ok(())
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
            let usage = usage::full_usage();
            eprintln!("error: {message}\n\n{usage}");
            return ExitCode::from(2);
        }
    };

    match parsed {
        Command::Help => {
            println!("{}", usage::full_usage());
            ExitCode::from(0)
        }
        Command::HelpFor(section) => {
            println!("{}", usage::help_for(section));
            ExitCode::from(0)
        }
        Command::Version => {
            println!("{}", version_string());
            ExitCode::from(0)
        }
        Command::Check(args) => {
            let scope_request = match (&args.scope_task, &args.scope_ref) {
                (Some(task), Some(scope_ref)) => {
                    Some(swe_app::scope::ScopeRequest { task, scope_ref })
                }
                _ => None,
            };
            let outcome = if args.protected_inputs {
                use swe_app::protected_inputs::ReviewInput;
                let mut review_bytes: Vec<u8> = Vec::new();
                let review = if args.protected_review_stdin {
                    match std::io::stdin().lock().read_to_end(&mut review_bytes) {
                        Ok(_) => ReviewInput::Bytes(&review_bytes),
                        Err(err) => ReviewInput::ChannelError(format!(
                            "failed to read review record from stdin: {err}"
                        )),
                    }
                } else {
                    ReviewInput::Absent
                };
                swe_app::gates::check_protected_with_gates_current(
                    &args.base,
                    args.head.as_deref().unwrap_or_default(),
                    scope_request,
                    review,
                    args.gates,
                )
            } else {
                swe_app::check_current_with_scope(&args.base, args.head.as_deref(), scope_request)
            };
            print_outcome(&outcome, args.json)
        }
        Command::ScopeCheck(args) => {
            let outcome =
                swe_app::scope_check_current(&args.task, &args.scope_ref, args.head.as_deref());
            print_outcome(&outcome, args.json)
        }
        Command::ScopeInit(args) => init_scope(&args),
        Command::ScopeSeamDerive(args) => seam_derive::run(&args),
        Command::Doctor(args) => run_doctor(&args),
        Command::Audit(args) => audit::run(&args),
        Command::ObserverBatch(args) => observer::run(&args),
        Command::Preview(args) => preview::run(&args),
        Command::Plan(args) => plan::run(&args),
        Command::PluginTest(args) => plugin::run(&args),
        Command::Skills(args) => skills::run(&args),
        Command::Receipt(args) => receipt::run(&args),
        Command::CatalogInit(args) => catalog::run(&args),
    }
}

fn init_scope(args: &ScopeInitArgs) -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(err) => {
            eprintln!("error: cannot determine current directory: {err}");
            return ExitCode::from(2);
        }
    };
    let request = swe_app::scope::ScopeInitRequest {
        task: args.task.clone(),
        base: args.base.clone(),
        plan: args.plan.clone(),
        section: args.section.clone(),
        allow: args.allow.clone(),
        forbid: args.forbid.clone(),
        criteria: args.criteria.clone(),
        uc: args.uc.clone(),
    };
    match swe_app::scope::init_manifest(&cwd, &request) {
        Ok(outcome) => {
            for warning in &outcome.warnings {
                if warning == "scope-after-fact" {
                    eprintln!(
                        "warning: scope-after-fact (HEAD had already advanced past the \
                         base when the manifest was created)"
                    );
                } else {
                    eprintln!("warning: {warning}");
                }
            }
            println!("created {}", outcome.manifest_path);
            ExitCode::from(0)
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

fn run_doctor(args: &DoctorArgs) -> ExitCode {
    if args.coverage {
        let base = args.changed.as_deref().expect("validated by parse_doctor");
        let head = args.head.as_deref().unwrap_or("HEAD");
        return coverage::run(base, head, args.json);
    }
    let catalog = args.catalog.as_deref().unwrap_or(".");
    let previous = args.previous_catalog.as_deref().map(Path::new);
    let counters = args.counters.as_deref().map(Path::new);
    let exceptions = match (&args.exceptions, &args.exceptions_ref) {
        (Some(path), Some(snapshot_ref)) => Some(swe_app::registry::grants::ExceptionsRequest {
            path: path.clone(),
            snapshot_ref: snapshot_ref.clone(),
        }),
        _ => None,
    };
    let outcome =
        swe_app::registry::doctor(Path::new(catalog), previous, counters, exceptions.as_ref());
    if args.json {
        match serde_json::to_string_pretty(&outcome) {
            Ok(output) => println!("{output}"),
            Err(err) => {
                eprintln!("error: failed to format doctor output as JSON: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", doctor_text(&outcome));
    }
    ExitCode::from(outcome.exit_code as u8)
}

fn doctor_text(outcome: &swe_app::registry::DoctorOutcome) -> String {
    let mut out = String::new();
    if outcome.diagnostics.is_empty() {
        out.push_str("diagnostics: none\n");
    } else {
        out.push_str("diagnostics:\n");
        for diagnostic in &outcome.diagnostics {
            let severity = format!("{:?}", diagnostic.severity).to_lowercase();
            out.push_str(&format!("  {severity} {}", diagnostic.code));
            if let Some(rule_id) = &diagnostic.rule_id {
                out.push_str(&format!(" {rule_id}"));
            }
            if let Some(path) = &diagnostic.path {
                out.push_str(&format!(" {path}"));
            }
            out.push_str(&format!(": {}\n", diagnostic.message));
        }
    }
    out.push_str(&format!(
        "lock: {} (source {})\n",
        outcome.lock.status, outcome.lock.snapshot_source
    ));
    if let (Some(expected), Some(actual)) =
        (&outcome.lock.expected_digest, &outcome.lock.actual_digest)
    {
        out.push_str(&format!("  expected {expected}\n  actual {actual}\n"));
    }
    if outcome.replays.is_empty() {
        out.push_str("replays: none\n");
    } else {
        out.push_str("replays:\n");
        for replay in &outcome.replays {
            out.push_str(&format!(
                "  {} ({}): red_complete={} red_fired={} green_complete={} green_fired={}\n",
                replay.rule_id,
                replay.verifier,
                replay.red_complete,
                replay.red_fired,
                replay.green_complete,
                replay.green_fired
            ));
        }
    }
    out
}

fn print_outcome(outcome: &swe_app::CheckOutcome, json: bool) -> ExitCode {
    for warning in &outcome.warnings {
        eprintln!("warning: {warning}");
    }
    let code = outcome.report.verdict().code();
    if json {
        match report_json(outcome) {
            Ok(output) => println!("{output}"),
            Err(err) => {
                eprintln!("error: failed to format report as JSON: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", swe_report::to_text(&outcome.report));
        if !outcome.counters.is_empty() {
            println!("counters:");
            for counter in &outcome.counters {
                println!(
                    "  {} applicable={} executed={} fired={}",
                    counter.rule_id, counter.applicable, counter.executed, counter.fired
                );
            }
        }
    }
    ExitCode::from(code)
}

/// The report JSON with its per-rule counters merged in. The report
/// itself is serialized by the model exactly as recorded; counters
/// are the only addition, and disposition counters stay absent
/// unless evidenced (this binary never fabricates them).
fn report_json(outcome: &swe_app::CheckOutcome) -> Result<String, String> {
    let text = outcome
        .report
        .to_json_string()
        .map_err(|err| err.to_string())?;
    let mut value: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| err.to_string())?;
    value["counters"] = serde_json::to_value(&outcome.counters).map_err(|err| err.to_string())?;
    serde_json::to_string_pretty(&value).map_err(|err| err.to_string())
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
