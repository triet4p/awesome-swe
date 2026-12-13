use std::ffi::OsString;
use std::io::Read as _;
use std::path::Path;
use std::process::ExitCode;
mod coverage;
mod seam_derive;

const USAGE: &str = "\
Usage: aw-swe <command> [options]

Commands:
  aw-swe check --changed <base> [--head <head>]
             [--scope-task <task> --scope-ref <approved-oid>]
             [--protected-inputs [--protected-review-stdin]] [--json]
  aw-swe scope init --task <id> --base <ref> --plan <path> --section <heading>
             --allow <glob>... --forbid <glob>... [--criterion <id>...] [--uc <slug>]
  aw-swe scope check --task <id> --scope-ref <approved-oid> [--head <head>] [--json]
  aw-swe scope seam derive --uc <slug> --from <base>..<head>
  aw-swe doctor [--catalog <root>] [--previous-catalog <root>] [--counters <file>]
             [--exceptions <file> --exceptions-ref <ref>] [--coverage --changed <base> [--head <head>]] [--json]
  aw-swe --help

check:
  --changed <base>          Base rev; the changed set is base..head (head defaults to HEAD).
  --head <head>             Head rev to check.
  --scope-task <task>       Approved scope task id. Must be given together with --scope-ref.
  --scope-ref <oid>         Approved manifest commit OID supplied by the caller; the manifest is read at that commit, never from the
                            candidate. The resolved --changed base must match the manifest base, otherwise incomplete (exit 2).
  --protected-inputs      Judge the exact full base/head commit pair: bindings and the Ruff pin are read at the base, the checks
                            run over the head snapshot, and each changed protected input is a CFG-001 finding. Requires --head,
                            and both --changed and --head must be full commit OIDs (40 or 64 hex digits); refs and short forms are
                            not accepted. Without this flag, check behaves exactly as before.
  --protected-review-stdin Read one JSON review record from stdin. Requires --protected-inputs; given alone it is a usage error. An
                            approved protected change stays visible as an advisory CFG-001 finding and never waives other findings;
                            unreadable review bytes exit 2.
  --json                    Print the report as JSON (including per-rule counters).

scope init:
  Creates .swe/scope/<task>.toml in the worktree and never overwrites an existing manifest (a repeated call exits 2). Commit the
  result to create the approved ref that later checks are judged against.
  --task <id>               Scope task id (one safe ASCII component).
  --base <ref>              Base rev; resolved to a full commit OID and stored.
  --plan <path>             Repository-relative plan path, read at the base.
  --section <heading>       The unique plan heading whose bytes are hashed into the manifest (plan_hash); later edits make scope stale.
  --allow <glob>...         Repeatable. Each glob must match a path existing at base.
                            The literal manifest path is added automatically.
  --forbid <glob>...        Repeatable, at least one required. Each glob must
                            match a path existing at base; forbid wins over allow.
  --criterion <id>...       Repeatable, optional criterion ids stored in the manifest.
  --uc <slug>               Optional use-case slug requiring a seam predicate.

scope check:
  --task <id>               Scope task id whose manifest should be judged.
  --scope-ref <approved-oid> Approved manifest commit OID (see check --scope-ref).
  --head <head>             Head rev to judge (default HEAD).
  --json                    Print the report as JSON (including per-rule counters).
  Standalone scope check never runs Ruff.

