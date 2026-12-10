//! One rule-catalog record: typed schema and cross-field validation.
//!
//! Deserialization is structural (serde over the TOML value tree);
//! unknown keys — root or nested — are walked separately and reported
//! as `unknown-key` warnings that never mask other errors. Semantic
//! cross-field problems (`protocol-no-consumer`,
//! `kind-verdict-mismatch`, fixture paths outside `fixtures/<ID>/`,
//! empty required strings) keep the typed record for catalog linting,
//! while structural failures (missing/wrong-typed field, invalid
//! enum) yield `record: None`.
//!
//! Fields: `id`, `version`, `kind`, `claim`, `trigger`, `applies`
//! (`include`/`exclude`), `verifier`, `predicate`, `binding`
//! (`gate`/`required`/`severity`), `precedence`, `verdict`, `consumer`
//! (required for `protocol`), `bypass`, `fixtures` (`red`/`green`),
//! `evidence`, `status`, `owner`, optional `superseded_by`.

use serde::{Deserialize, Serialize};
use toml::Value;

/// Severity of a [`Diagnostic`]. Errors fail a lint; warnings and
/// notes never do on their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Note,
}

/// One identified problem (or note): stable `code`, optional rule id,
/// dotted key/path locator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub message: String,
}

impl Diagnostic {
    pub fn error(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, code, message)
    }
    pub fn warning(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, code, message)
    }
    pub fn note(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Note, code, message)
    }
    pub fn new(severity: Severity, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            severity,
            rule_id: None,
            path: None,
            message: message.into(),
        }
    }
    pub fn with_rule(mut self, rule_id: impl Into<String>) -> Self {
        self.rule_id = Some(rule_id.into());
        self
    }
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

macro_rules! str_enum {
    ($name:ident, $(($variant:ident, $text:expr)),+ $(,)?) => {
        impl $name {
            pub fn parse(text: &str) -> Option<Self> {
                Some(match text { $($text => $name::$variant,)+ _ => return None })
            }
            pub fn as_str(&self) -> &'static str {
                match self { $($name::$variant => $text,)+ }
            }
        }
    };
}

/// Verdict subject implied by a rule kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Hard,
    Advisory,
    Protocol,
    Skill,
}
str_enum!(
    Kind,
    (Hard, "hard"),
    (Advisory, "advisory"),
    (Protocol, "protocol"),
    (Skill, "skill")
);

impl Kind {
    /// The only [`VerdictKind`] consistent with this kind.
    pub fn expected_verdict(&self) -> VerdictKind {
        match self {
            Kind::Hard | Kind::Advisory => VerdictKind::Code,
            Kind::Protocol => VerdictKind::Artifact,
            Kind::Skill => VerdictKind::Consumer,
        }
    }
}

/// What a verdict is judged on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerdictKind {
    Code,
    Artifact,
    Consumer,
}
str_enum!(
    VerdictKind,
    (Code, "code"),
    (Artifact, "artifact"),
    (Consumer, "consumer")
);

/// Lifecycle state in the catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Draft,
    Active,
    Deprecated,
    Dead,
}
str_enum!(
    Status,
    (Draft, "draft"),
    (Active, "active"),
    (Deprecated, "deprecated"),
    (Dead, "dead")
);

impl Status {
    /// Terminal states cannot be re-activated.
    pub fn is_terminal(&self) -> bool {
        matches!(self, Status::Deprecated | Status::Dead)
    }
}

/// Rule precedence tier: `floor > project > default`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Precedence {
    Default = 1,
    Project = 2,
    Floor = 3,
}
str_enum!(
    Precedence,
    (Default, "default"),
    (Project, "project"),
    (Floor, "floor")
);

impl Precedence {
    pub fn rank(&self) -> u8 {
        *self as u8
    }
}

/// Path patterns a rule applies to. `exclude` may be omitted.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Applies {
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// Gate binding. `gate` is `None` when absent or empty in the file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Binding {
    #[serde(default)]
    pub gate: Option<String>,
    pub required: bool,
    pub severity: String,
}

impl Binding {
    /// A binding resolves when it names a gate.
    pub fn resolves(&self) -> bool {
        self.gate.as_deref().is_some_and(|g| !g.trim().is_empty())
    }
    /// Blocking means required, or severity `error`.
    pub fn is_blocking(&self) -> bool {
        self.required || self.severity == "error"
    }
}

