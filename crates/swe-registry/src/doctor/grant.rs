//! Exception/grant shape validation and the shared typed grant
//! parse. Shape-valid never accepts a grant: it is never applied as
//! a suppression, and no disposition is inferred from grant data.

use crate::record::Diagnostic;

/// One exception grant record, parsed from `.swe/exceptions.toml`
/// data. `index` is the record's position in the `grants` array and
/// anchors every diagnostic at `grants[<index>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub index: usize,
    pub rule: String,
    pub target: String,
    pub rationale: String,
    pub expiry: GrantExpiry,
    pub approval: String,
}

/// Grant expiry as written: a bare calendar date, valid through the
/// end of that UTC day, or a timestamp instant with a zone offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantExpiry {
    /// `YYYY-MM-DD`: still valid at any time on that UTC day.
    Date { year: u32, month: u32, day: u32 },
    /// `YYYY-MM-DDTHH:MM:SS` with `Z`/`±HH:MM`: expires at the instant.
    Instant { epoch_seconds: i64 },
}

impl GrantExpiry {
    /// First epoch second at which the grant is expired: the start
    /// of the next UTC day for a bare date, the instant itself for a
    /// timestamp. A grant is expired when `now >=` this bound.
    pub fn valid_until_epoch_seconds(&self) -> i64 {
        match *self {
            GrantExpiry::Date { year, month, day } => {
                (days_from_civil(year as i64, month as i64, day as i64) + 1) * 86_400
            }
            GrantExpiry::Instant { epoch_seconds } => epoch_seconds,
        }
    }
}

