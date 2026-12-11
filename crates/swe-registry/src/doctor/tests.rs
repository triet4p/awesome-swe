use super::*;
use crate::record::{Precedence, Severity};
use std::time::{SystemTime, UNIX_EPOCH};

const GATE: &str = "binding = { gate = \"pre-commit\", required = true, severity = \"error\" }\n";
fn tpl(
    id: &str,
    status: &str,
    verifier: &str,
    binding: &str,
    fixtures: &str,
    extra: &str,
) -> String {
    format!(
        "id = \"{id}\"\nversion = 1\nkind = \"hard\"\nclaim = \"c\"\ntrigger = [\"python\"]\n\
        applies = {{ include = [\"**/*.py\"] }}\nverifier = \"{verifier}\"\npredicate = \"p\"\n\
        {binding}precedence = \"floor\"\nverdict = \"code\"\nbypass = []\n{fixtures}\
        evidence = []\nstatus = \"{status}\"\nowner = \"o\"\n{extra}"
    )
}
fn active(id: &str, verifier: &str) -> String {
    tpl(
        id,
        "active",
        verifier,
        GATE,
        &format!("fixtures = {{ red = \"fixtures/{id}/red\", green = \"fixtures/{id}/green\" }}\n"),
        "",
    )
}
fn src(name: &str, text: String) -> CatalogSource {
    CatalogSource {
        name: name.into(),
        text,
    }
}
fn rec(text: &str) -> RuleRecord {
    parse_record("x.toml", text).record.expect("valid record")
}
fn lenient() -> DoctorOptions {
    DoctorOptions {
        check_all_verifiers_bound: false,
        ..Default::default()
    }
}
fn good_receipt(id: &str) -> FixtureReceipt {
    FixtureReceipt {
        rule_id: id.into(),
        red_complete: true,
        red_fired: true,
        green_complete: true,
        green_fired: false,
    }
}
fn ctx(
    receipts: Vec<FixtureReceipt>,
    retirement: Vec<RetirementEvidence>,
    active_ids: &[&str],
) -> TransitionContext {
    TransitionContext {
        known_verifiers: KNOWN_VERIFIERS.iter().map(|s| s.to_string()).collect(),
        receipts,
        retirement_evidence: retirement,
        active_rule_ids: active_ids.iter().map(|s| s.to_string()).collect(),
    }
}

#[test]
fn catalog_lint_identifies_duplicate_orphan_unbound_missing_and_orphan_check() {
    let sources = vec![
        src("a.toml", active("SUP-001", VERIFIER_SUPPRESSION)),
        src("b.toml", active("SUP-001", VERIFIER_SUPPRESSION)),
        src("c.toml", active("ZZZ-9", "check:nope/missing")),
        src(
            "d.toml",
            tpl(
                "SCP-001",
                "active",
                VERIFIER_SCOPE,
                "binding = { required = false, severity = \"error\" }\n",
                "fixtures = { red = \"fixtures/SCP-001/red\", green = \"fixtures/SCP-001/green\" }\n",
                "",
            ),
        ),
        src(
            "e.toml",
            tpl(
                "NOP-1",
                "active",
                VERIFIER_SCOPE,
                GATE,
                "fixtures = { red = \"fixtures/NOP-1/red\" }\n",
                "",
            ),
        ),
        src(
            "f.toml",
            tpl(
                "NOP-2",
                "draft",
                VERIFIER_SCOPE,
                GATE,
                "fixtures = { red = \"fixtures/NOP-2/red\" }\n",
                "",
            ),
        ),
    ];
    let report = lint_catalog_sources(&sources, &lenient());
    for code in ["duplicate-id", "orphan-rule", "unbound", "missing-fixture"] {
        assert!(report.has_code(code), "{code}: {:?}", report.diagnostics);
    }
    // Draft missing green is not flagged; active missing green is.
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == "missing-fixture" && d.rule_id.as_deref() == Some("NOP-2")),
        "{:?}",
        report.diagnostics
    );
    assert_eq!(report.exit_code(), 1);

    let strict = lint_catalog_sources(
        &[src("a.toml", active("SUP-001", VERIFIER_SUPPRESSION))],
        &DoctorOptions::default(),
    );
    assert!(strict.has_code("orphan-check"), "{:?}", strict.diagnostics);

    // Snapshot existence: green/ absent from the supplied set.
    let mut with_paths = lenient();
    with_paths.existing_paths = Some(["fixtures/NOP-3/red".to_string()].into_iter().collect());
    let absent = lint_catalog_sources(
        &[src("x.toml", active("NOP-3", VERIFIER_SCOPE))],
        &with_paths,
    );
    assert!(
        absent.has_code("missing-fixture"),
        "{:?}",
        absent.diagnostics
    );
    with_paths.existing_paths = Some(
        [
            "fixtures/NOP-3/red/f.txt".to_string(),
            "fixtures/NOP-3/green/f.txt".to_string(),
        ]
        .into_iter()
        .collect(),
    );
    let present = lint_catalog_sources(
        &[src("x.toml", active("NOP-3", VERIFIER_SCOPE))],
        &with_paths,
    );
    assert!(
        !present.has_code("missing-fixture"),
        "{:?}",
        present.diagnostics
    );
}

