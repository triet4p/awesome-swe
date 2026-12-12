//! Typed change-hygiene declaration, bound from base policy data.
//!
//! The caller supplies the text of `.swe/policy.toml` at the base
//! commit; this module reads no files. An absent `[change_hygiene]`
//! subsection disables every hygiene rule (legacy behavior, no
//! scanner is acquired). A present subsection that is malformed or
//! invalid is an error surfaced as an incomplete required check —
//! never a silent fallback to defaults borrowed from anywhere else:
//!
//! ```toml
//! [change_hygiene]
//! tracked_deny = ["build/**"]
//! shipped_paths = ["build/shipped.txt"]
//! secret_paths = ["config/**"]
//! secret_rule_ids = ["github-pat", "github-fine-grained-pat"]
//!
//! [[change_hygiene.absolute_forms]]
//! id = "home"
//! paths = ["config/**"]
//! prefix = "/home/alice/"
//!
//! [[change_hygiene.deployment_allow]]
//! form = "home"
//! path = "config/settings.toml"
//! literal = "/home/alice/deploy/settings.toml"
//! ```
//!
//! Form `paths` and `tracked_deny`/`secret_paths` are repo-relative
//! POSIX globs under the shared scope matcher (case-sensitive).
//! `shipped_paths` and each deployment-allow entry are exact: one
//! POSIX path and one literal, with no directory or wildcard allow.
//! A form `prefix` is a rooted literal — POSIX-absolute (`/home/...`)
//! or a Windows drive path with `/` or `\` separators (`C:/Users/...`,
//! `C:\Users\...`) — matched by later evaluators only at a segment
//! boundary. Detector IDs are limited to the bound set
//! [`BOUND_SECRET_RULE_IDS`]; an ID outside that set is an invalid
//! binding, never a reason to fall back to every detector.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;

use crate::scope::{validate_glob, validate_posix_path};

/// Sole scanner pin path bound at the base; no other version works.
pub const GITLEAKS_PIN_PATH: &str = "tools/gitleaks.lock";

/// Detector IDs bound by this declaration format. A declared ID
/// outside this set is invalid rather than silently widened.
pub const BOUND_SECRET_RULE_IDS: &[&str] = &["github-pat", "github-fine-grained-pat"];

/// Why a `[change_hygiene]` declaration was rejected (required
/// incomplete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeHygieneError {
    /// Malformed TOML or an invalid declaration.
    InvalidDeclaration(String),
}

impl fmt::Display for ChangeHygieneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDeclaration(message) => write!(f, "[change_hygiene] {message}"),
        }
    }
}

impl std::error::Error for ChangeHygieneError {}

fn invalid(message: impl Into<String>) -> ChangeHygieneError {
    ChangeHygieneError::InvalidDeclaration(message.into())
}

/// Typed, validated `[change_hygiene]` subsection. Lists keep
/// declared order; matching semantics belong to evaluators.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeHygiene {
    /// Absolute-path forms by identifier.
    pub absolute_forms: Vec<AbsoluteForm>,
    /// Exact deployment allows bound to a declared form.
    pub deployment_allow: Vec<DeploymentAllow>,
    /// Repo-relative globs naming paths that must not newly appear.
    pub tracked_deny: Vec<String>,
    /// Exact POSIX paths allowed despite a `tracked_deny` match.
    pub shipped_paths: Vec<String>,
    /// Repo-relative globs scoping text scanned for secrets.
    pub secret_paths: Vec<String>,
    /// Bound detector IDs selected for the secret scope.
    pub secret_rule_ids: Vec<String>,
}

/// One declared absolute-path form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbsoluteForm {
    /// Unique form identifier, referenced by deployment allows.
    pub id: String,
    /// Non-empty repo-relative POSIX globs the form applies to.
    pub paths: Vec<String>,
    /// Rooted literal prefix, matched later at a segment boundary.
    pub prefix: String,
}

/// One exact deployment allow: a single literal path in a single
/// source path may use a deployment absolute form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentAllow {
    /// Declared [`AbsoluteForm`] identifier this allow belongs to.
    pub form: String,
    /// Exact repo-relative POSIX source path.
    pub path: String,
    /// Exact rooted literal path allowed for that form.
    pub literal: String,
}