/// Result of the typed grant parse: every shape-valid record plus
/// one `invalid-grant-shape` diagnostic per shape problem found.
/// Shape-invalid records yield diagnostics only, never a [`Grant`],
/// and never hide problems in other records.
#[derive(Debug, Clone, Default)]
pub struct GrantParse {
    pub grants: Vec<Grant>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Parse exception/grant *shape* into typed records: a TOML document
/// holding `grants = [ {…}, … ]` (or `grant = […]`), or one flat
/// record. Each record needs non-empty string
/// `rule`/`target`/`rationale`/`approval` and a parseable `expiry`
/// date. Approval is data for a later reference check by the caller;
/// this parse never reads it as evidence of acceptance.
pub fn parse_grants(text: &str) -> GrantParse {
    let root = match text.parse::<toml::Value>() {
        Ok(toml::Value::Table(t)) => t,
        Ok(_) => {
            return GrantParse {
                grants: Vec::new(),
                diagnostics: vec![Diagnostic::error(
                    "invalid-grant-shape",
                    "exceptions document must be a TOML table",
                )],
            };
        }
        Err(e) => {
            return GrantParse {
                grants: Vec::new(),
                diagnostics: vec![Diagnostic::error(
                    "invalid-grant-shape",
                    format!("cannot parse exceptions TOML: {e}"),
                )],
            };
        }
    };
    let records: Vec<toml::Value> = match root.get("grants").or_else(|| root.get("grant")) {
        Some(toml::Value::Array(items)) => items.clone(),
        Some(_) => {
            return GrantParse {
                grants: Vec::new(),
                diagnostics: vec![
                    Diagnostic::error(
                        "invalid-grant-shape",
                        "\"grants\" must be an array of tables",
                    )
                    .with_path("grants"),
                ],
            };
        }
        None => vec![toml::Value::Table(root)],
    };
    if records.is_empty() {
        return GrantParse {
            grants: Vec::new(),
            diagnostics: vec![Diagnostic::error(
                "invalid-grant-shape",
                "no grant records found",
            )],
        };
    }
    let string_field = |table: &toml::map::Map<String, toml::Value>,
                        field: &str,
                        base: &str,
                        out: &mut Vec<Diagnostic>|
     -> Option<String> {
        let why = match table.get(field) {
            Some(toml::Value::String(s)) if !s.trim().is_empty() => return Some(s.clone()),
            None => Some("field is missing"),
            Some(toml::Value::String(_)) => Some("field must not be empty"),
            Some(_) => Some("field must be a string"),
        };
        out.push(
            Diagnostic::error(
                "invalid-grant-shape",
                format!(
                    "{base}.{field}: {}",
                    why.expect("rejected field has a reason")
                ),
            )
            .with_path(format!("{base}.{field}")),
        );
        None
    };
    let mut parse = GrantParse::default();
    for (i, record) in records.iter().enumerate() {
        let base = format!("grants[{i}]");
        let Some(table) = record.as_table() else {
            parse.diagnostics.push(
                Diagnostic::error("invalid-grant-shape", format!("{base} must be a table"))
                    .with_path(base),
            );
            continue;
        };
        let rule = string_field(table, "rule", &base, &mut parse.diagnostics);
        let target = string_field(table, "target", &base, &mut parse.diagnostics);
        let rationale = string_field(table, "rationale", &base, &mut parse.diagnostics);
        let approval = string_field(table, "approval", &base, &mut parse.diagnostics);
        let expiry = match table.get("expiry") {
            Some(toml::Value::String(s)) => parse_expiry(s),
            _ => None,
        };
        if expiry.is_none() {
            parse.diagnostics.push(
                Diagnostic::error(
                    "invalid-grant-shape",
                    format!("{base}.expiry: missing or not a parseable date"),
                )
                .with_path(format!("{base}.expiry")),
            );
        }
        if let (Some(rule), Some(target), Some(rationale), Some(approval), Some(expiry)) =
            (rule, target, rationale, approval, expiry)
        {
            parse.grants.push(Grant {
                index: i,
                rule,
                target,
                rationale,
                expiry,
                approval,
            });
        }
    }
    parse
}

/// Validate exception/grant *shape* only, as diagnostics: the shape
/// problems from [`parse_grants`] plus a `shape-valid` note per
/// shape-valid record. The note never accepts the grant and never
/// applies a suppression.
pub fn validate_grant_shape(text: &str) -> Vec<Diagnostic> {
    let parse = parse_grants(text);
    let mut out = parse.diagnostics.clone();
    for grant in &parse.grants {
        out.push(
            Diagnostic::note(
                "shape-valid",
                "grant shape is valid; this does not accept the grant or apply any suppression",
            )
            .with_path(format!("grants[{}]", grant.index)),
        );
    }
    out
}

/// True when every grant record passes shape validation.
pub fn grant_shape_valid(text: &str) -> bool {
    !validate_grant_shape(text).iter().any(Diagnostic::is_error)
}

/// Strict `YYYY-MM-DD` (real calendar dates, leap years honored),
/// optionally `T HH:MM:SS` with `Z` or `±HH:MM`, as a typed expiry.
fn parse_expiry(text: &str) -> Option<GrantExpiry> {
    fn num(s: &str) -> Option<u32> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    }
    let (date, time) = match text.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (text, None),
    };
    let mut p = date.split('-');
    let (Some(y), Some(m), Some(d), None) = (p.next(), p.next(), p.next(), p.next()) else {
        return None;
    };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (year, month, day) = (num(y)?, num(m)?, num(d)?);
    if !(1..=12).contains(&month) {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        _ => 28,
    };
    if day < 1 || day > days {
        return None;
    }
    let Some(time) = time else {
        return Some(GrantExpiry::Date { year, month, day });
    };
    let (hms, offset_seconds) = if let Some(h) = time.strip_suffix('Z') {
        (h, 0_i64)
    } else if time.len() > 6 && matches!(time.as_bytes()[time.len() - 6], b'+' | b'-') {
        let sign = if time.as_bytes()[time.len() - 6] == b'-' {
            -1
        } else {
            1
        };
        let zone = &time[time.len() - 5..];
        let mut zp = zone.split(':');
        let in_range = |s: Option<&str>, max: u32| {
            s.is_some_and(|v| v.len() == 2 && num(v).is_some_and(|n| n < max))
        };
        let (zh, zm) = (zp.next(), zp.next());
        if zp.next().is_some() || !in_range(zh, 24) || !in_range(zm, 60) {
            return None;
        }
        let (Some(zhh), Some(zmm)) = (num(zh.unwrap()), num(zm.unwrap())) else {
            return None;
        };
        let offset = sign * (zhh as i64 * 3600 + zmm as i64 * 60);
        (&time[..time.len() - 6], offset)
    } else {
        return None;
    };
    let mut tp = hms.split(':');
    let (Some(h), Some(mi), Some(s), None) = (tp.next(), tp.next(), tp.next(), tp.next()) else {
        return None;
    };
    if h.len() != 2 || mi.len() != 2 || s.len() != 2 {
        return None;
    }
    let (hour, minute, second) = (num(h)?, num(mi)?, num(s)?);
    if hour >= 24 || minute >= 60 || second >= 60 {
        return None;
    }
    let epoch = days_from_civil(year as i64, month as i64, day as i64) * 86_400
        + hour as i64 * 3600
        + minute as i64 * 60
        + second as i64
        - offset_seconds;
    Some(GrantExpiry::Instant {
        epoch_seconds: epoch,
    })
}

