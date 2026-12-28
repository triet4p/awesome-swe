use super::*;

fn suggestion() -> ProfileSuggestion {
    ProfileSuggestion {
        profile: Profile::Balanced,
        reason: "mixed Python and Rust facts detected".to_string(),
    }
}

fn input<'a>(local: Option<&'a str>, proposal: Option<&'a str>) -> ProfileResolutionInput<'a> {
    ProfileResolutionInput {
        suggestion: suggestion(),
        local_config: local,
        head_proposal: proposal,
        required_obligations: vec!["CFG-001".to_string(), "DEP-004".to_string()],
    }
}

const MINIMAL: &str = "\
profile = \"strict\"

[automation]
agent = true
git = true

[quality]
architecture = \"strict\"
testing = \"balanced\"
documentation = \"advisory\"
";

#[test]
fn missing_file_and_key_use_suggestion_with_reason() {
    let missing_file = resolve(input(None, None));
    assert_eq!(missing_file.default_in_use, Profile::DEFAULT_IN_USE);
    assert_eq!(missing_file.default_in_use, Profile::Balanced);
    assert_eq!(
        missing_file.local.resolution,
        ConfigResolution::Missing(MissingReason::FileMissing)
    );
    assert!(missing_file.local_invalid().is_none());
    assert_eq!(missing_file.authority, AuthorityEffect::NoAuthorityGranted);
    assert_eq!(
        missing_file.required_obligations,
        vec!["CFG-001", "DEP-004"]
    );

    let intent = missing_file.effective_intent.expect("suggested intent");
    assert_eq!(intent.profile.value, Profile::Balanced);
    let IntentSource::Suggested(profile_reason) = &intent.profile.source else {
        panic!("missing file must use suggested profile with reason");
    };
    assert!(profile_reason.contains("`.swe/config.toml` is absent"));
    assert!(profile_reason.contains("mixed Python and Rust facts detected"));
    assert!(!intent.automation.agent.value);
    assert!(!intent.automation.git.value);
    assert!(matches!(
        intent.automation.agent.source,
        IntentSource::Suggested(_)
    ));
    assert_eq!(intent.quality.architecture.value, QualityLevel::Balanced);
    assert_eq!(intent.quality.documentation.value, QualityLevel::Advisory);
    assert!(matches!(
        intent.quality.architecture.source,
        IntentSource::Suggested(_)
    ));

    let empty_file = resolve(input(Some(""), None));
    assert_eq!(
        empty_file.local.resolution,
        ConfigResolution::Missing(MissingReason::ProfileKeyMissing)
    );
    assert!(matches!(empty_file.local_invalid(), None));
    let empty_intent = empty_file.effective_intent.expect("suggested intent");
    assert_eq!(empty_intent.profile.value, Profile::Balanced);
    let IntentSource::Suggested(reason) = &empty_intent.profile.source else {
        panic!("missing profile key must carry a reason");
    };
    assert!(reason.contains("`profile` key is absent"));
    assert!(reason.contains("mixed Python and Rust facts detected"));

    let partial = resolve(input(Some("profile = \"strict\"\n"), None));
    let partial_intent = partial.effective_intent.expect("partial intent");
    assert_eq!(partial_intent.profile.value, Profile::Strict);
    assert_eq!(
        partial_intent.profile.source,
        IntentSource::Declared("profile")
    );
    assert_eq!(
        partial_intent.quality.architecture.value,
        QualityLevel::Strict
    );
    let IntentSource::Suggested(section_reason) = &partial_intent.automation.agent.source else {
        panic!("absent automation section must use suggestion with reason");
    };
    assert!(section_reason.contains("`[automation]` section is absent"));
    assert!(section_reason.contains("mixed Python and Rust facts detected"));

    let partial_quality = resolve(input(
        Some("profile = \"balanced\"\n[quality]\ndocumentation = \"strict\"\n"),
        None,
    ));
    let quality_intent = partial_quality
        .effective_intent
        .expect("partial quality intent");
    assert_eq!(
        quality_intent.quality.documentation.value,
        QualityLevel::Strict
    );
    assert_eq!(
        quality_intent.quality.documentation.source,
        IntentSource::Declared("quality.documentation")
    );
    let IntentSource::Suggested(key_reason) = &quality_intent.quality.testing.source else {
        panic!("absent quality key must use suggestion with reason");
    };
    assert!(key_reason.contains("`quality.testing` key is absent"));
    assert!(key_reason.contains("mixed Python and Rust facts detected"));
}