/// Raw policy file: only the hygiene subsection is read. Other
/// top-level keys belong to the wider policy format and are
/// ignored; inside the subsection every key is strictly checked.
#[derive(Debug, Deserialize)]
struct PolicyFile {
    change_hygiene: Option<ChangeHygieneRaw>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeHygieneRaw {
    #[serde(default)]
    absolute_forms: Vec<AbsoluteFormRaw>,
    #[serde(default)]
    deployment_allow: Vec<DeploymentAllowRaw>,
    #[serde(default)]
    tracked_deny: Vec<String>,
    #[serde(default)]
    shipped_paths: Vec<String>,
    #[serde(default)]
    secret_paths: Vec<String>,
    #[serde(default)]
    secret_rule_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AbsoluteFormRaw {
    id: String,
    paths: Vec<String>,
    prefix: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeploymentAllowRaw {
    form: String,
    path: String,
    literal: String,
}

/// Parse and validate the `[change_hygiene]` subsection of a policy
/// file text taken from the base snapshot. `Ok(None)` means no
/// subsection is declared and hygiene stays disabled. A present
/// but malformed, empty, or invalid subsection — unknown or
/// duplicate keys, duplicate or malformed IDs, vague glob/wildcard
/// allows, invalid paths or producers, unbound detector IDs, or a
/// missing cross-binding — is an error.
pub fn parse_policy(text: &str) -> Result<Option<ChangeHygiene>, ChangeHygieneError> {
    let file: PolicyFile =
        toml::from_str(text).map_err(|err| invalid(format!("invalid [change_hygiene]: {err}")))?;
    let Some(raw) = file.change_hygiene else {
        return Ok(None);
    };
    if raw.absolute_forms.is_empty()
        && raw.deployment_allow.is_empty()
        && raw.tracked_deny.is_empty()
        && raw.shipped_paths.is_empty()
        && raw.secret_paths.is_empty()
        && raw.secret_rule_ids.is_empty()
    {
        return Err(invalid(
            "subsection declares nothing; omit it to disable hygiene",
        ));
    }

    let absolute_forms = build_forms(raw.absolute_forms)?;
    let form_ids: BTreeSet<&str> = absolute_forms.iter().map(|form| form.id.as_str()).collect();
    let deployment_allow = build_allows(raw.deployment_allow, &form_ids)?;
    let tracked_deny = build_glob_list("tracked_deny", raw.tracked_deny)?;
    let shipped_paths = build_exact_list("shipped_paths", raw.shipped_paths)?;
    let secret_paths = build_glob_list("secret_paths", raw.secret_paths)?;
    let secret_rule_ids = build_secret_rule_ids(raw.secret_rule_ids)?;
    if secret_paths.is_empty() != secret_rule_ids.is_empty() {
        return Err(invalid(
            "`secret_paths` and `secret_rule_ids` must be declared together",
        ));
    }

    Ok(Some(ChangeHygiene {
        absolute_forms,
        deployment_allow,
        tracked_deny,
        shipped_paths,
        secret_paths,
        secret_rule_ids,
    }))
}

fn build_forms(raw_forms: Vec<AbsoluteFormRaw>) -> Result<Vec<AbsoluteForm>, ChangeHygieneError> {
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut forms = Vec::with_capacity(raw_forms.len());
    for raw in raw_forms {
        if !is_valid_id(&raw.id) {
            return Err(invalid(format!("bad absolute form id {:?}", raw.id)));
        }
        if !seen_ids.insert(raw.id.clone()) {
            return Err(invalid(format!("duplicate absolute form id {:?}", raw.id)));
        }
        if raw.paths.is_empty() {
            return Err(invalid(format!(
                "absolute form {:?} declares no paths",
                raw.id
            )));
        }
        let paths = build_glob_list(&format!("absolute_forms[{:?}].paths", raw.id), raw.paths)?;
        if let Some(reason) = rooted_literal_error(&raw.prefix) {
            return Err(invalid(format!(
                "absolute form {:?} has bad prefix {:?}: {reason}",
                raw.id, raw.prefix
            )));
        }
        forms.push(AbsoluteForm {
            id: raw.id,
            paths,
            prefix: raw.prefix,
        });
    }
    Ok(forms)
}

fn build_allows(
    raw_allows: Vec<DeploymentAllowRaw>,
    form_ids: &BTreeSet<&str>,
) -> Result<Vec<DeploymentAllow>, ChangeHygieneError> {
    let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut allows = Vec::with_capacity(raw_allows.len());
    for raw in raw_allows {
        if !form_ids.contains(raw.form.as_str()) {
            return Err(invalid(format!(
                "deployment_allow references undeclared form {:?}",
                raw.form
            )));
        }
        if let Some(reason) = exact_path_error(&raw.path) {
            return Err(invalid(format!(
                "deployment_allow for form {:?} has bad path {:?}: {reason}",
                raw.form, raw.path
            )));
        }
        if let Some(reason) = rooted_literal_error(&raw.literal) {
            return Err(invalid(format!(
                "deployment_allow for form {:?} has bad literal {:?}: {reason}",
                raw.form, raw.literal
            )));
        }
        let key = (raw.form.clone(), raw.path.clone(), raw.literal.clone());
        if !seen.insert(key) {
            return Err(invalid(format!(
                "duplicate deployment_allow for form {:?} path {:?} literal {:?}",
                raw.form, raw.path, raw.literal
            )));
        }
        allows.push(DeploymentAllow {
            form: raw.form,
            path: raw.path,
            literal: raw.literal,
        });
    }
    Ok(allows)
}

fn build_glob_list(field: &str, values: Vec<String>) -> Result<Vec<String>, ChangeHygieneError> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for value in &values {
        if validate_glob(value).is_err() {
            return Err(invalid(format!("{field} has invalid glob {value:?}")));
        }
        if !seen.insert(value.as_str()) {
            return Err(invalid(format!("{field} has duplicate entry {value:?}")));
        }
    }
    Ok(values)
}

fn build_exact_list(field: &str, values: Vec<String>) -> Result<Vec<String>, ChangeHygieneError> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for value in &values {
        if let Some(reason) = exact_path_error(value) {
            return Err(invalid(format!(
                "{field} has invalid path {value:?}: {reason}"
            )));
        }
        if !seen.insert(value.as_str()) {
            return Err(invalid(format!("{field} has duplicate entry {value:?}")));
        }
    }
    Ok(values)
}

fn build_secret_rule_ids(values: Vec<String>) -> Result<Vec<String>, ChangeHygieneError> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for value in &values {
        if !BOUND_SECRET_RULE_IDS.contains(&value.as_str()) {
            return Err(invalid(format!(
                "secret_rule_ids has unbound detector id {value:?}"
            )));
        }
        if !seen.insert(value.as_str()) {
            return Err(invalid(format!(
                "secret_rule_ids has duplicate entry {value:?}"
            )));
        }
    }
    Ok(values)
}