#[test]
fn unknown_key_never_masks_errors_and_dead_is_only_a_warning() {
    let mut dup = active("SUP-001", VERIFIER_SUPPRESSION);
    dup.push_str("surprise = 1\n");
    let report = lint_catalog_sources(
        &[
            src("a.toml", dup),
            src("b.toml", active("SUP-001", VERIFIER_SUPPRESSION)),
        ],
        &lenient(),
    );
    assert!(
        report.has_code("unknown-key") && report.has_code("duplicate-id"),
        "{:?}",
        report.diagnostics
    );
    assert_eq!(report.exit_code(), 1);

    let only_unknown = format!("{}surprise = 1\n", active("SUP-001", VERIFIER_SUPPRESSION));
    let report = lint_catalog_sources(&[src("a.toml", only_unknown)], &lenient());
    assert!(report.has_code("unknown-key") && !report.has_errors() && report.exit_code() == 0);

    let dead = tpl("OLD-1", "dead", VERIFIER_SCOPE, GATE, "fixtures = {}\n", "");
    let report = lint_catalog_sources(&[src("x.toml", dead)], &lenient());
    assert!(
        report.has_code("dead") && report.exit_code() == 0,
        "{:?}",
        report.diagnostics
    );
}

#[test]
fn precedence_conflict_in_catalog_and_visible_downgrade_on_spans() {
    let same = lint_catalog_sources(
        &[
            src("a.toml", active("SUP-001", VERIFIER_SUPPRESSION)),
            src("b.toml", active("SUP-002", VERIFIER_SUPPRESSION)),
        ],
        &lenient(),
    );
    assert!(
        same.has_code("precedence-conflict"),
        "{:?}",
        same.diagnostics
    );
    let diff_verifier = lint_catalog_sources(
        &[
            src("a.toml", active("SUP-001", VERIFIER_SUPPRESSION)),
            src("b.toml", active("SCP-001", VERIFIER_SCOPE)),
        ],
        &lenient(),
    );
    assert!(
        !diff_verifier.has_code("precedence-conflict"),
        "{:?}",
        diff_verifier.diagnostics
    );

    let finding = |rule: &str, span: &str, p: Precedence| SpanFinding {
        rule_id: rule.into(),
        span: span.into(),
        precedence: p,
    };
    let res = resolve_spans(&[
        finding("A", "s1", Precedence::Floor),
        finding("B", "s1", Precedence::Default),
        finding("C", "s2", Precedence::Project),
        finding("D", "s2", Precedence::Project),
    ]);
    assert_eq!(
        res.winners
            .iter()
            .map(|f| f.rule_id.as_str())
            .collect::<Vec<_>>(),
        ["A"]
    );
    assert_eq!(
        res.advisories
            .iter()
            .map(|f| f.rule_id.as_str())
            .collect::<Vec<_>>(),
        ["B", "C", "D"]
    );
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.code == "precedence-conflict"
                && d.severity == Severity::Error
                && d.message.contains("s2")),
        "{:?}",
        res.diagnostics
    );
}