#[test]
fn valid_choice_changes_preview_intent_without_granting_authority() {
    let strict = resolve(input(Some(MINIMAL), None));
    let lightweight = resolve(input(
        Some("profile = \"lightweight\"\n[automation]\nagent = false\ngit = false\n"),
        None,
    ));

    let strict_intent = strict.effective_intent.as_ref().expect("strict intent");
    let light_intent = lightweight
        .effective_intent
        .as_ref()
        .expect("lightweight intent");
    assert_eq!(strict_intent.profile.value, Profile::Strict);
    assert_eq!(strict_intent.automation.agent.value, true);
    assert_eq!(strict_intent.automation.git.value, true);
    assert_eq!(
        strict_intent.quality.architecture.value,
        QualityLevel::Strict
    );
    assert_eq!(strict_intent.quality.testing.value, QualityLevel::Balanced);
    assert_eq!(
        strict_intent.quality.documentation.value,
        QualityLevel::Advisory
    );
    assert_eq!(
        strict_intent.quality.documentation.source,
        IntentSource::Declared("quality.documentation")
    );
    assert_eq!(light_intent.profile.value, Profile::Lightweight);
    assert!(!light_intent.automation.agent.value);
    assert_eq!(
        light_intent.quality.architecture.value,
        QualityLevel::Advisory
    );
    assert_ne!(strict_intent, light_intent);

    assert_eq!(strict.default_in_use, Profile::Balanced);
    assert_eq!(lightweight.default_in_use, Profile::Balanced);
    assert_eq!(strict.authority, AuthorityEffect::NoAuthorityGranted);
    assert_eq!(lightweight.authority, AuthorityEffect::NoAuthorityGranted);
    assert_eq!(
        strict.required_obligations,
        lightweight.required_obligations
    );
    assert_eq!(strict.required_obligations, vec!["CFG-001", "DEP-004"]);
    assert!(strict.local_invalid().is_none());
}

#[test]
fn typo_duplicate_and_wrong_type_are_explicit_invalid_not_omitted() {
    let cases: &[(&str, ConfigErrorKind, &str)] = &[
        (
            "profiles = \"strict\"\n",
            ConfigErrorKind::UnknownKey,
            "profiles",
        ),
        (
            "[automations]\nagent = true\n",
            ConfigErrorKind::UnknownKey,
            "automations",
        ),
        (
            "[automation]\nagnt = true\n",
            ConfigErrorKind::UnknownKey,
            "automation.agnt",
        ),
        (
            "[quality]\ndocumention = \"strict\"\n",
            ConfigErrorKind::UnknownKey,
            "quality.documention",
        ),
        (
            "profile = \"strict\"\nprofile = \"lightweight\"\n",
            ConfigErrorKind::DuplicateKey,
            "profile",
        ),
        (
            "[automation]\nagent = true\nagent = false\n",
            ConfigErrorKind::DuplicateKey,
            "agent",
        ),
        (
            "[quality]\ntesting = \"balanced\"\ntesting = \"strict\"\n",
            ConfigErrorKind::DuplicateKey,
            "testing",
        ),
        ("profile = 7\n", ConfigErrorKind::WrongType, "profile"),
        (
            "[automation]\nagent = \"true\"\n",
            ConfigErrorKind::WrongType,
            "automation.agent",
        ),
        (
            "quality = \"strict\"\n",
            ConfigErrorKind::WrongType,
            "quality",
        ),
        (
            "automation = true\n",
            ConfigErrorKind::WrongType,
            "automation",
        ),
        (
            "profile = \"relaxed\"\n",
            ConfigErrorKind::UnknownValue,
            "profile",
        ),
        (
            "[quality]\narchitecture = \"super-strict\"\n",
            ConfigErrorKind::UnknownValue,
            "quality.architecture",
        ),
        ("profile = [", ConfigErrorKind::MalformedToml, ""),
    ];

    for (text, kind, key) in cases {
        let resolution = resolve(input(Some(text), None));
        let diagnostic = resolution
            .local_invalid()
            .unwrap_or_else(|| panic!("expected explicit invalid for {text:?}"));
        assert_eq!(diagnostic.kind, *kind, "case {text:?}");
        assert_eq!(diagnostic.key, *key, "case {text:?}");
        assert_eq!(diagnostic.source, ConfigSource::LOCAL);
        assert_eq!(
            resolution.local.resolution,
            ConfigResolution::Invalid(diagnostic.clone())
        );
        assert!(
            resolution.effective_intent.is_none(),
            "invalid config must never fall back to a fake omitted intent: {text:?}"
        );
        assert_eq!(resolution.required_obligations, vec!["CFG-001", "DEP-004"]);
        assert_eq!(resolution.authority, AuthorityEffect::NoAuthorityGranted);
        let display = diagnostic.to_string();
        assert!(display.contains(".swe/config.toml"));
        assert!(display.contains(diagnostic.action));
        assert!(
            !display.contains(text),
            "diagnostic repeated raw TOML: {display}"
        );
        assert!(
            !display.contains("super-strict") && !display.contains("relaxed"),
            "diagnostic leaked an arbitrary value: {display}"
        );
    }
}

