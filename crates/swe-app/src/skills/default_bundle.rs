//! The default skills payload embedded in the binary.
//!
//! The inventory is named explicitly, one entry per default
//! skill file, so the binary packs exactly those files — no
//! other file from the source tree is carried — and a missing
//! payload file fails the build instead of silently shrinking
//! the bundle. The bundle version is this package's version,
//! which the workspace holds equal to the binary's version.

use super::{Bundle, BundleFile};

const DEFAULT_FILES: [(&str, &str); 28] = [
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
        "aw-swe-schema/SKILL.md",
        include_str!("../../../../skills/aw-swe-schema/SKILL.md"),
    ),
    (
        "aw-swe-schema/references/audit-report.md",
        include_str!("../../../../skills/aw-swe-schema/references/audit-report.md"),
    ),
    (
        "aw-swe-schema/references/aw-swe-lock.md",
        include_str!("../../../../skills/aw-swe-schema/references/aw-swe-lock.md"),
    ),
    (
        "aw-swe-schema/references/catalog-report.md",
        include_str!("../../../../skills/aw-swe-schema/references/catalog-report.md"),
    ),
    (
        "aw-swe-schema/references/check-report.md",
        include_str!("../../../../skills/aw-swe-schema/references/check-report.md"),
    ),
    (
        "aw-swe-schema/references/doctor-counters.md",
        include_str!("../../../../skills/aw-swe-schema/references/doctor-counters.md"),
    ),
    (
        "aw-swe-schema/references/exceptions.md",
        include_str!("../../../../skills/aw-swe-schema/references/exceptions.md"),
    ),
    (
        "aw-swe-schema/references/gates-manifest.md",
        include_str!("../../../../skills/aw-swe-schema/references/gates-manifest.md"),
    ),
    (
        "aw-swe-schema/references/plugin-context.md",
        include_str!("../../../../skills/aw-swe-schema/references/plugin-context.md"),
    ),
    (
        "aw-swe-schema/references/plugin-manifest.md",
        include_str!("../../../../skills/aw-swe-schema/references/plugin-manifest.md"),
    ),
    (
        "aw-swe-schema/references/plugin-result.md",
        include_str!("../../../../skills/aw-swe-schema/references/plugin-result.md"),
    ),
    (
        "aw-swe-schema/references/policy.md",
        include_str!("../../../../skills/aw-swe-schema/references/policy.md"),
    ),
    (
        "aw-swe-schema/references/receipt-context.md",
        include_str!("../../../../skills/aw-swe-schema/references/receipt-context.md"),
    ),
    (
        "aw-swe-schema/references/receipt.md",
        include_str!("../../../../skills/aw-swe-schema/references/receipt.md"),
    ),
    (
        "aw-swe-schema/references/review-records.md",
        include_str!("../../../../skills/aw-swe-schema/references/review-records.md"),
    ),
    (
        "aw-swe-schema/references/rule-record.md",
        include_str!("../../../../skills/aw-swe-schema/references/rule-record.md"),
    ),
    (
        "aw-swe-schema/references/scope-manifest.md",
        include_str!("../../../../skills/aw-swe-schema/references/scope-manifest.md"),
    ),
    (
        "aw-swe-schema/references/seam.md",
        include_str!("../../../../skills/aw-swe-schema/references/seam.md"),
    ),
    (
        "aw-swe-schema/references/skills-marker.md",
        include_str!("../../../../skills/aw-swe-schema/references/skills-marker.md"),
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