#[test]
fn promotion_requires_resolved_binding_and_complete_correct_receipt() {
    let draft = rec(&tpl(
        "SUP-001",
        "draft",
        VERIFIER_SUPPRESSION,
        GATE,
        "fixtures = { red = \"fixtures/SUP-001/red\", green = \"fixtures/SUP-001/green\" }\n",
        "",
    ));
    let active_rec = rec(&active("SUP-001", VERIFIER_SUPPRESSION));
    assert!(
        !validate_transition(&draft, &active_rec, &ctx(vec![], vec![], &[])).is_empty(),
        "missing receipt must refuse"
    );
    for bad in [
        FixtureReceipt {
            red_fired: false,
            ..good_receipt("SUP-001")
        },
        FixtureReceipt {
            green_fired: true,
            ..good_receipt("SUP-001")
        },
        FixtureReceipt {
            red_complete: false,
            ..good_receipt("SUP-001")
        },
        FixtureReceipt {
            green_complete: false,
            ..good_receipt("SUP-001")
        },
        good_receipt("OTHER"),
    ] {
        assert!(
            !validate_transition(&draft, &active_rec, &ctx(vec![bad.clone()], vec![], &[]))
                .is_empty(),
            "receipt {bad:?} must refuse"
        );
    }
    assert!(
        validate_transition(
            &draft,
            &active_rec,
            &ctx(vec![good_receipt("SUP-001")], vec![], &[])
        )
        .is_empty()
    );
    let orphan = rec(&tpl(
        "SUP-001",
        "active",
        "check:nope/x",
        GATE,
        "fixtures = { red = \"fixtures/SUP-001/red\", green = \"fixtures/SUP-001/green\" }\n",
        "",
    ));
    assert!(
        !validate_transition(
            &draft,
            &orphan,
            &ctx(vec![good_receipt("SUP-001")], vec![], &[])
        )
        .is_empty()
    );
}

#[test]
fn supersession_death_reactivation_and_disappearance() {
    let active_a = rec(&active("SUP-001", VERIFIER_SUPPRESSION));
    let deprecated = |extra: &str| {
        rec(&tpl(
            "SUP-001",
            "deprecated",
            VERIFIER_SUPPRESSION,
            GATE,
            "fixtures = { red = \"fixtures/SUP-001/red\", green = \"fixtures/SUP-001/green\" }\n",
            extra,
        ))
    };
    let sctx = ctx(vec![], vec![], &["OTHER-1"]);
    for bad in [
        deprecated(""),
        deprecated("superseded_by = \"SUP-001\"\n"),
        deprecated("superseded_by = \"NOPE-9\"\n"),
    ] {
        assert!(!validate_transition(&active_a, &bad, &sctx).is_empty());
    }
    assert!(
        validate_transition(
            &active_a,
            &deprecated("superseded_by = \"OTHER-1\"\n"),
            &sctx
        )
        .is_empty()
    );

    let dead = rec(&tpl(
        "SUP-001",
        "dead",
        VERIFIER_SUPPRESSION,
        GATE,
        "fixtures = { red = \"fixtures/SUP-001/red\", green = \"fixtures/SUP-001/green\" }\n",
        "",
    ));
    assert!(
        !validate_transition(
            &active_a,
            &dead,
            &ctx(vec![], vec![RetirementEvidence::new("SUP-001", 9)], &[])
        )
        .is_empty()
    );
    assert!(
        validate_transition(
            &active_a,
            &dead,
            &ctx(vec![], vec![RetirementEvidence::new("SUP-001", 10)], &[])
        )
        .is_empty()
    );

    // No re-activation; draft cannot jump to dead; active cannot vanish silently.
    assert!(
        !validate_transition(
            &deprecated("superseded_by = \"OTHER-1\"\n"),
            &active_a,
            &sctx
        )
        .is_empty()
    );
    let draft = rec(&tpl(
        "SUP-001",
        "draft",
        VERIFIER_SUPPRESSION,
        GATE,
        "fixtures = {}\n",
        "",
    ));
    assert!(!validate_transition(&draft, &dead, &sctx).is_empty());
    let gone = validate_against_previous(std::slice::from_ref(&active_a), &[], &sctx);
    assert!(
        gone.iter().any(|d| d.code == "invalid-transition"),
        "{gone:?}"
    );
    assert!(validate_against_previous(&[draft], &[], &sctx).is_empty());
    let previous = [active_a.clone()];
    assert!(validate_against_previous(&previous, &[active_a], &sctx).is_empty());
}

