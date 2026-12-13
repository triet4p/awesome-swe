//! Broad Rust lint-suppression attributes on changed lines.
//!
//! The caller supplies head content and the head line ranges that
//! were added or replaced. The content is parsed into Rust tokens,
//! so attribute-shaped text inside strings and comments is never a
//! finding. A parse failure is an error, never an empty (clean)
//! result.

use crate::suppression::ChangedLineRange;
use std::error::Error;
use std::fmt;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Attribute, Meta, Path, Token};

const MESSAGE: &str = "broad lint suppression; remove the underlying cause \
instead of only widening or adjusting the suppression, or narrow it \
to specific lints on the affected item";

/// Typed rule binding supplied by the caller from the rule catalog:
/// the id and severity stamped on every finding this predicate
/// produces. The predicate itself owns no rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RustSuppressionBinding<'a> {
    pub rule_id: &'a str,
    pub severity: &'a str,
}

/// One broad-suppression finding on a changed line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustSuppressionFinding {
    pub rule_id: String,
    pub severity: String,
    /// Repository-relative path of the checked file.
    pub path: String,
    /// 1-based head line of the suppression attribute.
    pub line: u32,
    /// 1-based character column of the `#` starting the attribute.
    pub column: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RustSuppressionError {
    /// The head content could not be parsed; the predicate did not finish.
    Parse { path: String, message: String },
    /// A changed-line range cannot be interpreted (1-based lines).
    InvalidRange {
        path: String,
        start: u32,
        count: u32,
    },
}

impl fmt::Display for RustSuppressionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse { path, message } => {
                write!(f, "could not parse Rust source in {path}: {message}")
            }
            Self::InvalidRange { path, start, count } => write!(
                f,
                "invalid changed-line range in {path}: start {start}, count {count}"
            ),
        }
    }
}

impl Error for RustSuppressionError {}

/// Check `content` (head side) for broad suppression attributes
/// whose line falls in `changed_lines`, stamping findings with
/// `binding`.
///
/// A suppression is broad when an `allow` attribute names no
/// specific lint: the `warnings` group, `all` (including a tool
/// group such as `clippy::all`), or an empty lint list. The same
/// forms nested in `cfg_attr(.., allow(..))` count. A specific
/// lint list such as `#[allow(dead_code)]` is not a finding, and
/// neither are non-suppressing levels such as `deny` or `warn`.
/// Returns an error rather than an empty result when parsing fails.
pub fn check(
    path: &str,
    content: &str,
    changed_lines: &[ChangedLineRange],
    binding: &RustSuppressionBinding<'_>,
) -> Result<Vec<RustSuppressionFinding>, RustSuppressionError> {
    for range in changed_lines {
        if range.start == 0 && range.count > 0 {
            return Err(RustSuppressionError::InvalidRange {
                path: path.to_string(),
                start: range.start,
                count: range.count,
            });
        }
    }
    if !changed_lines.iter().any(|range| range.count > 0) {
        return Ok(Vec::new());
    }

    let file = syn::parse_file(content).map_err(|err| RustSuppressionError::Parse {
        path: path.to_string(),
        message: err.to_string(),
    })?;
    let mut collector = AttributeCollector {
        attributes: Vec::new(),
    };
    collector.visit_file(&file);

    let mut findings = Vec::new();
    for attribute in &collector.attributes {
        let broad =
            meta_is_broad(&attribute.meta).map_err(|message| RustSuppressionError::Parse {
                path: path.to_string(),
                message,
            })?;
        if !broad {
            continue;
        }
        let start = attribute.pound_token.span.start();
        let line = start.line as u32;
        if !changed_lines.iter().any(|range| range.contains(line)) {
            continue;
        }
        findings.push(RustSuppressionFinding {
            rule_id: binding.rule_id.to_string(),
            severity: binding.severity.to_string(),
            path: path.to_string(),
            line,
            column: (start.column + 1) as u32,
            message: MESSAGE.to_string(),
        });
    }
    Ok(findings)
}

