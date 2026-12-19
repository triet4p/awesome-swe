use super::ScopeError;
use super::ScopeWarning;
use super::glob::{glob_matches, validate_glob, validate_posix_path};
use serde::{Deserialize, Serialize};
use swe_model::seam::Seam;

/// An approved scope manifest, as stored under `.swe/scope/<task>.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeManifest {
    pub task: String,
    pub base: String,
    pub created_at: String,
    pub plan: String,
    pub section: String,
    pub plan_hash: String,
    pub allow: Vec<String>,
    pub forbid: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria: Vec<String>,
    /// Optional use-case slug; requires a checked seam to ever pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uc: Option<String>,
    #[serde(default, rename = "extension", skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<ScopeExtension>,
}

/// An append-only approved extension. Appending never rewrites `allow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeExtension {
    pub paths: Vec<String>,
    pub reason: String,
    pub approved_by: String,
    pub at: String,
}

impl ScopeManifest {
    /// Parse TOML text and validate its structure. Useless-glob checks
    /// against a base tree live in [`ScopeManifest::validate`].
    pub fn parse(text: &str) -> Result<Self, ScopeError> {
        let manifest: Self =
            toml::from_str(text).map_err(|e| ScopeError::InvalidManifest(e.to_string()))?;
        manifest.validate_structure()?;
        Ok(manifest)
    }

    /// Serialize as deterministic TOML with LF line endings.
    pub fn to_toml_string(&self) -> Result<String, ScopeError> {
        self.validate_structure()?;
        let text =
            toml::to_string_pretty(self).map_err(|e| ScopeError::InvalidManifest(e.to_string()))?;
        Ok(text.replace("\r\n", "\n"))
    }

    /// Structural validation needing no repository snapshot.
    pub fn validate_structure(&self) -> Result<(), ScopeError> {
        if !is_safe_token(&self.task) {
            return Err(ScopeError::InvalidTaskId(self.task.clone()));
        }
        if !is_oid(&self.base) {
            return Err(ScopeError::invalid(format!(
                "base is not a full commit OID: {:?}",
                self.base
            )));
        }
        validate_utc(&self.created_at, "created_at")?;
        validate_posix_path(&self.plan)?;
        if self.section.trim().is_empty() || self.section.contains(['\n', '\r']) {
            return Err(ScopeError::invalid("section must be one non-empty heading"));
        }
        if !is_lower_hex(&self.plan_hash, 64) {
            return Err(ScopeError::invalid(
                "plan_hash must be 64 lowercase hex chars",
            ));
        }
        if self.allow.is_empty() {
            return Err(ScopeError::invalid("allow must not be empty"));
        }
        self.allow.iter().try_for_each(|g| validate_glob(g))?;
        if self.forbid.is_empty() {
            return Err(ScopeError::EmptyForbid);
        }
        self.forbid.iter().try_for_each(|g| validate_glob(g))?;
        for c in &self.criteria {
            if c.trim().is_empty() || c.chars().any(char::is_control) {
                return Err(ScopeError::invalid(format!("invalid criterion: {c:?}")));
            }
        }
        if let Some(uc) = &self.uc
            && !is_safe_token(uc)
        {
            return Err(ScopeError::invalid(format!("invalid uc slug: {uc:?}")));
        }
        self.extensions.iter().try_for_each(validate_extension)
    }

    /// Full validation against paths existing at the base commit: every
    /// allow/forbid glob must match at least one existing path, or point
    /// at an existing literal prefix (see `literal_prefix_exists`). The
    /// literal manifest path is the single bootstrap exception, because
    /// creating the manifest is what brings it into being.
    pub fn validate(&self, existing_paths: &[&str]) -> Result<(), ScopeError> {
        self.validate_structure()?;
        existing_paths
            .iter()
            .try_for_each(|p| validate_posix_path(p))?;
        let bootstrap = self.manifest_path();
        let must_match = |g: &String| {
            (existing_paths.iter().any(|p| glob_matches(g, p))
                || literal_prefix_exists(g, existing_paths))
            .then_some(())
            .ok_or_else(|| ScopeError::UselessGlob(g.clone()))
        };
        self.allow
            .iter()
            .filter(|g| **g != bootstrap)
            .try_for_each(must_match)?;
        self.forbid.iter().try_for_each(must_match)
    }

