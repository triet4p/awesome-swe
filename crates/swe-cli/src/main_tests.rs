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
fn parses_observer_batch_with_explicit_trusted_root() {
    let parsed = parse(&args(&["observer", "batch", "--root", "fixture-root"]))
        .expect("observer batch arguments are valid");
    assert_eq!(
        parsed,
        Command::ObserverBatch(observer::Args {
            root: "fixture-root".into()
        })
    );
}

#[test]
fn observer_batch_requires_one_root_and_has_scoped_help() {
    assert!(parse(&args(&["observer", "batch"])).is_err());
    assert!(
        parse(&args(&[
            "observer", "batch", "--root", "first", "--root", "second"
        ]))
        .is_err()
    );
    assert_eq!(
        parse(&args(&["observer", "batch", "--help"])),
        Ok(Command::HelpFor(usage::Section::ObserverBatch))
    );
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
fn gates_flag_requires_protected_inputs() {
    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    let parsed = check_args(&[
        "check",
        "--changed",
        base,
        "--head",
        head,
        "--protected-inputs",
        "--gates",
    ]);
    assert!(parsed.protected_inputs);
    assert!(parsed.gates);

    let plain = check_args(&["check", "--changed", "base"]);
    assert!(!plain.gates);

    for invocation in [
        args(&["check", "--changed", base, "--head", head, "--gates"]),
        args(&["check", "--changed", base, "--gates"]),
        args(&[
            "check",
            "--changed",
            base,
            "--head",
            head,
            "--protected-inputs",
            "--gates",
            "--gates",
        ]),
    ] {
        let message = parse(&invocation).expect_err("--gates misuse must be rejected");
        assert!(
            message.contains("--gates") || message.contains("--protected-inputs"),
            "{message}"
        );
    }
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
    let usage = usage::full_usage();
    assert!(usage.contains("aw-swe --version"));
    assert!(usage.contains("aw-swe -V"));
}

#[test]
fn help_is_a_command() {
    assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
    let usage = usage::full_usage();
    assert!(usage.contains("scope init"));
    assert!(usage.contains("scope seam derive"));
    assert!(usage.contains("--scope-ref"));
    assert!(usage.contains("--plan <path>"));
    assert!(usage.contains("observer batch --root <trusted-root>"));
    assert!(usage.contains("aw-swe preview --root <dir>"));
    assert!(usage.contains("Exit codes"));
}

#[test]
fn lane_help_prints_only_its_own_section() {
    struct Case {
        path: &'static [&'static str],
        section: usage::Section,
        headings: &'static [&'static str],
        flag: &'static str,
        exit_marker: &'static str,
    }
    let cases = [
        Case {
            path: &["check"],
            section: usage::Section::Check,
            headings: &["check:"],
            flag: "--changed <base>",
            exit_marker: "0 pass, 1 a required run completed",
        },
        Case {
            path: &["scope"],
            section: usage::Section::Scope,
            headings: &["scope init:", "scope check:", "scope seam derive:"],
            flag: "--plan <path>",
            exit_marker: "0 created, 2 not created",
        },
        Case {
            path: &["scope", "init"],
            section: usage::Section::ScopeInit,
            headings: &["scope init:"],
            flag: "--plan <path>",
            exit_marker: "0 created, 2 not created",
        },
        Case {
            path: &["scope", "check"],
            section: usage::Section::ScopeCheck,
            headings: &["scope check:"],
            flag: "Standalone scope check never runs Ruff.",
            exit_marker: "0 pass, 1 a required run completed",
        },
        Case {
            path: &["scope", "seam"],
            section: usage::Section::ScopeSeam,
            headings: &["scope seam derive:"],
            flag: "--from <base>..<head>",
            exit_marker: "0 draft created, 2 not created",
        },
        Case {
            path: &["scope", "seam", "derive"],
            section: usage::Section::ScopeSeamDerive,
            headings: &["scope seam derive:"],
            flag: "--from <base>..<head>",
            exit_marker: "0 draft created, 2 not created",
        },
        Case {
            path: &["doctor"],
            section: usage::Section::Doctor,
            headings: &["doctor:"],
            flag: "--catalog <root>",
            exit_marker: "0 only notes/warnings",
        },
        Case {
            path: &["audit"],
            section: usage::Section::Audit,
            headings: &["audit:"],
            flag: "--metrics",
            exit_marker: "0 metrics reported",
        },
        Case {
            path: &["plugin"],
            section: usage::Section::Plugin,
            headings: &["plugin test:"],
            flag: "trusted local code",
            exit_marker: "0 valid, 1 the plugin failed",
        },
        Case {
            path: &["plugin", "test"],
            section: usage::Section::PluginTest,
            headings: &["plugin test:"],
            flag: "trusted local code",
            exit_marker: "0 valid, 1 the plugin failed",
        },
        Case {
            path: &["skills"],
            section: usage::Section::Skills,
            headings: &["skills install:", "skills status:"],
            flag: "--source <dir>",
            exit_marker: "0 installed, 2 not installed",
        },
        Case {
            path: &["skills", "install"],
            section: usage::Section::SkillsInstall,
            headings: &["skills install:"],
            flag: "--source <dir>",
            exit_marker: "0 installed, 2 not installed",
        },
        Case {
            path: &["skills", "status"],
            section: usage::Section::SkillsStatus,
            headings: &["skills status:"],
            flag: ".aw-swe-skills.json marker",
            exit_marker: "0 clean (every marker-listed file matches)",
        },
        Case {
            path: &["receipt"],
            section: usage::Section::Receipt,
            headings: &["receipt capture:", "receipt verify:"],
            flag: "--view <view>",
            exit_marker: "0 receipt printed, 2 incomplete",
        },
        Case {
            path: &["receipt", "capture"],
            section: usage::Section::ReceiptCapture,
            headings: &["receipt capture:"],
            flag: "--view <view>",
            exit_marker: "0 receipt printed, 2 incomplete",
        },
        Case {
            path: &["receipt", "verify"],
            section: usage::Section::ReceiptVerify,
            headings: &["receipt verify:"],
            flag: "--phase <phase>",
            exit_marker: "0 candidate matches (pass)",
        },
        Case {
            path: &["observer"],
            section: usage::Section::ObserverBatch,
            headings: &["observer batch:"],
            flag: "--root <trusted-root>",
            exit_marker: "0 fresh Git observation emitted",
        },
        Case {
            path: &["observer", "batch"],
            section: usage::Section::ObserverBatch,
            headings: &["observer batch:"],
            flag: "--root <trusted-root>",
            exit_marker: "0 fresh Git observation emitted",
        },
        Case {
            path: &["preview"],
            section: usage::Section::Preview,
            headings: &["preview:"],
            flag: "--root <dir>",
            exit_marker: "0 read-only preview report emitted",
        },
        Case {
            path: &["plan"],
            section: usage::Section::Plan,
            headings: &["plan:"],
            flag: "--boundary <name>",
            exit_marker: "0 plan formed/read (never a code pass)",
        },
        Case {
            path: &["catalog"],
            section: usage::Section::CatalogInit,
            headings: &["catalog init:"],
            flag: "--trigger <t,t,...>",
            exit_marker: "0 vendored (files written or unchanged",
        },
        Case {
            path: &["catalog", "init"],
            section: usage::Section::CatalogInit,
            headings: &["catalog init:"],
            flag: "--only <id,id,...>",
            exit_marker: "0 vendored (files written or unchanged",
        },
    ];
    const ALL_HEADINGS: &[&str] = &[
        "check:",
        "scope init:",
        "scope check:",
        "scope seam derive:",
        "doctor:",
        "audit:",
        "observer batch:",
        "preview:",
        "plan:",
        "plugin test:",
        "skills install:",
        "skills status:",
        "receipt capture:",
        "receipt verify:",
        "catalog init:",
    ];
    fn has_heading(text: &str, heading: &str) -> bool {
        text.lines().any(|line| line == heading)
    }
    fn aw_swe_binary() -> std::path::PathBuf {
        let exe = std::env::current_exe().expect("current test executable");
        for ancestor in exe.ancestors() {
            let mut binary = ancestor.join("aw-swe");
            if let Some(extension) = exe.extension() {
                binary.set_extension(extension);
            }
            if binary.is_file() {
                return binary;
            }
        }
        panic!("aw-swe binary not found beside test executable {exe:?}");
    }
    for case in &cases {
        for token in ["--help", "-h", "help"] {
            let mut argv: Vec<&str> = case.path.to_vec();
            argv.push(token);
            assert_eq!(
                parse(&args(&argv)),
                Ok(Command::HelpFor(case.section)),
                "{argv:?}"
            );
            let text = usage::help_for(case.section);
            for heading in case.headings {
                assert!(has_heading(&text, heading), "{argv:?} missing {heading}");
            }
            for heading in ALL_HEADINGS {
                if !case.headings.contains(heading) {
                    assert!(
                        !has_heading(&text, heading),
                        "{argv:?} unexpectedly contains {heading}"
                    );
                }
            }
            assert!(text.contains(case.flag), "{argv:?} missing {}", case.flag);
            assert!(text.contains("Exit codes:"), "{argv:?} missing Exit codes:");
            assert!(
                text.contains(case.exit_marker),
                "{argv:?} missing exit marker {}",
                case.exit_marker
            );
            let output = std::process::Command::new(aw_swe_binary())
                .args(&argv)
                .output()
                .expect("run aw-swe");
            assert_eq!(
                output.status.code(),
                Some(0),
                "{argv:?} status {:?}",
                output.status
            );
            let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
            assert!(output.stderr.is_empty(), "{argv:?} stderr not empty");
            for heading in case.headings {
                assert!(has_heading(&stdout, heading), "{argv:?} missing {heading}");
            }
            assert!(stdout.contains(case.flag), "{argv:?} missing {}", case.flag);
        }
    }
    // Top-level help still prints the full usage text.
    for token in ["--help", "-h", "help"] {
        assert_eq!(parse(&args(&[token])), Ok(Command::Help));
        let output = std::process::Command::new(aw_swe_binary())
            .arg(token)
            .output()
            .expect("run aw-swe");
        assert_eq!(output.status.code(), Some(0), "{token} status");
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(stdout, format!("{}\n", usage::full_usage()));
        for heading in ALL_HEADINGS {
            assert!(has_heading(&stdout, heading), "{token} missing {heading}");
        }
        assert!(
            stdout.contains("Exit codes:"),
            "{token} missing Exit codes:"
        );
    }
    // A help token with extra arguments stays a usage error.
    for argv in [
        vec!["--help", "extra"],
        vec!["check", "--help", "extra"],
        vec!["doctor", "--help", "extra"],
        vec!["audit", "--help", "extra"],
        vec!["plugin", "test", "--help", "extra"],
        vec!["scope", "seam", "derive", "--help", "extra"],
        vec!["receipt", "verify", "--help", "extra"],
        vec!["catalog", "init", "--help", "extra"],
    ] {
        assert!(parse(&args(&argv)).is_err(), "{argv:?} must be rejected");
    }
}