/// Collects every attribute in a parsed file, outer and inner.
struct AttributeCollector {
    attributes: Vec<Attribute>,
}

impl<'ast> Visit<'ast> for AttributeCollector {
    fn visit_attribute(&mut self, attribute: &'ast Attribute) {
        self.attributes.push(attribute.clone());
        syn::visit::visit_attribute(self, attribute);
    }
}

/// Whether a meta item is a broad suppression: an `allow` with no
/// specific lint, or a `cfg_attr` carrying one of those.
fn meta_is_broad(meta: &Meta) -> Result<bool, String> {
    if meta.path().is_ident("allow") {
        return allow_is_broad(meta);
    }
    if meta.path().is_ident("cfg_attr") {
        let Meta::List(list) = meta else {
            return Ok(false);
        };
        let args: Punctuated<Meta, Token![,]> = Punctuated::<Meta, Token![,]>::parse_terminated
            .parse2(list.tokens.clone())
            .map_err(|err| err.to_string())?;
        // The first argument is the configuration condition; the
        // remaining arguments are the attributes it enables.
        return args
            .into_iter()
            .skip(1)
            .try_fold(false, |broad, arg| Ok(broad || meta_is_broad(&arg)?));
    }
    Ok(false)
}

/// Whether an `allow(..)` meta names no specific lint.
fn allow_is_broad(meta: &Meta) -> Result<bool, String> {
    let Meta::List(list) = meta else {
        // `#[allow]` with no lint list names nothing specific.
        return Ok(true);
    };
    let lints: Punctuated<Path, Token![,]> = Punctuated::<Path, Token![,]>::parse_terminated
        .parse2(list.tokens.clone())
        .map_err(|err| err.to_string())?;
    if lints.is_empty() {
        return Ok(true);
    }
    Ok(lints.iter().any(path_is_broad))
}