/// Days since 1970-01-01 for a proleptic Gregorian calendar date
/// (Howard Hinnant's days-from-civil algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant_at(expiry: &str) -> Grant {
        let text = format!(
            "[[grants]]\nrule = \"SUP-001\"\ntarget = \"src/x.py\"\n\
             rationale = \"r\"\nexpiry = \"{expiry}\"\napproval = \"reviews/ref.md\"\n"
        );
        let parse = parse_grants(&text);
        assert!(parse.diagnostics.is_empty(), "{:?}", parse.diagnostics);
        assert_eq!(parse.grants.len(), 1);
        parse.grants.into_iter().next().expect("one grant")
    }

    #[test]
    fn grant_parse_is_typed_and_keeps_record_index() {
        let text = "[[grants]]\nrule = \"SUP-001\"\ntarget = \"src/x.py\"\n\
            rationale = \"r\"\nexpiry = \"2099-12-31\"\napproval = \"reviews/ref.md\"\n\
            [[grants]]\nrule = \"SUP-002\"\ntarget = \".swe/exceptions.toml\"\n\
            rationale = \"r2\"\nexpiry = \"2030-01-01T00:00:00Z\"\napproval = \"a.md\"\n";
        let parse = parse_grants(text);
        assert!(parse.diagnostics.is_empty(), "{:?}", parse.diagnostics);
        assert_eq!(parse.grants.len(), 2);
        let first = &parse.grants[0];
        assert_eq!(first.index, 0);
        assert_eq!(first.rule, "SUP-001");
        assert_eq!(first.target, "src/x.py");
        assert_eq!(first.approval, "reviews/ref.md");
        assert_eq!(
            first.expiry,
            GrantExpiry::Date {
                year: 2099,
                month: 12,
                day: 31
            }
        );
        assert_eq!(parse.grants[1].index, 1);
    }

    #[test]
    fn grant_expiry_bound_is_end_of_utc_day_for_dates() {
        // 1970-01-02 (bare date) is valid through 1970-01-03T00:00:00Z.
        let date = grant_at("1970-01-02");
        assert_eq!(date.expiry.valid_until_epoch_seconds(), 2 * 86_400);
        // The same bound as an instant expires at that exact second.
        let instant = grant_at("1970-01-03T00:00:00Z");
        assert_eq!(instant.expiry.valid_until_epoch_seconds(), 2 * 86_400);
    }

    #[test]
    fn grant_timestamp_offsets_denoting_one_instant_share_a_bound() {
        let zulu = grant_at("2030-01-01T12:00:00Z");
        let plus = grant_at("2030-01-01T13:00:00+01:00");
        let minus = grant_at("2030-01-01T07:00:00-05:00");
        assert_eq!(
            zulu.expiry.valid_until_epoch_seconds(),
            plus.expiry.valid_until_epoch_seconds()
        );
        assert_eq!(
            zulu.expiry.valid_until_epoch_seconds(),
            minus.expiry.valid_until_epoch_seconds()
        );
    }

    #[test]
    fn grant_parse_reports_each_shape_problem_with_index_and_field() {
        let text = "grants = [\"nope\", { rule = \"SUP-001\", target = \"t\", \
            rationale = \"r\", expiry = \"2023-02-29\" }]\n";
        let parse = parse_grants(text);
        assert!(parse.grants.is_empty());
        assert!(
            parse
                .diagnostics
                .iter()
                .any(|d| d.code == "invalid-grant-shape" && d.path.as_deref() == Some("grants[0]")),
            "{:?}",
            parse.diagnostics
        );
        // 2023 is not a leap year: the invalid date is next to the
        // missing approval field, and both are reported.
        assert!(
            parse
                .diagnostics
                .iter()
                .any(|d| d.code == "invalid-grant-shape"
                    && d.path.as_deref() == Some("grants[1].expiry")),
            "{:?}",
            parse.diagnostics
        );
        assert!(
            parse
                .diagnostics
                .iter()
                .any(|d| d.code == "invalid-grant-shape"
                    && d.path.as_deref() == Some("grants[1].approval")),
            "{:?}",
            parse.diagnostics
        );
        // A leap day in a leap year parses.
        assert_eq!(
            grant_at("2024-02-29").expiry,
            GrantExpiry::Date {
                year: 2024,
                month: 2,
                day: 29
            }
        );
    }
}
