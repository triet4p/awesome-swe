//! Registered schema-description opt-in, bound from base policy data.
//!
//! The caller supplies the text of `.swe/policy.toml` at the base
//! commit; this module reads no files. An absent
//! `[schema_description]` subsection disables the check. A present
//! subsection that is malformed or invalid is an error — never a
//! silent fallback to disabled — so the caller can surface it as an
//! incomplete required check:
//!
//! ```toml
//! [schema_description]
//! paths = ["schemas/outbound.schema.json"]
//! ```
//!
//! Only the `[schema_description]` subsection is validated. Other
//! top-level keys and subsections in the same document (including
//! `[python_floor]`) are ignored here and remain that subsection
//! owner's concern, so declarations can share one policy file.
//! Inside the subsection every key is checked strictly: `paths` is
//! required, carries at least one exact `.json` file path, and
//! contains no duplicates. Paths are kept exactly as declared —
//! case-sensitive, repo-relative POSIX, no globs.

use std::collections::BTreeSet;
use std::fmt;

use crate::scope::validate_posix_path;
use serde::Deserialize;

/// Registered schema paths declared by one policy document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaDescription {
    /// Exact repo-relative `.json` file paths, in declared order.
    pub paths: Vec<String>,
}

/// Why a `[schema_description]` declaration was rejected. A rejected
/// declaration means the required check is incomplete, not disabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaDescriptionError(String);

impl fmt::Display for SchemaDescriptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid [schema_description]: {}", self.0)
    }
}

impl std::error::Error for SchemaDescriptionError {}

fn invalid(message: impl Into<String>) -> SchemaDescriptionError {
    SchemaDescriptionError(message.into())
}

