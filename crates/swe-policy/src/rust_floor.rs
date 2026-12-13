//! Rust floor declaration bound from base policy data.
//!
//! The caller supplies trusted-side texts only: the
//! `[rust_floor]` subsection of `.swe/policy.toml` at the base
//! commit declares the floor. This module reads no repository
//! content, spawns nothing, and never sees head-side values:
//! a head-only policy can neither enable the floor nor relax a
//! binding made here. Callers load both [`POLICY_PATH`] and
//! [`TOOLCHAIN_PATH`] from the base snapshot through the
//! protected-inputs loader; both paths are protected inputs
//! (see [`crate::protected_inputs`]), so a diff cannot widen
//! its own declaration.
//!
//! Declaration shape (absent subsection = floor disabled;
//! present-but-invalid = the required check is incomplete):
//!
//! ```toml
//! [rust_floor]
//! graph_roots = ["crates/example/src"]
//! workflow = ".github/workflows/fixture-stage.yml"
//! job = "test"
//! step = "cargo-test"
//! features = ["serde"]
//! target = "x86_64-unknown-linux-gnu"
//!
//! [rust_floor.stage]
//! id = "unit"
//! ```
//!
//! `graph_roots` are exact repo-relative roots of the declared
//! Rust module graph (no globs). `features` must be declared
//! explicitly — an empty list opts into Cargo's default feature
//! set — and `target` is the optional rustc target triple of
//! the profile; the two are independent axes and neither is
//! inferred from the other or from `.rs` files in a diff.
//! `[rust_floor.stage]` names the single stage the CI mapping
//! (job/step in the declared workflow) must bind. Unknown or
//! duplicate keys are rejected, so a typo cannot silently
//! widen a binding.
//!
//! There is no second pin here: the toolchain stays the
//! trusted `rust-toolchain.toml`, read at the base by the
//! caller and resolved/probed by the adapter layer. This
//! module declares no toolchain version, component, or lock.

use std::collections::BTreeSet;
use std::fmt;

use crate::protected_inputs::is_protected_path;
use crate::scope::validate_posix_path;
use serde::Deserialize;

/// Policy file whose `[rust_floor]` subsection binds the floor.
pub const POLICY_PATH: &str = ".swe/policy.toml";

/// Trusted toolchain pin the floor runs under. The caller reads
/// this path at the base; no version is declared here.
pub const TOOLCHAIN_PATH: &str = "rust-toolchain.toml";

/// Directory every declared workflow path must lie under.
const WORKFLOWS_DIR: &str = ".github/workflows/";

/// One declared Rust floor, validated from base policy data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustFloor {
    /// Exact repo-relative roots indexing the Rust module graph.
    pub graph_roots: Vec<String>,
    /// Repo-relative workflow path under `.github/workflows/`.
    pub workflow: String,
    /// Workflow job id holding the stage step.
    pub job: String,
    /// Step id the stage must bind.
    pub step: String,
    /// Declared Cargo feature set, in declaration order; empty
    /// means Cargo's default features for the profile.
    pub features: Vec<String>,
    /// Declared rustc target triple, when the profile pins one.
    pub target: Option<String>,
    /// The single declared stage.
    pub stage: RustFloorStage,
}

impl RustFloor {
    /// Validate every declaration rule against this value.
    /// Shared by parsing and by callers that hand-assemble a
    /// floor, so neither path can bypass the rules.
    pub fn validate(&self) -> Result<(), RustFloorError> {
        validate_floor(self)
    }
}

/// The one stage a floor declaration may name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustFloorStage {
    /// Stage identifier, bound by the declared job/step mapping.
    pub id: String,
}

/// Why a declaration was rejected (required incomplete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RustFloorError {
    /// The `[rust_floor]` declaration is malformed or invalid.
    InvalidDeclaration(String),
}

impl fmt::Display for RustFloorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDeclaration(message) => write!(f, "invalid [rust_floor]: {message}"),
        }
    }
}

impl std::error::Error for RustFloorError {}

fn invalid_declaration(message: impl Into<String>) -> RustFloorError {
    RustFloorError::InvalidDeclaration(message.into())
}

