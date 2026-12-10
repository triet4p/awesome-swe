use super::ScopeManifest;
use super::glob::{glob_matches, validate_posix_path};
use super::plan_section_hash;
use std::collections::HashSet;

/// Decision for one scope check: pass, violation, or incomplete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeVerdict {
    Pass,
    Violation,
    Incomplete,
}

impl ScopeVerdict {
    /// Process-style code: 0 pass, 1 violation, 2 incomplete.
    pub fn code(self) -> u8 {
        match self {
            Self::Pass => 0,
            Self::Violation => 1,
            Self::Incomplete => 2,
        }
    }
}

/// Why a required scope check could not complete. Fail-closed: any of
/// these outranks both pass and violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncompleteReason {
    NoScope,
    BadBase,
    Stale,
    InvalidManifest,
    NoSeam,
    InvalidInput,
}

impl IncompleteReason {
    pub fn code(self) -> &'static str {
        match self {
            Self::NoScope => "no-scope",
            Self::BadBase => "bad-base",
            Self::Stale => "stale",
            Self::InvalidManifest => "invalid-manifest",
            Self::NoSeam => "no-seam",
            Self::InvalidInput => "invalid-input",
        }
    }
}

/// One per-path scope finding. Forbidden wins over outside-scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeFinding {
    pub path: String,
    pub kind: FindingKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingKind {
    OutsideScope,
    ForbiddenPath,
}

impl FindingKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::OutsideScope => "outside-scope",
            Self::ForbiddenPath => "forbidden-path",
        }
    }
}

/// Non-blocking scope warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeWarning {
    TooManyExtensions,
}

impl ScopeWarning {
    pub fn code(self) -> &'static str {
        match self {
            Self::TooManyExtensions => "too-many-extensions",
        }
    }
}

/// Outcome of [`evaluate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeOutcome {
    pub verdict: ScopeVerdict,
    pub findings: Vec<ScopeFinding>,
    pub warnings: Vec<ScopeWarning>,
    pub incomplete: Option<IncompleteReason>,
    pub detail: Option<String>,
}

impl ScopeOutcome {
    pub fn code(&self) -> u8 {
        self.verdict.code()
    }
    fn incomplete(reason: IncompleteReason, detail: String, warnings: &[ScopeWarning]) -> Self {
        Self {
            verdict: ScopeVerdict::Incomplete,
            findings: Vec::new(),
            warnings: warnings.to_vec(),
            incomplete: Some(reason),
            detail: Some(detail),
        }
    }
}

/// Snapshot inputs for one scope evaluation, all supplied by the caller.
/// `manifest: None` is no-scope; `resolved_base: None` is bad-base;
/// `current_plan: None` is stale. Changed paths include both rename/copy
/// ends and deleted paths; duplicates are judged once.
pub struct ScopeCheck<'a> {
    pub manifest: Option<&'a ScopeManifest>,
    pub resolved_base: Option<&'a str>,
    pub current_plan: Option<&'a str>,
    pub changed_paths: &'a [&'a str],
    /// True only when a required seam predicate actually ran to completion.
    pub seam_checked: bool,
}

/// Evaluate the scope predicate over caller-supplied snapshot data.
/// Precedence, fail-closed: no-scope, invalid manifest, bad base, stale
/// plan hash, unchecked seam, invalid changed path — all incomplete —
/// then per-path findings (forbidden wins), then pass.
pub fn evaluate(check: ScopeCheck<'_>) -> ScopeOutcome {
    let Some(manifest) = check.manifest else {
        return ScopeOutcome::incomplete(
            IncompleteReason::NoScope,
            "no approved scope manifest".into(),
            &[],
        );
    };
    let warnings = manifest.warnings();
    let inc = |reason, detail: String| ScopeOutcome::incomplete(reason, detail, &warnings);
    if let Err(e) = manifest.validate_structure() {
        return inc(IncompleteReason::InvalidManifest, e.to_string());
    }
    match check.resolved_base {
        Some(base) if base == manifest.base => {}
        Some(base) => {
            return inc(
                IncompleteReason::BadBase,
                format!(
                    "resolved base {base} does not match manifest base {}",
                    manifest.base
                ),
            );
        }
        None => {
            return inc(
                IncompleteReason::BadBase,
                "base did not resolve to a merge-base".into(),
            );
        }
    }
    let Some(plan_text) = check.current_plan else {
        return inc(IncompleteReason::Stale, "plan text unavailable".into());
    };
    match plan_section_hash(plan_text, &manifest.section) {
        Ok(hash) if hash == manifest.plan_hash => {}
        Ok(_) => {
            return inc(
                IncompleteReason::Stale,
                format!("plan section {:?} changed since approval", manifest.section),
            );
        }
        Err(e) => return inc(IncompleteReason::Stale, e.to_string()),
    }
    if manifest.uc.is_some() && !check.seam_checked {
        return inc(
            IncompleteReason::NoSeam,
            "uc requires a checked seam predicate".into(),
        );
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut findings = Vec::new();
    for path in check.changed_paths {
        if let Err(e) = validate_posix_path(path) {
            return inc(IncompleteReason::InvalidInput, e.to_string());
        }
        if !seen.insert(*path) {
            continue;
        }
        let kind = if manifest.forbid.iter().any(|g| glob_matches(g, path)) {
            Some(FindingKind::ForbiddenPath)
        } else if manifest.allow.iter().any(|g| glob_matches(g, path))
            || manifest
                .extensions
                .iter()
                .flat_map(|e| &e.paths)
                .any(|g| glob_matches(g, path))
        {
            None
        } else {
            Some(FindingKind::OutsideScope)
        };
        if let Some(kind) = kind {
            findings.push(ScopeFinding {
                path: (*path).to_string(),
                kind,
            });
        }
    }
    ScopeOutcome {
        verdict: if findings.is_empty() {
            ScopeVerdict::Pass
        } else {
            ScopeVerdict::Violation
        },
        findings,
        warnings,
        incomplete: None,
        detail: None,
    }
}