#[test]
fn grant_shape_is_shape_only_and_each_field_is_required() {
    const GOOD: &str = "grants = [ { rule = \"SUP-001\", target = \"src/x.py\", \
        rationale = \"why\", expiry = \"2027-01-31\", approval = \"me\" } ]\n";
    let diags = validate_grant_shape(GOOD);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "shape-valid" && !d.is_error()),
        "{diags:?}"
    );
    assert!(grant_shape_valid(GOOD));
    for field in ["rule", "target", "rationale", "expiry", "approval"] {
        let renamed = GOOD.replace(&format!("{field} ="), &format!("{field}_x ="));
        let diags = validate_grant_shape(&renamed);
        assert!(
            diags.iter().any(|d| d.code == "invalid-grant-shape"
                && d.path.as_deref() == Some(format!("grants[0].{field}").as_str())),
            "missing {field}: {diags:?}"
        );
        assert!(!grant_shape_valid(&renamed));
    }
    for bad in [
        GOOD.replace("approval = \"me\"", "approval = 3"),
        GOOD.replace("2027-01-31", "not-a-date"),
        GOOD.replace("2027-01-31", "2027-13-01"),
        GOOD.replace("2027-01-31", "2027-02-30"),
        GOOD.replace("2027-01-31", "2023-02-29"),
        String::new(),
    ] {
        assert!(
            !grant_shape_valid(&bad)
                && validate_grant_shape(&bad)
                    .iter()
                    .any(|d| d.code == "invalid-grant-shape"),
            "{bad:?}"
        );
    }
    assert!(grant_shape_valid(&GOOD.replace("2027-01-31", "2024-02-29")));
    assert!(grant_shape_valid(
        &GOOD.replace("2027-01-31", "2027-01-31T10:00:00Z")
    ));
    assert!(grant_shape_valid(
        "rule = \"R\"\ntarget = \"t\"\nrationale = \"r\"\nexpiry = \"2027-01-01\"\napproval = \"a\"\n"
    ));
}

#[test]
fn lint_catalog_at_reads_a_snapshot_without_mutating_it() {
    let uniq = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("swe-registry-doctor-test-{uniq}"));
    let rules = root.join("rules");
    fs::create_dir_all(&rules).expect("rules dir");
    fs::create_dir_all(root.join("fixtures/SUP-001/red")).expect("red");
    fs::create_dir_all(root.join("fixtures/SUP-001/green")).expect("green");
    let text = active("SUP-001", VERIFIER_SUPPRESSION);
    fs::write(rules.join("SUP-001.toml"), &text).expect("write rule");

    let report = lint_catalog_at(&root, &lenient());
    assert!(!report.has_errors(), "{:?}", report.diagnostics);
    assert_eq!(
        fs::read_to_string(rules.join("SUP-001.toml")).expect("re-read"),
        text
    );

    fs::remove_dir_all(root.join("fixtures/SUP-001/green")).expect("remove green");
    let report = lint_catalog_at(&root, &lenient());
    assert!(
        report.has_code("missing-fixture"),
        "{:?}",
        report.diagnostics
    );
    let _ = fs::remove_dir_all(&root);
}