/// Red/green fixture paths. A side may be absent in a `draft`; an
/// `active` record must supply both (doctor enforces).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Fixtures {
    #[serde(default)]
    pub red: Option<String>,
    #[serde(default)]
    pub green: Option<String>,
}

impl Fixtures {
    /// Both sides present, non-empty, and inside `fixtures/<ID>/`.
    pub fn complete_inside(&self, rule_id: &str) -> bool {
        self.red
            .as_deref()
            .is_some_and(|p| fixture_inside(rule_id, p))
            && self
                .green
                .as_deref()
                .is_some_and(|p| fixture_inside(rule_id, p))
    }
}

/// True when `path` is a relative POSIX path strictly inside
/// `fixtures/<rule_id>/` with no `.`/`..`/empty components.
pub fn fixture_inside(rule_id: &str, path: &str) -> bool {
    if path.is_empty() || path.contains('\\') || path.starts_with('/') {
        return false;
    }
    let Some(rest) = path.strip_prefix(&format!("fixtures/{rule_id}/")) else {
        return false;
    };
    !rest.is_empty()
        && rest
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

/// The typed catalog record.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RuleRecord {
    pub id: String,
    pub version: u64,
    pub kind: Kind,
    pub claim: String,
    pub trigger: Vec<String>,
    pub applies: Applies,
    pub verifier: String,
    pub predicate: String,
    pub binding: Binding,
    pub precedence: Precedence,
    pub verdict: VerdictKind,
    #[serde(default)]
    pub consumer: Option<String>,
    pub bypass: Vec<String>,
    pub fixtures: Fixtures,
    pub evidence: Vec<String>,
    pub status: Status,
    pub owner: String,
    #[serde(default)]
    pub superseded_by: Option<String>,
}

/// Result of parsing one catalog source.
#[derive(Debug, Clone)]
pub struct ParsedRecord {
    pub source: String,
    pub record: Option<RuleRecord>,
    pub diagnostics: Vec<Diagnostic>,
}

impl ParsedRecord {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(Diagnostic::is_error)
    }
}

pub const BINDING_SEVERITIES: &[&str] = &["error", "warning", "advisory"];
const ROOT_KEYS: &[&str] = &[
    "id",
    "version",
    "kind",
    "claim",
    "trigger",
    "applies",
    "verifier",
    "predicate",
    "binding",
    "precedence",
    "verdict",
    "consumer",
    "bypass",
    "fixtures",
    "evidence",
    "status",
    "owner",
    "superseded_by",
];

fn unknown_keys(table: &toml::map::Map<String, Value>, prefix: &str, diags: &mut Vec<Diagnostic>) {
    let known: &[&str] = match prefix {
        "" => ROOT_KEYS,
        "applies" => &["include", "exclude"],
        "binding" => &["gate", "required", "severity"],
        "fixtures" => &["red", "green"],
        _ => return,
    };
    for key in table.keys() {
        if !known.contains(&key.as_str()) {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            diags.push(
                Diagnostic::warning(
                    "unknown-key",
                    format!("unknown key {path:?}; ignoring it and continuing"),
                )
                .with_path(path),
            );
        }
    }
    if prefix.is_empty() {
        for nested in ["applies", "binding", "fixtures"] {
            if let Some(Value::Table(t)) = table.get(nested) {
                unknown_keys(t, nested, diags);
            }
        }
    }
}

