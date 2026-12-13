//! Trusted seam leg for an approved scope manifest that declares a
//! use case (`uc`).
//!
//! Authority comes only from the approved snapshot: the seam for
//! `uc` is read at the caller-supplied approved scope commit, never
//! from the candidate head or the worktree, and the approved commit
//! must differ from the candidate head. A `uc` with no seam in that
//! snapshot is incomplete (`no-seam`); a seam that cannot be read,
//! has the wrong shape or slug, or comes from the candidate itself
//! is likewise incomplete, never a silent pass. With no `uc` there
//! is no seam leg at all.
//!
//! The predicate runs over the caller's already-collected changed
//! paths (both ends of rename/copy entries), so the seam and the
//! scope check share one diff. `exclude` removes a path from the
//! seam check only; the scope check still judges it.
//!
//! Widening is judged against the seam recorded at the manifest
//! base: adding an `allow` glob, removing a `deny` glob, or adding
//! an `exclude` glob opens the path set. Each opening takes effect
//! only when an approved extension covers that opening's paths
//! with its own `paths` (its `reason`/`approved_by` are validated
//! at parse), recorded by a `seam-widened` counter row; uncovered
//! openings are denied while approved tightening still applies.
//! Tightening needs no reason. A first seam with no baseline is
//! an initial grant, not widening.

use std::path::Path;

use swe_check::seam::{SeamBinding, SeamFinding, SeamFindingKind, check_seam};
use swe_model::seam::Seam;
use swe_policy::scope::{ScopeExtension, ScopeManifest, glob_matches, parse_seam_for_uc};

use crate::scope::show_bytes;

/// Rule identifier stamped on seam findings and counters. The
/// catalog binding in the registry is wired separately; until it
/// resolves through the catalog this leg stamps the hard rule id
/// and severity directly.
pub(crate) const SEAM_RULE_ID: &str = "SCP-004";
pub(crate) const SEAM_SEVERITY: &str = "error";
pub(crate) const SEAM_COUNTER_VERSION: &str = "1";
/// Rule identifier of the counter row recording a granted seam
/// widening. Counters are the machine-readable report channel, so
/// widening evidence travels there, not only in warnings.
pub(crate) const SEAM_WIDENED_COUNTER_ID: &str = "seam-widened";