    /// Non-blocking warnings: more than two extensions signals a
    /// mis-scoped task, but never blocks.
    pub fn warnings(&self) -> Vec<ScopeWarning> {
        (self.extensions.len() > 2)
            .then_some(ScopeWarning::TooManyExtensions)
            .into_iter()
            .collect()
    }

    /// Append an approved extension. `allow` is never rewritten.
    pub fn append_extension(&mut self, extension: ScopeExtension) -> Result<(), ScopeError> {
        validate_extension(&extension)?;
        self.extensions.push(extension);
        Ok(())
    }

    /// Repo-relative POSIX location of this manifest.
    pub fn manifest_path(&self) -> String {
        format!(".swe/scope/{}.toml", self.task)
    }

    /// Repo-relative POSIX location of this manifest's seam file,
    /// when the manifest declares a `uc`.
    pub fn seam_path(&self) -> Option<String> {
        self.uc.as_deref().map(Seam::seam_path)
    }
}

/// True when a glob with at least one wildcard-bearing segment (`*`
/// is the only wildcard `glob_matches` knows) has a non-empty literal
/// prefix — the segments before the first such segment — that an
/// existing path equals or lies under. Exact-path patterns and
/// wildcard-leading patterns get no exception.
fn literal_prefix_exists(pattern: &str, existing_paths: &[&str]) -> bool {
    let mut prefix = String::new();
    let mut saw_wildcard = false;
    for segment in pattern.split('/') {
        if segment.contains('*') {
            saw_wildcard = true;
            break;
        }
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(segment);
    }
    saw_wildcard
        && !prefix.is_empty()
        && existing_paths
            .iter()
            .any(|p| *p == prefix || p.starts_with(&format!("{prefix}/")))
}

fn validate_extension(e: &ScopeExtension) -> Result<(), ScopeError> {
    if e.paths.is_empty() {
        return Err(ScopeError::InvalidExtension(
            "extension paths must not be empty".into(),
        ));
    }
    e.paths.iter().try_for_each(|p| validate_glob(p))?;
    if e.reason.trim().is_empty() || e.approved_by.trim().is_empty() {
        return Err(ScopeError::InvalidExtension(
            "extension reason and approved_by must not be empty".into(),
        ));
    }
    validate_utc(&e.at, "extension at")
}

pub(super) fn is_safe_token(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub(super) fn is_oid(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && is_lower_hex(value, value.len())
}

fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_utc(value: &str, field: &str) -> Result<(), ScopeError> {
    let bad = || ScopeError::invalid(format!("{field} must be RFC 3339 UTC, got {value:?}"));
    let (date, time) = value.split_once('T').ok_or_else(bad)?;
    let mut d = date.split('-');
    let parsed_date = (
        d.next().and_then(parse_fixed_digits::<4>),
        d.next().and_then(parse_fixed_digits::<2>),
        d.next().and_then(parse_fixed_digits::<2>),
    );
    let (Some(year), Some(month), Some(day)) = parsed_date else {
        return Err(bad());
    };
    if d.next().is_some()
        || !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
    {
        return Err(bad());
    }
    let time = time
        .strip_suffix('Z')
        .or_else(|| time.strip_suffix("+00:00"))
        .ok_or_else(bad)?;
    let (hms, frac_ok) = match time.split_once('.') {
        Some((hms, frac)) => (
            hms,
            !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()),
        ),
        None => (time, true),
    };
    if !frac_ok {
        return Err(bad());
    }
    let mut t = hms.split(':');
    let parsed_time = (
        t.next().and_then(parse_fixed_digits::<2>),
        t.next().and_then(parse_fixed_digits::<2>),
        t.next().and_then(parse_fixed_digits::<2>),
    );
    match parsed_time {
        (Some(h), Some(m), Some(s)) if t.next().is_none() && h < 24 && m < 60 && s < 60 => Ok(()),
        _ => Err(bad()),
    }
}

fn parse_fixed_digits<const N: usize>(value: &str) -> Option<u32> {
    (value.len() == N && value.bytes().all(|b| b.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}