fn cross_field_diags(record: &RuleRecord) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let err = |out: &mut Vec<Diagnostic>, code: &str, path: &str, msg: String| {
        out.push(Diagnostic::error(code, msg).with_path(path.to_string()));
    };
    for (field, value) in [
        ("id", &record.id),
        ("claim", &record.claim),
        ("verifier", &record.verifier),
        ("predicate", &record.predicate),
        ("owner", &record.owner),
        ("binding.severity", &record.binding.severity),
    ] {
        if value.trim().is_empty() {
            err(
                &mut out,
                "invalid-value",
                field,
                format!("field {field:?} must not be empty"),
            );
        }
    }
    if record.version == 0 {
        err(
            &mut out,
            "invalid-value",
            "version",
            "field \"version\" must be >= 1".into(),
        );
    }
    if !BINDING_SEVERITIES.contains(&record.binding.severity.as_str())
        && !record.binding.severity.trim().is_empty()
    {
        err(
            &mut out,
            "invalid-value",
            "binding.severity",
            format!(
                "binding severity must be error|warning|advisory, found {:?}",
                record.binding.severity
            ),
        );
    }
    if record.applies.include.is_empty() {
        err(
            &mut out,
            "invalid-value",
            "applies.include",
            "applies.include must not be empty".into(),
        );
    }
    if record.kind.expected_verdict() != record.verdict {
        err(
            &mut out,
            "kind-verdict-mismatch",
            "verdict",
            format!(
                "kind {:?} requires verdict {:?}, found {:?}",
                record.kind.as_str(),
                record.kind.expected_verdict().as_str(),
                record.verdict.as_str()
            ),
        );
    }
    if record.kind == Kind::Protocol
        && record
            .consumer
            .as_deref()
            .is_none_or(|c| c.trim().is_empty())
    {
        err(
            &mut out,
            "protocol-no-consumer",
            "consumer",
            "kind \"protocol\" requires a non-empty \"consumer\"".into(),
        );
    }
    if record.kind == Kind::Advisory && record.binding.is_blocking() {
        err(
            &mut out,
            "kind-verdict-mismatch",
            "binding",
            "an advisory rule cannot have a required or error-severity binding".into(),
        );
    }
    for (side, path) in [
        ("red", &record.fixtures.red),
        ("green", &record.fixtures.green),
    ] {
        if let Some(p) = path {
            if !fixture_inside(&record.id, p) {
                err(
                    &mut out,
                    "missing-fixture",
                    &format!("fixtures.{side}"),
                    format!(
                        "fixture {side} path {p:?} is outside fixtures/{}/",
                        record.id
                    ),
                );
            }
        }
    }
    out
}

