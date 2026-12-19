//! `aw-swe audit --metrics`: report-only coupling and
//! change-surface metrics over the facts a protected check
//! already binds. Metric values never decide the exit code;
//! only usage errors and unresolvable input exit `2`.

use std::ffi::OsString;
use std::process::ExitCode;

use swe_app::audit::{
    AuditReport, ChangeSurfaceOutcome, CouplingOutcome, CouplingReport, CouplingUndefined,
    EdgeGraph, audit_current,
};
use swe_app::scope::ScopeRequest;

#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    pub(crate) base: String,
    pub(crate) head: Option<String>,
    pub(crate) scope_task: Option<String>,
    pub(crate) scope_ref: Option<String>,
    pub(crate) json: bool,
}

pub(crate) fn parse(args: &[OsString]) -> Result<crate::Command, String> {
    if args
        .iter()
        .any(|arg| matches!(arg.to_str(), Some("--help" | "-h" | "help")))
        && args.len() == 1
    {
        return Ok(crate::Command::HelpFor(crate::usage::Section::Audit));
    }
    let mut metrics = false;
    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut scope_task: Option<String> = None;
    let mut scope_ref: Option<String> = None;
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
            "--metrics" => {
                if metrics {
                    return Err("repeated `--metrics`; pass it at most once".to_string());
                }
                metrics = true;
            }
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

    if !metrics {
        return Err("`audit` requires `--metrics`".to_string());
    }
    let Some(base) = base else {
        return Err("missing required `--changed <base>`".to_string());
    };
    if scope_task.is_some() != scope_ref.is_some() {
        return Err("`--scope-task` and `--scope-ref` must be given together".to_string());
    }
    Ok(crate::Command::Audit(Args {
        base,
        head,
        scope_task,
        scope_ref,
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
    args.get(index)
        .and_then(|value| value.to_str().map(str::to_string))
        .ok_or_else(|| format!("missing value for `{flag}`"))
}

pub(crate) fn run(args: &Args) -> ExitCode {
    let scope = match (&args.scope_task, &args.scope_ref) {
        (Some(task), Some(scope_ref)) => Some(ScopeRequest { task, scope_ref }),
        _ => None,
    };
    let report = match audit_current(&args.base, args.head.as_deref(), scope) {
        Ok(report) => report,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(2);
        }
    };
    if args.json {
        match report_json(&report) {
            Ok(output) => println!("{output}"),
            Err(err) => {
                eprintln!("error: failed to format audit output as JSON: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", report_text(&report));
    }
    ExitCode::from(0)
}

fn graph_name(graph: EdgeGraph) -> &'static str {
    match graph {
        EdgeGraph::Python => "python",
        EdgeGraph::Cargo => "cargo",
    }
}

fn instability(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value}"),
        None => "undefined".to_string(),
    }
}

fn report_text(report: &AuditReport) -> String {
    let mut out = format!(
        "audit metrics (report-only): base {} head {}\n",
        report.base_oid, report.head_oid
    );
    for outcome in &report.coupling {
        match outcome {
            CouplingOutcome::Observed(observed) => {
                out.push_str(&format!(
                    "coupling {}: observed\n",
                    graph_name(observed.graph)
                ));
                for module in &observed.modules {
                    out.push_str(&format!(
                        "  module {} ca={} ce={} fan_in={} instability={}\n",
                        module.boundary,
                        module.ca,
                        module.ce,
                        module.fan_in,
                        instability(module.instability)
                    ));
                }
                if observed.histogram.is_empty() {
                    out.push_str("  fan-out histogram: none\n");
                } else {
                    let histogram: Vec<String> = observed
                        .histogram
                        .iter()
                        .map(|(fan_out, files)| format!("{fan_out}:{files}"))
                        .collect();
                    out.push_str(&format!(
                        "  fan-out histogram (fan_out:files): {}\n",
                        histogram.join(" ")
                    ));
                }
                for row in &observed.top {
                    out.push_str(&format!("  top {} fan_out={}\n", row.file, row.fan_out));
                }
            }
            CouplingOutcome::Undefined(reason) => {
                out.push_str(&format!(
                    "coupling {}: undefined ({reason})\n",
                    graph_name(reason_graph(reason))
                ));
            }
        }
    }
    match &report.change_surface {
        ChangeSurfaceOutcome::Observed(surface) => {
            out.push_str(&format!(
                "change surface {}: observed touched={} entries={} inside_seam={} denied={} outside_seam={} excluded={}\n",
                surface.uc,
                surface.touched_count,
                surface.entry_count,
                surface.inside_seam,
                surface.denied,
                surface.outside_seam,
                surface.excluded
            ));
            out.push_str(&format!(
                "  by kind added={} deleted={} modified={} renamed={} copied={} type_changed={}\n",
                surface.by_kind.added,
                surface.by_kind.deleted,
                surface.by_kind.modified,
                surface.by_kind.renamed,
                surface.by_kind.copied,
                surface.by_kind.type_changed
            ));
            for path in &surface.touched_paths {
                out.push_str(&format!("  touched {path}\n"));
            }
        }
        ChangeSurfaceOutcome::Undefined(reason) => {
            out.push_str(&format!("change surface: undefined ({reason})\n"));
        }
    }
    out
}

fn reason_graph(reason: &CouplingUndefined) -> EdgeGraph {
    match reason {
        CouplingUndefined::MissingBoundary { graph }
        | CouplingUndefined::PartialGraph { graph }
        | CouplingUndefined::UnclassifiedNode { graph, .. }
        | CouplingUndefined::UndeclaredBoundary { graph, .. }
        | CouplingUndefined::EdgeEndpointNotIndexed { graph, .. }
        | CouplingUndefined::InvalidInput { graph, .. } => *graph,
    }
}

fn coupling_json(outcome: &CouplingOutcome) -> serde_json::Value {
    match outcome {
        CouplingOutcome::Observed(observed) => coupling_observed_json(observed),
        CouplingOutcome::Undefined(reason) => serde_json::json!({
            "graph": graph_name(reason_graph(reason)),
            "state": "undefined",
            "reason": reason.to_string(),
        }),
    }
}

fn coupling_observed_json(observed: &CouplingReport) -> serde_json::Value {
    let modules: Vec<serde_json::Value> = observed
        .modules
        .iter()
        .map(|module| {
            serde_json::json!({
                "boundary": module.boundary,
                "ca": module.ca,
                "ce": module.ce,
                "fan_in": module.fan_in,
                "instability": module.instability,
            })
        })
        .collect();
    let histogram: serde_json::Map<String, serde_json::Value> = observed
        .histogram
        .iter()
        .map(|(fan_out, files)| (fan_out.to_string(), serde_json::json!(files)))
        .collect();
    let top: Vec<serde_json::Value> = observed
        .top
        .iter()
        .map(|row| serde_json::json!({ "file": row.file, "fan_out": row.fan_out }))
        .collect();
    serde_json::json!({
        "graph": graph_name(observed.graph),
        "state": "observed",
        "modules": modules,
        "histogram": histogram,
        "top": top,
    })
}

fn report_json(report: &AuditReport) -> Result<String, String> {
    let coupling: Vec<serde_json::Value> = report.coupling.iter().map(coupling_json).collect();
    let change_surface = match &report.change_surface {
        ChangeSurfaceOutcome::Observed(surface) => serde_json::json!({
            "state": "observed",
            "uc": surface.uc,
            "touched_count": surface.touched_count,
            "touched_paths": surface.touched_paths,
            "entry_count": surface.entry_count,
            "by_kind": {
                "added": surface.by_kind.added,
                "deleted": surface.by_kind.deleted,
                "modified": surface.by_kind.modified,
                "renamed": surface.by_kind.renamed,
                "copied": surface.by_kind.copied,
                "type_changed": surface.by_kind.type_changed,
            },
            "inside_seam": surface.inside_seam,
            "denied": surface.denied,
            "outside_seam": surface.outside_seam,
            "excluded": surface.excluded,
        }),
        ChangeSurfaceOutcome::Undefined(reason) => serde_json::json!({
            "state": "undefined",
            "reason": reason.to_string(),
        }),
    };
    let value = serde_json::json!({
        "report_only": true,
        "base": report.base_oid,
        "head": report.head_oid,
        "coupling": coupling,
        "change_surface": change_surface,
    });
    serde_json::to_string_pretty(&value).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use swe_app::audit::{
        ChangeSurfaceUndefined, CouplingReport, CouplingUndefined, FileFanout, ModuleCoupling,
    };

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn audit_args(items: &[&str]) -> Args {
        match parse(&args(items)) {
            Ok(crate::Command::Audit(parsed)) => parsed,
            other => panic!("expected audit command, got {other:?}"),
        }
    }

    #[test]
    fn parses_metrics_with_changed_head_scope_and_json() {
        let parsed = audit_args(&[
            "--metrics",
            "--changed",
            "base",
            "--head",
            "head",
            "--scope-task",
            "task-audit",
            "--scope-ref",
            "approved",
            "--json",
        ]);
        assert_eq!(
            parsed,
            Args {
                base: "base".into(),
                head: Some("head".into()),
                scope_task: Some("task-audit".into()),
                scope_ref: Some("approved".into()),
                json: true,
            }
        );
    }

    #[test]
    fn requires_metrics_changed_and_paired_scope() {
        assert!(parse(&args(&["--changed", "base"])).is_err());
        assert!(parse(&args(&["--metrics"])).is_err());
        assert!(
            parse(&args(&[
                "--metrics",
                "--changed",
                "base",
                "--scope-task",
                "t"
            ]))
            .is_err()
        );
        assert!(parse(&args(&["--metrics", "--metrics", "--changed", "base"])).is_err());
        assert!(parse(&args(&["--metrics", "--changed", "base", "--bogus"])).is_err());
        assert!(parse(&args(&["--metrics", "--changed", "base", "extra"])).is_err());
        assert!(parse(&args(&["--metrics", "--changed"])).is_err());
    }

    fn sample_report() -> AuditReport {
        let mut histogram = BTreeMap::new();
        histogram.insert(0, 1);
        histogram.insert(1, 1);
        AuditReport {
            base_oid: "base".into(),
            head_oid: "head".into(),
            coupling: vec![
                CouplingOutcome::Observed(CouplingReport {
                    graph: EdgeGraph::Python,
                    modules: vec![ModuleCoupling {
                        boundary: "alpha".into(),
                        ca: 0,
                        ce: 1,
                        fan_in: 0,
                        instability: Some(1.0),
                    }],
                    histogram,
                    top: vec![FileFanout {
                        file: "src/a1.py".into(),
                        fan_out: 1,
                    }],
                }),
                CouplingOutcome::Undefined(CouplingUndefined::MissingBoundary {
                    graph: EdgeGraph::Cargo,
                }),
            ],
            change_surface: ChangeSurfaceOutcome::Undefined(ChangeSurfaceUndefined::MissingUc),
        }
    }

    fn documented_fields(text: &str, heading: &str) -> Vec<String> {
        let mut in_section = false;
        let mut in_table = false;
        let mut fields = Vec::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("### ") {
                let matched = rest
                    .trim()
                    .strip_prefix(heading)
                    .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '(']));
                in_section = matched;
                in_table = false;
                continue;
            }
            if line.starts_with("## ") {
                in_section = false;
                continue;
            }
            if !in_section {
                continue;
            }
            let cells: Vec<&str> = line
                .trim()
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect();
            if line.starts_with('|') && matches!(cells.first(), Some(&"Field" | &"Value")) {
                in_table = true;
                continue;
            }
            if in_table {
                if !line.starts_with('|') {
                    in_table = false;
                    continue;
                }
                let first = cells.first().copied().unwrap_or("").trim_matches('`');
                if !first.is_empty() && !first.chars().all(|ch| ch == '-') {
                    fields.push(first.to_string());
                }
            }
        }
        fields.sort();
        fields.dedup();
        fields
    }

    fn sorted_keys(value: &serde_json::Value) -> Vec<String> {
        let mut keys: Vec<String> = value
            .as_object()
            .expect("json object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn schema_docs_audit_json_matches_reference() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../skills/aw-swe-schema/references/audit-report.md");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
        let json = report_json(&sample_report()).expect("json");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parse json");
        assert_eq!(
            sorted_keys(&value),
            documented_fields(&text, "AuditReport (JSON envelope)"),
            "audit envelope keys"
        );
        assert_eq!(
            sorted_keys(&value["coupling"][0]),
            documented_fields(&text, "CouplingOutcome (observed)"),
            "observed coupling keys"
        );
        assert_eq!(
            sorted_keys(&value["coupling"][0]["modules"][0]),
            documented_fields(&text, "ModuleCoupling"),
            "module coupling keys"
        );
        assert_eq!(
            sorted_keys(&value["coupling"][0]["top"][0]),
            documented_fields(&text, "FileFanout"),
            "file fanout keys"
        );
        assert_eq!(
            sorted_keys(&value["coupling"][1]),
            documented_fields(&text, "CouplingOutcome (undefined)"),
            "undefined coupling keys"
        );
        assert_eq!(
            sorted_keys(&value["change_surface"]),
            documented_fields(&text, "ChangeSurfaceOutcome (undefined)"),
            "undefined change surface keys"
        );
    }

    #[test]
    fn text_and_json_distinguish_observed_from_undefined() {
        let report = sample_report();
        let text = report_text(&report);
        assert!(text.contains("coupling python: observed"), "{text}");
        assert!(
            text.contains("module alpha ca=0 ce=1 fan_in=0 instability=1"),
            "{text}"
        );
        assert!(text.contains("coupling cargo: undefined"), "{text}");
        assert!(text.contains("change surface: undefined"), "{text}");

        let json = report_json(&report).expect("json");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parse json");
        assert_eq!(value["report_only"], serde_json::json!(true));
        assert_eq!(value["coupling"][0]["state"], "observed");
        assert_eq!(value["coupling"][0]["modules"][0]["ce"], 1);
        assert_eq!(value["coupling"][1]["state"], "undefined");
        assert_eq!(value["change_surface"]["state"], "undefined");
    }
}