/// A declared identifier: a single clean token naming one form.
fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && id.trim() == id
        && !id.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '*' | '?' | '[' | ']' | '/' | '\\' | ':')
        })
}

/// Why a value is not one exact repo-relative POSIX path, or
/// `None` when it is. No directory or wildcard allow is accepted.
fn exact_path_error(path: &str) -> Option<&'static str> {
    if path.contains(['*', '?', '[', ']']) {
        return Some("path contains a glob character");
    }
    if validate_posix_path(path).is_err() {
        return Some("path is not a repo-relative POSIX path");
    }
    None
}

/// Why a value is not a rooted literal prefix, or `None` when it
/// is one. Accepted roots are POSIX-absolute (`/home/...`) and
/// Windows drive paths (`C:/...` or `C:\...`); relative, drive-
/// relative, UNC, root-only, glob, and dotted/empty-segment forms
/// are rejected. One trailing separator is part of the literal as
/// declared and does not affect validity.
fn rooted_literal_error(value: &str) -> Option<&'static str> {
    if value.is_empty() {
        return Some("literal is empty");
    }
    if value.chars().any(char::is_control) {
        return Some("literal contains control characters");
    }
    if value.contains(['*', '?', '[', ']']) {
        return Some("literal contains a glob character");
    }
    let body = value.trim_end_matches(['/', '\\']);
    if body.is_empty() {
        return Some("literal is only a root separator");
    }
    if let Some(rest) = body.strip_prefix('/') {
        if body.contains('\\') {
            return Some("POSIX-rooted literal contains a backslash");
        }
        if rest
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        {
            return Some("POSIX-rooted literal has an empty or dotted segment");
        }
        return None;
    }
    if body.starts_with('\\') {
        return Some("literal has a backslash root, not a declared form");
    }
    let bytes = body.as_bytes();
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\');
    if !is_drive {
        return Some("literal is not rooted (expected `/...` or a drive path)");
    }
    body[3..]
        .split(['/', '\\'])
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        .then_some("drive literal has an empty or dotted segment")
}

