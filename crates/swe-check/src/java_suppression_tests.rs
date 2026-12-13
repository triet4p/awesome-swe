use super::{JavaSuppressionBinding, JavaSuppressionError, JavaSuppressionFinding, check};
use crate::suppression::ChangedLineRange;

fn check_ranges(
    source: &str,
    ranges: &[(u32, u32)],
) -> Result<Vec<JavaSuppressionFinding>, JavaSuppressionError> {
    let ranges: Vec<ChangedLineRange> = ranges
        .iter()
        .map(|&(start, count)| ChangedLineRange::new(start, count))
        .collect();
    let binding = JavaSuppressionBinding {
        rule_id: "SUP-001",
        severity: "error",
    };
    check("Sample.java", source, &ranges, &binding)
}

fn flagged_lines(source: &str, ranges: &[(u32, u32)]) -> Vec<u32> {
    check_ranges(source, ranges)
        .unwrap_or_else(|err| panic!("predicate should finish for {source:?}: {err:?}"))
        .iter()
        .map(|finding| finding.line)
        .collect()
}

#[test]
fn all_on_changed_line_is_flagged_at_annotation_position() {
    let source = "@SuppressWarnings(\"all\")\nclass C {}\n";
    let findings = check_ranges(source, &[(1, 1)]).expect("predicate should finish");
    assert_eq!(findings.len(), 1);
    let finding = &findings[0];
    assert_eq!(finding.rule_id, "SUP-001");
    assert_eq!(finding.severity, "error");
    assert_eq!(finding.path, "Sample.java");
    assert_eq!(finding.line, 1);
    assert_eq!(finding.column, 1);
    assert!(finding.message.contains("remove the underlying cause"));
}

#[test]
fn broad_scalar_array_and_named_forms_are_flagged() {
    for source in [
        "@SuppressWarnings(\"all\")\nclass C {}\n",
        "@SuppressWarnings(\"ALL\")\nclass C {}\n",
        "@SuppressWarnings(\"*\")\nclass C {}\n",
        "@SuppressWarnings(\"\")\nclass C {}\n",
        "@SuppressWarnings({\"all\"})\nclass C {}\n",
        "@SuppressWarnings({\"unchecked\", \"all\"})\nclass C {}\n",
        "@SuppressWarnings({\"all\",})\nclass C {}\n",
        "@SuppressWarnings(value = \"all\")\nclass C {}\n",
        "@SuppressWarnings(value = {\"deprecation\", \"*\"})\nclass C {}\n",
        "@SuppressWarnings({\"al\" + \"l\"})\nclass C {}\n",
        "@SuppressWarnings(\"\\u0061ll\")\nclass C {}\n",
        "@java.lang.SuppressWarnings(\"all\")\nclass C {}\n",
        "@SuppressWarnings(\"all\") class C {}\n",
        "class C {\n    @SuppressWarnings(\"all\")\n    void m() {}\n}\n",
    ] {
        let expected_line = if source.starts_with("class C {\n") {
            2
        } else {
            1
        };
        assert_eq!(
            flagged_lines(source, &[(1, 3)]),
            vec![expected_line],
            "source should be flagged: {source}"
        );
    }
}

#[test]
fn unicode_escapes_are_translated_before_tokenizing() {
    for source in [
        "@\\u0053uppressWarnings(\"all\")\nclass C {}\n",
        "@SuppressWarnings(\"\\u0061ll\")\nclass C {}\n",
        "// \\u000a@SuppressWarnings(\"all\")\nclass C {}\n",
        "@SuppressWarnings(\" all \")\nclass C {}\n",
    ] {
        // The `\u000a` case ends the line comment, so the
        // annotation itself stands on line 2.
        let expected_line = if source.contains("\\u000a") { 2 } else { 1 };
        assert_eq!(
            flagged_lines(source, &[(1, 2)]),
            vec![expected_line],
            "source should be flagged: {source}"
        );
    }
    // An escaped backslash does not start a unicode escape, so
    // the literal name is `\u0061ll`, not `all`.
    let source = "@SuppressWarnings(\"\\\\u0061ll\")\nclass C {}\n";
    assert_eq!(flagged_lines(source, &[(1, 2)]), Vec::<u32>::new());
}

#[test]
fn bare_and_empty_forms_are_flagged() {
    for source in [
        "@SuppressWarnings\nclass C {}\n",
        "@SuppressWarnings()\nclass C {}\n",
        "@SuppressWarnings({})\nclass C {}\n",
        "@SuppressWarnings(value = {})\nclass C {}\n",
    ] {
        assert_eq!(
            flagged_lines(source, &[(1, 2)]),
            vec![1],
            "source should be flagged: {source}"
        );
    }
}

