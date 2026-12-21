//! Classification of Git paths that can change gate inputs.
//!
//! The caller supplies exact POSIX paths from a diff (both ends of
//! rename/copy entries included); this module decides membership from
//! those paths alone, without reading any repository content.

use crate::scope::validate_posix_path;

/// Trees whose whole contents are protected inputs.
const PROTECTED_TREES: &[&str] = &[
    ".github/workflows",
    ".github/actions",
    "rules",
    ".swe/rules",
    ".swe/scope",
    ".swe/plugins",
    "plugins",
];

/// Individual files that are protected inputs.
const PROTECTED_FILES: &[&str] = &[
    ".cargo/config.toml",
    ".cargo/config",
    "Cargo.toml",
    "xtask/Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "rust-toolchain",
    "tools/ruff.lock",
    "tools/ruff-fixture.lock",
    "tools/python-floor.lock",
    "tools/java-floor.lock",
    "tools/cpp-floor.lock",
    "tools/gitleaks.lock",
    "aw-swe.lock",
    "gates.toml",
    ".swe/policy.toml",
    ".swe/baseline.json",
    ".swe/exceptions.toml",
];

/// Whether `path` is a protected input.
///
/// Matching is case-sensitive at `/` segment boundaries. Invalid
/// repo-relative POSIX paths never match, and a protected tree matches
/// only paths strictly below it.
pub fn is_protected_path(path: &str) -> bool {
    if validate_posix_path(path).is_err() {
        return false;
    }
    PROTECTED_FILES.contains(&path)
        || is_crate_manifest(path)
        || PROTECTED_TREES.iter().any(|tree| is_under(path, tree))
}

/// The protected paths among `paths`, sorted and deduplicated.
///
/// Callers pass every endpoint of each diff entry, so a rename/copy is
/// selected when either end is protected; each protected end is then
/// listed once.
pub fn protected_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut selected: Vec<&'a str> = paths
        .into_iter()
        .filter(|path| is_protected_path(path))
        .collect();
    selected.sort_unstable();
    selected.dedup();
    selected
}

