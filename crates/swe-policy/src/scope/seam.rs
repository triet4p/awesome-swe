use super::ScopeError;
use super::glob::validate_glob;
use super::manifest::{is_oid, is_safe_token};
use swe_model::seam::Seam;

/// Parse seam TOML text and validate its structure. No repository
/// access: every check is over the supplied text alone.
pub fn parse_seam(text: &str) -> Result<Seam, ScopeError> {
    let seam: Seam = toml::from_str(text).map_err(|e| ScopeError::InvalidSeam(e.to_string()))?;
    validate_seam(&seam)?;
    Ok(seam)
}

/// Parse seam TOML text and require it to belong to `uc` (the slug
/// from the approved scope manifest, which also determines the seam
/// file name). A seam for any other use case is rejected, never
/// silently applied.
pub fn parse_seam_for_uc(text: &str, uc: &str) -> Result<Seam, ScopeError> {
    let seam = parse_seam(text)?;
    validate_seam_for_uc(&seam, uc)?;
    Ok(seam)
}

/// Serialize as deterministic TOML with LF line endings, after the
/// same structural validation [`parse_seam`] applies.
pub fn seam_to_toml_string(seam: &Seam) -> Result<String, ScopeError> {
    validate_seam(seam)?;
    let text = toml::to_string_pretty(seam).map_err(|e| ScopeError::InvalidSeam(e.to_string()))?;
    Ok(text.replace("\r\n", "\n"))
}

/// Structural validation needing no repository snapshot: a safe
/// `uc` slug, a non-empty `allow`, and every `allow`/`deny`/
/// `exclude` entry a valid portable glob under the same rules as
/// scope (traversal, absolute paths, and malformed `**` rejected).
/// `derived_from`, when present, must name full commit OIDs;
/// missing provenance is fine — hand-approved seams have none.
pub fn validate_seam(seam: &Seam) -> Result<(), ScopeError> {
    if !is_safe_token(&seam.uc) {
        return Err(ScopeError::InvalidSeam(format!(
            "invalid uc slug: {:?}",
            seam.uc
        )));
    }
    if seam.allow.is_empty() {
        return Err(ScopeError::InvalidSeam("allow must not be empty".into()));
    }
    seam.allow.iter().try_for_each(|g| validate_glob(g))?;
    seam.deny.iter().try_for_each(|g| validate_glob(g))?;
    seam.exclude.iter().try_for_each(|g| validate_glob(g))?;
    if let Some(derived) = &seam.derived_from {
        for (field, oid) in [("base", &derived.base), ("head", &derived.head)] {
            if !is_oid(oid) {
                return Err(ScopeError::InvalidSeam(format!(
                    "derived_from {field} is not a full commit OID: {oid:?}"
                )));
            }
        }
    }
    Ok(())
}

/// Structural validation plus ownership: the seam's `uc` must be
/// exactly the expected slug. The expected slug is itself required
/// to be a safe token, since it becomes part of the seam path.
pub fn validate_seam_for_uc(seam: &Seam, uc: &str) -> Result<(), ScopeError> {
    validate_seam(seam)?;
    if !is_safe_token(uc) {
        return Err(ScopeError::InvalidSeam(format!("invalid uc slug: {uc:?}")));
    }
    if seam.uc != uc {
        return Err(ScopeError::InvalidSeam(format!(
            "seam uc {:?} does not match expected uc {uc:?}",
            seam.uc
        )));
    }
    Ok(())
}
