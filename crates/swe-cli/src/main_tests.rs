use super::*;

fn args(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

fn check_args(items: &[&str]) -> CheckArgs {
    match parse(&args(items)) {
        Ok(Command::Check(parsed)) => parsed,
        other => panic!("expected check command, got {other:?}"),
    }
}

#[test]
fn parses_changed_head_and_json() {
    let parsed = check_args(&["check", "--changed", "base", "--head", "head", "--json"]);
    assert_eq!(parsed.base, "base");
    assert_eq!(parsed.head.as_deref(), Some("head"));
    assert!(parsed.json);
    assert_eq!(parsed.scope_task, None);
    assert_eq!(parsed.scope_ref, None);
}

#[test]
fn protected_inputs_parses_with_full_oid_pair_and_review_flag() {
    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    let parsed = check_args(&[
        "check",
        "--changed",
        base,
        "--head",
        head,
        "--protected-inputs",
        "--protected-review-stdin",
        "--json",
    ]);
    assert_eq!(parsed.base, base);
    assert_eq!(parsed.head.as_deref(), Some(head));
    assert!(parsed.protected_inputs);
    assert!(parsed.protected_review_stdin);
    assert!(parsed.json);

    // A 64-hex pair parses too, and the review flag stays optional.
    let base64 = "a".repeat(64);
    let head64 = "b".repeat(64);
    let parsed = check_args(&[
        "check",
        "--changed",
        &base64,
        "--head",
        &head64,
        "--protected-inputs",
    ]);
    assert!(parsed.protected_inputs);
    assert!(!parsed.protected_review_stdin);
}

#[test]
fn protected_inputs_rejects_missing_head_and_non_full_oids() {
    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    for invocation in [
        args(&["check", "--changed", base, "--protected-inputs"]),
        args(&["check", "--head", head, "--protected-inputs"]),
        args(&[
            "check",
            "--changed",
            "main",
            "--head",
            head,
            "--protected-inputs",
        ]),
        args(&[
            "check",
            "--changed",
            base,
            "--head",
            "HEAD",
            "--protected-inputs",
        ]),
        args(&[
            "check",
            "--changed",
            "abc123",
            "--head",
            head,
            "--protected-inputs",
        ]),
        args(&[
            "check",
            "--changed",
            base,
            "--head",
            "abc123",
            "--protected-inputs",
        ]),
        args(&[
            "check",
            "--changed",
            base,
            "--head",
            head,
            "--protected-inputs",
            "--protected-inputs",
        ]),
    ] {
        assert!(parse(&invocation).is_err(), "{invocation:?}");
    }
}

#[test]
fn protected_review_stdin_alone_is_a_usage_error() {
    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    for invocation in [
        args(&[
            "check",
            "--changed",
            base,
            "--head",
            head,
            "--protected-review-stdin",
        ]),
        args(&["check", "--changed", base, "--protected-review-stdin"]),
    ] {
        let message = parse(&invocation).expect_err("lone review flag must be rejected");
        assert!(message.contains("--protected-inputs"), "{message}");
    }
    // Without protected mode the plain path still accepts short refs.
    let parsed = check_args(&["check", "--changed", "base", "--head", "head"]);
    assert!(!parsed.protected_inputs);
    assert!(!parsed.protected_review_stdin);
}

#[test]
fn parses_changed_with_scope_pair() {
    let parsed = check_args(&[
        "check",
        "--changed",
        "base",
        "--scope-task",
        "task-parser",
        "--scope-ref",
        "abc123",
    ]);
    assert_eq!(parsed.scope_task.as_deref(), Some("task-parser"));
    assert_eq!(parsed.scope_ref.as_deref(), Some("abc123"));
}

#[test]
fn scope_flags_must_come_as_a_pair() {
    for invocation in [
        args(&["check", "--changed", "base", "--scope-task", "task-parser"]),
        args(&["check", "--changed", "base", "--scope-ref", "abc123"]),
    ] {
        let message = parse(&invocation).expect_err("half a scope pair must be rejected");
        assert!(message.contains("together"), "{message}");
    }
}

#[test]
fn parses_scope_init_with_repeated_globs() {
    let parsed = parse(&args(&[
        "scope",
        "init",
        "--task",
        "task-parser",
        "--base",
        "main",
        "--plan",
        "plan.md",
        "--section",
        "Task scope",
        "--allow",
        "allowed/**",
        "--allow",
        "restricted/**",
        "--forbid",
        "restricted/**",
        "--criterion",
        "AC-1",
    ]));
    match parsed {
        Ok(Command::ScopeInit(parsed)) => {
            assert_eq!(parsed.task, "task-parser");
            assert_eq!(
                parsed.allow,
                vec!["allowed/**".to_string(), "restricted/**".to_string()]
            );
            assert_eq!(parsed.forbid, vec!["restricted/**".to_string()]);
            assert_eq!(parsed.criteria, vec!["AC-1".to_string()]);
        }
        other => panic!("expected scope init, got {other:?}"),
    }
}

#[test]
fn scope_init_requires_plan_section_allow_and_forbid() {
    for invocation in [
        args(&[
            "scope",
            "init",
            "--task",
            "t1",
            "--base",
            "main",
            "--plan",
            "plan.md",
            "--section",
            "S",
            "--allow",
            "a/**",
        ]),
        args(&[
            "scope",
            "init",
            "--task",
            "t1",
            "--base",
            "main",
            "--section",
            "S",
            "--allow",
            "a/**",
            "--forbid",
            "b/**",
        ]),
        args(&[
            "scope", "init", "--task", "t1", "--base", "main", "--plan", "plan.md", "--allow",
            "a/**", "--forbid", "b/**",
        ]),
    ] {
        assert!(parse(&invocation).is_err(), "{invocation:?}");
    }
}

#[test]
fn parses_scope_check_and_doctor() {
    match parse(&args(&[
        "scope",
        "check",
        "--task",
        "task-parser",
        "--scope-ref",
        "abc123",
        "--json",
    ])) {
        Ok(Command::ScopeCheck(parsed)) => {
            assert_eq!(parsed.task, "task-parser");
            assert_eq!(parsed.scope_ref, "abc123");
            assert!(parsed.json);
        }
        other => panic!("expected scope check, got {other:?}"),
    }
    match parse(&args(&[
        "doctor",
        "--catalog",
        "root",
        "--previous-catalog",
        "prev",
        "--counters",
        "stats.json",
        "--exceptions",
        "grants.toml",
        "--exceptions-ref",
        "abc123",
        "--json",
    ])) {
        Ok(Command::Doctor(parsed)) => {
            assert_eq!(parsed.catalog.as_deref(), Some("root"));
            assert_eq!(parsed.previous_catalog.as_deref(), Some("prev"));
            assert_eq!(parsed.counters.as_deref(), Some("stats.json"));
            assert_eq!(parsed.exceptions.as_deref(), Some("grants.toml"));
            assert_eq!(parsed.exceptions_ref.as_deref(), Some("abc123"));
            assert!(parsed.json);
        }
        other => panic!("expected doctor, got {other:?}"),
    }
    assert_eq!(
        parse(&args(&["doctor"])),
        Ok(Command::Doctor(DoctorArgs {
            catalog: None,
            previous_catalog: None,
            counters: None,
            exceptions: None,
            exceptions_ref: None,
            coverage: false,
            changed: None,
            head: None,
            json: false,
        }))
    );
    // The exceptions pair must be given together, either half alone fails.
    assert!(parse(&args(&["doctor", "--exceptions", "grants.toml"])).is_err());
    assert!(parse(&args(&["doctor", "--exceptions-ref", "abc123"])).is_err());
    // Coverage requires its pair; the pair requires coverage.
    assert!(parse(&args(&["doctor", "--coverage"])).is_err());
    assert!(parse(&args(&["doctor", "--changed", "base"])).is_err());
    assert!(parse(&args(&["doctor", "--head", "head"])).is_err());
    match parse(&args(&[
        "doctor",
        "--coverage",
        "--changed",
        "base",
        "--head",
        "head",
        "--json",
    ])) {
        Ok(Command::Doctor(parsed)) => {
            assert!(parsed.coverage);
            assert_eq!(parsed.changed.as_deref(), Some("base"));
            assert_eq!(parsed.head.as_deref(), Some("head"));
            assert!(parsed.json);
        }
        other => panic!("expected doctor coverage, got {other:?}"),
    }
}

#[test]
fn rejects_missing_and_unknown_arguments() {
    for invocation in [
        args(&[]),
        args(&["check"]),
        args(&["check", "--changed"]),
        args(&["check", "--head", "head"]),
        args(&["check", "--changed", "HEAD", "--unknown"]),
        args(&["check", "--changed", "HEAD", "extra"]),
        args(&["checked", "--changed", "HEAD"]),
        args(&["check", "--changed", "--json"]),
        args(&["scope"]),
        args(&["scope", "bogus"]),
        args(&["doctor", "--bogus"]),
        args(&["--bogus"]),
        args(&["--version", "extra"]),
        args(&["-V", "extra"]),
    ] {
        assert!(parse(&invocation).is_err(), "{invocation:?}");
    }
}

#[test]
fn rejects_repeated_options() {
    for invocation in [
        args(&["check", "--changed", "a", "--changed", "b"]),
        args(&["check", "--changed", "a", "--head", "h1", "--head", "h2"]),
        args(&["check", "--changed", "a", "--json", "--json"]),
        args(&[
            "check",
            "--changed",
            "a",
            "--scope-ref",
            "x",
            "--scope-ref",
            "y",
        ]),
        args(&["doctor", "--catalog", "a", "--catalog", "b"]),
        args(&[
            "scope",
            "check",
            "--task",
            "t",
            "--task",
            "u",
            "--scope-ref",
            "x",
        ]),
    ] {
        let message = parse(&invocation).expect_err("repeated option must be rejected");
        assert!(message.contains("repeated"), "{message}");
    }
}

#[test]
fn version_is_a_command_and_renders_the_package_version() {
    assert_eq!(parse(&args(&["--version"])), Ok(Command::Version));
    assert_eq!(parse(&args(&["-V"])), Ok(Command::Version));
    assert_eq!(
        version_string(),
        format!("aw-swe {}", env!("CARGO_PKG_VERSION"))
    );
    assert!(USAGE.contains("aw-swe --version"));
    assert!(USAGE.contains("aw-swe -V"));
}

#[test]
fn help_is_a_command() {
    assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
    assert!(USAGE.contains("scope init"));
    assert!(USAGE.contains("scope seam derive"));
    assert!(USAGE.contains("--scope-ref"));
    assert!(USAGE.contains("--plan <path>"));
    assert!(USAGE.contains("Exit codes"));
}