/// Whether one lint path is a group covering everything rather
/// than a specific lint: `warnings`, or `all` under any tool.
fn path_is_broad(path: &Path) -> bool {
    let Some(segment) = path.segments.last() else {
        return true;
    };
    let name = segment.ident.to_string();
    let name = name.strip_prefix("r#").unwrap_or(&name);
    name == "warnings" || name == "all"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_ranges(
        source: &str,
        ranges: &[(u32, u32)],
    ) -> Result<Vec<RustSuppressionFinding>, RustSuppressionError> {
        let ranges: Vec<ChangedLineRange> = ranges
            .iter()
            .map(|&(start, count)| ChangedLineRange::new(start, count))
            .collect();
        let binding = RustSuppressionBinding {
            rule_id: "SUP-001",
            severity: "error",
        };
        check("sample.rs", source, &ranges, &binding)
    }

    fn flagged_lines(source: &str, ranges: &[(u32, u32)]) -> Vec<u32> {
        check_ranges(source, ranges)
            .expect("predicate should finish")
            .iter()
            .map(|finding| finding.line)
            .collect()
    }

    #[test]
    fn allow_warnings_on_changed_line_is_flagged_at_attribute_position() {
        let source = "#[allow(warnings)]\nfn f() {}\n";
        let findings = check_ranges(source, &[(1, 1)]).expect("predicate should finish");
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.rule_id, "SUP-001");
        assert_eq!(finding.severity, "error");
        assert_eq!(finding.path, "sample.rs");
        assert_eq!(finding.line, 1);
        assert_eq!(finding.column, 1);
        assert!(finding.message.contains("remove the underlying cause"));
    }

    #[test]
    fn broad_forms_are_flagged() {
        for source in [
            "#[allow(warnings)]\nfn f() {}\n",
            "#![allow(warnings)]\nfn f() {}\n",
            "#[allow(all)]\nfn f() {}\n",
            "#[allow(clippy::all)]\nfn f() {}\n",
            "#[allow(warnings, dead_code)]\nfn f() {}\n",
            "#[allow()]\nfn f() {}\n",
            "#[cfg_attr(unix, allow(warnings))]\nfn f() {}\n",
            "#[cfg_attr(all(unix, feature = \"x\"), allow(clippy::all))]\nfn f() {}\n",
            "struct S;\n#[allow(warnings)]\nimpl S {}\n",
            "fn f() {\n    #[allow(warnings)]\n    let _x = 1;\n}\n",
        ] {
            assert_eq!(
                flagged_lines(source, &[(1, 3)]),
                vec![
                    if source.contains("impl S") || source.starts_with("fn f() {") {
                        2
                    } else {
                        1
                    }
                ],
                "source should be flagged: {source}"
            );
        }
    }

    #[test]
    fn specific_lints_and_non_suppressing_levels_are_not_flagged() {
        for source in [
            "#[allow(dead_code)]\nfn f() {}\n",
            "#[allow(clippy::unwrap_used)]\nfn f() {}\n",
            "#[allow(dead_code, unused_variables)]\nfn f() {}\n",
            "#[cfg_attr(unix, allow(dead_code))]\nfn f() {}\n",
            "#[deny(warnings)]\nfn f() {}\n",
            "#[warn(warnings)]\nfn f() {}\n",
            "#[forbid(unsafe_code)]\nfn f() {}\n",
            "#[expect(dead_code)]\nfn f() {}\n",
            "#[derive(Debug)]\nstruct S;\n",
        ] {
            assert_eq!(
                flagged_lines(source, &[(1, 3)]),
                Vec::<u32>::new(),
                "source should not be flagged: {source}"
            );
        }
    }

    #[test]
    fn attribute_lookalikes_in_strings_and_comments_are_not_flagged() {
        let source = "let s = \"#[allow(warnings)]\";\n\
                      // #[allow(warnings)]\n\
                      /* #[allow(warnings)] */\n\
                      let raw = r#\"#[allow(warnings)]\"#;\n\
                      const DOC: &str = \"#[allow(clippy::all)]\";\n";
        let wrapped = format!("fn f() {{\n{source}}}\n");
        assert_eq!(flagged_lines(&wrapped, &[(1, 6)]), Vec::<u32>::new());
    }

    #[test]
    fn suppression_on_unchanged_line_is_not_flagged() {
        let source = "#[allow(warnings)]\nfn f() {}\n";
        assert_eq!(flagged_lines(source, &[(2, 1)]), Vec::<u32>::new());
        assert_eq!(flagged_lines(source, &[]), Vec::<u32>::new());
        assert_eq!(flagged_lines(source, &[(1, 0)]), Vec::<u32>::new());
    }

    #[test]
    fn multiple_changed_ranges_each_contribute() {
        let source = "#[allow(warnings)]\nfn f() {}\n#[allow(clippy::all)]\nfn g() {}\n";
        assert_eq!(flagged_lines(source, &[(1, 1), (3, 1)]), vec![1, 3]);
        assert_eq!(flagged_lines(source, &[(3, 1)]), vec![3]);
    }

    #[test]
    fn parse_error_is_unfinished_not_clean() {
        let result = check_ranges("fn broken( {\n", &[(1, 1)]);
        assert!(
            matches!(result, Err(RustSuppressionError::Parse { .. })),
            "parse failure must error, got: {result:?}"
        );
    }

    #[test]
    fn invalid_range_start_is_an_error() {
        let result = check_ranges("fn f() {}\n", &[(0, 1)]);
        assert!(matches!(
            result,
            Err(RustSuppressionError::InvalidRange { .. })
        ));
    }

    #[test]
    fn findings_carry_the_caller_binding() {
        let binding = RustSuppressionBinding {
            rule_id: "SUP-999",
            severity: "warning",
        };
        let ranges = [ChangedLineRange::new(1, 1)];
        let findings = check(
            "sample.rs",
            "#[allow(warnings)]\nfn f() {}\n",
            &ranges,
            &binding,
        )
        .expect("predicate should finish");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, "SUP-999");
        assert_eq!(findings[0].severity, "warning");
    }
}
