//! The default skills payload embedded in the binary.
//!
//! The inventory is named explicitly, one entry per default
//! skill file, so the binary packs exactly those files — no
//! other file from the source tree is carried — and a missing
//! payload file fails the build instead of silently shrinking
//! the bundle. The bundle version is this package's version,
//! which the workspace holds equal to the binary's version.

use super::{Bundle, BundleFile};

const DEFAULT_FILES: [(&str, &str); 6] = [
    ("DEP-006.md", include_str!("../../../../skills/DEP-006.md")),
    ("DEP-007.md", include_str!("../../../../skills/DEP-007.md")),
    ("DOC-002.md", include_str!("../../../../skills/DOC-002.md")),
    ("DOC-004.md", include_str!("../../../../skills/DOC-004.md")),
    ("TST-003.md", include_str!("../../../../skills/TST-003.md")),
    ("TST-005.md", include_str!("../../../../skills/TST-005.md")),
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