#[test]
fn local_source_and_head_proposal_stay_separate() {
    let local = "profile = \"lightweight\"\n[automation]\nagent = false\ngit = false\n";
    let proposal = MINIMAL;
    let resolution = resolve(input(Some(local), Some(proposal)));

    assert_eq!(resolution.local.source, ConfigSource::LOCAL);
    assert_eq!(resolution.head_proposal.source, ConfigSource::HEAD_PROPOSAL);
    assert_ne!(resolution.local.source, resolution.head_proposal.source);
    assert_eq!(resolution.local.source.locator, ".swe/config.toml");
    assert_eq!(resolution.head_proposal.source.locator, ".swe/config.toml");
    assert!(resolution.local.source.to_string().contains("local"));
    assert!(
        resolution
            .head_proposal
            .source
            .to_string()
            .contains("proposal at H")
    );

    let effective = resolution.effective_intent.expect("local intent");
    let proposed = resolution.proposal_intent.expect("proposal intent");
    assert_eq!(effective.profile.value, Profile::Lightweight);
    assert_eq!(effective.profile.source, IntentSource::Declared("profile"));
    assert_eq!(proposed.profile.value, Profile::Strict);
    assert_eq!(proposed.profile.source, IntentSource::Declared("profile"));
    assert_ne!(effective, proposed);
    assert_eq!(resolution.default_in_use, Profile::Balanced);
    assert_eq!(resolution.authority, AuthorityEffect::NoAuthorityGranted);
    assert_eq!(resolution.required_obligations, vec!["CFG-001", "DEP-004"]);

    // An invalid local config is never rescued by a valid proposal at H.
    let invalid_local = resolve(input(Some("profiles = \"strict\"\n"), Some(MINIMAL)));
    assert!(invalid_local.local_invalid().is_some());
    assert!(invalid_local.effective_intent.is_none());
    assert_eq!(
        invalid_local
            .proposal_intent
            .expect("proposal intent")
            .profile
            .value,
        Profile::Strict
    );

    // An invalid proposal at H never corrupts the effective local intent.
    let invalid_proposal = resolve(input(Some(local), Some("profile = 7\n")));
    let proposal_diagnostic = invalid_proposal
        .proposal_invalid()
        .expect("proposal diagnostic");
    assert_eq!(proposal_diagnostic.source, ConfigSource::HEAD_PROPOSAL);
    assert_eq!(proposal_diagnostic.kind, ConfigErrorKind::WrongType);
    assert!(invalid_proposal.local_invalid().is_none());
    assert!(invalid_proposal.proposal_intent.is_none());
    assert_eq!(
        invalid_proposal
            .effective_intent
            .expect("local intent")
            .profile
            .value,
        Profile::Lightweight
    );
    assert_eq!(
        invalid_proposal.required_obligations,
        vec!["CFG-001", "DEP-004"]
    );
}