fn is_under(path: &str, tree: &str) -> bool {
    path.strip_prefix(tree)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn is_crate_manifest(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("crates/") else {
        return false;
    };
    let Some((segment, file)) = rest.split_once('/') else {
        return false;
    };
    !segment.is_empty() && file == "Cargo.toml"
}

#[cfg(test)]
mod tests {
    use super::{is_protected_path, protected_paths};

    #[test]
    fn protects_every_inventory_path() {
        let protected = [
            ".github/workflows/aw-swe.yml",
            ".github/workflows/release/nested.yml",
            ".github/actions/setup/action.yml",
            ".cargo/config.toml",
            ".cargo/config",
            "Cargo.toml",
            "xtask/Cargo.toml",
            "crates/swe-policy/Cargo.toml",
            "crates/anything-at-all/Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "rust-toolchain",
            "tools/python-floor.lock",
            "tools/java-floor.lock",
            "tools/cpp-floor.lock",
            "tools/gitleaks.lock",
            "tools/ruff.lock",
            "tools/ruff-fixture.lock",
            "aw-swe.lock",
            "gates.toml",
            "rules/SUP-001.toml",
            "rules/nested/deep.toml",
            ".swe/rules/local.toml",
            ".swe/policy.toml",
            ".swe/baseline.json",
            ".swe/scope/task.toml",
            ".swe/exceptions.toml",
            ".swe/plugins/example/plugin.toml",
            "plugins/example/check.py",
            "plugins/.gitkeep",
        ];
        for path in protected {
            assert!(is_protected_path(path), "expected protected: {path}");
        }
    }

    #[test]
    fn protects_paths_that_do_not_exist_at_base() {
        // Membership depends only on the path, so a protected file that
        // first appears at the head is classified exactly like one that
        // already existed at the base.
        for path in [
            ".github/workflows/brand-new.yml",
            ".swe/plugins/brand-new/checks.py",
            "plugins/brand-new/check.py",
            "crates/brand-new/Cargo.toml",
            ".swe/scope/brand-new.toml",
        ] {
            assert!(is_protected_path(path), "expected protected: {path}");
        }
    }

    #[test]
    fn rejects_near_miss_paths() {
        let unprotected = [
            "docs/workflows/aw-swe.yml",
            ".swe/exceptions.toml.bak",
            "plugins-extra/check.py",
            ".github/workflows-extra/aw-swe.yml",
            ".github/dependabot.yml",
            "xgithub/workflows/aw-swe.yml",
            "github/workflows/aw-swe.yml",
            "Cargo.toml.bak",
            "sub/Cargo.toml",
            "xtask/sub/Cargo.toml",
            "tools/cpp-floor.lock.bak",
            "tools/python-floor.lock.bak",
            "tools/python-floor.loc",
            "tools/xpython-floor.lock",
            "tools/python-floor.lock/extra",
            "tools/gitleaks.lock.bak",
            "tools/gitleaks2.lock",
            "tools/xgitleaks.lock",
            "tools/gitleaks.lock/extra",
            "tools/gitleaks-fixture.lock",
            "crates/Cargo.toml",
            "crates/swe-policy/sub/Cargo.toml",
            "cratesx/swe-policy/Cargo.toml",
            "other/Cargo.lock",
            "tools/other.lock",
            "tools/ruff.lock.bak",
            "tools/ruff-fixture.lock.bak",
            "rust-toolchain.toml.bak",
            ".swe/policy.toml.bak",
            ".swe/policy.toml/extra",
            ".swe/baseline.json.bak",
            ".swe/exceptions2.toml",
            ".swe/scope2/task.toml",
            ".swe/rules2/local.toml",
            ".swe/plugins2/check.py",
            "rules2/SUP-001.toml",
            "my-rules/SUP-001.toml",
            "plugins2/check.py",
            "my-plugins/check.py",
            ".cargo/config.toml.bak",
            ".cargo/other.toml",
            "src/pinned.rs",
            "README.md",
        ];
        for path in unprotected {
            assert!(!is_protected_path(path), "expected unprotected: {path}");
        }
    }

    #[test]
    fn matching_is_case_sensitive() {
        for path in [
            "cargo.toml",
            "CARGO.LOCK",
            "Cargo.Toml",
            "Rules/SUP-001.toml",
            "RULES/SUP-001.toml",
            "Tools/python-floor.lock",
            ".Github/workflows/aw-swe.yml",
            ".github/Workflows/aw-swe.yml",
            ".SWE/policy.toml",
            "Crates/swe-policy/Cargo.toml",
            "crates/swe-policy/cargo.toml",
            "PLUGINS/check.py",
        ] {
            assert!(!is_protected_path(path), "expected unprotected: {path}");
        }
    }

    #[test]
    fn trees_require_a_path_below_them_and_paths_must_be_valid() {
        for path in [
            "",
            "rules",
            "rules/",
            "plugins",
            ".github/workflows",
            ".swe/scope",
            "/Cargo.toml",
            "./Cargo.toml",
            "crates//Cargo.toml",
            "crates/../Cargo.toml",
            "rules//SUP-001.toml",
            "rules/./SUP-001.toml",
        ] {
            assert!(!is_protected_path(path), "expected unprotected: {path:?}");
        }
    }

    #[test]
    fn scanner_pin_path_drift_is_selected_at_either_endpoint() {
        // Pin renamed away: the old endpoint still counts.
        assert_eq!(
            protected_paths(["tools/gitleaks.lock", "tools/scanner.lock"]),
            ["tools/gitleaks.lock"]
        );
        // Pin renamed into place: the new endpoint counts.
        assert_eq!(
            protected_paths(["tools/scanner.lock", "tools/gitleaks.lock"]),
            ["tools/gitleaks.lock"]
        );
        // A sibling pin name never matches by resemblance.
        assert!(
            protected_paths(["tools/gitleaks-fixture.lock", "tools/gitleaks2.lock"]).is_empty()
        );
        assert!(!is_protected_path("Tools/gitleaks.lock"));
    }

    #[test]
    fn selects_either_protected_endpoint_of_a_rename_or_copy() {
        // Protected old end, unprotected new end.
        assert_eq!(
            protected_paths(["rules/old.toml", "src/new.toml"]),
            ["rules/old.toml"]
        );
        // Unprotected old end, protected new end.
        assert_eq!(
            protected_paths(["src/old.toml", "Cargo.lock"]),
            ["Cargo.lock"]
        );
        // Both ends protected: both are listed.
        assert_eq!(
            protected_paths(["plugins/old/check.py", "plugins/new/check.py"]),
            ["plugins/new/check.py", "plugins/old/check.py"]
        );
        // Neither end protected.
        assert!(protected_paths(["src/old.rs", "src/new.rs"]).is_empty());
    }

    #[test]
    fn selection_is_sorted_and_deduplicated() {
        let selected = protected_paths([
            "rules/SUP-001.toml",
            "src/main.rs",
            "Cargo.lock",
            "rules/SUP-001.toml",
            ".swe/policy.toml",
            "Cargo.lock",
            ".swe/policy.toml",
        ]);
        assert_eq!(
            selected,
            [".swe/policy.toml", "Cargo.lock", "rules/SUP-001.toml"]
        );
    }
}
