use super::{CppSuppressionBinding, CppSuppressionError, CppSuppressionFinding, check};
use crate::suppression::ChangedLineRange;

fn check_ranges(
    source: &str,
    ranges: &[(u32, u32)],
) -> Result<Vec<CppSuppressionFinding>, CppSuppressionError> {
    let binding = CppSuppressionBinding {
        rule_id: "SUP-001",
        severity: "error",
    };
    let ranges: Vec<ChangedLineRange> = ranges
        .iter()
        .map(|(start, count)| ChangedLineRange::new(*start, *count))
        .collect();
    check("native/core.cpp", source, &ranges, &binding)
}

fn flagged_lines(source: &str, ranges: &[(u32, u32)]) -> Vec<u32> {
    check_ranges(source, ranges)
        .unwrap_or_else(|err| panic!("predicate should finish for {source:?}: {err:?}"))
        .iter()
        .map(|finding| finding.line)
        .collect()
}

#[test]
fn bare_nolint_on_changed_line_is_flagged_at_directive_position() {
    let found = check_ranges("int x; // NOLINT\n", &[(1, 1)]).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].line, 1);
    // `int x; // ` is ten characters; the directive starts at 11.
    assert_eq!(found[0].column, 11);
    assert_eq!(found[0].path, "native/core.cpp");
}

#[test]
fn bare_nolint_in_block_comment_is_flagged() {
    let source = "int x; /* NOLINT */\n";
    assert_eq!(flagged_lines(source, &[(1, 1)]), vec![1]);
}

#[test]
fn named_checks_are_not_flagged() {
    for source in [
        "int x; // NOLINT(readability-identifier-naming)\n",
        "int x; // NOLINT( readability-identifier-naming , bugprone-* )\n",
        "int x; /* NOLINT(modernize-use-nullptr) */\n",
    ] {
        assert_eq!(
            flagged_lines(source, &[(1, 1)]),
            Vec::<u32>::new(),
            "{source:?}"
        );
    }
}

#[test]
fn star_list_is_broad_but_glob_list_is_named() {
    assert_eq!(flagged_lines("int x; // NOLINT(*)\n", &[(1, 1)]), vec![1]);
    assert_eq!(
        flagged_lines("int x; // NOLINT(other-check, *)\n", &[(1, 1)]),
        vec![1]
    );
    assert_eq!(
        flagged_lines("int x; // NOLINT(readability-*)\n", &[(1, 1)]),
        Vec::<u32>::new()
    );
}

#[test]
fn empty_attached_list_is_not_a_directive() {
    assert_eq!(
        flagged_lines("int x; // NOLINT()\n", &[(1, 1)]),
        Vec::<u32>::new()
    );
    assert_eq!(
        flagged_lines("int x; // NOLINT(  )\n", &[(1, 1)]),
        Vec::<u32>::new()
    );
}

#[test]
fn spaced_or_unterminated_list_counts_as_bare() {
    // A list separated from the name is trailing comment text
    // after a bare directive; an unterminated attached list is
    // likewise treated as bare.
    assert_eq!(
        flagged_lines("int x; // NOLINT (other-check)\n", &[(1, 1)]),
        vec![1]
    );
    assert_eq!(
        flagged_lines("int x; // NOLINT(other-check\n", &[(1, 1)]),
        vec![1]
    );
}

#[test]
fn nextline_forms_anchor_at_the_directive_line() {
    let source = "// NOLINTNEXTLINE\nint x;\n";
    assert_eq!(flagged_lines(source, &[(1, 1)]), vec![1]);
    // The covered line changed but the directive did not.
    assert_eq!(flagged_lines(source, &[(2, 1)]), Vec::<u32>::new());

    let named = "// NOLINTNEXTLINE(readability-identifier-naming)\nint x;\n";
    assert_eq!(flagged_lines(named, &[(1, 1), (2, 1)]), Vec::<u32>::new());

    let star = "// NOLINTNEXTLINE(*)\nint x;\n";
    assert_eq!(flagged_lines(star, &[(1, 1)]), vec![1]);
}

#[test]
fn begin_bare_or_star_is_flagged_at_begin_and_end_never_is() {
    let source = "// NOLINTBEGIN\nint x;\n// NOLINTEND\n";
    assert_eq!(flagged_lines(source, &[(1, 1)]), vec![1]);
    // A changed line inside the block does not anchor a finding
    // at the unchanged BEGIN, and changing END alone never fires.
    assert_eq!(flagged_lines(source, &[(2, 1)]), Vec::<u32>::new());
    assert_eq!(flagged_lines(source, &[(3, 1)]), Vec::<u32>::new());

    let named = "// NOLINTBEGIN(readability-identifier-naming)\nint x;\n\
                 // NOLINTEND(readability-identifier-naming)\n";
    assert_eq!(
        flagged_lines(named, &[(1, 1), (2, 1), (3, 1)]),
        Vec::<u32>::new()
    );

    let star = "// NOLINTBEGIN(*)\nint x;\n// NOLINTEND(*)\n";
    assert_eq!(flagged_lines(star, &[(1, 1)]), vec![1]);
}