/// Outcome of the trusted seam leg over one changed-path set.
pub(crate) enum SeamOutcome {
    /// The manifest declares no `uc`: no seam leg applies.
    NotApplicable,
    /// The predicate ran over the effective trusted seam.
    Ran {
        findings: Vec<SeamFinding>,
        /// True only for an approved widening granted by a reasoned
        /// extension in the approved manifest.
        widened: bool,
    },
    /// The seam leg could not complete; the caller records a
    /// required incomplete run with this stable code.
    Incomplete { code: &'static str, detail: String },
}

/// Evaluate the seam named by `manifest.uc` for `changed_paths`.
/// `scope_oid` is the approved scope commit and `head_oid` the
/// candidate head, both already resolved by the caller; the seam
/// is read at `scope_oid` only.
pub(crate) fn evaluate_seam_leg(
    root: &Path,
    scope_oid: &str,
    head_oid: &str,
    manifest: &ScopeManifest,
    changed_paths: &[String],
) -> SeamOutcome {
    let Some(uc) = manifest.uc.as_deref() else {
        return SeamOutcome::NotApplicable;
    };
    let seam_path = Seam::seam_path(uc);
    if scope_oid == head_oid {
        return SeamOutcome::Incomplete {
            code: "seam-same-ref",
            detail: format!(
                "approved seam ref {scope_oid} is the candidate head; \
                 seam authority must come from a snapshot independent \
                 of the candidate ({seam_path})"
            ),
        };
    }
    let approved = match read_seam(root, scope_oid, uc) {
        None => {
            return SeamOutcome::Incomplete {
                code: "no-seam",
                detail: format!(
                    "uc {uc:?} requires a seam at {seam_path} in the \
                     approved scope ref, but none is present"
                ),
            };
        }
        Some(Err(detail)) => {
            return SeamOutcome::Incomplete {
                code: "invalid-seam",
                detail,
            };
        }
        Some(Ok(seam)) => seam,
    };
    let baseline = match read_seam(root, &manifest.base, uc) {
        None => None,
        Some(Err(detail)) => {
            return SeamOutcome::Incomplete {
                code: "invalid-seam",
                detail: format!("baseline seam at manifest base: {detail}"),
            };
        }
        Some(Ok(seam)) => Some(seam),
    };
    let (effective, widened) = match &baseline {
        None => (approved, false),
        Some(baseline) if widens(&approved, baseline) => {
            deny_unauthorized_widening(&approved, baseline, &manifest.extensions)
        }
        Some(_) => (approved, false),
    };
    let binding = SeamBinding {
        rule_id: SEAM_RULE_ID,
        severity: SEAM_SEVERITY,
    };
    let findings = check_seam(
        changed_paths,
        &effective.allow,
        &effective.deny,
        &effective.exclude,
        &binding,
    );
    SeamOutcome::Ran { findings, widened }
}

/// The approved seam with unauthorized widening openings denied
/// against the baseline, keeping every approved tightening: a new
/// `allow`/`exclude` glob is dropped and a removed baseline `deny`
/// glob is restored, unless a reasoned extension covers that
/// opening (see [`extension_authorizes`]). Returns the effective
/// seam and whether any opening was granted.
fn deny_unauthorized_widening(
    approved: &Seam,
    baseline: &Seam,
    extensions: &[ScopeExtension],
) -> (Seam, bool) {
    let authorized = |g: &str| extension_authorizes(extensions, g);
    let mut effective = approved.clone();
    effective
        .allow
        .retain(|g| baseline.allow.iter().any(|b| glob_covers(b, g)) || authorized(g));
    effective
        .exclude
        .retain(|g| baseline.exclude.iter().any(|b| glob_covers(b, g)) || authorized(g));
    for denied in &baseline.deny {
        if !approved.deny.iter().any(|a| glob_covers(a, denied)) && !authorized(denied) {
            effective.deny.push(denied.clone());
        }
    }
    let granted = approved
        .allow
        .iter()
        .any(|g| !baseline.allow.iter().any(|b| glob_covers(b, g)) && authorized(g))
        || approved
            .exclude
            .iter()
            .any(|g| !baseline.exclude.iter().any(|b| glob_covers(b, g)) && authorized(g))
        || baseline
            .deny
            .iter()
            .any(|d| !approved.deny.iter().any(|a| glob_covers(a, d)) && authorized(d));
    (effective, granted)
}

/// Whether a reasoned extension covers `glob`: an extension path
/// covers it syntactically (see [`glob_covers`]), or `glob` is a
/// concrete path the extension pattern matches. The comparison
/// stays conservative for wildcard globs.
fn extension_authorizes(extensions: &[ScopeExtension], glob: &str) -> bool {
    extensions.iter().any(|e| {
        !e.reason.trim().is_empty()
            && e.paths
                .iter()
                .any(|p| glob_covers(p, glob) || (!glob.contains('*') && glob_matches(p, glob)))
    })
}

/// Whether `approved` opens the path set relative to `baseline` at
/// the pattern level: an `allow` glob not covered by any baseline
/// `allow` glob, a baseline `deny` glob no longer covered by any
/// approved `deny` glob, or an `exclude` glob not covered by any
/// baseline `exclude` glob. Removing `allow`/`exclude` globs or
/// adding `deny` globs is tightening, never widening.
fn widens(approved: &Seam, baseline: &Seam) -> bool {
    approved
        .allow
        .iter()
        .any(|g| !baseline.allow.iter().any(|b| glob_covers(b, g)))
        || baseline
            .deny
            .iter()
            .any(|d| !approved.deny.iter().any(|a| glob_covers(a, d)))
        || approved
            .exclude
            .iter()
            .any(|g| !baseline.exclude.iter().any(|b| glob_covers(b, g)))
}

/// Syntactic coverage between two globs: `coverer` covers
/// `covered` when they are equal, when `coverer` is `**`, or when
/// `coverer` is a `dir/**` glob and `covered` names a path or glob
/// below `dir/`. Partial-segment wildcards never cover, so the
/// comparison stays conservative (it may over-report widening for
/// exotic overlaps, never under-report a plain opening).
fn glob_covers(coverer: &str, covered: &str) -> bool {
    if coverer == covered || coverer == "**" {
        return true;
    }
    match coverer.strip_suffix("/**") {
        Some(prefix) => covered.starts_with(&format!("{prefix}/")),
        None => false,
    }
}

/// Read and validate the seam for `uc` at one commit. `None` means
/// no seam file is present there; `Some(Err)` means a present seam
/// is unreadable, malformed, or belongs to another `uc`.
fn read_seam(root: &Path, commit: &str, uc: &str) -> Option<Result<Seam, String>> {
    let seam_path = Seam::seam_path(uc);
    let bytes = show_bytes(root, commit, &seam_path)?;
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            return Some(Err(format!(
                "approved seam {seam_path} at {commit} is not UTF-8"
            )));
        }
    };
    Some(
        parse_seam_for_uc(&text, uc)
            .map_err(|e| format!("approved seam {seam_path} at {commit} is invalid: {e}")),
    )
}

#[cfg(test)]
mod tests;