#[cfg(test)]
mod tests {
    use super::{AbsoluteForm, ChangeHygiene, ChangeHygieneError, DeploymentAllow, parse_policy};

    const FULL: &str = "\
[change_hygiene]\n\
tracked_deny = [\"build/**\", \"*.local\"]\n\
shipped_paths = [\"build/shipped.txt\"]\n\
secret_paths = [\"config/**\"]\n\
secret_rule_ids = [\"github-pat\", \"github-fine-grained-pat\"]\n\
\n\
[[change_hygiene.absolute_forms]]\n\
id = \"home\"\n\
paths = [\"config/**\"]\n\
prefix = \"/home/alice/\"\n\
\n\
[[change_hygiene.absolute_forms]]\n\
id = \"win-home\"\n\
paths = [\"src/**\"]\n\
prefix = \"C:\\\\Users\\\\alice\\\\\"\n\
\n\
[[change_hygiene.deployment_allow]]\n\
form = \"home\"\n\
path = \"config/settings.toml\"\n\
literal = \"/home/alice/deploy/settings.toml\"\n";

    fn hygiene(text: &str) -> ChangeHygiene {
        parse_policy(text)
            .expect("valid declaration")
            .expect("subsection present")
    }

    fn invalid(text: &str) -> bool {
        matches!(
            parse_policy(text),
            Err(ChangeHygieneError::InvalidDeclaration(_))
        )
    }

    fn form_only(id: &str, paths: &str, prefix: &str) -> String {
        format!(
            "[change_hygiene]\n[[change_hygiene.absolute_forms]]\nid = {id:?}\npaths = {paths}\nprefix = {prefix:?}\n"
        )
    }

    #[test]
    fn absent_subsection_is_disabled_not_invalid() {
        assert_eq!(parse_policy("").expect("empty policy"), None);
        assert_eq!(
            parse_policy("[edge_policy.cargo]\nallow = []\n").expect("other sections"),
            None
        );
        assert_eq!(parse_policy("title = \"x\"\n").expect("other keys"), None);
    }

    #[test]
    fn full_declaration_parses_with_typed_fields() {
        let declared = hygiene(FULL);
        assert_eq!(
            declared.absolute_forms,
            [
                AbsoluteForm {
                    id: "home".into(),
                    paths: ["config/**".into()].to_vec(),
                    prefix: "/home/alice/".into(),
                },
                AbsoluteForm {
                    id: "win-home".into(),
                    paths: ["src/**".into()].to_vec(),
                    prefix: "C:\\Users\\alice\\".into(),
                },
            ]
        );
        assert_eq!(
            declared.deployment_allow,
            [DeploymentAllow {
                form: "home".into(),
                path: "config/settings.toml".into(),
                literal: "/home/alice/deploy/settings.toml".into(),
            }]
        );
        assert_eq!(declared.tracked_deny, ["build/**", "*.local"]);
        assert_eq!(declared.shipped_paths, ["build/shipped.txt"]);
        assert_eq!(declared.secret_paths, ["config/**"]);
        assert_eq!(
            declared.secret_rule_ids,
            ["github-pat", "github-fine-grained-pat"]
        );
    }