/// Parse and cross-field-validate one catalog document. Never panics.
pub fn parse_record(source: impl Into<String>, text: &str) -> ParsedRecord {
    let source = source.into();
    let mut diagnostics = Vec::new();
    let value: Value = match text.parse() {
        Ok(v) => v,
        Err(e) => {
            diagnostics.push(
                Diagnostic::error("invalid-toml", format!("cannot parse TOML: {e}"))
                    .with_path(source.clone()),
            );
            return ParsedRecord {
                source,
                record: None,
                diagnostics,
            };
        }
    };
    let Some(table) = value.as_table() else {
        diagnostics.push(Diagnostic::error(
            "invalid-type",
            "catalog record must be a table",
        ));
        return ParsedRecord {
            source,
            record: None,
            diagnostics,
        };
    };
    unknown_keys(table, "", &mut diagnostics);
    let id_hint = table.get("id").and_then(Value::as_str).map(str::to_string);

    let record = match value.clone().try_into::<RuleRecord>() {
        Ok(rec) => {
            let mut cross = cross_field_diags(&rec);
            diagnostics.append(&mut cross);
            Some(rec)
        }
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("missing field") {
                "missing-field"
            } else if msg.contains("unknown variant") {
                "invalid-value"
            } else {
                "invalid-type"
            };
            diagnostics.push(Diagnostic::error(code, msg));
            None
        }
    };
    if let Some(id) = record.as_ref().map(|r| r.id.clone()).or(id_hint) {
        for d in &mut diagnostics {
            if d.rule_id.is_none() {
                d.rule_id = Some(id.clone());
            }
        }
    }
    ParsedRecord {
        source,
        record,
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tpl(
        id: &str,
        kind: &str,
        verdict: &str,
        status: &str,
        binding: &str,
        extra: &str,
    ) -> String {
        format!(
            "id = \"{id}\"\nversion = 1\nkind = \"{kind}\"\nclaim = \"a claim\"\ntrigger = [\"python\"]\n\
             applies = {{ include = [\"**/*.py\"] }}\nverifier = \"check:suppression/bare\"\npredicate = \"p\"\n\
             {binding}precedence = \"floor\"\nverdict = \"{verdict}\"\nbypass = []\n\
             fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n\
             evidence = []\nstatus = \"{status}\"\nowner = \"owner\"\n{extra}"
        )
    }
    fn valid() -> String {
        tpl(
            "SUP-001",
            "hard",
            "code",
            "active",
            "binding = { gate = \"pre-commit\", required = true, severity = \"error\" }\n",
            "",
        )
    }
    fn codes(p: &ParsedRecord) -> Vec<&str> {
        p.diagnostics.iter().map(|d| d.code.as_str()).collect()
    }

    #[test]
    fn valid_record_parses_clean() {
        let p = parse_record("SUP-001.toml", &valid());
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        let r = p.record.expect("record");
        assert_eq!(
            (r.id.as_str(), r.kind, r.status),
            ("SUP-001", Kind::Hard, Status::Active)
        );
        assert!(r.binding.resolves() && r.fixtures.complete_inside("SUP-001"));
    }

    #[test]
    fn unknown_keys_warn_without_masking_other_errors() {
        let mut text = valid().replace("kind = \"hard\"", "kind = \"protocol\"");
        text = text.replace("binding = { gate", "binding = { bogus_nested = true, gate");
        text.push_str("bogus = 1\n");
        let p = parse_record("x.toml", &text);
        assert!(p.record.is_some(), "{:?}", p.diagnostics);
        for path in ["bogus", "binding.bogus_nested"] {
            assert!(
                p.diagnostics.iter().any(|d| d.code == "unknown-key"
                    && d.severity == Severity::Warning
                    && d.path.as_deref() == Some(path)),
                "{path}: {:?}",
                p.diagnostics
            );
        }
        assert!(
            codes(&p).contains(&"protocol-no-consumer"),
            "{:?}",
            p.diagnostics
        );
        assert!(p.has_errors());
    }

    #[test]
    fn missing_wrong_typed_and_bad_enum_are_structural_errors() {
        for (text, code) in [
            (
                valid().replace("claim = \"a claim\"\n", ""),
                "missing-field",
            ),
            (
                valid().replace("version = 1", "version = \"one\""),
                "invalid-type",
            ),
            (
                valid().replace("kind = \"hard\"", "kind = \"soft\""),
                "invalid-value",
            ),
        ] {
            let p = parse_record("x.toml", &text);
            assert!(p.record.is_none(), "{code}: {:?}", p.diagnostics);
            assert!(codes(&p).contains(&code), "{:?}", p.diagnostics);
        }
    }

    #[test]
    fn kind_verdict_advisory_and_protocol_rules() {
        let hard_artifact = tpl(
            "X-1",
            "hard",
            "artifact",
            "draft",
            "binding = { required = false, severity = \"warning\" }\n",
            "",
        );
        let p = parse_record("x.toml", &hard_artifact);
        assert!(codes(&p).contains(&"kind-verdict-mismatch") && p.record.is_some());
        for binding in [
            "binding = { gate = \"g\", required = true, severity = \"warning\" }\n",
            "binding = { gate = \"g\", required = false, severity = \"error\" }\n",
        ] {
            let text = tpl("X-2", "advisory", "code", "draft", binding, "");
            let p = parse_record("x.toml", &text);
            assert!(
                codes(&p).contains(&"kind-verdict-mismatch"),
                "{binding}: {:?}",
                p.diagnostics
            );
        }
        let with_consumer = format!(
            "{}consumer = \"reviewer\"\n",
            tpl(
                "X-3",
                "protocol",
                "artifact",
                "draft",
                "binding = { required = false, severity = \"warning\" }\n",
                ""
            )
        );
        let p = parse_record("x.toml", &with_consumer);
        assert!(
            !codes(&p).contains(&"protocol-no-consumer"),
            "{:?}",
            p.diagnostics
        );
        assert_eq!(
            p.record.expect("record").consumer.as_deref(),
            Some("reviewer")
        );
    }

    #[test]
    fn fixture_paths_must_stay_inside_the_rule_directory() {
        for bad in [
            "fixtures/OTHER/red",
            "../fixtures/SUP-001/red",
            "fixtures/SUP-001/../red",
            "/fixtures/SUP-001/red",
            "fixtures\\SUP-001\\red",
            "C:/fixtures/SUP-001/red",
            "fixtures/SUP-001",
        ] {
            let text = valid().replace("fixtures/SUP-001/red", &bad.replace('\\', "\\\\"));
            let p = parse_record("x.toml", &text);
            assert!(
                p.diagnostics
                    .iter()
                    .any(|d| d.code == "missing-fixture" && d.message.contains("outside")),
                "{bad:?}: {:?}",
                p.diagnostics
            );
        }
        assert!(fixture_inside("SUP-001", "fixtures/SUP-001/red/nested"));
        assert!(!fixture_inside("SUP-001", "fixtures/SUP-001"));
    }

    #[test]
    fn malformed_toml_is_one_error_not_a_panic() {
        let p = parse_record("x.toml", "id = = =");
        assert!(p.record.is_none() && p.has_errors());
        assert_eq!(p.diagnostics.len(), 1);
    }
}
