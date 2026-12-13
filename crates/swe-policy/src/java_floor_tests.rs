use super::{
    JavaFloor, MappingIssue, MappingVerdict, PIN_LOCK_PATH, POLICY_PATH, evaluate_mapping,
    is_protected_path, parse_policy,
};

const POLICY: &str = "\
[java_floor]
project = \"services\"
profiles = [\"integration\"]
pin_lock = \"tools/java-floor.lock\"
workflow = \".github/workflows/java-stage.yml\"
job = \"test\"
step = \"surefire\"

[java_floor.graph]
source_roots = [\"services/api/src/main/java\", \"services/core/src/main/java\"]

[[java_floor.graph.slice]]
name = \"api\"
packages = [\"com.example.api\"]

[[java_floor.graph.slice]]
name = \"core\"
packages = [\"com.example.core\"]

[java_floor.stage]
id = \"unit\"
";

const WORKFLOW_MATCH: &str = "\
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - id: surefire
        run: mvn -pl api surefire:test
";

fn floor() -> JavaFloor {
    parse_policy(POLICY).expect("parses").expect("enabled")
}

#[test]
fn parses_the_declared_floor_shape() {
    let parsed = floor();
    assert_eq!(parsed.project, "services");
    assert_eq!(parsed.profiles, ["integration"]);
    assert_eq!(parsed.pin_lock, PIN_LOCK_PATH);
    assert_eq!(parsed.project_pom_path(), "services/pom.xml");
    assert_eq!(parsed.workflow, ".github/workflows/java-stage.yml");
    assert_eq!(parsed.job, "test");
    assert_eq!(parsed.step, "surefire");
    assert_eq!(parsed.stage.id, "unit");
    assert_eq!(parsed.graph.slices[0].name, "api");
    assert_eq!(parsed.graph.slices[0].packages, ["com.example.api"]);
    assert_eq!(parsed.graph.slices[1].packages, ["com.example.core"]);
}

#[test]
fn root_project_and_empty_profiles_are_declared_shapes() {
    let text = POLICY
        .replace("project = \"services\"", "project = \"\"")
        .replace("profiles = [\"integration\"]", "profiles = []");
    let parsed = parse_policy(&text).expect("parses").expect("enabled");
    assert_eq!(parsed.project, "");
    assert_eq!(parsed.project_pom_path(), "pom.xml");
    assert!(parsed.profiles.is_empty());
}

#[test]
fn absent_subsection_leaves_the_floor_disabled() {
    assert_eq!(parse_policy("").unwrap(), None);
    assert_eq!(parse_policy("enabled = true\n").unwrap(), None);
}

#[test]
fn binding_references_are_protected_inputs() {
    // The loader reads these at the base; both must stay
    // protected so a diff cannot move pin, topology, or stage.
    assert!(is_protected_path(POLICY_PATH));
    assert!(is_protected_path(PIN_LOCK_PATH));
    assert!(is_protected_path(&floor().workflow));
    assert!(is_protected_path(&floor().pin_lock));
}

#[test]
fn head_side_declaration_never_becomes_effective() {
    // The caller parses base text only. A candidate that
    // declares, retargets, or invalidates the floor at the
    // head changes nothing once the base parse stands.
    let base = floor();
    let head = POLICY
        .replace("tools/java-floor.lock", "tools/other.lock")
        .replace("com.example.api", "com.example.renamed")
        .replace("step = \"surefire\"", "step = \"other-step\"");
    assert!(
        parse_policy(&head).is_err(),
        "head pin reference is invalid"
    );
    assert_eq!(floor(), base);
}

#[test]
fn invalid_declarations_are_rejected() {
    let cases: Vec<String> = vec![
        POLICY.replace("step = \"surefire\"\n", "step = \"surefire\"\nbogus = 1\n"),
        POLICY.replace("job = \"test\"", "job = \"two words\""),
        POLICY.replace("step = \"surefire\"", "step = \"\""),
        POLICY.replace("id = \"unit\"", "id = \"two words\""),
        POLICY.replace("project = \"services\"", "project = \"../outside\""),
        POLICY.replace("project = \"services\"", "project = \"/abs\""),
        POLICY.replace("project = \"services\"", "project = \"serv*ces\""),
        POLICY.replace("profiles = [\"integration\"]", "profiles = [\"-bad\"]"),
        POLICY.replace("profiles = [\"integration\"]", "profiles = [\"a\", \"a\"]"),
        POLICY.replace("tools/java-floor.lock", "tools/other.lock"),
        POLICY.replace("tools/java-floor.lock", ""),
        POLICY.replace(
            ".github/workflows/java-stage.yml",
            "workflows/java-stage.yml",
        ),
        POLICY.replace("java-stage.yml", "java-stage.yaml.bak"),
        POLICY.replace(
            "source_roots = [\"services/api/src/main/java\", \"services/core/src/main/java\"]",
            "source_roots = []",
        ),
        POLICY.replace("services/api/src/main/java", "../escape"),
        POLICY.replace(
            "source_roots = [\"services/api/src/main/java\", \"services/core/src/main/java\"]",
            "source_roots = [\"services/api\", \"services/api\"]",
        ),
        POLICY.replace("packages = [\"com.example.core\"]", "packages = []"),
        POLICY.replace("com.example.core", "com.example.api.sub"),
        POLICY.replace("com.example.core", "com.example.api"),
        POLICY.replace("com.example.core", "9bad.pkg"),
        POLICY.replace("com.example.core", "com..core"),
        POLICY.replace("name = \"core\"", "name = \"api\""),
        POLICY.replace("[java_floor.graph]\n", "[java_floor.graph]\nmissing = 1\n"),
    ];
    for text in &cases {
        assert!(parse_policy(text).is_err(), "expected invalid: {text}");
    }
    // Missing required subsections are invalid, not disabled.
    let no_graph = POLICY
        .split("[java_floor.graph]")
        .next()
        .unwrap()
        .to_string();
    assert!(parse_policy(&no_graph).is_err());
    let no_stage = POLICY.replace("\n[java_floor.stage]\nid = \"unit\"\n", "\n");
    assert!(parse_policy(&no_stage).is_err());
    // A duplicate TOML key cannot parse at all.
    let dup_key = POLICY.replace("job = \"test\"", "job = \"test\"\njob = \"test\"");
    assert!(parse_policy(&dup_key).is_err());
}

#[test]
fn workflow_mapping_matches_the_declared_job_and_step() {
    let outcome = evaluate_mapping(&floor(), Some(WORKFLOW_MATCH));
    assert_eq!(outcome.verdict, MappingVerdict::Matched);
}

#[test]
fn workflow_mapping_distinguishes_violation_from_incomplete() {
    let floor = floor();
    let missing = evaluate_mapping(&floor, None);
    assert_eq!(missing.verdict, MappingVerdict::Violation);
    assert_eq!(missing.issue, Some(MappingIssue::MissingWorkflow));

    let wrong_job = WORKFLOW_MATCH.replace("  test:", "  build:");
    let outcome = evaluate_mapping(&floor, Some(&wrong_job));
    assert_eq!(outcome.verdict, MappingVerdict::Violation);
    assert_eq!(outcome.issue, Some(MappingIssue::MissingJob));

    let wrong_step = WORKFLOW_MATCH.replace("id: surefire", "id: other");
    let outcome = evaluate_mapping(&floor, Some(&wrong_step));
    assert_eq!(outcome.verdict, MappingVerdict::Violation);
    assert_eq!(outcome.issue, Some(MappingIssue::MissingStep));

    let no_run = WORKFLOW_MATCH.replace("        run: mvn -pl api surefire:test\n", "");
    let outcome = evaluate_mapping(&floor, Some(&no_run));
    assert_eq!(outcome.verdict, MappingVerdict::Violation);
    assert_eq!(outcome.issue, Some(MappingIssue::MissingRun));

    let dup_in_job = WORKFLOW_MATCH.replace(
        "        run: mvn -pl api surefire:test\n",
        "        run: mvn -pl api surefire:test\n      - id: surefire\n        run: mvn other\n",
    );
    let outcome = evaluate_mapping(&floor, Some(&dup_in_job));
    assert_eq!(outcome.verdict, MappingVerdict::Incomplete, "{outcome:?}");

    let outcome = evaluate_mapping(&floor, Some("jobs: [unclosed"));
    assert_eq!(outcome.verdict, MappingVerdict::Incomplete);

    let matrix = WORKFLOW_MATCH.replace(
        "    runs-on: ubuntu-latest\n",
        "    strategy:\n      matrix:\n        jdk: [25]\n    runs-on: ubuntu-latest\n",
    );
    let outcome = evaluate_mapping(&floor, Some(&matrix));
    assert_eq!(outcome.verdict, MappingVerdict::Violation);
    assert_eq!(outcome.issue, Some(MappingIssue::MissingRun));
}

#[test]
fn hand_assembled_invalid_floor_cannot_match() {
    let mut bad = floor();
    bad.pin_lock = "tools/other.lock".into();
    assert_eq!(
        evaluate_mapping(&bad, Some(WORKFLOW_MATCH)).verdict,
        MappingVerdict::Incomplete
    );
}