/// Raw policy file: only the floor subsection is read. Other
/// top-level keys (including `[python_floor]`) belong to the
/// wider policy format and are ignored; inside the subsection
/// every key is checked strictly.
#[derive(Debug, Deserialize)]
struct PolicyFile {
    rust_floor: Option<RustFloorRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RustFloorRaw {
    graph_roots: Vec<String>,
    workflow: String,
    job: String,
    step: String,
    features: Vec<String>,
    #[serde(default)]
    target: Option<String>,
    stage: StageRaw,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageRaw {
    id: String,
}

/// Parse and validate the `[rust_floor]` subsection of a policy
/// file text taken from the base snapshot. `Ok(None)` means the
/// policy declares no subsection and the floor stays disabled:
/// absence of the trusted opt-in is not an error. Duplicate
/// keys, unknown keys, missing fields, glob roots, and any
/// other shape violation in a present subsection are errors.
pub fn parse_policy(text: &str) -> Result<Option<RustFloor>, RustFloorError> {
    let file: PolicyFile =
        toml::from_str(text).map_err(|err| invalid_declaration(err.to_string()))?;
    file.rust_floor
        .map(|raw| {
            let floor = RustFloor {
                graph_roots: raw.graph_roots,
                workflow: raw.workflow,
                job: raw.job,
                step: raw.step,
                features: raw.features,
                target: raw.target,
                stage: RustFloorStage { id: raw.stage.id },
            };
            validate_floor(&floor)?;
            Ok(floor)
        })
        .transpose()
}

/// Validate every declaration rule against a typed floor value.
fn validate_floor(floor: &RustFloor) -> Result<(), RustFloorError> {
    let bad = |message: String| Err(invalid_declaration(message));
    if floor.graph_roots.is_empty() {
        return bad("graph_roots must declare at least one root".to_string());
    }
    let mut seen_roots: BTreeSet<&str> = BTreeSet::new();
    for root in &floor.graph_roots {
        if !is_exact_path(root) {
            return bad(format!("graph root {root:?} is not one exact path"));
        }
        if !seen_roots.insert(root.as_str()) {
            return bad(format!("duplicate graph root {root:?}"));
        }
    }
    if !is_exact_path(&floor.workflow)
        || !is_workflow_path(&floor.workflow)
        || !is_protected_path(&floor.workflow)
    {
        return bad(format!("bad workflow path {:?}", floor.workflow));
    }
    if !is_mapping_id(&floor.job) {
        return bad(format!("job {:?} is not a clean id", floor.job));
    }
    if !is_mapping_id(&floor.step) {
        return bad(format!("step {:?} is not a clean id", floor.step));
    }
    if !is_mapping_id(&floor.stage.id) {
        return bad(format!("stage id {:?} is not a clean id", floor.stage.id));
    }
    let mut seen_features: BTreeSet<&str> = BTreeSet::new();
    for feature in &floor.features {
        if !is_feature_name(feature) {
            return bad(format!("feature {feature:?} is not a valid name"));
        }
        if !seen_features.insert(feature.as_str()) {
            return bad(format!("duplicate feature {feature:?}"));
        }
    }
    if let Some(target) = &floor.target {
        if !is_target_triple(target) {
            return bad(format!("target {target:?} is not a target triple"));
        }
    }
    Ok(())
}

fn is_workflow_path(path: &str) -> bool {
    path.strip_prefix(WORKFLOWS_DIR).is_some_and(|rest| {
        !rest.is_empty()
            && !rest.ends_with('/')
            && (path.ends_with(".yml") || path.ends_with(".yaml"))
    })
}

/// An exact repo-relative POSIX path: no glob characters, no
/// leading `:` selector form, no traversal or absolute form.
fn is_exact_path(path: &str) -> bool {
    validate_posix_path(path).is_ok() && !path.contains(['*', '?', '[']) && !path.starts_with(':')
}

fn is_clean_token(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

/// A job, step, or stage reference: one clean token with no
/// whitespace anywhere, so it cannot smuggle a second word
/// into the mapping.
fn is_mapping_id(value: &str) -> bool {
    is_clean_token(value) && !value.chars().any(char::is_whitespace)
}

/// A Cargo feature name: ASCII alphanumerics, `-`, and `_`,
/// starting with an alphanumeric or `_`.
fn is_feature_name(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A rustc target triple token such as
/// `x86_64-unknown-linux-gnu`: ASCII alphanumerics plus `-`,
/// `_`, and `.`, containing at least one `-` joining non-empty
/// vendor/OS parts, and free of whitespace or controls.
fn is_target_triple(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with(['-', '.'])
        && !value.ends_with(['-', '.'])
        && !value.contains("..")
        && value.contains('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

#[cfg(test)]
mod tests {
    use super::{POLICY_PATH, RustFloor, TOOLCHAIN_PATH, is_protected_path, parse_policy};

    const POLICY: &str = "\
enabled = true

[rust_floor]
graph_roots = [\"crates/example/src\"]
workflow = \".github/workflows/fixture-stage.yml\"
job = \"test\"
step = \"cargo-test\"
features = [\"serde\"]
target = \"x86_64-unknown-linux-gnu\"

[rust_floor.stage]
id = \"unit\"
";

    const PYTHON_POLICY: &str = "\
[python_floor]
import_root = \"src\"
type_root = \"typed\"
workflow = \".github/workflows/fixture-stage.yml\"
job = \"test\"
step = \"pytest\"

[python_floor.stage]
id = \"unit\"
paths = [\"tests/test_stage.txt\"]
";

    fn floor() -> RustFloor {
        parse_policy(POLICY).expect("parses").expect("enabled")
    }

    #[test]
    fn parses_the_declared_floor_shape() {
        let parsed = floor();
        assert_eq!(parsed.graph_roots, ["crates/example/src"]);
        assert_eq!(parsed.workflow, ".github/workflows/fixture-stage.yml");
        assert_eq!(parsed.job, "test");
        assert_eq!(parsed.step, "cargo-test");
        assert_eq!(parsed.features, ["serde"]);
        assert_eq!(parsed.target.as_deref(), Some("x86_64-unknown-linux-gnu"));
        assert_eq!(parsed.stage.id, "unit");
    }

    #[test]
    fn profile_axes_are_independent_opt_ins() {
        // No target line: the profile follows the host triple,
        // and an explicitly empty feature list is the declared
        // default-feature set — both differ from an absent floor.
        let text = POLICY
            .replace("target = \"x86_64-unknown-linux-gnu\"\n", "")
            .replace("features = [\"serde\"]", "features = []");
        let parsed = parse_policy(&text).expect("parses").expect("enabled");
        assert_eq!(parsed.target, None);
        assert!(parsed.features.is_empty());
    }

    #[test]
    fn absent_subsection_leaves_the_floor_disabled() {
        assert_eq!(parse_policy("enabled = true\n").unwrap(), None);
        assert_eq!(parse_policy("").unwrap(), None);
        assert_eq!(parse_policy(PYTHON_POLICY).unwrap(), None);
    }

    #[test]
    fn valid_policy_coexists_with_python_floor() {
        let combined = format!("{POLICY}\n{PYTHON_POLICY}");
        let parsed = parse_policy(&combined)
            .expect("rust parses")
            .expect("enabled");
        assert_eq!(parsed.stage.id, "unit");
        let python = crate::python_floor::parse_policy(&combined)
            .expect("python parses")
            .expect("enabled");
        assert_eq!(python.stage.id, "unit");
    }

    #[test]
    fn binding_paths_are_protected_inputs() {
        // The loader reads these from the base snapshot; both
        // must stay protected so a diff cannot move its binding.
        assert!(is_protected_path(POLICY_PATH));
        assert!(is_protected_path(TOOLCHAIN_PATH));
        assert!(is_protected_path(&floor().workflow));
    }

    #[test]
    fn invalid_declaration_is_not_absent_opt_in() {
        for text in ["[rust_floor]\n", "rust_floor = \"on\"\n", "[rust_floor\n"] {
            assert!(parse_policy(text).is_err(), "{text:?} must be rejected");
        }
    }

    #[test]
    fn rejects_bad_graph_roots() {
        for roots in [
            "[]",
            "[\"crates/example/src\", \"crates/example/src\"]",
            "[\"crates/*/src\"]",
            "[\"crates/example/?.rs\"]",
            "[\"/abs/src\"]",
            "[\"../src\"]",
            "[\"\"]",
            "[\":crates/example/src\"]",
        ] {
            let text = POLICY.replace("[\"crates/example/src\"]", roots);
            assert!(
                parse_policy(&text).is_err(),
                "roots {roots} must be rejected"
            );
        }
    }

    #[test]
    fn rejects_bad_workflow_and_mapping_ids() {
        for workflow in [
            "\".github/not-workflows/stage.yml\"",
            "\"workflows/stage.yml\"",
            "\".github/workflows/\"",
            "\".github/workflows/stage.txt\"",
            "\".github/workflows/*.yml\"",
            "\"/abs/stage.yml\"",
            "\"src/stage.yml\"",
        ] {
            let text = POLICY.replace("\".github/workflows/fixture-stage.yml\"", workflow);
            assert!(parse_policy(&text).is_err(), "workflow {workflow} rejected");
        }
        for (key, good, bad) in [
            ("job", "\"test\"", "\"\""),
            ("job", "\"test\"", "\" test\""),
            ("step", "\"cargo-test\"", "\"cargo test\""),
            ("step", "\"cargo-test\"", "\"cargo-test \""),
            ("id", "\"unit\"", "\"\""),
            ("id", "\"unit\"", "\"my stage\""),
        ] {
            let text = POLICY.replace(&format!("{key} = {good}"), &format!("{key} = {bad}"));
            assert!(parse_policy(&text).is_err(), "{key} = {bad} rejected");
        }
    }

    #[test]
    fn rejects_bad_feature_and_target_profile() {
        for features in [
            "[\"*\"]",
            "[\"\"]",
            "[\"my feature\"]",
            "[\"foo/bar\"]",
            "[\"-leading\"]",
            "[\"serde\", \"serde\"]",
            "\"serde\"",
        ] {
            let text = POLICY.replace("[\"serde\"]", features);
            assert!(
                parse_policy(&text).is_err(),
                "features {features} must be rejected"
            );
        }
        for target in [
            "\"\"",
            "\"has space\"",
            "\"nodash\"",
            "\"/abs-triple\"",
            "\"-linux\"",
            "\"linux-\"",
        ] {
            let text = POLICY.replace("\"x86_64-unknown-linux-gnu\"", target);
            assert!(
                parse_policy(&text).is_err(),
                "target {target} must be rejected"
            );
        }
    }

    #[test]
    fn rejects_unknown_duplicate_and_mistyped_keys() {
        let unknown = format!("{POLICY}surprise = true\n");
        assert!(parse_policy(&unknown).is_err());
        let unknown_stage = POLICY.replace("id = \"unit\"", "id = \"unit\"\nextra = 1");
        assert!(parse_policy(&unknown_stage).is_err());
        let duplicate = POLICY.replace("job = \"test\"", "job = \"test\"\njob = \"other\"");
        assert!(parse_policy(&duplicate).is_err());
        let missing = POLICY.replace("step = \"cargo-test\"\n", "");
        assert!(parse_policy(&missing).is_err());
        let mistyped = POLICY.replace(
            "graph_roots = [\"crates/example/src\"]",
            "graph_roots = \"crates/example/src\"",
        );
        assert!(parse_policy(&mistyped).is_err());
        // A second pin is an unknown key, never a declaration.
        let pinned = POLICY.replace(
            "[rust_floor.stage]",
            "toolchain = \"1.100.0\"\n\n[rust_floor.stage]",
        );
        assert!(parse_policy(&pinned).is_err());
    }

    #[test]
    fn hand_assembled_values_cannot_bypass_validation() {
        let mut bad_root = floor();
        bad_root.graph_roots = vec!["crates/*/src".to_string()];
        assert!(bad_root.validate().is_err());
        let mut bad_feature = floor();
        bad_feature.features = vec!["my feature".to_string()];
        assert!(bad_feature.validate().is_err());
        let mut bad_target = floor();
        bad_target.target = Some("nodash".to_string());
        assert!(bad_target.validate().is_err());
        assert!(floor().validate().is_ok());
    }
}
