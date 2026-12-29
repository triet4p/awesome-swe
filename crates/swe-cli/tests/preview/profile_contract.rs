//! Local profile state, inventory provenance and text/JSON parity.

use super::*;

#[test]
fn local_profile_reports_declared_and_invalid_config_states() {
    let fixture = Fixture::new(FixtureKind::New);
    fs::create_dir_all(fixture.root.join(".swe")).expect(".swe directory");
    let config = fixture.root.join(".swe/config.toml");

    fs::write(&config, "profile = \"strict\"\n").expect("valid declared config");
    let declared = assert_valid_report(&fixture.run(&["--json"]));
    assert_eq!(declared["explanation"]["profile_state"], "declared");
    assert_eq!(declared["explanation"]["profile_declared"], "strict");
    assert_eq!(
        declared["explanation"]["default_profile_in_use"],
        "balanced"
    );
    assert_eq!(declared["explanation"]["profile_diagnostic"], Value::Null);
    assert!(
        declared["explanation"]["suggested_profile_reason"]
            .as_str()
            .expect("suggestion reason")
            .contains("detected package(s)")
    );
    assert_text_matches_json(&stdout_text(&fixture.run(&[])), &declared);

    fs::write(&config, "profile = \"ultra\"\n").expect("invalid declared config");
    let invalid = assert_valid_report(&fixture.run(&["--json"]));
    assert_eq!(invalid["explanation"]["profile_state"], "invalid");
    assert_eq!(invalid["explanation"]["profile_declared"], Value::Null);
    assert_eq!(invalid["explanation"]["default_profile_in_use"], "balanced");
    let diagnostic = invalid["explanation"]["profile_diagnostic"]
        .as_str()
        .expect("sanitized diagnostic");
    assert!(diagnostic.contains("`.swe/config.toml`"), "{diagnostic}");
    assert!(diagnostic.contains("UnknownValue"), "{diagnostic}");
    assert!(
        !diagnostic.contains("ultra"),
        "raw value leaked: {diagnostic}"
    );
    assert!(
        invalid["explanation"]["undetermined"]
            .as_array()
            .expect("undetermined")
            .iter()
            .any(|item| item.as_str() == Some(diagnostic)),
        "invalid config diagnostic must be visible for recovery"
    );
    assert_text_matches_json(&stdout_text(&fixture.run(&[])), &invalid);
    assert!(fixture.git(&["status", "--porcelain"]).contains(".swe/"));
}

#[test]
fn local_non_git_root_reports_mixed_discovery_uncertainty_not_zero_packages() {
    let fixture = Fixture::new(FixtureKind::New);
    let root = &fixture.root;
    fs::write(root.join("Cargo.toml"), "[package]\nname = \"app\"\n").expect("Cargo manifest");
    fs::create_dir_all(root.join("services/web")).expect("web package");
    fs::write(
        root.join("services/web/package.json"),
        "{\"name\":\"web\"}\n",
    )
    .expect("JavaScript manifest");
    fs::remove_dir_all(root.join(".git")).expect("remove .git from caller root");

    let uncertain = assert_valid_report(&fixture.run(&["--json"]));
    let explanation = &uncertain["explanation"];
    assert_eq!(explanation["mixed_packages"], json!([]));
    let diagnostic = "mixed package inventory could not be discovered for `--root` (a readable Git worktree root is required); detected package count is unknown, not zero";
    assert!(
        explanation["undetermined"]
            .as_array()
            .expect("undetermined")
            .iter()
            .any(|item| item.as_str() == Some(diagnostic)),
        "uncertainty must be explicit: {explanation}"
    );
    let reason = explanation["suggested_profile_reason"]
        .as_str()
        .expect("suggestion reason");
    assert!(
        reason.contains("detected package count unavailable"),
        "{reason}"
    );
    assert!(!reason.contains("0 detected package(s)"), "{reason}");
    let rows = explanation["inventory"].as_array().expect("inventory");
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| {
        row["next_step"]
            .as_str()
            .expect("next_step")
            .contains("Git worktree root")
    }));
    let stdout = stdout_text(&fixture.run(&["--json"]));
    assert!(
        !stdout.contains(&root.to_string_lossy().to_string()),
        "{stdout}"
    );
    assert_text_matches_json(&stdout_text(&fixture.run(&[])), &uncertain);

    git(root, &["init", "--quiet"]);
    let discovered = assert_valid_report(&fixture.run(&["--json"]));
    let packages: Vec<&str> = discovered["explanation"]["mixed_packages"]
        .as_array()
        .expect("mixed packages")
        .iter()
        .map(|item| item.as_str().unwrap())
        .collect();
    assert!(
        packages.iter().any(|item| item.contains("(Cargo)")),
        "{packages:?}"
    );
    assert!(
        packages.iter().any(|item| item.contains("(JavaScript)")),
        "{packages:?}"
    );
    assert!(
        !discovered["explanation"]["undetermined"]
            .as_array()
            .expect("undetermined")
            .iter()
            .any(|item| item.as_str() == Some(diagnostic)),
        "uncertainty must clear after git init"
    );
    assert_text_matches_json(&stdout_text(&fixture.run(&[])), &discovered);
}

#[test]
fn text_and_json_agree_on_owner_and_verifier_provenance() {
    let fixture = Fixture::new(FixtureKind::Locked);
    let base = fixture.git(&["rev-parse", "HEAD~1"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let report = assert_valid_report(&fixture.run(&["--base", &base, "--head", &head, "--json"]));
    let text = stdout_text(&fixture.run(&["--base", &base, "--head", &head]));
    assert_text_matches_json(&text, &report);
    for row in report["explanation"]["inventory"]
        .as_array()
        .expect("inventory")
    {
        assert!(
            text.contains(&format!(
                "owner={} verifier={}",
                row["owner"].as_str().unwrap(),
                row["verifier"].as_str().unwrap()
            )),
            "text omits row ownership or verifier: {text}"
        );
    }
    for axis in report["explanation"]["planned_axes"]
        .as_array()
        .expect("planned axes")
    {
        assert!(
            text.contains(&format!("verifier={}", axis["verifier"].as_str().unwrap())),
            "text omits axis verifier: {text}"
        );
    }
}