    #[test]
    fn partial_declaration_parses_and_empty_subsection_is_invalid() {
        let declared = hygiene("[change_hygiene]\ntracked_deny = [\"build/**\"]\n");
        assert_eq!(declared.tracked_deny, ["build/**"]);
        assert!(declared.absolute_forms.is_empty());
        assert!(declared.secret_rule_ids.is_empty());

        assert!(invalid("[change_hygiene]\n"), "present but empty");
        assert!(invalid("[change_hygiene]\ntracked_deny = []\n"));
    }

    #[test]
    fn unknown_and_duplicate_keys_are_invalid() {
        assert!(invalid(
            "[change_hygiene]\ntracked_deny = []\nbogus = true\n"
        ));
        assert!(invalid(
            "[change_hygiene]\ntracked_deny = []\ntracked_deny = []\n"
        ));
        assert!(invalid(
            &form_only("home", "[\"src/**\"]", "/home/alice/")
                .replace("prefix =", "bogus = \"x\"\nprefix =")
        ));
        assert!(invalid(
            "[change_hygiene]\n[[change_hygiene.deployment_allow]]\n\
             form = \"home\"\npath = \"a.toml\"\nliteral = \"/opt/a.toml\"\nextra = 1\n"
        ));
        assert!(invalid("[change_hygiene]\ntracked_deny = \"build/**\"\n"));
    }

    #[test]
    fn form_ids_must_be_clean_and_unique() {
        for id in ["", "a b", "a/b", "a:b", "a*b", "a?b", "../x", ".", ".."] {
            assert!(
                invalid(&form_only(id, "[\"src/**\"]", "/home/alice/")),
                "id {id:?}"
            );
        }
        let duplicate = format!(
            "{}{}",
            form_only("home", "[\"src/**\"]", "/home/alice/"),
            "[[change_hygiene.absolute_forms]]\nid = \"home\"\n\
             paths = [\"src/**\"]\nprefix = \"/opt/\"\n"
        );
        assert!(invalid(&duplicate), "duplicate form id");
    }

    #[test]
    fn form_paths_must_be_nonempty_valid_globs_without_duplicates() {
        assert!(invalid(&form_only("home", "[]", "/home/alice/")));
        for paths in [
            "[\"/etc/**\"]",
            "[\"../secret\"]",
            "[\"a\\\\\\\\b\"]",
            "[\"a**/b\"]",
            "[\"src/**\", \"src/**\"]",
            "[\"\"]",
        ] {
            assert!(
                invalid(&form_only("home", paths, "/home/alice/")),
                "paths {paths}"
            );
        }
    }

    #[test]
    fn form_prefix_must_be_a_rooted_literal() {
        for prefix in [
            "/home/alice",
            "/home/alice/",
            "/opt/deploy",
            "C:/Users/alice",
            "C:\\Users\\alice\\",
            "C:/Users/alice/",
        ] {
            assert!(
                parse_policy(&form_only("f", "[\"src/**\"]", prefix)).is_ok(),
                "prefix {prefix:?}"
            );
        }
        for prefix in [
            "",
            "home/alice",
            "./home/alice",
            "~/alice",
            "alice",
            "/",
            "C:/",
            "C:",
            "C:Users/alice",
            "\\\\server\\share",
            "/home/../etc",
            "/home/./alice",
            "/home//alice",
            "C://Users/alice",
            "/home/*",
            "/home/al?ce",
            "/home/al[ic]e",
            "/home\\alice",
        ] {
            assert!(
                invalid(&form_only("f", "[\"src/**\"]", prefix)),
                "prefix {prefix:?}"
            );
        }
    }