#[test]
fn multi_line_annotation_touched_by_changed_value_line_is_flagged() {
    let source = "@SuppressWarnings(\n        \"all\")\nclass C {}\n";
    assert_eq!(flagged_lines(source, &[(2, 1)]), vec![1]);
    assert_eq!(flagged_lines(source, &[(3, 1)]), Vec::<u32>::new());
}

#[test]
fn specific_lint_names_are_not_flagged() {
    for source in [
        "@SuppressWarnings(\"deprecation\")\nclass C {}\n",
        "@SuppressWarnings(\"unchecked\")\nclass C {}\n",
        "@SuppressWarnings({\"deprecation\", \"serial\"})\nclass C {}\n",
        "@SuppressWarnings(value = \"fallthrough\")\nclass C {}\n",
        "@SuppressWarnings(\"UnusedVariable\")\nclass C {}\n",
    ] {
        assert_eq!(
            flagged_lines(source, &[(1, 2)]),
            Vec::<u32>::new(),
            "source should not be flagged: {source}"
        );
    }
}

#[test]
fn non_literal_element_is_not_a_literal_finding() {
    let source = "@SuppressWarnings(DEPRECATION)\nclass C {}\n";
    assert_eq!(flagged_lines(source, &[(1, 2)]), Vec::<u32>::new());
}

#[test]
fn lookalikes_in_strings_comments_and_chars_are_not_flagged() {
    let source = "class C {\n\
        String a = \"@SuppressWarnings(\\\"all\\\")\";\n\
        String b = \"\"\"\n            @SuppressWarnings(\"all\")\n            \"\"\";\n\
        // @SuppressWarnings(\"all\")\n\
        /* @SuppressWarnings(\"all\") */\n\
        char at = '@';\n\
        }\n";
    assert_eq!(flagged_lines(source, &[(1, 9)]), Vec::<u32>::new());
}

#[test]
fn similar_annotation_names_and_legacy_tool_forms_are_not_flagged() {
    for source in [
        "@SuppressWarningsFoo(\"all\")\nclass C {}\n",
        "@MySuppressWarnings(\"all\")\nclass C {}\n",
        "@SuppressFBWarnings(value = \"all\", justification = \"x\")\nclass C {}\n",
        "// NOPMD\nclass C {}\n",
        "/* CPD-OFF */\nclass C {}\n",
    ] {
        assert_eq!(
            flagged_lines(source, &[(1, 2)]),
            Vec::<u32>::new(),
            "source should not be flagged: {source}"
        );
    }
}

#[test]
fn suppression_on_unchanged_line_is_not_flagged() {
    let source = "@SuppressWarnings(\"all\")\nclass C {}\n";
    assert_eq!(flagged_lines(source, &[(2, 1)]), Vec::<u32>::new());
    assert_eq!(flagged_lines(source, &[]), Vec::<u32>::new());
    assert_eq!(flagged_lines(source, &[(1, 0)]), Vec::<u32>::new());
}

#[test]
fn multiple_changed_ranges_each_contribute() {
    let source = "@SuppressWarnings(\"all\")\nclass C {\n\
                  @SuppressWarnings(\"*\")\n\
                  void m() {}\n}\n";
    assert_eq!(flagged_lines(source, &[(1, 1), (3, 1)]), vec![1, 3]);
    assert_eq!(flagged_lines(source, &[(3, 1)]), vec![3]);
}

#[test]
fn malformed_sources_are_unfinished_not_clean() {
    for source in [
        "class C { String s = \"unterminated; }\n",
        "/* @SuppressWarnings(\"all\")\nclass C {}\n",
        "@SuppressWarnings({\"all\")\nclass C {}\n",
        "class C { String s = \"\"\"unterminated\n }\n",
        "@SuppressWarnings(value = )\nclass C {}\n",
    ] {
        let result = check_ranges(source, &[(1, 3)]);
        assert!(
            matches!(result, Err(JavaSuppressionError::Parse { .. })),
            "malformed source must error: {source}, got: {result:?}"
        );
    }
}

#[test]
fn invalid_range_start_is_an_error() {
    let result = check_ranges("@SuppressWarnings(\"all\")\nclass C {}\n", &[(0, 1)]);
    assert!(matches!(
        result,
        Err(JavaSuppressionError::InvalidRange { .. })
    ));
}

#[test]
fn findings_carry_the_caller_binding() {
    let binding = JavaSuppressionBinding {
        rule_id: "SUP-999",
        severity: "warning",
    };
    let ranges = [ChangedLineRange::new(1, 1)];
    let findings = check(
        "Sample.java",
        "@SuppressWarnings(\"all\")\nclass C {}\n",
        &ranges,
        &binding,
    )
    .expect("predicate should finish");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id, "SUP-999");
    assert_eq!(findings[0].severity, "warning");
}
