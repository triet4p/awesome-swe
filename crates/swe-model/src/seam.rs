//! Use-case seam data: the narrower path contract for one `uc`.
//!
//! A [`Seam`] only ever narrows the approved scope of the manifest
//! that names its `uc`: `deny` wins over `allow`, and `exclude` only
//! removes paths from the seam check (never from the scope check).
//! This module is pure data. Slug, path, and glob validation live in
//! the policy layer, and whether a seam is *approved* is decided by
//! where it was read from — never by a field inside it.

use serde::{Deserialize, Serialize};

/// Provenance recorded when a seam was derived from a reference diff.
///
/// Derivation produces a draft only. `derived_from` is evidence of
/// where the proposal came from; it grants no authority, and its
/// presence never substitutes for approval of the seam itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DerivedFrom {
    /// Resolved base endpoint of the reference range, as a full
    /// commit OID.
    pub base: String,
    /// Resolved head endpoint of the reference range, as a full
    /// commit OID.
    pub head: String,
}

/// The approved seam for one use case, stored under
/// `.swe/seams/<uc>.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seam {
    /// Use-case slug this seam belongs to. Must match the `uc` of
    /// the approved scope manifest and the seam file name.
    pub uc: String,
    /// Glob patterns (same portable rules as scope) a change may
    /// touch under this seam. Must not be empty.
    pub allow: Vec<String>,
    /// Glob patterns that always block, even when `allow` matches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny: Vec<String>,
    /// Glob patterns removed from the seam check before `deny` and
    /// `allow` are consulted. Exclusion is explicit per pattern:
    /// nothing is ever inferred to be generated or excluded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// Derivation provenance, present only when this seam was
    /// derived from a reference diff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_from: Option<DerivedFrom>,
}

impl Seam {
    /// Repo-relative POSIX location of the seam file for `uc`.
    pub fn seam_path(uc: &str) -> String {
        format!(".swe/seams/{uc}.toml")
    }

    /// Repo-relative POSIX location of this seam file.
    pub fn path(&self) -> String {
        Self::seam_path(&self.uc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seam() -> Seam {
        Seam {
            uc: "add-parser-variant".into(),
            allow: vec!["src/parser/**".into()],
            deny: vec!["src/parser/generated/**".into()],
            exclude: vec!["src/parser/gen-files/**".into()],
            derived_from: Some(DerivedFrom {
                base: "a".repeat(40),
                head: "b".repeat(40),
            }),
        }
    }

    #[test]
    fn seam_path_is_the_canonical_location() {
        assert_eq!(
            Seam::seam_path("add-parser-variant"),
            ".swe/seams/add-parser-variant.toml"
        );
        assert_eq!(seam().path(), ".swe/seams/add-parser-variant.toml");
    }

    #[test]
    fn round_trip_preserves_provenance() {
        let seam = seam();
        let text = serde_json::to_string(&seam).expect("serialize");
        let parsed: Seam = serde_json::from_str(&text).expect("parse");
        assert_eq!(parsed, seam);
        let derived = parsed.derived_from.expect("derived_from kept");
        assert_eq!(derived.base, "a".repeat(40));
        assert_eq!(derived.head, "b".repeat(40));
    }

    #[test]
    fn minimal_seam_defaults_absent_lists_and_provenance() {
        let parsed: Seam =
            serde_json::from_str(r#"{"uc":"do-thing","allow":["src/**"]}"#).expect("parse");
        assert!(parsed.deny.is_empty());
        assert!(parsed.exclude.is_empty());
        assert_eq!(parsed.derived_from, None);
        let text = serde_json::to_string(&parsed).expect("serialize");
        assert!(!text.contains("deny"));
        assert!(!text.contains("exclude"));
        assert!(!text.contains("derived_from"));
    }
}
