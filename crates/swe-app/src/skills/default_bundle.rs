//! The default skills payload embedded in the binary.
//!
//! The inventory is named explicitly, one entry per default
//! skill file, so the binary packs exactly those files — no
//! other file from the source tree is carried — and a missing
//! payload file fails the build instead of silently shrinking
//! the bundle. The bundle version is this package's version,
//! which the workspace holds equal to the binary's version.

use super::{Bundle, BundleFile};

const DEFAULT_FILES: [(&str, &str); 9] = [
    (
        "aw-swe-catalog/SKILL.md",
        include_str!("../../../../skills/aw-swe-catalog/SKILL.md"),
    ),
    (
        "aw-swe-check/SKILL.md",
        include_str!("../../../../skills/aw-swe-check/SKILL.md"),
    ),
    (
        "aw-swe-check/references/protected-inputs.md",
        include_str!("../../../../skills/aw-swe-check/references/protected-inputs.md"),
    ),
    (
        "aw-swe-cli/SKILL.md",
        include_str!("../../../../skills/aw-swe-cli/SKILL.md"),
    ),
    (
        "aw-swe-plugin/SKILL.md",
        include_str!("../../../../skills/aw-swe-plugin/SKILL.md"),
    ),
    (
        "aw-swe-receipt/SKILL.md",
        include_str!("../../../../skills/aw-swe-receipt/SKILL.md"),
    ),
    (
        "aw-swe-receipt/references/phases.md",
        include_str!("../../../../skills/aw-swe-receipt/references/phases.md"),
    ),
    (
        "aw-swe-scope/SKILL.md",
        include_str!("../../../../skills/aw-swe-scope/SKILL.md"),
    ),
    (
        "aw-swe-skills-distribution/SKILL.md",
        include_str!("../../../../skills/aw-swe-skills-distribution/SKILL.md"),
    ),
];

/// The embedded default bundle at this binary's version.
pub fn bundle() -> Bundle {
    Bundle {
        version: env!("CARGO_PKG_VERSION").to_string(),
        files: DEFAULT_FILES
            .iter()
            .map(|(path, content)| BundleFile {
                path: (*path).to_string(),
                content: content.as_bytes().to_vec(),
            })
            .collect(),
    }
}
