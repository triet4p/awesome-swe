//! Exception/grant shape validation. Shape-valid never accepts a grant:
//! it is never applied as a suppression.

use crate::record::Diagnostic;

/// Validate exception/grant *shape* only: a TOML document holding
/// `grants = [ {…}, … ]` (or `grant = […]`), or one flat record.
/// Each record needs non-empty string `rule`/`target`/`rationale`/
/// `approval` and a parseable `expiry` date. A valid record yields a
/// `shape-valid` note — never acceptance, never a suppression.
pub fn validate_grant_shape(text: &str) -> Vec<Diagnostic> {
    let root = match text.parse::<toml::Value>() {
        Ok(toml::Value::Table(t)) => t,
        Ok(_) => {
            return vec![Diagnostic::error(
                "invalid-grant-shape",
                "exceptions document must be a TOML table",
            )];
        }
        Err(e) => {
            return vec![Diagnostic::error(
                "invalid-grant-shape",
                format!("cannot parse exceptions TOML: {e}"),
            )];
        }
    };
    let records: Vec<toml::Value> = match root.get("grants").or_else(|| root.get("grant")) {
        Some(toml::Value::Array(items)) => items.clone(),
        Some(_) => {
            return vec![
                Diagnostic::error(
                    "invalid-grant-shape",
                    "\"grants\" must be an array of tables",
                )
                .with_path("grants"),
            ];
        }
        None => vec![toml::Value::Table(root)],
    };
    if records.is_empty() {
        return vec![Diagnostic::error(
            "invalid-grant-shape",
            "no grant records found",
        )];
    }
    let mut out = Vec::new();
    for (i, record) in records.iter().enumerate() {
        let base = format!("grants[{i}]");
        let Some(table) = record.as_table() else {
            out.push(
                Diagnostic::error("invalid-grant-shape", format!("{base} must be a table"))
                    .with_path(base),
            );
            continue;
        };
        let mut valid = true;
        for field in ["rule", "target", "rationale", "approval"] {
            let why = match table.get(field) {
                None => Some("field is missing"),
                Some(toml::Value::String(s)) if !s.trim().is_empty() => None,
                Some(toml::Value::String(_)) => Some("field must not be empty"),
                Some(_) => Some("field must be a string"),
            };
            if let Some(why) = why {
                valid = false;
                out.push(
                    Diagnostic::error("invalid-grant-shape", format!("{base}.{field}: {why}"))
                        .with_path(format!("{base}.{field}")),
                );
            }
        }
        let expiry_ok =
            matches!(table.get("expiry"), Some(toml::Value::String(s)) if valid_date(s));
        if !expiry_ok {
            valid = false;
            out.push(
                Diagnostic::error(
                    "invalid-grant-shape",
                    format!("{base}.expiry: missing or not a parseable date"),
                )
                .with_path(format!("{base}.expiry")),
            );
        }
        if valid {
            out.push(
                Diagnostic::note(
                    "shape-valid",
                    "grant shape is valid; this does not accept the grant or apply any suppression",
                )
                .with_path(base),
            );
        }
    }
    out
}

/// True when every grant record passes shape validation.
pub fn grant_shape_valid(text: &str) -> bool {
    !validate_grant_shape(text).iter().any(Diagnostic::is_error)
}

/// Strict `YYYY-MM-DD` (real calendar dates, leap years honored),
/// optionally `T HH:MM:SS` with `Z` or `±HH:MM`.
fn valid_date(text: &str) -> bool {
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
        return false;
    };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return false;
    }
    let (Some(year), Some(month), Some(day)) = (num(y), num(m), num(d)) else {
        return false;
    };
    if !(1..=12).contains(&month) {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        _ => 28,
    };
    if day < 1 || day > days {
        return false;
    }
    let Some(time) = time else { return true };
    let (hms, zone_ok) = if let Some(h) = time.strip_suffix('Z') {
        (h, true)
    } else if time.len() > 6 && matches!(time.as_bytes()[time.len() - 6], b'+' | b'-') {
        let zone = &time[time.len() - 5..];
        let mut zp = zone.split(':');
        let in_range = |s: Option<&str>, max: u32| {
            s.is_some_and(|v| v.len() == 2 && num(v).is_some_and(|n| n < max))
        };
        let ok = in_range(zp.next(), 24) && in_range(zp.next(), 60) && zp.next().is_none();
        (&time[..time.len() - 6], ok)
    } else {
        (time, false)
    };
    if !zone_ok {
        return false;
    }
    let mut tp = hms.split(':');
    let (Some(h), Some(mi), Some(s), None) = (tp.next(), tp.next(), tp.next(), tp.next()) else {
        return false;
    };
    h.len() == 2
        && mi.len() == 2
        && s.len() == 2
        && num(h).is_some_and(|n| n < 24)
        && num(mi).is_some_and(|n| n < 60)
        && num(s).is_some_and(|n| n < 60)
}