/// Raw policy file: only the schema-description subsection is read.
/// Other top-level keys belong to the wider policy format and are
/// ignored; inside the subsection every key is checked strictly.
#[derive(Debug, Deserialize)]
struct PolicyFile {
    schema_description: Option<SchemaDescriptionRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SchemaDescriptionRaw {
    paths: Vec<String>,
}

/// Parse and validate the `[schema_description]` subsection of a
/// policy file text taken from the base snapshot.
///
/// `Ok(None)` means the document declares no subsection and the
/// check stays disabled; `Ok(Some(..))` is the bound declaration.
/// Unknown keys, a missing or empty `paths`, duplicates, non-string
/// elements, malformed TOML, and any path that is not one exact
/// `.json` file path are errors.
pub fn parse_policy(text: &str) -> Result<Option<SchemaDescription>, SchemaDescriptionError> {
    let file: PolicyFile = toml::from_str(text).map_err(|err| invalid(err.to_string()))?;
    file.schema_description
        .map(|raw| {
            let declaration = SchemaDescription { paths: raw.paths };
            validate_paths(&declaration.paths)?;
            Ok(declaration)
        })
        .transpose()
}

fn validate_paths(paths: &[String]) -> Result<(), SchemaDescriptionError> {
    if paths.is_empty() {
        return Err(invalid("paths must declare at least one path"));
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for path in paths {
        if !is_exact_schema_path(path) {
            return Err(invalid(format!(
                "path {path:?} is not one exact .json file path"
            )));
        }
        if !seen.insert(path.as_str()) {
            return Err(invalid(format!("duplicate path {path:?}")));
        }
    }
    Ok(())
}

/// One exact repo-relative POSIX `.json` file path: no leading `/`
/// or drive prefix, no `\` or `:` anywhere, no glob characters, no
/// empty, `.` or `..` segments, and a basename with a stem before
/// the case-sensitive `.json` suffix.
fn is_exact_schema_path(path: &str) -> bool {
    validate_posix_path(path).is_ok()
        && !path.contains(':')
        && !path.contains(['*', '?', '['])
        && path
            .rsplit('/')
            .next()
            .is_some_and(|file| file.len() > ".json".len() && file.ends_with(".json"))
}

#[cfg(test)]
mod tests {
    use super::{SchemaDescription, parse_policy};

    const POLICY_WITH_FLOOR: &str = "\
enabled = true

[python_floor]
import_root = \"src\"
type_root = \"typed\"
workflow = \".github/workflows/fixture-stage.yml\"
job = \"test\"
step = \"pytest\"

[python_floor.stage]
id = \"unit\"
paths = [\"tests/test_stage.txt\"]

[schema_description]
paths = [\"schemas/outbound.schema.json\"]
";

    #[test]
    fn missing_subsection_disables() {
        assert_eq!(parse_policy("").expect("parses"), None);
        assert_eq!(parse_policy("enabled = true\n").expect("parses"), None);
        assert_eq!(
            parse_policy("[python_floor]\nimport_root = \"src\"\n").expect("parses"),
            None
        );
    }

    #[test]
    fn valid_paths_bind_alongside_python_floor() {
        let bound = parse_policy(POLICY_WITH_FLOOR)
            .expect("parses")
            .expect("bound");
        assert_eq!(
            bound,
            SchemaDescription {
                paths: vec!["schemas/outbound.schema.json".to_string()],
            }
        );
    }

    #[test]
    fn declared_order_and_case_are_preserved() {
        let text = "[schema_description]\n\
                    paths = [\"Schemas/Outbound.schema.json\", \"schemas/outbound.schema.json\", \"top.json\"]\n";
        let bound = parse_policy(text).expect("parses").expect("bound");
        assert_eq!(
            bound.paths,
            [
                "Schemas/Outbound.schema.json",
                "schemas/outbound.schema.json",
                "top.json",
            ]
        );
    }

    #[test]
    fn only_own_subsection_is_validated() {
        // Keys that would be invalid for the floor's own parser are
        // not this parser's concern in the shared document.
        let text = "[python_floor]\nimport_root = 1\nunknown_key = true\n\n\
                    [schema_description]\npaths = [\"schemas/outbound.schema.json\"]\n";
        let bound = parse_policy(text).expect("parses").expect("bound");
        assert_eq!(bound.paths, ["schemas/outbound.schema.json"]);
    }

    #[test]
    fn unknown_or_misspelled_keys_are_rejected() {
        for text in [
            // Typo for `paths`: unknown key and missing required key.
            "[schema_description]\npath = [\"schemas/outbound.schema.json\"]\n",
            // Extra key beside a valid declaration.
            "[schema_description]\npaths = [\"schemas/outbound.schema.json\"]\nextra = true\n",
            // Case differs: keys are not normalized.
            "[schema_description]\nPaths = [\"schemas/outbound.schema.json\"]\n",
            // Empty subsection: `paths` is mandatory.
            "[schema_description]\n",
        ] {
            assert!(parse_policy(text).is_err(), "expected reject: {text:?}");
        }
    }

    #[test]
    fn empty_and_duplicate_path_lists_are_rejected() {
        for text in [
            "[schema_description]\npaths = []\n",
            "[schema_description]\npaths = [\"a/one.json\", \"a/one.json\"]\n",
        ] {
            assert!(parse_policy(text).is_err(), "expected reject: {text:?}");
        }
    }

    #[test]
    fn wrong_shapes_are_rejected_not_disabled() {
        for text in [
            // `paths` is not a list.
            "[schema_description]\npaths = \"schemas/outbound.schema.json\"\n",
            // Non-string element.
            "[schema_description]\npaths = [\"schemas/outbound.schema.json\", 1]\n",
            // Subsection is not a table.
            "schema_description = \"schemas/outbound.schema.json\"\n",
            "[schema_description]\npaths = [true]\n",
            "[[schema_description]]\npaths = [\"schemas/outbound.schema.json\"]\n",
            // Malformed TOML cannot be read as disabled either.
            "[schema_description]\npaths = [\n",
            // Duplicate TOML key inside the subsection.
            "[schema_description]\npaths = [\"a/one.json\"]\npaths = [\"a/two.json\"]\n",
        ] {
            assert!(parse_policy(text).is_err(), "expected reject: {text:?}");
        }
    }

    #[test]
    fn non_exact_paths_are_rejected() {
        let bad_paths = [
            "",
            "/schemas/outbound.schema.json",
            "C:/schemas/outbound.schema.json",
            "C:schemas/outbound.schema.json",
            "schemas\\outbound.schema.json",
            "schemas/out:bound.schema.json",
            "schemas/*.schema.json",
            "schemas/outbound?.json",
            "schemas/[o]utbound.schema.json",
            "schemas//outbound.schema.json",
            "schemas/./outbound.schema.json",
            "./schemas/outbound.schema.json",
            "../schemas/outbound.schema.json",
            "schemas/../outbound.schema.json",
            "schemas/",
            "schemas/outbound.schema.json/",
            "schemas/outbound",
            "schemas/outbound.JSON",
            "schemas/outbound.json.txt",
            "schemas/.json",
            "schemas/outbound\t.schema.json",
        ];
        for path in bad_paths {
            // TOML basic strings need `\` and `"` escaped; control
            // characters are written as escapes in the source text.
            let escaped = path.replace('\\', "\\\\").replace('\t', "\\t");
            let text = format!("[schema_description]\npaths = [\"{escaped}\"]\n");
            assert!(parse_policy(&text).is_err(), "expected reject: {path:?}");
        }
    }
}