    #[test]
    fn deployment_allow_must_be_exact_and_bound_to_a_form() {
        let allow = |form: &str, path: &str, literal: &str| {
            format!(
                "{}\n[[change_hygiene.deployment_allow]]\nform = {form:?}\n\
                 path = {path:?}\nliteral = {literal:?}\n",
                "[change_hygiene]\n[[change_hygiene.absolute_forms]]\n\
                 id = \"home\"\npaths = [\"config/**\"]\nprefix = \"/home/\"\n"
            )
        };
        assert!(
            parse_policy(&allow(
                "home",
                "config/settings.toml",
                "/home/deploy/settings.toml"
            ))
            .is_ok()
        );
        // A deployment literal is its own exact root; it is not
        // widened into a directory or prefix allow.
        assert!(parse_policy(&allow("home", "config/settings.toml", "/opt/settings.toml")).is_ok());
        // Unknown form binding.
        assert!(invalid(&allow(
            "missing",
            "config/settings.toml",
            "/home/settings.toml"
        )));
        // Vague or wildcard source paths.
        for path in [
            "config/**",
            "config/*",
            "/config/settings.toml",
            "../settings.toml",
            "config//settings.toml",
            "",
        ] {
            assert!(
                invalid(&allow("home", path, "/home/settings.toml")),
                "path {path:?}"
            );
        }
        // Vague or unrooted literals.
        for literal in ["/home/*", "opt/settings.toml", "", "/home/../settings.toml"] {
            assert!(
                invalid(&allow("home", "config/settings.toml", literal)),
                "literal {literal:?}"
            );
        }
        // Duplicate exact triple.
        let one = allow("home", "config/settings.toml", "/home/settings.toml");
        let dup = format!(
            "{one}[[change_hygiene.deployment_allow]]\nform = \"home\"\npath = \"config/settings.toml\"\nliteral = \"/home/settings.toml\"\n"
        );
        assert!(invalid(&dup));
    }

    #[test]
    fn tracked_deny_and_shipped_paths_are_validated_differently() {
        assert!(invalid(
            "[change_hygiene]\ntracked_deny = [\"/build/**\"]\n"
        ));
        assert!(invalid("[change_hygiene]\ntracked_deny = [\"a**b\"]\n"));
        assert!(invalid(
            "[change_hygiene]\ntracked_deny = [\"build/**\", \"build/**\"]\n"
        ));
        assert!(
            parse_policy("[change_hygiene]\ntracked_deny = [\"build/**\", \"*.tmp\"]\n").is_ok()
        );

        // Shipped paths are exact: no globs, no duplicates.
        assert!(invalid(
            "[change_hygiene]\nshipped_paths = [\"build/**\"]\n"
        ));
        assert!(invalid(
            "[change_hygiene]\nshipped_paths = [\"build/*.txt\"]\n"
        ));
        assert!(invalid(
            "[change_hygiene]\nshipped_paths = [\"/build/x.txt\"]\n"
        ));
        assert!(invalid(
            "[change_hygiene]\nshipped_paths = [\"build/x.txt\", \"build/x.txt\"]\n"
        ));
        assert!(parse_policy("[change_hygiene]\nshipped_paths = [\"build/x.txt\"]\n").is_ok());
    }

    #[test]
    fn secret_binding_requires_scope_and_bound_detector_ids() {
        let secret = |paths: &str, rules: &str| {
            format!("[change_hygiene]\nsecret_paths = {paths}\nsecret_rule_ids = {rules}\n")
        };
        assert!(parse_policy(&secret("[\"config/**\"]", "[\"github-pat\"]")).is_ok());
        assert!(
            parse_policy(&secret(
                "[\"config/**\"]",
                "[\"github-fine-grained-pat\", \"github-pat\"]"
            ))
            .is_ok()
        );
        // One side of the binding without the other is invalid.
        assert!(invalid(&secret("[\"config/**\"]", "[]")));
        assert!(invalid(&secret("[]", "[\"github-pat\"]")));
        // IDs outside the bound set are invalid, never default-all.
        assert!(invalid(&secret("[\"config/**\"]", "[\"aws-access-key\"]")));
        assert!(invalid(&secret(
            "[\"config/**\"]",
            "[\"github-pat\", \"\"]"
        )));
        assert!(invalid(&secret("[\"config/**\"]", "[\"GITHUB-PAT\"]")));
        assert!(invalid(&secret(
            "[\"config/**\"]",
            "[\"github-pat\", \"github-pat\"]"
        )));
        // The scope itself must be valid globs.
        assert!(invalid(&secret("[\"/config/**\"]", "[\"github-pat\"]")));
        assert!(invalid(&secret(
            "[\"config/**\", \"config/**\"]",
            "[\"github-pat\"]"
        )));
    }
}