#[test]
fn directive_shaped_text_in_literals_is_not_flagged() {
    assert_eq!(
        flagged_lines("const char* s = \"// NOLINT\";\n", &[(1, 1)]),
        Vec::<u32>::new()
    );
    assert_eq!(
        flagged_lines("const char* s = R\"(// NOLINT)\";\n", &[(1, 1)]),
        Vec::<u32>::new()
    );
    assert_eq!(
        flagged_lines("const char* s = R\"tag(// NOLINT )tag\";\n", &[(1, 1)]),
        Vec::<u32>::new()
    );
    assert_eq!(
        flagged_lines("const char* s = u8\"/* NOLINT */\";\n", &[(1, 1)]),
        Vec::<u32>::new()
    );
}

#[test]
fn literals_do_not_hide_a_following_real_comment() {
    let source = "char c = '/';\nconst char* s = \"a \\\" // not a comment\";\n\
                  int n = 1'000'000; // NOLINT\n";
    assert_eq!(flagged_lines(source, &[(3, 1)]), vec![3]);
}

#[test]
fn directive_shaped_code_and_lookalikes_are_not_flagged() {
    for source in [
        "int NOLINT = 1;\n",
        "int x; // nolint\n",
        "int x; // NOLINTFOO\n",
        "int x; // NOLINTED\n",
    ] {
        assert_eq!(
            flagged_lines(source, &[(1, 1)]),
            Vec::<u32>::new(),
            "{source:?}"
        );
    }
}

#[test]
fn directive_anywhere_in_comment_body_is_found() {
    assert_eq!(
        flagged_lines("int x; // note: NOLINT\n", &[(1, 1)]),
        vec![1]
    );
    // A later bare directive in the same comment still counts
    // after an earlier named one.
    assert_eq!(
        flagged_lines("int x; // NOLINT(other-check) NOLINT\n", &[(1, 1)]),
        vec![1]
    );
}

#[test]
fn block_comment_directive_anchors_at_its_physical_line() {
    let source = "/*\n * NOLINT\n */\nint x;\n";
    assert_eq!(flagged_lines(source, &[(2, 1)]), vec![2]);
    assert_eq!(flagged_lines(source, &[(1, 1)]), Vec::<u32>::new());
}

#[test]
fn spliced_line_comment_extends_over_the_continuation() {
    let source = "int x; // explanation \\\n    NOLINT\n";
    assert_eq!(flagged_lines(source, &[(2, 1)]), vec![2]);
}

#[test]
fn suppression_on_unchanged_line_is_not_flagged() {
    let source = "int x; // NOLINT\nint y;\n";
    assert_eq!(flagged_lines(source, &[(2, 1)]), Vec::<u32>::new());
    assert_eq!(flagged_lines(source, &[]), Vec::<u32>::new());
    assert_eq!(flagged_lines(source, &[(1, 0)]), Vec::<u32>::new());
}

#[test]
fn multiple_changed_ranges_each_contribute() {
    let source = "int x; // NOLINT\nint y;\nint z; // NOLINT(*)\n";
    assert_eq!(flagged_lines(source, &[(1, 1), (3, 1)]), vec![1, 3]);
    assert_eq!(flagged_lines(source, &[(3, 1)]), vec![3]);
}

#[test]
fn malformed_sources_are_unfinished_not_clean() {
    for source in [
        "int x; /* NOLINT\n",
        "const char* s = \"unterminated // NOLINT\n",
        "const char* s = R\"(unterminated // NOLINT\";\n",
        "char c = 'x;\n",
    ] {
        assert!(
            matches!(
                check_ranges(source, &[(1, 1)]),
                Err(CppSuppressionError::Parse { .. })
            ),
            "{source:?}"
        );
    }
}

#[test]
fn invalid_range_start_is_an_error() {
    let result = check_ranges("int x; // NOLINT\n", &[(0, 1)]);
    assert!(matches!(
        result,
        Err(CppSuppressionError::InvalidRange { .. })
    ));
}

#[test]
fn findings_carry_the_caller_binding() {
    let binding = CppSuppressionBinding {
        rule_id: "SUP-001",
        severity: "error",
    };
    let found = check(
        "native/core.cpp",
        "int x; // NOLINT\n",
        &[ChangedLineRange::new(1, 1)],
        &binding,
    )
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule_id, "SUP-001");
    assert_eq!(found[0].severity, "error");
    assert!(!found[0].message.is_empty());
}