scope seam derive:
  Derives a seam draft from the exact two-dot --from range into
  .swe/seams/<uc>.toml (created new, never overwritten): fewer than three
  files in a directory stay exact, three or more collapse to dir/**, and
  derived_from records the endpoint OIDs. It grants no approval: tighten
  and commit it before it can be read as an approved seam.
  --uc <slug>               Use-case slug the draft seam belongs to.
  --from <base>..<head>     Exact two-dot range, e.g. main..HEAD.

doctor:
  Lints a catalog snapshot (default: the current directory as product root, holding rules/ and fixtures/), replays every active rule's
  red/green fixtures through the same bindings as check, and reports diagnostics. The default profile judges only the default-verifier
  records and never acquires Python floor tools. The snapshot is only read, never modified.
  --catalog <root>          Product root to lint and replay (default: current directory).
  --previous-catalog <root> Previous product root; lifecycle transitions from
                            it to the current catalog are validated.
  --counters <file>         JSON array of evaluations ({rule_id, project, rule_version, outcome}) used only as retirement evidence for
                            transitions.
  --exceptions <file>       Grant records at this snapshot-relative path (canonical: .swe/exceptions.toml), validated as data only. Must
                            be given together with --exceptions-ref; a valid grant is a grant-data-valid note and never accepts or
                            applies it.
  --exceptions-ref <ref>    Commit supplying the exceptions snapshot; resolved once
                            and read from that commit, never the worktree or HEAD.
  --json                    Print diagnostics and fixture replays as JSON.
  --coverage                Evaluate declared floor coverage over one pair
                            instead of replaying fixtures. Requires --changed.
  --changed <base>          Base rev for --coverage; bindings are read there.
  --head <head>             Head rev for --coverage (default HEAD).

Exit codes:
  check / scope check:  0 pass, 1 a required run completed with blocking findings, 2 incomplete (missing/bad/stale/invalid scope,
                        uncompleted required run, unreadable protected review record, or usage error). An incomplete scope outranks
                        blockers (exit 2) but suppression findings and runs are still reported.
  scope init:           0 created, 2 not created (usage error, extraction or validation failure, or manifest already exists).
  scope seam derive:    0 draft created, 2 not created (usage error, unresolvable or
                        empty range, or seam file already exists).
  doctor:               0 only notes/warnings, 1 lint, fixture, transition, or grant errors, 2 a required replay could not complete
                        or an exceptions snapshot could not be resolved/read; 2 takes precedence over 1. Usage errors (including an
                        unpaired exceptions flag) exit 2. With --coverage: 0 every declared axis covered, 1 catalog lint errors, 2 any
                        axis gap or an incomplete mandatory session; 2 takes precedence.
";

#[derive(Debug, PartialEq)]
enum Command {
    Check(CheckArgs),
    ScopeInit(ScopeInitArgs),
    ScopeCheck(ScopeCheckArgs),
    ScopeSeamDerive(seam_derive::Args),
    Doctor(DoctorArgs),
    Help,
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
        return Err("missing subcommand; expected `check`, `scope`, or `doctor`".to_string());
    };
    match command.to_str() {
        Some("check") => parse_check(&args[1..]),
        Some("scope") => parse_scope(&args[1..]),
        Some("doctor") => parse_doctor(&args[1..]),
        Some("--help") | Some("-h") | Some("help") => Ok(Command::Help),
        _ => Err(format!(
            "unknown command `{}`; expected `check`, `scope`, or `doctor`",
            command.to_string_lossy()
        )),
    }
}

fn is_full_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_check(args: &[OsString]) -> Result<Command, String> {
    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut scope_task: Option<String> = None;
    let mut scope_ref: Option<String> = None;
    let mut json = false;
    let mut protected_inputs = false;
    let mut protected_review_stdin = false;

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
    }))
}

fn parse_scope(args: &[OsString]) -> Result<Command, String> {
    let Some(subcommand) = args.first() else {
        return Err("missing scope subcommand; expected `init`, `check`, or `seam`".to_string());
    };
    let seam_help = matches!(
        args.get(1).and_then(|a| a.to_str()),
        Some("--help" | "-h" | "help")
    );
    match subcommand.to_str() {
        Some("init") => parse_scope_init(&args[1..]),
        Some("check") => parse_scope_check(&args[1..]),
        Some("seam") if seam_help => Ok(Command::Help),
        Some("seam") => seam_derive::parse(&args[1..]).map(Command::ScopeSeamDerive),
        Some("--help") | Some("-h") | Some("help") => Ok(Command::Help),
        _ => Err(format!(
            "unknown scope subcommand `{}`; expected `init`, `check`, or `seam`",
            subcommand.to_string_lossy()
        )),
    }
}

fn parse_scope_init(args: &[OsString]) -> Result<Command, String> {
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
            eprintln!("error: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    match parsed {
        Command::Help => {
            println!("{USAGE}");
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
                swe_app::protected_inputs::check_protected_current(
                    &args.base,
                    args.head.as_deref().unwrap_or_default(),
                    scope_request,
                    review,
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
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn check_args(items: &[&str]) -> CheckArgs {
        match parse(&args(items)) {
            Ok(Command::Check(parsed)) => parsed,
            other => panic!("expected check command, got {other:?}"),
        }
    }

    #[test]
    fn parses_changed_head_and_json() {
        let parsed = check_args(&["check", "--changed", "base", "--head", "head", "--json"]);
        assert_eq!(parsed.base, "base");
        assert_eq!(parsed.head.as_deref(), Some("head"));
        assert!(parsed.json);
        assert_eq!(parsed.scope_task, None);
        assert_eq!(parsed.scope_ref, None);
    }

    #[test]
    fn protected_inputs_parses_with_full_oid_pair_and_review_flag() {
        let base = "1111111111111111111111111111111111111111";
        let head = "2222222222222222222222222222222222222222";
        let parsed = check_args(&[
            "check",
            "--changed",
            base,
            "--head",
            head,
            "--protected-inputs",
            "--protected-review-stdin",
            "--json",
        ]);
        assert_eq!(parsed.base, base);
        assert_eq!(parsed.head.as_deref(), Some(head));
        assert!(parsed.protected_inputs);
        assert!(parsed.protected_review_stdin);
        assert!(parsed.json);

        // A 64-hex pair parses too, and the review flag stays optional.
        let base64 = "a".repeat(64);
        let head64 = "b".repeat(64);
        let parsed = check_args(&[
            "check",
            "--changed",
            &base64,
            "--head",
            &head64,
            "--protected-inputs",
        ]);
        assert!(parsed.protected_inputs);
        assert!(!parsed.protected_review_stdin);
    }

    #[test]
    fn protected_inputs_rejects_missing_head_and_non_full_oids() {
        let base = "1111111111111111111111111111111111111111";
        let head = "2222222222222222222222222222222222222222";
        for invocation in [
            args(&["check", "--changed", base, "--protected-inputs"]),
            args(&["check", "--head", head, "--protected-inputs"]),
            args(&[
                "check",
                "--changed",
                "main",
                "--head",
                head,
                "--protected-inputs",
            ]),
            args(&[
                "check",
                "--changed",
                base,
                "--head",
                "HEAD",
                "--protected-inputs",
            ]),
            args(&[
                "check",
                "--changed",
                "abc123",
                "--head",
                head,
                "--protected-inputs",
            ]),
            args(&[
                "check",
                "--changed",
                base,
                "--head",
                "abc123",
                "--protected-inputs",
            ]),
            args(&[
                "check",
                "--changed",
                base,
                "--head",
                head,
                "--protected-inputs",
                "--protected-inputs",
            ]),
        ] {
            assert!(parse(&invocation).is_err(), "{invocation:?}");
        }
    }

    #[test]
    fn protected_review_stdin_alone_is_a_usage_error() {
        let base = "1111111111111111111111111111111111111111";
        let head = "2222222222222222222222222222222222222222";
        for invocation in [
            args(&[
                "check",
                "--changed",
                base,
                "--head",
                head,
                "--protected-review-stdin",
            ]),
            args(&["check", "--changed", base, "--protected-review-stdin"]),
        ] {
            let message = parse(&invocation).expect_err("lone review flag must be rejected");
            assert!(message.contains("--protected-inputs"), "{message}");
        }
        // Without protected mode the plain path still accepts short refs.
        let parsed = check_args(&["check", "--changed", "base", "--head", "head"]);
        assert!(!parsed.protected_inputs);
        assert!(!parsed.protected_review_stdin);
    }

    #[test]
    fn parses_changed_with_scope_pair() {
        let parsed = check_args(&[
            "check",
            "--changed",
            "base",
            "--scope-task",
            "task-parser",
            "--scope-ref",
            "abc123",
        ]);
        assert_eq!(parsed.scope_task.as_deref(), Some("task-parser"));
        assert_eq!(parsed.scope_ref.as_deref(), Some("abc123"));
    }

    #[test]
    fn scope_flags_must_come_as_a_pair() {
        for invocation in [
            args(&["check", "--changed", "base", "--scope-task", "task-parser"]),
            args(&["check", "--changed", "base", "--scope-ref", "abc123"]),
        ] {
            let message = parse(&invocation).expect_err("half a scope pair must be rejected");
            assert!(message.contains("together"), "{message}");
        }
    }

    #[test]
    fn parses_scope_init_with_repeated_globs() {
        let parsed = parse(&args(&[
            "scope",
            "init",
            "--task",
            "task-parser",
            "--base",
            "main",
            "--plan",
            "plan.md",
            "--section",
            "Task scope",
            "--allow",
            "allowed/**",
            "--allow",
            "restricted/**",
            "--forbid",
            "restricted/**",
            "--criterion",
            "AC-1",
        ]));
        match parsed {
            Ok(Command::ScopeInit(parsed)) => {
                assert_eq!(parsed.task, "task-parser");
                assert_eq!(
                    parsed.allow,
                    vec!["allowed/**".to_string(), "restricted/**".to_string()]
                );
                assert_eq!(parsed.forbid, vec!["restricted/**".to_string()]);
                assert_eq!(parsed.criteria, vec!["AC-1".to_string()]);
            }
            other => panic!("expected scope init, got {other:?}"),
        }
    }

    #[test]
    fn scope_init_requires_plan_section_allow_and_forbid() {
        for invocation in [
            args(&[
                "scope",
                "init",
                "--task",
                "t1",
                "--base",
                "main",
                "--plan",
                "plan.md",
                "--section",
                "S",
                "--allow",
                "a/**",
            ]),
            args(&[
                "scope",
                "init",
                "--task",
                "t1",
                "--base",
                "main",
                "--section",
                "S",
                "--allow",
                "a/**",
                "--forbid",
                "b/**",
            ]),
            args(&[
                "scope", "init", "--task", "t1", "--base", "main", "--plan", "plan.md", "--allow",
                "a/**", "--forbid", "b/**",
            ]),
        ] {
            assert!(parse(&invocation).is_err(), "{invocation:?}");
        }
    }

    #[test]
    fn parses_scope_check_and_doctor() {
        match parse(&args(&[
            "scope",
            "check",
            "--task",
            "task-parser",
            "--scope-ref",
            "abc123",
            "--json",
        ])) {
            Ok(Command::ScopeCheck(parsed)) => {
                assert_eq!(parsed.task, "task-parser");
                assert_eq!(parsed.scope_ref, "abc123");
                assert!(parsed.json);
            }
            other => panic!("expected scope check, got {other:?}"),
        }
        match parse(&args(&[
            "doctor",
            "--catalog",
            "root",
            "--previous-catalog",
            "prev",
            "--counters",
            "stats.json",
            "--exceptions",
            "grants.toml",
            "--exceptions-ref",
            "abc123",
            "--json",
        ])) {
            Ok(Command::Doctor(parsed)) => {
                assert_eq!(parsed.catalog.as_deref(), Some("root"));
                assert_eq!(parsed.previous_catalog.as_deref(), Some("prev"));
                assert_eq!(parsed.counters.as_deref(), Some("stats.json"));
                assert_eq!(parsed.exceptions.as_deref(), Some("grants.toml"));
                assert_eq!(parsed.exceptions_ref.as_deref(), Some("abc123"));
                assert!(parsed.json);
            }
            other => panic!("expected doctor, got {other:?}"),
        }
        assert_eq!(
            parse(&args(&["doctor"])),
            Ok(Command::Doctor(DoctorArgs {
                catalog: None,
                previous_catalog: None,
                counters: None,
                exceptions: None,
                exceptions_ref: None,
                coverage: false,
                changed: None,
                head: None,
                json: false,
            }))
        );
        // The exceptions pair must be given together, either half alone fails.
        assert!(parse(&args(&["doctor", "--exceptions", "grants.toml"])).is_err());
        assert!(parse(&args(&["doctor", "--exceptions-ref", "abc123"])).is_err());
        // Coverage requires its pair; the pair requires coverage.
        assert!(parse(&args(&["doctor", "--coverage"])).is_err());
        assert!(parse(&args(&["doctor", "--changed", "base"])).is_err());
        assert!(parse(&args(&["doctor", "--head", "head"])).is_err());
        match parse(&args(&[
            "doctor",
            "--coverage",
            "--changed",
            "base",
            "--head",
            "head",
            "--json",
        ])) {
            Ok(Command::Doctor(parsed)) => {
                assert!(parsed.coverage);
                assert_eq!(parsed.changed.as_deref(), Some("base"));
                assert_eq!(parsed.head.as_deref(), Some("head"));
                assert!(parsed.json);
            }
            other => panic!("expected doctor coverage, got {other:?}"),
        }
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
            args(&["scope"]),
            args(&["scope", "bogus"]),
            args(&["doctor", "--bogus"]),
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
            args(&[
                "check",
                "--changed",
                "a",
                "--scope-ref",
                "x",
                "--scope-ref",
                "y",
            ]),
            args(&["doctor", "--catalog", "a", "--catalog", "b"]),
            args(&[
                "scope",
                "check",
                "--task",
                "t",
                "--task",
                "u",
                "--scope-ref",
                "x",
            ]),
        ] {
            let message = parse(&invocation).expect_err("repeated option must be rejected");
            assert!(message.contains("repeated"), "{message}");
        }
    }

    #[test]
    fn help_is_a_command() {
        assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
        assert!(USAGE.contains("scope init"));
        assert!(USAGE.contains("scope seam derive"));
        assert!(USAGE.contains("--scope-ref"));
        assert!(USAGE.contains("--plan <path>"));
        assert!(USAGE.contains("Exit codes"));
    }
}
